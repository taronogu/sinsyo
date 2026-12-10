//! Synchronous heart of the engine: no network, no clock of its own.
//! 窓口の同期の中心部分。ネットワークも自前の時計も持たない。

use std::collections::{BTreeMap, BTreeSet};

use sc_crypto::{DhSecret, Label, Secret};
use sc_kx::SAS_SYMBOLS;
use sc_mailbox::{BoxDirection, BoxId, OwnerKey, PairQr, TenantId};
use sc_proto::{Body, ContactPayload, Mailbox, MailboxKind, MemberId, Message, MsgId};
use sc_ratchet::Ratchet;
use sc_store::{RowId, Store, UnitEnd};
use sc_tor::{AuthKey, Carried, OnionKey};

use crate::Error;
use crate::records::{
    ContactId, ContactRecord, Flow, GroupRecord, Held, IntroRecord, InviteRecord, MediaType,
    MessageRecord, Notice, OwnMailbox, OwnMailboxes, Place, Queued, Route, SavedItem, Side, Verify,
    encode,
};

mod enroll;
mod group;
mod intro;
mod local;
mod media;
mod public;
#[cfg(test)]
mod sample;

use enroll::PendingKx;
pub use enroll::{InviteInfo, PASSCODE_TTL_SECS, QR_HELLO_TTL_SECS, ScanStep, ShownQr};
pub use group::{GROUP_NAME_MAX_BYTES, GroupInfo, INVITES_MAX, INVITES_PER_CONTACT, MemberInfo};
pub use intro::{INTRO_NOTE_MAX_BYTES, OFFERS_MAX, OFFERS_PER_CONTACT, OfferInfo};
pub use local::LOCAL_VOICE_MAX_SECS;
pub(crate) use public::owner_door;
pub use public::{BUNDLED_PUBLIC_MAILBOXES, OPERATOR_KEYS, OfficialMailbox, OwnMailboxInfo};

/// A read message disappears 30 minutes after it was first shown (spec 8.4).
/// 既読のメッセージは、最初に表示してから 30 分で消える。
pub const READ_TTL_SECS: u64 = 30 * 60;
/// An unread message disappears after 7 days (spec 8.4). 未読は 7 日で消える。
pub const UNREAD_TTL_SECS: u64 = 7 * 86_400;

const MAILBOXES_SETTING: &str = "mailboxes";
const TIMING_SETTING: &str = "send_timing";
const DESCRIPTORS_SETTING: &str = "descriptors";
const INVITES_SETTING: &str = "invites";
const INTROS_SETTING: &str = "intros";
const GROUPS_SETTING: &str = "groups";
const RECEIPTS_SETTING: &str = "receipts";
const DIRECTORY_SETTING: &str = "directory";
// Rows of their own: a queued picture or voice message, and a stored one.
// 専用の行。送出待ちの画像や音声と、保存した画像や音声。
const QUEUED_ROW: &str = "q/";
const MEDIA_ROW: &str = "m/";
/// Longest text of one message, in bytes: it still travels in small blocks.
/// メッセージ 1 通の文字の上限（バイト）。小さい塊で運べる長さ。
pub const TEXT_MAX_BYTES: usize = 6000;
const SEEN_MAX: usize = 256;
/// Mailboxes one side has at most, and takes from a contact at most. A
/// contact that named a thousand would make this device dial each of them.
/// 片方が持てる預かり役の数。連絡先から受け取る数の上限でもある。千個を知らせてくる連絡先が
/// いると、この端末は、その 1 つずつに接続を試すことになる。
pub const MAILBOXES_MAX: usize = 8;
const COUNTER_PER_SEC: u64 = 1000;
// Deposit keys registered ahead of time. A mailbox needs about a minute to
// publish a new key; with spares, a new contact can deposit at once.
// 前もって登録しておく預け入れ用の鍵の数。預かり役が新しい鍵を公開するには 1 分ほど
// かかる。予備があれば、新しい連絡先はすぐに預けられる。
const SPARE_KEYS: usize = 3;
const FINGERPRINT_BYTES: usize = 4;
// Boxes are polled from 7 days back to 1 day ahead (spec 6.3).
// 箱は 7 日前から 1 日先までを照会する。
const POLL_DAYS_BACK: u32 = 7;
const POLL_DAYS_AHEAD: u32 = 1;

/// How messages travel (spec 18.1). メッセージの運び方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Through Tor. Tor を通す。
    #[default]
    Internet,
    /// From device to device nearby, without the internet. 近くの端末から端末へ。インターネットを使わない。
    Local,
}

impl Mode {
    // The way of what is queued in this mode. このモードで送出待ちに入れるものが通る道。
    fn route(self) -> Route {
        match self {
            Self::Internet => Route::Internet,
            Self::Local => Route::Local,
        }
    }

    // Whether what waits on `route` leaves in this mode; in local mode an
    // envelope nobody took waits as well.
    // `route` で待っているものが、このモードで出るか。ローカルモードでは、まだ誰にも渡って
    // いない封筒も待っている。
    fn takes(self, route: Route) -> bool {
        match self {
            Self::Internet => route == Route::Internet,
            Self::Local => route != Route::Internet,
        }
    }
}

/// When a queued message leaves the device. 送出待ちのメッセージが、いつ端末を出るか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SendTiming {
    /// At once: the fastest delivery. すぐに。最も早く届く。
    #[default]
    AtOnce,
    /// After a random delay of at most this many seconds, chosen by the
    /// user, so that someone who watches the network cannot easily tie the
    /// sending to the arrival at the contact (spec 6.4).
    /// 利用者が選んだ秒数を上限とする、ランダムな時間差の後に。通信を見ている者が、送信と
    /// 相手への到着を結び付けにくくなる。
    Within(u32),
}

// The stored form: one byte for the kind, then the seconds. A lone `1` is
// the older "hidden" choice, which meant two minutes.
// 保存する形。種類の 1 バイトと、秒数。`1` だけのものは、以前の「隠す」で、2 分を意味した。
const TIMING_AT_ONCE: u8 = 0;
const TIMING_HIDDEN_V0: u8 = 1;
const TIMING_WITHIN: u8 = 2;
const HIDDEN_V0_SECS: u32 = 120;

impl SendTiming {
    fn from_stored(bytes: &[u8]) -> Self {
        match bytes {
            [TIMING_HIDDEN_V0] => Self::Within(HIDDEN_V0_SECS),
            [TIMING_WITHIN, secs @ ..] => match <[u8; 4]>::try_from(secs) {
                Ok(secs) => Self::Within(u32::from_be_bytes(secs)),
                Err(_) => Self::AtOnce,
            },
            _ => Self::AtOnce,
        }
    }

    fn stored(self) -> Vec<u8> {
        match self {
            Self::AtOnce => vec![TIMING_AT_ONCE],
            Self::Within(secs) => {
                let mut stored = vec![TIMING_WITHIN];
                stored.extend_from_slice(&secs.to_be_bytes());
                stored
            }
        }
    }
}

/// Whether this device tells senders that their messages arrived and were
/// read (spec 17).
/// 届いたこと、読んだことを、送り手に伝えるか（仕様 17 章）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Receipts {
    /// Tell them. 伝える。
    #[default]
    Returned,
    /// Say nothing: senders see "sent" at most. 伝えない。送り手には「送出済」までしか出ない。
    Withheld,
}

/// What a chat line holds. トークの 1 行の中身の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatKind {
    /// Text. 文字。
    Text,
    /// A picture; fetch it with [`Core::media`]. 画像。`media` で取り出す。
    Image,
    /// A voice message; fetch it with [`Core::media`]. 音声。`media` で取り出す。
    Voice,
}

/// Where a message stands, as shown in the chat (spec 17). 画面に出す受領の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageState {
    /// Outgoing, still on this device. 送信: まだ端末を出ていない。
    Waiting,
    /// Outgoing, at a mailbox or confirmed by the peer's link. 送信: 送出済み。
    Sent,
    /// Outgoing, on the peer's device. 送信: 相手の端末に届いた。
    Delivered,
    /// Outgoing, shown to the peer. 送信: 相手が表示した。
    Read,
    /// Incoming, not shown yet. 受信: 未読。
    Unread,
    /// Incoming, shown. 受信: 表示済み。
    Seen,
}

/// One line of a chat. トークの 1 行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    /// Message id. msg_id。
    pub id: MsgId,
    /// True when this device sent it. この端末が送ったものなら真。
    pub outgoing: bool,
    /// The text. 本文。
    pub text: String,
    /// Created or received at. 作成または受信の時刻。
    pub at: u64,
    /// Delivery state. 受領の状態。
    pub state: MessageState,
    /// When it will be erased. 消える時刻。
    pub erase_at: u64,
    /// Text, picture or voice. 文字、画像、音声のどれか。
    pub kind: ChatKind,
    /// Size of the picture or voice data. 画像や音声のデータの大きさ。
    pub media_bytes: u32,
    /// Length of a voice message in seconds. 音声の長さ（秒）。
    pub seconds: u16,
    /// Group chat, incoming: who sent it. グループの受信: 送ったメンバー。
    pub member: Option<MemberId>,
    /// Group chat, outgoing: members it has left for, and members in all.
    /// グループの送信: 送出できた人数と、送る相手の人数。
    pub reached: (u8, u8),
    /// Group chat: not a message, but what changed about `member`.
    /// グループ: メッセージではなく、`member` について変わったこと。
    pub notice: Option<Notice>,
}

/// What the contact list shows. 連絡先の一覧に出す内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactInfo {
    /// Contact id. 連絡先の番号。
    pub id: ContactId,
    /// Local name. この端末での呼び名。
    pub label: String,
    /// `a3f9:07c2` style fingerprint (spec 4.2). 指紋。
    pub fingerprint: String,
    /// Emoji indices. 絵記号の番号。
    pub sas: [u8; SAS_SYMBOLS],
    /// Unread incoming messages. 未読の数。
    pub unread: usize,
    /// False while B waits for A's first message. A の最初の 1 通を待つ間は偽。
    pub can_send: bool,
    /// How far the keys were checked (spec 14.1). 確認の段階。
    pub verify: Verify,
    /// False until the emoji of an introduced contact exist; `sas` means
    /// nothing before.
    /// 紹介で登録した連絡先の絵記号ができるまでは偽。それまで `sas` に意味はない。
    pub sas_ready: bool,
    /// True when nothing from this contact can be read any more: it has to
    /// be registered again (spec 8.1).
    /// この連絡先からのものを、もう読めないときに真。登録し直すしかない（仕様 8.1）。
    pub receive_broken: bool,
    /// True when the contact sent what only a newer version reads: this app
    /// has to be updated (spec 10).
    /// 連絡先が、新しい版でしか読めないものを送ってきたときに真。このアプリの更新が要る
    /// （仕様 10）。
    pub peer_newer: bool,
}

/// What a mailbox of mine must know. 自分の預かり役に伝えておく内容。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Registration {
    /// Boxes that accept deposits (spec 6.3). 預け入れを受け付ける箱。
    pub boxes: BTreeSet<BoxId>,
    /// Public keys that may deposit. 預け入れを許す公開鍵。
    pub keys: BTreeSet<[u8; 32]>,
    /// Public keys to revoke. 取り消す公開鍵。
    pub retired: Vec<[u8; 32]>,
    /// Boxes to take back; public mailboxes only (spec 6.5.2).
    /// 取り消す箱。公開の預かり役だけで使う（仕様 6.5.2）。
    pub dropped: Vec<BoxId>,
}

/// A mailbox of a contact with the box to deposit into there.
/// 連絡先の預かり役と、そこで預け入れる箱。
pub type Target = (Mailbox, BoxId);

/// Result of feeding one key-exchange message. 鍵交換のメッセージを 1 つ渡した結果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct KxProgress {
    /// Messages to send to the peer, in order. 相手に送るメッセージ。
    pub send: Vec<Vec<u8>>,
    /// Emoji to compare, once the exchange is complete. 完了したら、照合する絵記号。
    pub sas: Option<[u8; SAS_SYMBOLS]>,
}

/// An encrypted message ready to leave. 送出できる、暗号化済みのメッセージ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// Message id, to report back with [`Core::mark_sent`]. `mark_sent` に渡す番号。
    pub msg_id: MsgId,
    /// Ratchet ciphertext. ラチェットの暗号文。
    pub ciphertext: Vec<u8>,
}

/// What a received message changed. 受け取ったメッセージで変わったもの。
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Changes {
    /// Chats with something new: contacts and group chats. 中身が変わったトーク。連絡先とグループ。
    pub chats: Vec<ContactId>,
    /// The contact list, the groups or the introductions changed.
    /// 連絡先の一覧、グループ、紹介のどれかが変わった。
    pub roster: bool,
    /// Something was queued to send. 送るものができた。
    pub queued: bool,
}

impl Changes {
    /// True when anything changed. 何か変わっていれば真。
    pub fn any(&self) -> bool {
        self.roster || self.queued || !self.chats.is_empty()
    }
}

/// What a link needs to reach one contact. 連絡先 1 人とつながるために要るもの。
pub struct LinkInfo {
    /// True when this side dials; false when it hosts. 接続を始める側なら真。
    pub dials: bool,
    /// Contact secret. 連絡先の秘密。
    pub crs: Secret,
    /// My onion for this contact. この相手専用の自分のオニオン。
    pub my_onion: OnionKey,
    /// The contact's onion for me. 相手が自分のために作ったオニオン。
    pub peer_onion: String,
    /// My key to find the contact's onion. 相手のオニオンを発見するための自分の鍵。
    pub my_auth: AuthKey,
    /// The contact's key, allowed on my onion. 自分のオニオンで許可する相手の鍵。
    pub peer_auth_pk: [u8; 32],
    /// What my onion carried over from earlier runs. 自分のオニオンが、以前の起動から持ち越したもの。
    pub carried: Vec<Carried>,
}

/// Keys, ratchets, records and timers. 鍵、ラチェット、記録、消去の時計。
pub struct Core {
    store: Store,
    contacts: BTreeMap<ContactId, ContactRecord>,
    mailboxes: OwnMailboxes,
    timing: SendTiming,
    /// Descriptors of the onion services this device connects to, by address.
    /// この端末が接続するオニオンサービスの記述子（アドレスごと）。
    descriptors: Vec<SavedItem>,
    kx: Option<PendingKx>,
    invites: Vec<InviteRecord>,
    intros: Vec<IntroRecord>,
    groups: Vec<GroupRecord>,
    receipts: Receipts,
    mode: Mode,
    /// Keys whose signature makes a list of public mailboxes the operator's.
    /// 公開の預かり役の一覧を、運営者のものと認める署名の鍵。
    operator_keys: Vec<[u8; sc_crypto::SIGN_PK_LEN]>,
    /// The newest list taken (spec 6.5.6). 受け取った中で最新の一覧。
    directory: Option<sc_mailbox::Directory>,
}

impl Core {
    /// Loads everything from an open store. 開いた保存から全てを読み込む。
    pub fn new(store: Store) -> Result<Self, Error> {
        let mut core = Self {
            store,
            contacts: BTreeMap::new(),
            mailboxes: OwnMailboxes::default(),
            timing: SendTiming::default(),
            descriptors: Vec::new(),
            kx: None,
            invites: Vec::new(),
            intros: Vec::new(),
            groups: Vec::new(),
            receipts: Receipts::default(),
            mode: Mode::default(),
            operator_keys: OPERATOR_KEYS.to_vec(),
            directory: None,
        };
        core.reload()?;

        Ok(core)
    }

    // Reads what the store holds into memory. 保存にあるものを、メモリーに読み込む。
    fn reload(&mut self) -> Result<(), Error> {
        let store = &self.store;
        let mut contacts = BTreeMap::new();
        for (id, bytes) in store.contacts()? {
            let record = minicbor::decode(&bytes).map_err(|_| sc_store::Error::Corrupt)?;
            contacts.insert(id, record);
        }

        let mailboxes = match store.setting(MAILBOXES_SETTING)? {
            Some(bytes) => minicbor::decode(&bytes).map_err(|_| sc_store::Error::Corrupt)?,
            None => OwnMailboxes::default(),
        };
        let timing = store
            .setting(TIMING_SETTING)?
            .map_or(SendTiming::default(), |bytes| {
                SendTiming::from_stored(&bytes)
            });

        let descriptors = match store.setting(DESCRIPTORS_SETTING)? {
            Some(bytes) => minicbor::decode(&bytes).map_err(|_| sc_store::Error::Corrupt)?,
            None => Vec::new(),
        };

        let invites = stored_list(store, INVITES_SETTING)?;
        let intros = stored_list(store, INTROS_SETTING)?;
        let groups = stored_list(store, GROUPS_SETTING)?;
        let receipts = match store
            .setting(RECEIPTS_SETTING)?
            .as_deref()
            .map(Vec::as_slice)
        {
            Some([1]) => Receipts::Withheld,
            _ => Receipts::Returned,
        };

        self.directory = self.stored_directory(store)?;
        self.contacts = contacts;
        self.mailboxes = mailboxes;
        self.timing = timing;
        self.descriptors = descriptors;
        self.invites = invites;
        self.intros = intros;
        self.groups = groups;
        self.receipts = receipts;

        Ok(())
    }

    /// Runs `steps` as one unit: what they store takes effect together or
    /// not at all, and memory never runs ahead of the store. A message whose
    /// storing failed half way would otherwise count as a repeat when it
    /// comes again, and be lost.
    ///
    /// ```text
    ///  steps ok   -> one commit
    ///  steps fail -> store rolled back, memory read back from the store
    /// ```
    /// `steps` を 1 つの単位として実行する。保存は全部が反映されるか、1 つも反映されないかで、
    /// メモリーが保存より先に進むことはない。そうしないと、途中で保存に失敗したメッセージが、
    /// 次に届いたときに重複として扱われ、失われる。
    fn whole<T>(&mut self, steps: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        // Inside a unit already: its end decides. 既に単位の中。外側の終わりで決まる。
        if self.store.in_unit() {
            return steps(self);
        }

        self.store.begin_unit()?;
        let done = steps(self);
        let end = match done {
            Ok(_) => UnitEnd::Keep,
            Err(_) => UnitEnd::Drop,
        };
        let kept = self.store.end_unit(end);
        if done.is_ok() && kept.is_ok() {
            return done;
        }

        self.reload()?;
        kept?;
        done
    }

    /// How messages travel now. 今の、メッセージの運び方。
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Sets how messages travel, before anything is sent. 何かを送る前に、運び方を決める。
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Whether arrival and reading are reported to senders. 受領と既読を送り手に伝えるか。
    pub fn receipts(&self) -> Receipts {
        self.receipts
    }

    /// Changes whether arrival and reading are reported. 受領と既読を伝えるかを変える。
    pub fn set_receipts(&mut self, receipts: Receipts) -> Result<(), Error> {
        let stored = [u8::from(receipts == Receipts::Withheld)];
        let batch = self.store.batch()?;
        batch.put_setting(RECEIPTS_SETTING, &stored)?;
        batch.commit()?;
        self.receipts = receipts;

        Ok(())
    }

    /// The store, for settings the app changes directly. アプリが直接変える設定のための保存。
    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    /// When deposits leave. 預け入れを行う時機。
    pub fn send_timing(&self) -> SendTiming {
        self.timing
    }

    /// Changes when deposits leave. 預け入れを行う時機を変える。
    pub fn set_send_timing(&mut self, timing: SendTiming) -> Result<(), Error> {
        let batch = self.store.batch()?;
        batch.put_setting(TIMING_SETTING, &timing.stored())?;
        batch.commit()?;
        self.timing = timing;

        Ok(())
    }

    // ---- contacts and messages ----

    /// The contact list. 連絡先の一覧。
    pub fn contacts(&self) -> Result<Vec<ContactInfo>, Error> {
        self.contacts
            .iter()
            .map(|(id, record)| self.contact_info(*id, record))
            .collect()
    }

    fn contact_info(&self, id: ContactId, record: &ContactRecord) -> Result<ContactInfo, Error> {
        let unread = self
            .records(id)?
            .iter()
            .filter(|(_, message)| is_unread(message))
            .count();
        let ratchet = Ratchet::from_bytes(&record.ratchet).ok_or(sc_store::Error::Corrupt)?;

        Ok(ContactInfo {
            id,
            label: record.label.clone(),
            fingerprint: fingerprint(&record.crs),
            sas: record.sas,
            unread,
            can_send: ratchet.can_send(),
            verify: record.verify,
            sas_ready: record.sas_prep.is_none(),
            receive_broken: record.receive_broken,
            peer_newer: record.peer_version > u64::from(sc_proto::VERSION),
        })
    }

    /// Changes the name the user gave a contact. 利用者が連絡先に付けた名前を変える。
    pub fn rename_contact(&mut self, contact: ContactId, label: &str) -> Result<(), Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        record.label = label.to_owned();

        self.save_contact(contact)
    }

    /// The two users compared the stored emoji face to face and they match
    /// (spec 14.1).
    /// 2 人が対面で、保存した絵記号を照合し、一致した（仕様 14.1）。
    pub fn verify_contact(&mut self, contact: ContactId) -> Result<(), Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        if record.sas_prep.is_some() {
            return Err(Error::NotFound);
        }
        record.verify = Verify::InPerson;

        self.save_contact(contact)
    }

    /// The chat with one contact. 連絡先 1 人とのトーク。
    pub fn messages(&self, contact: ContactId) -> Result<Vec<ChatMessage>, Error> {
        Ok(self
            .records(contact)?
            .iter()
            .map(|(_, record)| chat_message(record))
            .collect())
    }

    /// Removes a contact and its messages. 連絡先と、そのメッセージを消す。
    pub fn delete_contact(&mut self, contact: ContactId, now: u64) -> Result<(), Error> {
        self.whole(|core| core.delete_contact_steps(contact, now))
    }

    fn delete_contact_steps(&mut self, contact: ContactId, now: u64) -> Result<(), Error> {
        self.drop_from_own_groups(contact)?;
        self.drop_unsent_targets(contact, now)?;
        self.drop_public_boxes(contact)?;
        let media = self.media_rows(contact)?;
        let record = self.contacts.remove(&contact).ok_or(Error::NotFound)?;
        self.drop_unused_descriptors();
        self.forget_in_groups(contact);
        let batch = self.store.batch()?;
        batch.delete_contact(contact)?;
        batch.delete_settings(&queued_prefix(contact))?;
        for name in media {
            batch.delete_setting(&name)?;
        }
        batch.put_setting(DESCRIPTORS_SETTING, &encode(&self.descriptors))?;
        batch.put_setting(GROUPS_SETTING, &encode(&self.groups))?;
        batch.put_setting(INTROS_SETTING, &encode(&self.intros))?;
        batch.commit()?;

        match record.deposit_sk {
            Some(secret) => self.retire(&AuthKey::from_bytes(secret)),
            None => Ok(()),
        }
    }

    /// Queues a text message. 文字のメッセージを送る準備をする。
    pub fn send_text(&mut self, contact: ContactId, text: &str, now: u64) -> Result<MsgId, Error> {
        self.whole(|core| core.send_text_steps(contact, text, now))
    }

    fn send_text_steps(
        &mut self,
        contact: ContactId,
        text: &str,
        now: u64,
    ) -> Result<MsgId, Error> {
        if text.len() > TEXT_MAX_BYTES {
            return Err(Error::Invalid);
        }
        let message = Message {
            id: random_msg_id()?,
            body: Body::Text(text.to_owned()),
            group: None,
        };
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        queue(record, &message, self.mode.route())?;

        let row = outgoing_row(message.id, text, now);
        self.save(contact, &[row])?;
        Ok(message.id)
    }

    /// Sends the same text to each of the contacts as a message of its own
    /// (spec 16). Nothing marks it as sent to many.
    /// 同じ文面を、連絡先ごとに別のメッセージとして送る（仕様 16 章）。一斉送信の印は付けない。
    pub fn broadcast(&mut self, contacts: &[ContactId], text: &str, now: u64) -> Result<(), Error> {
        self.whole(|core| core.broadcast_steps(contacts, text, now))
    }

    fn broadcast_steps(
        &mut self,
        contacts: &[ContactId],
        text: &str,
        now: u64,
    ) -> Result<(), Error> {
        if contacts.iter().any(|id| !self.contacts.contains_key(id)) {
            return Err(Error::NotFound);
        }
        for contact in contacts {
            self.send_text(*contact, text, now)?;
        }

        Ok(())
    }

    /// The messages waiting to leave for `contact`, oldest first.
    /// `contact` 宛ての送出待ちのメッセージ。古い順。
    pub fn queued(&self, contact: ContactId) -> Vec<MsgId> {
        let Some(record) = self.contacts.get(&contact) else {
            return Vec::new();
        };

        // What was sent in the other mode waits for that mode (spec 18.1).
        // 別のモードで送ったものは、そのモードに戻るまで待つ。
        let route = self.mode.route();
        let mine = record.outbox.iter().filter(|queued| queued.route == route);

        mine.map(|queued| queued.msg_id).collect()
    }

    /// When the delay drawn for queued message `id` ends, if one was drawn.
    /// 送出待ちのメッセージ `id` について引いた時間差が終わる時刻。引いていなければ `None`。
    pub fn leaves_at(&self, id: &MsgId) -> Option<u64> {
        let queued = self.contacts.values().flat_map(|record| &record.outbox);

        queued
            .filter(|queued| queued.msg_id == *id)
            .find_map(|queued| queued.leaves_at)
    }

    /// Keeps the end of the delay with the queued message: drawn again at
    /// each start, a message would hardly ever leave an app that is opened
    /// for a moment at a time.
    /// 時間差の終わりを、送出待ちのメッセージと一緒に保存する。起動のたびに引き直すと、
    /// 短く開く使い方では、ほぼ出ない。
    pub fn set_leaves_at(&mut self, id: &MsgId, at: u64) -> Result<(), Error> {
        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
            let mut changed = false;
            for queued in record.outbox.iter_mut().filter(|q| q.msg_id == *id) {
                changed |= queued.leaves_at != Some(at);
                queued.leaves_at = Some(at);
            }
            if changed {
                self.save_contact(contact)?;
            }
        }

        Ok(())
    }

    /// Keeps `drawn` as the end of the delay of queued message `id` unless
    /// one is kept already, and returns the one that is kept. In one step:
    /// two that ask at the same moment get the same time.
    /// 送出待ちのメッセージ `id` の時間差の終わりとして `drawn` を保存し、保存してある時刻を返す。
    /// 既にあれば変えない。1 回の操作なので、同時に尋ねた 2 者が、同じ時刻を受け取る。
    pub fn keep_leaves_at(&mut self, id: &MsgId, drawn: u64) -> Result<u64, Error> {
        if let Some(kept) = self.leaves_at(id) {
            return Ok(kept);
        }
        self.set_leaves_at(id, drawn)?;

        Ok(drawn)
    }

    /// Whether anything waits for `contact`: queued, or held back until the
    /// contact's first message has come.
    /// `contact` 宛てに待っているものがあるか。送出待ちのものと、相手の最初の 1 通が届くまで
    /// 止めてあるもの。
    pub fn owes(&self, contact: ContactId) -> bool {
        let held = |record: &ContactRecord| !record.waiting.is_empty();

        !self.queued(contact).is_empty() || self.contacts.get(&contact).is_some_and(held)
    }

    /// Whether a line the user wrote still waits here to leave in this mode,
    /// delayed or not. What the app sends on its own (receipts) is no line.
    /// 利用者が書いた行で、今のモードで出るのを、この端末で待っているものがあるか（時間差の分を
    /// 含む）。アプリが自分で送るもの（受け取りの知らせなど）は、数えない。
    pub fn unsent(&self) -> bool {
        let leaves = |queued: &Queued| queued.written && self.mode.takes(queued.route);
        let waits = |record: &ContactRecord| {
            record.outbox.iter().any(leaves) || record.waiting.iter().any(held_written)
        };

        self.contacts.values().any(waits)
    }

    /// The ciphertext of one queued message. 送出待ちのメッセージ 1 通の暗号文。
    pub fn outgoing(&self, contact: ContactId, msg_id: &MsgId) -> Option<Outgoing> {
        let record = self.contacts.get(&contact)?;
        let queued = record
            .outbox
            .iter()
            .find(|queued| queued.msg_id == *msg_id)?;
        let ciphertext = match queued.place {
            Place::Inline => queued.ciphertext.clone(),
            Place::OwnRow => {
                let row = self.store.setting(&queued_row(contact, msg_id)).ok()??;
                row.to_vec()
            }
        };

        Some(Outgoing {
            msg_id: *msg_id,
            ciphertext,
        })
    }

    /// Takes a queued message off the queue when its ciphertext is gone from
    /// the store: it can never leave, and would keep the ones behind it
    /// waiting. True when it was taken off.
    /// 送出待ちのメッセージの暗号文が保存から消えていたら、送出待ちから外す。もう出せず、
    /// 後ろのメッセージを待たせ続けるため。外したら真。
    pub fn drop_if_lost(&mut self, contact: ContactId, msg_id: &MsgId) -> Result<bool, Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        let in_own_row = record
            .outbox
            .iter()
            .any(|queued| queued.msg_id == *msg_id && queued.place == Place::OwnRow);
        // A row that cannot be read is not a row that is gone.
        // 読めない行は、消えた行ではない。
        let row = queued_row(contact, msg_id);
        if !in_own_row || self.store.setting(&row)?.is_some() {
            return Ok(false);
        }

        record.outbox.retain(|queued| queued.msg_id != *msg_id);
        let batch = self.store.batch()?;
        batch.put_contact(contact, &encode(&*record))?;
        batch.commit()?;

        Ok(true)
    }

    /// The message is at a mailbox, or the peer's link confirmed it.
    /// メッセージが預かり役に入った、または相手のリンクが受け取りを確認した。
    pub fn mark_sent(&mut self, contact: ContactId, msg_id: &MsgId) -> Result<(), Error> {
        self.whole(|core| core.mark_sent_steps(contact, msg_id))
    }

    fn mark_sent_steps(&mut self, contact: ContactId, msg_id: &MsgId) -> Result<(), Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        let own_row = record
            .outbox
            .iter()
            .any(|queued| queued.msg_id == *msg_id && queued.place == Place::OwnRow);
        record.outbox.retain(|queued| queued.msg_id != *msg_id);

        let mut changed = Vec::new();
        for (_, mut row) in self.records(contact)? {
            if row.msg_id == *msg_id && row.flow == Flow::Outgoing && !row.sent {
                row.sent = true;
                changed.push(row);
            }
        }
        self.save(contact, &changed)?;
        if own_row {
            let batch = self.store.batch()?;
            batch.delete_setting(&queued_row(contact, msg_id))?;
            batch.commit()?;
        }

        self.group_mark(contact, &[*msg_id], group::Step::Sent, 0)?;

        Ok(())
    }

    /// Handles one ratchet ciphertext from `contact` and says what changed.
    /// `contact` からのラチェットの暗号文を 1 つ処理し、変わったものを返す。
    pub fn receive(
        &mut self,
        contact: ContactId,
        ciphertext: &[u8],
        now: u64,
    ) -> Result<Changes, Error> {
        self.whole(|core| core.receive_steps(contact, ciphertext, now))
    }

    fn receive_steps(
        &mut self,
        contact: ContactId,
        ciphertext: &[u8],
        now: u64,
    ) -> Result<Changes, Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        let mut ratchet = Ratchet::from_bytes(&record.ratchet).ok_or(sc_store::Error::Corrupt)?;
        // Keys of messages that never came are kept 7 days (spec 8.1).
        // 届かなかったメッセージの鍵は、7 日だけ持つ（仕様 8.1）。
        ratchet.expire(now);
        // A replay or a forgery changes nothing; report "no change" rather than fail the link.
        // 再送や偽造では何も変わらない。リンクを落とさず「変化なし」と返す。
        let plain = match ratchet.decrypt(now, ciphertext) {
            Ok(plain) => plain,
            // Only the contact can make this one: the header opened. Every
            // later message fails the same way, so the user is told.
            // これを作れるのは連絡先だけ（ヘッダーは開けた）。以後のメッセージも同じように
            // 失敗するので、利用者に知らせる。
            Err(sc_ratchet::Error::Skip) => return self.note_broken(contact),
            Err(error) => {
                log::info!("receive: not accepted: {error}");
                return Ok(Changes::default());
            }
        };
        record.ratchet = ratchet.to_bytes().to_vec();
        record.receive_broken = false;
        let parsed = Message::from_bytes(&plain);
        let newer_seen = note_version(&mut record.peer_version, &parsed);
        let was_waiting = !record.waiting.is_empty();
        flush_waiting(record, self.mode.route())?;
        // The ratchet moved: it is stored even when the message does nothing.
        // ラチェットが進んだ。メッセージが何も変えなくても、保存する。
        self.save_contact(contact)?;

        let mut changes = match parsed {
            Ok(message) => self.apply(contact, message, now)?,
            // Not for this version: keep the ratchet in step, show no line.
            // この版では扱えない。ラチェットだけ進め、行は出さない。
            Err(_) => Changes::default(),
        };
        changes.queued |= was_waiting;
        // The first message from A lets B send, and a contact on a newer
        // version is marked: the list shows both.
        // A からの最初の 1 通で、B が送れるようになる。版が新しい連絡先には印が付く。
        // どちらも一覧に出る。
        changes.roster |= was_waiting || newer_seen;

        Ok(changes)
    }

    /// Marks that nothing from `contact` can be read; the list shows it.
    /// `contact` からのものを読めないことを記録する。一覧に出る。
    fn note_broken(&mut self, contact: ContactId) -> Result<Changes, Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        if record.receive_broken {
            return Ok(Changes::default());
        }
        log::warn!("receive: more messages are missing than can be skipped");
        record.receive_broken = true;
        self.save_contact(contact)?;

        Ok(Changes {
            roster: true,
            ..Changes::default()
        })
    }

    fn apply(&mut self, contact: ContactId, message: Message, now: u64) -> Result<Changes, Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        if record.seen.iter().any(|id| **id == message.id) {
            return Ok(Changes::default());
        }
        record.seen.push(message.id.into());
        if record.seen.len() > SEEN_MAX {
            record.seen.remove(0);
        }
        self.save_contact(contact)?;
        if let Some(group) = &message.group {
            return self.group_message(contact, group.clone(), message, now);
        }

        match message.body {
            Body::Text(text) => {
                self.acknowledge(contact, message.id)?;
                self.save(contact, &[incoming(message.id, text, now)])?;
                Ok(chat_changed(contact))
            }
            Body::Voice(padded) => {
                self.take_media(contact, message.id, MediaType::Voice, &padded, None, now)
            }
            Body::Image(padded) => {
                self.take_media(contact, message.id, MediaType::Image, &padded, None, now)
            }
            Body::Receipt(ids) => self.on_report(contact, &ids, Report::Arrived, now),
            Body::Read(ids) => self.on_report(contact, &ids, Report::Read, now),
            Body::MailboxUpdate(list) => {
                let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
                record.peer_mailboxes = bounded(list);
                self.save_contact(contact)?;
                Ok(Changes::default())
            }
            Body::Intro(step) => self.on_intro(contact, step, now),
            Body::Group(op) => self.on_group(contact, op, now),
            Body::Sas(step) => self.on_sas(contact, step),
        }
    }

    /// Tells the sender that `msg_id` arrived, unless the user withholds
    /// that.
    /// `msg_id` が届いたことを送り手に伝える。利用者が伝えない設定にしていれば、伝えない。
    fn acknowledge(&mut self, contact: ContactId, msg_id: MsgId) -> Result<(), Error> {
        if self.receipts == Receipts::Withheld {
            return Ok(());
        }
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;

        queue(
            record,
            &control(Body::Receipt(vec![msg_id]))?,
            self.mode.route(),
        )
    }

    fn on_report(
        &mut self,
        contact: ContactId,
        ids: &[MsgId],
        report: Report,
        now: u64,
    ) -> Result<Changes, Error> {
        let mut changed = Vec::new();
        for (_, mut row) in self.records(contact)? {
            if row.flow != Flow::Outgoing || !ids.contains(&row.msg_id) {
                continue;
            }
            row.sent = true;
            row.delivered = true;
            if report == Report::Read {
                row.read_at.get_or_insert(now);
            }
            changed.push(row);
        }
        let mut changes = Changes::default();
        if !changed.is_empty() {
            self.save(contact, &changed)?;
            changes.chats.push(contact);
        }
        let groups = self.group_mark(contact, ids, group::Step::Delivered, now)?;
        changes.chats.extend(groups);

        Ok(changes)
    }

    /// The chat is on screen: mark incoming messages as shown and tell the peer.
    /// トークを表示した。受信したメッセージを表示済みにし、相手に既読を送る。
    pub fn mark_read(&mut self, contact: ContactId, now: u64) -> Result<bool, Error> {
        self.whole(|core| core.mark_read_steps(contact, now))
    }

    fn mark_read_steps(&mut self, contact: ContactId, now: u64) -> Result<bool, Error> {
        let mut changed = Vec::new();
        for (_, mut row) in self.records(contact)? {
            // A voice message counts as read when it is first played (spec 8.4).
            // 音声は、最初に再生したときに既読とする（仕様 8.4）。
            if is_unread(&row) && !is_voice(&row) {
                row.read_at = Some(now);
                row.read_reported = true;
                changed.push(row);
            }
        }
        if changed.is_empty() {
            return Ok(false);
        }

        let ids = changed.iter().map(|row| row.msg_id).collect();
        if self.receipts == Receipts::Returned {
            let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
            queue(record, &control(Body::Read(ids))?, self.mode.route())?;
        }
        self.save(contact, &changed)?;
        Ok(true)
    }

    /// Takes back a message of one's own that has not left the device: what
    /// is queued, what waits for the ratchet and the chat line go together.
    /// False when it has left already, is not there, or belongs to a group.
    /// まだ端末を出ていない自分のメッセージを取り消す。送出待ち、ラチェット待ちの平文、
    /// トークの行を一緒に消す。もう出ていた、見つからない、グループのものなら偽。
    pub fn take_back(&mut self, contact: ContactId, msg_id: &MsgId) -> Result<bool, Error> {
        let rows = self.records(contact)?;
        let found = rows.into_iter().find(|(_, row)| row.msg_id == *msg_id);
        let Some((row_id, row)) = found else {
            return Ok(false);
        };
        let still_here = matches!(row.flow, Flow::Outgoing) && !row.sent;
        if !still_here || !self.contacts.contains_key(&contact) {
            return Ok(false);
        }

        // The queue first: a stop half-way leaves a line that can be taken
        // back again, not a message that leaves without its line.
        // 先に送出待ちを消す。途中で止まっても、残るのは取り消し直せる行で、行のないまま
        // 出ていくメッセージではない。
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        record.outbox.retain(|queued| queued.msg_id != *msg_id);
        self.save_contact(contact)?;
        self.drop_waiting(&[*msg_id])?;

        let batch = self.store.batch()?;
        batch.delete_message(row_id)?;
        if row.media.is_some() {
            batch.delete_setting(&media_row(contact, &row.msg_id))?;
        }
        batch.commit()?;

        Ok(true)
    }

    /// Erases what has expired (spec 8.4). Returns the contacts whose chat changed.
    /// 期限の来たものを消す（仕様 8.4）。トークが変わった連絡先を返す。
    pub fn tick(&mut self, now: u64) -> Result<Vec<ContactId>, Error> {
        // Remember how far the clock got, so a restart does not rewind it.
        // 時計がどこまで進んだかを覚えておく。再起動で戻らないようにする。
        match self.mode {
            Mode::Internet => self.store.record_time(now)?,
            // The device's own clock is recorded apart (spec 18.2). 端末の時計は、別に記録する。
            Mode::Local => self.store.record_local_time(now)?,
        }

        let mut touched = Vec::new();
        let mut erased = Vec::new();
        let mut chats: Vec<ContactId> = self.contacts.keys().copied().collect();
        chats.extend(self.groups.iter().map(|group| group.chat));
        for chat in chats {
            let expired: Vec<(RowId, MessageRecord)> = self
                .records(chat)?
                .into_iter()
                .filter(|(_, row)| erase_at(row) <= now)
                .collect();
            if expired.is_empty() {
                continue;
            }

            // The queue first, as in `take_back`: a stop half-way must not
            // leave a message that goes out without its line.
            // 先に送出待ちを消す（`take_back` と同じ）。途中で止まっても、行のないまま出ていく
            // メッセージを残さない。
            let gone: Vec<MsgId> = expired.iter().map(|(_, row)| row.msg_id).collect();
            self.drop_outbox(&gone)?;

            let batch = self.store.batch()?;
            for (row_id, row) in expired {
                batch.delete_message(row_id)?;
                if row.media.is_some() {
                    batch.delete_setting(&media_row(chat, &row.msg_id))?;
                }
                erased.push(row.msg_id);
            }
            batch.commit()?;
            touched.push(chat);
        }
        self.drop_waiting(&erased)?;
        self.age_waiting(now)?;
        self.expire_skipped(now)?;
        self.expire_enrolments(now)?;

        Ok(touched)
    }

    /// Takes the messages `gone` out of what is queued, with the rows that
    /// hold a queued picture or voice message: their chat lines are being
    /// erased, so they must not leave later (spec 8.4).
    /// メッセージ `gone` を送出待ちから外し、送出待ちの画像や音声の行も消す。トークの行を
    /// 消すので、後から送り出してはならない（仕様 8.4）。
    fn drop_outbox(&mut self, gone: &[MsgId]) -> Result<(), Error> {
        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
            let (dropped, kept): (Vec<Queued>, Vec<Queued>) = std::mem::take(&mut record.outbox)
                .into_iter()
                .partition(|queued| gone.contains(&queued.msg_id));
            record.outbox = kept;
            if dropped.is_empty() {
                continue;
            }

            let batch = self.store.batch()?;
            batch.put_contact(contact, &encode(&*record))?;
            for queued in dropped.iter().filter(|q| q.place == Place::OwnRow) {
                batch.delete_setting(&queued_row(contact, &queued.msg_id))?;
            }
            batch.commit()?;
        }

        Ok(())
    }

    /// Takes the messages `gone` out of what waits for the ratchet: their
    /// chat lines are erased, so they must not leave later (spec 8.4).
    /// メッセージ `gone` を、送れるようになるのを待つ平文から外す。トークの行を消したので、
    /// 後から送り出してはならない（仕様 8.4）。
    fn drop_waiting(&mut self, gone: &[MsgId]) -> Result<(), Error> {
        if gone.is_empty() {
            return Ok(());
        }
        let is_gone = |held: &Held| {
            Message::from_bytes(&held.plain).is_ok_and(|message| gone.contains(&message.id))
        };
        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
            let before = record.waiting.len();
            record.waiting.retain(|held| !is_gone(held));
            if record.waiting.len() != before {
                self.save_contact(contact)?;
            }
        }

        Ok(())
    }

    /// Drops the keys of messages that never came after 7 days, also while
    /// the contact sends nothing (spec 8.1).
    /// 届かなかったメッセージの鍵を 7 日で消す。相手が何も送らない間も消す（仕様 8.1）。
    fn expire_skipped(&mut self, now: u64) -> Result<(), Error> {
        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
            let mut ratchet =
                Ratchet::from_bytes(&record.ratchet).ok_or(sc_store::Error::Corrupt)?;
            ratchet.expire(now);
            let kept = ratchet.to_bytes();
            if kept.len() == record.ratchet.len() {
                continue;
            }
            record.ratchet = kept.to_vec();
            self.save_contact(contact)?;
        }

        Ok(())
    }

    /// Tests only: the size of the stored ratchet of `contact`.
    /// 試験用。`contact` の保存したラチェットの大きさ。
    pub fn ratchet_size(&self, contact: ContactId) -> usize {
        self.contacts
            .get(&contact)
            .map_or(0, |record| record.ratchet.len())
    }

    /// Drops what has waited for the ratchet as long as an unread message
    /// lives: a receipt or a group notice has no chat line to go with.
    /// What is new since the last call gets its time here.
    /// 送れるようになるのを、未読の保持期間だけ待った平文を捨てる。受領やグループの知らせには、
    /// 一緒に消えるトークの行がない。前回の後に増えた分には、ここで時刻を入れる。
    fn age_waiting(&mut self, now: u64) -> Result<(), Error> {
        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
            let fresh = record.waiting.iter().any(|held| held.since.is_none());
            let before = record.waiting.len();
            record.waiting.retain_mut(|held| {
                let since = *held.since.get_or_insert(now);
                since + UNREAD_TTL_SECS > now
            });
            if fresh || record.waiting.len() != before {
                self.save_contact(contact)?;
            }
        }

        Ok(())
    }

    // ---- links and mailboxes ----

    /// Keys and addresses for a link to `contact`. `contact` とのリンクに要る鍵と宛先。
    pub fn link_info(&self, contact: ContactId) -> Result<LinkInfo, Error> {
        let record = self.contacts.get(&contact).ok_or(Error::NotFound)?;

        Ok(LinkInfo {
            dials: record.side == Side::A,
            crs: Secret::new(record.crs),
            my_onion: OnionKey::from_bytes(record.my_onion_sk)?,
            peer_onion: record.peer_onion.clone(),
            my_auth: AuthKey::from_bytes(record.my_auth_sk),
            peer_auth_pk: record.peer_auth_pk,
            carried: record.carried.iter().map(carried_item).collect(),
        })
    }

    /// Stores what my onion for `contact` carries over, when it differs from
    /// what is stored.
    /// `contact` 専用のオニオンが持ち越すものを保存する。保存済みのものと違うときだけ書く。
    pub fn keep_carried(&mut self, contact: ContactId, carried: &[Carried]) -> Result<(), Error> {
        let carried: Vec<SavedItem> = carried.iter().map(saved_item).collect();
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        if carried.is_empty() || record.carried == carried {
            return Ok(());
        }
        record.carried = carried;

        self.save_contact(contact)
    }

    /// The stored descriptor of the service at `onion`.
    /// `onion` のサービスの、保存してある記述子。
    pub fn descriptor(&self, onion: &str) -> Option<Vec<u8>> {
        self.descriptors
            .iter()
            .find(|kept| kept.name == onion)
            .map(|kept| kept.bytes.clone())
    }

    /// Stores the descriptor a connection to `onion` was made with, so that
    /// the next start need not fetch it. Fetching is the slowest step of a
    /// connection.
    /// `onion` への接続に使えた記述子を保存する。次の起動で取得を省くため。取得は、接続で
    /// いちばん遅い手順。
    pub fn keep_descriptor(&mut self, onion: &str, descriptor: Vec<u8>) -> Result<(), Error> {
        if self.descriptor(onion).as_ref() == Some(&descriptor) {
            return Ok(());
        }
        self.descriptors.retain(|kept| kept.name != onion);
        self.descriptors.push(SavedItem {
            name: onion.to_owned(),
            bytes: descriptor,
        });
        self.drop_unused_descriptors();
        let batch = self.store.batch()?;
        batch.put_setting(DESCRIPTORS_SETTING, &encode(&self.descriptors))?;

        Ok(batch.commit()?)
    }

    // A descriptor names a service; none stays for a contact or a mailbox
    // that is gone.
    // 記述子から接続先がわかる。消した連絡先や預かり役のものは残さない。
    fn drop_unused_descriptors(&mut self) {
        let mut used: BTreeSet<&str> = BTreeSet::new();
        used.extend(self.mailboxes.list.iter().map(|own| own.onion.as_str()));
        for record in self.contacts.values() {
            used.insert(record.peer_onion.as_str());
            used.extend(record.peer_mailboxes.iter().map(|at| at.onion.as_str()));
        }
        self.descriptors
            .retain(|kept| used.contains(kept.name.as_str()));
    }

    /// Where to deposit messages for `contact` today: each mailbox with
    /// the box there, which differs from mailbox to mailbox (spec 6.3).
    /// 今日、`contact` 宛てに預ける先。預かり役ごとに、そこでの箱を添える。箱の番号は
    /// 預かり役ごとに違う（仕様 6.3）。
    pub fn deposit_targets(
        &self,
        contact: ContactId,
        now: u64,
    ) -> Result<(Vec<Target>, Secret, BoxDirection), Error> {
        let record = self.contacts.get(&contact).ok_or(Error::NotFound)?;
        let crs = Secret::new(record.crs);
        let direction = outgoing_direction(record.side);
        let epoch = sc_mailbox::epoch_of(now);
        let with_box = |mailbox: &Mailbox| {
            let id = sc_mailbox::box_id(&crs, direction, epoch, &mailbox.onion);

            (mailbox.clone(), BoxId(id))
        };
        let targets = record.peer_mailboxes.iter().map(with_box).collect();

        Ok((targets, crs, direction))
    }

    /// The boxes to poll at my own mailbox `onion`: for every contact, the
    /// incoming direction over the polling window, in shuffled order.
    /// 自分の預かり役 `onion` に照会する箱。全連絡先の受信方向を、照会する日の範囲で、
    /// 順不同に並べる。
    pub fn my_boxes(&self, onion: &str, now: u64) -> Result<Vec<(BoxId, ContactId)>, Error> {
        let epoch = sc_mailbox::epoch_of(now);
        let mut boxes = Vec::new();
        for (contact, record) in &self.contacts {
            let crs = Secret::new(record.crs);
            let direction = incoming_direction(record.side);
            for day in epoch.saturating_sub(POLL_DAYS_BACK)..=epoch + POLL_DAYS_AHEAD {
                let id = sc_mailbox::box_id(&crs, direction, day, onion);
                boxes.push((BoxId(id), *contact));
            }
        }

        shuffle(&mut boxes)?;
        Ok(boxes)
    }

    /// The boxes my mailbox `onion` must accept deposits for: for every
    /// contact, the incoming direction from today until the day this device
    /// would erase itself, plus one (spec 6.3), in shuffled order.
    /// 自分の預かり役 `onion` が預け入れを受け付けるべき箱。全連絡先の受信方向を、今日から、
    /// この端末が自動で全削除される日の翌日まで、順不同に並べる（仕様 6.3）。
    pub fn boxes_to_register(&self, onion: &str, now: u64) -> Result<Vec<BoxId>, Error> {
        let first = sc_mailbox::epoch_of(now);
        let last = first + u32::from(self.store.wipe_days()) + 1;
        let mut boxes = Vec::new();
        for record in self.contacts.values() {
            let crs = Secret::new(record.crs);
            let direction = incoming_direction(record.side);
            let id = |day| BoxId(sc_mailbox::box_id(&crs, direction, day, onion));
            boxes.extend((first..=last).map(id));
        }

        shuffle(&mut boxes)?;
        Ok(boxes)
    }

    /// What my mailbox number `index` must know now. Tops up the spare keys.
    /// `index` 番目の自分の預かり役に、今伝えておく内容。予備の鍵を補充する。
    pub fn registration(&mut self, index: usize, now: u64) -> Result<Registration, Error> {
        let mailbox = self.mailboxes.list.get(index).ok_or(Error::NotFound)?;
        if mailbox.seat.is_some() {
            return self.public_registration(index, now);
        }

        if self.mailboxes.spare.len() < SPARE_KEYS {
            let missing = SPARE_KEYS - self.mailboxes.spare.len();
            for _ in 0..missing {
                let spare = AuthKey::generate().to_bytes();
                self.mailboxes.spare.push(spare.into());
            }
            self.save_mailboxes()?;
        }

        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        let mut keys = BTreeSet::new();
        for contact in ids {
            keys.insert(self.deposit_key(contact)?.public());
        }
        let spare = self.mailboxes.spare.iter();
        keys.extend(spare.map(|secret| AuthKey::from_bytes(**secret).public()));

        let mailbox = self.mailboxes.list.get(index).ok_or(Error::NotFound)?;
        let boxes = self.boxes_to_register(&mailbox.onion, now)?;
        Ok(Registration {
            boxes: boxes.into_iter().collect(),
            keys,
            retired: mailbox.retired.iter().map(|key| **key).collect(),
            dropped: Vec::new(),
        })
    }

    /// The mailbox has revoked these keys. 預かり役が、これらの鍵を取り消した。
    pub fn forget_retired(&mut self, index: usize, done: &[[u8; 32]]) -> Result<(), Error> {
        let mailbox = self.mailboxes.list.get_mut(index).ok_or(Error::NotFound)?;
        mailbox.retired.retain(|key| !done.contains(&**key));

        self.save_mailboxes()
    }

    /// Opens a blob fetched from my mailbox for `contact`. 自分の預かり役から取り出した塊を開く。
    pub fn open_blob(
        &self,
        contact: ContactId,
        blob: &[u8],
    ) -> Result<(sc_proto::FrameKind, Vec<u8>), Error> {
        let record = self.contacts.get(&contact).ok_or(Error::NotFound)?;

        sc_mailbox::open_blob(
            &Secret::new(record.crs),
            incoming_direction(record.side),
            blob,
        )
        .map_err(|_| Error::Mailbox)
    }

    /// My mailboxes as (label, onion). 自分の預かり役（呼び名と .onion）。
    pub fn own_mailboxes(&self) -> Vec<(String, String)> {
        self.mailboxes
            .list
            .iter()
            .map(|mailbox| (mailbox.label.clone(), mailbox.onion.clone()))
            .collect()
    }

    /// Signing state and admin key for my mailbox number `index`. The counter
    /// starts no lower than the time in milliseconds, so one that was used
    /// but not stored (the app can stop at any moment) is never used again.
    /// `index` 番目の自分の預かり役の、署名の状態と管理用の鍵。番号は、時刻（ミリ秒）より
    /// 小さくしない。使ったのに保存できなかった番号（アプリはいつ止まるか分からない）を、
    /// 二度と使わないため。
    pub fn mailbox_owner(
        &self,
        index: usize,
        now: u64,
    ) -> Result<(String, AuthKey, OwnerKey), Error> {
        let mailbox = self.mailboxes.list.get(index).ok_or(Error::NotFound)?;
        let counter = mailbox.counter.max(now.saturating_mul(COUNTER_PER_SEC));
        let mrk = Secret::new(mailbox.mrk);
        let owner = match &mailbox.seat {
            Some(seat) => OwnerKey::for_tenant(mrk, counter, TenantId(seat.tenant)),
            None => OwnerKey::new(mrk, counter),
        };

        Ok((
            mailbox.onion.clone(),
            AuthKey::from_bytes(mailbox.admin_sk),
            owner,
        ))
    }

    /// Stores the counter after owner requests were sent. 持ち主の要求を送った後、番号を保存する。
    pub fn save_mailbox_counter(&mut self, index: usize, owner: &OwnerKey) -> Result<(), Error> {
        let mailbox = self.mailboxes.list.get_mut(index).ok_or(Error::NotFound)?;
        mailbox.counter = owner.counter();

        self.save_mailboxes()
    }

    /// Records a mailbox after a successful pairing and tells every contact
    /// about it (spec 6.2).
    /// 組み合わせが成功した預かり役を記録し、全ての連絡先に伝える（仕様 6.2）。
    pub fn add_mailbox(
        &mut self,
        label: &str,
        qr: &PairQr,
        admin: &AuthKey,
        mrk: [u8; 32],
    ) -> Result<(), Error> {
        self.whole(|core| core.add_mailbox_steps(label, qr, admin, mrk))
    }

    fn add_mailbox_steps(
        &mut self,
        label: &str,
        qr: &PairQr,
        admin: &AuthKey,
        mrk: [u8; 32],
    ) -> Result<(), Error> {
        if self.mailboxes.list.len() >= MAILBOXES_MAX {
            return Err(Error::Invalid);
        }
        let mailbox = OwnMailbox {
            label: label.to_owned(),
            onion: qr.onion.clone(),
            admin_sk: admin.to_bytes(),
            mrk,
            counter: 0,
            retired: Vec::new(),
            seat: None,
        };
        self.mailboxes.list.push(mailbox);
        self.save_mailboxes()?;

        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            self.announce_mailboxes(contact)?;
        }

        Ok(())
    }

    /// Issues this contact a deposit key (once) and returns it for `AUTH_ADD`.
    /// この相手に預け入れ用の鍵を（1 回だけ）発行し、`AUTH_ADD` のために返す。
    pub fn deposit_key(&mut self, contact: ContactId) -> Result<AuthKey, Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        if record.deposit_sk.is_none() {
            record.deposit_sk = Some(AuthKey::generate().to_bytes());
            self.save_contact(contact)?;
        }

        let record = self.contacts.get(&contact).ok_or(Error::NotFound)?;
        Ok(AuthKey::from_bytes(
            record.deposit_sk.ok_or(Error::NotFound)?,
        ))
    }

    /// Takes a deposit key out of use: no longer a spare, and every mailbox
    /// is to revoke it.
    /// 預け入れ用の鍵を使うのをやめる。予備から外し、全ての預かり役に取り消させる。
    fn retire(&mut self, key: &AuthKey) -> Result<(), Error> {
        let secret = key.to_bytes();
        self.mailboxes.spare.retain(|spare| **spare != secret);
        // Public mailboxes hold no deposit keys. 公開の預かり役は、預け入れ用の鍵を持たない。
        let personal = self.mailboxes.list.iter_mut();
        for mailbox in personal.filter(|mailbox| mailbox.seat.is_none()) {
            mailbox.retired.push(key.public().into());
        }

        self.save_mailboxes()
    }

    fn announce_mailboxes(&mut self, contact: ContactId) -> Result<(), Error> {
        let deposit = self.deposit_key(contact)?;
        let list = self
            .mailboxes
            .list
            .iter()
            .map(|mailbox| own_entry(mailbox, &deposit))
            .collect();
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        queue(
            record,
            &control(Body::MailboxUpdate(list))?,
            self.mode.route(),
        )?;

        self.save_contact(contact)
    }

    // ---- storage helpers ----

    fn records(&self, contact: ContactId) -> Result<Vec<(RowId, MessageRecord)>, Error> {
        let mut out = Vec::new();
        for (row_id, bytes) in self.store.messages(contact)? {
            let record = minicbor::decode(&bytes).map_err(|_| sc_store::Error::Corrupt)?;
            out.push((row_id, record));
        }

        Ok(out)
    }

    /// Writes the contact and the given message rows together, so the ratchet
    /// state and the chat never disagree after a crash.
    /// 連絡先とメッセージの行をまとめて書く。途中で落ちても、ラチェットとトークが食い違わない。
    fn save(&mut self, contact: ContactId, rows: &[MessageRecord]) -> Result<(), Error> {
        let record = self.contacts.get(&contact).ok_or(Error::NotFound)?;
        let batch = self.store.batch()?;
        batch.put_contact(contact, &encode(record))?;
        for row in rows {
            batch.put_message(contact, row_id(contact, &row.msg_id), &encode(row))?;
        }

        Ok(batch.commit()?)
    }

    /// Writes rows of a chat that is not a contact's: a group's.
    /// 連絡先のものではないトーク（グループ）の行を書く。
    fn save_rows(&mut self, chat: ContactId, rows: &[MessageRecord]) -> Result<(), Error> {
        let batch = self.store.batch()?;
        for row in rows {
            batch.put_message(chat, row_id(chat, &row.msg_id), &encode(row))?;
        }

        Ok(batch.commit()?)
    }

    fn save_list<T: minicbor::Encode<()>>(&mut self, name: &str, list: &[T]) -> Result<(), Error> {
        let batch = self.store.batch()?;
        batch.put_setting(name, &encode(&list))?;

        Ok(batch.commit()?)
    }

    fn save_contact(&mut self, contact: ContactId) -> Result<(), Error> {
        self.save(contact, &[])
    }

    fn save_mailboxes(&mut self) -> Result<(), Error> {
        let batch = self.store.batch()?;
        batch.put_setting(MAILBOXES_SETTING, &encode(&self.mailboxes))?;

        Ok(batch.commit()?)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
    /// The peer's device has the messages. 相手の端末に届いた。
    Arrived,
    /// The peer has seen them. 相手が表示した。
    Read,
}

/// The mailboxes a contact named, as far as they are taken.
/// 連絡先が知らせてきた預かり役のうち、受け取る分。
fn bounded(mut list: Vec<Mailbox>) -> Vec<Mailbox> {
    list.truncate(MAILBOXES_MAX);

    list
}

/// The start of a text another device sent, as far as it is kept: at most
/// `max` bytes, cut between characters.
/// ほかの端末が送ってきた文字列のうち、残す分。先頭から `max` バイトまで。文字の途中では
/// 切らない。
fn clipped(mut text: String, max: usize) -> String {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);

    text
}

fn stored_list<T>(store: &Store, name: &str) -> Result<Vec<T>, Error>
where
    T: for<'b> minicbor::Decode<'b, ()>,
{
    match store.setting(name)? {
        Some(bytes) => Ok(minicbor::decode(&bytes).map_err(|_| sc_store::Error::Corrupt)?),
        None => Ok(Vec::new()),
    }
}

fn chat_changed(chat: ContactId) -> Changes {
    Changes {
        chats: vec![chat],
        roster: true,
        queued: true,
    }
}

fn carried_item(saved: &SavedItem) -> Carried {
    Carried {
        name: saved.name.clone(),
        bytes: saved.bytes.clone(),
    }
}

fn saved_item(item: &Carried) -> SavedItem {
    SavedItem {
        name: item.name.clone(),
        bytes: item.bytes.clone(),
    }
}

/// Keys made for one new contact before the exchange starts.
/// 交換を始める前に、新しい連絡先 1 人のために作る鍵。
struct FreshKeys {
    my_onion: OnionKey,
    my_auth: AuthKey,
    /// Lets the contact deposit at my mailboxes. 相手が、自分の預かり役に預けるための鍵。
    deposit: AuthKey,
    ratchet_sk: DhSecret,
}

impl FreshKeys {
    /// The deposit key is `spare`, one the mailboxes already allow, when
    /// there is one.
    /// 預け入れ用の鍵には、預かり役が既に許可している予備 `spare` があれば、それを使う。
    fn new(spare: Option<[u8; 32]>) -> Result<Self, Error> {
        let ratchet_sk = DhSecret::random().map_err(|_| Error::Random)?;
        let deposit = match spare {
            Some(secret) => AuthKey::from_bytes(secret),
            None => AuthKey::generate(),
        };

        Ok(Self {
            my_onion: OnionKey::generate(),
            my_auth: AuthKey::generate(),
            deposit,
            ratchet_sk,
        })
    }

    // My mailboxes travel in the exchange itself, so the contact can deposit
    // from the first message on without waiting for a direct link.
    // 自分の預かり役は、交換の中で伝える。相手は、直接の接続を待たずに、最初の 1 通から預けられる。
    fn payload(&self, mailboxes: &OwnMailboxes) -> ContactPayload {
        let list = mailboxes
            .list
            .iter()
            .map(|mailbox| own_entry(mailbox, &self.deposit))
            .collect();

        ContactPayload::new(
            self.my_onion.address(),
            self.my_auth.public(),
            self.ratchet_sk.public(),
            list,
            0,
        )
    }
}

/// Encrypts now when the ratchet allows it, otherwise keeps the plain message
/// until it does.
/// ラチェットが送信できるなら今暗号化し、できなければ平文のまま待たせる。
fn queue(record: &mut ContactRecord, message: &Message, route: Route) -> Result<(), Error> {
    let mut ratchet = Ratchet::from_bytes(&record.ratchet).ok_or(sc_store::Error::Corrupt)?;
    if !ratchet.can_send() {
        record.waiting.push(Held {
            plain: message.to_bytes(),
            since: None,
        });
        return Ok(());
    }

    let ciphertext = ratchet
        .encrypt(&message.to_bytes())
        .map_err(|_| Error::Random)?;
    record.ratchet = ratchet.to_bytes().to_vec();
    record.outbox.push(Queued {
        msg_id: message.id,
        ciphertext,
        place: Place::Inline,
        route,
        leaves_at: None,
        written: is_written(&message.body),
    });
    Ok(())
}

/// Whether the user wrote it; the rest the app sends on its own.
/// 利用者が書いたものか。それ以外は、アプリが自分で送る。
fn is_written(body: &Body) -> bool {
    matches!(body, Body::Text(_) | Body::Voice(_) | Body::Image(_))
}

fn held_written(held: &Held) -> bool {
    let message = Message::from_bytes(&held.plain);

    message.is_ok_and(|message| is_written(&message.body))
}

/// Keeps the version of a message that only a newer app reads. Only the
/// contact can have made it: it was decrypted. True when the contact was
/// not marked before.
/// 新しい版のアプリでしか読めないメッセージの、版を残す。復号できたので、作れるのは連絡先
/// だけ。連絡先に印が付いていなかったなら真。
fn note_version(kept: &mut u64, parsed: &Result<Message, sc_proto::Error>) -> bool {
    let Err(sc_proto::Error::Newer(version)) = parsed else {
        return false;
    };
    let marked = *kept > u64::from(sc_proto::VERSION);
    *kept = (*kept).max(*version);

    !marked
}

fn flush_waiting(record: &mut ContactRecord, route: Route) -> Result<(), Error> {
    for held in std::mem::take(&mut record.waiting) {
        let message = Message::from_bytes(&held.plain).map_err(|_| sc_store::Error::Corrupt)?;
        queue(record, &message, route)?;
    }

    Ok(())
}

fn control(body: Body) -> Result<Message, Error> {
    Ok(Message {
        id: random_msg_id()?,
        body,
        group: None,
    })
}

fn incoming(msg_id: MsgId, text: String, now: u64) -> MessageRecord {
    MessageRecord {
        msg_id,
        flow: Flow::Incoming,
        text,
        at: now,
        sent: false,
        delivered: false,
        read_at: None,
        read_reported: false,
        media: None,
        member: None,
        targets: Vec::new(),
        notice: None,
    }
}

fn outgoing_row(msg_id: MsgId, text: &str, now: u64) -> MessageRecord {
    MessageRecord {
        flow: Flow::Outgoing,
        ..incoming(msg_id, text.to_owned(), now)
    }
}

/// What a contact is told about one of my mailboxes. A public one needs no
/// key: the box number is the permission (spec 6.5.2).
/// 自分の預かり役 1 つについて、連絡先に伝える内容。公開の預かり役では鍵を渡さない。箱の番号が
/// 許可になる（仕様 6.5.2）。
fn own_entry(mailbox: &OwnMailbox, deposit: &AuthKey) -> Mailbox {
    let kind = public::kind_of(mailbox);
    let auth_sk = match kind {
        MailboxKind::Own => Some(deposit.to_bytes()),
        MailboxKind::Public => None,
    };

    Mailbox {
        onion: mailbox.onion.clone(),
        auth_sk,
        kind,
    }
}

fn is_unread(row: &MessageRecord) -> bool {
    row.flow == Flow::Incoming && row.read_at.is_none()
}

fn is_voice(row: &MessageRecord) -> bool {
    row.media
        .as_ref()
        .is_some_and(|media| media.kind == MediaType::Voice)
}

/// Spec 8.4: 30 minutes after it was read, or 7 days after it arrived or was sent.
/// 既読から 30 分後、または受信・送信から 7 日後。
fn erase_at(row: &MessageRecord) -> u64 {
    match row.read_at {
        Some(read_at) => read_at + READ_TTL_SECS,
        None => row.at + UNREAD_TTL_SECS,
    }
}

fn chat_message(row: &MessageRecord) -> ChatMessage {
    let kind = match row.media.as_ref().map(|media| media.kind) {
        None => ChatKind::Text,
        Some(MediaType::Image) => ChatKind::Image,
        Some(MediaType::Voice) => ChatKind::Voice,
    };
    let left = row.targets.iter().filter(|target| target.sent).count();

    ChatMessage {
        id: row.msg_id,
        outgoing: row.flow == Flow::Outgoing,
        text: row.text.clone(),
        at: row.at,
        state: state_of(row),
        erase_at: erase_at(row),
        kind,
        media_bytes: row.media.as_ref().map_or(0, |media| media.bytes),
        seconds: row.media.as_ref().map_or(0, |media| media.seconds),
        member: row.member,
        reached: (left as u8, row.targets.len() as u8),
        notice: row.notice,
    }
}

fn state_of(row: &MessageRecord) -> MessageState {
    if row.flow == Flow::Incoming {
        return if row.read_at.is_some() {
            MessageState::Seen
        } else {
            MessageState::Unread
        };
    }
    if !row.targets.is_empty() {
        return group::state_of(&row.targets);
    }
    if row.read_at.is_some() {
        return MessageState::Read;
    }
    if row.delivered {
        return MessageState::Delivered;
    }
    if row.sent {
        return MessageState::Sent;
    }

    MessageState::Waiting
}

fn outgoing_direction(side: Side) -> BoxDirection {
    match side {
        Side::A => BoxDirection::AToB,
        Side::B => BoxDirection::BToA,
    }
}

fn incoming_direction(side: Side) -> BoxDirection {
    match side {
        Side::A => BoxDirection::BToA,
        Side::B => BoxDirection::AToB,
    }
}

/// `a3f9:07c2`: first 4 bytes of `HKDF(CRS, "SC1 fingerprint")` (spec 4.2).
fn fingerprint(crs: &[u8; 32]) -> String {
    let key = sc_crypto::derive(crs, Label::Fingerprint, &[]);
    let hex: Vec<String> = key.bytes()[..FINGERPRINT_BYTES]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    format!("{}{}:{}{}", hex[0], hex[1], hex[2], hex[3])
}

/// The row of a message: from the chat and the message id, so a message in
/// one chat cannot take the place of one in another.
/// メッセージの行の番号。トークと msg_id から作る。あるトークのメッセージが、別のトークの
/// メッセージに取って代わることはない。
fn row_id(chat: ContactId, msg_id: &MsgId) -> RowId {
    let digest = sc_crypto::sha256(&[&chat.to_be_bytes(), msg_id]);
    let mut first = [0u8; 8];
    first.copy_from_slice(&digest[..8]);

    RowId::from_be_bytes(first)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn queued_prefix(contact: ContactId) -> String {
    format!("{QUEUED_ROW}{}/", hex(&contact.to_be_bytes()))
}

fn queued_row(contact: ContactId, msg_id: &MsgId) -> String {
    format!("{}{}", queued_prefix(contact), hex(msg_id))
}

fn media_row(chat: ContactId, msg_id: &MsgId) -> String {
    format!("{MEDIA_ROW}{}/{}", hex(&chat.to_be_bytes()), hex(msg_id))
}

fn random_bytes<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0u8; N];
    sc_crypto::fill(&mut bytes).map_err(|_| Error::Random)?;

    Ok(bytes)
}

fn random_msg_id() -> Result<MsgId, Error> {
    let mut id = [0u8; 16];
    sc_crypto::fill(&mut id).map_err(|_| Error::Random)?;

    Ok(id)
}

fn random_id() -> Result<ContactId, Error> {
    let mut bytes = [0u8; 8];
    sc_crypto::fill(&mut bytes).map_err(|_| Error::Random)?;

    Ok(ContactId::from_be_bytes(bytes))
}

/// Fisher-Yates with OS randomness, so the mailbox cannot group boxes by contact.
/// OS の乱数で並べ替える。預かり役が、箱を連絡先ごとにまとめられないようにする。
fn shuffle<T>(items: &mut [T]) -> Result<(), Error> {
    for i in (1..items.len()).rev() {
        let mut raw = [0u8; 8];
        sc_crypto::fill(&mut raw).map_err(|_| Error::Random)?;
        let j = (u64::from_be_bytes(raw) % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use sc_crypto::PwCost;
    use sc_proto::{Body, Mailbox, MailboxKind, VERSION};
    use sc_ratchet::Ratchet;
    use sc_store::{Platform, PlatformError, Setup, TorTime};

    use super::{ContactId, Core, MAILBOXES_MAX, Mode, bounded, control};

    const NOW: u64 = 1_800_000_000;
    const PASSCODE: &[u8] = b"12345678";
    const COST: PwCost = PwCost {
        mem_kib: 64,
        passes: 1,
        lanes: 1,
    };
    // A message is a map; its version follows the map head and the key 1.
    // メッセージは map。版は、map の先頭とキー 1 の次にある。
    const VERSION_AT: usize = 2;

    /// A keystore that seals nothing. 何も封じない鍵保管庫。
    struct Plain;

    impl Platform for Plain {
        fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
            Ok(plain.to_vec())
        }

        fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
            Ok(sealed.to_vec())
        }

        fn fail_count(&self) -> Result<u32, PlatformError> {
            Ok(0)
        }

        fn set_fail_count(&self, _: u32) -> Result<(), PlatformError> {
            Ok(())
        }

        fn destroy(&self) -> Result<(), PlatformError> {
            Ok(())
        }
    }

    fn core_in(dir: &tempfile::TempDir) -> Core {
        let setup = Setup {
            passcode: PASSCODE,
            panic_pin: None,
            bridge: b"",
            wipe_days: 7,
            now: NOW,
            cost: COST,
        };
        let store = sc_store::create(&Plain, dir.path(), &setup).unwrap();

        Core::new(store).unwrap()
    }

    /// Registers two cores with each other by digits. Returns `a`'s contact
    /// for `b` and `b`'s for `a`.
    /// 2 つの中心部分を、番号で互いに登録する。`a` から見た `b` と、`b` から見た `a` を返す。
    fn register(a: &mut Core, b: &mut Core) -> (ContactId, ContactId) {
        let (digits, kx0) = a.kx_start_a(NOW).unwrap();
        b.kx_start_b(&digits).unwrap();
        let (mut to_a, mut to_b) = (Vec::new(), vec![kx0]);
        while !to_a.is_empty() || !to_b.is_empty() {
            for message in std::mem::take(&mut to_b) {
                to_a.extend(b.kx_receive(&message, NOW).unwrap().send);
            }
            for message in std::mem::take(&mut to_a) {
                to_b.extend(a.kx_receive(&message, NOW).unwrap().send);
            }
        }

        (a.kx_confirm("b").unwrap(), b.kx_confirm("a").unwrap())
    }

    /// A contact whose app is newer must be seen as such, not as one that
    /// went silent (spec 10).
    /// アプリの版が新しい連絡先は、そうと分かるようにする。黙った相手に見えてはならない
    /// （仕様 10）。
    #[test]
    fn a_message_of_a_newer_version_marks_the_contact() {
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut a, mut b) = (core_in(&dirs.0), core_in(&dirs.1));
        let (bob, alice) = register(&mut a, &mut b);

        let mut newer = control(Body::Text("hi".into())).unwrap().to_bytes();
        newer[VERSION_AT] = VERSION + 1;
        let mut ratchet = Ratchet::from_bytes(&a.contacts[&bob].ratchet).unwrap();
        let ciphertext = ratchet.encrypt(&newer).unwrap();

        assert!(!b.contacts().unwrap()[0].peer_newer);
        let changes = b.receive(alice, &ciphertext, NOW).unwrap();
        assert!(changes.roster);
        assert!(b.contacts().unwrap()[0].peer_newer);
    }

    /// Hands all that waits at `from` for `contact` to `to`, as a link does.
    /// `from` で `contact` 宛てに待っているものを全て、リンクと同じように `to` に渡す。
    fn deliver(from: &mut Core, contact: ContactId, to: &mut Core, back: ContactId) {
        for id in from.queued(contact) {
            let sent = from.outgoing(contact, &id).unwrap();
            to.receive(back, &sent.ciphertext, NOW).unwrap();
            from.mark_sent(contact, &id).unwrap();
        }
    }

    /// Only what the user wrote is unsent: a receipt that waits for a
    /// contact who is away must not keep the list's warning up.
    /// 未送信とするのは、利用者が書いたものだけ。不在の相手宛てに待っている受け取りの知らせで、
    /// 一覧の表示が出続けてはならない。
    #[test]
    fn only_what_the_user_wrote_is_unsent() {
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut a, mut b) = (core_in(&dirs.0), core_in(&dirs.1));
        let (bob, alice) = register(&mut a, &mut b);
        // A's empty first message waits. A の空の最初の 1 通が待っている。
        assert!(a.owes(bob) && !a.unsent());

        a.send_text(bob, "hi", NOW).unwrap();
        assert!(a.unsent());
        deliver(&mut a, bob, &mut b, alice);
        assert!(!a.unsent());
        a.send_image(bob, &[0xa5; 300], NOW).unwrap();
        assert!(a.unsent());
        deliver(&mut a, bob, &mut b, alice);
        assert!(!a.unsent());

        // B's receipts wait. B の受け取りの知らせが待っている。
        assert!(b.owes(alice) && !b.unsent());
    }

    /// What B typed before A's first message is held back, and is B's own
    /// all the same; once encrypted, a restart keeps it so.
    /// A の最初の 1 通の前に B が書いたものは、止めてあっても B のもの。暗号化した後は、
    /// 再起動してもそのまま。
    #[test]
    fn a_line_held_back_is_unsent() {
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut a, mut b) = (core_in(&dirs.0), core_in(&dirs.1));
        let (bob, alice) = register(&mut a, &mut b);
        b.send_control(alice, Body::Read(Vec::new())).unwrap();
        assert!(b.owes(alice) && !b.unsent());
        b.send_text(alice, "early", NOW).unwrap();
        assert!(b.queued(alice).is_empty() && b.unsent());

        deliver(&mut a, bob, &mut b, alice);
        assert!(!b.queued(alice).is_empty() && b.unsent());
        drop(b);
        let entered = sc_store::enter(&Plain, dirs.1.path(), PASSCODE, NOW).unwrap();
        let b = Core::new(entered.open(&Plain, TorTime::at(NOW)).unwrap()).unwrap();
        assert!(b.unsent());
    }

    /// What was sent in the other mode cannot leave in this one (spec 18.1):
    /// the user does not wait for it here. An envelope nobody took waits.
    /// 別のモードで送ったものは、今のモードでは出ない（仕様 18.1）。ここで待つものではない。
    /// まだ誰にも渡っていない封筒は、待っている。
    #[test]
    fn unsent_follows_the_mode() {
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut a, mut b) = (core_in(&dirs.0), core_in(&dirs.1));
        let (bob, _) = register(&mut a, &mut b);
        a.set_mode(Mode::Local);
        a.send_text(bob, "by hand", NOW).unwrap();
        assert!(a.unsent());
        assert!(!a.local_seal(NOW).unwrap().is_empty());
        assert!(a.unsent());

        a.set_mode(Mode::Internet);
        assert!(!a.unsent());
    }

    /// The link and the deposits ask for the delay of a new message at the
    /// same moment, each with a draw of its own: the first one stays, or the
    /// time shown before a restart is not the one used after it.
    /// 新しいメッセージの時間差は、リンクと預け入れが同時に、それぞれ引いた値で尋ねる。最初の
    /// 値を残す。そうしないと、再起動の前に表示した時刻と、後に使う時刻が食い違う。
    #[test]
    fn the_first_delay_drawn_is_kept() {
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut a, mut b) = (core_in(&dirs.0), core_in(&dirs.1));
        let (bob, _) = register(&mut a, &mut b);
        let id = a.send_text(bob, "later", NOW).unwrap();

        assert_eq!(a.keep_leaves_at(&id, NOW + 45).unwrap(), NOW + 45);
        assert_eq!(a.keep_leaves_at(&id, NOW + 1132).unwrap(), NOW + 45);
        assert_eq!(a.leaves_at(&id), Some(NOW + 45));
    }

    fn mailbox(n: usize) -> Mailbox {
        Mailbox {
            onion: format!("{n}.onion"),
            auth_sk: None,
            kind: MailboxKind::Public,
        }
    }

    #[test]
    fn a_contact_can_name_only_so_many_mailboxes() {
        let few: Vec<Mailbox> = (0..3).map(mailbox).collect();
        assert_eq!(bounded(few.clone()), few);

        let many: Vec<Mailbox> = (0..1000).map(mailbox).collect();
        let kept = bounded(many.clone());
        // The first ones stay, in order: an honest contact lists few. 先頭から残す。
        assert_eq!(kept, many[..MAILBOXES_MAX]);
    }
}
