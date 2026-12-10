//! Bodies of the control messages: introductions, groups, emoji set-up
//! (spec 14.4, 15).
//! 制御用のメッセージの本体。紹介、グループ、絵記号の準備（仕様 14.4、15 章）。

use minicbor::bytes::{ByteArray, ByteVec};
use minicbor::{Decode, Encode};

use crate::message::{GROUP_ID_LEN, MEMBER_ID_LEN};
use crate::{ContactPayload, KEY_LEN};

/// Introduction id size. intro_id の長さ。
pub const INTRO_ID_LEN: usize = 16;
/// Size of a tag that names a contact both sides already have.
/// 双方が既に持っている連絡先を指す目印の長さ。
pub const KNOWN_TAG_LEN: usize = 8;
/// Size of Ra, Rb and the commit. Ra、Rb、約束の長さ。
pub const SAS_NONCE_LEN: usize = 32;

/// Names an introduction. 紹介の番号。
pub type IntroId = [u8; INTRO_ID_LEN];
/// Names a group. グループの番号。
pub type GroupId = [u8; GROUP_ID_LEN];
/// Names a member inside one group. グループの中でメンバーを指す番号。
pub type MemberId = [u8; MEMBER_ID_LEN];

const OP_OFFER: u8 = 1;
const OP_ACCEPT: u8 = 2;
const OP_FORWARD: u8 = 3;
const OP_KEM: u8 = 4;

const OP_CREATE: u8 = 1;
const OP_HELLO: u8 = 2;
const OP_UPDATE: u8 = 3;
const OP_LEAVE: u8 = 4;

const OP_COMMIT: u8 = 1;
const OP_NONCE: u8 = 2;
const OP_REVEAL: u8 = 3;

/// Says that an introduction is to a member of a group. 紹介の相手が、グループのメンバーであること。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct GroupSeat {
    /// Which group. どのグループか。
    #[cbor(n(1), with = "minicbor::bytes")]
    pub group_id: GroupId,
    /// The member the receiver is introduced to. 受け手が紹介される相手のメンバー番号。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub member_id: MemberId,
}

/// What each introduced side hands to the other through the introducer.
/// 紹介される側が、紹介者を通して相手に渡すもの。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct IntroBundle {
    /// X25519 public key. X25519 の公開鍵。
    #[cbor(n(1), with = "minicbor::bytes")]
    pub pk: [u8; KEY_LEN],
    /// ML-KEM-768 encapsulation key. ML-KEM-768 の公開鍵。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub ek: Vec<u8>,
    /// Contact data, as in the in-person exchange. 対面の交換と同じ連絡先データ。
    #[n(3)]
    pub contact: ContactPayload,
    /// One tag per contact the sender has, filled up with random ones. The
    /// other side recognises the tag of a contact the two already share;
    /// the introducer cannot.
    /// 送り手が持つ連絡先ごとの目印。乱数で数を埋める。相手は、2 人が既に登録済みなら、その
    /// 目印に気づく。紹介者には分からない。
    #[n(4)]
    pub known: Vec<ByteArray<KNOWN_TAG_LEN>>,
}

impl IntroBundle {
    /// Deterministic CBOR: what both sides hash. 決定的な CBOR。双方がハッシュに入れる形。
    pub fn to_bytes(&self) -> Vec<u8> {
        crate::codec::encode(self)
    }

    /// Strict decode. 厳密に復号する。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, crate::Error> {
        crate::codec::decode(bytes)
    }
}

/// `INTRO_*` (spec 14.4). The ML-KEM ciphertexts travel through the
/// introducer too: before the contact secret exists, the two have no other
/// way to each other.
/// ML-KEM の暗号文も紹介者を通す。CRS ができる前は、2 人の間にほかの通り道がないため。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intro {
    /// The introducer asks. 紹介者が持ちかける。
    Offer {
        /// Names the introduction. 紹介の番号。
        intro_id: IntroId,
        /// A word from the introducer. 紹介者のひとこと。
        note: String,
        /// Set when a group's creator introduces two members. グループの作成者による紹介のとき。
        seat: Option<GroupSeat>,
    },
    /// A side agrees and hands over its bundle. 承諾し、自分の束を渡す。
    Accept {
        /// Names the introduction. 紹介の番号。
        intro_id: IntroId,
        /// The sender's bundle. 送り手の束。
        bundle: IntroBundle,
    },
    /// The introducer passes on the other side's bundle. 紹介者が、相手の束を渡す。
    Forward {
        /// Names the introduction. 紹介の番号。
        intro_id: IntroId,
        /// The other side's bundle. 相手の束。
        bundle: IntroBundle,
    },
    /// An ML-KEM ciphertext for the other side: to the introducer, who
    /// passes it on unchanged.
    /// 相手宛ての ML-KEM の暗号文。紹介者に送り、紹介者がそのまま相手に渡す。
    Kem {
        /// Names the introduction. 紹介の番号。
        intro_id: IntroId,
        /// The ciphertext. 暗号文。
        ct: Vec<u8>,
    },
}

#[derive(Encode, Decode)]
#[cbor(map)]
pub(crate) struct IntroWire {
    #[n(1)]
    op: u8,
    #[cbor(n(2), with = "minicbor::bytes")]
    intro_id: IntroId,
    #[n(3)]
    note: Option<String>,
    #[n(4)]
    seat: Option<GroupSeat>,
    #[n(5)]
    bundle: Option<IntroBundle>,
    #[n(6)]
    ct: Option<ByteVec>,
}

impl From<&Intro> for IntroWire {
    fn from(intro: &Intro) -> Self {
        let mut wire = Self {
            op: 0,
            intro_id: [0; INTRO_ID_LEN],
            note: None,
            seat: None,
            bundle: None,
            ct: None,
        };
        match intro {
            Intro::Offer {
                intro_id,
                note,
                seat,
            } => {
                (wire.op, wire.intro_id) = (OP_OFFER, *intro_id);
                wire.note = Some(note.clone());
                wire.seat = seat.clone();
            }
            Intro::Accept { intro_id, bundle } => {
                (wire.op, wire.intro_id) = (OP_ACCEPT, *intro_id);
                wire.bundle = Some(bundle.clone());
            }
            Intro::Forward { intro_id, bundle } => {
                (wire.op, wire.intro_id) = (OP_FORWARD, *intro_id);
                wire.bundle = Some(bundle.clone());
            }
            Intro::Kem { intro_id, ct } => {
                (wire.op, wire.intro_id) = (OP_KEM, *intro_id);
                wire.ct = Some(ct.clone().into());
            }
        }

        wire
    }
}

impl IntroWire {
    /// `None` when a field is missing or one too many is present.
    /// 欄が足りない、または余分な欄があれば `None`。
    pub(crate) fn into_intro(self) -> Option<Intro> {
        let intro_id = self.intro_id;
        match (self.op, self.note, self.seat, self.bundle, self.ct) {
            (OP_OFFER, Some(note), seat, None, None) => Some(Intro::Offer {
                intro_id,
                note,
                seat,
            }),
            (OP_ACCEPT, None, None, Some(bundle), None) => Some(Intro::Accept { intro_id, bundle }),
            (OP_FORWARD, None, None, Some(bundle), None) => {
                Some(Intro::Forward { intro_id, bundle })
            }
            (OP_KEM, None, None, None, Some(ct)) => Some(Intro::Kem {
                intro_id,
                ct: ct.into(),
            }),
            _ => None,
        }
    }
}

/// `GROUP_*` (spec 15). グループの管理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupOp {
    /// The creator tells one member about the group. 作成者が、メンバー 1 人にグループを伝える。
    Create {
        /// Names the group. グループの番号。
        group_id: GroupId,
        /// The group's name. グループの名前。
        name: String,
        /// Every member, the creator first. 全メンバー。先頭が作成者。
        members: Vec<MemberId>,
        /// The receiver's own number. 受け手自身の番号。
        you: MemberId,
    },
    /// "This number is me", said over the one-to-one conversation.
    /// 「この番号は自分」。1 対 1 の会話の中で名乗る。
    Hello {
        /// Names the group. グループの番号。
        group_id: GroupId,
        /// The sender's number. 送り手の番号。
        member_id: MemberId,
    },
    /// The creator changes the members. 作成者が、メンバーを変える。
    Update {
        /// Names the group. グループの番号。
        group_id: GroupId,
        /// Every member now, the creator first. 現在の全メンバー。先頭が作成者。
        members: Vec<MemberId>,
    },
    /// A member leaves. メンバーが抜ける。
    Leave {
        /// Names the group. グループの番号。
        group_id: GroupId,
        /// The sender's number. 送り手の番号。
        member_id: MemberId,
    },
}

#[derive(Encode, Decode)]
#[cbor(map)]
pub(crate) struct GroupWire {
    #[n(1)]
    op: u8,
    #[cbor(n(2), with = "minicbor::bytes")]
    group_id: GroupId,
    #[n(3)]
    name: Option<String>,
    #[n(4)]
    members: Option<Vec<ByteArray<MEMBER_ID_LEN>>>,
    #[n(5)]
    member_id: Option<ByteArray<MEMBER_ID_LEN>>,
}

fn wire_members(members: &[MemberId]) -> Option<Vec<ByteArray<MEMBER_ID_LEN>>> {
    Some(members.iter().map(|member| (*member).into()).collect())
}

fn plain_members(members: Vec<ByteArray<MEMBER_ID_LEN>>) -> Vec<MemberId> {
    members.into_iter().map(|member| *member).collect()
}

impl From<&GroupOp> for GroupWire {
    fn from(op: &GroupOp) -> Self {
        match op {
            GroupOp::Create {
                group_id,
                name,
                members,
                you,
            } => Self {
                op: OP_CREATE,
                group_id: *group_id,
                name: Some(name.clone()),
                members: wire_members(members),
                member_id: Some((*you).into()),
            },
            GroupOp::Hello {
                group_id,
                member_id,
            } => Self {
                op: OP_HELLO,
                group_id: *group_id,
                name: None,
                members: None,
                member_id: Some((*member_id).into()),
            },
            GroupOp::Update { group_id, members } => Self {
                op: OP_UPDATE,
                group_id: *group_id,
                name: None,
                members: wire_members(members),
                member_id: None,
            },
            GroupOp::Leave {
                group_id,
                member_id,
            } => Self {
                op: OP_LEAVE,
                group_id: *group_id,
                name: None,
                members: None,
                member_id: Some((*member_id).into()),
            },
        }
    }
}

impl GroupWire {
    pub(crate) fn into_op(self) -> Option<GroupOp> {
        let group_id = self.group_id;
        match (self.op, self.name, self.members, self.member_id) {
            (OP_CREATE, Some(name), Some(members), Some(you)) => Some(GroupOp::Create {
                group_id,
                name,
                members: plain_members(members),
                you: *you,
            }),
            (OP_HELLO, None, None, Some(member_id)) => Some(GroupOp::Hello {
                group_id,
                member_id: *member_id,
            }),
            (OP_UPDATE, None, Some(members), None) => Some(GroupOp::Update {
                group_id,
                members: plain_members(members),
            }),
            (OP_LEAVE, None, None, Some(member_id)) => Some(GroupOp::Leave {
                group_id,
                member_id: *member_id,
            }),
            _ => None,
        }
    }
}

/// The commit and reveal that precede the emoji of an introduced contact
/// (spec 14.4), in the order of KX9 to KX11.
/// 紹介で登録した連絡先の絵記号の前に行う、約束と公開。順序は KX9〜KX11 と同じ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SasStep {
    /// `SHA-256(Ra)` from the starting side. 開始側からの `SHA-256(Ra)`。
    Commit([u8; SAS_NONCE_LEN]),
    /// Rb from the answering side. 応答側からの Rb。
    Nonce([u8; SAS_NONCE_LEN]),
    /// Ra from the starting side. 開始側からの Ra。
    Reveal([u8; SAS_NONCE_LEN]),
}

#[derive(Encode, Decode)]
#[cbor(map)]
pub(crate) struct SasWire {
    #[n(1)]
    op: u8,
    #[cbor(n(2), with = "minicbor::bytes")]
    value: [u8; SAS_NONCE_LEN],
}

impl From<&SasStep> for SasWire {
    fn from(step: &SasStep) -> Self {
        let (op, value) = match step {
            SasStep::Commit(value) => (OP_COMMIT, *value),
            SasStep::Nonce(value) => (OP_NONCE, *value),
            SasStep::Reveal(value) => (OP_REVEAL, *value),
        };

        Self { op, value }
    }
}

impl SasWire {
    pub(crate) fn into_step(self) -> Option<SasStep> {
        match self.op {
            OP_COMMIT => Some(SasStep::Commit(self.value)),
            OP_NONCE => Some(SasStep::Nonce(self.value)),
            OP_REVEAL => Some(SasStep::Reveal(self.value)),
            _ => None,
        }
    }
}
