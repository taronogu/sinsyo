use sc_crypto::{NONCE_LEN, Secret, TAG_LEN};

use crate::Error;

/// Every block inside a Tor connection has this size (spec 7.5).
/// Tor の接続の中の塊は、全てこの大きさ（仕様 7.5）。
pub const BLOCK_LEN: usize = 1024;

// version(1) || kind(1) || length(4)
const HEADER_LEN: usize = 6;
const LEN_OFFSET: usize = 2;
const PLAIN_LEN: usize = BLOCK_LEN - NONCE_LEN - TAG_LEN;

/// Largest body one block carries. 塊 1 つに入る本体の上限。
pub const BODY_MAX: usize = PLAIN_LEN - HEADER_LEN;
const KIB: usize = 1024;

/// The sizes a block may have (spec 7.5). Text travels in small blocks; a
/// voice message or a picture fills one large block of its kind.
/// 塊が取れる大きさ（仕様 7.5）。文字は小さい塊で運ぶ。音声と画像は、種類ごとの大きい塊
/// 1 つを埋める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockSize {
    /// 1024 B: text and control messages. 文字と制御用のメッセージ。
    Text,
    /// 64 KiB: one voice message. 音声 1 件。
    Voice,
    /// 512 KiB: one picture. 画像 1 枚。
    Image,
}

impl BlockSize {
    /// Bytes on the wire. 回線に流す大きさ。
    pub const fn bytes(self) -> usize {
        match self {
            Self::Text => BLOCK_LEN,
            Self::Voice => 64 * KIB,
            Self::Image => 512 * KIB,
        }
    }

    /// Largest body a block of this size carries. この大きさの塊に入る本体の上限。
    pub const fn body_max(self) -> usize {
        self.bytes() - NONCE_LEN - TAG_LEN - HEADER_LEN
    }

    fn of(len: usize) -> Option<Self> {
        [Self::Text, Self::Voice, Self::Image]
            .into_iter()
            .find(|size| size.bytes() == len)
    }
}
/// Size of the short name of an encrypted message. 暗号化したメッセージの短い名前の長さ。
pub const MSG_TAG_LEN: usize = 8;

/// What a block carries. 塊の中身の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    /// Nothing; sent to hide when real messages are sent. 中身なし。送信の時刻を隠す。
    Padding = 0,
    /// The last, or only, part of an encrypted message. 暗号化したメッセージの最後の部分。
    MessageEnd = 1,
    /// A part with more to follow. 続きがある部分。
    MessagePart = 2,
    /// Tags of the messages that arrived whole, so the sender can stop
    /// keeping them. 全体が届いたメッセージのタグ。送り手は、これを見て手元の控えを消す。
    Received = 3,
}

impl FrameKind {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Padding),
            1 => Some(Self::MessageEnd),
            2 => Some(Self::MessagePart),
            3 => Some(Self::Received),
            _ => None,
        }
    }
}

/// Bound into each block so one side's block cannot be replayed back at it.
/// 塊に結び付け、送った塊をそのまま送り返されても受け付けないようにする。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// From the side that opened the connection. 接続を始めた側から。
    ToResponder = 1,
    /// From the side that accepted it. 接続を受けた側から。
    ToInitiator = 2,
}

/// Builds one block of exactly [`BLOCK_LEN`] bytes.
///
/// ```text
///  nonce(24) | AEAD( ver(1) kind(1) len(4) body ... zero padding ) | tag(16)
/// ```
pub fn seal_frame(
    key: &Secret,
    direction: Direction,
    kind: FrameKind,
    body: &[u8],
) -> Result<Vec<u8>, Error> {
    seal_block(key, direction, kind, body, BlockSize::Text)
}

/// Builds one block of the given size; the layout is that of [`seal_frame`].
/// 指定した大きさの塊を 1 つ作る。形は `seal_frame` と同じ。
pub fn seal_block(
    key: &Secret,
    direction: Direction,
    kind: FrameKind,
    body: &[u8],
    size: BlockSize,
) -> Result<Vec<u8>, Error> {
    if body.len() > size.body_max() {
        return Err(Error::Size);
    }

    let mut plain = vec![0u8; size.bytes() - NONCE_LEN - TAG_LEN];
    plain[0] = crate::VERSION;
    plain[1] = kind as u8;
    plain[LEN_OFFSET..HEADER_LEN].copy_from_slice(&(body.len() as u32).to_be_bytes());
    plain[HEADER_LEN..HEADER_LEN + body.len()].copy_from_slice(body);

    sc_crypto::seal(key, &[direction as u8], &plain).map_err(|_| Error::Random)
}

/// Opens a block sent in `direction` and returns its kind and body.
/// `direction` の向きで送られた塊を開き、種類と本体を返す。
pub fn open_frame(
    key: &Secret,
    direction: Direction,
    block: &[u8],
) -> Result<(FrameKind, Vec<u8>), Error> {
    let size = BlockSize::of(block.len()).ok_or(Error::Size)?;

    let plain = sc_crypto::open(key, &[direction as u8], block).map_err(|_| Error::Auth)?;
    if plain[0] > crate::VERSION {
        return Err(Error::Newer(u64::from(plain[0])));
    }

    let kind = FrameKind::from_byte(plain[1]).ok_or(Error::Malformed)?;
    let len_bytes: [u8; 4] = plain[LEN_OFFSET..HEADER_LEN]
        .try_into()
        .map_err(|_| Error::Malformed)?;
    let len = u32::from_be_bytes(len_bytes) as usize;
    if len > size.body_max() {
        return Err(Error::Malformed);
    }

    Ok((kind, plain[HEADER_LEN..HEADER_LEN + len].to_vec()))
}

/// Cuts an encrypted message into block-sized parts; the last is `MessageEnd`.
/// 暗号化したメッセージを塊の大きさに切る。最後が `MessageEnd`。
pub fn split_message(bytes: &[u8]) -> Vec<(FrameKind, &[u8])> {
    let mut parts: Vec<(FrameKind, &[u8])> = bytes
        .chunks(BODY_MAX)
        .map(|chunk| (FrameKind::MessagePart, chunk))
        .collect();

    match parts.last_mut() {
        Some(last) => last.0 = FrameKind::MessageEnd,
        None => parts.push((FrameKind::MessageEnd, &[])),
    }

    parts
}

/// A short name both ends can compute for an encrypted message: the start of
/// its SHA-256. It names the message in receipts and in deposited parts.
/// 暗号化したメッセージに、両端が計算できる短い名前を付ける（SHA-256 の先頭）。
/// 受領の通知と、預け入れた部分の照合に使う。
pub fn message_tag(ciphertext: &[u8]) -> [u8; MSG_TAG_LEN] {
    let digest = sc_crypto::sha256(&[ciphertext]);
    let mut tag = [0u8; MSG_TAG_LEN];
    tag.copy_from_slice(&digest[..MSG_TAG_LEN]);

    tag
}
