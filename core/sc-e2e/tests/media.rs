//! Pictures, voice messages, groups, sending to many (spec 8.3, 15, 16).
//! 画像、音声、グループ、一斉送信。メモリー上のネットワークで動かす。

use std::sync::Arc;
use std::time::Duration;

use sc_e2e::{Device, FAST, MemNet, register, wait_for};
use sc_engine::{
    ChatKind, ContactId, Error, GroupState, MediaType, MessageState, Net, Notice, READ_TTL_SECS,
    Receipts, Tuning, Verify,
};
use sc_mailboxd::Daemon;
use sc_proto::MediaKind;

struct Phones {
    net: MemNet,
    list: Vec<Device>,
    _dirs: Vec<tempfile::TempDir>,
}

fn phones(count: usize) -> Phones {
    let net = MemNet::new();
    let dirs: Vec<_> = (0..count).map(|_| tempfile::tempdir().unwrap()).collect();
    let list = dirs
        .iter()
        .map(|dir| Device::create(&net, dir.path()))
        .collect();

    Phones {
        net,
        list,
        _dirs: dirs,
    }
}

/// Two phones with an open link; A dials.
struct Linked {
    p: Phones,
    bob: ContactId,
    alice: ContactId,
}

async fn linked() -> Linked {
    let p = phones(2);
    let (bob, alice) = register(&p.list[0], &p.list[1]);
    p.list[0].engine.open_chat(bob).unwrap();
    // B can send once A's first message is in. A の最初の 1 通が届けば、B も送れる。
    wait_for("B may send", || {
        p.list[1].engine.contacts().unwrap()[0].can_send
    })
    .await;

    Linked { p, bob, alice }
}

fn picture(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn texts(device: &Device, chat: ContactId) -> Vec<String> {
    let messages = device.engine.messages(chat).unwrap();

    messages.into_iter().map(|message| message.text).collect()
}

/// What the members said in a group, and what the device noted about them.
/// グループで、メンバーが言ったこと。と、端末がメンバーについて書き留めたこと。
fn said(device: &Device, chat: ContactId) -> Vec<String> {
    let messages = device.engine.messages(chat).unwrap();
    let said = messages.into_iter().filter(|line| line.notice.is_none());

    said.map(|line| line.text).collect()
}

fn notices(device: &Device, chat: ContactId) -> Vec<Notice> {
    let messages = device.engine.messages(chat).unwrap();

    messages.iter().filter_map(|line| line.notice).collect()
}

fn states(device: &Device, chat: ContactId) -> Vec<MessageState> {
    let messages = device.engine.messages(chat).unwrap();

    messages.into_iter().map(|message| message.state).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_travels_over_the_link() {
    let l = linked().await;
    let (a, b) = (&l.p.list[0], &l.p.list[1]);
    let jpeg = picture(300_000);

    let id = a.engine.send_image(l.bob, &jpeg).unwrap();
    assert_eq!(a.engine.media(l.bob, &id).unwrap(), jpeg);
    wait_for("it arrives", || {
        b.engine.messages(l.alice).unwrap().len() == 1
    })
    .await;

    let got = b.engine.messages(l.alice).unwrap().remove(0);
    assert_eq!((got.kind, got.media_bytes), (ChatKind::Image, 300_000));
    assert_eq!(b.engine.media(l.alice, &got.id).unwrap(), jpeg);
    wait_for("A sees it arrived", || {
        states(a, l.bob) == [MessageState::Delivered]
    })
    .await;
    // Nothing of it is left to send, once B's link has confirmed the last
    // block: B's report can overtake that.
    // 送るものは残らない。B のリンクが最後の塊を確認した後のこと（B の報告が先に届くことがある）。
    wait_for("nothing is left to send", || {
        a.engine.with_core(|core| core.queued(l.bob)).is_empty()
    })
    .await;
}

/// A queued picture whose stored data is gone can never leave. It must not
/// keep the deposits busy for ever, nor the messages behind it waiting.
/// 保存したデータがなくなった送出待ちの画像は、もう出せない。預け入れの処理を空回りさせず、
/// 後ろのメッセージも待たせない。
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_without_its_data_does_not_block_the_rest() {
    let l = linked().await;
    let (a, b) = (&l.p.list[0], &l.p.list[1]);
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(l.p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let serve = |daemon: Arc<Daemon<MemNet>>| tokio::spawn(async move { daemon.run().await });
    let running = serve(daemon.clone());
    wait_for("mailbox hosted", || l.p.net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    wait_for("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(l.bob, 0).unwrap().0.is_empty())
    })
    .await;

    // B is away and its mailbox is down: the picture waits on A.
    // B は不在で、預かり役も止まっている。画像は A で待つ。
    b.engine.stop().await;
    a.engine.close_chat();
    running.abort();
    let _ = running.await;
    l.p.net.lines().clear();
    a.engine.send_image(l.bob, &picture(300_000)).unwrap();
    a.engine.with_core(|core| {
        let rows = core.store_mut().settings("").unwrap();
        let (name, _) = rows.iter().max_by_key(|(_, value)| value.len()).unwrap();
        let batch = core.store_mut().batch().unwrap();
        batch.delete_setting(name).unwrap();
        batch.commit().unwrap();
    });

    let _running = serve(daemon.clone());
    wait_for("mailbox hosted", || l.p.net.is_hosted(&daemon.onion())).await;
    a.engine.send_text(l.bob, "after the picture").unwrap();
    wait_for("the text is deposited", || {
        states(a, l.bob).last() == Some(&MessageState::Sent)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_picture_has_the_same_size_on_the_wire() {
    let l = linked().await;
    let a = &l.p.list[0];
    a.engine.close_chat();
    wait_for("link down", || {
        a.engine.activity(Some(l.bob)).link != sc_engine::LinkState::Up
    })
    .await;

    let small = a.engine.send_image(l.bob, &picture(10)).unwrap();
    let large = a
        .engine
        .send_image(l.bob, &picture(MediaKind::Image.data_max()))
        .unwrap();
    let sizes = a.engine.with_core(|core| {
        let size = |id| core.outgoing(l.bob, id).unwrap().ciphertext.len();
        (size(&small), size(&large))
    });

    assert_eq!(sizes.0, MediaKind::Image.sealed_len());
    assert_eq!(sizes.1, MediaKind::Image.sealed_len());
    let too_large = picture(MediaKind::Image.data_max() + 1);
    assert_eq!(
        a.engine.send_image(l.bob, &too_large).err(),
        Some(Error::Invalid)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_voice_message_is_read_when_it_is_played() {
    let l = linked().await;
    let (a, b) = (&l.p.list[0], &l.p.list[1]);
    let packed = picture(8_000);

    a.engine.send_voice(l.bob, &packed, 11).unwrap();
    wait_for("it arrives", || {
        b.engine.messages(l.alice).unwrap().len() == 1
    })
    .await;
    let got = b.engine.messages(l.alice).unwrap().remove(0);
    assert_eq!((got.kind, got.seconds), (ChatKind::Voice, 11));
    assert_eq!(b.engine.media(l.alice, &got.id).unwrap(), packed);

    // Showing the chat does not read it; playing it does (spec 8.4).
    // トークを表示しても既読にならない。再生すると既読になる。
    b.engine.mark_read(l.alice).unwrap();
    assert_eq!(states(b, l.alice), [MessageState::Unread]);
    b.engine.mark_played(l.alice, &got.id).unwrap();
    assert_eq!(states(b, l.alice), [MessageState::Seen]);
    wait_for("A sees it was played", || {
        states(a, l.bob) == [MessageState::Read]
    })
    .await;

    // 30 minutes after it was played, the sound is gone with the line.
    // 再生から 30 分で、行と一緒に音も消える。
    l.p.net.advance(READ_TTL_SECS + 1);
    wait_for("erased", || b.engine.messages(l.alice).unwrap().is_empty()).await;
    assert_eq!(
        b.engine.media(l.alice, &got.id).err(),
        Some(Error::NotFound)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_waits_at_the_mailbox_as_one_blob() {
    let l = linked().await;
    let (a, b) = (&l.p.list[0], &l.p.list[1]);
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(l.p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    wait_for("mailbox hosted", || l.p.net.is_hosted(&daemon.onion())).await;

    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    b.engine.open_chat(l.alice).unwrap();
    wait_for("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(l.bob, 0).unwrap().0.is_empty())
    })
    .await;

    a.engine.close_chat();
    b.engine.close_chat();
    let jpeg = picture(200_000);
    a.engine.send_image(l.bob, &jpeg).unwrap();
    wait_for("collected by B", || {
        b.engine.messages(l.alice).unwrap().len() == 1
    })
    .await;

    let got = b.engine.messages(l.alice).unwrap().remove(0);
    assert_eq!(b.engine.media(l.alice, &got.id).unwrap(), jpeg);
    wait_for("A sees it left", || {
        states(a, l.bob) != [MessageState::Waiting]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn withheld_receipts_leave_the_sender_at_sent() {
    let l = linked().await;
    let (a, b) = (&l.p.list[0], &l.p.list[1]);
    b.engine
        .with_core(|core| core.set_receipts(Receipts::Withheld))
        .unwrap();

    a.engine.send_text(l.bob, "did you get this?").unwrap();
    wait_for("it arrives", || texts(b, l.alice).len() == 1).await;
    b.engine.mark_read(l.alice).unwrap();

    wait_for("A sees it left", || {
        states(a, l.bob) == [MessageState::Sent]
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(states(a, l.bob), [MessageState::Sent]);
    assert_eq!(states(b, l.alice), [MessageState::Seen]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_for_many_is_one_message_each() {
    let p = phones(3);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    let (bob, alice_at_b) = register(a, b);
    let (carol, alice_at_c) = register(a, c);

    a.engine
        .broadcast(&[bob, carol], "tonight at eight")
        .unwrap();
    a.engine.open_chat(bob).unwrap();
    wait_for("B has it", || texts(b, alice_at_b) == ["tonight at eight"]).await;
    a.engine.open_chat(carol).unwrap();
    wait_for("C has it", || texts(c, alice_at_c) == ["tonight at eight"]).await;

    let id_at = |device: &Device, chat| device.engine.messages(chat).unwrap()[0].id;
    assert_ne!(id_at(b, alice_at_b), id_at(c, alice_at_c));
    assert!(a.engine.broadcast(&[bob, 12345], "x").is_err());
}

/// A text for many is still here until every copy left, not only the first;
/// the empty first messages that wait before it are not the user's.
/// 一斉送信の文面は、全員の分が出るまで、この端末にある。1 人目の分だけでは足りない。その前
/// から待っている空の最初の 1 通は、利用者のものではない。
#[tokio::test(flavor = "multi_thread")]
async fn a_text_for_many_is_unsent_until_all_left() {
    let p = phones(3);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    let (bob, _) = register(a, b);
    let (carol, alice_at_c) = register(a, c);
    c.engine.stop().await;
    assert!(!a.engine.activity(None).unsent);

    a.engine.broadcast(&[bob, carol], "tonight").unwrap();
    assert!(a.engine.activity(None).unsent);
    a.engine.open_chat(bob).unwrap();
    wait_for("B's copy left", || {
        a.engine.with_core(|core| core.queued(bob)).is_empty()
    })
    .await;
    assert!(a.engine.activity(None).unsent);

    let c = Device::reopen(&p.net, p._dirs[2].path());
    a.engine.open_chat(carol).unwrap();
    wait_for("C has it", || texts(&c, alice_at_c) == ["tonight"]).await;
    wait_for("all left", || !a.engine.activity(None).unsent).await;
}

/// A group of three made by C; A and B dial C and do not know each other.
struct Team {
    p: Phones,
    /// The group's chat on A, B and C. A、B、C での、グループのトーク。
    chats: [ContactId; 3],
}

async fn team() -> Team {
    let p = phones(3);
    let (a_c, c_a) = register(&p.list[0], &p.list[2]);
    let (b_c, c_b) = register(&p.list[1], &p.list[2]);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    a.engine.open_chat(a_c).unwrap();
    b.engine.open_chat(b_c).unwrap();

    let at_c = c.engine.group_create("team", &[c_a, c_b]).unwrap();
    wait_for("both are asked", || {
        let asked = |device: &Device| device.engine.groups().unwrap().len() == 1;
        asked(a) && asked(b)
    })
    .await;
    let chat_of = |device: &Device| device.engine.groups().unwrap()[0].chat;
    let (at_a, at_b) = (chat_of(a), chat_of(b));
    assert_eq!(a.engine.groups().unwrap()[0].state, GroupState::Invited);
    // Before the answer, nothing is sent. 答える前は、何も送れない。
    assert!(a.engine.group_send_text(at_a, "too early").is_err());

    a.engine.group_accept(at_a).unwrap();
    b.engine.group_accept(at_b).unwrap();
    // The creator's introductions run by themselves. 作成者の紹介は、自動で進む。
    wait_for("A and B found each other", || {
        let found = |device: &Device| device.engine.groups().unwrap()[0].reachable == 2;
        found(a) && found(b)
    })
    .await;
    for (device, chat) in [(a, at_a), (b, at_b), (c, at_c)] {
        device.engine.open_group(chat).unwrap();
    }

    Team {
        p,
        chats: [at_a, at_b, at_c],
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_text_reaches_every_member() {
    let t = team().await;
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    let [at_a, at_b, at_c] = t.chats;

    // The contact the group made is marked as not compared. グループでできた連絡先は、未照合。
    let made = a.engine.contacts().unwrap();
    let new = made.iter().find(|info| info.verify == Verify::Introduced);
    assert!(new.is_some_and(|info| info.label.starts_with("team#")));
    assert!(a.engine.intro_offers().is_empty());

    a.engine.group_send_text(at_a, "hello team").unwrap();
    wait_for("B and C have it", || {
        texts(b, at_b) == ["hello team"] && texts(c, at_c) == ["hello team"]
    })
    .await;
    let got = b.engine.messages(at_b).unwrap().remove(0);
    let a_in_b = b.engine.group_members(at_b).unwrap();
    let sender = a_in_b.iter().find(|member| Some(member.id) == got.member);
    assert!(sender.is_some_and(|member| member.contact.is_some() && !member.me));

    wait_for("A sees it reached both", || {
        let message = a.engine.messages(at_a).unwrap().remove(0);
        message.state == MessageState::Delivered && message.reached == (2, 2)
    })
    .await;
    // It is not in any one-to-one chat. 1 対 1 のトークには入らない。
    for info in b.engine.contacts().unwrap() {
        assert!(texts(b, info.id).is_empty());
    }

    // Everyone has it: the sender's copy goes after 30 minutes (spec 8.4).
    // 全員に届いた。送り手の控えは、30 分で消える。
    t.p.net.advance(READ_TTL_SECS + 1);
    wait_for("the copy is erased", || {
        a.engine.messages(at_a).unwrap().is_empty()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_picture_reaches_every_member() {
    let t = team().await;
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    let [at_a, at_b, at_c] = t.chats;
    // A can send to B once B's first message is in, and the other way.
    // 互いの最初の 1 通が届けば、画像を送れる。
    wait_for("all may send", || {
        let ready = |device: &Device| {
            let contacts = device.engine.contacts().unwrap();
            contacts.iter().all(|info| info.can_send)
        };
        ready(a) && ready(b) && ready(c)
    })
    .await;

    let jpeg = picture(50_000);
    let kind = MediaType::Image;
    let id = b.engine.group_send_media(at_b, kind, &jpeg, 0).unwrap();
    wait_for("A and C have it", || {
        let has = |device: &Device, chat| device.engine.media(chat, &id).is_ok();
        has(a, at_a) && has(c, at_c)
    })
    .await;

    assert_eq!(a.engine.media(at_a, &id).unwrap(), jpeg);
    assert_eq!(c.engine.messages(at_c).unwrap()[0].kind, ChatKind::Image);
}

/// A group message that has left for some members only is still on this
/// device: the chat says so until it has left for every one.
/// 一部のメンバーにだけ出たグループのメッセージは、まだ端末に残っている。全員に出るまで、
/// トークにそう表示する。
#[tokio::test(flavor = "multi_thread")]
async fn a_group_message_waits_until_it_left_for_all() {
    let t = team().await;
    let (a, b) = (&t.p.list[0], &t.p.list[1]);
    let [at_a, ..] = t.chats;
    wait_for("A may send to both", || {
        let contacts = a.engine.contacts().unwrap();
        contacts.iter().all(|info| info.can_send)
    })
    .await;
    b.engine.stop().await;

    a.engine.group_send_text(at_a, "to both").unwrap();
    let line = || a.engine.messages(at_a).unwrap().remove(0);
    wait_for("it left for C", || line().reached == (1, 2)).await;
    assert_eq!(line().state, MessageState::Waiting);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_who_left_gets_nothing_more() {
    let t = team().await;
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    let [at_a, at_b, at_c] = t.chats;

    b.engine.group_leave(at_b).unwrap();
    assert!(b.engine.groups().unwrap().is_empty());
    wait_for("A and C know", || {
        let others = |device: &Device| device.engine.groups().unwrap()[0].others;
        others(a) == 1 && others(c) == 1
    })
    .await;

    a.engine.group_send_text(at_a, "just us").unwrap();
    wait_for("C has it", || said(c, at_c) == ["just us"]).await;
    let lines = a.engine.messages(at_a).unwrap();
    let sent = lines.iter().find(|line| line.outgoing).unwrap();
    assert_eq!(sent.reached.1, 1);
    // Who left stays in the chat of those who remain. 抜けた人は、残った人のトークに残る。
    assert_eq!(notices(a, at_a), [Notice::Left]);
    assert_eq!(notices(c, at_c), [Notice::Left]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_creator_removes_a_member() {
    let t = team().await;
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    let [at_a, _, at_c] = t.chats;
    let b_at_c = c.engine.group_members(at_c).unwrap()[2].contact.unwrap();

    // Only the creator may. 作成者だけができる。
    let c_at_a = a.engine.group_members(at_a).unwrap()[0].contact.unwrap();
    assert!(a.engine.group_remove(at_a, c_at_a).is_err());

    c.engine.group_remove(at_c, b_at_c).unwrap();
    wait_for("B is out and A knows", || {
        b.engine.groups().unwrap().is_empty() && a.engine.groups().unwrap()[0].others == 1
    })
    .await;
    assert_eq!(notices(a, at_a), [Notice::Removed]);
}

/// A contact the creator deletes leaves the creator's group too: a member
/// without a contact could not be removed any more, and the others would go
/// on sending to it.
/// 作成者が削除した連絡先は、作成者のグループからも外れる。連絡先のないメンバーはもう
/// 外せず、他のメンバーは送り続けてしまう。
#[tokio::test(flavor = "multi_thread")]
async fn a_contact_the_creator_deletes_leaves_the_group() {
    let t = team().await;
    let (a, c) = (&t.p.list[0], &t.p.list[2]);
    let [at_a, _, at_c] = t.chats;
    let b_at_c = c.engine.group_members(at_c).unwrap()[2].contact.unwrap();

    c.engine.delete_contact(b_at_c).unwrap();
    assert_eq!(c.engine.group_members(at_c).unwrap().len(), 2);
    wait_for("A knows", || a.engine.groups().unwrap()[0].others == 1).await;
    assert_eq!(notices(a, at_a), [Notice::Removed]);
}

/// A member reached through its mailbox is told at once, not at the
/// creator's next round of upkeep.
/// 預かり役を通して届くメンバーにも、作成者の次の定期処理を待たず、すぐに伝える。
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_contact_is_told_of_at_once() {
    let mut t = team().await;
    let [_, _, at_c] = t.chats;
    let c = t.p.list.pop().unwrap();
    let a = &t.p.list[0];
    let members = c.engine.group_members(at_c).unwrap();
    let (a_at_c, b_at_c) = (members[1].contact.unwrap(), members[2].contact.unwrap());

    // A gets a mailbox and tells C over the group's link.
    // A が預かり役を持ち、グループのリンクで C に知らせる。
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::open(t.p.net.clone(), mailbox_dir.path()).unwrap();
    let daemon = Arc::new(daemon.with_grace(Duration::ZERO));
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    wait_for("mailbox hosted", || t.p.net.is_hosted(&daemon.onion())).await;
    let pairing = a.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    wait_for("C knows A's mailbox", || {
        c.engine
            .with_core(|core| !core.deposit_targets(a_at_c, 0).unwrap().0.is_empty())
    })
    .await;

    // No link to A any more, and C's upkeep comes round once an hour.
    // A とのリンクはもうない。C の定期処理は、1 時間に 1 回。
    a.engine.close_chat();
    c.engine.stop().await;
    drop(c);
    let rare_upkeep = Tuning {
        upkeep: Duration::from_secs(3600),
        ..FAST
    };
    let c = Device::reopen_on(&t.p.net, t.p._dirs[2].path(), rare_upkeep);
    // The round at the start is over. 起動時の 1 回は、もう済んだ。
    tokio::time::sleep(FAST.upkeep * 4).await;

    c.engine.delete_contact(b_at_c).unwrap();
    wait_for("A knows", || a.engine.groups().unwrap()[0].others == 1).await;
}

/// A deleted contact is no receiver any more: what had not left for it
/// keeps no group line waiting, and a line for it alone goes. A group line
/// cannot be taken back, so nothing else would clear it.
/// 削除した連絡先は、もう受け手ではない。その相手に出ていなかった分は、グループの行を
/// 待たせない。その相手だけに宛てた行は消える。グループの行は取り消せないので、ほかに
/// 片付ける手段がない。
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_contact_is_no_receiver_any_more() {
    let t = team().await;
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    let [at_a, ..] = t.chats;
    let members = a.engine.group_members(at_a).unwrap();
    let (c_at_a, b_at_a) = (members[0].contact.unwrap(), members[2].contact.unwrap());
    wait_for("A may send to both", || {
        let contacts = a.engine.contacts().unwrap();
        contacts.iter().all(|info| info.can_send)
    })
    .await;
    b.engine.stop().await;

    a.engine.group_send_text(at_a, "to both").unwrap();
    let line = || a.engine.messages(at_a).unwrap().remove(0);
    wait_for("it left for C", || line().reached == (1, 2)).await;
    a.engine.delete_contact(b_at_a).unwrap();
    assert_eq!(line().reached, (1, 1));
    assert_ne!(line().state, MessageState::Waiting);

    // What left for C stays; what had not left for C alone goes with C.
    // C に出た行は残る。C だけに宛てて、まだ出ていない行は、C と一緒に消える。
    c.engine.stop().await;
    a.engine.group_send_text(at_a, "to C alone").unwrap();
    assert_eq!(texts(a, at_a), ["to both", "to C alone"]);
    a.engine.delete_contact(c_at_a).unwrap();
    assert_eq!(texts(a, at_a), ["to both"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_message_shows_in_its_own_group_only() {
    let p = phones(3);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    let (a_b, b_a) = register(a, b);
    let (a_c, c_a) = register(a, c);
    a.engine.open_chat(a_b).unwrap();
    wait_for("link", || b.engine.contacts().unwrap()[0].can_send).await;

    // B makes a group with A. C is not in it, yet is A's contact.
    // B が A とグループを作る。C は A の連絡先だが、グループには入っていない。
    let at_b = b.engine.group_create("pair", &[b_a]).unwrap();
    wait_for("A is asked", || a.engine.groups().unwrap().len() == 1).await;
    let at_a = a.engine.groups().unwrap()[0].chat;
    a.engine.group_accept(at_a).unwrap();

    // C makes a group of its own with A: what C sends shows there alone.
    // C は、A と別のグループを作る。C が送ったものは、そのグループにだけ出る。
    let at_c = c.engine.group_create("other", &[c_a]).unwrap();
    a.engine.open_chat(a_c).unwrap();
    wait_for("A is asked again", || a.engine.groups().unwrap().len() == 2).await;
    let other_at_a = a.engine.groups().unwrap()[1].chat;
    a.engine.group_accept(other_at_a).unwrap();
    c.engine.group_send_text(at_c, "from c").unwrap();
    wait_for("A has C's text", || texts(a, other_at_a) == ["from c"]).await;

    assert!(texts(a, at_a).is_empty());
    let _ = at_b;
}

/// The group chat is opened before the members have found each other: the
/// links to members found later must come up without opening it again.
#[tokio::test(flavor = "multi_thread")]
async fn members_found_while_the_group_is_open_are_linked() {
    let p = phones(3);
    let (a_c, c_a) = register(&p.list[0], &p.list[2]);
    let (b_c, c_b) = register(&p.list[1], &p.list[2]);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    a.engine.open_chat(a_c).unwrap();
    b.engine.open_chat(b_c).unwrap();
    c.engine.group_create("team", &[c_a, c_b]).unwrap();
    wait_for("both are asked", || {
        let asked = |device: &Device| device.engine.groups().unwrap().len() == 1;
        asked(a) && asked(b)
    })
    .await;

    let chat_of = |device: &Device| device.engine.groups().unwrap()[0].chat;
    let (at_a, at_b) = (chat_of(a), chat_of(b));
    for (device, chat) in [(a, at_a), (b, at_b)] {
        device.engine.group_accept(chat).unwrap();
        device.engine.open_group(chat).unwrap();
    }
    wait_for("A and B found each other", || {
        let found = |device: &Device| device.engine.groups().unwrap()[0].reachable == 2;
        found(a) && found(b)
    })
    .await;

    a.engine.group_send_text(at_a, "found you").unwrap();
    wait_for("B has it", || texts(b, at_b) == ["found you"]).await;
}

/// The creator adds a third member later: the newcomer is told about the
/// group and introduced to those already in it.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_added_later_joins_and_is_reached() {
    let p = phones(3);
    let (a_c, c_a) = register(&p.list[0], &p.list[2]);
    let (b_c, c_b) = register(&p.list[1], &p.list[2]);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    a.engine.open_chat(a_c).unwrap();
    b.engine.open_chat(b_c).unwrap();

    let at_c = c.engine.group_create("team", &[c_a]).unwrap();
    wait_for("A is asked", || a.engine.groups().unwrap().len() == 1).await;
    let at_a = a.engine.groups().unwrap()[0].chat;
    a.engine.group_accept(at_a).unwrap();
    a.engine.open_group(at_a).unwrap();

    c.engine.group_add(at_c, c_b).unwrap();
    // Twice the same member is refused. 同じメンバーを 2 回は足せない。
    assert!(c.engine.group_add(at_c, c_b).is_err());
    wait_for("B is asked and A knows of three", || {
        b.engine.groups().unwrap().len() == 1 && a.engine.groups().unwrap()[0].others == 2
    })
    .await;
    let at_b = b.engine.groups().unwrap()[0].chat;
    b.engine.group_accept(at_b).unwrap();
    b.engine.open_group(at_b).unwrap();
    // A joined before B was a member: A is asked. A が参加したのは、B が入る前。A には尋ねる。
    wait_for("A is asked about B", || a.engine.intro_offers().len() == 1).await;
    assert_eq!(notices(a, at_a), [Notice::Added]);
    let offer = a.engine.intro_offers().remove(0);
    a.engine.intro_accept(&offer.id, "newcomer").unwrap();
    wait_for("A and B found each other", || {
        let found = |device: &Device| device.engine.groups().unwrap()[0].reachable == 2;
        found(a) && found(b)
    })
    .await;

    c.engine.open_group(at_c).unwrap();
    b.engine.group_send_text(at_b, "hello, I am new").unwrap();
    wait_for("A and C have it", || {
        said(a, at_a) == ["hello, I am new"] && texts(c, at_c) == ["hello, I am new"]
    })
    .await;
}
