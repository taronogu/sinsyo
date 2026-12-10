//! My registrations at public mailboxes (spec 6.5): which boxes to
//! register there, which to take back, and how to keep the mailbox from
//! counting my contacts.
//! 公開の預かり役（仕様 6.5）への自分の登録。登録する箱、取り消す箱を決め、預かり役に連絡先の
//! 数を数えさせない。
//!
//! ```text
//!  slots   real contacts ......... pads (made-up contacts)     8 / 16 / 32 / 64 in all
//!  days    today-7 ............... today+31                    39 for every user alike
//!  boxes = slots x days, told in one shuffled list
//!
//!  a day passes:     each slot gains a box (today+31) and loses one (today-8)
//!  a contact comes:  its 39 boxes are added, a pad's 39 are taken back
//!  a contact goes:   its 39 boxes are taken back, a new pad's 39 are added
//!  over 100 contacts: who has a slot keeps it; the others wait for a free one
//! ```
//!
//! The mailbox sees the rounded number of slots and when a slot was
//! replaced. It can tell which boxes a replaced slot had, old and new.
//! 預かり役に見えるのは、切り上げた枠の数と、枠が入れ替わった時刻。入れ替わった枠が持って
//! いた箱と、新しい枠の箱は、まとまりとして分かる。

use std::collections::{BTreeMap, BTreeSet};

use minicbor::bytes::ByteArray;
use sc_crypto::{Label, Secret};
use sc_mailbox::{BoxId, Directory, Listed, Standing, TENANT_BOXES_MAX, TenantId};
use sc_proto::MailboxKind;
use sc_store::Store;

use super::{
    Core, DIRECTORY_SETTING, POLL_DAYS_AHEAD, POLL_DAYS_BACK, Registration, incoming_direction,
    random_bytes, shuffle,
};
use crate::Error;
use crate::line::Door;
use crate::records::{ContactId, ContactRecord, OwnMailbox, PublicSeat};

/// The developer's public mailboxes, shipped with the app (spec 6.5.1):
/// where the app asks first, until a signed list comes.
/// 開発者が運営する公開の預かり役。アプリに同梱する（仕様 6.5.1）。署名つきの一覧が届くまで、
/// 最初に尋ねる先。
pub const BUNDLED_PUBLIC_MAILBOXES: [&str; 2] = [
    "ydbt2uckcjmrg2jzgfhv5yiri2jz3dnzq3zx7vbnwfv6mk3qapjkaoid.onion",
    "jrxv6bdaykrjxnqmpniyduqyjs7phhwjhxhrnnamvdghft345ereenid.onion",
];

/// The operator's keys for the signed list of public mailboxes (spec
/// 6.5.6). More than one, so that a key can be replaced over two releases.
/// 公開の預かり役の一覧に署名する、運営者の鍵（仕様 6.5.6）。鍵を 2 つの版をかけて入れ替え
/// られるよう、複数を持てる。
pub const OPERATOR_KEYS: [[u8; sc_crypto::SIGN_PK_LEN]; 1] = [[
    0x8e, 0x56, 0x00, 0x4f, 0xdd, 0x24, 0xeb, 0x03, 0x0b, 0x72, 0x5e, 0x87, 0x6e, 0x4f, 0x4d, 0x97,
    0x90, 0xe0, 0x36, 0x0a, 0xc4, 0x17, 0x52, 0xae, 0xfe, 0x12, 0x3d, 0x7c, 0x2d, 0xab, 0xa8, 0x1a,
]];

/// One of the operator's public mailboxes. 運営者の公開の預かり役 1 台。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficialMailbox {
    /// Its address. アドレス。
    pub onion: String,
    /// Whether it still takes registrations. 新しい登録を受けているか。
    pub standing: Standing,
}

// The number of contacts the mailbox sees is rounded up to one of these
// (spec 6.5.2).
// 預かり役に見える連絡先の数は、このどれかに切り上げる（仕様 6.5.2）。
const SLOT_TIERS: [usize; 4] = [8, 16, 32, 64];
// Boxes are registered this far ahead whatever the user's auto-wipe period
// is (its longest, 30 days, plus one): the number of boxes must not tell it.
// 利用者の自動全削除の期限に関係なく、この日数だけ先の箱まで登録する（最長の 30 日 + 1）。
// 箱の数から、期限の設定が分からないようにする。
const DAYS_AHEAD: u32 = 31;
const DAYS_PER_SLOT: u32 = POLL_DAYS_BACK + 1 + DAYS_AHEAD;
// The contacts a public mailbox receives for; the screens say this number.
// It fits the boxes one registration may have (100 × 39 ≤ 4096).
// 公開の預かり役が受け取れる連絡先の数。画面に出す数。登録 1 つが持てる箱の数に収まる。
const SLOTS_MAX: usize = 100;
const _: () = assert!(SLOTS_MAX * DAYS_PER_SLOT as usize <= TENANT_BOXES_MAX);

/// One of my mailboxes, for the screens. 自分の預かり役 1 つ。画面に出すためのもの。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnMailboxInfo {
    /// Name on this device only. この端末だけの呼び名。
    pub label: String,
    /// The mailbox onion address. 預かり役の .onion。
    pub onion: String,
    /// Personal or public. 自分用か公開か。
    pub kind: MailboxKind,
}

/// The slots for `contacts` real contacts. 連絡先が `contacts` 人のときの枠の数。
fn slots_for(contacts: usize) -> usize {
    let tier = SLOT_TIERS.into_iter().find(|tier| contacts <= *tier);

    tier.unwrap_or(SLOTS_MAX)
}

/// The box of a made-up contact for one day. 架空の連絡先の、1 日分の箱。
fn pad_box(pad: &[u8; 32], day: u32) -> BoxId {
    BoxId(*sc_crypto::derive(pad, Label::MailBoxPad, &[&day.to_be_bytes()]).bytes())
}

/// The contacts with a slot once the free slots are given out: whoever is in
/// `seated` stays, the others follow in the order of their numbers.
/// 空いた枠を配った後の、枠を持つ連絡先。`seated` にいる連絡先は残り、ほかは番号の順に入る。
fn reseated(seated: &[ContactId], contacts: &BTreeMap<ContactId, ContactRecord>) -> Vec<ContactId> {
    let stays = |id: &&ContactId| contacts.contains_key(*id);
    let mut slots: Vec<ContactId> = seated.iter().filter(stays).copied().collect();
    let free = SLOTS_MAX.saturating_sub(slots.len());
    let waiting = contacts.keys().filter(|id| !seated.contains(id));
    slots.extend(waiting.take(free).copied());

    slots
}

fn contact_box(record: &ContactRecord, day: u32, onion: &str) -> BoxId {
    let crs = Secret::new(record.crs);

    BoxId(sc_mailbox::box_id(
        &crs,
        incoming_direction(record.side),
        day,
        onion,
    ))
}

impl Core {
    /// The operator's public mailboxes: the newest signed list, or the ones
    /// shipped with the app while no list has come.
    /// 運営者の公開の預かり役。署名つきの最新の一覧。一覧がまだ届いていなければ、同梱のもの。
    pub fn official_mailboxes(&self) -> Vec<OfficialMailbox> {
        let Some(directory) = &self.directory else {
            let bundled = BUNDLED_PUBLIC_MAILBOXES.iter();
            return bundled
                .map(|onion| OfficialMailbox {
                    onion: (*onion).to_owned(),
                    standing: Standing::Open,
                })
                .collect();
        };
        let official = |listed: &Listed| OfficialMailbox {
            onion: listed.onion.clone(),
            standing: listed.standing,
        };

        directory.mailboxes.iter().map(official).collect()
    }

    /// Takes a signed list a mailbox handed out. True when it is the
    /// operator's and newer than the one held; an older one is a replay.
    /// 預かり役が配った署名つきの一覧を受け取る。運営者のもので、持っているものより新しければ
    /// 真。古いものは、再送とみなして捨てる。
    pub fn keep_directory(&mut self, signed: &[u8]) -> Result<bool, Error> {
        let Some(directory) = Directory::open(signed, &self.operator_keys) else {
            return Ok(false);
        };
        let held = self.directory.as_ref().map(|held| held.serial);
        if held.is_some_and(|held| directory.serial <= held) {
            return Ok(false);
        }
        let batch = self.store.batch()?;
        batch.put_setting(DIRECTORY_SETTING, signed)?;
        batch.commit()?;
        self.directory = Some(directory);

        Ok(true)
    }

    /// The list in the store, checked again as on arrival.
    /// 保存してある一覧。届いたときと同じように確かめ直す。
    pub(super) fn stored_directory(&self, store: &Store) -> Result<Option<Directory>, Error> {
        let stored = store.setting(DIRECTORY_SETTING)?;

        Ok(stored.and_then(|signed| Directory::open(&signed, &self.operator_keys)))
    }

    /// Trusts one more signing key; for tests. 署名の鍵を 1 つ足す。試験用。
    #[doc(hidden)]
    pub fn trust_operator_key(&mut self, key: [u8; sc_crypto::SIGN_PK_LEN]) {
        self.operator_keys.push(key);
        self.directory = self.stored_directory(&self.store).ok().flatten();
    }

    /// My mailboxes with their kind. 自分の預かり役と、その種別。
    pub fn mailbox_list(&self) -> Vec<OwnMailboxInfo> {
        let info = |mailbox: &OwnMailbox| OwnMailboxInfo {
            label: mailbox.label.clone(),
            onion: mailbox.onion.clone(),
            kind: kind_of(mailbox),
        };

        self.mailboxes.list.iter().map(info).collect()
    }

    /// Records a registration at a public mailbox and tells every contact
    /// about it. Returns the mailbox's number.
    /// 公開の預かり役への登録を記録し、全ての連絡先に伝える。預かり役の番号を返す。
    pub fn add_public_mailbox(
        &mut self,
        label: &str,
        onion: &str,
        tenant: TenantId,
        mrk: [u8; 32],
    ) -> Result<usize, Error> {
        self.whole(|core| core.add_public_mailbox_steps(label, onion, tenant, mrk))
    }

    fn add_public_mailbox_steps(
        &mut self,
        label: &str,
        onion: &str,
        tenant: TenantId,
        mrk: [u8; 32],
    ) -> Result<usize, Error> {
        if self.mailboxes.list.len() >= super::MAILBOXES_MAX {
            return Err(Error::Invalid);
        }
        let seat = PublicSeat {
            tenant: tenant.0,
            pads: Vec::new(),
            first_day: None,
            last_day: None,
            dropped: Vec::new(),
            seated: Vec::new(),
        };
        self.mailboxes.list.push(OwnMailbox {
            label: label.to_owned(),
            onion: onion.to_owned(),
            admin_sk: [0; 32],
            mrk,
            counter: 0,
            retired: Vec::new(),
            seat: Some(seat),
        });
        self.save_mailboxes()?;
        self.announce_to_all()?;

        Ok(self.mailboxes.list.len() - 1)
    }

    /// Forgets my mailbox number `index` and tells every contact the
    /// mailboxes that are left.
    /// `index` 番目の自分の預かり役を忘れ、残った預かり役を全ての連絡先に伝える。
    pub fn remove_mailbox(&mut self, index: usize) -> Result<(), Error> {
        self.whole(|core| core.remove_mailbox_steps(index))
    }

    fn remove_mailbox_steps(&mut self, index: usize) -> Result<(), Error> {
        if index >= self.mailboxes.list.len() {
            return Err(Error::NotFound);
        }
        self.mailboxes.list.remove(index);
        self.drop_unused_descriptors();
        self.save_mailboxes()?;
        let batch = self.store.batch()?;
        batch.put_setting(
            super::DESCRIPTORS_SETTING,
            &super::encode(&self.descriptors),
        )?;
        batch.commit()?;

        self.announce_to_all()
    }

    fn announce_to_all(&mut self) -> Result<(), Error> {
        let ids: Vec<ContactId> = self.contacts.keys().copied().collect();
        for contact in ids {
            self.announce_mailboxes(contact)?;
        }

        Ok(())
    }

    /// How to enter my mailbox number `index`. `index` 番目の自分の預かり役への入り方。
    pub(crate) fn mailbox_door(&self, index: usize) -> Result<Door, Error> {
        let mailbox = self.mailboxes.list.get(index).ok_or(Error::NotFound)?;

        Ok(match &mailbox.seat {
            Some(_) => owner_door(&mailbox.onion, &mailbox.mrk),
            None => Door::Key(mailbox.admin_sk),
        })
    }

    /// What my public mailbox number `index` must know now: the boxes of
    /// every slot over the 39 days, and the boxes to take back.
    /// `index` 番目の公開の預かり役に、今伝えておく内容。全ての枠の 39 日分の箱と、取り消す箱。
    pub(super) fn public_registration(
        &mut self,
        index: usize,
        now: u64,
    ) -> Result<Registration, Error> {
        let today = sc_mailbox::epoch_of(now);
        let (first, last) = (today.saturating_sub(POLL_DAYS_BACK), today + DAYS_AHEAD);
        let mailbox = self.mailboxes.list.get(index).ok_or(Error::NotFound)?;
        let onion = mailbox.onion.clone();
        let seat = mailbox.seat.as_ref().ok_or(Error::NotFound)?;
        let seated = reseated(&seat.seated, &self.contacts);
        let pads_wanted = slots_for(seated.len()) - seated.len();
        let fresh_pads = (0..pads_wanted)
            .map(|_| random_bytes::<32>())
            .collect::<Result<Vec<_>, _>>()?;

        let seat = self.seat_mut(index)?;
        let before = (seat.pads.len(), seat.first_day, seat.last_day);
        let reseated = seat.seated != seated;
        seat.seated.clone_from(&seated);
        let told = seat.first_day.zip(seat.last_day);

        // A contact came: a pad goes, with the boxes the mailbox holds for it.
        // 連絡先が増えた。架空の連絡先を 1 つ減らし、預かり役にあるその箱を取り消す。
        while seat.pads.len() > pads_wanted {
            let Some(pad) = seat.pads.pop() else { break };
            let Some((first, last)) = told else { continue };
            let boxes = (first..=last).map(|day| ByteArray::from(pad_box(&pad, day).0));
            seat.dropped.extend(boxes);
        }
        // A contact went: a pad comes. 連絡先が減った。架空の連絡先を足す。
        for pad in fresh_pads.into_iter().skip(seat.pads.len()) {
            seat.pads.push(pad.into());
        }
        (seat.first_day, seat.last_day) = (Some(first), Some(last));
        let changed = reseated || before != (seat.pads.len(), seat.first_day, seat.last_day);
        let pads: Vec<[u8; 32]> = seat.pads.iter().map(|pad| **pad).collect();

        // Days that left the window: their boxes are taken back.
        // 範囲から外れた日の箱は、取り消す。
        let past = told.map_or(0..0, |(old_first, old_last)| {
            let still_held = first.saturating_sub(DAYS_PER_SLOT);
            old_first.max(still_held)..first.min(old_last + 1)
        });
        let outdated = self.slot_boxes(&onion, &seated, &pads, past);
        let boxes: BTreeSet<BoxId> = self
            .slot_boxes(&onion, &seated, &pads, first..last + 1)
            .into_iter()
            .collect();

        let seat = self.seat_mut(index)?;
        seat.dropped
            .extend(outdated.iter().map(|box_id| ByteArray::from(box_id.0)));
        let mut dropped: Vec<BoxId> = seat.dropped.iter().map(|id| BoxId(**id)).collect();
        if changed || !outdated.is_empty() {
            self.save_mailboxes()?;
        }
        shuffle(&mut dropped)?;

        Ok(Registration {
            boxes,
            dropped,
            ..Registration::default()
        })
    }

    /// The boxes of every slot, real and made up, at mailbox `onion` for
    /// `days`.
    /// 預かり役 `onion` での、実在と架空の全ての枠の、`days` の分の箱。
    fn slot_boxes(
        &self,
        onion: &str,
        seated: &[ContactId],
        pads: &[[u8; 32]],
        days: std::ops::Range<u32>,
    ) -> Vec<BoxId> {
        let mut boxes = Vec::new();
        for day in days {
            let real = seated.iter().filter_map(|id| self.contacts.get(id));
            boxes.extend(real.map(|record| contact_box(record, day, onion)));
            boxes.extend(pads.iter().map(|pad| pad_box(pad, day)));
        }

        boxes
    }

    fn seat_mut(&mut self, index: usize) -> Result<&mut PublicSeat, Error> {
        let mailbox = self.mailboxes.list.get_mut(index).ok_or(Error::NotFound)?;

        mailbox.seat.as_mut().ok_or(Error::NotFound)
    }

    /// The mailbox has taken these boxes back. 預かり役が、これらの箱を取り消した。
    pub fn forget_dropped(&mut self, index: usize, done: &[BoxId]) -> Result<(), Error> {
        if done.is_empty() {
            return Ok(());
        }
        let seat = self.seat_mut(index)?;
        let done: BTreeSet<[u8; 32]> = done.iter().map(|box_id| box_id.0).collect();
        seat.dropped.retain(|box_id| !done.contains(&**box_id));

        self.save_mailboxes()
    }

    /// A contact is about to be deleted: its boxes at every public mailbox
    /// are to be taken back, so that it can deposit no more (spec 6.5.2).
    /// Stored before the contact goes: afterwards the boxes cannot be named.
    /// 連絡先を消す直前に呼ぶ。全ての公開の預かり役で、その連絡先の箱を取り消させる。以後、
    /// その相手は預けられない（仕様 6.5.2）。連絡先を消す前に保存する。消した後では、箱の
    /// 番号を作れない。
    pub(super) fn drop_public_boxes(&mut self, contact: ContactId) -> Result<(), Error> {
        let Some(record) = self.contacts.get(&contact) else {
            return Ok(());
        };
        let mut dropped = false;
        for mailbox in &mut self.mailboxes.list {
            let Some(seat) = mailbox.seat.as_mut() else {
                continue;
            };
            // A contact without a slot has no box there.
            // 枠のない連絡先は、そこに箱を持たない。
            if !seat.seated.contains(&contact) {
                continue;
            }
            seat.seated.retain(|seated| *seated != contact);
            let Some((first, last)) = seat.first_day.zip(seat.last_day) else {
                continue;
            };
            let onion = &mailbox.onion;
            let boxes = (first..=last).map(|day| contact_box(record, day, onion).0);
            seat.dropped.extend(boxes.map(ByteArray::from));
            dropped = true;
        }
        if !dropped {
            return Ok(());
        }

        self.save_mailboxes()
    }

    /// The boxes to ask my mailbox number `index` about, in shuffled order,
    /// each with the contact whose messages it holds. At a public mailbox
    /// the boxes of the made-up contacts are asked about too: the list must
    /// not be shorter than the registered one.
    /// `index` 番目の自分の預かり役に照会する箱。順不同。それぞれ、どの連絡先の箱かを添える。
    /// 公開の預かり役では、架空の連絡先の箱も照会する。照会の一覧が、登録より短くなっては
    /// ならない。
    pub fn poll_boxes(
        &self,
        index: usize,
        now: u64,
    ) -> Result<Vec<(BoxId, Option<ContactId>)>, Error> {
        let mailbox = self.mailboxes.list.get(index).ok_or(Error::NotFound)?;
        let Some(seat) = &mailbox.seat else {
            let boxes = self.my_boxes(&mailbox.onion, now)?;
            let with_contact = |(box_id, contact)| (box_id, Some(contact));

            return Ok(boxes.into_iter().map(with_contact).collect());
        };

        let today = sc_mailbox::epoch_of(now);
        let mut boxes = Vec::new();
        for day in today.saturating_sub(POLL_DAYS_BACK)..=today + POLL_DAYS_AHEAD {
            let real = seat.seated.iter();
            let real = real.filter_map(|id| Some((id, self.contacts.get(id)?)));
            let onion = &mailbox.onion;
            boxes.extend(real.map(|(id, record)| (contact_box(record, day, onion), Some(*id))));
            boxes.extend(seat.pads.iter().map(|pad| (pad_box(pad, day), None)));
        }
        shuffle(&mut boxes)?;

        Ok(boxes)
    }
}

/// The lane of my owner connection to a public mailbox. Made from the
/// secret, which exists before the registration has a number.
/// 公開の預かり役との、持ち主としての接続のレーン。登録の番号が決まる前からある秘密から作る。
pub(crate) fn owner_door(onion: &str, mrk: &[u8; 32]) -> Door {
    Door::lane(onion, &sc_crypto::sha256(&[mrk]))
}

pub(super) fn kind_of(mailbox: &OwnMailbox) -> MailboxKind {
    match mailbox.seat {
        Some(_) => MailboxKind::Public,
        None => MailboxKind::Own,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_are_rounded_up_to_a_tier() {
        let slots: Vec<usize> = [0, 1, 8, 9, 16, 17, 33, 64, 65, 500]
            .into_iter()
            .map(slots_for)
            .collect();

        assert_eq!(slots, [8, 8, 8, 16, 16, 32, 64, 64, SLOTS_MAX, SLOTS_MAX]);
    }

    #[test]
    fn the_largest_tier_fits_one_registration() {
        assert_eq!(DAYS_PER_SLOT, 39);
        assert_eq!(SLOTS_MAX, 100);
        assert!(SLOTS_MAX * DAYS_PER_SLOT as usize <= TENANT_BOXES_MAX);
    }

    #[test]
    fn pad_boxes_differ_by_pad_and_day() {
        let (pad, other) = ([1; 32], [2; 32]);

        assert_eq!(pad_box(&pad, 5), pad_box(&pad, 5));
        assert_ne!(pad_box(&pad, 5), pad_box(&pad, 6));
        assert_ne!(pad_box(&pad, 5), pad_box(&other, 5));
    }
}
