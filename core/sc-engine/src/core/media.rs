//! Pictures and voice messages (spec 8.3, 8.3.1).
//! 画像と音声（仕様 8.3、8.3.1）。
//!
//! ```text
//!  message row ── MediaRef { key } ──▶ media row: seal(key, data)
//!  erasing the message row erases the only key to the media row (spec 8.4)
//! ```

use sc_crypto::Secret;
use sc_proto::{Body, GroupRef, MediaKind, MemberId, Message, MsgId};
use sc_ratchet::Ratchet;

use super::{
    Changes, Core, LOCAL_VOICE_MAX_SECS, Mode, Receipts, control, is_unread, is_voice, media_row,
    outgoing_row, queue, queued_row, random_bytes, random_msg_id, row_id,
};
use crate::Error;
use crate::records::{ContactId, Flow, MediaRef, MediaType, MessageRecord, Place, Queued, encode};

/// Longest voice message in seconds (spec 8.3.1, provisional).
/// 音声 1 件の上限（秒。暫定）。
pub const VOICE_MAX_SECS: u16 = 80;
// A voice message carries its length in front, so the chat can show it
// without decoding the sound.
// 音声は、先頭に長さ（秒）を持つ。音を復号しなくても、トークに長さを出せる。
const SECONDS_LEN: usize = 2;

/// A group chat a picture or a voice message belongs to. 画像や音声が属するグループのトーク。
pub(super) struct InGroup {
    pub chat: ContactId,
    pub member: MemberId,
}

impl Core {
    /// Queues a picture: JPEG bytes the app has drawn anew, without
    /// metadata (spec 8.3).
    /// 画像を送る準備をする。アプリが描き直した、メタデータのない JPEG を渡す（仕様 8.3）。
    pub fn send_image(
        &mut self,
        contact: ContactId,
        jpeg: &[u8],
        now: u64,
    ) -> Result<MsgId, Error> {
        self.whole(|core| core.send_image_steps(contact, jpeg, now))
    }

    fn send_image_steps(
        &mut self,
        contact: ContactId,
        jpeg: &[u8],
        now: u64,
    ) -> Result<MsgId, Error> {
        let id = random_msg_id()?;
        let message = self.image_message(id, jpeg, None)?;
        let row = self.media_row_for(id, MediaType::Image, jpeg, 0, now)?;
        self.queue_media(contact, &message)?;
        self.store_media(contact, row, jpeg)?;

        Ok(id)
    }

    /// Queues a voice message of `seconds` seconds: the packed Opus data
    /// (spec 8.3.1).
    /// `seconds` 秒の音声を送る準備をする。詰めた Opus のデータを渡す（仕様 8.3.1）。
    pub fn send_voice(
        &mut self,
        contact: ContactId,
        packed: &[u8],
        seconds: u16,
        now: u64,
    ) -> Result<MsgId, Error> {
        self.whole(|core| core.send_voice_steps(contact, packed, seconds, now))
    }

    fn send_voice_steps(
        &mut self,
        contact: ContactId,
        packed: &[u8],
        seconds: u16,
        now: u64,
    ) -> Result<MsgId, Error> {
        let id = random_msg_id()?;
        let message = self.voice_message(id, packed, seconds, None)?;
        let row = self.media_row_for(id, MediaType::Voice, packed, seconds, now)?;
        self.queue_media(contact, &message)?;
        self.store_media(contact, row, packed)?;

        Ok(id)
    }

    /// The picture or the voice data of one chat line. トークの 1 行の、画像または音声のデータ。
    pub fn media(&self, chat: ContactId, msg_id: &MsgId) -> Result<Vec<u8>, Error> {
        let (_, row) = self.row(chat, msg_id)?;
        let media = row.media.ok_or(Error::NotFound)?;
        let sealed = self
            .store
            .setting(&media_row(chat, msg_id))?
            .ok_or(Error::NotFound)?;

        sc_crypto::open(&Secret::new(media.key), msg_id, &sealed)
            .map_err(|_| sc_store::Error::Corrupt.into())
    }

    /// A voice message was played: from the first time on it counts as read
    /// (spec 8.4). Returns true when that changed something.
    /// 音声を再生した。最初の再生から、既読として扱う（仕様 8.4）。変化があれば真を返す。
    pub fn mark_played(
        &mut self,
        chat: ContactId,
        msg_id: &MsgId,
        now: u64,
    ) -> Result<bool, Error> {
        self.whole(|core| core.mark_played_steps(chat, msg_id, now))
    }

    fn mark_played_steps(
        &mut self,
        chat: ContactId,
        msg_id: &MsgId,
        now: u64,
    ) -> Result<bool, Error> {
        let (_, mut row) = self.row(chat, msg_id)?;
        if !is_unread(&row) || !is_voice(&row) {
            return Ok(false);
        }
        row.read_at = Some(now);
        row.read_reported = true;
        self.save_rows(chat, std::slice::from_ref(&row))?;

        // Groups get no read reports (spec 15). グループでは既読を送らない。
        let direct = self.contacts.contains_key(&chat);
        if direct && self.receipts == Receipts::Returned {
            let record = self.contacts.get_mut(&chat).ok_or(Error::NotFound)?;
            queue(
                record,
                &control(Body::Read(vec![*msg_id]))?,
                self.mode.route(),
            )?;
            self.save_contact(chat)?;
        }

        Ok(true)
    }

    /// Stores a picture or a voice message that arrived. One that does not
    /// parse is dropped without a word to the sender.
    /// 届いた画像または音声を保存する。形が正しくないものは、送り手に何も返さずに捨てる。
    pub(super) fn take_media(
        &mut self,
        contact: ContactId,
        msg_id: MsgId,
        kind: MediaType,
        padded: &[u8],
        group: Option<InGroup>,
        now: u64,
    ) -> Result<Changes, Error> {
        let Ok(data) = Message::media_data(padded) else {
            return Ok(Changes::default());
        };
        let Some((seconds, data)) = split_seconds(kind, data) else {
            return Ok(Changes::default());
        };

        let mut row = MessageRecord {
            flow: Flow::Incoming,
            ..self.media_row_for(msg_id, kind, data, seconds, now)?
        };
        let chat = match &group {
            Some(group) => group.chat,
            None => contact,
        };
        row.member = group.map(|group| group.member);
        self.acknowledge(contact, msg_id)?;
        self.save_contact(contact)?;
        self.store_media(chat, row, data)?;

        Ok(super::chat_changed(chat))
    }

    /// The names of the media rows of a chat, to erase them with it.
    /// トークの画像や音声の行の名前。トークと一緒に消すために使う。
    pub(super) fn media_rows(&self, chat: ContactId) -> Result<Vec<String>, Error> {
        Ok(self
            .records(chat)?
            .iter()
            .filter(|(_, row)| row.media.is_some())
            .map(|(_, row)| media_row(chat, &row.msg_id))
            .collect())
    }

    pub(super) fn row(
        &self,
        chat: ContactId,
        msg_id: &MsgId,
    ) -> Result<(sc_store::RowId, MessageRecord), Error> {
        self.records(chat)?
            .into_iter()
            .find(|(_, row)| row.msg_id == *msg_id)
            .ok_or(Error::NotFound)
    }

    /// A chat line for a picture or a voice message, with a fresh key for
    /// its data.
    /// 画像または音声のための、トークの 1 行。データ用の鍵を新しく作る。
    pub(super) fn media_row_for(
        &self,
        msg_id: MsgId,
        kind: MediaType,
        data: &[u8],
        seconds: u16,
        now: u64,
    ) -> Result<MessageRecord, Error> {
        let mut row = outgoing_row(msg_id, "", now);
        row.media = Some(MediaRef {
            kind,
            key: random_bytes()?,
            bytes: data.len() as u32,
            seconds: seconds.min(VOICE_MAX_SECS),
        });

        Ok(row)
    }

    /// Writes the chat line and its data together. トークの行と、そのデータを一緒に書く。
    pub(super) fn store_media(
        &mut self,
        chat: ContactId,
        row: MessageRecord,
        data: &[u8],
    ) -> Result<(), Error> {
        let media = row.media.as_ref().ok_or(Error::NotFound)?;
        let sealed = sc_crypto::seal(&Secret::new(media.key), &row.msg_id, data)
            .map_err(|_| Error::Random)?;
        let batch = self.store.batch()?;
        batch.put_message(chat, row_id(chat, &row.msg_id), &encode(&row))?;
        batch.put_setting(&media_row(chat, &row.msg_id), &sealed)?;

        Ok(batch.commit()?)
    }

    /// Encrypts a picture or a voice message for `contact` and keeps the
    /// ciphertext in a row of its own.
    /// 画像または音声を `contact` 宛てに暗号化し、暗号文を専用の行に置く。
    pub(super) fn queue_media(
        &mut self,
        contact: ContactId,
        message: &Message,
    ) -> Result<(), Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        let mut ratchet = Ratchet::from_bytes(&record.ratchet).ok_or(sc_store::Error::Corrupt)?;
        // Before A's first message B cannot encrypt, and half a megabyte
        // must not wait inside the contact record.
        // A の最初の 1 通が届く前の B は暗号化できない。0.5 MB を、連絡先の記録の中で
        // 待たせるわけにはいかない。
        if !ratchet.can_send() {
            return Err(Error::NotReady);
        }

        let ciphertext = ratchet
            .encrypt(&message.to_bytes())
            .map_err(|_| Error::Random)?;
        record.ratchet = ratchet.to_bytes().to_vec();
        record.outbox.push(Queued {
            msg_id: message.id,
            ciphertext: Vec::new(),
            place: Place::OwnRow,
            route: self.mode.route(),
            leaves_at: None,
            written: true,
        });

        let batch = self.store.batch()?;
        batch.put_contact(contact, &encode(&*record))?;
        batch.put_setting(&queued_row(contact, &message.id), &ciphertext)?;

        Ok(batch.commit()?)
    }

    /// A picture or a voice message for a group, built once and encrypted
    /// for each member.
    /// グループ宛ての画像または音声。1 回作り、メンバーごとに暗号化する。
    pub(super) fn group_media(
        &self,
        id: MsgId,
        kind: MediaType,
        data: &[u8],
        seconds: u16,
        group: GroupRef,
    ) -> Result<Message, Error> {
        match kind {
            MediaType::Image => self.image_message(id, data, Some(group)),
            MediaType::Voice => self.voice_message(id, data, seconds, Some(group)),
        }
    }

    // Local mode carries no pictures (spec 18.4). ローカルモードでは、画像を運ばない。
    fn image_message(
        &self,
        id: MsgId,
        jpeg: &[u8],
        group: Option<GroupRef>,
    ) -> Result<Message, Error> {
        if self.mode == Mode::Local {
            return Err(Error::Mode);
        }

        Message::media(id, MediaKind::Image, jpeg, group).map_err(|_| Error::Invalid)
    }

    // Local mode: ten seconds at most, and no padding to 64 KiB, which
    // would not travel in envelopes (spec 18.4).
    // ローカルモードでは 10 秒まで。64 KiB への詰め物はしない（封筒では運べない）。
    fn voice_message(
        &self,
        id: MsgId,
        packed: &[u8],
        seconds: u16,
        group: Option<GroupRef>,
    ) -> Result<Message, Error> {
        let data = voice_data(packed, seconds);
        if self.mode == Mode::Internet {
            return Message::media(id, MediaKind::Voice, &data, group).map_err(|_| Error::Invalid);
        }
        if seconds > LOCAL_VOICE_MAX_SECS {
            return Err(Error::Invalid);
        }

        Ok(Message::voice_bare(id, &data, group))
    }
}

fn voice_data(packed: &[u8], seconds: u16) -> Vec<u8> {
    [&seconds.to_be_bytes()[..], packed].concat()
}

/// The length in seconds and the data proper. 長さ（秒）と、データそのもの。
fn split_seconds(kind: MediaType, data: &[u8]) -> Option<(u16, &[u8])> {
    if kind == MediaType::Image {
        return Some((0, data));
    }
    let (seconds, packed) = data.split_first_chunk::<SECONDS_LEN>()?;

    Some((u16::from_be_bytes(*seconds), packed))
}
