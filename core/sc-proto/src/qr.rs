//! What the apps show as QR codes or hand over as text (spec 14.2, 14.3).
//! アプリが QR で見せるもの、文字列で渡すもの（仕様 14.2、14.3）。
//!
//! ```text
//!  long payload ──▶ SC1Q<base32(kind, digest, index, total, chunk)> × total
//!                   shown in turn; the reader collects them in any order
//! ```

use std::collections::BTreeMap;

use minicbor::{Decode, Encode};

use crate::{Error, KEY_LEN, codec};

/// Session id size (spec 5.3). sid の長さ。
const SID_LEN: usize = 16;
/// Size of a BLE service UUID. BLE のサービス UUID の長さ。
const UUID_LEN: usize = 16;
/// Invitation id size. invite_id の長さ。
pub const INVITE_ID_LEN: usize = 16;

const PART_PREFIX: &str = "SC1Q";
const INVITE_PREFIX: &str = "sc1:";
// One code holds this much, so that an ordinary phone camera reads it off an
// ordinary phone screen (spec 12, item 10).
// QR 1 枚に入れる量。普通の端末の画面を、普通の端末のカメラで読める大きさにする。
const PART_BYTES: usize = 300;
const DIGEST_LEN: usize = 4;
// kind(1) || digest(4) || index(1) || total(1)
const PART_HEAD_LEN: usize = 1 + DIGEST_LEN + 2;
const PARTS_MAX: usize = 16;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const BASE32_BITS: u32 = 5;

/// What a set of QR codes carries. QR の組が運ぶもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrKind {
    /// [`QrHello`]: the exchange goes on over BLE. 続きは BLE で行う。
    Hello = 1,
    /// First code of the QR-only exchange. QR だけの交換の 1 枚目。
    Scan1 = 2,
    /// Second code. 2 枚目。
    Scan2 = 3,
    /// Third code. 3 枚目。
    Scan3 = 4,
}

impl QrKind {
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Hello),
            2 => Some(Self::Scan1),
            3 => Some(Self::Scan2),
            4 => Some(Self::Scan3),
            _ => None,
        }
    }
}

/// Splits a payload into the texts of the QR codes to show in turn.
/// 内容を、順に見せる QR の文字列に分ける。
pub fn qr_split(kind: QrKind, payload: &[u8]) -> Vec<String> {
    let digest = sc_crypto::sha256(&[payload]);
    let mut chunks: Vec<&[u8]> = payload.chunks(PART_BYTES).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let total = chunks.len() as u8;

    chunks
        .iter()
        .enumerate()
        .map(|(index, chunk)| {
            let head = [kind as u8, digest[0], digest[1], digest[2], digest[3]];
            let part = [&head[..], &[index as u8, total], chunk].concat();

            format!("{PART_PREFIX}{}", base32_encode(&part))
        })
        .collect()
}

/// How far the reader has got. 読み取りの進み具合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QrProgress {
    /// Parts read so far, of how many. 読めた枚数と、全体の枚数。
    Partial {
        /// Parts read. 読めた枚数。
        have: u8,
        /// Parts in all. 全体の枚数。
        total: u8,
    },
    /// Every part was read. 全ての枚数を読めた。
    Whole(QrKind, Vec<u8>),
}

/// Collects the codes of one payload, in whatever order the camera sees them.
/// 1 つの内容の QR を、カメラが読んだ順に集める。
#[derive(Default)]
pub struct QrJoiner {
    kind: u8,
    digest: [u8; DIGEST_LEN],
    total: u8,
    parts: BTreeMap<u8, Vec<u8>>,
}

impl QrJoiner {
    /// An empty collector. 空の入れ物。
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the text of one scanned code. A code of another payload starts
    /// over with that payload.
    /// 読み取った QR 1 枚の文字列を受け取る。別の内容の QR が来たら、その内容で集め直す。
    pub fn add(&mut self, text: &str) -> Result<QrProgress, Error> {
        let armored = text
            .trim()
            .strip_prefix(PART_PREFIX)
            .ok_or(Error::Malformed)?;
        let part = base32_decode(armored).ok_or(Error::Malformed)?;
        let (head, chunk) = part
            .split_first_chunk::<PART_HEAD_LEN>()
            .ok_or(Error::Malformed)?;
        let (kind, index, total) = (head[0], head[PART_HEAD_LEN - 2], head[PART_HEAD_LEN - 1]);
        let digest: [u8; DIGEST_LEN] = [head[1], head[2], head[3], head[4]];
        if total == 0 || usize::from(total) > PARTS_MAX || index >= total {
            return Err(Error::Malformed);
        }

        let same = self.kind == kind && self.digest == digest && self.total == total;
        if !same {
            *self = Self {
                kind,
                digest,
                total,
                parts: BTreeMap::new(),
            };
        }
        self.parts.insert(index, chunk.to_vec());
        if self.parts.len() < usize::from(total) {
            return Ok(QrProgress::Partial {
                have: self.parts.len() as u8,
                total,
            });
        }

        let payload: Vec<u8> = self.parts.values().flatten().copied().collect();
        let kind = QrKind::from_byte(kind).ok_or(Error::Unsupported(u64::from(kind)))?;
        if sc_crypto::sha256(&[&payload])[..DIGEST_LEN] != digest {
            return Err(Error::Malformed);
        }

        Ok(QrProgress::Whole(kind, payload))
    }
}

/// What A shows so that B finds it over BLE without a list and without
/// typing digits (spec 14.2 a).
/// A が見せる QR の中身。B は一覧も番号の入力もなしに、BLE で A を見つける（仕様 14.2 a）。
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct QrHello {
    #[n(1)]
    version: u64,
    /// Session id; KX0 repeats it. sid。KX0 が同じ値を送る。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub sid: [u8; SID_LEN],
    /// Takes the place of the passcode. パスコードの代わりになる秘密。
    #[cbor(n(3), with = "minicbor::bytes")]
    pub secret: [u8; KEY_LEN],
    /// The service UUID A advertises. A が発信するサービス UUID。
    #[cbor(n(4), with = "minicbor::bytes")]
    pub svc: [u8; UUID_LEN],
}

impl QrHello {
    /// Fresh random values. 新しい乱数で作る。
    pub fn random() -> Result<Self, Error> {
        let mut hello = Self {
            version: u64::from(crate::VERSION),
            sid: [0; SID_LEN],
            secret: [0; KEY_LEN],
            svc: [0; UUID_LEN],
        };
        for field in [&mut hello.sid[..], &mut hello.secret, &mut hello.svc] {
            sc_crypto::fill(field).map_err(|_| Error::Random)?;
        }

        Ok(hello)
    }

    /// Deterministic CBOR. 決定的な CBOR。
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(self)
    }

    /// Strict decode. 厳密に復号する。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let hello: Self = codec::decode(bytes)?;
        codec::check_version(hello.version)?;

        Ok(hello)
    }
}

/// An invitation to exchange keys over Tor (spec 14.3). Useless without the
/// six digits, which travel another way.
/// Tor の上で鍵を交換するための招待（仕様 14.3）。別の経路で伝える 6 桁がなければ使えない。
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct Invite {
    #[n(1)]
    version: u64,
    /// Names the invitation. 招待の番号。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub invite_id: [u8; INVITE_ID_LEN],
    /// Onion made for this invitation alone. この招待のためだけに作った .onion。
    #[n(3)]
    pub onion: String,
    /// Client-auth key for that onion. その .onion に接続するためのクライアント認証鍵。
    #[cbor(n(4), with = "minicbor::bytes")]
    pub auth_sk: [u8; KEY_LEN],
    /// Trusted time after which it is void. これを過ぎたら無効になる、信頼できる時刻。
    #[n(5)]
    pub expires: u64,
}

impl std::fmt::Debug for Invite {
    // The key lets its holder reach the onion; keep it out of logs.
    // 鍵があれば .onion に届く。ログに出さない。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

impl Invite {
    /// Builds an invitation at the current version. 現在の版で作る。
    pub fn new(
        invite_id: [u8; INVITE_ID_LEN],
        onion: String,
        auth_sk: [u8; KEY_LEN],
        expires: u64,
    ) -> Self {
        Self {
            version: u64::from(crate::VERSION),
            invite_id,
            onion,
            auth_sk,
            expires,
        }
    }

    /// The form to send as text, as a file, or in one QR code: `sc1:` and
    /// base32.
    /// 文字列、ファイル、QR 1 枚で渡す形。`sc1:` と base32。
    pub fn to_text(&self) -> String {
        let armored = base32_encode(&codec::encode(self)).to_ascii_lowercase();

        format!("{INVITE_PREFIX}{armored}")
    }

    /// Reads the text form, in either case. 文字列の形を読む。大文字でも小文字でもよい。
    pub fn from_text(text: &str) -> Result<Self, Error> {
        let text = text.trim().to_ascii_lowercase();
        let armored = text.strip_prefix(INVITE_PREFIX).ok_or(Error::Malformed)?;
        let bytes = base32_decode(&armored.to_ascii_uppercase()).ok_or(Error::Malformed)?;
        let invite: Self = codec::decode(&bytes)?;
        codec::check_version(invite.version)?;

        Ok(invite)
    }
}

/// RFC 4648 base32 without padding: QR codes store these characters compactly.
/// 詰め物なしの base32。QR は、この文字種を効率よく格納できる。
fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 8 / 5 + 1);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in bytes {
        buffer = buffer << 8 | u32::from(*byte);
        bits += 8;
        while bits >= BASE32_BITS {
            bits -= BASE32_BITS;
            out.push(BASE32[(buffer >> bits) as usize & 0x1f] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32[(buffer << (BASE32_BITS - bits)) as usize & 0x1f] as char);
    }

    out
}

/// Refuses characters outside the alphabet and leftover bits that are not
/// zero, so one value has one text.
/// 文字種の外の文字と、ゼロでない余りのビットを拒む。1 つの値に対する文字列を 1 つにする。
fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for symbol in text.bytes() {
        let value = BASE32.iter().position(|known| *known == symbol)?;
        buffer = buffer << BASE32_BITS | value as u32;
        bits += BASE32_BITS;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    let leftover = buffer & ((1 << bits) - 1);
    if bits >= BASE32_BITS || leftover != 0 {
        return None;
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_matches_the_rfc_vectors() {
        // RFC 4648 section 10, without the padding. RFC 4648 の 10 章。詰め物は除く。
        assert_eq!(base32_encode(b""), "");
        assert_eq!(base32_encode(b"f"), "MY");
        assert_eq!(base32_encode(b"fo"), "MZXQ");
        assert_eq!(base32_encode(b"foo"), "MZXW6");
        assert_eq!(base32_encode(b"foob"), "MZXW6YQ");
        assert_eq!(base32_encode(b"fooba"), "MZXW6YTB");
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("MZXW6YTBOI").unwrap(), b"foobar");
    }

    #[test]
    fn base32_has_one_text_per_value() {
        assert!(base32_decode("MZ").is_none());
        assert!(base32_decode("MY=").is_none());
        assert!(base32_decode("my").is_none());
        assert!(base32_decode("M").is_none());
    }

    #[test]
    fn parts_join_in_any_order() {
        let payload: Vec<u8> = (0..1265u32).map(|i| (i % 251) as u8).collect();
        let mut codes = qr_split(QrKind::Scan1, &payload);
        assert_eq!(codes.len(), 5);
        codes.reverse();

        let mut joiner = QrJoiner::new();
        let mut last = None;
        for code in &codes {
            // The camera sees a code many times. カメラは、同じ QR を何度も読む。
            joiner.add(code).unwrap();
            last = Some(joiner.add(code).unwrap());
        }

        assert_eq!(last, Some(QrProgress::Whole(QrKind::Scan1, payload)));
    }

    #[test]
    fn a_short_payload_is_one_code() {
        let codes = qr_split(QrKind::Hello, b"abc");
        assert_eq!(codes.len(), 1);

        let read = QrJoiner::new().add(&codes[0]).unwrap();
        assert_eq!(read, QrProgress::Whole(QrKind::Hello, b"abc".to_vec()));
    }

    #[test]
    fn another_payload_starts_over() {
        let first = qr_split(QrKind::Scan1, &[1; 700]);
        let second = qr_split(QrKind::Scan1, &[2; 700]);
        let mut joiner = QrJoiner::new();
        joiner.add(&first[0]).unwrap();
        joiner.add(&second[1]).unwrap();
        joiner.add(&second[2]).unwrap();

        let read = joiner.add(&second[0]).unwrap();
        assert_eq!(read, QrProgress::Whole(QrKind::Scan1, vec![2; 700]));
    }

    #[test]
    fn foreign_codes_are_refused() {
        let mut joiner = QrJoiner::new();
        assert!(joiner.add("https://example.com").is_err());
        assert!(joiner.add("SC1Q").is_err());
        assert!(joiner.add("SC1QAAAA").is_err());
    }

    #[test]
    fn hello_round_trips() {
        let hello = QrHello::random().unwrap();
        let read = QrHello::from_bytes(&hello.to_bytes()).unwrap();

        assert!(read == hello);
        assert_ne!(hello.sid, [0; SID_LEN]);
    }

    #[test]
    fn invite_round_trips_in_either_case() {
        let invite = Invite::new([3; 16], "x".repeat(56) + ".onion", [4; 32], 1_800_000_000);
        let text = invite.to_text();

        assert!(text.starts_with("sc1:"));
        assert!(Invite::from_text(&text).unwrap() == invite);
        assert!(Invite::from_text(&text.to_uppercase()).unwrap() == invite);
        assert!(Invite::from_text("sc1:abc").is_err());
    }
}
