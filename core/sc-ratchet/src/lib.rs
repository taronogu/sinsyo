//! Double Ratchet with header encryption (spec 8.1), after Signal's
//! "The Double Ratchet Algorithm", section 4.
//!
//! ```text
//!  A (sends first)                               B
//!  DHs = new key, DHr = B's ratchet key          DHs = own ratchet key
//!  ── message 1: new DH key in an encrypted header ──▶  B steps its ratchet
//!  ◀── B's reply carries B's new DH key ──              A steps its ratchet
//! ```
//!
//! B cannot send until A's first message arrives, so A sends one right after
//! the key exchange.
//! B は A の最初のメッセージが届くまで送れない。A は鍵交換の直後に 1 通送る。

mod state;

pub use state::{HEADER_LEN, MAX_SKIP, Ratchet, SKIP_TTL_SECS};

/// Why a message was not produced or accepted. The state is unchanged after
/// any of these.
/// メッセージを作れなかった、または受け付けなかった理由。状態は変わらない。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// B has not yet received A's first message. B がまだ A の最初のメッセージを受け取っていない。
    #[error("no sending chain yet")]
    NotReady,
    /// No key opens this message: forged, corrupted, or a replay.
    /// どの鍵でも開けない。偽造、破損、または再送。
    #[error("message rejected")]
    Auth,
    /// The message would skip more keys than allowed. 飛ばす鍵が上限を超える。
    #[error("too many skipped messages")]
    Skip,
    /// The peer sent a low-order DH key. 相手の DH 公開鍵の位数が小さい。
    #[error("bad ratchet key")]
    Dh,
    /// Shorter than an encrypted header. 暗号化したヘッダーより短い。
    #[error("message too short")]
    Short,
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
}
