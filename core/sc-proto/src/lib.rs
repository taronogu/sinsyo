//! Deterministic CBOR messages and fixed-size frames (spec 0, 5.4, 7.5, 8.2).
//!
//! Every byte layout that crosses a device boundary is defined here and
//! nowhere else.
//! 端末の外に出るバイト列の形は、全てここで決める。

mod codec;
mod contact;
mod frame;
mod message;
mod ops;
mod qr;

pub use contact::{ContactPayload, KEY_LEN, Mailbox, MailboxKind};
pub use frame::{
    BLOCK_LEN, BODY_MAX, BlockSize, Direction, FrameKind, MSG_TAG_LEN, message_tag, open_frame,
    seal_block, seal_frame, split_message,
};
pub use message::{
    Body, GROUP_ID_LEN, GroupRef, MEMBER_ID_LEN, MSG_ID_LEN, MediaKind, Message, MsgId,
};
pub use ops::{
    GroupId, GroupOp, GroupSeat, INTRO_ID_LEN, Intro, IntroBundle, IntroId, KNOWN_TAG_LEN,
    MemberId, SAS_NONCE_LEN, SasStep,
};
pub use qr::{INVITE_ID_LEN, Invite, QrHello, QrJoiner, QrKind, QrProgress, qr_split};
use sc_crypto::{NONCE_LEN, TAG_LEN};

/// Size of the index a deposit puts in front of each part of a message
/// (spec 6.4).
/// 預け入れが、メッセージの各部分の前に付ける番号の長さ（仕様 6.4）。
pub const DEPOSIT_INDEX_LEN: usize = 2;

/// Protocol version carried in every structure (spec 10).
/// 全ての構造に入れるプロトコルの版（仕様 10 章）。
pub const VERSION: u8 = 1;

/// Why bytes from outside were refused. 外から来たバイト列を拒んだ理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// Not valid CBOR for this structure. この構造の CBOR として正しくない。
    #[error("malformed data")]
    Malformed,
    /// Valid CBOR, but not the one deterministic encoding (spec 0).
    /// CBOR としては正しいが、決定的な符号化ではない（仕様 0 章）。
    #[error("non-canonical encoding")]
    NonCanonical,
    /// The peer runs a newer protocol; the app asks the user to update.
    /// 相手の版が新しい。アプリは更新を促す。
    #[error("newer protocol version {0}")]
    Newer(u64),
    /// A message kind this version does not handle. この版が扱わない種類。
    #[error("unsupported kind {0}")]
    Unsupported(u64),
    /// Body does not fit, or the block has the wrong size. 本体が収まらない、または塊の大きさが違う。
    #[error("wrong size")]
    Size,
    /// Frame failed authentication. 枠の認証に失敗した。
    #[error("frame rejected")]
    Auth,
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
}
