use minicbor::data::Type;
use minicbor::decode::{self, Decoder};
use minicbor::encode::{self, Encoder, Write};
use minicbor::{Decode, Encode};

use crate::contact::Mailbox;
use crate::ops::{GroupOp, GroupWire, Intro, IntroWire, SasStep, SasWire};
use crate::{Error, NONCE_LEN, TAG_LEN, codec};

/// Message id size. msg_id の長さ。
pub const MSG_ID_LEN: usize = 16;
/// Group id size. group_id の長さ。
pub const GROUP_ID_LEN: usize = 16;
/// Member id size. member_id の長さ。
pub const MEMBER_ID_LEN: usize = 8;

/// Random id used to drop duplicates. 重複を除くための乱数の番号。
pub type MsgId = [u8; MSG_ID_LEN];

// Map keys of `Message` (spec 8.2). Message のキー（仕様 8.2）。
const KEY_VERSION: u8 = 1;
const KEY_ID: u8 = 2;
const KEY_KIND: u8 = 3;
const KEY_BODY: u8 = 4;
const KEY_GROUP: u8 = 5;

// Kind numbers (spec 8.2). 種類の番号（仕様 8.2）。
const KIND_TEXT: u64 = 1;
const KIND_VOICE: u64 = 2;
const KIND_IMAGE: u64 = 3;
const KIND_READ: u64 = 5;
const KIND_RECEIPT: u64 = 6;
const KIND_INTRO: u64 = 7;
const KIND_GROUP: u64 = 8;
const KIND_SAS: u64 = 9;
const KIND_MAILBOX_UPDATE: u64 = 10;

// The length of the data, in front of it inside the padded body.
// 詰め物をした本体の中で、データの前に置く長さ。
const MEDIA_LEN_BYTES: usize = 4;
// What the Double Ratchet adds: the sealed header and the seal of the body
// (spec 8.1).
// Double Ratchet が足す分。暗号化したヘッダーと、本文の暗号化の分（仕様 8.1）。
const RATCHET_HEADER_LEN: usize = 80;
const RATCHET_OVERHEAD: usize = RATCHET_HEADER_LEN + NONCE_LEN + TAG_LEN;
// Room left for the map, the id and the group mark around a media body.
// 画像や音声の本体のまわりの、マップ、番号、グループの印のための余裕。
const MEDIA_ROOM: usize = 112;

/// A picture or a voice message. Every one of a kind is padded to the same
/// size, so its size tells nothing about its content (spec 7.5).
/// 画像と音声。同じ種類のものは全て同じ大きさに詰めるので、大きさから中身は分からない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    /// A voice message: one 64 KiB block. 音声。64 KiB の塊 1 つ。
    Voice,
    /// A picture: one 512 KiB block. 画像。512 KiB の塊 1 つ。
    Image,
}

impl MediaKind {
    /// The block that carries one. 1 件を運ぶ塊。
    pub const fn block(self) -> crate::BlockSize {
        match self {
            Self::Voice => crate::BlockSize::Voice,
            Self::Image => crate::BlockSize::Image,
        }
    }

    /// Size of every encrypted message of this kind: it fills one block at a
    /// mailbox, after the name and the index a deposit puts in front.
    /// この種類の暗号化メッセージの大きさ。預け入れが前に付ける名前と番号を除いて、預かり役の
    /// 塊 1 つをちょうど埋める。
    pub const fn sealed_len(self) -> usize {
        self.block().body_max() - crate::MSG_TAG_LEN - crate::DEPOSIT_INDEX_LEN
    }

    /// Size of every message of this kind before encryption.
    /// この種類のメッセージの、暗号化する前の大きさ。
    pub const fn plain_len(self) -> usize {
        self.sealed_len() - RATCHET_OVERHEAD
    }

    /// The most data one can carry. 1 件で運べるデータの上限。
    pub const fn data_max(self) -> usize {
        self.plain_len() - MEDIA_ROOM - MEDIA_LEN_BYTES
    }
}

const FIELDS_PLAIN: u64 = 4;
const FIELDS_GROUP: u64 = 5;

/// Marks a message as sent to a group (spec 15). グループ宛ての印（仕様 15 章）。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct GroupRef {
    /// Which group. どのグループか。
    #[cbor(n(1), with = "minicbor::bytes")]
    pub group_id: [u8; GROUP_ID_LEN],
    /// Which member sent it. 送ったメンバー。
    #[cbor(n(2), with = "minicbor::bytes")]
    pub member_id: [u8; MEMBER_ID_LEN],
}

/// `MAILBOX_UPDATE` (spec 6.2): replaces the receiver's list for this contact.
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
struct MailboxUpdate {
    #[n(1)]
    mailboxes: Vec<Mailbox>,
}

/// The kinds this version handles. この版が扱う種類。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// Text typed by the user. 利用者が入力した文字列。
    Text(String),
    /// A voice message, padded; see [`Message::media`]. 音声。詰め物つき。
    Voice(Vec<u8>),
    /// A picture, padded; see [`Message::media`]. 画像。詰め物つき。
    Image(Vec<u8>),
    /// Ids the receiver has displayed. 表示済みの msg_id。
    Read(Vec<MsgId>),
    /// Ids the receiver's device has stored. 受け取った msg_id。
    Receipt(Vec<MsgId>),
    /// A step of an introduction (spec 14.4). 紹介の手順の 1 つ。
    Intro(Intro),
    /// Group management (spec 15). グループの管理。
    Group(GroupOp),
    /// A step towards the emoji of an introduced contact. 紹介した連絡先の絵記号の準備。
    Sas(SasStep),
    /// The sender's current mailboxes for this contact. この相手に教える預かり役の全て。
    MailboxUpdate(Vec<Mailbox>),
}

/// A message before Double Ratchet encryption (spec 8.2). Carries no time:
/// each device counts expiry from when it received the message.
/// Double Ratchet で暗号化する前のメッセージ。時刻は含めない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Random id. 乱数の番号。
    pub id: MsgId,
    /// Kind and content. 種類と中身。
    pub body: Body,
    /// Present only for group messages. グループ宛てのときだけ。
    pub group: Option<GroupRef>,
}

impl Message {
    /// Deterministic CBOR. 決定的な CBOR。
    pub fn to_bytes(&self) -> Vec<u8> {
        codec::encode(self)
    }

    /// A picture or a voice message, padded so that the encoded message has
    /// exactly [`MediaKind::plain_len`] bytes, with or without a group mark.
    /// 画像または音声のメッセージ。符号化した長さが、グループの印の有無にかかわらず、ちょうど
    /// `MediaKind::plain_len` になるよう詰め物をする。
    pub fn media(
        id: MsgId,
        kind: MediaKind,
        data: &[u8],
        group: Option<GroupRef>,
    ) -> Result<Self, Error> {
        if data.len() > kind.data_max() {
            return Err(Error::Size);
        }

        let wrap = |body: Vec<u8>| match kind {
            MediaKind::Voice => Body::Voice(body),
            MediaKind::Image => Body::Image(body),
        };
        let mut message = Self {
            id,
            body: wrap(Vec::new()),
            group,
        };
        // The length of the empty message tells how much the rest may take.
        // 空のメッセージの長さから、残りに使える量が分かる。
        let mut padded = vec![0u8; kind.plain_len() - MEDIA_ROOM];
        padded[..MEDIA_LEN_BYTES].copy_from_slice(&(data.len() as u32).to_be_bytes());
        padded[MEDIA_LEN_BYTES..MEDIA_LEN_BYTES + data.len()].copy_from_slice(data);
        message.body = wrap(padded.clone());
        let short = kind.plain_len() - message.to_bytes().len();
        padded.resize(padded.len() + short, 0);
        message.body = wrap(padded);
        if message.to_bytes().len() != kind.plain_len() {
            return Err(Error::Size);
        }

        Ok(message)
    }

    /// A voice message without the padding, for local mode: 64 KiB would
    /// not travel in envelopes (spec 18.4).
    /// 詰め物のない音声。ローカルモード用。64 KiB は、封筒では運べない。
    pub fn voice_bare(id: MsgId, data: &[u8], group: Option<GroupRef>) -> Self {
        let mut body = (data.len() as u32).to_be_bytes().to_vec();
        body.extend_from_slice(data);

        Self {
            id,
            body: Body::Voice(body),
            group,
        }
    }

    /// The data inside a padded voice or picture body. 詰め物をした本体の中のデータ。
    pub fn media_data(padded: &[u8]) -> Result<&[u8], Error> {
        let (len, rest) = padded
            .split_first_chunk::<MEDIA_LEN_BYTES>()
            .ok_or(Error::Malformed)?;
        let len = u32::from_be_bytes(*len) as usize;

        rest.get(..len).ok_or(Error::Malformed)
    }

    /// Strict decode. A newer version or an unhandled kind is reported as such.
    /// 厳密に復号する。新しい版と未対応の種類は区別して返す。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut probe = Decoder::new(bytes);
        let head = Head::read(&mut probe).map_err(|_| Error::Malformed)?;
        codec::check_version(head.version)?;
        if !is_handled(head.kind) {
            return Err(Error::Unsupported(head.kind));
        }

        codec::decode(bytes)
    }
}

fn is_handled(kind: u64) -> bool {
    matches!(
        kind,
        KIND_TEXT
            | KIND_VOICE
            | KIND_IMAGE
            | KIND_READ
            | KIND_RECEIPT
            | KIND_INTRO
            | KIND_GROUP
            | KIND_SAS
            | KIND_MAILBOX_UPDATE
    )
}

/// The fields that precede the body, in wire order. 本体より前にある欄。
struct Head {
    fields: u64,
    version: u64,
    id: MsgId,
    kind: u64,
}

impl Head {
    fn read(d: &mut Decoder<'_>) -> Result<Self, decode::Error> {
        let fields = d
            .map()?
            .ok_or_else(|| decode::Error::message("indefinite map"))?;
        expect_key(d, KEY_VERSION)?;
        let version = d.u64()?;
        expect_key(d, KEY_ID)?;
        let id = minicbor::bytes::decode(d, &mut ())?;
        expect_key(d, KEY_KIND)?;
        let kind = d.u64()?;

        Ok(Self {
            fields,
            version,
            id,
            kind,
        })
    }
}

fn expect_key(d: &mut Decoder<'_>, key: u8) -> Result<(), decode::Error> {
    if d.u8()? != key {
        return Err(decode::Error::message("unexpected key"));
    }

    Ok(())
}

impl Body {
    fn kind(&self) -> u64 {
        match self {
            Self::Text(_) => KIND_TEXT,
            Self::Voice(_) => KIND_VOICE,
            Self::Image(_) => KIND_IMAGE,
            Self::Read(_) => KIND_READ,
            Self::Receipt(_) => KIND_RECEIPT,
            Self::Intro(_) => KIND_INTRO,
            Self::Group(_) => KIND_GROUP,
            Self::Sas(_) => KIND_SAS,
            Self::MailboxUpdate(_) => KIND_MAILBOX_UPDATE,
        }
    }

    fn write<W: Write>(&self, e: &mut Encoder<W>) -> Result<(), encode::Error<W::Error>> {
        match self {
            Self::Text(text) => e.str(text).map(|_| ()),
            Self::Voice(padded) | Self::Image(padded) => e.bytes(padded).map(|_| ()),
            Self::Read(ids) | Self::Receipt(ids) => write_ids(ids, e),
            Self::Intro(intro) => e.encode(IntroWire::from(intro)).map(|_| ()),
            Self::Group(op) => e.encode(GroupWire::from(op)).map(|_| ()),
            Self::Sas(step) => e.encode(SasWire::from(step)).map(|_| ()),
            Self::MailboxUpdate(list) => e
                .encode(MailboxUpdate {
                    mailboxes: list.clone(),
                })
                .map(|_| ()),
        }
    }

    fn read(kind: u64, d: &mut Decoder<'_>) -> Result<Self, decode::Error> {
        match kind {
            KIND_TEXT => Ok(Self::Text(d.str()?.to_owned())),
            KIND_VOICE => Ok(Self::Voice(d.bytes()?.to_vec())),
            KIND_IMAGE => Ok(Self::Image(d.bytes()?.to_vec())),
            KIND_READ => Ok(Self::Read(read_ids(d)?)),
            KIND_RECEIPT => Ok(Self::Receipt(read_ids(d)?)),
            KIND_INTRO => {
                let intro = d.decode::<IntroWire>()?.into_intro();
                intro.map(Self::Intro).ok_or_else(bad_fields)
            }
            KIND_GROUP => {
                let op = d.decode::<GroupWire>()?.into_op();
                op.map(Self::Group).ok_or_else(bad_fields)
            }
            KIND_SAS => {
                let step = d.decode::<SasWire>()?.into_step();
                step.map(Self::Sas).ok_or_else(bad_fields)
            }
            KIND_MAILBOX_UPDATE => Ok(Self::MailboxUpdate(d.decode::<MailboxUpdate>()?.mailboxes)),
            _ => Err(decode::Error::message("unsupported kind")),
        }
    }
}

fn bad_fields() -> decode::Error {
    decode::Error::message("fields do not fit the operation")
}

fn write_ids<W: Write>(ids: &[MsgId], e: &mut Encoder<W>) -> Result<(), encode::Error<W::Error>> {
    e.array(ids.len() as u64)?;
    for id in ids {
        e.bytes(id)?;
    }

    Ok(())
}

fn read_ids(d: &mut Decoder<'_>) -> Result<Vec<MsgId>, decode::Error> {
    if d.datatype()? != Type::Array {
        return Err(decode::Error::message("expected array"));
    }

    let count = d
        .array()?
        .ok_or_else(|| decode::Error::message("indefinite array"))?;
    let mut ids = Vec::new();
    for _ in 0..count {
        ids.push(minicbor::bytes::decode(d, &mut ())?);
    }

    Ok(ids)
}

impl<C> Encode<C> for Message {
    fn encode<W: Write>(
        &self,
        e: &mut Encoder<W>,
        _: &mut C,
    ) -> Result<(), encode::Error<W::Error>> {
        let fields = if self.group.is_some() {
            FIELDS_GROUP
        } else {
            FIELDS_PLAIN
        };
        e.map(fields)?;
        e.u8(KEY_VERSION)?.u8(crate::VERSION)?;
        e.u8(KEY_ID)?.bytes(&self.id)?;
        e.u8(KEY_KIND)?.u64(self.body.kind())?;
        e.u8(KEY_BODY)?;
        self.body.write(e)?;

        if let Some(group) = &self.group {
            e.u8(KEY_GROUP)?.encode(group)?;
        }

        Ok(())
    }
}

impl<'b, C> Decode<'b, C> for Message {
    fn decode(d: &mut Decoder<'b>, _: &mut C) -> Result<Self, decode::Error> {
        let head = Head::read(d)?;
        expect_key(d, KEY_BODY)?;
        let body = Body::read(head.kind, d)?;

        let group = match head.fields {
            FIELDS_PLAIN => None,
            FIELDS_GROUP => {
                expect_key(d, KEY_GROUP)?;
                Some(d.decode()?)
            }
            _ => return Err(decode::Error::message("unexpected field count")),
        };

        Ok(Self {
            id: head.id,
            body,
            group,
        })
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    fn group() -> Option<GroupRef> {
        Some(GroupRef {
            group_id: [5; GROUP_ID_LEN],
            member_id: [6; MEMBER_ID_LEN],
        })
    }

    #[test]
    fn every_media_message_has_the_same_length() {
        for kind in [MediaKind::Voice, MediaKind::Image] {
            for (data, group) in [
                (vec![], None),
                (vec![7; 1000], group()),
                (vec![7; kind.data_max()], None),
                (vec![7; kind.data_max()], group()),
            ] {
                let message = Message::media([1; MSG_ID_LEN], kind, &data, group).unwrap();
                let bytes = message.to_bytes();
                assert_eq!(bytes.len(), kind.plain_len());

                let read = Message::from_bytes(&bytes).unwrap();
                let (Body::Voice(padded) | Body::Image(padded)) = &read.body else {
                    panic!("not media");
                };
                assert_eq!(Message::media_data(padded).unwrap(), &data[..]);
            }
        }
    }

    #[test]
    fn too_much_data_is_refused() {
        let kind = MediaKind::Voice;
        let data = vec![0; kind.data_max() + 1];

        assert_eq!(
            Message::media([1; MSG_ID_LEN], kind, &data, None).err(),
            Some(Error::Size)
        );
    }

    #[test]
    fn a_voice_message_holds_what_the_codec_makes() {
        // The codec keeps a recording under 65,000 bytes. 符号化は、録音を 65,000 バイト未満に収める。
        assert!(MediaKind::Voice.data_max() >= 65_000);
        assert!(MediaKind::Image.data_max() >= 520_000);
    }

    #[test]
    fn a_length_beyond_the_body_is_refused() {
        assert!(Message::media_data(&[0, 0, 0, 9, 1, 2]).is_err());
        assert!(Message::media_data(&[0, 0]).is_err());
    }

    #[test]
    fn control_bodies_round_trip() {
        use crate::ops::{GroupOp, Intro, SasStep};

        let bodies = [
            Body::Intro(Intro::Offer {
                intro_id: [1; 16],
                note: "from work".into(),
                seat: None,
            }),
            Body::Intro(Intro::Kem {
                intro_id: [1; 16],
                ct: vec![9; 1088],
            }),
            Body::Group(GroupOp::Create {
                group_id: [2; 16],
                name: "team".into(),
                members: vec![[3; 8], [4; 8]],
                you: [4; 8],
            }),
            Body::Group(GroupOp::Leave {
                group_id: [2; 16],
                member_id: [4; 8],
            }),
            Body::Sas(SasStep::Nonce([8; 32])),
        ];
        for body in bodies {
            let message = Message {
                id: [1; MSG_ID_LEN],
                body,
                group: None,
            };

            assert_eq!(Message::from_bytes(&message.to_bytes()).unwrap(), message);
        }
    }
}
