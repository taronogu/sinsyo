//! Phones and a public mailbox, end to end, on an in-memory network
//! (spec 6.5).
//! 端末と公開の預かり役を、メモリー上のネットワークで通しで動かす（仕様 6.5）。

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use sc_e2e::{Device, MemNet, START, register, wait_for};
use sc_engine::{
    BUNDLED_PUBLIC_MAILBOXES, ContactId, Error, Event, Inbox, Joining, MessageState, Net,
    read_packet, write_packet,
};
use sc_mailbox::{
    BoxId, Directory, Listed, Op, PublicSettings, Puzzle, Refusal, Reply, Request, Standing,
    TENANT_BOXES_MAX, TENANT_IDLE_SECS, TenantId, is_onion,
};
use sc_mailboxd::{DIRECTORY_FILE, Daemon, PublicConfig, PublicDaemon};
use sc_proto::{BLOCK_LEN, MailboxKind};
use tokio::task::JoinHandle;

// 8 slots (the smallest tier) times 39 days.
const BOXES_SMALLEST: usize = 8 * 39;
const BOXES_NEXT: usize = 16 * 39;
const _: () = assert!(BOXES_NEXT < TENANT_BOXES_MAX);
// Every proof passes at effort 1, so a test registers in one try.
const EASY: PublicSettings = PublicSettings {
    effort: 1,
    tenants_max: 100,
    boxes_max: 100_000,
};

/// A running public mailbox whose disk gauge the test sets.
struct Public {
    daemon: Arc<PublicDaemon<MemNet>>,
    disk: Arc<AtomicU8>,
    running: JoinHandle<()>,
    onion: String,
}

impl Public {
    async fn start(net: &MemNet, dir: &Path) -> Self {
        Self::start_with(net, dir, |_| ()).await
    }

    async fn start_with(net: &MemNet, dir: &Path, adjust: impl FnOnce(&mut PublicConfig)) -> Self {
        let disk = Arc::new(AtomicU8::new(10));
        let gauge = disk.clone();
        let mut config = PublicConfig {
            settings: EASY,
            disk: Arc::new(move || gauge.load(Ordering::SeqCst)),
            ..PublicConfig::new(dir)
        };
        adjust(&mut config);
        let daemon = Arc::new(PublicDaemon::open(net.clone(), dir, config).unwrap());
        let onion = daemon.onion();
        let runner = daemon.clone();
        let running = tokio::spawn(async move {
            let _ = runner.run().await;
        });
        wait_for("public mailbox hosted", || net.is_hosted(&onion)).await;

        Self {
            daemon,
            disk,
            running,
            onion,
        }
    }

    /// Ends the process: the service goes down, its connections close.
    async fn stop(self, net: &MemNet) {
        self.running.abort();
        let _ = self.running.await;
        net.lines().clear();
    }
}

async fn join(device: &Device, onion: &str) -> Result<(), Error> {
    let engine = device.engine.clone();
    let onion = onion.to_owned();
    let joining = tokio::task::spawn_blocking(move || engine.add_public_mailbox("public", &onion));

    joining.await.unwrap()
}

async fn leave(device: &Device, index: usize) -> Result<(), Error> {
    let engine = device.engine.clone();

    tokio::task::spawn_blocking(move || engine.remove_mailbox(index))
        .await
        .unwrap()
}

fn texts(device: &Device, contact: ContactId) -> Vec<String> {
    let messages = device.engine.messages(contact).unwrap();

    messages.into_iter().map(|message| message.text).collect()
}

fn states(device: &Device, contact: ContactId) -> Vec<MessageState> {
    let messages = device.engine.messages(contact).unwrap();

    messages.into_iter().map(|message| message.state).collect()
}

/// The mailboxes `device` would deposit at for `contact`.
fn targets(device: &Device, contact: ContactId) -> Vec<sc_proto::Mailbox> {
    device
        .engine
        .with_core(|core| core.deposit_targets(contact, 0).unwrap().0)
        .into_iter()
        .map(|(mailbox, _)| mailbox)
        .collect()
}

/// Waits until `a` has heard of `count` mailboxes of `b`, over a link.
async fn learn_mailboxes(a: &Device, b: &Device, bob: ContactId, alice: ContactId, count: usize) {
    a.engine.open_chat(bob).unwrap();
    b.engine.open_chat(alice).unwrap();
    wait_for("A knows B's mailboxes", || targets(a, bob).len() == count).await;
    a.engine.close_chat();
    b.engine.close_chat();
}

/// One request on a connection of its own, as anyone can make it.
async fn ask(net: &MemNet, onion: &str, lane: u64, request: &Request) -> Reply {
    let mut stream = net.dial_apart(onion, lane).await.unwrap();
    write_packet(&mut stream, &request.to_bytes())
        .await
        .unwrap();

    Reply::from_bytes(&read_packet(&mut stream).await.unwrap()).unwrap()
}

struct World {
    net: MemNet,
    a: Device,
    b: Device,
    bob: ContactId,
    alice: ContactId,
    dirs: [tempfile::TempDir; 3],
}

/// Two registered phones; the third folder is for a mailbox.
fn world() -> World {
    let net = MemNet::new();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs[0].path());
    let b = Device::create(&net, dirs[1].path());
    let (bob, alice) = register(&a, &b);

    World {
        net,
        a,
        b,
        bob,
        alice,
        dirs,
    }
}

/// B registers from afar; A's message waits at the public mailbox while B is
/// away, and B collects it later.
#[tokio::test(flavor = "multi_thread")]
async fn message_waits_at_a_public_mailbox_while_the_owner_is_away() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;

    join(&w.b, &public.onion).await.unwrap();
    assert_eq!(public.daemon.tenants(), 1);
    assert!(w.b.engine.joining().is_none());
    let own = w.b.engine.mailboxes();
    assert_eq!(
        (own[0].label.as_str(), own[0].onion.as_str(), own[0].kind),
        ("public", public.onion.as_str(), MailboxKind::Public)
    );
    // The boxes are registered on the connection that registered.
    wait_for("boxes registered", || {
        public.daemon.boxes() == BOXES_SMALLEST
    })
    .await;

    // A is told the address without a key.
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    let told = targets(&w.a, w.bob).remove(0);
    assert_eq!(
        (told.onion.as_str(), told.auth_sk, told.kind),
        (public.onion.as_str(), None, MailboxKind::Public)
    );

    w.b.engine.stop().await;
    drop(w.b);
    w.net.lines().clear();
    w.a.engine.send_text(w.bob, "while you were away").unwrap();
    wait_for("deposited", || states(&w.a, w.bob) == [MessageState::Sent]).await;

    let b = Device::reopen(&w.net, w.dirs[1].path());
    wait_for("collected by B", || {
        texts(&b, w.alice) == ["while you were away"]
    })
    .await;
}

/// A contact registered after the mailbox learns of it in the exchange
/// itself, and deposits without ever having had a link.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_contact_deposits_at_the_public_mailbox_at_once() {
    let net = MemNet::new();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let public = Public::start(&net, dirs[2].path()).await;
    let a = Device::create(&net, dirs[0].path());
    let b = Device::create(&net, dirs[1].path());
    join(&b, &public.onion).await.unwrap();

    let (bob, alice) = register(&a, &b);
    assert_eq!(targets(&a, bob).len(), 1);
    a.engine.send_text(bob, "first").unwrap();

    wait_for("collected by B", || texts(&b, alice) == ["first"]).await;
    assert_eq!(public.daemon.boxes(), BOXES_SMALLEST);
}

/// The mailbox must not see that one phone owns a registration and deposits
/// into boxes there: every use of it goes through a lane of its own.
#[tokio::test(flavor = "multi_thread")]
async fn owner_and_deposits_use_separate_lanes() {
    let net = MemNet::new();
    let dirs = [(); 4].map(|()| tempfile::tempdir().unwrap());
    let [a, b, c] = [0, 1, 2].map(|phone: usize| Device::create(&net, dirs[phone].path()));
    let public = Public::start(&net, dirs[3].path()).await;

    // All three own a registration at the same mailbox. Nobody has a
    // contact yet: a contact would be told at once, and deposit.
    // まだ誰にも連絡先がない。連絡先がいれば、すぐに知らせが届き、預け入れが始まる。
    for device in [&a, &b, &c] {
        join(device, &public.onion).await.unwrap();
    }
    let owner_lanes: BTreeSet<Option<u64>> = net.lanes(&public.onion).into_iter().collect();
    assert_eq!(owner_lanes.len(), 3);

    // The contacts learn of the mailbox in the exchange itself.
    // 連絡先は、交換の中で預かり役を知る。
    let (bob, _) = register(&a, &b);
    let (carol, _) = register(&a, &c);
    b.engine.stop().await;
    c.engine.stop().await;
    a.engine.send_text(bob, "to bob").unwrap();
    a.engine.send_text(carol, "to carol").unwrap();
    wait_for("deposited", || {
        states(&a, bob) == [MessageState::Sent] && states(&a, carol) == [MessageState::Sent]
    })
    .await;

    // A's two deposits went through two lanes, one per box, and not through
    // a lane of an owner. No connection used the shared circuit. The lanes
    // are named, not counted: a control message may have been deposited
    // into a box before the texts were.
    // 数ではなく、レーンそのものを確かめる。文より先に、制御メッセージが同じ箱へ預けられて
    // いることがあるため。
    let lanes: BTreeSet<Option<u64>> = net.lanes(&public.onion).into_iter().collect();
    let to_bob = deposit_lane(&a, bob, &public.onion);
    let to_carol = deposit_lane(&a, carol, &public.onion);
    assert_ne!(to_bob, to_carol);
    for lane in [to_bob, to_carol] {
        assert!(lanes.contains(&lane) && !owner_lanes.contains(&lane));
    }
    assert!(!lanes.contains(&None));
}

/// The lane `device` deposits through for `contact` today (spec 6.5.5).
/// `device` が今日、`contact` 宛ての預け入れに使うレーン（仕様 6.5.5）。
fn deposit_lane(device: &Device, contact: ContactId, onion: &str) -> Option<u64> {
    let (targets, ..) = device
        .engine
        .with_core(|core| core.deposit_targets(contact, START).unwrap());
    let box_id = targets[0].1;
    let hash = sc_crypto::sha256(&[b"lane", onion.as_bytes(), &box_id.0]);

    Some(u64::from_be_bytes(hash[..8].try_into().unwrap()))
}

/// A user may have a personal and a public mailbox together. The sender
/// deposits at both; the message shows once.
#[tokio::test(flavor = "multi_thread")]
async fn message_deposited_at_two_mailboxes_shows_once() {
    let w = world();
    let home_dir = tempfile::tempdir().unwrap();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    let home = Arc::new(
        Daemon::open(w.net.clone(), home_dir.path())
            .unwrap()
            .with_grace(Duration::ZERO),
    );
    let qr = home.begin_pairing().unwrap().to_text();
    let runner = home.clone();
    tokio::spawn(async move { runner.run().await });
    wait_for("personal mailbox hosted", || w.net.is_hosted(&home.onion())).await;

    let pairing = w.b.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home", &qr))
        .await
        .unwrap()
        .unwrap();
    join(&w.b, &public.onion).await.unwrap();
    let kinds: Vec<MailboxKind> = w.b.engine.mailboxes().iter().map(|own| own.kind).collect();
    assert_eq!(kinds, [MailboxKind::Own, MailboxKind::Public]);

    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 2).await;
    let told: Vec<bool> = targets(&w.a, w.bob)
        .iter()
        .map(|mailbox| mailbox.auth_sk.is_some())
        .collect();
    assert_eq!(told, [true, false]);

    w.b.engine.stop().await;
    drop(w.b);
    w.net.lines().clear();
    w.a.engine.send_text(w.bob, "twice deposited").unwrap();
    wait_for("deposited", || states(&w.a, w.bob) == [MessageState::Sent]).await;
    // Both mailboxes hold it: the personal one grew by the blob, and the
    // public one has it under B's registration.
    wait_for("both mailboxes hold the blob", || {
        blob_files(home_dir.path()) == 1 && blob_files(w.dirs[2].path()) == 1
    })
    .await;

    let b = Device::reopen(&w.net, w.dirs[1].path());
    wait_for("collected by B", || {
        texts(&b, w.alice) == ["twice deposited"]
    })
    .await;
    // Both watchers have fetched their copy by now or do so soon; it never
    // shows twice.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(texts(&b, w.alice), ["twice deposited"]);
}

/// How many blob files a mailbox keeps in `dir`.
fn blob_files(dir: &Path) -> usize {
    let entries = |dir: &Path| std::fs::read_dir(dir).into_iter().flatten().flatten();
    let folders = entries(&dir.join("blobs")).map(|folder| folder.path());

    folders.map(|folder| entries(&folder).count()).sum()
}

/// The list of boxes is padded: the mailbox sees 8 slots for one contact,
/// 16 for nine, and the same number of days whatever the user's settings.
#[tokio::test(flavor = "multi_thread")]
async fn the_mailbox_sees_a_rounded_number_of_contacts() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    wait_for("boxes registered", || {
        public.daemon.boxes() == BOXES_SMALLEST
    })
    .await;

    // What B asks about is padded too: 8 slots times 9 days.
    let now = w.net.now();
    let polled =
        w.b.engine
            .with_core(|core| core.poll_boxes(0, now).unwrap());
    assert_eq!(polled.len(), 8 * 9);
    assert_eq!(
        polled
            .iter()
            .filter(|(_, contact)| contact.is_some())
            .count(),
        9
    );

    // Seven more contacts: still 8 slots. The ninth makes it 16.
    let more_dirs: Vec<tempfile::TempDir> = (0..8).map(|_| tempfile::tempdir().unwrap()).collect();
    let others: Vec<Device> = more_dirs
        .iter()
        .map(|dir| Device::create(&w.net, dir.path()))
        .collect();
    for other in &others[..7] {
        register(other, &w.b);
    }
    // Each new contact took the place of a pad: nothing is left to take
    // back, and the number of boxes is as before.
    wait_for("eight contacts registered", || {
        let now = w.net.now();
        let registration =
            w.b.engine
                .with_core(|core| core.registration(0, now).unwrap());
        registration.dropped.is_empty() && public.daemon.boxes() == BOXES_SMALLEST
    })
    .await;
    let polled =
        w.b.engine
            .with_core(|core| core.poll_boxes(0, now).unwrap());
    assert_eq!(polled.len(), 8 * 9);
    assert!(polled.iter().all(|(_, contact)| contact.is_some()));

    register(&others[7], &w.b);
    wait_for("the next tier", || public.daemon.boxes() == BOXES_NEXT).await;
}

/// Two public mailboxes that compare their lists find no box in common:
/// they can neither tell the padding from the real boxes nor see that both
/// registrations are one person's.
#[tokio::test(flavor = "multi_thread")]
async fn two_mailboxes_share_no_box_number() {
    let w = world();
    let other_dir = tempfile::tempdir().unwrap();
    let first = Public::start(&w.net, w.dirs[2].path()).await;
    let second = Public::start(&w.net, other_dir.path()).await;
    join(&w.b, &first.onion).await.unwrap();
    join(&w.b, &second.onion).await.unwrap();

    let now = w.net.now();
    let boxes_at = |index| {
        w.b.engine
            .with_core(|core| core.registration(index, now).unwrap().boxes)
    };
    let (at_first, at_second) = (boxes_at(0), boxes_at(1));

    assert_eq!(at_first.len(), BOXES_SMALLEST);
    assert_eq!(at_second.len(), BOXES_SMALLEST);
    assert_eq!(at_first.intersection(&at_second).count(), 0);

    // The sender names the box the owner registered at each mailbox.
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 2).await;
    let (targets, ..) =
        w.a.engine
            .with_core(|core| core.deposit_targets(w.bob, now).unwrap());
    for ((_, box_id), boxes) in targets.iter().zip([at_first, at_second]) {
        assert!(boxes.contains(box_id));
    }
}

/// As days pass, each slot gains a box at the far end and gives back the one
/// that is no longer asked about: the mailbox keeps seeing the same number.
#[tokio::test(flavor = "multi_thread")]
async fn the_number_of_boxes_stays_the_same_as_days_pass() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    wait_for("boxes registered", || {
        public.daemon.boxes() == BOXES_SMALLEST
    })
    .await;
    let box_of_today = |device: &Device, contact| {
        let now = w.net.now();
        device
            .engine
            .with_core(|core| core.deposit_targets(contact, now).unwrap().0[0].1)
    };
    let first_day = box_of_today(&w.a, w.bob);

    for days in [1, 10] {
        w.net.advance(days * 86_400);
        wait_for("the window moved", || {
            let now = w.net.now();
            let registration =
                w.b.engine
                    .with_core(|core| core.registration(0, now).unwrap());
            let today = box_of_today(&w.a, w.bob);
            registration.dropped.is_empty() && registration.boxes.contains(&today)
        })
        .await;
        wait_for("the same number of boxes", || {
            public.daemon.boxes() == BOXES_SMALLEST
        })
        .await;
    }

    // Eleven days on, the box of the first day was given back: a deposit
    // is answered like any other, and dropped.
    let put = Request::open(Op::Put {
        id: first_day,
        blob: vec![0; BLOCK_LEN],
    });
    assert_eq!(ask(&w.net, &public.onion, 1, &put).await, Reply::Done);
    assert_eq!(blob_files(w.dirs[2].path()), 0);
    // And today's is there.
    w.b.engine.stop().await;
    w.a.engine.send_text(w.bob, "eleven days on").unwrap();
    wait_for("deposited", || {
        states(&w.a, w.bob).last() == Some(&MessageState::Sent)
    })
    .await;
}

/// With more contacts than slots, a new contact never makes the mailbox hold
/// more boxes than one registration may have: whoever has a slot keeps it,
/// and the contacts beyond the 100th get none until a slot is free.
/// 連絡先が枠より多くても、新しい連絡先のせいで、預かり役が持つ箱が登録 1 つの上限を超える
/// ことはない。枠を持つ連絡先は枠を保ち、100 人を超えた連絡先は、枠が空くまで箱を持たない。
#[tokio::test(flavor = "multi_thread")]
async fn contacts_beyond_the_slots_never_pass_the_box_limit() {
    const DAYS: usize = 39;
    const SLOTS_MAX: usize = 100;
    const BEYOND: usize = 3;
    let w = world();
    let now = w.net.now();
    for _ in 1..SLOTS_MAX {
        register(&w.a, &w.b);
    }
    w.b.engine
        .with_core(|core| core.add_public_mailbox("public", "mailbox", TenantId([1; 16]), [2; 32]))
        .unwrap();
    let mut held = BTreeSet::new();
    let full = told(&w.b, now, &mut held);
    assert_eq!(held.len(), SLOTS_MAX * DAYS);
    assert!(is_asked_about(&w.b, now, w.alice));

    // Contact numbers are random: a new one sorts before the last of the
    // others 100 times in 101.
    // 連絡先の番号は乱数。新しい番号は、101 回に 100 回、ほかの連絡先の最後より前に並ぶ。
    for _ in 0..BEYOND {
        let (_, newcomer) = register(&w.a, &w.b);
        let boxes = told(&w.b, now, &mut held);

        assert!(held.len() <= TENANT_BOXES_MAX, "{} boxes held", held.len());
        assert_eq!(boxes, full);
        assert!(!is_asked_about(&w.b, now, newcomer));
    }

    // A slot comes free: one of those in line takes it.
    // 枠が空いたら、待っている連絡先の 1 人が入る。
    w.b.engine.delete_contact(w.alice).unwrap();
    let boxes = told(&w.b, now, &mut held);
    assert_eq!(held.len(), SLOTS_MAX * DAYS);
    assert_eq!(boxes.difference(&full).count(), DAYS);
}

/// Has `device` tell its registration number 0 to a mailbox that holds
/// `held`, as the engine does: the boxes taken back go first. Returns the
/// boxes registered.
/// `device` の 0 番目の登録を、`held` を持つ預かり役に伝える。順序は窓口の部品と同じで、取り消す
/// 箱が先。登録した箱を返す。
fn told(device: &Device, now: u64, held: &mut BTreeSet<BoxId>) -> BTreeSet<BoxId> {
    device.engine.with_core(|core| {
        let wanted = core.registration(0, now).unwrap();
        held.retain(|box_id| !wanted.dropped.contains(box_id));
        held.extend(wanted.boxes.iter().copied());
        core.forget_dropped(0, &wanted.dropped).unwrap();

        wanted.boxes
    })
}

/// True when `device` asks its mailbox number 0 about a box of `contact`.
/// `device` が、0 番目の預かり役に `contact` の箱を照会していれば真。
fn is_asked_about(device: &Device, now: u64, contact: ContactId) -> bool {
    let asked = device
        .engine
        .with_core(|core| core.poll_boxes(0, now).unwrap());

    asked.iter().any(|(_, owner)| *owner == Some(contact))
}

/// Deleting a contact takes its boxes back: it can deposit no more, and the
/// number of boxes the mailbox sees stays the same.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_contact_can_deposit_no_more() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    let now = w.net.now();
    let (targets, ..) =
        w.a.engine
            .with_core(|core| core.deposit_targets(w.bob, now).unwrap());
    let box_id = targets[0].1;
    let put = Request::open(Op::Put {
        id: box_id,
        blob: vec![0; BLOCK_LEN],
    });
    assert_eq!(ask(&w.net, &public.onion, 1, &put).await, Reply::Done);

    w.b.engine.delete_contact(w.alice).unwrap();

    // The mailbox answers as before, and keeps nothing.
    let mut dropped = false;
    for _ in 0..500 {
        assert_eq!(ask(&w.net, &public.onion, 1, &put).await, Reply::Done);
        dropped = blob_files(w.dirs[2].path()) == 0;
        if dropped {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(dropped, "the deleted contact's box is gone");
    assert_eq!(ask(&w.net, &public.onion, 1, &put).await, Reply::Done);
    assert_eq!(blob_files(w.dirs[2].path()), 0);
    wait_for("a pad took the slot", || {
        public.daemon.boxes() == BOXES_SMALLEST
    })
    .await;
    // Nothing is left to take back once the mailbox has confirmed.
    wait_for("confirmed", || {
        let now = w.net.now();
        w.b.engine
            .with_core(|core| core.registration(0, now).unwrap().dropped.is_empty())
    })
    .await;
}

/// Removing the mailbox ends the registration there and tells the contacts.
#[tokio::test(flavor = "multi_thread")]
async fn removing_the_mailbox_unregisters() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    wait_for("boxes registered", || {
        public.daemon.boxes() == BOXES_SMALLEST
    })
    .await;

    leave(&w.b, 0).await.unwrap();

    assert_eq!((public.daemon.tenants(), public.daemon.boxes()), (0, 0));
    assert!(w.b.engine.mailboxes().is_empty());
    assert_eq!(leave(&w.b, 0).await, Err(Error::NotFound));
    // A hears that B has no mailbox any more, and B waits for links again.
    w.a.engine.open_chat(w.bob).unwrap();
    wait_for("A knows the mailbox is gone", || {
        targets(&w.a, w.bob).is_empty()
    })
    .await;
    w.a.engine.send_text(w.bob, "direct again").unwrap();
    wait_for("delivered over the link", || {
        texts(&w.b, w.alice) == ["direct again"]
    })
    .await;
}

/// A mailbox that cannot be reached is still removed from the phone.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_mailbox_can_still_be_removed() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    public.stop(&w.net).await;

    leave(&w.b, 0).await.unwrap();

    assert!(w.b.engine.mailboxes().is_empty());
}

/// Registrations, boxes and blobs survive a restart of the mailbox; a folder
/// holds one kind of mailbox.
#[tokio::test(flavor = "multi_thread")]
async fn the_public_mailbox_keeps_its_state_over_a_restart() {
    let w = world();
    let dir = w.dirs[2].path();
    let public = Public::start(&w.net, dir).await;
    let onion = public.onion.clone();
    join(&w.b, &onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    w.b.engine.stop().await;
    drop(w.b);
    w.a.engine.send_text(w.bob, "kept").unwrap();
    wait_for("deposited", || states(&w.a, w.bob) == [MessageState::Sent]).await;
    public.stop(&w.net).await;

    // Nothing in the folder names the registration or shows the blob.
    assert!(matches!(
        Daemon::open(w.net.clone(), dir),
        Err(sc_mailboxd::Error::OtherKind)
    ));
    let public = Public::start(&w.net, dir).await;
    assert_eq!(public.onion, onion);
    assert_eq!(
        (public.daemon.tenants(), public.daemon.boxes()),
        (1, BOXES_SMALLEST)
    );

    let b = Device::reopen(&w.net, w.dirs[1].path());
    wait_for("collected by B", || texts(&b, w.alice) == ["kept"]).await;

    // And the other way round: a personal mailbox's folder is not opened as
    // a public one.
    let home_dir = tempfile::tempdir().unwrap();
    let home = Daemon::open(w.net.clone(), home_dir.path()).unwrap();
    home.begin_pairing().unwrap();
    drop(home);
    let config = PublicConfig::new(home_dir.path());
    assert!(matches!(
        PublicDaemon::open(w.net.clone(), home_dir.path(), config),
        Err(sc_mailboxd::Error::OtherKind)
    ));
}

/// An owner who stays away for 37 days loses the registration; deposits are
/// answered as before and dropped from then on: the sender must not learn
/// when the owner last came.
#[tokio::test(flavor = "multi_thread")]
async fn a_registration_lapses_when_its_owner_stays_away() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    w.b.engine.stop().await;
    drop(w.b);
    w.net.lines().clear();

    // Day 30: the boxes B registered reach this far, and the mailbox takes
    // the deposit.
    const DAY_30: u64 = 30 * 86_400;
    w.net.advance(DAY_30);
    w.a.engine.send_text(w.bob, "day 30").unwrap();
    wait_for("deposited", || {
        states(&w.a, w.bob).last() == Some(&MessageState::Sent)
    })
    .await;
    assert_eq!(public.daemon.tenants(), 1);

    // 37 days from day 30, not from the start: the mailbox may have read
    // B's last request only after the clock moved, and stamped it day 30.
    // The exact day is tested in sc-mailbox.
    // 37 日は、開始からではなく 30 日目から数える。B の最後の要求を、預かり役が時計を進めた
    // 後に読み、30 日目と記録していることがあるため。境目の日は sc-mailbox で試験している。
    w.net.advance(TENANT_IDLE_SECS);
    w.a.engine.send_text(w.bob, "day 67").unwrap();
    wait_for("registration gone", || public.daemon.tenants() == 0).await;
    wait_for("answered like a deposit", || {
        states(&w.a, w.bob).last() == Some(&MessageState::Sent)
    })
    .await;
    assert_eq!(public.daemon.boxes(), 0);
    assert_eq!(blob_files(w.dirs[2].path()), 0);
}

/// A filling disk stops registrations at 80 % and deposits at 90 %.
#[tokio::test(flavor = "multi_thread")]
async fn a_filling_disk_refuses_registrations_then_deposits() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;

    public.disk.store(80, Ordering::SeqCst);
    assert_eq!(join(&w.b, &public.onion).await, Err(Error::Mailbox));
    assert_eq!(public.daemon.tenants(), 0);
    assert!(w.b.engine.mailboxes().is_empty());

    public.disk.store(79, Ordering::SeqCst);
    join(&w.b, &public.onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    w.b.engine.stop().await;

    public.disk.store(90, Ordering::SeqCst);
    w.a.engine.send_text(w.bob, "no room").unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(states(&w.a, w.bob), [MessageState::Waiting]);

    // Room again: the message that waited is taken.
    public.disk.store(89, Ordering::SeqCst);
    wait_for("deposited", || states(&w.a, w.bob) == [MessageState::Sent]).await;
}

/// The registration costs the puzzle the mailbox asks for, and the screens
/// can show how far it is.
#[tokio::test(flavor = "multi_thread")]
async fn registering_solves_the_puzzle_and_shows_progress() {
    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    // About 32 tries: long enough to be seen, short enough for a test.
    let public = Public::start_with(&net, dirs[0].path(), |config| {
        config.settings.effort = 64;
    })
    .await;
    let b = Device::create(&net, dirs[1].path());

    let engine = b.engine.clone();
    let onion = public.onion.clone();
    let joining = tokio::task::spawn_blocking(move || engine.add_public_mailbox("public", &onion));
    let mut seen = BTreeSet::new();
    while !joining.is_finished() {
        match b.engine.joining() {
            Some(Joining::Connecting) => seen.insert("connecting"),
            Some(Joining::Solving { expected, .. }) => {
                assert_eq!(expected, 32);
                seen.insert("solving")
            }
            Some(Joining::Registering) => seen.insert("registering"),
            None => false,
        };
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    joining.await.unwrap().unwrap();

    assert!(seen.contains("solving"), "seen: {seen:?}");
    assert_eq!(public.daemon.tenants(), 1);
    assert!(b.engine.joining().is_none());
}

/// A registration the user ends while the puzzle is solved leaves nothing,
/// on the phone or at the mailbox, and the next one goes through.
/// 問題を解いている間に利用者がやめた登録は、端末にも預かり役にも何も残さない。次の登録は通る。
#[tokio::test(flavor = "multi_thread")]
async fn a_join_stopped_at_the_puzzle_leaves_nothing() {
    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    // Minutes of tries: this registration ends by the stop only.
    // 何分もかかる問題。この登録は、中止でしか終わらない。
    let public = Public::start_with(&net, dirs[0].path(), |config| {
        config.settings.effort = sc_mailbox::REG_EFFORT_MAX;
    })
    .await;
    let b = Device::create(&net, dirs[1].path());

    let engine = b.engine.clone();
    let onion = public.onion.clone();
    let joining = tokio::task::spawn_blocking(move || engine.add_public_mailbox("public", &onion));
    let is_solving = || matches!(b.engine.joining(), Some(Joining::Solving { .. }));
    wait_for("B solves the puzzle", is_solving).await;
    b.engine.stop_public_join();
    wait_for("the stopped join ends", || joining.is_finished()).await;

    assert_eq!(joining.await.unwrap(), Err(Error::GivenUp));
    assert!(b.engine.mailboxes().is_empty());
    assert!(b.engine.joining().is_none());
    assert_eq!(public.daemon.tenants(), 0);

    // The same mailbox with a puzzle a test can solve; a stop with no
    // registration under way does nothing to the next one.
    // 同じ預かり役を、試験で解ける問題にして動かす。登録の途中でないときの中止は、次の登録に
    // 何もしない。
    public.stop(&net).await;
    let public = Public::start(&net, dirs[0].path()).await;
    b.engine.stop_public_join();
    join(&b, &public.onion).await.unwrap();
    assert_eq!(public.daemon.tenants(), 1);
    assert_eq!(b.engine.mailboxes().len(), 1);
}

/// A solution that got no answer was not taken, or its challenge is not
/// taken again: the user can end the registration while it connects anew.
/// 応答のなかった解は、受け取られていないか、その問題がもう受け付けられない。接続し直す間も、
/// 利用者は登録をやめられる。
#[tokio::test(flavor = "multi_thread")]
async fn a_join_can_be_stopped_while_it_connects_again() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let b = Device::create(&net, dir.path());

    // A stand-in that sets a puzzle of one try, takes the solution and is gone.
    // 代役。1 回で解ける問題を出し、解を受け取って、いなくなる。
    let key = sc_tor::OnionKey::generate();
    let onion = key.address();
    let mut host = net.host("silent", &key, &[]).unwrap();
    let (far, gone) = (net.clone(), onion.clone());
    let served = tokio::spawn(async move {
        let mut stream = MemNet::accept(&mut host).await.unwrap();
        let _hello = read_packet(&mut stream).await.unwrap();
        let reply = Reply::Challenge {
            challenge: vec![0; 60],
            effort: 1,
        };
        write_packet(&mut stream, &reply.to_bytes()).await.unwrap();
        let _solution = read_packet(&mut stream).await.unwrap();
        far.stall(&gone, Duration::from_secs(600));
    });

    let engine = b.engine.clone();
    let address = onion.clone();
    let joining =
        tokio::task::spawn_blocking(move || engine.add_public_mailbox("public", &address));
    served.await.unwrap();
    wait_for("B connects again", || net.tries(&onion) == 2).await;
    b.engine.stop_public_join();
    wait_for("the stopped join ends", || joining.is_finished()).await;

    assert_eq!(joining.await.unwrap(), Err(Error::GivenUp));
    assert!(b.engine.mailboxes().is_empty());
}

/// While the mailbox answers the solution, it may hold the registration:
/// a stop that comes then is too late, and the phone keeps the mailbox.
/// 預かり役が解に答えている間は、登録ができているかもしれない。そこで来た中止は間に合わず、
/// 端末は預かり役を持つ。
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_after_the_solution_left_is_too_late() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let b = Device::create(&net, dir.path());

    // A stand-in that answers the solution when the test lets it.
    // 代役。試験が合図してから、解に答える。
    let key = sc_tor::OnionKey::generate();
    let onion = key.address();
    let mut host = net.host("slow", &key, &[]).unwrap();
    let (has_solution, solution_left) = tokio::sync::oneshot::channel();
    let (answer, may_answer) = tokio::sync::oneshot::channel();
    let served = tokio::spawn(async move {
        let mut stream = MemNet::accept(&mut host).await.unwrap();
        let _hello = read_packet(&mut stream).await.unwrap();
        let reply = Reply::Challenge {
            challenge: vec![0; 60],
            effort: 1,
        };
        write_packet(&mut stream, &reply.to_bytes()).await.unwrap();
        let _solution = read_packet(&mut stream).await.unwrap();
        has_solution.send(()).unwrap();
        may_answer.await.unwrap();
        let reply = Reply::Registered(TenantId([7; 16]));
        write_packet(&mut stream, &reply.to_bytes()).await.unwrap();
    });

    let engine = b.engine.clone();
    let joining = tokio::task::spawn_blocking(move || engine.add_public_mailbox("public", &onion));
    solution_left.await.unwrap();
    b.engine.stop_public_join();
    answer.send(()).unwrap();

    assert_eq!(joining.await.unwrap(), Ok(()));
    assert_eq!(b.engine.mailboxes().len(), 1);
    served.await.unwrap();
}

/// A mailbox cannot make a phone work for hours, and a typed address must
/// be a real one.
#[tokio::test(flavor = "multi_thread")]
async fn an_absurd_effort_and_a_mistyped_address_are_refused() {
    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let b = Device::create(&net, dirs[1].path());

    // A stand-in that asks for more than any mailbox may.
    let key = sc_tor::OnionKey::generate();
    let mut host = net.host("greedy", &key, &[]).unwrap();
    let served = tokio::spawn(async move {
        let mut stream = MemNet::accept(&mut host).await.unwrap();
        let _hello = read_packet(&mut stream).await.unwrap();
        let reply = Reply::Challenge {
            challenge: vec![0; 60],
            effort: sc_mailbox::REG_EFFORT_MAX + 1,
        };
        write_packet(&mut stream, &reply.to_bytes()).await.unwrap();
        // The phone must not come back with a solution.
        read_packet(&mut stream).await.is_err()
    });
    assert_eq!(join(&b, &key.address()).await, Err(Error::Mailbox));
    net.lines().clear();
    assert!(served.await.unwrap());

    let mut mistyped = key.address();
    mistyped.replace_range(0..1, if mistyped.starts_with('a') { "b" } else { "a" });
    for address in [mistyped.as_str(), "", "example.com", "short.onion"] {
        assert_eq!(join(&b, address).await, Err(Error::Invalid), "{address}");
    }
    assert!(b.engine.mailboxes().is_empty());
    assert!(BUNDLED_PUBLIC_MAILBOXES.iter().all(|onion| is_onion(onion)));
}

/// The same mailbox is not added twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_mailbox_is_registered_at_once_only() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();

    let shouted = public.onion.to_uppercase();
    assert_eq!(join(&w.b, &shouted).await, Err(Error::Invalid));
    assert_eq!(public.daemon.tenants(), 1);
}

/// What anyone can send without registering: nothing gets through (a
/// deposit is answered and dropped), and a request that cannot be read ends
/// the connection.
#[tokio::test(flavor = "multi_thread")]
async fn strangers_get_nothing() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    let onion = public.onion.as_str();
    let some_box = BoxId([7; 32]);

    let put = Request::open(Op::Put {
        id: some_box,
        blob: vec![0; BLOCK_LEN],
    });
    assert_eq!(ask(&w.net, onion, 1, &put).await, Reply::Done);
    assert_eq!(blob_files(w.dirs[2].path()), 0);
    let owner_ops = [
        Op::List {
            ids: vec![some_box],
        },
        Op::BoxAdd {
            ids: vec![some_box],
        },
        Op::BoxDel {
            ids: vec![some_box],
        },
        Op::Get {
            id: some_box,
            seq: 0,
        },
        Op::Unregister,
    ];
    for op in owner_ops {
        let reply = ask(&w.net, onion, 1, &Request::open(op)).await;
        assert_eq!(reply, Reply::Refused(Refusal::NotOwner));
    }
    // A solution that was not worked for.
    let (challenge, effort) = match ask(&w.net, onion, 1, &Request::open(Op::RegHello)).await {
        Reply::Challenge { challenge, effort } => (challenge, effort),
        other => panic!("no challenge: {other:?}"),
    };
    let forged = Request::open(Op::Register {
        challenge: challenge.clone(),
        solution: vec![0; 32],
        mrk: [1; 32],
    });
    assert_eq!(
        ask(&w.net, onion, 1, &forged).await,
        Reply::Refused(Refusal::BadPuzzle)
    );
    // Solved for another mailbox's address: a challenge passed on.
    let elsewhere = Puzzle::new("elsewhere.onion", &challenge, effort)
        .solve([0; 16], || true)
        .unwrap();
    let relayed = Request::open(Op::Register {
        challenge,
        solution: elsewhere.to_vec(),
        mrk: [1; 32],
    });
    assert_eq!(
        ask(&w.net, onion, 1, &relayed).await,
        Reply::Refused(Refusal::BadPuzzle)
    );
    assert_eq!(public.daemon.tenants(), 1);

    // Garbage is answered once, then the connection is closed.
    let mut stream = w.net.dial_apart(onion, 2).await.unwrap();
    write_packet(&mut stream, &[1, 2, 3]).await.unwrap();
    let reply = Reply::from_bytes(&read_packet(&mut stream).await.unwrap()).unwrap();
    assert_eq!(reply, Reply::Refused(Refusal::Malformed));
    assert!(read_packet(&mut stream).await.is_err());

    // A request longer than any real one is not read at all.
    let mut stream = w.net.dial_apart(onion, 3).await.unwrap();
    let too_long = vec![0u8; 600 * 1024];
    let _ = write_packet(&mut stream, &too_long).await;
    assert!(read_packet(&mut stream).await.is_err());
}

/// The mailbox serves a set number of connections; one more is closed at
/// once, and a silent one is closed after a while.
#[tokio::test(flavor = "multi_thread")]
async fn connections_are_limited_and_silent_ones_closed() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let public = Public::start_with(&net, dir.path(), |config| {
        config.connections_max = 2;
        config.idle = Duration::from_millis(300);
    })
    .await;
    let onion = public.onion.as_str();
    let hello = Request::open(Op::RegHello).to_bytes();

    let mut first = net.dial_apart(onion, 1).await.unwrap();
    let mut second = net.dial_apart(onion, 2).await.unwrap();
    for stream in [&mut first, &mut second] {
        write_packet(stream, &hello).await.unwrap();
        read_packet(stream).await.unwrap();
    }
    let mut third = net.dial_apart(onion, 3).await.unwrap();
    let _ = write_packet(&mut third, &hello).await;
    assert!(read_packet(&mut third).await.is_err());

    // The two that went silent are closed, and their places are free again.
    assert!(read_packet(&mut first).await.is_err());
    let mut fourth = net.dial_apart(onion, 4).await.unwrap();
    write_packet(&mut fourth, &hello).await.unwrap();
    assert!(read_packet(&mut fourth).await.is_ok());
}

/// A caller that only announces a large request, and never sends it, must
/// not keep the others waiting: small requests need no room set aside.
/// 大きい要求を予告するだけで送ってこない相手に、ほかの相手を待たせない。小さい要求は、
/// 枠の確保を待たない。
#[tokio::test(flavor = "multi_thread")]
async fn an_announced_request_does_not_hold_up_the_others() {
    const LARGEST: usize = 512 * 1024 + 1024;
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    // Room for one request of the largest size, and no more.
    let public = Public::start_with(&net, dir.path(), |config| {
        config.request_bytes_max = LARGEST;
    })
    .await;
    let onion = public.onion.as_str();

    let mut silent = net.dial_apart(onion, 1).await.unwrap();
    tokio::io::AsyncWriteExt::write_all(&mut silent, &(LARGEST as u32).to_be_bytes())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    let hello = Request::open(Op::RegHello);
    let answered = tokio::time::timeout(Duration::from_secs(3), ask(&net, onion, 2, &hello)).await;
    assert!(matches!(answered, Ok(Reply::Challenge { .. })));
}

/// A mailbox that answers every request with the same refusal, and counts
/// connections and requests. It stands in for one that is full, or that has
/// dropped a registration.
struct Refuser {
    onion: String,
    connections: Arc<std::sync::atomic::AtomicU32>,
    requests: Arc<std::sync::atomic::AtomicU32>,
}

impl Refuser {
    fn start(net: &MemNet, refusal: Refusal) -> Self {
        let key = sc_tor::OnionKey::generate();
        let mut host = net.host("refuser", &key, &[]).unwrap();
        let connections = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let requests = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let (seen, asked) = (connections.clone(), requests.clone());
        tokio::spawn(async move {
            while let Ok(mut stream) = MemNet::accept(&mut host).await {
                seen.fetch_add(1, Ordering::SeqCst);
                let asked = asked.clone();
                tokio::spawn(async move {
                    let reply = Reply::Refused(refusal).to_bytes();
                    while read_packet(&mut stream).await.is_ok() {
                        asked.fetch_add(1, Ordering::SeqCst);
                        if write_packet(&mut stream, &reply).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });

        Self {
            onion: key.address(),
            connections,
            requests,
        }
    }
}

/// A mailbox that refuses a deposit will not change its mind in a moment.
/// The sender asks again less and less often: a full mailbox must not be
/// sent the same picture every few seconds by everyone who waits.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_deposit_is_tried_again_less_and_less_often() {
    let w = world();
    let public = Public::start(&w.net, w.dirs[2].path()).await;
    join(&w.b, &public.onion).await.unwrap();
    learn_mailboxes(&w.a, &w.b, w.bob, w.alice, 1).await;
    w.b.engine.stop().await;

    public.disk.store(95, Ordering::SeqCst);
    w.a.engine.send_text(w.bob, "no room").unwrap();
    // 1.5 s is 75 of the test's retry intervals.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(states(&w.a, w.bob), [MessageState::Waiting]);
    let lanes_used = w.net.lanes(&public.onion).len();

    // Room again, and a new message wakes the sender at once.
    public.disk.store(10, Ordering::SeqCst);
    w.a.engine.send_text(w.bob, "room again").unwrap();
    wait_for("both deposited", || {
        states(&w.a, w.bob) == [MessageState::Sent, MessageState::Sent]
    })
    .await;
    // Every try went over the connection kept for the box.
    assert_eq!(w.net.lanes(&public.onion).len(), lanes_used);

    // The same against a mailbox that counts: few tries in 75 intervals.
    let dir_c = tempfile::tempdir().unwrap();
    let c = Device::create(&w.net, dir_c.path());
    let refuser = Refuser::start(&w.net, Refusal::NoRoom);
    let (carol, alice_of_c) = register(&w.a, &c);
    c.engine.with_core(|core| {
        let tenant = sc_mailbox::TenantId([1; 16]);
        core.add_public_mailbox("full", &refuser.onion, tenant, [2; 32])
            .unwrap();
    });
    learn_mailboxes(&w.a, &c, carol, alice_of_c, 1).await;
    c.engine.stop().await;
    w.a.engine.send_text(carol, "refused").unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let tries = refuser.requests.load(Ordering::SeqCst);
    assert!((2..=10).contains(&tries), "{tries} tries");
}

/// A public mailbox that no longer knows the registration (the owner stayed
/// away too long) is asked again less and less often, not with a new
/// connection every few seconds.
#[tokio::test(flavor = "multi_thread")]
async fn a_mailbox_that_dropped_the_registration_is_not_hammered() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let b = Device::create(&net, dir.path());
    let refuser = Refuser::start(&net, Refusal::NotOwner);
    b.engine.with_core(|core| {
        let tenant = sc_mailbox::TenantId([1; 16]);
        core.add_public_mailbox("gone", &refuser.onion, tenant, [2; 32])
            .unwrap();
    });
    drop(b);
    net.lines().clear();

    // The watcher starts with the engine. 1.5 s is 75 retry intervals.
    let b = Device::reopen(&net, dir.path());
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let connections = refuser.connections.load(Ordering::SeqCst);
    assert!((2..=10).contains(&connections), "{connections} connections");
    assert_eq!(b.engine.mailboxes().len(), 1);
}

fn inbox(device: &Device) -> Inbox {
    device.engine.activity(None).inbox
}

/// A public mailbox that answers, and no longer knows the registration,
/// shows as lost, not as down. It stays so over the tries that follow: they
/// reach the mailbox and bring nothing back. Registering there again ends it.
/// 応答はするが、登録をもう知らない公開の預かり役は、不通ではなく「登録なし」と出る。その後の
/// 試行でも変わらない。届いても、登録は戻らない。登録し直すと、消える。
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_registration_shows_as_lost() {
    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let public = Public::start(&net, dirs[1].path()).await;
    let b = Device::create(&net, dirs[0].path());
    join(&b, &public.onion).await.unwrap();
    wait_for("watching", || inbox(&b) == Inbox::Watching).await;

    // To the mailbox, the owner has now stayed away for 37 days.
    net.advance(TENANT_IDLE_SECS);
    wait_for("lost is shown", || inbox(&b) == Inbox::Lost).await;
    assert_eq!(public.daemon.tenants(), 0);
    assert!(b.engine.is_mailbox_lost(0));

    let tried = net.tries(&public.onion);
    b.events.forget();
    wait_for("tried again", || net.tries(&public.onion) >= tried + 2).await;
    assert!(!b.events.saw(Event::Activity));
    assert_eq!(inbox(&b), Inbox::Lost);

    leave(&b, 0).await.unwrap();
    assert_eq!(inbox(&b), Inbox::NoMailbox);
    join(&b, &public.onion).await.unwrap();
    wait_for("watching again", || inbox(&b) == Inbox::Watching).await;
    assert!(!b.engine.is_mailbox_lost(0));
}

/// A mailbox that takes one connection, answers every request on it as one
/// that does not know the owner, and cannot be reached after that. Returns
/// its address.
fn forgetful_once(net: &MemNet) -> String {
    let key = sc_tor::OnionKey::generate();
    let mut host = net.host("forgetful", &key, &[]).unwrap();
    tokio::spawn(async move {
        let mut stream = MemNet::accept(&mut host).await.unwrap();
        drop(host);
        let reply = Reply::Refused(Refusal::NotOwner).to_bytes();
        while read_packet(&mut stream).await.is_ok() {
            if write_packet(&mut stream, &reply).await.is_err() {
                return;
            }
        }
    });

    key.address()
}

/// One such answer is enough: the owner is told at once, not after a second
/// try. And it stays told while the mailbox is out of reach.
/// その応答は 1 回で足りる。2 回目の試行を待たずに、持ち主に伝える。預かり役に届かなく
/// なっても、そのまま出す。
#[tokio::test(flavor = "multi_thread")]
async fn one_answer_shows_a_lost_registration() {
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let b = Device::create(&net, dir.path());
    // Stopped first: a watcher of this engine that saw the mailbox would
    // use up its one connection.
    // 先に止める。この窓口の見張りが預かり役に気づくと、1 本だけの接続を使ってしまう。
    b.engine.stop().await;
    let onion = forgetful_once(&net);
    b.engine.with_core(|core| {
        core.add_public_mailbox("gone", &onion, TenantId([1; 16]), [2; 32])
            .unwrap();
    });
    drop(b);
    net.lines().clear();

    let b = Device::reopen(&net, dir.path());
    wait_for("lost is shown", || inbox(&b) == Inbox::Lost).await;

    // Two tries that reach nothing would show as down.
    let tried = net.tries(&onion);
    wait_for("tried again", || net.tries(&onion) >= tried + 2).await;
    assert_eq!(inbox(&b), Inbox::Lost);
}

/// A public mailbox that is only out of reach shows as down, not as lost.
/// 届かないだけの公開の預かり役は、「登録なし」ではなく、不通と出る。
#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_public_mailbox_shows_as_down() {
    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let config = PublicConfig {
        settings: EASY,
        disk: Arc::new(|| 10),
        ..PublicConfig::new(dirs[1].path())
    };
    let daemon = PublicDaemon::open(net.clone(), dirs[1].path(), config).unwrap();
    let onion = daemon.onion();
    // A runtime of its own: stopping it ends the mailbox's connections too,
    // as the end of its process does.
    // 専用のランタイムで動かす。止めると、プロセスの終了と同じく、預かり役の接続も切れる。
    let process = tokio::runtime::Runtime::new().unwrap();
    process.spawn(async move { daemon.run().await });
    wait_for("public mailbox hosted", || net.is_hosted(&onion)).await;
    let b = Device::create(&net, dirs[0].path());
    join(&b, &onion).await.unwrap();
    wait_for("watching", || inbox(&b) == Inbox::Watching).await;

    process.shutdown_background();

    wait_for("down is shown", || inbox(&b) == Inbox::Down).await;
    assert!(!b.engine.is_mailbox_lost(0));
}

/// Storing a request takes the disk its time. Meanwhile the runtime's
/// worker must stay free for the other connections: here there is only one.
/// 要求の保存には、ディスクの時間がかかる。その間も、ランタイムのワーカーは、ほかの接続の
/// ために空いていなければならない。ここでは、ワーカーは 1 つだけ。
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_slow_disk_does_not_hold_up_the_runtime() {
    const SLOW: Duration = Duration::from_millis(400);
    const TICK: Duration = Duration::from_millis(10);
    const TICKS_AT_LEAST: u32 = 10;
    let net = MemNet::new();
    let dir = tempfile::tempdir().unwrap();
    let public = Public::start_with(&net, dir.path(), |config| {
        config.disk = Arc::new(|| {
            std::thread::sleep(SLOW);
            10
        });
    })
    .await;
    let ticks = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let ticking = ticks.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            ticking.fetch_add(1, Ordering::SeqCst);
        }
    });

    let put = Request::open(Op::Put {
        id: BoxId([7; 32]),
        blob: vec![0; BLOCK_LEN],
    });
    let before = ticks.load(Ordering::SeqCst);
    ask(&net, &public.onion, 1, &put).await;
    let during = ticks.load(Ordering::SeqCst) - before;

    assert!(during >= TICKS_AT_LEAST, "only {during} ticks");
}

const OPERATOR_SK: [u8; 32] = [21; 32];
const ELSEWHERE: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccc.onion";

fn put_list(dir: &Path, sk: &[u8; 32], serial: u64, mailboxes: &[(&str, Standing)]) {
    let listed = |(onion, standing): &(&str, Standing)| Listed {
        onion: (*onion).to_owned(),
        standing: *standing,
    };
    let directory = Directory {
        serial,
        mailboxes: mailboxes.iter().map(listed).collect(),
    };
    std::fs::write(dir.join(DIRECTORY_FILE), directory.sign(sk).unwrap()).unwrap();
}

fn official(device: &Device) -> Vec<(String, Standing)> {
    let list = device.engine.official_mailboxes();

    list.into_iter()
        .map(|own| (own.onion, own.standing))
        .collect()
}

async fn refresh(device: &Device) -> Result<(), Error> {
    let engine = device.engine.clone();

    tokio::task::spawn_blocking(move || engine.refresh_official_mailboxes())
        .await
        .unwrap()
}

/// The operator changes the list of public mailboxes without a new app
/// (spec 6.5.6): the phone takes a list signed by the operator's key that is
/// newer than the one it holds, and no other.
#[tokio::test(flavor = "multi_thread")]
async fn the_operators_list_reaches_the_phone_and_only_a_newer_signed_one() {
    let w = world();
    let dir = w.dirs[2].path();
    let public = Public::start(&w.net, dir).await;
    let onion = public.onion.clone();
    public.stop(&w.net).await;
    let trust = |core: &mut sc_engine::Core| {
        core.trust_operator_key(sc_crypto::sign_public(&OPERATOR_SK));
    };
    w.b.engine.with_core(trust);
    // Until a list comes, the ones shipped with the app, all open.
    let bundled = BUNDLED_PUBLIC_MAILBOXES.map(|onion| (onion.to_owned(), Standing::Open));
    assert_eq!(official(&w.b), bundled);

    // Learned on the owner's connection after registering.
    let first = [
        (onion.as_str(), Standing::Open),
        (ELSEWHERE, Standing::Open),
    ];
    put_list(dir, &OPERATOR_SK, 2, &first);
    let public = Public::start(&w.net, dir).await;
    join(&w.b, &onion).await.unwrap();
    let as_first = first.map(|(onion, standing)| (onion.to_owned(), standing));
    wait_for("list learned", || official(&w.b) == as_first).await;

    // Another key, and an older list of the right key: both are passed over.
    public.stop(&w.net).await;
    put_list(dir, &[22; 32], 9, &[(ELSEWHERE, Standing::Open)]);
    let public = Public::start(&w.net, dir).await;
    refresh(&w.b).await.unwrap();
    assert_eq!(official(&w.b), as_first);

    public.stop(&w.net).await;
    put_list(dir, &OPERATOR_SK, 1, &[(ELSEWHERE, Standing::Open)]);
    let public = Public::start(&w.net, dir).await;
    refresh(&w.b).await.unwrap();
    assert_eq!(official(&w.b), as_first);

    // A newer one replaces it: one mailbox closing, one gone.
    public.stop(&w.net).await;
    put_list(dir, &OPERATOR_SK, 3, &[(onion.as_str(), Standing::Closing)]);
    let _public = Public::start(&w.net, dir).await;
    refresh(&w.b).await.unwrap();
    assert_eq!(official(&w.b), [(onion.clone(), Standing::Closing)]);

    // It is kept over a restart of the app.
    w.b.engine.stop().await;
    drop(w.b);
    let b = Device::reopen(&w.net, w.dirs[1].path());
    b.engine.with_core(trust);
    assert_eq!(official(&b), [(onion, Standing::Closing)]);
}

/// The mailboxes shipped with the app are asked beside those of the list
/// held: a new version of the app can name new ones, whatever became of the
/// listed ones.
/// 持っている一覧の預かり役に加えて、同梱の預かり役にも尋ねる。一覧の預かり役がどうなって
/// いても、新しい版のアプリで、新しい預かり役を知らせられる。
#[tokio::test(flavor = "multi_thread")]
async fn the_bundled_mailboxes_are_asked_beside_the_list() {
    let net = MemNet::new();
    let dirs = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let device = Device::create(&net, dirs[0].path());
    let public = Public::start(&net, dirs[1].path()).await;
    // The list held names one mailbox, and none of the bundled ones.
    // 持っている一覧には 1 台だけ。同梱のものは載っていない。
    let held = Directory {
        serial: 2,
        mailboxes: vec![Listed {
            onion: public.onion.clone(),
            standing: Standing::Open,
        }],
    };
    let signed = held.sign(&OPERATOR_SK).unwrap();
    let keep = |core: &mut sc_engine::Core| {
        core.trust_operator_key(sc_crypto::sign_public(&OPERATOR_SK));
        core.keep_directory(&signed).unwrap()
    };
    assert!(device.engine.with_core(keep));
    let asked = || BUNDLED_PUBLIC_MAILBOXES.map(|onion| net.tries(onion));

    // The listed one answers: the bundled ones are asked all the same.
    // 一覧の 1 台が応答しても、同梱のものにも尋ねる。
    refresh(&device).await.unwrap();
    let first = asked();
    assert!(first.iter().all(|tries| *tries > 0), "{first:?}");

    // The listed one is gone: they are asked again.
    // 一覧の 1 台がなくなった。同梱のものに、もう一度尋ねる。
    public.stop(&net).await;
    assert!(refresh(&device).await.is_err());
    assert!(asked().iter().zip(first).all(|(now, before)| *now > before));
}
