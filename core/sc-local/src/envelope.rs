use sc_crypto::{Label, Secret};

use crate::{
    BODY_LEN, CHUNK_MAX, ENV_ID_LEN, ENV_TAG_LEN, ENVELOPE_LEN, Error, PARTS_MAX, PARTS_STEPS,
};

const SECS_PER_HOUR: u64 = 3600;
const BODY_OFFSET: usize = ENV_TAG_LEN;
/// Size of the short name that joins the parts of one message. 1 件のメッセージの部分をつなぐ短い名前の長さ。
pub(crate) const NAME_LEN: usize = 8;
// name(8) || index(1) || count(1) || length(2)
pub(crate) const PART_HEADER_LEN: usize = NAME_LEN + 4;
const INDEX_OFFSET: usize = NAME_LEN;
const COUNT_OFFSET: usize = NAME_LEN + 1;
const LEN_OFFSET: usize = NAME_LEN + 2;
// The count a filler carries: no part has it, so the receiver drops it.
// 詰め物の封筒が持つ「全体の数」。部分にはない値なので、受け手が捨てる。
const FILLER_COUNT: u8 = 0;

/// The id of an envelope: the same on every device.
/// 封筒の番号。どの端末でも同じ。
pub type EnvId = [u8; ENV_ID_LEN];

/// Which of the two sides sends (spec 6.3). 2 人のどちらが送るか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// From the side that was A in the exchange. 鍵交換で A だった側から。
    AToB = 1,
    /// From the side that was B. B だった側から。
    BToA = 2,
}

/// The hour a time falls in (spec 18.4). 時刻が属する時間の番号。
pub fn epoch_hour(now: u64) -> u64 {
    now / SECS_PER_HOUR
}

/// `HKDF(CRS, "SC1 local tag" || way || epoch_h)[0..16]` (spec 18.4).
pub fn tag_for(crs: &Secret, way: Way, hour: u64) -> [u8; ENV_TAG_LEN] {
    let derived = sc_crypto::derive(
        crs.bytes(),
        Label::LocalTag,
        &[&[way as u8], &hour.to_be_bytes()],
    );
    let mut tag = [0u8; ENV_TAG_LEN];
    tag.copy_from_slice(&derived.bytes()[..ENV_TAG_LEN]);

    tag
}

// The key that seals the parts: only the two contacts can tell a short
// message from a part of a long one.
// 部分を暗号化する鍵。短いメッセージか、長いメッセージの一部かは、2 人にしか分からない。
fn body_key(crs: &Secret, way: Way) -> Secret {
    sc_crypto::derive(crs.bytes(), Label::LocalBody, &[&[way as u8]])
}

/// One envelope (spec 18.4). It carries no count of the devices it passed:
/// a count would show which device wrote it.
/// 封筒 1 通。渡った端末の数は持たない。持てば、書いた端末が分かってしまう。
///
/// ```text
///  tag(16) | body(1008) = nonce | AEAD( name index count len chunk padding )
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    bytes: [u8; ENVELOPE_LEN],
}

impl Envelope {
    /// Reads an envelope; only its length can be wrong. 封筒を読む。誤りうるのは長さだけ。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let bytes = bytes.try_into().map_err(|_| Error::Malformed)?;

        Ok(Self { bytes })
    }

    /// The bytes handed to another device. 他の端末に渡すバイト列。
    pub fn bytes(&self) -> &[u8; ENVELOPE_LEN] {
        &self.bytes
    }

    /// The tag in front. 先頭の tag。
    pub fn tag(&self) -> &[u8] {
        &self.bytes[..ENV_TAG_LEN]
    }

    fn body(&self) -> &[u8] {
        &self.bytes[BODY_OFFSET..]
    }

    /// `SHA-256(tag || body)[0..16]`.
    pub fn id(&self) -> EnvId {
        let digest = sc_crypto::sha256(&[self.tag(), self.body()]);
        let mut id = [0u8; ENV_ID_LEN];
        id.copy_from_slice(&digest[..ENV_ID_LEN]);

        id
    }
}

/// A piece of a message, out of an envelope addressed to us. 自分宛ての封筒から取り出した、メッセージの一部。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Joins the parts of one message. 1 件のメッセージの部分をつなぐ名前。
    pub name: [u8; NAME_LEN],
    /// Position, from 0. 位置。0 から。
    pub index: u8,
    /// Parts the message has. メッセージの部分の数。
    pub count: u8,
    /// The bytes of this piece. この部分のバイト列。
    pub chunk: Vec<u8>,
}

/// Cuts an encrypted message (spec 8) into envelopes for the hour of `now`.
/// Fillers round their number up to a step: who carries them must not read
/// the length of a voice message off the count.
/// 暗号化したメッセージを、`now` の時間の封筒に分ける。詰め物の封筒を足して、数を段に
/// 切り上げる。運ぶ人に、封筒の数から音声の長さを読ませない。
///
/// ```text
///  parts      1   2..5   6..9   10..16
///  envelopes  1    5      9      16       the rest are fillers
/// ```
pub fn seal_parts(
    crs: &Secret,
    way: Way,
    now: u64,
    message: &[u8],
) -> Result<Vec<Envelope>, Error> {
    // An empty message still takes one envelope. 空のメッセージも、封筒を 1 通使う。
    let mut chunks: Vec<&[u8]> = message.chunks(CHUNK_MAX).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    if chunks.len() > PARTS_MAX {
        return Err(Error::TooLong);
    }

    let tag = tag_for(crs, way, epoch_hour(now));
    let key = body_key(crs, way);
    let digest = sc_crypto::sha256(&[message]);
    let name = &digest[..NAME_LEN];

    let mut steps = PARTS_STEPS.into_iter();
    let total = steps
        .find(|step| chunks.len() <= *step)
        .unwrap_or(PARTS_MAX);
    let mut envelopes = Vec::with_capacity(total);
    for (index, chunk) in chunks.iter().enumerate() {
        let mut plain = vec![0u8; PART_HEADER_LEN + CHUNK_MAX];
        plain[..NAME_LEN].copy_from_slice(name);
        plain[INDEX_OFFSET] = index as u8;
        plain[COUNT_OFFSET] = chunks.len() as u8;
        plain[LEN_OFFSET..PART_HEADER_LEN].copy_from_slice(&(chunk.len() as u16).to_be_bytes());
        plain[PART_HEADER_LEN..PART_HEADER_LEN + chunk.len()].copy_from_slice(chunk);
        envelopes.push(seal_envelope(&key, &tag, &plain)?);
    }
    // A filler is sealed like a part: only the two contacts can tell.
    // 詰め物も、部分と同じように暗号化する。見分けられるのは 2 人だけ。
    for _ in chunks.len()..total {
        let mut plain = vec![0u8; PART_HEADER_LEN + CHUNK_MAX];
        plain[..NAME_LEN].copy_from_slice(name);
        plain[COUNT_OFFSET] = FILLER_COUNT;
        envelopes.push(seal_envelope(&key, &tag, &plain)?);
    }

    Ok(envelopes)
}

fn seal_envelope(key: &Secret, tag: &[u8; ENV_TAG_LEN], plain: &[u8]) -> Result<Envelope, Error> {
    // The tag is bound in: a body moved under another hour's tag does not open.
    // tag を結び付ける。別の時間の tag に付け替えた本体は、開かない。
    let body = sc_crypto::seal(key, tag, plain).map_err(|_| Error::Random)?;
    debug_assert_eq!(body.len(), BODY_LEN);

    let mut bytes = [0u8; ENVELOPE_LEN];
    bytes[..ENV_TAG_LEN].copy_from_slice(tag);
    bytes[BODY_OFFSET..].copy_from_slice(&body);

    Ok(Envelope { bytes })
}

/// Opens an envelope whose tag is one of this contact's; `None` when it was
/// not made with the contact's secret, or is a filler.
/// tag がこの連絡先のものである封筒を開く。連絡先の秘密で作られたものでないとき、詰め物の
/// ときは `None`。
pub fn open_part(crs: &Secret, way: Way, envelope: &Envelope) -> Option<Part> {
    let key = body_key(crs, way);
    let plain = sc_crypto::open(&key, envelope.tag(), envelope.body()).ok()?;

    let len_bytes: [u8; 2] = plain[LEN_OFFSET..PART_HEADER_LEN].try_into().ok()?;
    let len = usize::from(u16::from_be_bytes(len_bytes));
    let (index, count) = (plain[INDEX_OFFSET], plain[COUNT_OFFSET]);
    if count == FILLER_COUNT {
        return None;
    }
    let fits = len <= CHUNK_MAX && index < count && usize::from(count) <= PARTS_MAX;
    if !fits {
        return None;
    }

    let mut name = [0u8; NAME_LEN];
    name.copy_from_slice(&plain[..NAME_LEN]);

    Some(Part {
        name,
        index,
        count,
        chunk: plain[PART_HEADER_LEN..PART_HEADER_LEN + len].to_vec(),
    })
}
