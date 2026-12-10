//! Local mode (spec 18, 19): messages travel in envelopes handed from device
//! to device, with no network at all.
//! ローカルモード。メッセージは、端末から端末へ渡す封筒で運ぶ。ネットワークは使わない。

use std::sync::Arc;

use sc_e2e::{Device, Locked, MemNet, Party, meet, register, wait_for};
use sc_engine::{ChatKind, ContactId, Error, GroupState, MessageState};
use sc_store::Room;

// Longer than the wait before a new envelope is offered (spec 18.5).
// 新しい封筒を渡し始めるまでの待ち時間より長い。
const RELEASE: u64 = 21;
const DAY: u64 = 86_400;
// Spec 18.4 and 18.5: an envelope's size, what a device holds, and what one
// file may bring in ten minutes.
// 封筒の大きさ、端末が持てる数、1 つのファイルが 10 分に持ち込める数。
const ENVELOPE_LEN: usize = 1024;
const POUCH_MAX: u32 = 2000;
const FILE_MAX: u32 = 200;
const TAKE_WINDOW: u64 = 600;

struct Phones {
    net: MemNet,
    list: Vec<Device>,
    dirs: Vec<tempfile::TempDir>,
}

fn phones(count: usize) -> Phones {
    let net = MemNet::new();
    let dirs: Vec<_> = (0..count).map(|_| tempfile::tempdir().unwrap()).collect();
    let list = dirs
        .iter()
        .map(|dir| Device::create_local(&net, dir.path()))
        .collect();

    Phones { net, list, dirs }
}

impl Phones {
    fn now(&self) -> u64 {
        sc_engine::Net::now(&self.net)
    }

    /// Lets the new envelopes become ready, then lets two devices meet.
    fn meet(&self, a: usize, b: usize) {
        self.net.advance(RELEASE);
        meet(&self.list[a], &self.list[b], self.now());
    }
}

fn texts(device: &Device, chat: ContactId) -> Vec<String> {
    let messages = device.engine.messages(chat).unwrap();

    messages.into_iter().map(|message| message.text).collect()
}

fn states(device: &Device, chat: ContactId) -> Vec<MessageState> {
    let messages = device.engine.messages(chat).unwrap();

    messages.into_iter().map(|message| message.state).collect()
}

/// Waits until `device` has put what it wants to send into envelopes.
async fn sealed(device: &Device, envelopes: u32) {
    wait_for("envelopes are made", || {
        device.carried().status().sent >= envelopes
    })
    .await;
}

/// Waits until nothing waits to be put into envelopes any more.
async fn settled(device: &Device, contact: ContactId) {
    wait_for("nothing waits", || {
        device
            .engine
            .with_core(|core| core.queued(contact))
            .is_empty()
    })
    .await;
}

/// Lets the devices of `pairs` meet, again and again, until `check` holds.
/// One meeting can come too early: a report leaves the queue a moment
/// before its envelope is with the carrier.
/// `check` が成り立つまで、`pairs` の端末どうしを繰り返し会わせる。1 回では早すぎることがある。
/// 報告は、封筒が運び役に入る少し前に、送出待ちから消える。
async fn meet_until(p: &Phones, pairs: &[(usize, usize)], what: &str, check: impl Fn() -> bool) {
    wait_for(what, || {
        if check() {
            return true;
        }
        pairs.iter().for_each(|(a, b)| p.meet(*a, *b));

        false
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_and_its_reports_travel_in_envelopes() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    // The exchange leaves A's first empty message to carry. 交換の後、A の最初の空のメッセージを運ぶ。
    sealed(a, 1).await;
    p.meet(0, 1);
    wait_for("B may send", || b.engine.contacts().unwrap()[0].can_send).await;

    a.engine.send_text(bob, "hello").unwrap();
    assert_eq!(states(a, bob), [MessageState::Waiting]);
    sealed(a, 2).await;
    p.meet(0, 1);

    wait_for("B has it", || texts(b, alice) == ["hello"]).await;
    // Handed to a device: sent. Whether it arrived is not known yet.
    wait_for("A sees it left", || states(a, bob) == [MessageState::Sent]).await;

    // B's report goes back the same way, as an envelope like any other.
    settled(b, alice).await;
    meet_until(&p, &[(0, 1)], "A sees it arrived", || {
        states(a, bob) == [MessageState::Delivered]
    })
    .await;

    b.engine.mark_read(alice).unwrap();
    settled(b, alice).await;
    meet_until(&p, &[(0, 1)], "A sees it was read", || {
        states(a, bob) == [MessageState::Read]
    })
    .await;
}

/// In local mode a line is still here while its envelope waits for a device
/// to take it.
/// ローカルモードでは、封筒を受け取る端末を待っている間、文面はまだこの端末にある。
#[tokio::test(flavor = "multi_thread")]
async fn a_line_is_unsent_until_a_device_takes_it() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, _) = register(a, b);
    sealed(a, 1).await;
    assert!(!a.engine.activity(None).unsent);

    a.engine.send_text(bob, "hello").unwrap();
    sealed(a, 2).await;
    assert!(a.engine.activity(None).unsent);

    p.meet(0, 1);
    wait_for("it left", || !a.engine.activity(None).unsent).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_reaches_its_receiver_through_a_stranger() {
    let p = phones(3);
    let (a, b, carrier) = (&p.list[0], &p.list[1], &p.list[2]);
    let (bob, alice) = register(a, b);
    a.engine.send_text(bob, "over the crowd").unwrap();
    sealed(a, 2).await;

    // A and B never meet. A と B は会わない。
    p.meet(0, 2);
    assert!(carrier.engine.contacts().unwrap().is_empty());
    assert_eq!(carrier.carried().status().held, 2);
    assert_eq!(carrier.carried().status().ours, 0);
    p.meet(2, 1);

    wait_for("B has it", || texts(b, alice) == ["over the crowd"]).await;
    assert_eq!(b.carried().status().ours, 2);

    // The report comes back through the stranger as well.
    settled(b, alice).await;
    meet_until(&p, &[(1, 2), (2, 0)], "A sees it arrived", || {
        states(a, bob) == [MessageState::Delivered]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_text_takes_several_envelopes() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    let long = "長い文".repeat(sc_engine::TEXT_MAX_BYTES / 9);

    a.engine.send_text(bob, &long).unwrap();
    sealed(a, 7).await;
    p.meet(0, 1);

    wait_for("B has it", || texts(b, alice) == [long.clone()]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn local_mode_carries_short_voice_and_no_pictures() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    // Ten seconds of packed sound are about 7.7 kB. 10 秒の音声は、約 7.7 kB。
    let sound: Vec<u8> = (0..7_700).map(|i| (i % 251) as u8).collect();

    assert_eq!(a.engine.send_image(bob, &[1, 2, 3]), Err(Error::Mode));
    assert_eq!(a.engine.send_voice(bob, &sound, 11), Err(Error::Invalid));
    let id = a.engine.send_voice(bob, &sound, 10).unwrap();
    sealed(a, 10).await;
    p.meet(0, 1);

    wait_for("B has it", || b.engine.messages(alice).unwrap().len() == 1).await;
    let got = b.engine.messages(alice).unwrap().remove(0);
    assert_eq!((got.kind, got.seconds), (ChatKind::Voice, 10));
    assert_eq!(b.engine.media(alice, &got.id).unwrap(), sound);
    assert_eq!(a.engine.media(bob, &id).unwrap(), sound);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_needs_tor_is_refused() {
    let p = phones(1);
    let a = &p.list[0];

    assert_eq!(a.engine.invite_create().err(), Some(Error::Mode));
    assert_eq!(
        a.engine.invite_open("sc1:aaaa", "123456").err(),
        Some(Error::Mode)
    );
    assert_eq!(a.engine.pair_mailbox("m", "x").err(), Some(Error::Mode));
    assert_eq!(
        a.engine.add_public_mailbox("m", "x").err(),
        Some(Error::Mode)
    );
    assert_eq!(a.engine.remove_mailbox(0).err(), Some(Error::Mode));
}

#[tokio::test(flavor = "multi_thread")]
async fn envelopes_survive_a_restart_and_nothing_is_read_twice() {
    let mut p = phones(2);
    let (bob, alice) = register(&p.list[0], &p.list[1]);
    p.list[0].engine.send_text(bob, "once").unwrap();
    sealed(&p.list[0], 2).await;
    p.meet(0, 1);
    wait_for("B has it", || texts(&p.list[1], alice) == ["once"]).await;
    // B's report is an envelope too, once it is made. B の受領も、作られれば封筒になる。
    settled(&p.list[1], alice).await;
    wait_for("B's report is sealed", || {
        p.list[1].carried().status().sent == 1
    })
    .await;
    let held = p.list[1].carried().status();

    // The process ends: the carrier in memory is gone. プロセスが終わり、メモリー上の運び役は消える。
    let b = p.list.remove(1);
    b.engine.stop().await;
    drop(b);
    let b = Device::reopen_local(&p.net, p.dirs[1].path(), Arc::default());
    wait_for("envelopes are back", || {
        b.carried().status().held == held.held
    })
    .await;

    assert_eq!(b.carried().status().ours, held.ours);
    assert_eq!(texts(&b, alice), ["once"]);
    // It still gives them to others (spec 18.6). 引き続き、他の端末に渡す。
    let other_dir = tempfile::tempdir().unwrap();
    let other = Device::create_local(&p.net, other_dir.path());
    p.net.advance(RELEASE);
    meet(&b, &other, p.now());
    assert_eq!(other.carried().status().held, held.held);
}

/// B had no room when the envelope came. It is neither stored nor counted as
/// read; once there is room, both happen.
/// 封筒が届いたとき、B に空きがなかった。保存もせず、読んだことにもしない。空きができたら、
/// 両方を行う。
#[tokio::test(flavor = "multi_thread")]
async fn an_envelope_that_was_not_stored_is_not_read_yet() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    // Long enough to need new pages in the store. 保存に新しいページが要る長さ。
    let long = "x".repeat(sc_engine::TEXT_MAX_BYTES);
    a.engine.send_text(bob, &long).unwrap();
    sealed(a, 7).await;

    let room = |room| b.engine.with_core(|core| core.store_mut().set_room(room));
    room(Room::Full).unwrap();
    p.meet(0, 1);
    assert!(texts(b, alice).is_empty());
    room(Room::Free).unwrap();

    // Nothing new comes at this meeting: B still has the envelope.
    // この出会いでは、新しいものは届かない。B は、封筒をまだ持っている。
    p.meet(0, 1);
    wait_for("B has it", || texts(b, alice) == [long.clone()]).await;
    let stored = || b.engine.with_core(|core| core.local_kept().unwrap().len());
    wait_for("all are stored", || {
        stored() as u32 == b.carried().status().held
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_device_goes_on_carrying() {
    let mut p = phones(2);
    let (bob, alice) = register(&p.list[0], &p.list[1]);
    // B locks: the engine and its keys go, the carrier stays. B が施錠する。窓口と鍵は消え、運び役は残る。
    let b = p.list.remove(1);
    b.engine.stop().await;
    let carrier = b.carrier.clone();
    drop(b);
    p.list[0]
        .engine
        .send_text(bob, "while you were locked")
        .unwrap();
    sealed(&p.list[0], 2).await;

    p.net.advance(RELEASE);
    let locked = Locked(carrier.clone());
    meet(&p.list[0], &locked, p.now());
    wait_for("A sees it left", || {
        states(&p.list[0], bob) == [MessageState::Sent]
    })
    .await;
    // Locked, B cannot tell that they are for it. 施錠中の B には、自分宛てだと分からない。
    assert_eq!(locked.0.lock().unwrap().status().ours, 0);

    let b = Device::reopen_local(&p.net, p.dirs[1].path(), carrier);
    wait_for("B has it after unlocking", || {
        texts(&b, alice) == ["while you were locked"]
    })
    .await;
    // The envelopes are read first and marked a moment later.
    // 封筒は、先に読まれ、少し後に印が付く。
    wait_for("B knows they were for it", || {
        b.carried().status().ours == 2
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_stays_with_the_mode_it_was_sent_in() {
    let net = MemNet::new();
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let a = Device::create(&net, dirs[0].path());
    let b = Device::create(&net, dirs[1].path());
    let (bob, _) = register(&a, &b);
    // Queued for Tor; B is not reachable. Tor 向けに送出待ち。B には届かない。
    b.engine.stop().await;
    drop(b);
    a.engine.send_text(bob, "by tor").unwrap();
    let waiting = a.engine.with_core(|core| core.queued(bob)).len();
    a.engine.stop().await;
    drop(a);

    let a = Device::reopen_local(&net, dirs[0].path(), Arc::default());
    a.engine.send_text(bob, "by hand").unwrap();
    wait_for("the local one is sealed", || a.carried().status().sent == 1).await;
    // Only the message sent in local mode became an envelope.
    a.engine.sync_now();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(a.carried().status().sent, 1);
    a.engine.stop().await;
    drop(a);

    // Back on Tor, only what was sent there waits to leave.
    let a = Device::reopen(&net, dirs[0].path());
    assert_eq!(a.engine.with_core(|core| core.queued(bob)).len(), waiting);
    assert_eq!(texts(&a, bob), ["by tor", "by hand"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_envelope_nobody_took_is_made_again() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    a.engine.send_text(bob, "late").unwrap();
    sealed(a, 2).await;
    let first = a.carried().envelopes();

    // A day alone: the envelopes are too old to be recognised. 1 日、誰にも会わない。
    // New ones may be made at once, so the old ones are looked for, not an
    // empty carrier.
    // すぐ新しい封筒ができることがある。運び役が空になることではなく、古い封筒がないことを確かめる。
    p.net.advance(DAY + 1);
    a.engine.sync_now();
    wait_for("old envelopes go", || {
        let held = a.carried().envelopes();

        held.iter().all(|envelope| !first.contains(envelope))
    })
    .await;
    assert_eq!(states(a, bob), [MessageState::Waiting]);
    a.engine.sync_now();
    sealed(a, 2).await;

    p.meet(0, 1);
    wait_for("B has it", || texts(b, alice) == ["late"]).await;
}

/// A file of `count` envelopes nobody here can read (spec 19), numbered
/// from `first`.
/// この端末の誰にも読めない封筒 `count` 通のファイル。番号は `first` から。
fn strays(first: u32, count: u16) -> Vec<u8> {
    let mut file = b"SC1X\x01".to_vec();
    file.extend_from_slice(&count.to_be_bytes());
    for n in first..first + u32::from(count) {
        let mut envelope = [0u8; ENVELOPE_LEN];
        envelope[..4].copy_from_slice(&n.to_be_bytes());
        file.extend_from_slice(&envelope);
    }

    file
}

/// Flooding a device pushes out its own envelopes like any others (spec
/// 18.6); the message they held is not lost.
/// 端末に封筒を大量に送り付けると、その端末自身の封筒も、ほかと同じに押し出される。
/// 中のメッセージは失われない。
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_pushes_out_an_own_envelope_and_it_is_made_again() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    a.engine.send_text(bob, "kept").unwrap();
    sealed(a, 2).await;
    let first = a.carried().envelopes();
    // Later than the own ones: among equally old ones the id decides.
    // 自分の封筒より後にする。同じ古さなら、番号で決まる。
    p.net.advance(1);

    for file in 0..POUCH_MAX / FILE_MAX {
        let read = a.engine.local_import(&strays(file * 1000, FILE_MAX as u16));
        assert_eq!(read.unwrap().stored, FILE_MAX);
        p.net.advance(TAKE_WINDOW + 1);
    }
    wait_for("own envelopes are pushed out", || {
        let held = a.carried().envelopes();

        held.iter().all(|envelope| !first.contains(envelope))
    })
    .await;

    a.engine.sync_now();
    sealed(a, 1).await;
    // One meeting hands over 200 at most: the new one comes in its turn.
    // 1 回の出会いで渡るのは 200 通まで。新しい封筒は、順番が来たときに渡る。
    meet_until(&p, &[(0, 1)], "B has it", || texts(b, alice) == ["kept"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_carries_the_envelopes() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    a.engine.send_text(bob, "on a memory stick").unwrap();
    sealed(a, 2).await;

    let file = a.carried().export();
    let read = b.engine.local_import(&file).unwrap();

    assert_eq!(
        (read.read, read.known, read.stored, read.ours),
        (2, 0, 2, 2)
    );
    wait_for("B has it", || texts(b, alice) == ["on a memory stick"]).await;
    assert_eq!(b.engine.local_import(&file).unwrap().known, 2);
    assert_eq!(b.engine.local_import(b"junk").err(), Some(Error::Invalid));
}

// A file of no envelopes, written by the next version (spec 19).
// 次の版が書いた、封筒のないファイル。
const NEWER_FILE: &[u8] = b"SC1X\x02\x00\x00";

/// A file a newer version wrote is told apart from one that is broken, so
/// the app can ask for an update (spec 10).
/// 新しい版が書いたファイルを、壊れたファイルと区別する。アプリが更新を促せるようにする。
#[tokio::test(flavor = "multi_thread")]
async fn a_file_of_a_newer_version_is_told_apart() {
    let p = phones(1);

    let read = p.list[0].engine.local_import(NEWER_FILE);
    assert_eq!(read.err(), Some(Error::Newer));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_forms_and_talks_in_local_mode() {
    let p = phones(3);
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    let (a_c, c_a) = register(a, c);
    let (b_c, c_b) = register(b, c);
    // Everyone meets everyone, a few times over. 全員が全員と、何度か会う。
    let mingle = |rounds: usize| {
        for _ in 0..rounds {
            p.meet(0, 2);
            p.meet(1, 2);
            p.meet(0, 1);
        }
    };
    let quiet = || async {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    };

    let at_c = c.engine.group_create("team", &[c_a, c_b]).unwrap();
    for _ in 0..3 {
        quiet().await;
        mingle(1);
    }
    wait_for("A and B are asked", || {
        a.engine.groups().unwrap().len() == 1 && b.engine.groups().unwrap().len() == 1
    })
    .await;
    let at_a = a.engine.groups().unwrap()[0].chat;
    let at_b = b.engine.groups().unwrap()[0].chat;
    a.engine.group_accept(at_a).unwrap();
    b.engine.group_accept(at_b).unwrap();
    assert_eq!(a.engine.groups().unwrap()[0].state, GroupState::Joined);

    // The creator's introductions travel in envelopes too (spec 18.7).
    for _ in 0..6 {
        quiet().await;
        mingle(1);
    }
    wait_for("A and B found each other", || {
        let found = |device: &Device| device.engine.groups().unwrap()[0].reachable == 2;
        found(a) && found(b)
    })
    .await;

    a.engine.group_send_text(at_a, "hello, all").unwrap();
    for _ in 0..2 {
        quiet().await;
        mingle(1);
    }
    wait_for("B and C have it", || {
        texts(b, at_b) == ["hello, all"] && texts(c, at_c) == ["hello, all"]
    })
    .await;
    let _ = (a_c, b_c);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_carrier_only_party_is_a_party() {
    // The helper types stay usable by other tests. 補助の型を、他の試験からも使えるようにしておく。
    fn takes(_: &dyn Party) {}
    let p = phones(1);
    takes(&p.list[0]);
    takes(&Locked(Arc::default()));
}

/// Local mode collects from no mailbox (spec 18.1): a device that owns one
/// must not show "connecting to the mailbox" for good.
/// ローカルモードは、預かり役から受け取らない。預かり役を持つ端末が、「預かり役機器接続中」を
/// 出し続けてはならない。
#[tokio::test(flavor = "multi_thread")]
async fn local_mode_does_not_wait_for_a_mailbox() {
    let net = MemNet::new();
    let dirs = [(); 3].map(|()| tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs[0].path());
    let b = Device::create(&net, dirs[1].path());
    let (bob, _alice) = register(&a, &b);
    let daemon = sc_mailboxd::Daemon::open(net.clone(), dirs[2].path()).unwrap();
    let daemon = Arc::new(daemon.with_grace(std::time::Duration::ZERO));
    let qr = daemon.begin_pairing().unwrap().to_text();
    let runner = daemon.clone();
    let _running = tokio::spawn(async move { runner.run().await });
    wait_for("mailbox hosted", || net.is_hosted(&daemon.onion())).await;
    let pairing = a.engine.clone();
    tokio::task::spawn_blocking(move || pairing.pair_mailbox("home pc", &qr))
        .await
        .unwrap()
        .unwrap();
    a.engine.stop().await;
    drop(a);

    let a = Device::reopen_local(&net, dirs[0].path(), Arc::default());

    assert_eq!(a.engine.own_mailboxes().len(), 1);
    assert_eq!(
        a.engine.activity(Some(bob)).inbox,
        sc_engine::Inbox::NoMailbox
    );
}
