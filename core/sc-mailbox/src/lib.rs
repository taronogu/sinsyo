//! Mailbox protocol: requests, server state, box numbers (spec 6).
//!
//! Everything here is plain data in, plain data out. The mailbox app and the
//! engine carry the bytes over Tor.
//! ここにあるのは、データを受け取ってデータを返す処理だけ。Tor での運搬は、預かり専用
//! アプリと窓口の部品が行う。
//!
//! ```text
//!  sender ── PUT(box_id, blob) ──▶ mailbox ◀── LIST / GET / ACK ── owner
//!                                          ◀── BOX_ADD, AUTH_ADD/DEL (HMAC with MRK)
//! ```
//!
//! [`Mailbox`] serves one owner (spec 6.1 to 6.4), [`PublicMailbox`] many
//! (spec 6.5). Both keep the blobs themselves in a [`Blobs`].
//! [`Mailbox`] は持ち主 1 人用（仕様 6.1〜6.4）、[`PublicMailbox`] は多数用（仕様 6.5）。
//! どちらも、塊そのものは [`Blobs`] に置く。

mod blobs;
mod boxes;
mod directory;
mod parts;
mod public;
mod puzzle;
mod server;
mod strays;
mod wire;

pub use blobs::{BLOB_TTL_SECS, BOX_QUOTA_BYTES, Blobs, MAILBOX_QUOTA_BYTES, MemBlobs};
pub use boxes::{BOX_ID_LEN, BoxDirection, EPOCH_SECS, box_id, epoch_of, open_blob, seal_blob};
pub use directory::{
    DIRECTORY_MAX_BYTES, DIRECTORY_MAX_ENTRIES, Directory, Listed, Standing, is_onion,
};
pub use parts::{Joined, join_parts, seal_message};
pub use public::{
    CHALLENGE_TTL_SECS, Changes, DISK_DEPOSIT_PERCENT, DISK_REGISTER_PERCENT, Handled, Load,
    PublicMailbox, PublicSettings, REG_EFFORT, REG_EFFORT_MAX, Save, TENANT_BOXES_MAX,
    TENANT_IDLE_SECS, TENANT_QUOTA_BYTES,
};
pub use puzzle::{PUZZLE_NONCE_LEN, PUZZLE_SOLUTION_LEN, Puzzle};
pub use server::{BOX_TTL_SECS, Mailbox, PAIR_TTL_SECS, PairAuth, PairQr};
pub use strays::{STRAY_HOLD_SECS, STRAYS_MAX_BYTES};
pub use wire::{BoxId, Op, OwnerKey, Refusal, Reply, Request, TENANT_ID_LEN, TenantId};

/// Why bytes from the other side were refused. 相手から来たバイト列を拒んだ理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// Not a request or reply of this protocol. このプロトコルの要求や応答ではない。
    #[error("malformed mailbox message")]
    Malformed,
    /// A blob failed authentication. 塊の認証に失敗した。
    #[error("blob rejected")]
    Blob,
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
    /// A blob could not be kept. 塊を保管できなかった。
    #[error("blob not stored")]
    Storage,
}
