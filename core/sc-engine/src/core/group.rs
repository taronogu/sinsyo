//! Small groups: no group key; every message goes to each member inside the
//! one-to-one conversation with that member (spec 15).
//! 小グループ。グループ用の鍵は作らない。メッセージは、メンバーごとに、その相手との 1 対 1 の
//! 会話の中で送る（仕様 15 章）。
//!
//! ```text
//!  creator ── Create ─▶ each member          (who is in, which number is yours)
//!  creator ── introductions ─▶ every pair    (seat: "this is member m")
//!  member  ── Hello ─▶ each member it found  ("number m is me")
//! ```
//!
//! A member is sent to, and heard as that member, only through the contact
//! the creator's introduction led to.
//! あるメンバーへの送信と、そのメンバーとしての受信は、作成者の紹介で結び付いた連絡先を
//! 通したものだけを認める。

use sc_proto::{Body, GroupId, GroupOp, GroupRef, GroupSeat, MemberId, Message, MsgId};

use super::intro::Seats;
use super::media::InGroup;
use super::{
    Changes, Core, GROUPS_SETTING, MessageState, TEXT_MAX_BYTES, chat_changed, clipped, incoming,
    is_unread, is_voice, media_row, outgoing_row, queue, random_bytes, random_id, random_msg_id,
};
use crate::Error;
use crate::records::{
    ContactId, Flow, GroupRecord, GroupState, IntroPart, MediaType, Member, MessageRecord, Notice,
    Target,
};

/// Most members a group may have, the creator included (spec 15, provisional).
/// グループの人数の上限。作成者を含む（暫定）。
pub const GROUP_MAX: usize = 12;
/// Invitations to groups one contact may leave unanswered, and all contacts
/// together; a further one is dropped (provisional). Without a bound a
/// contact fills the list and the store.
/// 連絡先 1 人が、答えのないまま残せるグループの招待の数と、全員の合計。超えた分は捨てる
/// （暫定）。上限がないと、連絡先が一覧と保存を埋められる。
pub const INVITES_PER_CONTACT: usize = 8;
/// See [`INVITES_PER_CONTACT`]. [`INVITES_PER_CONTACT`] を参照。
pub const INVITES_MAX: usize = 32;
/// Bytes of a group's name that are kept from another device (provisional).
/// ほかの端末から受け取るグループ名のうち、残すバイト数（暫定）。
pub const GROUP_NAME_MAX_BYTES: usize = 120;
const MEMBER_HEX: usize = 2;

/// A group as the list shows it. 一覧に出すグループ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInfo {
    /// The id its chat is read and written under. トークの読み書きに使う番号。
    pub chat: ContactId,
    /// The group's name. グループの名前。
    pub name: String,
    /// Asked to join, or taking part. 誘われた段階か、参加中か。
    pub state: GroupState,
    /// Members besides this device. この端末を除くメンバーの数。
    pub others: u8,
    /// Of those, the ones this device can send to. そのうち、この端末から送れる人数。
    pub reachable: u8,
    /// Unread incoming messages. 未読の数。
    pub unread: usize,
    /// True when this device made the group. この端末が作ったグループなら真。
    pub mine: bool,
}

/// One member as the member list shows it. メンバーの一覧に出す 1 人。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberInfo {
    /// The member's number. メンバーの番号。
    pub id: MemberId,
    /// My contact for the member, once found. このメンバーに当たる連絡先。分かったら入る。
    pub contact: Option<ContactId>,
    /// True for this device. この端末なら真。
    pub me: bool,
}

/// What happened to a group message for one member. グループ宛てのメッセージの、メンバー 1 人分の進み。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// It left for that member. その相手に向けて、端末を出た。
    Sent,
    /// That member's device has it. その相手の端末に届いた。
    Delivered,
}

impl Core {
    // ---- the creator ----

    /// Makes a group of some of my contacts. Returns the id of its chat.
    /// 自分の連絡先の何人かで、グループを作る。トークの番号を返す。
    pub fn group_create(
        &mut self,
        name: &str,
        contacts: &[ContactId],
        now: u64,
    ) -> Result<ContactId, Error> {
        self.whole(|core| core.group_create_steps(name, contacts, now))
    }

    fn group_create_steps(
        &mut self,
        name: &str,
        contacts: &[ContactId],
        now: u64,
    ) -> Result<ContactId, Error> {
        let known = contacts.iter().all(|id| self.contacts.contains_key(id));
        let distinct = (1..contacts.len()).all(|i| !contacts[..i].contains(&contacts[i]));
        if contacts.is_empty() || contacts.len() >= GROUP_MAX || !known || !distinct {
            return Err(Error::Invalid);
        }

        let me: MemberId = random_bytes()?;
        let mut members = vec![Member {
            id: me,
            contact: None,
            named: true,
            claimed: None,
            late: false,
        }];
        for contact in contacts {
            members.push(Member {
                id: random_bytes()?,
                contact: Some(*contact),
                named: true,
                claimed: None,
                late: false,
            });
        }
        let group = GroupRecord {
            group_id: random_bytes()?,
            name: name.to_owned(),
            chat: random_id()?,
            me,
            members,
            state: GroupState::Joined,
            creator: None,
        };
        let chat = group.chat;
        self.groups.push(group.clone());
        self.save_groups()?;

        let ids: Vec<MemberId> = group.members.iter().map(|member| member.id).collect();
        for member in &group.members[1..] {
            let create = GroupOp::Create {
                group_id: group.group_id,
                name: name.to_owned(),
                members: ids.clone(),
                you: member.id,
            };
            self.send_to_member(member, Body::Group(create))?;
        }
        self.introduce_members(&group, &group.members[1..], now)?;

        Ok(chat)
    }

    /// Introduces every pair among `whom` and the other members to each
    /// other; the two sides that are registered already find that out
    /// themselves.
    /// `whom` と他のメンバーの全ての組を引き合わせる。既に登録済みの 2 人は、自分たちで気づく。
    fn introduce_members(
        &mut self,
        group: &GroupRecord,
        whom: &[Member],
        now: u64,
    ) -> Result<(), Error> {
        let others = &group.members[1..];
        for (i, first) in others.iter().enumerate() {
            for second in &others[i + 1..] {
                if !whom.contains(first) && !whom.contains(second) {
                    continue;
                }
                let (Some(a), Some(b)) = (first.contact, second.contact) else {
                    continue;
                };
                let seat = |member: &Member| {
                    Some(GroupSeat {
                        group_id: group.group_id,
                        member_id: member.id,
                    })
                };
                let seats = Seats {
                    for_first: seat(second),
                    for_second: seat(first),
                };
                self.offer_pair(a, b, &group.name, seats, now)?;
            }
        }

        Ok(())
    }

    /// The creator adds one of its contacts. 作成者が、自分の連絡先を 1 人足す。
    pub fn group_add(
        &mut self,
        chat: ContactId,
        contact: ContactId,
        now: u64,
    ) -> Result<(), Error> {
        self.whole(|core| core.group_add_steps(chat, contact, now))
    }

    fn group_add_steps(
        &mut self,
        chat: ContactId,
        contact: ContactId,
        now: u64,
    ) -> Result<(), Error> {
        let position = self.own_group(chat)?;
        let group = &mut self.groups[position];
        let taken = group
            .members
            .iter()
            .any(|member| member.contact == Some(contact));
        if taken || group.members.len() >= GROUP_MAX || !self.contacts.contains_key(&contact) {
            return Err(Error::Invalid);
        }
        let added = Member {
            id: random_bytes()?,
            contact: Some(contact),
            named: true,
            claimed: None,
            late: false,
        };
        group.members.push(added.clone());
        let group = group.clone();
        self.save_groups()?;

        let ids: Vec<MemberId> = group.members.iter().map(|member| member.id).collect();
        for member in &group.members[1..] {
            let op = match member.id == added.id {
                true => GroupOp::Create {
                    group_id: group.group_id,
                    name: group.name.clone(),
                    members: ids.clone(),
                    you: added.id,
                },
                false => GroupOp::Update {
                    group_id: group.group_id,
                    members: ids.clone(),
                },
            };
            self.send_to_member(member, Body::Group(op))?;
        }

        self.introduce_members(&group, std::slice::from_ref(&added), now)
    }

    /// The creator removes a member. 作成者が、メンバーを外す。
    pub fn group_remove(&mut self, chat: ContactId, contact: ContactId) -> Result<(), Error> {
        self.whole(|core| core.group_remove_steps(chat, contact))
    }

    fn group_remove_steps(&mut self, chat: ContactId, contact: ContactId) -> Result<(), Error> {
        let position = self.own_group(chat)?;
        let before = self.groups[position].clone();
        let group = &mut self.groups[position];
        group
            .members
            .retain(|member| member.contact != Some(contact));
        if group.members.len() == before.members.len() {
            return Err(Error::NotFound);
        }
        let ids: Vec<MemberId> = group.members.iter().map(|member| member.id).collect();
        self.save_groups()?;

        // The one removed is told too, so its device drops the group.
        // 外された本人にも伝える。その端末がグループを消すため。
        for member in &before.members[1..] {
            let update = GroupOp::Update {
                group_id: before.group_id,
                members: ids.clone(),
            };
            self.send_to_member(member, Body::Group(update))?;
        }

        Ok(())
    }

    // ---- every member ----

    /// The groups of this device. この端末のグループ。
    pub fn groups(&self) -> Result<Vec<GroupInfo>, Error> {
        self.groups
            .iter()
            .map(|group| self.group_info(group))
            .collect()
    }

    fn group_info(&self, group: &GroupRecord) -> Result<GroupInfo, Error> {
        let others = group.members.iter().filter(|member| member.id != group.me);
        let reachable = others.clone().filter(|member| member.contact.is_some());
        let unread = self
            .records(group.chat)?
            .iter()
            .filter(|(_, row)| is_unread(row))
            .count();

        Ok(GroupInfo {
            chat: group.chat,
            name: group.name.clone(),
            state: group.state,
            others: others.count() as u8,
            reachable: reachable.count() as u8,
            unread,
            mine: group.creator.is_none(),
        })
    }

    /// The members of a group, the creator first. グループのメンバー。先頭が作成者。
    pub fn group_members(&self, chat: ContactId) -> Result<Vec<MemberInfo>, Error> {
        let group = &self.groups[self.group_position(chat)?];
        let info = |member: &Member| MemberInfo {
            id: member.id,
            contact: member.contact,
            me: member.id == group.me,
        };

        Ok(group.members.iter().map(info).collect())
    }

    /// The user agrees to take part. 利用者が、参加を承諾する。
    pub fn group_accept(&mut self, chat: ContactId) -> Result<(), Error> {
        self.whole(|core| core.group_accept_steps(chat))
    }

    fn group_accept_steps(&mut self, chat: ContactId) -> Result<(), Error> {
        let position = self.group_position(chat)?;
        self.groups[position].state = GroupState::Joined;
        let group = self.groups[position].clone();
        self.save_groups()?;
        let Some(creator) = group.creator else {
            return Ok(());
        };

        // The creator's introductions to the other members waited for this.
        // 作成者による他のメンバーへの紹介は、この承諾を待っていた。
        let held: Vec<_> = self
            .intros
            .iter()
            .filter_map(|intro| match &intro.part {
                IntroPart::Offered(offer) if offer.from == creator => {
                    let seat = offer.seat.as_ref()?;
                    (seat.group_id == group.group_id).then(|| (intro.intro_id, seat.clone()))
                }
                _ => None,
            })
            .collect();
        for (intro_id, seat) in held {
            let Some(label) = self.seat_label(creator, Some(&seat)) else {
                continue;
            };
            self.intro_accept(&intro_id, &label)?;
        }

        Ok(())
    }

    /// Leaves a group, or declines it: the members this device found are
    /// told, and the group and its chat are erased here.
    /// グループを抜ける、または断る。見つけたメンバーに伝え、この端末からグループとトークを消す。
    pub fn group_leave(&mut self, chat: ContactId) -> Result<(), Error> {
        self.whole(|core| core.group_leave_steps(chat))
    }

    fn group_leave_steps(&mut self, chat: ContactId) -> Result<(), Error> {
        let position = self.group_position(chat)?;
        let group = self.groups[position].clone();
        for member in group.members.iter().filter(|member| member.id != group.me) {
            let leave = GroupOp::Leave {
                group_id: group.group_id,
                member_id: group.me,
            };
            self.send_to_member(member, Body::Group(leave))?;
        }

        self.erase_group(position)
    }

    fn erase_group(&mut self, position: usize) -> Result<(), Error> {
        let group = self.groups.remove(position);
        let media = self.media_rows(group.chat)?;
        // What still waits for a member's first message goes with the chat.
        // メンバーの最初の 1 通を待っている分も、トークと一緒に消す。
        let rows = self.records(group.chat)?;
        let sent: Vec<MsgId> = rows.iter().map(|(_, row)| row.msg_id).collect();
        self.drop_waiting(&sent)?;
        self.intros.retain(|intro| match &intro.part {
            IntroPart::Offered(offer) => {
                let seat = offer.seat.as_ref();
                seat.is_none_or(|seat| seat.group_id != group.group_id)
            }
            _ => true,
        });

        let batch = self.store.batch()?;
        batch.delete_contact(group.chat)?;
        for name in media {
            batch.delete_setting(&name)?;
        }
        batch.put_setting(GROUPS_SETTING, &super::encode(&self.groups))?;
        batch.put_setting(super::INTROS_SETTING, &super::encode(&self.intros))?;

        Ok(batch.commit()?)
    }

    /// Queues a text for every member this device can send to.
    /// この端末から送れる全メンバーに、文字を送る準備をする。
    pub fn group_send_text(
        &mut self,
        chat: ContactId,
        text: &str,
        now: u64,
    ) -> Result<MsgId, Error> {
        self.whole(|core| core.group_send_text_steps(chat, text, now))
    }

    fn group_send_text_steps(
        &mut self,
        chat: ContactId,
        text: &str,
        now: u64,
    ) -> Result<MsgId, Error> {
        if text.len() > TEXT_MAX_BYTES {
            return Err(Error::Invalid);
        }
        let (mark, targets) = self.group_targets(chat)?;
        let message = Message {
            id: random_msg_id()?,
            body: Body::Text(text.to_owned()),
            group: Some(mark),
        };
        for target in &targets {
            let record = self
                .contacts
                .get_mut(&target.contact)
                .ok_or(Error::NotFound)?;
            queue(record, &message, self.mode.route())?;
            self.save_contact(target.contact)?;
        }

        let mut row = outgoing_row(message.id, text, now);
        row.targets = targets;
        self.save_rows(chat, &[row])?;

        Ok(message.id)
    }

    /// Queues a picture or a voice message for every member this device can
    /// send to now.
    /// この端末から今送れる全メンバーに、画像または音声を送る準備をする。
    pub fn group_send_media(
        &mut self,
        chat: ContactId,
        kind: MediaType,
        data: &[u8],
        seconds: u16,
        now: u64,
    ) -> Result<MsgId, Error> {
        self.whole(|core| core.group_send_media_steps(chat, kind, data, seconds, now))
    }

    fn group_send_media_steps(
        &mut self,
        chat: ContactId,
        kind: MediaType,
        data: &[u8],
        seconds: u16,
        now: u64,
    ) -> Result<MsgId, Error> {
        let (mark, targets) = self.group_targets(chat)?;
        let id = random_msg_id()?;
        let message = self.group_media(id, kind, data, seconds, mark)?;
        let mut reached = Vec::new();
        for target in targets {
            // A member whose first message has not come is left out.
            // 最初の 1 通がまだ届いていないメンバーは、外す。
            match self.queue_media(target.contact, &message) {
                Ok(()) => reached.push(target),
                Err(Error::NotReady) => {}
                Err(error) => return Err(error),
            }
        }
        if reached.is_empty() {
            return Err(Error::NotReady);
        }

        let mut row = self.media_row_for(id, kind, data, seconds, now)?;
        row.targets = reached;
        self.store_media(chat, row, data)?;

        Ok(id)
    }

    /// The group chat is on screen: its messages count as shown. Groups get
    /// no read reports (spec 15).
    /// グループのトークを表示した。受信したメッセージを表示済みにする。グループでは既読を送らない。
    pub fn group_mark_read(&mut self, chat: ContactId, now: u64) -> Result<bool, Error> {
        self.whole(|core| core.group_mark_read_steps(chat, now))
    }

    fn group_mark_read_steps(&mut self, chat: ContactId, now: u64) -> Result<bool, Error> {
        self.group_position(chat)?;
        let mut changed = Vec::new();
        for (_, mut row) in self.records(chat)? {
            if is_unread(&row) && !is_voice(&row) {
                row.read_at = Some(now);
                changed.push(row);
            }
        }
        self.save_rows(chat, &changed)?;

        Ok(!changed.is_empty())
    }

    fn group_targets(&self, chat: ContactId) -> Result<(GroupRef, Vec<Target>), Error> {
        let group = &self.groups[self.group_position(chat)?];
        if group.state != GroupState::Joined {
            return Err(Error::NotReady);
        }
        let targets: Vec<Target> = group
            .members
            .iter()
            .filter(|member| member.id != group.me)
            .filter_map(|member| member.contact)
            .map(|contact| Target {
                contact,
                sent: false,
                delivered: false,
            })
            .collect();
        if targets.is_empty() {
            return Err(Error::NotReady);
        }
        let mark = GroupRef {
            group_id: group.group_id,
            member_id: group.me,
        };

        Ok((mark, targets))
    }

    // ---- what arrives ----

    pub(super) fn on_group(
        &mut self,
        contact: ContactId,
        op: GroupOp,
        now: u64,
    ) -> Result<Changes, Error> {
        let done = match op {
            GroupOp::Create {
                group_id,
                name,
                members,
                you,
            } => self
                .on_create(contact, group_id, name, &members, you)
                .map(|()| None),
            GroupOp::Hello {
                group_id,
                member_id,
            } => self.on_hello(contact, &group_id, &member_id).map(|()| None),
            GroupOp::Update { group_id, members } => {
                self.on_update(contact, &group_id, &members, now)
            }
            GroupOp::Leave {
                group_id,
                member_id,
            } => self.on_leave(contact, &group_id, &member_id, now),
        };

        match done {
            Ok(noted) => Ok(Changes {
                chats: noted.into_iter().collect(),
                roster: true,
                queued: true,
            }),
            // An operation that fits nothing is dropped. 当てはまらない操作は捨てる。
            Err(Error::NotFound | Error::Invalid) => Ok(Changes::default()),
            Err(error) => Err(error),
        }
    }

    fn on_create(
        &mut self,
        from: ContactId,
        group_id: GroupId,
        name: String,
        members: &[MemberId],
        you: MemberId,
    ) -> Result<(), Error> {
        let known = self.groups.iter().any(|group| group.group_id == group_id);
        let distinct = (1..members.len()).all(|i| !members[..i].contains(&members[i]));
        let seated = members.iter().skip(1).any(|member| *member == you);
        if known || !distinct || !seated || members.len() > GROUP_MAX {
            return Err(Error::Invalid);
        }
        if self.invites_full(from) {
            return Err(Error::Invalid);
        }
        let name = clipped(name, GROUP_NAME_MAX_BYTES);

        let mut list: Vec<Member> = members.iter().map(|id| unknown_member(*id)).collect();
        // The creator named itself in our own conversation.
        // 作成者は、2 人の会話の中で名乗っている。
        list[0].contact = Some(from);
        list[0].named = true;
        self.groups.push(GroupRecord {
            group_id,
            name,
            chat: random_id()?,
            me: you,
            members: list,
            state: GroupState::Invited,
            creator: Some(from),
        });

        self.save_groups()
    }

    /// Whether `from`, or everybody together, has left as many unanswered
    /// invitations as are kept.
    /// `from`、または全員の合計が、答えのない招待を、残す数の上限まで残しているか。
    fn invites_full(&self, from: ContactId) -> bool {
        let open = || {
            let groups = self.groups.iter();
            groups.filter(|group| group.state == GroupState::Invited)
        };
        let theirs = open().filter(|group| group.creator == Some(from)).count();

        theirs >= INVITES_PER_CONTACT || open().count() >= INVITES_MAX
    }

    fn on_hello(
        &mut self,
        from: ContactId,
        group_id: &GroupId,
        member_id: &MemberId,
    ) -> Result<(), Error> {
        let group = self.group_by_id(group_id)?;
        let member = group
            .members
            .iter_mut()
            .find(|member| member.id == *member_id)
            .ok_or(Error::NotFound)?;
        match member.contact {
            Some(contact) if contact == from => member.named = true,
            Some(_) => return Err(Error::Invalid),
            // The creator's introduction has not led here yet.
            // 作成者の紹介が、まだここまで進んでいない。
            None => member.claimed = Some(from),
        }

        self.save_groups()
    }

    fn on_update(
        &mut self,
        from: ContactId,
        group_id: &GroupId,
        members: &[MemberId],
        now: u64,
    ) -> Result<Option<ContactId>, Error> {
        let group = self.group_by_id(group_id)?;
        let from_creator = group.creator == Some(from);
        let creator_stays = members.first() == group.members.first().map(|member| &member.id);
        if !from_creator || !creator_stays || members.len() > GROUP_MAX {
            return Err(Error::Invalid);
        }
        if !members.contains(&group.me) {
            let chat = group.chat;
            let position = self.group_position(chat)?;
            return self.erase_group(position).map(|()| None);
        }

        // Who the user did not see when it joined is met only when the
        // user says so.
        // 参加したときに利用者が見ていない相手とは、利用者が答えたときだけ知り合う。
        let joined = group.state == GroupState::Joined;
        let chat = group.chat;
        let old = std::mem::take(&mut group.members);
        let newcomer = |id: &MemberId| Member {
            late: joined,
            ..unknown_member(*id)
        };
        group.members = members
            .iter()
            .map(|id| {
                let kept = old.iter().find(|member| member.id == *id);
                kept.cloned().unwrap_or_else(|| newcomer(id))
            })
            .collect();
        let is_in = |list: &[Member], id: &MemberId| list.iter().any(|member| member.id == *id);
        let added = group
            .members
            .iter()
            .filter(|member| !is_in(&old, &member.id));
        let removed = old.iter().filter(|member| !members.contains(&member.id));
        let mut changes: Vec<(MemberId, Notice)> =
            added.map(|member| (member.id, Notice::Added)).collect();
        changes.extend(removed.map(|member| (member.id, Notice::Removed)));
        self.save_groups()?;
        if !joined || changes.is_empty() {
            return Ok(None);
        }

        self.note_members(chat, &changes, now)?;
        Ok(Some(chat))
    }

    /// Writes lines into a group's chat that say what changed about its
    /// members: a change the creator makes must not pass unseen.
    /// グループのトークに、メンバーについて変わったことを書く。作成者による変更を、
    /// 見えないまま通さない。
    fn note_members(
        &mut self,
        chat: ContactId,
        changes: &[(MemberId, Notice)],
        now: u64,
    ) -> Result<(), Error> {
        let mut rows = Vec::new();
        for (member, notice) in changes {
            let mut row = incoming(random_msg_id()?, String::new(), now);
            row.member = Some(*member);
            row.notice = Some(*notice);
            rows.push(row);
        }

        self.save_rows(chat, &rows)
    }

    fn on_leave(
        &mut self,
        from: ContactId,
        group_id: &GroupId,
        member_id: &MemberId,
        now: u64,
    ) -> Result<Option<ContactId>, Error> {
        let group = self.group_by_id(group_id)?;
        let position = group
            .members
            .iter()
            .position(|member| member.id == *member_id && member.contact == Some(from))
            .ok_or(Error::NotFound)?;
        let (chat, joined) = (group.chat, group.state == GroupState::Joined);
        // The creator's seat stays, so that the list keeps its head.
        // 作成者の席は残す。一覧の先頭を保つため。
        match position {
            0 => group.members[0].contact = None,
            _ => {
                group.members.remove(position);
            }
        }
        self.save_groups()?;
        if !joined {
            return Ok(None);
        }

        self.note_members(chat, &[(*member_id, Notice::Left)], now)?;
        Ok(Some(chat))
    }

    /// A message marked for a group, from `contact`. It counts only when the
    /// creator's introduction tied that member to this contact.
    /// `contact` から届いた、グループの印が付いたメッセージ。作成者の紹介が、そのメンバーを
    /// この連絡先に結び付けている場合だけ受け付ける。
    pub(super) fn group_message(
        &mut self,
        contact: ContactId,
        mark: GroupRef,
        message: Message,
        now: u64,
    ) -> Result<Changes, Error> {
        let Ok(group) = self.group_by_id(&mark.group_id) else {
            return Ok(Changes::default());
        };
        let chat = group.chat;
        let from_member = group
            .members
            .iter()
            .any(|member| member.id == mark.member_id && member.contact == Some(contact));
        let repeated = self.row(chat, &message.id).is_ok();
        if !from_member || repeated {
            return Ok(Changes::default());
        }

        let in_group = InGroup {
            chat,
            member: mark.member_id,
        };
        match message.body {
            Body::Text(text) => {
                let mut row = incoming(message.id, text, now);
                row.member = Some(mark.member_id);
                self.acknowledge(contact, message.id)?;
                self.save_contact(contact)?;
                self.save_rows(chat, &[row])?;
                Ok(chat_changed(chat))
            }
            Body::Voice(padded) => {
                let kind = MediaType::Voice;
                self.take_media(contact, message.id, kind, &padded, Some(in_group), now)
            }
            Body::Image(padded) => {
                let kind = MediaType::Image;
                self.take_media(contact, message.id, kind, &padded, Some(in_group), now)
            }
            _ => Ok(Changes::default()),
        }
    }

    /// Notes for the group messages `ids` that `contact` was reached. When
    /// every member has one, the copy here starts its last 30 minutes
    /// (spec 8.4). Returns the group chats that changed.
    /// グループ宛てのメッセージ `ids` について、`contact` に届いたことを書き留める。全員に
    /// 届いたら、この端末の控えは、消えるまでの 30 分を数え始める。変わったトークを返す。
    pub(super) fn group_mark(
        &mut self,
        contact: ContactId,
        ids: &[MsgId],
        step: Step,
        now: u64,
    ) -> Result<Vec<ContactId>, Error> {
        let mut touched = Vec::new();
        let chats: Vec<ContactId> = self.groups.iter().map(|group| group.chat).collect();
        for chat in chats {
            let mut changed = Vec::new();
            for (_, mut row) in self.records(chat)? {
                if row.flow == Flow::Outgoing
                    && ids.contains(&row.msg_id)
                    && note(&mut row, contact, step, now)
                {
                    changed.push(row);
                }
            }
            if changed.is_empty() {
                continue;
            }
            self.save_rows(chat, &changed)?;
            touched.push(chat);
        }

        Ok(touched)
    }

    /// The creator's introduction led to `contact`: that is the member in
    /// the seat. Tells the member which number this device is. When another
    /// contact sits there, the seat stays and the group's chat says so;
    /// returns that chat.
    /// 作成者の紹介が `contact` に行き着いた。その席のメンバーは、この連絡先。相手に、
    /// この端末の番号を名乗る。別の連絡先が着いていれば、席は変えず、グループのトークに
    /// 書く。そのトークを返す。
    pub(super) fn seat_taken(
        &mut self,
        from: ContactId,
        seat: Option<&GroupSeat>,
        contact: ContactId,
        now: u64,
    ) -> Result<Option<ContactId>, Error> {
        let Some(seat) = seat else {
            return Ok(None);
        };
        let Ok(group) = self.group_by_id(&seat.group_id) else {
            return Ok(None);
        };
        if group.creator != Some(from) {
            return Ok(None);
        }
        let (group_id, me, chat) = (group.group_id, group.me, group.chat);
        let Some(member) = group
            .members
            .iter_mut()
            .find(|member| member.id == seat.member_id)
        else {
            return Ok(None);
        };
        if take_seat(member, contact) == Seating::Kept {
            self.note_members(chat, &[(seat.member_id, Notice::Conflict)], now)?;
            return Ok(Some(chat));
        }
        self.save_groups()?;

        let hello = GroupOp::Hello {
            group_id,
            member_id: me,
        };
        self.send_control(contact, Body::Group(hello))?;
        Ok(None)
    }

    /// The name a contact gets that comes from a group's introductions;
    /// `None` when the offer is not one the user agreed to in advance.
    /// グループの紹介でできる連絡先に付ける名前。利用者が前もって承諾した紹介でなければ `None`。
    pub(super) fn seat_label(&self, from: ContactId, seat: Option<&GroupSeat>) -> Option<String> {
        let seat = seat?;
        let group = self
            .groups
            .iter()
            .find(|group| group.group_id == seat.group_id)?;
        let agreed = group.creator == Some(from) && seat_agreed(group, &seat.member_id);
        // One introduction for a seat is under way already. その席への紹介が、既に進んでいる。
        let under_way = self.intros.iter().any(|intro| match &intro.part {
            IntroPart::Accepted(state) => state.seat.as_ref() == Some(seat),
            _ => false,
        });

        (agreed && !under_way).then(|| member_label(&group.name, &seat.member_id))
    }

    /// A contact about to be deleted leaves the groups this device made,
    /// as when the creator removes it: a member without a contact could not
    /// be removed any more, and the others would go on sending to it.
    /// 削除する連絡先を、この端末が作ったグループから外す（作成者が外すときと同じ）。連絡先の
    /// ないメンバーは、もう外せず、他のメンバーは送り続けてしまう。
    pub(super) fn drop_from_own_groups(&mut self, contact: ContactId) -> Result<(), Error> {
        let made_with = |group: &&GroupRecord| {
            let members = &group.members;
            let has = members.iter().any(|member| member.contact == Some(contact));

            group.creator.is_none() && has
        };
        let made = self.groups.iter().filter(made_with);
        let chats: Vec<ContactId> = made.map(|group| group.chat).collect();
        for chat in chats {
            self.group_remove_steps(chat, contact)?;
        }

        Ok(())
    }

    /// A contact about to be deleted is no receiver any more: what has not
    /// left for it never will, so it keeps no line waiting. A line for it
    /// alone goes: a group line cannot be taken back.
    /// 削除する連絡先は、もう受け手ではない。まだ出ていない分は、もう出ないので、行を待たせ
    /// ない。その相手だけに宛てた行は消す。グループの行は、取り消せない。
    pub(super) fn drop_unsent_targets(
        &mut self,
        contact: ContactId,
        now: u64,
    ) -> Result<(), Error> {
        let chats: Vec<ContactId> = self.groups.iter().map(|group| group.chat).collect();
        for chat in chats {
            let mut fewer = Vec::new();
            let mut nobody = Vec::new();
            for (at, mut row) in self.records(chat)? {
                match drop_unsent(&mut row, contact, now) {
                    Receivers::Same => {}
                    Receivers::Fewer => fewer.push(row),
                    Receivers::Nobody => nobody.push((at, row)),
                }
            }
            if !fewer.is_empty() {
                self.save_rows(chat, &fewer)?;
            }
            if !nobody.is_empty() {
                self.erase_rows(chat, &nobody)?;
            }
        }

        Ok(())
    }

    /// Erases rows of a group's chat, each with its picture or voice message.
    /// グループのトークの行を消す。画像や音声も一緒に消す。
    fn erase_rows(
        &mut self,
        chat: ContactId,
        rows: &[(sc_store::RowId, MessageRecord)],
    ) -> Result<(), Error> {
        let batch = self.store.batch()?;
        for (at, row) in rows {
            batch.delete_message(*at)?;
            if row.media.is_some() {
                batch.delete_setting(&media_row(chat, &row.msg_id))?;
            }
        }

        Ok(batch.commit()?)
    }

    /// A contact is gone: no group sends to it any more, and the
    /// invitations and introductions it left unanswered go with it.
    /// 連絡先がなくなった。どのグループも、その相手には送らない。答えのないまま残した招待と
    /// 紹介も、一緒に消す。
    pub(super) fn forget_in_groups(&mut self, contact: ContactId) {
        let invited = |group: &GroupRecord| {
            group.state == GroupState::Invited && group.creator == Some(contact)
        };
        self.groups.retain(|group| !invited(group));
        self.intros.retain(|intro| match &intro.part {
            IntroPart::Offered(offer) => offer.from != contact,
            _ => true,
        });
        for group in &mut self.groups {
            for member in &mut group.members {
                if member.contact == Some(contact) {
                    member.contact = None;
                }
            }
            if group.creator == Some(contact) {
                // Nobody can change the members any more. もう誰もメンバーを変えられない。
                group.creator = Some(0);
            }
        }
    }

    fn send_to_member(&mut self, member: &Member, body: Body) -> Result<(), Error> {
        match member.contact {
            Some(contact) => self.send_control(contact, body),
            None => Ok(()),
        }
    }

    fn group_position(&self, chat: ContactId) -> Result<usize, Error> {
        self.groups
            .iter()
            .position(|group| group.chat == chat)
            .ok_or(Error::NotFound)
    }

    fn own_group(&self, chat: ContactId) -> Result<usize, Error> {
        let position = self.group_position(chat)?;
        if self.groups[position].creator.is_some() {
            return Err(Error::Invalid);
        }

        Ok(position)
    }

    fn group_by_id(&mut self, group_id: &GroupId) -> Result<&mut GroupRecord, Error> {
        self.groups
            .iter_mut()
            .find(|group| group.group_id == *group_id)
            .ok_or(Error::NotFound)
    }

    fn save_groups(&mut self) -> Result<(), Error> {
        let groups = self.groups.clone();

        self.save_list(GROUPS_SETTING, &groups)
    }
}

/// Whether the user agreed in advance to be introduced to member `id`.
/// 利用者が、メンバー `id` への紹介を、前もって承諾しているか。
///
/// The user agreed to the members listed when it joined, and to one contact
/// for each. Without this the creator could make any stranger a contact.
/// 利用者が承諾したのは、参加したときに一覧にいたメンバーと、1 人につき 1 件の連絡先。
/// これがないと、作成者は、誰でも連絡先に加えさせられる。
fn seat_agreed(group: &GroupRecord, id: &MemberId) -> bool {
    let shown = |member: &&Member| member.id == *id && !member.late;
    let Some(member) = group.members.iter().find(shown) else {
        return false;
    };

    group.state == GroupState::Joined && member.contact.is_none()
}

/// What became of a seat an introduction led to. 紹介が行き着いた席の結果。
#[derive(Debug, PartialEq, Eq)]
enum Seating {
    /// The contact sits there now. その連絡先が、席に着いた。
    Taken,
    /// Another contact sat there and stays. 別の連絡先が着いていて、そのまま残る。
    Kept,
}

/// Ties `contact` to the member's seat, unless another contact sits there:
/// the creator could otherwise swap a contact checked in person for one
/// nobody checked.
/// `contact` を、メンバーの席に結び付ける。別の連絡先が着いていれば、変えない。変えると、
/// 作成者が、対面で確かめた連絡先を、誰も確かめていない連絡先に差し替えられる。
fn take_seat(member: &mut Member, contact: ContactId) -> Seating {
    match member.contact {
        Some(sitting) if sitting == contact => return Seating::Taken,
        Some(_) => return Seating::Kept,
        None => {}
    }
    member.contact = Some(contact);
    member.named = member.claimed == Some(contact);

    Seating::Taken
}

fn unknown_member(id: MemberId) -> Member {
    Member {
        id,
        contact: None,
        named: false,
        claimed: None,
        late: false,
    }
}

/// `team#a3f9`: the group's name and the start of the member's number.
/// グループの名前と、メンバー番号の先頭。
fn member_label(name: &str, member: &MemberId) -> String {
    let hex: String = member[..MEMBER_HEX]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    format!("{name}#{hex}")
}

/// Updates one member's progress in a row; true when the row changed.
/// 行の中の、メンバー 1 人の進みを更新する。行が変われば真。
fn note(row: &mut MessageRecord, contact: ContactId, step: Step, now: u64) -> bool {
    let Some(target) = row
        .targets
        .iter_mut()
        .find(|target| target.contact == contact)
    else {
        return false;
    };
    let before = target.clone();
    target.sent = true;
    target.delivered |= step == Step::Delivered;
    let changed = *target != before;
    count_down_if_all_have(row, now);

    changed
}

/// Once every receiver has the message, the copy here starts its last 30
/// minutes (spec 8.4).
/// 受け手の全員に届いたら、この端末の控えは、消えるまでの 30 分を数え始める（仕様 8.4）。
fn count_down_if_all_have(row: &mut MessageRecord, now: u64) {
    let all = row.targets.iter().all(|target| target.delivered);
    if all && row.read_at.is_none() {
        row.read_at = Some(now);
    }
}

/// What became of a row's receivers. 行の受け手が、どうなったか。
enum Receivers {
    /// As they were. 元のまま。
    Same,
    /// One less, and some remain. 1 人減り、まだ残っている。
    Fewer,
    /// None is left: the row must go, or it would read as a direct line.
    /// 誰も残っていない。行は消す。残すと、連絡先との行として読まれる。
    Nobody,
}

/// Takes `contact` out of the receivers of `row` unless the message left
/// for it: what left is history.
/// `row` の受け手から `contact` を外す。既に出ていた場合は外さない（出たものは履歴）。
fn drop_unsent(row: &mut MessageRecord, contact: ContactId, now: u64) -> Receivers {
    let stays = |target: &Target| target.contact != contact || target.sent;
    let before = row.targets.len();
    row.targets.retain(stays);
    if row.targets.len() == before {
        return Receivers::Same;
    }
    if row.targets.is_empty() {
        return Receivers::Nobody;
    }
    count_down_if_all_have(row, now);

    Receivers::Fewer
}

pub(super) fn state_of(targets: &[Target]) -> MessageState {
    if targets.iter().all(|target| target.delivered) {
        return MessageState::Delivered;
    }
    // Sent only once it left for every member: until then it is still on
    // this device, and the app must stay open for it.
    // 全員に出て、初めて送出済み。それまでは端末に残っていて、アプリを開いておく必要がある。
    if targets.iter().all(|target| target.sent) {
        return MessageState::Sent;
    }

    MessageState::Waiting
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEAT: MemberId = [7; 8];

    fn joined(member: Member) -> GroupRecord {
        GroupRecord {
            group_id: [1; 16],
            name: "team".into(),
            chat: 9,
            me: [2; 8],
            members: vec![unknown_member([1; 8]), unknown_member([2; 8]), member],
            state: GroupState::Joined,
            creator: Some(1),
        }
    }

    /// The user agreed to meet the members it was shown, once each: not one
    /// the creator added later, not one that is found already, not one that
    /// is not listed.
    /// 利用者が承諾したのは、見せられたメンバーと、1 回ずつ知り合うこと。後から足された
    /// メンバー、既に見つかったメンバー、一覧にないメンバーは、含まない。
    #[test]
    fn only_members_i_was_shown_are_met_unasked() {
        let shown = unknown_member(SEAT);
        let late = Member {
            late: true,
            ..shown.clone()
        };
        let found = Member {
            contact: Some(5),
            ..shown.clone()
        };

        assert!(seat_agreed(&joined(shown.clone()), &SEAT));
        assert!(!seat_agreed(&joined(late), &SEAT));
        assert!(!seat_agreed(&joined(found), &SEAT));
        assert!(!seat_agreed(&joined(shown.clone()), &[8; 8]));
        let invited = GroupRecord {
            state: GroupState::Invited,
            ..joined(shown)
        };
        assert!(!seat_agreed(&invited, &SEAT));
    }

    /// The creator cannot put another contact into a seat that is taken.
    /// 作成者は、埋まっている席に、別の連絡先を入れられない。
    #[test]
    fn a_seat_that_is_taken_keeps_its_contact() {
        let mut member = unknown_member(SEAT);
        assert_eq!(take_seat(&mut member, 5), Seating::Taken);
        member.named = true;

        assert_eq!(take_seat(&mut member, 6), Seating::Kept);
        assert_eq!((member.contact, member.named), (Some(5), true));
        assert_eq!(take_seat(&mut member, 5), Seating::Taken);
    }

    /// A deleted receiver goes from a line unless the message left for it.
    /// When all who remain have it, the line starts its last minutes.
    /// 削除した受け手は、行から外す。既に出ていた場合は外さない。残った全員に届いていれば、
    /// 行は、消えるまでの時間を数え始める。
    #[test]
    fn a_deleted_receiver_leaves_what_had_not_left() {
        const NOW: u64 = 1_800_000_000;
        let has = |contact| Target {
            contact,
            sent: true,
            delivered: true,
        };
        let waits = |contact| Target {
            contact,
            sent: false,
            delivered: false,
        };
        let left_for = |contact| Target {
            sent: true,
            ..waits(contact)
        };
        let line = |targets: &[Target]| MessageRecord {
            targets: targets.to_vec(),
            ..outgoing_row([3; 16], "hi", NOW - 60)
        };

        let mut row = line(&[has(4), waits(5)]);
        assert!(matches!(drop_unsent(&mut row, 5, NOW), Receivers::Fewer));
        assert_eq!((row.targets.len(), row.read_at), (1, Some(NOW)));

        let mut row = line(&[waits(4), waits(5)]);
        assert!(matches!(drop_unsent(&mut row, 5, NOW), Receivers::Fewer));
        assert_eq!((row.targets.len(), row.read_at), (1, None));

        let mut row = line(&[has(4), left_for(5)]);
        assert!(matches!(drop_unsent(&mut row, 5, NOW), Receivers::Same));
        assert_eq!((row.targets.len(), row.read_at), (2, None));

        let mut row = line(&[waits(5)]);
        assert!(matches!(drop_unsent(&mut row, 5, NOW), Receivers::Nobody));
    }
}
