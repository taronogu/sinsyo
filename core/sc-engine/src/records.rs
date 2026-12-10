//! What the engine keeps in the encrypted store. 暗号化した保存に置く記録。

use minicbor::bytes::ByteVec;
use minicbor::data::Type;
use minicbor::{Decode, Decoder, Encode, decode};
use sc_proto::{GroupId, GroupSeat, IntroId, Mailbox, MemberId, MsgId};

/// Random identifier of a contact. 連絡先の乱数の番号。
pub type ContactId = i64;

/// Which side this device was in the key exchange. 鍵交換での役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub(crate) enum Side {
    #[n(0)]
    A,
    #[n(1)]
    B,
}

/// How far the contact's keys were checked (spec 14.1). 連絡先の鍵を、どこまで確かめたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Encode, Decode)]
#[cbor(index_only)]
pub enum Verify {
    /// Registered face to face, or the emoji were compared face to face.
    /// 対面で登録した。または、対面で絵記号を照合した。
    #[default]
    #[n(1)]
    InPerson,
    /// Registered from afar with an invitation and six digits. 招待と合言葉で、遠隔で登録した。
    #[n(2)]
    Remote,
    /// Registered through an introduction; the introducer could have swapped
    /// the keys. 紹介で登録した。紹介者が鍵をすり替えられた。
    #[n(3)]
    Introduced,
}

/// Where the commit and reveal for an introduced contact's emoji stand
/// (spec 14.4).
/// 紹介で登録した連絡先の絵記号のための、約束と公開の進み具合。
#[derive(Clone, Default, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub(crate) struct SasPrep {
    /// The starting side's Ra, kept until Rb arrives. 開始側の Ra。Rb が届くまで持つ。
    #[cbor(n(1), with = "minicbor::bytes")]
    pub ra: Option<[u8; 32]>,
    /// The answering side's Rb, kept until Ra arrives. 応答側の Rb。Ra が届くまで持つ。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub rb: Option<[u8; 32]>,
    /// The commit the answering side received. 応答側が受け取った約束。
    #[cbor(n(3), with = "minicbor::bytes")]
    pub commit: Option<[u8; 32]>,
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct ContactRecord {
    /// Name the user gave on this device only. この端末だけの呼び名。
    #[n(1)]
    pub label: String,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub crs: [u8; 32],
    #[n(3)]
    pub side: Side,
    #[cbor(n(4), with = "minicbor::bytes")]
    pub my_onion_sk: [u8; 64],
    #[n(5)]
    pub peer_onion: String,
    #[cbor(n(6), with = "minicbor::bytes")]
    pub my_auth_sk: [u8; 32],
    #[cbor(n(7), with = "minicbor::bytes")]
    pub peer_auth_pk: [u8; 32],
    #[cbor(n(8), with = "minicbor::bytes")]
    pub ratchet: Vec<u8>,
    #[n(9)]
    pub peer_mailboxes: Vec<Mailbox>,
    /// Emoji indices shown at registration. 登録のときの絵記号の番号。
    #[cbor(n(10), with = "minicbor::bytes")]
    pub sas: [u8; 4],
    /// Encrypted messages not yet at a mailbox nor confirmed by the peer.
    /// まだ預かり役に入っておらず、相手の確認も届いていない、暗号化済みのメッセージ。
    #[n(11)]
    pub outbox: Vec<Queued>,
    /// Plain messages waiting for the ratchet to allow sending (B before A's first message).
    /// ラチェットが送信できるようになるのを待つ平文（A の最初の 1 通が届く前の B）。
    #[cbor(n(12), decode_with = "held_or_bare")]
    pub waiting: Vec<Held>,
    /// Recently seen ids, to drop duplicates from link and mailbox.
    /// 最近受け取った番号。リンクと預かり役の重複を除く。
    #[n(13)]
    pub seen: Vec<minicbor::bytes::ByteArray<16>>,
    /// Deposit key I issued to this contact for my own mailbox.
    /// 自分の預かり役のために、この相手に発行した預け入れ用の鍵。
    #[cbor(n(14), with = "minicbor::bytes")]
    pub deposit_sk: Option<[u8; 32]>,
    /// What my onion for this contact carries over to its next start
    /// (introduction-point keys and Tor's record of the points), so that it
    /// is reachable soon after a restart and nothing about it stays on the
    /// device in the clear.
    /// この相手専用のオニオンが次の起動へ持ち越すもの（紹介点の鍵と、Tor の紹介点の記録）。
    /// 再起動の後すぐつながり、平文では端末に何も残らないようにするため。
    #[cbor(n(15), default)]
    pub carried: Vec<SavedItem>,
    #[cbor(n(16), default)]
    pub verify: Verify,
    /// Present until the emoji of an introduced contact exist.
    /// 紹介で登録した連絡先の絵記号ができるまで入っている。
    #[n(17)]
    pub sas_prep: Option<SasPrep>,
    /// A message came that lies further ahead than the ratchet can skip:
    /// nothing from this contact can be read until one can be again.
    /// ラチェットが飛ばせる数より先のメッセージが届いた。次に読めるものが届くまで、
    /// この連絡先からのものは読めない。
    #[cbor(n(18), default)]
    pub receive_broken: bool,
    /// The newest version of a message from this contact that this build
    /// could not read; 0 when there was none. Kept as a number, so the mark
    /// goes when this app is updated.
    /// この連絡先から届き、この版では読めなかったメッセージの版のうち、最も新しいもの。
    /// なければ 0。数で持つので、このアプリを更新すれば印は消える。
    #[cbor(n(19), default)]
    pub peer_version: u64,
}

/// A plain message held back until the ratchet can send. 送れるようになるまで待たせる平文。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Held {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub plain: Vec<u8>,
    /// Since when; `None` until the next tick stamps it: who queues has
    /// no clock.
    /// 待ち始めた時刻。次の消去の処理が入れるまで `None`。待たせる側は時計を持たない。
    #[n(2)]
    pub since: Option<u64>,
}

// An entry stored before the time was kept is bare bytes: read as not
// stamped.
// 時刻を持つ前に保存した項目は、バイト列だけ。時刻なしとして読む。
fn held_or_bare<C>(d: &mut Decoder<'_>, ctx: &mut C) -> Result<Vec<Held>, decode::Error> {
    let count = d
        .array()?
        .ok_or_else(|| decode::Error::message("list without a length"))?;
    let mut list = Vec::new();
    for _ in 0..count {
        let held = match d.datatype()? {
            Type::Bytes => Held {
                plain: d.bytes()?.to_vec(),
                since: None,
            },
            _ => d.decode_with(ctx)?,
        };
        list.push(held);
    }

    Ok(list)
}

/// One carried item. 持ち越すもの 1 つ。
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub(crate) struct SavedItem {
    #[n(1)]
    pub name: String,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub bytes: Vec<u8>,
}

/// One encrypted message waiting to leave. 送出を待つ、暗号化済みのメッセージ 1 通。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Queued {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub msg_id: MsgId,
    /// Empty for a picture or a voice message: those are kept in a row of
    /// their own, so that the contact is not rewritten with them each time.
    /// 画像と音声では空。それらは別の行に置き、連絡先を書くたびに書き直さないようにする。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub ciphertext: Vec<u8>,
    #[cbor(n(3), default)]
    pub place: Place,
    #[cbor(n(4), default)]
    pub route: Route,
    /// When the delay the user chose ends, once drawn (spec 7.6).
    /// 利用者の選んだ時間差が終わる時刻。引いた後だけ入る（仕様 7.6）。
    #[n(5)]
    pub leaves_at: Option<u64>,
    /// The user wrote it: a text, a picture or a voice message. False for
    /// what the app sends on its own, and for an entry stored before this.
    /// 利用者が書いたもの（文字、画像、音声）。アプリが自分で送るものと、これより前に保存した
    /// 項目では偽。
    #[cbor(n(6), default)]
    pub written: bool,
}

/// The way a queued message travels: that of the mode it was sent in, and
/// no other (spec 18.1).
/// 送出待ちのメッセージが通る道。送ったときのモードの道だけを通る。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Encode, Decode)]
#[cbor(index_only)]
pub(crate) enum Route {
    /// Tor: a link or a mailbox. Tor。リンクまたは預かり役。
    #[default]
    #[n(0)]
    Internet,
    /// Local mode, not in envelopes yet. ローカルモード。まだ封筒にしていない。
    #[n(1)]
    Local,
    /// Local mode, in envelopes that wait for a device to take them.
    /// ローカルモード。封筒にして、受け取る端末を待っている。
    #[n(2)]
    Carried,
}

/// Where a queued ciphertext is kept. 送出待ちの暗号文の置き場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Encode, Decode)]
#[cbor(index_only)]
pub(crate) enum Place {
    /// In the contact record. 連絡先の記録の中。
    #[default]
    #[n(0)]
    Inline,
    /// In a row of its own. 専用の行。
    #[n(1)]
    OwnRow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub(crate) enum Flow {
    #[n(0)]
    Incoming,
    #[n(1)]
    Outgoing,
}

/// A line this device wrote into a group's chat itself: what changed about
/// a member (spec 15).
/// この端末が、グループのトークに自分で書いた行。メンバーについて変わったこと（仕様 15 章）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum Notice {
    /// The creator added the member. 作成者が、メンバーを足した。
    #[n(0)]
    Added,
    /// The creator removed the member. 作成者が、メンバーを外した。
    #[n(1)]
    Removed,
    /// The member left. メンバーが抜けた。
    #[n(2)]
    Left,
    /// The creator's introduction led to another contact than the one in
    /// the member's seat; the seat was kept.
    /// 作成者の紹介が、メンバーの席にいる連絡先とは別の連絡先に行き着いた。席は変えていない。
    #[n(3)]
    Conflict,
}

/// What a chat line holds besides text. トークの 1 行が、文字のほかに持つもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum MediaType {
    /// A voice message. 音声。
    #[n(2)]
    Voice,
    /// A picture. 画像。
    #[n(3)]
    Image,
}

/// A picture or a voice message kept in a row of its own, under a key that
/// lives in the message row: erasing the message erases the key (spec 8.4).
/// 専用の行に置いた画像または音声。鍵はメッセージの行にあり、メッセージを消すと鍵も消える。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct MediaRef {
    #[n(1)]
    pub kind: MediaType,
    #[cbor(n(2), with = "minicbor::bytes")]
    pub key: [u8; 32],
    #[n(3)]
    pub bytes: u32,
    /// Length of a voice message in seconds. 音声の長さ（秒）。
    #[n(4)]
    pub seconds: u16,
}

/// One receiver of a group message. グループ宛てのメッセージの、受け手 1 人。
#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Target {
    #[n(1)]
    pub contact: ContactId,
    #[n(2)]
    pub sent: bool,
    #[n(3)]
    pub delivered: bool,
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct MessageRecord {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub msg_id: MsgId,
    #[n(2)]
    pub flow: Flow,
    #[n(3)]
    pub text: String,
    /// Received or created at (trusted seconds). 受信または作成の時刻。
    #[n(4)]
    pub at: u64,
    /// Outgoing: left the device. 送信: 端末を出た。
    #[n(5)]
    pub sent: bool,
    /// Outgoing: the peer's device has it. 送信: 相手の端末に届いた。
    #[n(6)]
    pub delivered: bool,
    /// Incoming: first shown. Outgoing: the peer's read report arrived.
    /// 受信: 最初に表示した時刻。送信: 相手の既読が届いた時刻。
    #[n(7)]
    pub read_at: Option<u64>,
    /// Incoming: the read report has been queued. 受信: 既読を送る準備が済んだ。
    #[n(8)]
    pub read_reported: bool,
    #[n(9)]
    pub media: Option<MediaRef>,
    /// Group chat, incoming: who sent it. グループの受信: 送ったメンバー。
    #[cbor(n(10), with = "minicbor::bytes")]
    pub member: Option<MemberId>,
    /// Group chat, outgoing: the members it goes to. グループの送信: 送る相手のメンバー。
    #[cbor(n(11), default)]
    pub targets: Vec<Target>,
    /// Group chat: a line of this device's own about `member`.
    /// グループ: `member` について、この端末が自分で書いた行。
    #[n(12)]
    pub notice: Option<Notice>,
}

/// An invitation this device made and has not used yet (spec 14.3).
/// この端末が作り、まだ使っていない招待。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct InviteRecord {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub invite_id: [u8; 16],
    #[cbor(n(2), with = "minicbor::bytes")]
    pub onion_sk: [u8; 64],
    #[cbor(n(3), with = "minicbor::bytes")]
    pub auth_sk: [u8; 32],
    /// The six digits the user passes on another way. 利用者が別の経路で伝える 6 桁。
    #[n(4)]
    pub digits: String,
    #[n(5)]
    pub expires: u64,
}

/// An introduction this device takes part in (spec 14.4).
/// この端末が関わっている紹介。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct IntroRecord {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub intro_id: IntroId,
    #[n(2)]
    pub created: u64,
    #[n(3)]
    pub part: IntroPart,
}

/// This device's part in an introduction. 紹介での、この端末の役割と状態。
#[derive(Clone, Encode, Decode)]
pub(crate) enum IntroPart {
    /// I introduce two of my contacts. 自分が、連絡先の 2 人を引き合わせる。
    #[n(0)]
    Introducer(#[n(0)] Introducing),
    /// I was offered an introduction and have not answered.
    /// 紹介を持ちかけられ、まだ答えていない。
    #[n(1)]
    Offered(#[n(0)] Offer),
    /// I agreed and wait for the other side. 承諾し、相手を待っている。
    #[n(2)]
    Accepted(#[n(0)] Box<Accepted>),
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Introducing {
    #[n(1)]
    pub first: ContactId,
    #[n(2)]
    pub second: ContactId,
    /// Bundles held back until both sides have agreed. 双方が承諾するまで預かっている束。
    #[n(3)]
    pub from_first: Option<ByteVec>,
    #[n(4)]
    pub from_second: Option<ByteVec>,
    /// Both bundles were passed on. 双方の束を渡し終えた。
    #[n(5)]
    pub forwarded: bool,
    /// Ciphertexts passed on so far; after two there is nothing more to do.
    /// 渡し終えた暗号文の数。2 つ渡せば、することはない。
    #[n(6)]
    pub relayed: u8,
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Offer {
    /// The introducer. 紹介者。
    #[n(1)]
    pub from: ContactId,
    #[n(2)]
    pub note: String,
    #[n(3)]
    pub seat: Option<GroupSeat>,
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Accepted {
    #[n(1)]
    pub from: ContactId,
    #[n(2)]
    pub seat: Option<GroupSeat>,
    /// The name the user gave the new contact. 利用者が新しい連絡先に付けた名前。
    #[n(3)]
    pub label: String,
    #[cbor(n(4), with = "minicbor::bytes")]
    pub dh_sk: [u8; 32],
    #[cbor(n(5), with = "minicbor::bytes")]
    pub kem_seed: [u8; 64],
    #[cbor(n(6), with = "minicbor::bytes")]
    pub my_onion_sk: [u8; 64],
    #[cbor(n(7), with = "minicbor::bytes")]
    pub my_auth_sk: [u8; 32],
    #[cbor(n(8), with = "minicbor::bytes")]
    pub deposit_sk: [u8; 32],
    #[cbor(n(9), with = "minicbor::bytes")]
    pub ratchet_sk: [u8; 32],
    /// My bundle as sent: both sides hash the same bytes. 送った自分の束。双方が同じバイト列を使う。
    #[cbor(n(10), with = "minicbor::bytes")]
    pub my_bundle: Vec<u8>,
    #[n(11)]
    pub peer_bundle: Option<ByteVec>,
    /// The secret I made for the other side's key. 相手の鍵に対して自分が作った共有鍵。
    #[cbor(n(12), with = "minicbor::bytes")]
    pub my_shared: Option<[u8; 32]>,
    /// The other side's ciphertext, when it came before its bundle.
    /// 相手の暗号文。束より先に届いたときに置く。
    #[n(13)]
    pub peer_ct: Option<ByteVec>,
}

/// A group this device belongs to (spec 15). この端末が入っているグループ。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct GroupRecord {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub group_id: GroupId,
    #[n(2)]
    pub name: String,
    /// The id its messages are stored under. このグループのメッセージを保存する番号。
    #[n(3)]
    pub chat: ContactId,
    #[cbor(n(4), with = "minicbor::bytes")]
    pub me: MemberId,
    /// Every member, the creator first; includes me. 全メンバー。先頭が作成者。自分を含む。
    #[n(5)]
    pub members: Vec<Member>,
    #[n(6)]
    pub state: GroupState,
    /// My contact for the creator; `None` when I made the group.
    /// 作成者に当たる自分の連絡先。自分が作ったグループでは `None`。
    #[n(7)]
    pub creator: Option<ContactId>,
}

#[derive(Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub(crate) struct Member {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub id: MemberId,
    /// My contact for this member, once known. このメンバーに当たる自分の連絡先。分かったら入る。
    #[n(2)]
    pub contact: Option<ContactId>,
    /// The member said so itself, in our own conversation.
    /// 本人が、2 人の会話の中で名乗った。
    #[n(3)]
    pub named: bool,
    /// A contact that named itself as this member before the creator's
    /// introduction led anywhere.
    /// 作成者の紹介が行き着く前に、このメンバーだと名乗った連絡先。
    #[n(4)]
    pub claimed: Option<ContactId>,
    /// Added by the creator after the user joined: the user did not agree
    /// to meet this member.
    /// 利用者が参加した後に、作成者が足した。利用者は、このメンバーと知り合うことを承諾して
    /// いない。
    #[cbor(n(5), default)]
    pub late: bool,
}

/// Where this device stands in a group. グループでの、この端末の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum GroupState {
    /// Asked to join; the user has not answered. 誘われた。利用者はまだ答えていない。
    #[n(0)]
    Invited,
    /// Taking part. 参加している。
    #[n(1)]
    Joined,
}
/// My own mailbox, as its owner. 自分が持ち主の預かり役。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct OwnMailbox {
    #[n(1)]
    pub label: String,
    #[n(2)]
    pub onion: String,
    #[cbor(n(3), with = "minicbor::bytes")]
    pub admin_sk: [u8; 32],
    #[cbor(n(4), with = "minicbor::bytes")]
    pub mrk: [u8; 32],
    #[n(5)]
    pub counter: u64,
    /// Deposit keys this mailbox must stop allowing. この預かり役に取り消させる、預け入れ用の鍵。
    #[cbor(n(6), default)]
    pub retired: Vec<minicbor::bytes::ByteArray<32>>,
    /// My registration, when this is a public mailbox (spec 6.5); `admin_sk`
    /// is unused then.
    /// 公開の預かり役（仕様 6.5）の場合の、自分の登録。その場合、`admin_sk` は使わない。
    #[n(7)]
    pub seat: Option<PublicSeat>,
}

/// My registration at a public mailbox. 公開の預かり役での、自分の登録。
///
/// ```text
///  slots = contacts + pads, rounded up to 8 / 16 / 32 / 64      (spec 6.5.2)
///  boxes = slots x days first..=last                            what the mailbox holds
///  a contact comes: a pad goes     a contact goes: a pad comes  the count stays
/// ```
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
pub(crate) struct PublicSeat {
    #[cbor(n(1), with = "minicbor::bytes")]
    pub tenant: [u8; 16],
    /// Secrets of made-up contacts: their boxes fill my list, so the mailbox
    /// sees a rounded number of contacts.
    /// 架空の連絡先の秘密。その箱で一覧を埋め、預かり役に見える連絡先の数を、切り上げた値にする。
    #[n(2)]
    pub pads: Vec<minicbor::bytes::ByteArray<32>>,
    /// First and last day whose boxes the mailbox was told to hold.
    /// 預かり役に登録させた箱の、最初の日と最後の日。
    #[n(3)]
    pub first_day: Option<u32>,
    #[n(4)]
    pub last_day: Option<u32>,
    /// Boxes the mailbox is to forget, until it has said so (BOX_DEL).
    /// 預かり役に取り消させる箱。取り消したと応答があるまで持つ（BOX_DEL）。
    #[n(5)]
    pub dropped: Vec<minicbor::bytes::ByteArray<32>>,
    /// The contacts whose boxes the mailbox holds. A contact keeps its slot
    /// when others come: taking it away would leave its boxes there.
    /// 預かり役が箱を持っている連絡先。ほかの連絡先が増えても、枠は動かさない。動かすと、
    /// その箱が預かり役に残る。
    #[cbor(n(6), default)]
    pub seated: Vec<ContactId>,
}

#[derive(Clone, Default, Encode, Decode)]
#[cbor(map)]
pub(crate) struct OwnMailboxes {
    #[n(1)]
    pub list: Vec<OwnMailbox>,
    /// Deposit keys the mailboxes already allow, for contacts still to come.
    /// 預かり役が既に許可している、これから登録する連絡先のための預け入れ用の鍵。
    #[cbor(n(2), default)]
    pub spare: Vec<minicbor::bytes::ByteArray<32>>,
}

pub(crate) fn encode<T: Encode<()>>(value: &T) -> Vec<u8> {
    minicbor::to_vec(value).expect("writing to a Vec cannot fail")
}

#[cfg(test)]
mod tests {
    use minicbor::bytes::ByteVec;

    use super::{Decoder, Held, encode, held_or_bare};

    #[test]
    fn waiting_entries_of_an_older_build_are_read() {
        let bare = encode(&vec![ByteVec::from(vec![7, 8])]);
        let read = held_or_bare(&mut Decoder::new(&bare), &mut ()).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(
            (read[0].plain.as_slice(), read[0].since),
            (&[7, 8][..], None)
        );

        let stamped = encode(&vec![Held {
            plain: vec![9],
            since: Some(5),
        }]);
        let read = held_or_bare(&mut Decoder::new(&stamped), &mut ()).unwrap();
        assert_eq!(
            (read[0].plain.as_slice(), read[0].since),
            (&[9][..], Some(5))
        );
    }
}
