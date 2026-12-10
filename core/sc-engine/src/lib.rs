//! The only API the apps call: contacts, sending, receiving, events.
//!
//! ```text
//!  app ──▶ Engine (async: connections, mailbox polling)
//!              └──▶ Core (sync: keys, ratchets, records, timers) ──▶ Store
//! ```
//!
//! `Core` decides what to send and what a received message means. `Engine`
//! only moves bytes and tells the app what changed.
//! `Core` が、何を送るか、受け取ったものが何を意味するかを決める。`Engine` はバイト列を
//! 運び、変わったことをアプリに伝えるだけ。

mod activity;
mod carrier;
mod core;
mod line;
mod net;
mod records;
mod runtime;

pub use crate::core::{
    BUNDLED_PUBLIC_MAILBOXES, Changes, ChatKind, ChatMessage, ContactInfo, Core,
    GROUP_NAME_MAX_BYTES, GroupInfo, INTRO_NOTE_MAX_BYTES, INVITES_MAX, INVITES_PER_CONTACT,
    InviteInfo, KxProgress, LOCAL_VOICE_MAX_SECS, LinkInfo, MemberInfo, MessageState, Mode,
    OFFERS_MAX, OFFERS_PER_CONTACT, OPERATOR_KEYS, OfferInfo, OfficialMailbox, Outgoing,
    OwnMailboxInfo, PASSCODE_TTL_SECS, QR_HELLO_TTL_SECS, READ_TTL_SECS, Receipts, Registration,
    ScanStep, SendTiming, ShownQr, TEXT_MAX_BYTES, UNREAD_TTL_SECS,
};
pub use activity::{Activity, Away, Inbox, Joining, LinkState, Outbound};
pub use carrier::{Carrier, CarrierStatus, FileRead, MeetStep};
pub use line::Lines;
pub use net::{Net, TorNet, call, read_packet, write_packet};
pub use records::{ContactId, GroupState, MediaType, Notice, Verify};
pub use runtime::{Engine, Enrol, Event, Listener, Tuning};

/// Why an engine call failed. 窓口の呼び出しが失敗した理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// Storage failed; includes the wipe and wrong-passcode cases.
    /// 保存の失敗。全削除とパスコードの誤りを含む。
    #[error(transparent)]
    Store(#[from] sc_store::Error),
    /// The key exchange stopped. 鍵交換が止まった。
    #[error(transparent)]
    Kx(sc_kx::Error),
    /// Tor or the link failed. Tor またはリンクの失敗。
    #[error(transparent)]
    Tor(#[from] sc_tor::Error),
    /// No such contact, or no exchange in progress. 連絡先がない、または交換が進行中でない。
    #[error("not found")]
    NotFound,
    /// The passcode shown or typed is not six digits. 番号が 6 桁の数字でない。
    #[error("invalid input")]
    Invalid,
    /// The mailbox refused or answered nonsense. 預かり役が断った、または応答が不正。
    #[error("mailbox refused")]
    Mailbox,
    /// The mailbox answers, and does not know this owner: the registration
    /// there is gone.
    /// 預かり役は応答するが、この持ち主を知らない。そこでの登録は、なくなっている。
    #[error("mailbox does not know the owner")]
    NotOwner,
    /// The user ended the wait for a registration at a public mailbox.
    /// 公開の預かり役への登録を待つのを、利用者がやめた。
    #[error("given up")]
    GivenUp,
    /// The mailbox takes no pairing with this code: it has an owner, or the
    /// code was used or is too old. The mailbox must be reset (spec 6.2).
    /// 預かり役が、この QR での組み合わせを受け付けない。持ち主がいる、QR が使用済み、または
    /// 古い。預かり役の初期化が要る（仕様 6.2）。
    #[error("mailbox takes no pairing")]
    NoPairing,
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
    /// The invitation's or the QR code's time has passed.
    /// 招待または QR の期限が過ぎている。
    #[error("expired")]
    Expired,
    /// The contact cannot be sent to yet: its first message has not come.
    /// まだこの相手には送れない。相手の最初の 1 通が届いていない。
    #[error("not ready")]
    NotReady,
    /// The current mode cannot do this (spec 18.4, 18.7). 今のモードでは行えない。
    #[error("not in this mode")]
    Mode,
    /// The engine stopped while the call waited for the network.
    /// 呼び出しがネットワークを待っている間に、窓口が止まった。
    #[error("stopped")]
    Stopped,
    /// A newer version of the app made this: this one has to be updated
    /// (spec 10).
    /// 新しい版のアプリが作ったもの。このアプリの更新が要る（仕様 10）。
    #[error("made by a newer version")]
    Newer,
}

impl From<sc_kx::Error> for Error {
    // Contact data of a newer version is not a failed exchange: the app
    // asks for an update (spec 10).
    // 新しい版の連絡先データは、交換の失敗ではない。アプリは更新を促す（仕様 10）。
    fn from(error: sc_kx::Error) -> Self {
        match error {
            sc_kx::Error::Payload(sc_proto::Error::Newer(_)) => Self::Newer,
            other => Self::Kx(other),
        }
    }
}
