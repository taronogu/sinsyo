//! Local mode on the core's side (spec 18): what waits to leave becomes
//! envelopes, and the envelopes a device carries are stored sealed.
//! ローカルモードの、中心部分の側（仕様 18 章）。送出待ちのものを封筒にし、端末が運ぶ封筒を
//! 暗号化して保存する。
//!
//! ```text
//!  outbox (Local) ── local_seal ──▶ envelopes (Carried) ── a device takes one ──▶ sent
//!                         ▲                                │
//!                         └── local_lost: none took it ◀───┘
//! ```

use sc_crypto::Secret;
use sc_local::{EnvId, Envelope, Kept, Way, seal_parts};
use sc_proto::{MSG_ID_LEN, MsgId};

use super::{Core, hex};
use crate::Error;
use crate::records::{ContactId, Route, Side, encode};

/// Longest voice message in local mode, in seconds (spec 18.4, provisional).
/// ローカルモードの音声の上限（秒。暫定）。
pub const LOCAL_VOICE_MAX_SECS: u16 = 10;
// Rows of their own: a carried envelope, and which message an envelope of
// ours belongs to until a device has taken it.
// 専用の行。運んでいる封筒と、自分の封筒がどのメッセージのものか（端末に渡るまで）。
const ENVELOPE_ROW: &str = "le/";
const OWNER_ROW: &str = "lo/";
const CONTACT_ID_LEN: usize = 8;

fn way(side: Side, flow: Flow) -> Way {
    match (side, flow) {
        (Side::A, Flow::Out) | (Side::B, Flow::In) => Way::AToB,
        (Side::B, Flow::Out) | (Side::A, Flow::In) => Way::BToA,
    }
}

#[derive(Clone, Copy)]
enum Flow {
    Out,
    In,
}

impl Core {
    /// The contacts as local mode needs them: the secret, and the way their
    /// messages come.
    /// ローカルモードが使う連絡先の一覧。秘密と、相手からのメッセージの向き。
    pub fn local_peers(&self) -> Vec<(ContactId, Secret, Way)> {
        let peer = |(id, record): (&ContactId, &crate::records::ContactRecord)| {
            (*id, Secret::new(record.crs), way(record.side, Flow::In))
        };

        self.contacts.iter().map(peer).collect()
    }

    /// Puts every message that waits in local mode into envelopes.
    /// ローカルモードで待っているメッセージを、全て封筒にする。
    pub fn local_seal(&mut self, now: u64) -> Result<Vec<Envelope>, Error> {
        self.whole(|core| core.local_seal_steps(now))
    }

    fn local_seal_steps(&mut self, now: u64) -> Result<Vec<Envelope>, Error> {
        let mut envelopes = Vec::new();
        let contacts: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in contacts {
            for msg_id in self.queued(contact) {
                envelopes.extend(self.seal_one(contact, &msg_id, now)?);
            }
        }

        Ok(envelopes)
    }

    fn seal_one(
        &mut self,
        contact: ContactId,
        msg_id: &MsgId,
        now: u64,
    ) -> Result<Vec<Envelope>, Error> {
        let Some(outgoing) = self.outgoing(contact, msg_id) else {
            return Ok(Vec::new());
        };
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        let crs = Secret::new(record.crs);
        let made = seal_parts(&crs, way(record.side, Flow::Out), now, &outgoing.ciphertext);
        let envelopes = match made {
            Ok(envelopes) => envelopes,
            // Too long for envelopes: it can never leave in this mode.
            // 封筒に収まらない。このモードでは、送り出せない。
            Err(sc_local::Error::TooLong) => {
                log::info!("local: a message does not fit in envelopes");
                return self.drop_queued(contact, msg_id).map(|()| Vec::new());
            }
            Err(_) => return Err(Error::Random),
        };

        let queued = record
            .outbox
            .iter_mut()
            .filter(|queued| queued.msg_id == *msg_id);
        queued.for_each(|queued| queued.route = Route::Carried);
        let owner = [&contact.to_be_bytes()[..], &msg_id[..]].concat();
        let batch = self.store.batch()?;
        batch.put_contact(contact, &encode(&*record))?;
        for envelope in &envelopes {
            batch.put_setting(&owner_row(&envelope.id()), &owner)?;
        }
        batch.commit()?;

        Ok(envelopes)
    }

    fn drop_queued(&mut self, contact: ContactId, msg_id: &MsgId) -> Result<(), Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        record.outbox.retain(|queued| queued.msg_id != *msg_id);
        let batch = self.store.batch()?;
        batch.put_contact(contact, &encode(&*record))?;
        batch.delete_setting(&super::queued_row(contact, msg_id))?;

        Ok(batch.commit()?)
    }

    /// An envelope of ours went to another device for the first time: its
    /// message counts as sent. Returns the contact it is for.
    /// 自分の封筒が、初めて他の端末に渡った。そのメッセージを送出済みにする。宛先の連絡先を返す。
    pub fn local_handed(&mut self, id: &EnvId) -> Result<Option<ContactId>, Error> {
        self.whole(|core| core.local_handed_steps(id))
    }

    fn local_handed_steps(&mut self, id: &EnvId) -> Result<Option<ContactId>, Error> {
        let Some((contact, msg_id)) = self.owner_of(id)? else {
            return Ok(None);
        };
        self.forget_owner(contact, &msg_id)?;
        if !self.contacts.contains_key(&contact) {
            return Ok(None);
        }
        self.mark_sent(contact, &msg_id)?;

        Ok(Some(contact))
    }

    /// An envelope of ours is gone before any device took it: its message
    /// waits again and gets new envelopes, under the tag of a later hour.
    /// 自分の封筒が、どの端末にも渡らないうちに消えた。メッセージを待ちに戻す。後の時間の
    /// tag で、新しい封筒にする。
    pub fn local_lost(&mut self, id: &EnvId) -> Result<(), Error> {
        self.whole(|core| core.local_lost_steps(id))
    }

    fn local_lost_steps(&mut self, id: &EnvId) -> Result<(), Error> {
        let Some((contact, msg_id)) = self.owner_of(id)? else {
            return Ok(());
        };
        self.forget_owner(contact, &msg_id)?;
        let Some(record) = self.contacts.get_mut(&contact) else {
            return Ok(());
        };
        let carried = record
            .outbox
            .iter_mut()
            .filter(|queued| queued.msg_id == msg_id && queued.route == Route::Carried);
        carried.for_each(|queued| queued.route = Route::Local);

        self.save_contact(contact)
    }

    fn owner_of(&self, id: &EnvId) -> Result<Option<(ContactId, MsgId)>, Error> {
        let Some(row) = self.store.setting(&owner_row(id))? else {
            return Ok(None);
        };

        Ok(split_owner(&row))
    }

    // One message has several envelopes: all their rows go together.
    // 1 件のメッセージには封筒が複数ある。その行を、まとめて消す。
    fn forget_owner(&mut self, contact: ContactId, msg_id: &MsgId) -> Result<(), Error> {
        let rows = self.store.settings(OWNER_ROW)?;
        let batch = self.store.batch()?;
        for (name, row) in rows {
            if split_owner(&row) == Some((contact, *msg_id)) {
                batch.delete_setting(&name)?;
            }
        }

        Ok(batch.commit()?)
    }

    /// The envelopes stored on this device. この端末に保存してある封筒。
    pub fn local_kept(&self) -> Result<Vec<Kept>, Error> {
        let rows = self.store.settings(ENVELOPE_ROW)?;
        let kept = rows.iter().map(|(_, row)| Kept::from_bytes(row));

        kept.collect::<Result<_, _>>()
            .map_err(|_| sc_store::Error::Corrupt.into())
    }

    /// Stores envelopes that came in or changed, and removes those that are
    /// gone (spec 18.5: sealed with the storage key).
    /// 届いた封筒と変わった封筒を保存し、なくなった封筒を消す。
    pub fn local_keep(&mut self, stored: &[Kept], removed: &[EnvId]) -> Result<(), Error> {
        self.whole(|core| core.local_keep_steps(stored, removed))
    }

    fn local_keep_steps(&mut self, stored: &[Kept], removed: &[EnvId]) -> Result<(), Error> {
        if stored.is_empty() && removed.is_empty() {
            return Ok(());
        }
        let batch = self.store.batch()?;
        for kept in stored {
            batch.put_setting(&envelope_row(&kept.id), &kept.to_bytes())?;
        }
        for id in removed {
            batch.delete_setting(&envelope_row(id))?;
        }

        Ok(batch.commit()?)
    }
}

fn split_owner(row: &[u8]) -> Option<(ContactId, MsgId)> {
    let (contact, msg_id) = row.split_first_chunk::<CONTACT_ID_LEN>()?;
    let msg_id: [u8; MSG_ID_LEN] = msg_id.try_into().ok()?;

    Some((ContactId::from_be_bytes(*contact), msg_id))
}

fn envelope_row(id: &EnvId) -> String {
    format!("{ENVELOPE_ROW}{}", hex(id))
}

fn owner_row(id: &EnvId) -> String {
    format!("{OWNER_ROW}{}", hex(id))
}
