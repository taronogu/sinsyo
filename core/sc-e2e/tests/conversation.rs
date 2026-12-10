//! Two phones and a mailbox, end to end, on an in-memory network.
//! 端末 2 台と預かり役を、メモリー上のネットワークで通しで動かす。

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use sc_e2e::{Device, FAST, MemNet};
use sc_engine::{
    Away, ContactId, Error, Event, Inbox, LinkState, MessageState, Net, Outbound, READ_TTL_SECS,
    SendTiming, Tuning, UNREAD_TTL_SECS, read_packet, write_packet,
};
use sc_mailbox::{Mailbox, Op, PairAuth, Reply, Request};
use sc_mailboxd::{Daemon, Reach};
use sc_proto::FrameKind;
use sc_store::Room;
use sc_tor::{AuthKey, OnionKey, link};

const WAIT_STEP: Duration = Duration::from_millis(10);
const WAIT_TRIES: u32 = 500;

/// Polls until `check` holds; panics with `what` after five seconds.
async fn until(what: &str, mut check: impl FnMut() -> bool) {
    for _ in 0..WAIT_TRIES {
        if check() {
            return;
        }
        tokio::time::sleep(WAIT_STEP).await;
    }

    panic!("timed out waiting for: {what}");
}

/// Runs the key exchange between two engines, as the apps do over BLE.
fn exchange(a: &Device, b: &Device) -> (ContactId, ContactId) {
    let (digits, kx0) = a.engine.kx_start_a().unwrap();
    b.engine.kx_start_b(&digits).unwrap();

    let mut to_b = vec![kx0];
    let mut to_a: Vec<Vec<u8>> = Vec::new();
    let (mut sas_a, mut sas_b) = (None, None);
    while !to_a.is_empty() || !to_b.is_empty() {
        for message in std::mem::take(&mut to_b) {
            let progress = b.engine.kx_receive(&message).unwrap();
            to_a.extend(progress.send);
            sas_b = progress.sas.or(sas_b);
        }
        for message in std::mem::take(&mut to_a) {
            let progress = a.engine.kx_receive(&message).unwrap();
            to_b.extend(progress.send);
            sas_a = progress.sas.or(sas_a);
        }
    }

    assert!(sas_a.is_some());
    assert_eq!(sas_a, sas_b);
    (
        a.engine.kx_confirm("bob").unwrap(),
        b.engine.kx_confirm("alice").unwrap(),
    )
}

struct Pair {
    net: MemNet,
    a: Device,
    b: Device,
    bob: ContactId,
    alice: ContactId,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

fn pair() -> Pair {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);

    Pair {
        net,
        a,
        b,
        bob,
        alice,
        _dirs: dirs,
    }
}

/// A's first message goes to B over a chat's link, and the link is closed
/// again. A owes B nothing then, so it dials nothing unasked: what a test
/// sees of the link afterwards is its own doing.
/// A の最初の 1 通を、トークのリンクで B に届け、リンクを閉じる。A が B に待たせているものが
/// なくなり、頼まれずに掛けることもない。その後に試験が見るリンクの動きは、試験自身が
/// 起こしたものになる。
async fn settled(a: &Device, b: &Device, bob: ContactId) {
    a.engine.open_chat(bob).unwrap();
    until("A's first message at B", || {
        b.engine.contacts().unwrap()[0].can_send
    })
    .await;
    until("B has confirmed", || {
        a.engine.with_core(|core| !core.owes(bob))
    })
    .await;
    a.engine.close_chat();
    until("A hung up", || {
        a.engine.activity(Some(bob)).link == LinkState::Closed
    })
    .await;
    a.events.forget();
}

/// The exchange, but A stops before B has the contact: no A is there to
/// dial B's onion for its first message.
/// 鍵交換。ただし A は、B に連絡先ができる前に止まる。最初の 1 通のために B のオニオンへ
/// 掛ける A が、いない。
async fn exchange_a_leaves(a: Device, b: &Device) -> (ContactId, ContactId) {
    let (digits, kx0) = a.engine.kx_start_a().unwrap();
    b.engine.kx_start_b(&digits).unwrap();
    sc_e2e::carry(&a, b, kx0);
    let bob = a.engine.kx_confirm("bob").unwrap();
    a.engine.stop().await;
    drop(a);

    (bob, b.engine.kx_confirm("alice").unwrap())
}

fn texts(device: &Device, contact: ContactId) -> Vec<String> {
    device
        .engine
        .messages(contact)
        .unwrap()
        .into_iter()
        .map(|message| message.text)
        .collect()
}

fn states(device: &Device, contact: ContactId) -> Vec<MessageState> {
    device
        .engine
        .messages(contact)
        .unwrap()
        .into_iter()
        .map(|message| message.state)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn contacts_show_the_same_fingerprint_and_emoji() {
    let p = pair();
    let (bob, alice) = (
        &p.a.engine.contacts().unwrap()[0],
        &p.b.engine.contacts().unwrap()[0],
    );

    assert_eq!(bob.fingerprint, alice.fingerprint);
    assert_eq!(bob.sas, alice.sas);
    assert_eq!((bob.label.as_str(), alice.label.as_str()), ("bob", "alice"));
    assert_eq!(bob.fingerprint.len(), 9);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_passcode_ends_the_exchange() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (digits, kx0) = a.engine.kx_start_a().unwrap();
    let wrong = if digits == "000000" {
        "000001"
    } else {
        "000000"
    };
    b.engine.kx_start_b(wrong).unwrap();

    let kx1 = b.engine.kx_receive(&kx0).unwrap().send.remove(0);
    let from_a = a.engine.kx_receive(&kx1).unwrap().send;
    b.engine.kx_receive(&from_a[0]).unwrap();

    assert!(b.engine.kx_receive(&from_a[1]).is_err());
    assert!(b.engine.kx_confirm("alice").is_err());
    assert!(b.engine.contacts().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn text_travels_over_the_link_with_receipts() {
    let p = pair();
    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    until("link up", || {
        p.a.events.saw(Event::LinkUp(p.bob)) && p.b.events.saw(Event::LinkUp(p.alice))
    })
    .await;

    p.a.engine.send_text(p.bob, "hello bob").unwrap();
    until("text at B", || texts(&p.b, p.alice) == ["hello bob"]).await;
    assert_eq!(states(&p.b, p.alice), [MessageState::Unread]);
    until("delivered at A", || {
        states(&p.a, p.bob) == [MessageState::Delivered]
    })
    .await;

    p.b.engine.mark_read(p.alice).unwrap();
    assert_eq!(states(&p.b, p.alice), [MessageState::Seen]);
    until("read at A", || states(&p.a, p.bob) == [MessageState::Read]).await;
}

/// B typed first, before anything from A arrived: the text waits, then goes.
#[tokio::test(flavor = "multi_thread")]
async fn b_can_type_before_a_and_it_is_sent_once_possible() {
    let p = pair();
    assert!(!p.b.engine.contacts().unwrap()[0].can_send);
    p.b.engine.send_text(p.alice, "me first").unwrap();
    assert_eq!(states(&p.b, p.alice), [MessageState::Waiting]);

    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();

    until("text at A", || texts(&p.a, p.bob) == ["me first"]).await;
    until("delivered at B", || {
        states(&p.b, p.alice) == [MessageState::Delivered]
    })
    .await;
    assert!(p.b.engine.contacts().unwrap()[0].can_send);
}

/// A's first message, as B's link or mailbox would hand it over.
/// A の最初の 1 通。B のリンクや預かり役が渡すのと同じもの。
fn first_from_a(p: &Pair) -> Vec<u8> {
    p.a.engine.with_core(|core| {
        let id = core.queued(p.bob)[0];
        core.outgoing(p.bob, &id).unwrap().ciphertext
    })
}

/// What B typed before it could send goes with its chat line after 7 days:
/// it must not leave once the line is erased.
/// B が、送れるようになる前に書いたものは、7 日でトークの行と一緒に消える。行が消えた後に
/// 送り出してはならない。
#[tokio::test(flavor = "multi_thread")]
async fn text_that_waited_past_its_time_never_leaves() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();
    let first = first_from_a(&p);

    let b = &p.b.engine;
    b.with_core(|core| core.send_text(p.alice, "too late", now).unwrap());
    b.with_core(|core| core.tick(now + 1).unwrap());
    let later = now + UNREAD_TTL_SECS + 1;
    b.with_core(|core| core.tick(later).unwrap());
    assert!(texts(&p.b, p.alice).is_empty());

    b.with_core(|core| core.receive(p.alice, &first, later).unwrap());
    assert!(b.with_core(|core| core.queued(p.alice)).is_empty());
}

/// What A wrote and could not send goes with its chat line after 7 days:
/// the ciphertext must not stay queued once the line is erased (spec 8.4).
/// A が書いて送れなかったものは、7 日でトークの行と一緒に消える。行が消えた後、暗号文を
/// 送出待ちに残してはならない（仕様 8.4）。
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_goes_with_its_erased_line() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();

    let a = &p.a.engine;
    let text = a.with_core(|core| core.send_text(p.bob, "too late", now).unwrap());
    let picture = a.with_core(|core| core.send_image(p.bob, &[7; 64], now).unwrap());
    let team = a.with_core(|core| core.group_create("team", &[p.bob], now).unwrap());
    let to_team = a.with_core(|core| core.group_send_text(team, "too late", now).unwrap());
    let queued_rows = || a.with_core(|core| core.store_mut().settings(QUEUED_ROWS).unwrap().len());
    assert_eq!(queued_rows(), 1);

    a.with_core(|core| core.tick(now + UNREAD_TTL_SECS + 1).unwrap());
    assert!(texts(&p.a, p.bob).is_empty());

    let queued = a.with_core(|core| core.queued(p.bob));
    assert!(!queued.contains(&text) && !queued.contains(&picture));
    assert!(!queued.contains(&to_team));
    assert_eq!(queued_rows(), 0);
}

// Where the engine keeps the ciphertext of a queued picture.
// 窓口が、送出待ちの画像の暗号文を置く行の名前の先頭。
const QUEUED_ROWS: &str = "q/";

/// A message that has not left can be taken back: its line goes, and it
/// never leaves. One that has left stays.
/// まだ出ていないメッセージは取り消せる。行が消え、後から出ることもない。出たものは残る。
#[tokio::test(flavor = "multi_thread")]
async fn a_message_still_here_can_be_taken_back() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();

    let a = &p.a.engine;
    let kept = a.with_core(|core| core.send_text(p.bob, "stays", now).unwrap());
    a.with_core(|core| core.mark_sent(p.bob, &kept).unwrap());
    let slip = a.with_core(|core| core.send_text(p.bob, "slip", now).unwrap());

    assert!(a.with_core(|core| core.take_back(p.bob, &slip).unwrap()));
    assert!(!a.with_core(|core| core.take_back(p.bob, &kept).unwrap()));

    assert_eq!(texts(&p.a, p.bob), ["stays"]);
    assert!(!a.with_core(|core| core.queued(p.bob)).contains(&slip));
}

/// The key of a message that never came goes after 7 days even when the
/// contact stays silent (spec 8.1).
/// 届かなかったメッセージの鍵は、相手が黙っていても 7 日で消える（仕様 8.1）。
#[tokio::test(flavor = "multi_thread")]
async fn a_skipped_key_goes_while_the_contact_is_silent() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();

    let a = &p.a.engine;
    a.with_core(|core| core.send_text(p.bob, "lost", now).unwrap());
    a.with_core(|core| core.send_text(p.bob, "came", now).unwrap());
    let second = a.with_core(|core| {
        let id = core.queued(p.bob)[1];
        core.outgoing(p.bob, &id).unwrap().ciphertext
    });

    let b = &p.b.engine;
    b.with_core(|core| core.receive(p.alice, &second, now).unwrap());
    let with_key = b.with_core(|core| core.ratchet_size(p.alice));

    b.with_core(|core| core.tick(now + UNREAD_TTL_SECS + 1).unwrap());
    assert!(b.with_core(|core| core.ratchet_size(p.alice)) < with_key);
}

/// Within the 7 days it leaves as before.
/// 7 日のうちは、これまでどおり送り出す。
#[tokio::test(flavor = "multi_thread")]
async fn text_that_waited_less_than_its_time_leaves() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();
    let first = first_from_a(&p);

    let b = &p.b.engine;
    b.with_core(|core| core.send_text(p.alice, "in time", now).unwrap());
    b.with_core(|core| core.tick(now + 1).unwrap());
    let later = now + UNREAD_TTL_SECS - 1;
    b.with_core(|core| core.tick(later).unwrap());

    b.with_core(|core| core.receive(p.alice, &first, later).unwrap());
    assert_eq!(b.with_core(|core| core.queued(p.alice)).len(), 1);
}

// One more than the ratchet skips in one chain (spec 8.1).
// ラチェットが 1 つの鎖で飛ばせる数より、1 つ多い。
const LOST_IN_A_ROW: usize = 1001;

/// More messages are lost in a row than the ratchet can skip: nothing from
/// A can be read any more. B must see that, not an empty chat.
/// ラチェットが飛ばせる数を超えて、続けて失われた。A からのものは、もう読めない。B には、
/// 空のトークではなく、そのことが見えなければならない。
#[tokio::test(flavor = "multi_thread")]
async fn a_direction_that_cannot_be_read_is_shown() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();
    let later: Vec<Vec<u8>> = p.a.engine.with_core(|core| {
        let lost = 0..LOST_IN_A_ROW;
        for _ in lost {
            core.send_text(p.bob, "lost", now).unwrap();
        }
        let texts = ["first after", "second after"];
        let ids = texts.map(|text| core.send_text(p.bob, text, now).unwrap());

        ids.map(|id| core.outgoing(p.bob, &id).unwrap().ciphertext)
            .to_vec()
    });
    let broken = || p.b.engine.contacts().unwrap()[0].receive_broken;
    assert!(!broken());

    for message in &later {
        let changes =
            p.b.engine
                .with_core(|core| core.receive(p.alice, message, now).unwrap());
        // The list says it once. 一覧には、1 回だけ知らせる。
        assert_eq!(changes.roster, message == &later[0]);
    }

    assert!(broken());
    assert!(texts(&p.b, p.alice).is_empty());
}

/// The mark goes once a message can be read again (spec 8.1).
/// 読めるメッセージが届けば、記録は消える（仕様 8.1）。
#[tokio::test(flavor = "multi_thread")]
async fn a_readable_message_clears_the_broken_mark() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();
    let [early, late] = p.a.engine.with_core(|core| {
        let early = core.send_text(p.bob, "early", now).unwrap();
        for _ in 0..LOST_IN_A_ROW {
            core.send_text(p.bob, "lost", now).unwrap();
        }
        let late = core.send_text(p.bob, "late", now).unwrap();

        [early, late].map(|id| core.outgoing(p.bob, &id).unwrap().ciphertext)
    });
    let broken = || p.b.engine.contacts().unwrap()[0].receive_broken;
    let receive = |message: &[u8]| {
        p.b.engine
            .with_core(|core| core.receive(p.alice, message, now).unwrap())
    };

    receive(&late);
    assert!(broken());

    // The one sent before the gap is within reach. 欠落より前の 1 通は、届く範囲にある。
    receive(&early);
    assert!(!broken());
    assert_eq!(texts(&p.b, p.alice), ["early"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn long_text_spans_several_blocks() {
    let p = pair();
    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    let long = "長い文章。".repeat(400);

    p.a.engine.send_text(p.bob, &long).unwrap();

    until("long text at B", || texts(&p.b, p.alice) == [long.clone()]).await;
}

/// The side that hosts publishes its onion while the app is open, chat on
/// screen or not, so the contact connects without waiting for a publication
/// (spec 9).
#[tokio::test(flavor = "multi_thread")]
async fn onion_is_up_while_the_app_is_open() {
    let p = pair();
    let onion =
        p.b.engine
            .with_core(|core| core.link_info(p.alice).unwrap().my_onion.address());
    until("hosted", || p.net.is_hosted(&onion)).await;
    settled(&p.a, &p.b, p.bob).await;

    p.a.engine.open_chat(p.bob).unwrap();
    until("linked", || p.a.events.saw(Event::LinkUp(p.bob))).await;
    p.a.engine.close_chat();
    until("hung up", || p.a.events.saw(Event::LinkDown(p.bob))).await;
    assert!(p.net.is_hosted(&onion));

    p.b.engine.stop().await;
    until("taken down", || !p.net.is_hosted(&onion)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn read_messages_are_erased_after_thirty_minutes() {
    let p = pair();
    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    p.a.engine.send_text(p.bob, "short lived").unwrap();
    until("text at B", || texts(&p.b, p.alice).len() == 1).await;
    p.b.engine.mark_read(p.alice).unwrap();
    until("read at A", || states(&p.a, p.bob) == [MessageState::Read]).await;

    p.net.advance(READ_TTL_SECS - 1);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        (texts(&p.a, p.bob).len(), texts(&p.b, p.alice).len()),
        (1, 1)
    );

    p.net.advance(1);
    until("erased on both", || {
        texts(&p.a, p.bob).is_empty() && texts(&p.b, p.alice).is_empty()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn conversation_continues_after_both_restart() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange(&a, &b);
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    a.engine.send_text(bob, "before").unwrap();
    until("first text", || texts(&b, alice) == ["before"]).await;
    a.engine.stop().await;
    b.engine.stop().await;

    let (a, b) = (
        Device::reopen(&net, dirs.0.path()),
        Device::reopen(&net, dirs.1.path()),
    );
    assert_eq!(texts(&b, alice), ["before"]);
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    b.engine.send_text(alice, "after").unwrap();

    until("text after restart", || {
        texts(&a, bob) == ["before", "after"]
    })
    .await;
}

/// A stopped engine hosts nothing, also when a contact was added just
/// before: the work that publishes for new contacts must not start a
/// service after the services were stopped. On one thread, so that the
/// tasks run in the same order every time.
/// 止めたエンジンは、何も公開しない。直前に連絡先が増えていても同じ。新しい連絡先のために
/// 公開する処理が、サービスを止めた後に公開し直してはならない。タスクの順番が毎回同じに
/// なるよう、1 スレッドで動かす。
#[tokio::test]
async fn a_stopped_engine_hosts_nothing() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    // The engines' tasks start, and now watch for new contacts.
    // エンジンのタスクが動き出し、新しい連絡先を待つようになる。
    tokio::time::sleep(FAST.host_stagger).await;
    let (bob, alice) = exchange(&a, &b);
    let onion_of = |device: &Device, contact| {
        let info = device.engine.with_core(|core| core.link_info(contact));

        info.unwrap().my_onion.address()
    };
    let onions = [onion_of(&a, bob), onion_of(&b, alice)];

    // B waits for A's connection, so B is the one that publishes. It stops
    // before its tasks have seen the new contact.
    // B は A の接続を待つ側なので、公開するのは B。タスクが新しい連絡先に気付く前に止める。
    b.engine.stop().await;
    a.engine.stop().await;

    tokio::time::sleep(FAST.host_stagger * 20).await;
    assert!(onions.iter().all(|onion| !net.is_hosted(onion)));

    // A call that was still on its way when the engine stopped changes
    // nothing either.
    // 窓口を止めた時点でまだ途中だった呼び出しがあっても、同じ。
    b.engine.open_chat(alice).unwrap();
    tokio::time::sleep(FAST.host_stagger * 20).await;
    assert!(onions.iter().all(|onion| !net.is_hosted(onion)));
}

/// A mailbox that starts again comes back with the keys of its introduction
/// points: the descriptors its users keep stay good.
/// 起動し直した預かり役は、紹介点の鍵を持ったまま戻る。利用者が保存している記述子が、
/// そのまま使える。
#[tokio::test(flavor = "multi_thread")]
async fn mailbox_keeps_its_service_keys_over_a_restart() {
    let net = MemNet::new();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let open = || {
        Arc::new(
            Daemon::open(net.clone(), mailbox_dir.path())
                .unwrap()
                .with_settle(Duration::from_millis(20)),
        )
    };

    let daemon = open();
    let runner = daemon.clone();
    let running = tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let keys = net.held_keys();
    until("keys stored", || daemon.has_stored_service()).await;

    // The process ends: Tor holds these keys in memory only.
    // プロセスが終わる。Tor は、この鍵をメモリーにしか持たない。
    running.abort();
    let _ = running.await;
    drop(daemon);
    net.forget_keys();

    let daemon = open();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted again", || net.is_hosted(&daemon.onion())).await;
    assert_eq!(net.held_keys(), keys);
}

/// Callers that keep coming do not put off the storing of the service's keys.
/// 接続が続けて来ても、サービスの鍵の保存は先送りにならない。
#[tokio::test(flavor = "multi_thread")]
async fn service_keys_are_stored_while_callers_keep_coming() {
    const SETTLE: Duration = Duration::from_millis(300);
    const CALL_EVERY: Duration = Duration::from_millis(30);
    const CALLS: u32 = 40;

    let net = MemNet::new();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_settle(SETTLE),
    );
    let qr = daemon.begin_pairing().unwrap();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;

    for _ in 0..CALLS {
        let _ = net.dial(&qr.onion, Some(qr.pair_auth_sk)).await;
        tokio::time::sleep(CALL_EVERY).await;
    }

    assert!(daemon.has_stored_service());
}

/// A caller is answered while the mailbox waits for changed keys to settle.
/// 預かり役が鍵の変更の落ち着きを待っている間も、掛けてきた相手に応答する。
#[tokio::test(flavor = "multi_thread")]
async fn mailbox_answers_while_changed_keys_settle() {
    const GRACE: Duration = Duration::from_secs(60);

    let net = MemNet::new();
    let dirs = tempfile::tempdir().unwrap();
    let b = Device::create(&net, dirs.path());
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(GRACE),
    );
    let qr = daemon.begin_pairing().unwrap();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;

    // Pairing changes the allowed keys; the service learns them after GRACE.
    // 組み合わせで、許可する鍵が変わる。サービスに伝わるのは GRACE の後。
    let (pairing, text) = (b.engine.clone(), qr.to_text());
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &text))
        .await
        .unwrap()
        .unwrap();

    let mut stream = net
        .dial(&qr.onion, Some(qr.pair_auth_sk))
        .await
        .expect("the service still knows the old key");
    write_packet(&mut stream, b"not a request").await.unwrap();
    let answered = tokio::time::timeout(Duration::from_secs(5), read_packet(&mut stream)).await;
    assert!(matches!(answered, Ok(Ok(_))));
}

/// A pairing code that was used says so to whoever tries it again: the
/// screen can ask for a reset of the mailbox instead of naming the network
/// (spec 6.2).
/// 使用済みの組み合わせの QR は、もう一度試した相手にそう伝わる。画面は、回線のせいにせず、
/// 預かり役の初期化を求められる（仕様 6.2）。
#[tokio::test(flavor = "multi_thread")]
async fn a_used_pairing_code_is_told_apart() {
    const GRACE: Duration = Duration::from_secs(60);

    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let first = Device::create(&net, dirs[0].path());
    let second = Device::create(&net, dirs[1].path());
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(GRACE),
    );
    let text = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;

    // The service knows the code's key until GRACE has passed.
    // GRACE が過ぎるまで、サービスは QR の鍵を知っている。
    let mut results = Vec::new();
    for device in [&first, &second] {
        let (pairing, text) = (device.engine.clone(), text.clone());
        let paired = tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &text));
        results.push(paired.await.unwrap());
    }

    assert_eq!(results, [Ok(()), Err(Error::NoPairing)]);
    assert!(
        second
            .engine
            .with_core(|core| core.mailbox_list().is_empty())
    );
}

/// The mailbox tells its screen whether it reached itself and how
/// many blobs it keeps.
/// 預かり役は、サービスが公開済みかと、保管している塊の数を、画面に伝える。
#[tokio::test(flavor = "multi_thread")]
async fn mailbox_tells_what_it_keeps_and_whether_it_is_up() {
    let Pair {
        net,
        a,
        b,
        bob,
        alice,
        _dirs: dirs,
    } = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    assert_eq!(daemon.reach(), Reach::Publishing);
    assert_eq!(daemon.kept(), 0);

    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    let running = tokio::spawn(async move { runner.run().await });
    until("mailbox reachable", || daemon.reach() == Reach::Reachable).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;
    // A's first message would be kept as well, were it still waiting.
    // A の最初の 1 通が待っていると、それも預かり役に残る。
    until("nothing else waits", || nothing_queued(&a, bob)).await;
    b.engine.stop().await;
    drop(b);
    a.engine.close_chat();
    a.engine.send_text(bob, "kept for you").unwrap();
    until("deposited", || states(&a, bob) == [MessageState::Sent]).await;
    assert_eq!(daemon.kept(), 1);

    let b = Device::reopen(&net, dirs.1.path());
    until("collected by B", || texts(&b, alice) == ["kept for you"]).await;
    until("nothing kept", || daemon.kept() == 0).await;

    // The service goes down with the task that ran it.
    // サービスは、動かしていたタスクと一緒に止まる。
    running.abort();
    let _ = running.await;
    assert_eq!(daemon.reach(), Reach::Publishing);
}

/// One failed probe is not shown as an outage; two in a row are, and the
/// next one that gets through ends it.
/// 確認が 1 回失敗しただけでは、不通と表示しない。2 回続けて失敗したら表示し、次に通れば戻る。
#[tokio::test(flavor = "multi_thread")]
async fn mailbox_reports_an_outage_after_two_failed_probes() {
    const PACE: Duration = Duration::from_millis(50);

    let net = MemNet::new();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_probe_pace(PACE, PACE),
    );
    // A service that was never reached is still being published.
    // 一度も接続できていないサービスは、まだ公開の途中。
    net.fail_probes(3);
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("three probes", || net.probes() >= 3).await;
    assert_eq!(daemon.reach(), Reach::Publishing);
    until("reached", || daemon.reach() == Reach::Reachable).await;

    let before = net.probes();
    net.fail_probes(1);
    while net.probes() < before + 2 {
        assert_eq!(daemon.reach(), Reach::Reachable);
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    net.fail_probes(u64::MAX);
    until("lost", || daemon.reach() == Reach::Lost).await;
    net.fail_probes(0);
    until("reached again", || daemon.reach() == Reach::Reachable).await;
}

/// B is away; A's message waits at B's mailbox and B collects it later.
#[tokio::test(flavor = "multi_thread")]
async fn message_waits_at_the_mailbox_while_the_peer_is_away() {
    let p = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || p.net.is_hosted(&daemon.onion())).await;

    // B pairs with the mailbox and tells A about it over the link.
    let b = p.b;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(b.engine.own_mailboxes()[0].0, "home pc");
    assert!(daemon.is_paired());

    p.a.engine.open_chat(p.bob).unwrap();
    b.engine.open_chat(p.alice).unwrap();
    until("A knows B's mailbox", || {
        p.a.engine
            .with_core(|core| !core.deposit_targets(p.bob, 0).unwrap().0.is_empty())
    })
    .await;

    // B goes away. A writes; with no link the message goes to the mailbox.
    b.engine.close_chat();
    p.a.engine.close_chat();
    p.a.engine.send_text(p.bob, "while you were away").unwrap();
    until("deposited", || states(&p.a, p.bob) == [MessageState::Sent]).await;
    assert!(texts(&b, p.alice).is_empty() || texts(&b, p.alice) == ["while you were away"]);

    until("collected by B", || {
        texts(&b, p.alice) == ["while you were away"]
    })
    .await;

    // The app can stop between using a counter and storing it. Starting from
    // the time keeps a later run ahead of anything used before.
    let later = p.net.now() + 60;
    let (_, _, owner) = b
        .engine
        .with_core(|core| core.mailbox_owner(0, later))
        .unwrap();
    assert!(owner.counter() >= later * 1000);
}

/// A deposit reaches a phone that is running at once: the phone keeps a
/// connection to its mailbox and does not wait for its next round of upkeep.
#[tokio::test(flavor = "multi_thread")]
async fn deposit_reaches_a_running_phone_at_once() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let rare_upkeep = Tuning {
        upkeep: Duration::from_secs(3600),
        ..FAST
    };
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create_on(&net, dirs.1.path(), rare_upkeep);
    let (bob, alice) = exchange(&a, &b);

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;
    b.engine.close_chat();
    a.engine.close_chat();
    // Let B's upkeep, woken by the pairing, finish before the deposit.
    tokio::time::sleep(Duration::from_millis(300)).await;

    a.engine.send_text(bob, "right now").unwrap();
    until("collected by B", || texts(&b, alice) == ["right now"]).await;
}

/// A contact without a mailbox of its own, who dials, can be told of my new
/// mailbox only over my onion: it stays up for that contact, though the
/// mailbox takes what arrives from now on.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_mailbox_is_told_without_opening_the_chat() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());
    let (bob, _) = exchange(&a, &b);

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    // Only A opens the chat; B's app is open on another screen.
    // トークを開くのは A だけ。B のアプリは、別の画面を開いている。
    a.engine.open_chat(bob).unwrap();
    until("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;
}

/// What only a link carries reaches a contact this side dials without the
/// chat being opened: here A's first message, which lets B send. Once it is
/// there, the link is closed again.
/// リンクでしか運べないものは、こちらから接続する連絡先にも、トークを開かずに届ける。ここでは、
/// B が送れるようになる、A の最初の 1 通。届いたら、リンクは閉じる。
#[tokio::test(flavor = "multi_thread")]
async fn what_is_owed_reaches_a_dialled_contact_unasked() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange_a_leaves(a, &b).await;
    let onion = b
        .engine
        .with_core(|core| core.link_info(alice).unwrap().my_onion.address());
    until("B hosts", || net.is_hosted(&onion)).await;

    // A unlocks, and does nothing else. A は解錠するだけで、他に何もしない。
    let a = Device::reopen(&net, dirs.0.path());
    until("B can send", || b.engine.contacts().unwrap()[0].can_send).await;
    until("the link is closed again", || {
        a.engine.activity(Some(bob)).link == LinkState::Closed
    })
    .await;
}

// How often a contact is dialled unasked before what is owed waits again:
// the engine's quick tries.
// 頼まれずに掛ける回数（エンジンが、こまめに試す回数）。これを超えたら、待たせているものは
// 待ちに戻る。
const UNASKED_TRIES: u64 = 12;

/// A contact that is not there is dialled unasked that often at unlock,
/// not for as long as the app stays open: every try builds circuits.
/// いない相手に、頼まれずに掛けるのは、解錠のときのその回数だけ。アプリを開いている間
/// ずっとではない（試すたびに回線を作るため）。
#[tokio::test(flavor = "multi_thread")]
async fn a_dialled_contact_that_is_away_is_tried_a_few_times() {
    let p = pair();
    settled(&p.a, &p.b, p.bob).await;
    let onion =
        p.a.engine
            .with_core(|core| core.link_info(p.bob).unwrap().peer_onion);

    p.b.engine.stop().await;
    p.a.engine.send_text(p.bob, "for later").unwrap();
    p.a.engine.stop().await;
    let Pair { net, a, _dirs, .. } = p;
    drop(a);
    let before = net.tries(&onion);

    let a = Device::reopen(&net, _dirs.0.path());
    until("B is tried", || net.tries(&onion) - before >= UNASKED_TRIES).await;
    tokio::time::sleep(FAST.dial_retry * 10).await;
    assert_eq!(net.tries(&onion) - before, UNASKED_TRIES);
    drop(a);
}

/// A second mailbox is news as well: the onion for a contact that can be
/// told only over it comes up again at once, not at the next unlock.
/// 2 つ目の預かり役も、知らせるべきこと。その知らせをオニオンでしか受け取れない連絡先の
/// ために、次の解錠を待たず、すぐにオニオンを公開し直す。
#[tokio::test(flavor = "multi_thread")]
async fn a_second_mailbox_brings_the_onion_up_again() {
    let p = pair();
    let onion =
        p.b.engine
            .with_core(|core| core.link_info(p.alice).unwrap().my_onion.address());
    let _first = own_mailbox(&p.net, &p.b).await;
    p.a.engine.open_chat(p.bob).unwrap();
    until("taken down once A is told", || !p.net.is_hosted(&onion)).await;
    p.a.engine.close_chat();

    let _second = own_mailbox(&p.net, &p.b).await;
    until("up again for the news", || p.net.is_hosted(&onion)).await;
}

/// A message for an absent peer is deposited at once, unless the user chose
/// to hide when they send: then it waits for a random delay.
#[tokio::test(flavor = "multi_thread")]
async fn deposit_is_delayed_only_when_the_user_hides_the_timing() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let long_delay = Tuning {
        delay_second: Duration::from_secs(1),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), long_delay);
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;
    b.engine.close_chat();
    a.engine.close_chat();

    a.engine.send_text(bob, "at once").unwrap();
    until("collected by B", || texts(&b, alice) == ["at once"]).await;

    a.engine
        .with_core(|core| core.set_send_timing(SendTiming::Within(3600)))
        .unwrap();
    a.engine.send_text(bob, "later").unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(texts(&b, alice), ["at once"]);
    // The screens can say until when it is held back.
    let Outbound::Held(leaves_at) = a.engine.activity(Some(bob)).outbound else {
        panic!("not held");
    };
    assert!(leaves_at > net.now() && leaves_at <= net.now() + 3600);

    // The user may send it now after all.
    let syncing = a.engine.clone();
    tokio::task::spawn_blocking(move || syncing.sync_now())
        .await
        .unwrap();
    until("released", || texts(&b, alice) == ["at once", "later"]).await;
    assert_eq!(a.engine.activity(Some(bob)).outbound, Outbound::Idle);
}

// Seconds the two readings of a leaving time may differ: the waits between
// them. 出る時刻の 2 回の読みが、ずれてよい秒数。その間に待った分。
const HELD_SLACK: u64 = 10;

async fn held_until(device: &Device, contact: ContactId) -> u64 {
    let held = || match device.engine.activity(Some(contact)).outbound {
        Outbound::Held(leaves_at) => Some(leaves_at),
        _ => None,
    };
    until("held back", || held().is_some()).await;

    held().unwrap()
}

/// The time a delayed message leaves is drawn once and kept with it: a user
/// who opens the app for a moment at a time would otherwise draw a new delay
/// each time, and the message would hardly ever leave. When the time has
/// passed while the app was closed, the message leaves as the app opens.
/// 時間差を置いたメッセージが出る時刻は、1 回だけ引き、メッセージと一緒に保存する。そうしないと、
/// 短く開く使い方では、開くたびに引き直し、ほぼ出ない。閉じている間に時刻を過ぎたら、開いた
/// ときに出す。
#[tokio::test(flavor = "multi_thread")]
async fn a_delayed_message_keeps_its_time_across_restarts() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let real_seconds = Tuning {
        delay_second: Duration::from_secs(1),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), real_seconds);
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);
    let _mailbox = own_mailbox(&net, &b).await;
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || knows_mailbox(&a, bob)).await;
    // Only "later" may wait: the time shown is that of the first in the row.
    // 待つのは「later」だけにする。表示される時刻は、並びの先頭のもの。
    until("nothing else waits", || nothing_queued(&a, bob)).await;
    b.engine.close_chat();
    a.engine.close_chat();

    const WITHIN: u32 = 3600;
    a.engine
        .with_core(|core| core.set_send_timing(SendTiming::Within(WITHIN)))
        .unwrap();
    a.engine.send_text(bob, "later").unwrap();
    let first = held_until(&a, bob).await;

    a.engine.stop().await;
    drop(a);
    let a = Device::reopen_on(&net, dirs.0.path(), real_seconds);
    let second = held_until(&a, bob).await;
    assert!(first.abs_diff(second) <= HELD_SLACK, "{first} {second}");

    a.engine.stop().await;
    drop(a);
    net.advance(WITHIN.into());
    let _a = Device::reopen_on(&net, dirs.0.path(), real_seconds);
    until("left as the app opened", || texts(&b, alice) == ["later"]).await;
}

/// The delay of each message counts from when it was written. Drawn only
/// when the message before it has left, every message of a row would wait
/// up to the user's limit once more.
/// 時間差は、メッセージごとに、書いたときから数える。前のメッセージが出てから引くと、続けて
/// 書いたものが、1 通ごとに、上限まで待ち直すことになる。
#[tokio::test(flavor = "multi_thread")]
async fn a_message_behind_a_held_one_keeps_its_own_time() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let real_seconds = Tuning {
        delay_second: Duration::from_secs(1),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), real_seconds);
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);
    let _mailbox = own_mailbox(&net, &b).await;
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || knows_mailbox(&a, bob)).await;
    until("nothing else waits", || nothing_queued(&a, bob)).await;
    b.engine.close_chat();
    a.engine.close_chat();

    const WITHIN: u32 = 3600;
    a.engine
        .with_core(|core| core.set_send_timing(SendTiming::Within(WITHIN)))
        .unwrap();
    let one = a.engine.send_text(bob, "one").unwrap();
    let two = a.engine.send_text(bob, "two").unwrap();
    // Gone counts too: a delay of no seconds is a draw like any other.
    // 既に出たものも数える。0 秒の時間差も、引いた結果の 1 つ。
    let timed = |id| {
        a.engine
            .with_core(|core| core.leaves_at(id).is_some() || !core.queued(bob).contains(id))
    };
    until("each has its time", || timed(&one) && timed(&two)).await;

    a.engine.stop().await;
    drop(a);
    net.advance(WITHIN.into());
    let _a = Device::reopen_on(&net, dirs.0.path(), real_seconds);
    until("both left as the app opened", || {
        texts(&b, alice) == ["one", "two"]
    })
    .await;
}

/// A mailbox that cannot write its state does not take a deposit: the sender
/// would drop its copy, and the mailbox would drop the blob at its next
/// start.
/// 状態を書けない預かり役は、預け入れを受け付けない。受け付けると、送り手は控えを消し、
/// 預かり役は次の起動で塊を消す。
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_mailbox_that_cannot_save_takes_no_deposit() {
    use std::os::unix::fs::PermissionsExt;

    let p = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || p.net.is_hosted(&daemon.onion())).await;
    let pairing = p.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    until("A knows B's mailbox", || {
        p.a.engine
            .with_core(|core| !core.deposit_targets(p.bob, 0).unwrap().0.is_empty())
    })
    .await;
    p.b.engine.stop().await;
    p.a.engine.close_chat();

    p.a.engine.send_text(p.bob, "first").unwrap();
    until("deposited", || states(&p.a, p.bob) == [MessageState::Sent]).await;

    // The folder takes no new file: the state cannot be written. The folder
    // of the blobs still can.
    // フォルダーに新しいファイルを作れない。状態を書けない。塊のフォルダーには、まだ書ける。
    let set_mode = |mode| {
        let permissions = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(mailbox_dir.path(), permissions).unwrap();
    };
    set_mode(0o500);
    p.a.engine
        .send_text(p.bob, "kept until it is safe")
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let waits = [MessageState::Sent, MessageState::Waiting];
    assert_eq!(states(&p.a, p.bob), waits);

    set_mode(0o700);
    until("deposited", || {
        states(&p.a, p.bob) == [MessageState::Sent, MessageState::Sent]
    })
    .await;
}

/// Every connection to a mailbox costs seconds on Tor, so the deposits of a
/// conversation share one.
#[tokio::test(flavor = "multi_thread")]
async fn deposits_share_one_connection() {
    let p = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || p.net.is_hosted(&daemon.onion())).await;
    let pairing = p.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    until("A knows B's mailbox", || {
        p.a.engine
            .with_core(|core| !core.deposit_targets(p.bob, 0).unwrap().0.is_empty())
    })
    .await;
    p.b.engine.close_chat();
    p.a.engine.close_chat();

    p.a.engine.send_text(p.bob, "one").unwrap();
    until("first collected", || texts(&p.b, p.alice) == ["one"]).await;
    let before = p.net.dials();

    p.a.engine.send_text(p.bob, "two").unwrap();
    until("second collected", || {
        texts(&p.b, p.alice) == ["one", "two"]
    })
    .await;
    p.a.engine.send_text(p.bob, "three").unwrap();
    until("third collected", || {
        texts(&p.b, p.alice) == ["one", "two", "three"]
    })
    .await;
    assert_eq!(p.net.dials(), before);
}

/// A contact added after the mailbox was paired learns the mailbox in the key
/// exchange itself: messages flow both ways without any direct link.
#[tokio::test(flavor = "multi_thread")]
async fn new_contact_can_use_the_mailbox_without_a_link() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    let (bob, alice) = exchange(&a, &b);
    a.engine.send_text(bob, "no link needed").unwrap();
    until("collected by B", || texts(&b, alice) == ["no link needed"]).await;
}

/// A new contact means a new key at the mailbox. The mailbox lets the key in
/// without taking its service down, which would cut everyone off for as long
/// as publishing takes.
#[tokio::test(flavor = "multi_thread")]
async fn mailbox_stays_up_when_a_contact_is_added() {
    let net = MemNet::new();
    let dirs = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());
    let c = Device::create(&net, dirs.2.path());

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    let (bob, alice) = exchange(&a, &b);
    a.engine.send_text(bob, "from a").unwrap();
    until("A's text at B", || texts(&b, alice) == ["from a"]).await;
    let published = net.publication(&daemon.onion());

    let (bob_of_c, carol) = exchange(&c, &b);
    c.engine.send_text(bob_of_c, "from c").unwrap();
    until("C's text at B", || texts(&b, carol) == ["from c"]).await;
    assert_eq!(net.publication(&daemon.onion()), published);
}

/// Registering a contact must not cost the phone a new connection to its
/// mailbox, nor the mailbox a new descriptor: the phone registers the boxes
/// on the connection it holds, and the key it hands out was allowed earlier.
#[tokio::test(flavor = "multi_thread")]
async fn first_deposit_needs_no_reconnect_and_no_new_key() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let long_hold = Tuning {
        mailbox_hold: Duration::from_secs(3600),
        ..FAST
    };
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create_on(&net, dirs.1.path(), long_hold);

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    // Let the spare keys reach the mailbox.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = net.dials();

    let (bob, alice) = exchange(&a, &b);
    let (mailboxes, ..) = a
        .engine
        .with_core(|core| core.deposit_targets(bob, 0))
        .unwrap();
    assert!(
        net.dial(&mailboxes[0].0.onion, mailboxes[0].0.auth_sk)
            .await
            .is_ok(),
        "the key handed over was not allowed yet"
    );

    a.engine.send_text(bob, "first").unwrap();
    until("collected by B", || texts(&b, alice) == ["first"]).await;
    // The check above and A's deposit: two connections, none from B.
    assert_eq!(net.dials(), before + 2);
}

/// A message written while an earlier one is on its way to the mailbox must
/// not wait for the next round of upkeep.
#[tokio::test(flavor = "multi_thread")]
async fn message_written_during_a_deposit_is_not_left_behind() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // The delay holds the first message back while the second is written.
    let slow_deposit = Tuning {
        upkeep: Duration::from_secs(3600),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), slow_deposit);
    let b = Device::create(&net, dirs.1.path());

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    let (bob, alice) = exchange(&a, &b);
    a.engine
        .with_core(|core| core.set_send_timing(SendTiming::Within(400)))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;

    a.engine.send_text(bob, "one").unwrap();
    tokio::time::sleep(Duration::from_millis(1)).await;
    a.engine.send_text(bob, "two").unwrap();
    until("both collected", || texts(&b, alice) == ["one", "two"]).await;
}

/// As on a phone: the receiver locks the app (the engine stops), a message is
/// deposited meanwhile, and the receiver unlocks and collects it.
#[tokio::test(flavor = "multi_thread")]
async fn message_deposited_while_locked_arrives_after_unlock() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange(&a, &b);

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    a.engine.send_text(bob, "while linked").unwrap();
    until("first text at B", || texts(&b, alice) == ["while linked"]).await;
    until("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;

    // B locks: its engine stops. A writes; the message goes to the mailbox.
    b.engine.stop().await;
    drop(b);
    a.engine.send_text(bob, "while locked").unwrap();
    until("deposited", || {
        states(&a, bob).last() == Some(&MessageState::Sent)
    })
    .await;

    let b = Device::reopen(&net, dirs.1.path());
    until("collected after unlock", || {
        texts(&b, alice) == ["while linked", "while locked"]
    })
    .await;
}

/// Locking forgets the keys, not the connections: after the unlock both the
/// receiver and the sender go on with the ones they had, since a new one
/// costs ten seconds or more on Tor.
#[tokio::test(flavor = "multi_thread")]
async fn connections_are_kept_across_a_lock() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    let (bob, alice) = exchange(&a, &b);
    a.engine.send_text(bob, "before").unwrap();
    until("first text at B", || texts(&b, alice) == ["before"]).await;
    let before = net.dials();

    // Both lock. A message waits at the mailbox meanwhile.
    b.engine.stop().await;
    drop(b);
    a.engine.send_text(bob, "while B was locked").unwrap();
    until("deposited", || {
        states(&a, bob).last() == Some(&MessageState::Sent)
    })
    .await;
    a.engine.stop().await;
    drop(a);

    let b = Device::reopen(&net, dirs.1.path());
    until("collected after unlock", || {
        texts(&b, alice) == ["before", "while B was locked"]
    })
    .await;
    let a = Device::reopen(&net, dirs.0.path());
    a.engine.send_text(bob, "after").unwrap();
    until("third text at B", || {
        texts(&b, alice) == ["before", "while B was locked", "after"]
    })
    .await;
    assert_eq!(net.dials(), before);
}

/// The engine records how far the trusted clock got while it runs. Opening
/// the store later with a clock more than three hours behind that record is
/// a rollback, and wipes (spec 7.6).
#[tokio::test(flavor = "multi_thread")]
async fn running_engine_records_the_time() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let device = Device::create(&net, dir.path());
    let four_hours = 4 * 60 * 60;

    net.advance(four_hours);
    tokio::time::sleep(Duration::from_millis(200)).await;
    device.engine.stop().await;
    drop(device);

    let keystore = sc_e2e::Keystore::new();
    let entered = sc_store::enter(&keystore, dir.path(), sc_e2e::PASSCODE, net.now()).unwrap();
    assert_eq!(entered.last_time(), sc_e2e::START + four_hours);
    assert_eq!(
        entered
            .open(&keystore, sc_store::TorTime::at(sc_e2e::START))
            .err(),
        Some(sc_store::Error::Wiped)
    );
}

/// A mailbox that takes a connection and then never answers must not hold up
/// the rest of the upkeep: on the phones a stalled poll also stopped later
/// polls, deposits and erasure until the app was restarted.
#[tokio::test(flavor = "multi_thread")]
async fn silent_mailbox_does_not_stall_upkeep() {
    let p = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    let running = tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || p.net.is_hosted(&daemon.onion())).await;
    let pairing = p.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    p.a.engine.send_text(p.bob, "read me").unwrap();
    until("text at B", || texts(&p.b, p.alice) == ["read me"]).await;
    p.b.engine.mark_read(p.alice).unwrap();

    // The same address now accepts connections and stays silent.
    running.abort();
    let _ = running.await;
    let secret = std::fs::read(mailbox_dir.path().join("onion.key")).unwrap();
    let key = OnionKey::from_bytes(secret.try_into().unwrap()).unwrap();
    let mut silent = p.net.host("silent", &key, &[]).unwrap();
    let held = tokio::spawn(async move {
        let mut streams = Vec::new();
        while let Ok(stream) = MemNet::accept(&mut silent).await {
            streams.push(stream);
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;

    p.net.advance(READ_TTL_SECS + 1);
    until("erased at B despite the silent mailbox", || {
        texts(&p.b, p.alice).is_empty()
    })
    .await;
    held.abort();
}

/// Pairing must leave the mailbox ready for deposits. A phone that is closed
/// right after pairing never gets to its first poll, and until then every
/// deposit was refused.
#[tokio::test(flavor = "multi_thread")]
async fn pairing_registers_boxes_and_deposit_keys() {
    let p = pair();
    let key = OnionKey::generate();
    let auth = AuthKey::generate();
    let pair_auth = PairAuth {
        secret: auth.to_bytes(),
        public: auth.public(),
    };
    let mut mailbox = Mailbox::new();
    let qr = mailbox
        .begin_pairing(&key.address(), &pair_auth, p.net.now())
        .unwrap()
        .to_text();

    // This mailbox serves the pairing connection and nothing after it.
    let mut host = p.net.host("mailbox", &key, &[]).unwrap();
    let net = p.net.clone();
    let served = tokio::spawn(async move {
        let mut stream = MemNet::accept(&mut host).await.unwrap();
        while let Ok(request) = read_packet(&mut stream).await {
            let reply = mailbox.handle(net.now(), &request);
            if write_packet(&mut stream, &reply).await.is_err() {
                break;
            }
        }
        mailbox
    });
    let pairing = p.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    // A box number depends on the mailbox, which A has not heard of yet:
    // B names the boxes it registered for A.
    let now = p.net.now();
    let boxes =
        p.b.engine
            .with_core(|core| core.registration(0, now).unwrap().boxes);
    // B keeps the connection, even across a lock, until it is told to close.
    p.b.engine.stop().await;
    drop(p.b);
    p.net.lines().clear();
    let mut mailbox = served.await.unwrap();

    let id = *boxes.first().unwrap();
    let blob = vec![0; sc_proto::BLOCK_LEN];
    let put = Request::open(Op::Put { id, blob }).to_bytes();
    assert_eq!(
        Reply::from_bytes(&mailbox.handle(now, &put)).unwrap(),
        Reply::Done
    );
    // The owner's key, A's deposit key and three spares for later contacts.
    assert_eq!(mailbox.allowed_keys(now).len(), 5);
}

/// The owner registers a box for every day it may stay away (spec 6.3), so a
/// message written three days after its last visit is still taken in.
#[tokio::test(flavor = "multi_thread")]
async fn deposit_is_accepted_days_after_the_owner_left() {
    let p = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(p.net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || p.net.is_hosted(&daemon.onion())).await;
    let pairing = p.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    until("A knows B's mailbox", || {
        p.a.engine
            .with_core(|core| !core.deposit_targets(p.bob, 0).unwrap().0.is_empty())
    })
    .await;

    p.b.engine.stop().await;
    p.a.engine.close_chat();
    p.net.advance(3 * 86_400);
    p.a.engine.send_text(p.bob, "three days later").unwrap();
    until("deposited", || states(&p.a, p.bob) == [MessageState::Sent]).await;
}

/// A block written to a link may never reach the peer's app: the connection
/// can break right after. Until the peer confirms the message it must stay
/// queued, and go out again.
#[tokio::test(flavor = "multi_thread")]
async fn message_lost_on_the_link_is_sent_again() {
    let p = pair();
    settled(&p.a, &p.b, p.bob).await;
    // A stand-in for B takes the link, reads the message and drops it.
    let info =
        p.b.engine
            .with_core(|core| core.link_info(p.alice))
            .unwrap();
    p.b.engine.stop().await;
    let mut host = p
        .net
        .host("stand-in", &info.my_onion, &[info.peer_auth_pk])
        .unwrap();
    p.a.engine.open_chat(p.bob).unwrap();
    let stream = MemNet::accept(&mut host).await.unwrap();
    let (tx, mut rx) = link::accept(stream, &info.crs).await.unwrap();

    // The key exchange left control messages queued ahead of the text.
    let ahead = p.a.engine.with_core(|core| core.queued(p.bob).len());
    p.a.engine.send_text(p.bob, "do not lose me").unwrap();
    for _ in 0..=ahead {
        while rx.recv().await.unwrap().0 != FrameKind::MessageEnd {}
    }
    drop((tx, rx, host));
    assert_eq!(states(&p.a, p.bob), [MessageState::Waiting]);

    let b = Device::reopen(&p.net, p._dirs.1.path());
    until("text at B", || texts(&b, p.alice) == ["do not lose me"]).await;
    until("delivered at A", || {
        states(&p.a, p.bob) == [MessageState::Delivered]
    })
    .await;
}

/// A deposit that broke off half way is repeated from the start, so the box
/// holds the first part twice. The receiver must still put the text together.
#[tokio::test(flavor = "multi_thread")]
async fn broken_deposit_of_a_long_text_is_repaired() {
    let Pair {
        net,
        a,
        b,
        bob,
        alice,
        _dirs: dirs,
    } = pair();
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    let running = tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || {
        a.engine
            .with_core(|core| !core.deposit_targets(bob, 0).unwrap().0.is_empty())
    })
    .await;
    b.engine.stop().await;
    drop(b);
    a.engine.close_chat();

    // A stand-in takes the mailbox's address, stores the first blob as the
    // mailbox would, and hangs up.
    running.abort();
    let _ = running.await;
    // A mailbox that stops cuts its connections; here they would live on.
    net.lines().clear();
    let secret = std::fs::read(mailbox_dir.path().join("onion.key")).unwrap();
    let key = OnionKey::from_bytes(secret.try_into().unwrap()).unwrap();
    let mut front = net.host("front", &key, &[]).unwrap();
    let long = "長い文章。".repeat(400);
    a.engine.send_text(bob, &long).unwrap();
    let mut stream = MemNet::accept(&mut front).await.unwrap();
    let first = read_packet(&mut stream).await.unwrap();
    let reply = Daemon::open(net.clone(), mailbox_dir.path())
        .unwrap()
        .apply(&first);
    assert_eq!(Reply::from_bytes(&reply).unwrap(), Reply::Done);
    write_packet(&mut stream, &reply).await.unwrap();
    drop((stream, front));

    // The real mailbox comes back; A deposits the whole text again.
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    tokio::spawn(async move { daemon.run().await });
    until("deposited", || states(&a, bob) == [MessageState::Sent]).await;

    let b = Device::reopen(&net, dirs.1.path());
    until("collected by B", || texts(&b, alice) == [long.clone()]).await;
}

/// The onion for a contact comes back after a restart with the
/// introduction-point keys it had: descriptors published before the restart
/// point at them, so the contact can connect without waiting for a new one.
#[tokio::test(flavor = "multi_thread")]
async fn onion_keeps_its_keys_across_a_restart() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange_a_leaves(a, &b).await;

    // B hosts; A is not there, so only the timer can store the keys.
    b.engine.open_chat(alice).unwrap();
    until("keys made", || !net.held_keys().is_empty()).await;
    let made = net.held_keys();
    tokio::time::sleep(FAST.keys_settle * 4).await;
    b.engine.stop().await;
    drop(b);
    net.forget_keys();

    let b = Device::reopen(&net, dirs.1.path());
    let a = Device::reopen(&net, dirs.0.path());
    b.engine.open_chat(alice).unwrap();
    a.engine.open_chat(bob).unwrap();
    until("linked again", || a.events.saw(Event::LinkUp(bob))).await;

    assert!(net.held_keys() == made);
}

/// The screens can say what a wait is for: a message for a contact without a
/// mailbox waits for the direct link, and the link itself is being made.
#[tokio::test(flavor = "multi_thread")]
async fn activity_tells_what_a_message_waits_for() {
    let p = pair();
    assert_eq!(p.a.engine.activity(None).inbox, Inbox::NoMailbox);
    settled(&p.a, &p.b, p.bob).await;
    until("B waits for A", || {
        p.b.engine.activity(Some(p.alice)).link == LinkState::Waiting
    })
    .await;

    p.b.engine.stop().await;
    p.a.engine.send_text(p.bob, "held back").unwrap();
    assert_eq!(
        p.a.engine.activity(Some(p.bob)).outbound,
        Outbound::NeedsLink
    );
    p.a.engine.open_chat(p.bob).unwrap();
    until("A dials", || {
        p.a.engine.activity(Some(p.bob)).link == LinkState::Dialing
    })
    .await;

    let b = Device::reopen(&p.net, p._dirs.1.path());
    until("linked", || {
        p.a.engine.activity(Some(p.bob)).link == LinkState::Up
    })
    .await;
    until("text at B", || texts(&b, p.alice) == ["held back"]).await;
    until("nothing waits", || {
        p.a.engine.activity(Some(p.bob)).outbound == Outbound::Idle
    })
    .await;

    p.a.engine.close_chat();
    until("hung up", || {
        p.a.engine.activity(Some(p.bob)).link == LinkState::Closed
    })
    .await;
    assert!(p.a.events.saw(Event::Activity));
}

/// A line still on this device is told whichever chat is asked about, and
/// no longer once it left: the user closes the app at the list.
/// 文面がまだこの端末にあることは、どのトークを尋ねても分かる。出たら、消える。利用者は、
/// 一覧でアプリを閉じる。
#[tokio::test(flavor = "multi_thread")]
async fn activity_tells_that_a_line_is_still_here() {
    let p = pair();
    settled(&p.a, &p.b, p.bob).await;
    assert!(!p.a.engine.activity(None).unsent);

    p.b.engine.stop().await;
    p.a.engine.send_text(p.bob, "still here").unwrap();
    assert!(p.a.engine.activity(None).unsent);
    assert!(p.a.engine.activity(Some(p.bob)).unsent);

    let b = Device::reopen(&p.net, p._dirs.1.path());
    p.a.engine.open_chat(p.bob).unwrap();
    until("text at B", || texts(&b, p.alice) == ["still here"]).await;
    until("the line left", || !p.a.engine.activity(None).unsent).await;
}

/// With a mailbox a line is here only until the deposit, the delay the user
/// chose included: the contact need not have collected it.
/// 預かり役があれば、文面がこの端末にあるのは、預けるまで（利用者が選んだ時間差の間も含む）。
/// 相手が受け取っている必要はない。
#[tokio::test(flavor = "multi_thread")]
async fn a_line_at_the_mailbox_is_not_here_any_more() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let long_delay = Tuning {
        delay_second: Duration::from_secs(1),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), long_delay);
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);
    let _mailbox = own_mailbox(&net, &b).await;
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || knows_mailbox(&a, bob)).await;
    // B is away: nobody collects. B は不在。受け取る者はいない。
    b.engine.stop().await;
    a.engine.close_chat();

    a.engine
        .with_core(|core| core.set_send_timing(SendTiming::Within(3600)))
        .unwrap();
    a.engine.send_text(bob, "later").unwrap();
    assert!(a.engine.activity(None).unsent);

    // The user sends it now after all. 利用者が、今すぐ送ることにした。
    let syncing = a.engine.clone();
    tokio::task::spawn_blocking(move || syncing.sync_now())
        .await
        .unwrap();
    until("deposited", || states(&a, bob) == [MessageState::Sent]).await;
    assert!(!a.engine.activity(None).unsent);
}

/// After an unlock the user is told when everything that waited at the
/// mailbox has been fetched.
#[tokio::test(flavor = "multi_thread")]
async fn activity_tells_when_the_mailbox_is_emptied() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    let (bob, alice) = exchange(&a, &b);
    // B was watching before the exchange too: give it time to tell the
    // mailbox about the new contact's box.
    tokio::time::sleep(FAST.mailbox_hold).await;
    until("watching", || {
        b.engine.activity(None).inbox == Inbox::Watching
    })
    .await;

    b.engine.stop().await;
    drop(b);
    a.engine.send_text(bob, "while B was away").unwrap();
    until("deposited", || {
        states(&a, bob).last() == Some(&MessageState::Sent)
    })
    .await;

    let b = Device::reopen(&net, dirs.1.path());
    until("watching again", || {
        b.engine.activity(None).inbox == Inbox::Watching
    })
    .await;
    // "Watching" is said only after the fetch, so the text is there already.
    assert_eq!(texts(&b, alice), ["while B was away"]);
}

/// On a direct link a text leaves at once, not at the next slot of the even
/// pace; only a user who hides when they send keeps to the slots.
#[tokio::test(flavor = "multi_thread")]
async fn link_sends_at_once_unless_the_timing_is_hidden() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // A slot comes 1.5 s to 4.5 s after the last block: far from the waits
    // below, so a busy machine does not change what they show.
    // 順番が来るのは、前の塊の 1.5〜4.5 秒後。下の待ち時間から離してあり、機械が混んでいても
    // 結果が変わらない。
    let slow_pace = Tuning {
        block_interval: Duration::from_secs(3),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), slow_pace);
    let b = Device::create_on(&net, dirs.1.path(), slow_pace);
    let (bob, alice) = exchange(&a, &b);
    a.engine.open_chat(bob).unwrap();
    until("linked", || a.events.saw(Event::LinkUp(bob))).await;

    a.engine.send_text(bob, "now").unwrap();
    let at_once = Duration::from_secs(1);
    assert!(arrives(&b, alice, 1, at_once).await, "waited for its slot");

    a.engine
        .with_core(|core| core.set_send_timing(SendTiming::Within(120)))
        .unwrap();
    a.engine.send_text(bob, "in its slot").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(texts(&b, alice), ["now"]);
    assert!(arrives(&b, alice, 2, Duration::from_secs(10)).await);
}

/// True once `device` shows `count` texts of `contact`, within `limit`.
/// `limit` のうちに、`device` に `contact` の文が `count` 件表示されれば真。
async fn arrives(device: &Device, contact: ContactId, count: usize, limit: Duration) -> bool {
    let waiting = async {
        while texts(device, contact).len() < count {
            tokio::time::sleep(WAIT_STEP).await;
        }
    };

    tokio::time::timeout(limit, waiting).await.is_ok()
}

/// A user with a mailbox receives through it, so the onion for a contact is
/// published only while that chat is open, or while the contact is owed
/// something no mailbox can take: publishing all of them at every unlock
/// costs hundreds of circuits.
#[tokio::test(flavor = "multi_thread")]
async fn with_a_mailbox_the_onion_is_up_only_for_the_open_chat() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange(&a, &b);
    let onion = b
        .engine
        .with_core(|core| core.link_info(alice).unwrap().my_onion.address());
    until("hosted without a mailbox", || net.is_hosted(&onion)).await;

    let mailbox_dir = tempfile::tempdir().unwrap();
    let daemon = Arc::new(
        Daemon::open(net.clone(), mailbox_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    // A does not know of the mailbox yet: it can be told only over this onion.
    // A は、まだ預かり役を知らない。知らせを届けられるのは、このオニオンだけ。
    tokio::time::sleep(FAST.host_stagger * 20).await;
    assert!(net.is_hosted(&onion));
    a.engine.open_chat(bob).unwrap();
    until("taken down once A is told", || !net.is_hosted(&onion)).await;
    a.engine.close_chat();

    b.engine.open_chat(alice).unwrap();
    until("hosted for the chat", || net.is_hosted(&onion)).await;
    b.engine.close_chat();
    until("taken down with the chat", || !net.is_hosted(&onion)).await;

    b.engine.stop().await;
    drop(b);
    let b = Device::reopen(&net, dirs.1.path());
    tokio::time::sleep(FAST.host_stagger * 20).await;
    assert!(!net.is_hosted(&onion));
    drop(b);
}

/// The descriptor a connection was made with is stored, and handed back
/// after a restart: the next connection does not fetch it again. It goes
/// away with the contact.
#[tokio::test(flavor = "multi_thread")]
async fn descriptor_is_reused_after_a_restart() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange(&a, &b);
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("linked", || a.events.saw(Event::LinkUp(bob))).await;
    let fetched = net.fetches();
    assert_eq!(fetched, 1);
    a.engine.stop().await;
    b.engine.stop().await;
    drop((a, b));
    net.forget_descriptors();

    let (a, b) = (
        Device::reopen(&net, dirs.0.path()),
        Device::reopen(&net, dirs.1.path()),
    );
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("linked again", || a.events.saw(Event::LinkUp(bob))).await;
    assert_eq!(net.fetches(), fetched);

    let onion = a
        .engine
        .with_core(|core| core.link_info(bob).unwrap().peer_onion);
    assert!(a.engine.with_core(|core| core.descriptor(&onion)).is_some());
    a.engine.delete_contact(bob).unwrap();
    assert!(a.engine.with_core(|core| core.descriptor(&onion)).is_none());
}

/// A link whose far end went away without a word is given up, and made
/// again when the peer is back. Tor does not always pass on that the other
/// end is gone (seen on devices: the caller showed the link for 16 minutes
/// after the peer's app was killed).
#[tokio::test(flavor = "multi_thread")]
async fn silent_link_is_given_up_and_made_again() {
    let net = MemNet::new();
    net.relay_connections();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange(&a, &b);
    settled(&a, &b, bob).await;
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("linked", || a.events.saw(Event::LinkUp(bob))).await;

    net.cut_silently();
    b.engine.stop().await;
    drop(b);
    until("A gives the link up", || a.events.saw(Event::LinkDown(bob))).await;

    let b = Device::reopen(&net, dirs.1.path());
    b.engine.open_chat(alice).unwrap();
    a.engine.send_text(bob, "still there?").unwrap();
    until("text over the new link", || {
        texts(&b, alice) == ["still there?"]
    })
    .await;
}

/// The same while pictures are on their way: the writes fill the stream and
/// stop, and the link must still be given up.
/// 画像を送っている途中でも同じ。書き込みがストリームを埋めて止まっても、リンクをあきらめる。
#[tokio::test(flavor = "multi_thread")]
async fn silent_link_is_given_up_mid_picture() {
    const PICTURES: usize = 3;
    let net = MemNet::new();
    net.relay_connections();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (a, b) = (
        Device::create(&net, dirs.0.path()),
        Device::create(&net, dirs.1.path()),
    );
    let (bob, alice) = exchange(&a, &b);
    settled(&a, &b, bob).await;
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("linked", || a.events.saw(Event::LinkUp(bob))).await;

    net.cut_silently();
    b.engine.stop().await;
    drop(b);
    let picture = vec![7; sc_proto::MediaKind::Image.data_max()];
    for _ in 0..PICTURES {
        a.engine.send_image(bob, &picture).unwrap();
    }

    until("A gives the link up", || a.events.saw(Event::LinkDown(bob))).await;
}

/// A connection that broke off does not make the waiting side pause: it
/// answers no introduction while it pauses, and the caller's wait runs out.
/// 途中で切れた接続の後、待つ側は休まない。休んでいる間は紹介に応じられず、掛ける側の待ちが
/// 切れてしまう。
#[tokio::test(flavor = "multi_thread")]
async fn broken_connection_does_not_pause_the_host() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let slow_to_retry = Tuning {
        dial_retry: Duration::from_secs(60),
        ..FAST
    };
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create_on(&net, dirs.1.path(), slow_to_retry);
    let (bob, _alice) = exchange(&a, &b);
    let info = a.engine.with_core(|core| core.link_info(bob)).unwrap();
    until("B hosts", || net.is_hosted(&info.peer_onion)).await;
    settled(&a, &b, bob).await;

    let broken = net
        .dial(&info.peer_onion, Some(info.my_auth.to_bytes()))
        .await
        .unwrap();
    drop(broken);

    a.engine.open_chat(bob).unwrap();
    until("linked", || a.events.saw(Event::LinkUp(bob))).await;
}

/// A connection that says nothing does not keep the waiting side busy for
/// good: it is dropped, and the contact's real connection is taken next.
/// Such connections are left behind by attempts the caller gave up.
#[tokio::test(flavor = "multi_thread")]
async fn silent_connection_does_not_block_the_host() {
    let p = pair();
    let info = p.a.engine.with_core(|core| core.link_info(p.bob)).unwrap();
    until("B hosts", || p.net.is_hosted(&info.peer_onion)).await;
    settled(&p.a, &p.b, p.bob).await;
    let silent = p
        .net
        .dial(&info.peer_onion, Some(info.my_auth.to_bytes()))
        .await
        .unwrap();

    p.a.engine.open_chat(p.bob).unwrap();
    until("linked", || p.a.events.saw(Event::LinkUp(p.bob))).await;
    drop(silent);
}

/// A full store takes half of a message at most; the message is not lost
/// when it comes again.
/// 保存が一杯だと、メッセージを途中までしか保存できない。もう一度届いたときに、失われていない。
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_could_not_be_stored_is_taken_again() {
    let p = pair();
    p.a.engine.stop().await;
    p.b.engine.stop().await;
    let now = p.net.now();
    let long = "x".repeat(6000);
    let sent = p.a.engine.with_core(|core| {
        let id = core.send_text(p.bob, &long, now).unwrap();
        core.outgoing(p.bob, &id).unwrap().ciphertext
    });

    let full = |room| p.b.engine.with_core(|core| core.store_mut().set_room(room));
    full(Room::Full).unwrap();
    let refused =
        p.b.engine
            .with_core(|core| core.receive(p.alice, &sent, now));
    assert!(refused.is_err());
    full(Room::Free).unwrap();

    let taken =
        p.b.engine
            .with_core(|core| core.receive(p.alice, &sent, now));
    assert!(taken.unwrap().any());
    assert_eq!(texts(&p.b, p.alice), [long]);
}

/// A mailbox of its own for `device`, paired; the task runs it.
/// `device` 専用の、組み合わせ済みの預かり役。タスクが動かしている。
async fn own_mailbox(net: &MemNet, device: &Device) -> (String, tokio::task::JoinHandle<()>) {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::open(net.clone(), dir.path()).unwrap();
    let daemon = Arc::new(daemon.with_grace(Duration::ZERO));
    let qr = daemon.begin_pairing().unwrap().to_text();
    let onion = daemon.onion();
    let runner = daemon.clone();
    let running = tokio::spawn(async move {
        let _dir = dir;
        let _ = runner.run().await;
    });
    until("mailbox hosted", || net.is_hosted(&onion)).await;
    let pairing = device.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    (onion, running)
}

/// Two contacts made at the same time must not share a deposit key: deleting
/// one revokes the key, and the other could not deposit until it learns a
/// new one.
/// 同時に作った 2 人の連絡先が、同じ預け入れ用の鍵を持ってはならない。1 人を消すと鍵を
/// 取り消すので、もう 1 人は、新しい鍵を知るまで預けられない。
#[tokio::test(flavor = "multi_thread")]
async fn contacts_made_together_get_deposit_keys_of_their_own() {
    let net = MemNet::new();
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let [x, host, p, q] = [0, 1, 2, 3].map(|at| Device::create(&net, dirs[at].path()));
    let (x_host, host_x) = exchange(&x, &host);
    let (p_host, host_p) = exchange(&p, &host);
    let (q_host, host_q) = exchange(&q, &host);
    // Spare keys exist only with a mailbox. 予備の鍵は、預かり役があるときだけ作る。
    let _mailbox = own_mailbox(&net, &x).await;
    for (device, contact) in [(&x, x_host), (&p, p_host), (&q, q_host)] {
        device.engine.open_chat(contact).unwrap();
    }

    host.engine.introduce(host_x, host_p, "").unwrap();
    host.engine.introduce(host_x, host_q, "").unwrap();
    until("X is asked twice", || x.engine.intro_offers().len() == 2).await;
    for offer in x.engine.intro_offers() {
        x.engine.intro_accept(&offer.id, "new").unwrap();
    }
    for device in [&p, &q] {
        until("asked", || device.engine.intro_offers().len() == 1).await;
        let offer = device.engine.intro_offers().remove(0);
        device.engine.intro_accept(&offer.id, "x").unwrap();
    }
    until("X has both", || x.engine.contacts().unwrap().len() == 3).await;

    let made: Vec<ContactId> = x.engine.contacts().unwrap().iter().map(|c| c.id).collect();
    let keys: BTreeSet<[u8; 32]> = made
        .into_iter()
        .filter(|id| *id != x_host)
        .map(|id| {
            x.engine
                .with_core(|core| core.deposit_key(id).unwrap().public())
        })
        .collect();
    assert_eq!(keys.len(), 2);
}

/// The owner sees that the own mailbox cannot be reached, and that it is
/// back (spec 6.1).
/// 持ち主に、自分の預かり役に届かないことと、戻ったことが見える。
#[tokio::test(flavor = "multi_thread")]
async fn the_owner_sees_the_own_mailbox_down_and_back() {
    let p = pair();
    let dir = tempfile::tempdir().unwrap();
    let open = || {
        let daemon = Daemon::open(p.net.clone(), dir.path()).unwrap();

        Arc::new(daemon.with_grace(Duration::ZERO))
    };
    // A runtime of its own: stopping it ends the mailbox's connections too,
    // as the end of its process does.
    // 専用のランタイムで動かす。止めると、プロセスの終了と同じく、預かり役の接続も切れる。
    let run = |daemon: Arc<Daemon<MemNet>>| {
        let process = tokio::runtime::Runtime::new().unwrap();
        process.spawn(async move { daemon.run().await });

        process
    };
    let inbox = || p.b.engine.activity(None).inbox;

    let daemon = open();
    let onion = daemon.onion();
    let qr = daemon.begin_pairing().unwrap().to_text();
    let process = run(daemon);
    until("mailbox hosted", || p.net.is_hosted(&onion)).await;
    let pairing = p.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    until("watching", || inbox() == Inbox::Watching).await;

    process.shutdown_background();
    until("down is shown", || inbox() == Inbox::Down).await;
    // It stays shown between the tries. 試行の合間も、出たままになる。
    for _ in 0..20 {
        assert_eq!(inbox(), Inbox::Down);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let process = run(open());
    until("watching again", || inbox() == Inbox::Watching).await;
    process.shutdown_background();
}

/// A tells when it knows a mailbox of `contact`. A が `contact` の預かり役を知ったら真。
fn knows_mailbox(a: &Device, contact: ContactId) -> bool {
    a.engine
        .with_core(|core| !core.deposit_targets(contact, 0).unwrap().0.is_empty())
}

/// True when nothing waits to leave `device` for `contact`: the empty first
/// message of a new contact is confirmed too.
/// `device` に、`contact` 宛ての送出待ちがなければ真。新しい連絡先への、空の最初の 1 通も、
/// 確認が済んでいる。
fn nothing_queued(device: &Device, contact: ContactId) -> bool {
    device
        .engine
        .with_core(|core| core.queued(contact).is_empty())
}

/// B has two mailboxes and one was down when A wrote. The message counts as
/// sent once the other has it, and the one that was down gets its copy when
/// it is back: B may come to rely on that one alone.
/// B の預かり役は 2 つあり、A が書いたとき、片方が止まっていた。もう片方に入った時点で
/// 「送出済」とし、止まっていたほうには、戻ったときに写しを預ける。B は、そちらだけに頼る
/// ことになるかもしれない。
#[tokio::test(flavor = "multi_thread")]
async fn a_mailbox_that_was_down_gets_its_copy_later() {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);

    let first_dir = tempfile::tempdir().unwrap();
    let open = || {
        let daemon = Daemon::open(net.clone(), first_dir.path()).unwrap();

        Arc::new(daemon.with_grace(Duration::ZERO))
    };
    let run = |daemon: Arc<Daemon<MemNet>>| {
        let process = tokio::runtime::Runtime::new().unwrap();
        process.spawn(async move { daemon.run().await });

        process
    };
    let daemon = open();
    let first = daemon.onion();
    let qr = daemon.begin_pairing().unwrap().to_text();
    let process = run(daemon);
    until("mailbox hosted", || net.is_hosted(&first)).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    let (_, second) = own_mailbox(&net, &b).await;

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows both mailboxes", || {
        a.engine
            .with_core(|core| core.deposit_targets(bob, 0).unwrap().0.len() == 2)
    })
    .await;
    a.engine.close_chat();
    b.engine.stop().await;
    drop(b);

    process.shutdown_background();
    until("the first is gone", || !net.is_hosted(&first)).await;
    a.engine.send_text(bob, "for both").unwrap();
    until("sent", || states(&a, bob) == [MessageState::Sent]).await;

    let process = run(open());
    until("the first is back", || net.is_hosted(&first)).await;
    second.abort();
    let _ = second.await;
    let b = Device::reopen(&net, dirs.1.path());
    until("B finds it at the first", || {
        texts(&b, alice) == ["for both"]
    })
    .await;
    process.shutdown_background();
}

/// B with a mailbox of its own that A knows; A's engine is stopped, so the
/// test alone decides what lies at the mailbox.
/// 自分用の預かり役を持つ B と、それを知っている A。A の窓口は止めてあるので、預かり役に
/// 何があるかは、試験だけが決める。
struct Watched {
    p: Pair,
    daemon: Arc<Daemon<MemNet>>,
}

async fn watched(tuning: Tuning) -> Watched {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create_on(&net, dirs.1.path(), tuning);
    let (bob, alice) = exchange(&a, &b);

    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::open(net.clone(), dir.path()).unwrap();
    let daemon = Arc::new(daemon.with_grace(Duration::ZERO));
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    tokio::spawn(async move {
        let _dir = dir;
        let _ = runner.run().await;
    });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();

    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    until("A knows B's mailbox", || knows_mailbox(&a, bob)).await;
    until("A's first is at B", || {
        b.engine.contacts().unwrap()[0].can_send
    })
    .await;
    a.engine.stop().await;
    // Opened again, B numbers its requests from the clock: `asked` can
    // count them.
    // 開き直した B は、要求の番号を時計から始める。`asked` で数えられる。
    b.engine.stop().await;
    drop(b);
    let b = Device::reopen_on(&net, dirs.1.path(), tuning);
    until("B watches", || {
        b.engine.activity(None).inbox == Inbox::Watching
    })
    .await;
    let p = Pair {
        net,
        a,
        b,
        bob,
        alice,
        _dirs: dirs,
    };

    Watched { p, daemon }
}

impl Watched {
    /// A long text of A's, cut into the blobs a deposit would leave.
    /// A の長い文を、預け入れで置く塊に分けたもの。
    fn long_message(&self, text: &str) -> (sc_mailbox::BoxId, Vec<Vec<u8>>) {
        let now = self.p.net.now();
        self.p.a.engine.with_core(|core| {
            let id = core.send_text(self.p.bob, text, now).unwrap();
            let sent = core.outgoing(self.p.bob, &id).unwrap().ciphertext;
            let (targets, crs, direction) = core.deposit_targets(self.p.bob, now).unwrap();

            (
                targets[0].1,
                sc_mailbox::seal_message(&crs, direction, &sent).unwrap(),
            )
        })
    }

    fn put(&self, id: sc_mailbox::BoxId, blob: &[u8]) {
        let blob = blob.to_vec();
        let put = Request::open(Op::Put { id, blob }).to_bytes();
        let reply = Reply::from_bytes(&self.daemon.apply(&put)).unwrap();
        assert_eq!(reply, Reply::Done);
    }

    /// Requests B has signed for its mailbox so far. B が、預かり役宛てに署名した要求の数。
    fn asked(&self) -> u64 {
        let now = self.p.net.now();
        let owner = self
            .p
            .b
            .engine
            .with_core(|core| core.mailbox_owner(0, now).unwrap().2);

        owner.counter()
    }
}

// What B may ask its mailbox in `LEFT_ALONE` while a part lies there: a few
// looks. Without a pause it asked hundreds of times.
// 部分が残っている間に、B が `LEFT_ALONE` の間に預かり役に尋ねてよい回数。数回の確認分。
// 待ちがないと、数百回尋ねていた。
const LEFT_ALONE: Duration = Duration::from_millis(1500);
const ASKED_MAX: u64 = 40;

/// One part of a long message lies in B's box and the rest has not come; a
/// blob that does not open lies beside it. B must not fetch them again and
/// again without a pause, and takes the message once the rest is there.
/// 長い文の一部だけが B の箱にあり、残りはまだ届いていない。開けない塊も、横にある。B は、
/// 待ちなしで取り直し続けてはならない。残りが届いたら、メッセージを受け取る。
#[tokio::test(flavor = "multi_thread")]
async fn a_part_left_at_the_mailbox_is_not_fetched_in_a_loop() {
    let w = watched(FAST).await;
    let long = "x".repeat(sc_engine::TEXT_MAX_BYTES);
    let (id, blobs) = w.long_message(&long);
    assert!(blobs.len() > 1);

    w.put(id, &blobs[0]);
    w.put(id, &vec![0; sc_proto::BLOCK_LEN]);
    // What does not open is deleted: nobody can ever read it.
    // 開けない塊は消す。誰にも読めない。
    until("the unreadable blob is gone", || w.daemon.kept() == 1).await;

    let before = w.asked();
    tokio::time::sleep(LEFT_ALONE).await;
    let asked = w.asked() - before;
    assert!(asked < ASKED_MAX, "asked {asked} times");

    for blob in &blobs[1..] {
        w.put(id, blob);
    }
    until("B has the message", || {
        texts(&w.p.b, w.p.alice) == [long.clone()]
    })
    .await;
    until("nothing is left", || w.daemon.kept() == 0).await;
}

/// A part whose rest never comes is deleted in the end: the sender deposits
/// a whole message again, never the missing parts alone.
/// 残りが届かない部分は、最後には消す。送り手が預け直すのは、メッセージの全体で、足りない
/// 部分だけではない。
#[tokio::test(flavor = "multi_thread")]
async fn a_part_whose_rest_never_comes_is_deleted() {
    let short_hold = Tuning {
        mailbox_hold: Duration::from_millis(50),
        ..FAST
    };
    let w = watched(short_hold).await;
    let (id, blobs) = w.long_message(&"x".repeat(sc_engine::TEXT_MAX_BYTES));

    w.put(id, &blobs[0]);
    assert_eq!(w.daemon.kept(), 1);

    until("the part is gone", || w.daemon.kept() == 0).await;
}

// On Tor a try at a mailbox that is gone takes a minute to fail. "Soon"
// leaves room for a busy machine, where a mailbox that works took 1.3 s to
// answer, and stays far from the wait at the dead one.
// Tor では、なくなった預かり役への試行は、失敗するまでに 1 分かかる。「すぐ」には、混んだ機械の
// 分の余裕を取る（動いている預かり役の応答に 1.3 秒かかった）。不通の待ちからは離す。
const DEAD_DIAL: Duration = Duration::from_secs(6);
const SOON: Duration = Duration::from_secs(3);

/// B's mailbox is gone. A's messages for B must not hold up the one for C,
/// whose mailbox works.
/// B の預かり役がなくなった。A から B 宛てのメッセージが、預かり役の動いている C 宛ての
/// ものを待たせてはならない。
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_mailbox_holds_up_nobody_else() {
    let net = MemNet::new();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let [a, b, c] = [0, 1, 2].map(|at| Device::create(&net, dirs[at].path()));
    let (bob, alice_at_b) = exchange(&a, &b);
    let (carol, alice_at_c) = exchange(&a, &c);
    let (dead, running) = own_mailbox(&net, &b).await;
    let _works = own_mailbox(&net, &c).await;

    b.engine.open_chat(alice_at_b).unwrap();
    c.engine.open_chat(alice_at_c).unwrap();
    for contact in [bob, carol] {
        a.engine.open_chat(contact).unwrap();
        until("A knows the mailbox", || knows_mailbox(&a, contact)).await;
    }
    a.engine.close_chat();
    b.engine.stop().await;
    c.engine.stop().await;
    running.abort();
    let _ = running.await;
    net.stall(&dead, DEAD_DIAL);

    for text in ["one", "two", "three"] {
        a.engine.send_text(bob, text).unwrap();
    }
    until("B's mailbox tried", || net.tries(&dead) > 0).await;
    a.engine
        .send_text(carol, "for the one who is there")
        .unwrap();

    let wrote = std::time::Instant::now();
    until("deposited for C", || {
        states(&a, carol) == [MessageState::Sent]
    })
    .await;
    assert!(wrote.elapsed() < SOON, "took {:?}", wrote.elapsed());
}

// Each try at a dead mailbox is a set of circuits on Tor, and a minute.
// なくなった預かり役への試行は、Tor では、そのたびに回線を作り、1 分かかる。
const QUICK_FAIL: Duration = Duration::from_millis(30);
const WATCHED: Duration = Duration::from_millis(1500);
const TRIES_MAX: u64 = 8;

/// A dead mailbox is tried once for all that waits, and less and less often.
/// なくなった預かり役は、待っているもの全部のために 1 回だけ試し、試す間隔を延ばす。
#[tokio::test(flavor = "multi_thread")]
async fn a_dead_mailbox_is_tried_less_and_less() {
    let p = pair();
    let (dead, running) = own_mailbox(&p.net, &p.b).await;
    p.a.engine.open_chat(p.bob).unwrap();
    p.b.engine.open_chat(p.alice).unwrap();
    until("A knows B's mailbox", || knows_mailbox(&p.a, p.bob)).await;
    // A's first message must not go to the mailbox: the connection it
    // leaves there would outlive the stop below, and take what follows.
    // A の最初の 1 通を、預かり役に預けさせない。預けると、その接続が、下で止めた後も残り、
    // 続くメッセージを受け取ってしまう。
    until("nothing else waits", || nothing_queued(&p.a, p.bob)).await;
    p.a.engine.close_chat();
    p.b.engine.stop().await;
    running.abort();
    let _ = running.await;
    p.net.stall(&dead, QUICK_FAIL);

    for text in ["one", "two", "three"] {
        p.a.engine.send_text(p.bob, text).unwrap();
    }
    tokio::time::sleep(WATCHED).await;

    let tries = p.net.tries(&dead);
    assert!((1..=TRIES_MAX).contains(&tries), "tried {tries} times");
    // The screen says why the messages are still here, and that B still
    // has a mailbox.
    // 画面には、メッセージがまだ残っている理由と、B に預かり役があることが出る。
    until("the wait is shown", || {
        let activity = p.a.engine.activity(Some(p.bob));

        (activity.outbound, activity.away) == (Outbound::Down, Away::Mailbox)
    })
    .await;

    // The user asks: it is tried at once, whatever the pause.
    // 利用者が求めた。待ち時間にかかわらず、すぐ試す。
    let before = p.net.tries(&dead);
    let asking = p.a.engine.clone();
    tokio::task::spawn_blocking(move || asking.sync_now())
        .await
        .unwrap();
    assert!(p.net.tries(&dead) > before);
}

/// B's mailbox stops reading while A deposits pictures (the PC lost its
/// network, and Tor did not say so). The write must not wait for good: A
/// connects again and deposits.
/// A が画像を預けている途中で、B の預かり役が読まなくなった（PC が回線を失い、Tor が
/// それを伝えない）。書き込みが待ち続けてはならない。A は接続し直して預ける。
#[tokio::test(flavor = "multi_thread")]
async fn a_mailbox_gone_silent_does_not_hold_deposits() {
    const PICTURES: usize = 2;
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let quick_to_doubt = Tuning {
        mailbox_reply: Duration::from_millis(500),
        ..FAST
    };
    let a = Device::create_on(&net, dirs.0.path(), quick_to_doubt);
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);
    let _running = own_mailbox(&net, &b).await;
    b.engine.open_chat(alice).unwrap();
    a.engine.open_chat(bob).unwrap();
    until("A knows the mailbox", || knows_mailbox(&a, bob)).await;
    a.engine.close_chat();
    b.engine.stop().await;

    net.relay_connections();
    net.lines().clear();
    a.engine.send_text(bob, "before").unwrap();
    until("the text is deposited", || {
        states(&a, bob) == [MessageState::Sent]
    })
    .await;

    net.cut_silently();
    let picture = vec![7; sc_proto::MediaKind::Image.data_max()];
    for _ in 0..PICTURES {
        a.engine.send_image(bob, &picture).unwrap();
    }

    until("the pictures are deposited", || {
        states(&a, bob) == [MessageState::Sent; PICTURES + 1]
    })
    .await;
}

/// A sync waits for a mailbox that does not answer. The lock must not wait
/// with it: stopping the engine ends the call.
/// 同期が、応答しない預かり役を待っている。施錠まで一緒に待たせてはならない。窓口を止めると、
/// 呼び出しは終わる。
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_ends_a_sync_that_waits() {
    const LONG_DIAL: Duration = Duration::from_secs(30);
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = exchange(&a, &b);
    let (dead, running) = own_mailbox(&net, &b).await;
    b.engine.open_chat(alice).unwrap();
    a.engine.open_chat(bob).unwrap();
    until("A knows the mailbox", || knows_mailbox(&a, bob)).await;
    a.engine.close_chat();
    b.engine.stop().await;
    running.abort();
    let _ = running.await;
    net.stall(&dead, LONG_DIAL);
    a.engine.send_text(bob, "waits").unwrap();

    let before = net.tries(&dead);
    let asking = a.engine.clone();
    let syncing = tokio::task::spawn_blocking(move || asking.sync_now());
    until("the sync dials", || net.tries(&dead) > before).await;
    let stopped = std::time::Instant::now();
    a.engine.stop().await;
    syncing.await.unwrap();

    assert!(stopped.elapsed() < SOON, "took {:?}", stopped.elapsed());
}

/// The size the mailbox shows is counted once and kept, since the screens
/// ask every second. A deposit must still show.
/// 預かり役が表示する大きさは、1 回数えて覚えておく（画面は毎秒尋ねる）。それでも、
/// 預け入れは表示に反映される。
#[tokio::test(flavor = "multi_thread")]
async fn the_stored_size_follows_a_deposit() {
    let net = MemNet::new();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs[0].path());
    let b = Device::create(&net, dirs[1].path());
    let (bob, alice) = exchange(&a, &b);
    let daemon = Daemon::open(net.clone(), dirs[2].path()).unwrap();
    let daemon = Arc::new(daemon.with_grace(Duration::ZERO));
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    let _running = tokio::spawn(async move { runner.run().await });
    until("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    b.engine.open_chat(alice).unwrap();
    a.engine.open_chat(bob).unwrap();
    until("A knows the mailbox", || knows_mailbox(&a, bob)).await;
    a.engine.close_chat();
    b.engine.stop().await;
    let empty = daemon.stored_bytes();

    a.engine.send_text(bob, "kept").unwrap();
    until("deposited", || states(&a, bob) == [MessageState::Sent]).await;

    assert!(daemon.stored_bytes() > empty);
}
