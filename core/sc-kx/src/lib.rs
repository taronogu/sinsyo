//! In-person key exchange state machine (spec 5).
//!
//! ```text
//!  A                                   B
//!  │ KX0 sid ─────────────────────────▶│
//!  │◀───────────────────────── KX1 Yb  │
//!  │ KX2 Ya, KX3 MAC_A ───────────────▶│  wrong passcode stops here
//!  │◀──────────────────────── KX4 MAC_B│
//!  │ KX5 ML-KEM key ──────────────────▶│
//!  │◀─────────────── KX6 ML-KEM ciphertext
//!  │ KX7 contact data ────────────────▶│
//!  │◀───────────────── KX8 contact data│
//!  │ KX9 commit(Ra) ──────────────────▶│
//!  │◀───────────────────────── KX10 Rb │
//!  │ KX11 Ra ─────────────────────────▶│  both show the same four emoji
//! ```

mod cpace;
mod emoji;
mod exchange;
mod passcode;
mod scan;

pub use emoji::SAS_EMOJI;
pub use exchange::{
    Exchange, Outcome, QR_SECRET_LEN, Reply, Role, SAS_SYMBOLS, SID_LEN, sas_symbols,
};
pub use passcode::Passcode;
pub use scan::{ScanA, ScanB};

/// Why an exchange stopped. On any of these the caller discards the exchange
/// and never retries with the same passcode (spec 5.6).
/// 交換が止まった理由。どの場合も交換を捨て、同じパスコードで再試行しない。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// The peer's CPace share is invalid or the identity. 相手の公開値が不正。
    #[error("invalid peer share")]
    PeerShare,
    /// Key confirmation failed: the passcodes differ. 鍵確認の不一致。パスコードが違う。
    #[error("passcode mismatch")]
    Confirm,
    /// A sealed message failed authentication. 暗号化されたメッセージの認証に失敗。
    #[error("message rejected")]
    Auth,
    /// The revealed Ra does not match the commit. 公開された Ra が約束と一致しない。
    #[error("commit mismatch")]
    Commit,
    /// The peer's contact data is malformed or from another version.
    /// 相手の連絡先データが不正、または版が違う。
    #[error("bad contact data: {0}")]
    Payload(sc_proto::Error),
    /// ML-KEM input is malformed. ML-KEM の入力が不正。
    #[error("key encapsulation failed")]
    Kem,
    /// Wrong step, wrong size, or the exchange is closed. 手順や長さの違い、または終了済み。
    #[error("unexpected message")]
    Unexpected,
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
}
