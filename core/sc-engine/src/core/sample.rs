//! Writes a sample of everything this version stores. `tests/stored.rs`
//! reads the samples of the released versions: a later version that cannot
//! read one of them fails there.
//! この版が保存するもの全ての見本を書く。`tests/stored.rs` が、公開した版の見本を読む。
//! 読めなくなった版は、そこで落ちる。
//!
//! ```text
//!  write_the_sample (by hand, once per released version)
//!     owner + made-up peers ──▶ tests/fixtures/<FOLDER>/store/{boot, data.db}
//!                               tests/fixtures/<FOLDER>/arriving/{bravo, echo}
//!                                        │
//!  tests/stored.rs (every run) ◀─────────┘ copies, opens, compares
//! ```

use std::fs;
use std::path::Path;

use sc_crypto::{PwCost, Secret};
use sc_mailbox::{Directory, Listed, PairAuth, Standing, TenantId};
use sc_proto::{Body, VERSION};
use sc_ratchet::{MAX_SKIP, Ratchet};
use sc_store::{Platform, PlatformError, Setup};
use sc_tor::{AuthKey, Carried, OnionKey};

use super::{ContactId, Core, Mode, Receipts, SendTiming, control};
use crate::carrier::Carrier;
use crate::records::{IntroPart, Place, Queued, Route, Verify};

// The version the sample is of. `tests/stored.rs` names the same folders.
// 見本の版。`tests/stored.rs` も、同じフォルダーを指す。
const FOLDER: &str = "v0_1";
const STORE: &str = "store";
// Messages that reach the owner only after the sample was taken.
// 見本を取った後で、持ち主に届くメッセージ。
const ARRIVING: &str = "arriving";

// What `tests/stored.rs` opens the sample with, and looks for in it.
// `tests/stored.rs` が見本を開くときに使う値と、その中に探す値。
const NOW: u64 = 1_800_000_000;
const PASSCODE: &[u8] = b"24681357";
const PANIC_PIN: &[u8] = b"97531086";
const HARDWARE_KEY: [u8; 32] = [0x5c; 32];
const OPERATOR_SK: [u8; 32] = [0x21; 32];
const WIPE_DAYS: u8 = 14;
const DELAY_SECS: u32 = 600;
const BRIDGE: &[u8] = b"obfs4 192.0.2.1:443 0123456789ABCDEF0123456789ABCDEF01234567 \
cert=c2FtcGxlIG9ubHksIG5vdCBhIHJlYWwgYnJpZGdl iat-mode=0";
const PICTURE: [u8; 300] = [0xa5; 300];
const VOICE: [u8; 200] = [0x3c; 200];
const VOICE_SECS: u16 = 3;
const DESCRIPTOR: [u8; 48] = [0xd5; 48];
const OWN_GROUP: &str = "own group";
const JOINED_GROUP: &str = "joined group";
const ASKED_GROUP: &str = "asked group";
const OFFER_NOTE: &str = "meet delta";
const AFTER_TEXT: &str = "after the sample";

const COST: PwCost = PwCost {
    mem_kib: 64,
    passes: 1,
    lanes: 1,
};
// A message is a map; its version follows the map head and the key 1.
// メッセージは map。版は、map の先頭とキー 1 の次にある。
const VERSION_AT: usize = 2;
const SETTLE_ROUNDS: usize = 20;

/// A keystore whose hardware key is fixed, so the sample opens anywhere.
/// ハードウェアの鍵が固定の鍵保管庫。見本を、どの機械でも開けるようにする。
struct Hardware;

impl Platform for Hardware {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        sc_crypto::seal(&Secret::new(HARDWARE_KEY), b"hwk", plain).map_err(|_| PlatformError)
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        sc_crypto::open(&Secret::new(HARDWARE_KEY), b"hwk", sealed).map_err(|_| PlatformError)
    }

    fn fail_count(&self) -> Result<u32, PlatformError> {
        Ok(0)
    }

    fn set_fail_count(&self, _: u32) -> Result<(), PlatformError> {
        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        Ok(())
    }
}

fn core_in(dir: &Path) -> Core {
    let setup = Setup {
        passcode: PASSCODE,
        panic_pin: None,
        bridge: b"",
        wipe_days: 7,
        now: NOW,
        cost: COST,
    };
    let store = sc_store::create(&Hardware, dir, &setup).unwrap();

    Core::new(store).unwrap()
}

/// A made-up device the owner talks to. 持ち主の相手をする、架空の端末。
struct Peer {
    core: Core,
    _dir: tempfile::TempDir,
}

fn peer() -> Peer {
    let dir = tempfile::tempdir().unwrap();

    Peer {
        core: core_in(dir.path()),
        _dir: dir,
    }
}

/// Runs to its end the key exchange that `a` began with `kx0`.
/// `a` が `kx0` で始めた鍵交換を、最後まで進める。
fn exchange(a: &mut Core, b: &mut Core, kx0: Vec<u8>) {
    let (mut to_a, mut to_b) = (Vec::new(), vec![kx0]);
    while !to_a.is_empty() || !to_b.is_empty() {
        for message in std::mem::take(&mut to_b) {
            to_a.extend(b.kx_receive(&message, NOW).unwrap().send);
        }
        for message in std::mem::take(&mut to_a) {
            to_b.extend(a.kx_receive(&message, NOW).unwrap().send);
        }
    }
}

/// Registers two cores face to face, `a` starting. Returns `a`'s contact
/// for `b` and `b`'s for `a`.
/// 2 つの中心部分を、対面で互いに登録する。始めるのは `a`。`a` から見た `b` と、`b` から
/// 見た `a` を返す。
fn register(a: &mut Core, b: &mut Core, b_name: &str, a_name: &str) -> (ContactId, ContactId) {
    let (digits, kx0) = a.kx_start_a(NOW).unwrap();
    b.kx_start_b(&digits).unwrap();
    exchange(a, b, kx0);

    (a.kx_confirm(b_name).unwrap(), b.kx_confirm(a_name).unwrap())
}

/// Hands `to` everything `from` has waiting for it, as a link does. True
/// when something went over.
/// `from` が `to` 宛てに持っているものを、リンクと同じように全て渡す。何か渡したら真。
fn hand_over(from: &mut Core, to: ContactId, other: &mut Core, back: ContactId) -> bool {
    let ids = from.queued(to);
    for id in &ids {
        let Some(out) = from.outgoing(to, id) else {
            continue;
        };
        other.receive(back, &out.ciphertext, NOW).unwrap();
        from.mark_sent(to, id).unwrap();
    }

    !ids.is_empty()
}

/// Lets `a` and `b` talk until neither has more to say. `b_at_a` is `a`'s
/// contact for `b`, `a_at_b` the other way round.
/// どちらも送るものがなくなるまで、`a` と `b` にやり取りさせる。`b_at_a` は `a` から見た
/// `b`、`a_at_b` はその逆。
fn settle(a: &mut Core, b_at_a: ContactId, b: &mut Core, a_at_b: ContactId) {
    for _ in 0..SETTLE_ROUNDS {
        let forth = hand_over(a, b_at_a, b, a_at_b);
        let back = hand_over(b, a_at_b, a, b_at_a);
        if !forth && !back {
            return;
        }
    }
    panic!("the two never fall silent");
}

/// The one ciphertext `from` has waiting for `to`.
/// `from` が `to` 宛てに持っている、ただ 1 つの暗号文。
fn only_queued(from: &Core, to: ContactId) -> Vec<u8> {
    let ids = from.queued(to);
    assert_eq!(ids.len(), 1);

    from.outgoing(to, &ids[0]).unwrap().ciphertext
}

fn group_named(core: &Core, name: &str) -> ContactId {
    let groups = core.groups().unwrap();

    groups.iter().find(|group| group.name == name).unwrap().chat
}

fn offer_noted(core: &Core, note: &str) -> sc_proto::IntroId {
    let offers = core.intro_offers();

    offers.iter().find(|offer| offer.note == note).unwrap().id
}

/// Copies the files of `from` into the new folder `to`.
/// `from` のファイルを、新しいフォルダー `to` に写す。
fn copy_files(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
}

/// The owner of the sample and bravo, the contact it talks with.
/// 見本の持ち主と、やり取りの相手の bravo。
struct Scene {
    owner: Core,
    bravo: Peer,
    /// bravo at the owner. 持ち主から見た bravo。
    b: ContactId,
    /// The owner at bravo. bravo から見た持ち主。
    a_at_b: ContactId,
    /// At bravo, one the owner does not know. bravo から見た、持ち主の知らない相手。
    delta: ContactId,
}

impl Scene {
    fn talk(&mut self) {
        settle(&mut self.owner, self.b, &mut self.bravo.core, self.a_at_b);
    }
}

/// Run by hand, once, when the sample of a NEW version is added, with
/// `FOLDER` set to its name: `cargo test -p sc-engine --lib sample --
/// --ignored`. A folder that exists is never written again: what a released
/// version stored does not change.
/// 新しい版の見本を足すときに、`FOLDER` をその版の名前にして、手で 1 回だけ動かす。既にある
/// フォルダーには、二度と書かない。公開した版が保存したものは、変わらない。
#[test]
#[ignore = "writes tests/fixtures; read the comment first"]
fn write_the_sample() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(FOLDER);
    assert!(!folder.exists(), "{FOLDER} is written already");
    // Made elsewhere, so that a run that fails leaves no folder behind.
    // 別の場所で作る。途中で失敗しても、フォルダーが残らない。
    let made = tempfile::tempdir().unwrap();

    let mut owner = core_in(&made.path().join(STORE));
    let (mut bravo, mut echo) = (peer(), peer());
    let (b, a_at_b) = register(&mut owner, &mut bravo.core, "bravo", "alpha");
    let (c, _) = register(&mut owner, &mut peer().core, "charlie", "alpha");
    // The owner answers here, and echo's first message is still on its way:
    // what the owner has for echo is held back.
    // ここでは持ち主が応答側。echo の最初の 1 通は、まだ届いていない。echo 宛ては、待たされる。
    let (a_at_e, e) = register(&mut echo.core, &mut owner, "alpha", "echo");
    let (delta, _) = register(&mut bravo.core, &mut peer().core, "delta", "bravo");
    let mut scene = Scene {
        owner,
        bravo,
        b,
        a_at_b,
        delta,
    };
    scene.talk();

    mailboxes(&mut scene);
    direct_lines(&mut scene, c);
    groups(&mut scene, c);
    let golf = introductions(&mut scene);
    let hotel = remote_contact(&mut scene.owner);
    removed_contact(&mut scene.owner);
    scene.owner.invite_create(NOW).unwrap();
    tor_leftovers(&mut scene.owner, b);
    local_mode(&mut scene.owner, c);
    let after = newer_version(&mut scene);
    settings(&mut scene.owner);

    let contacts = Contacts {
        b,
        c,
        e,
        golf,
        hotel,
    };
    check_all_is_there(&scene.owner, &contacts);
    let arriving = made.path().join(ARRIVING);
    fs::create_dir(&arriving).unwrap();
    fs::write(arriving.join("bravo"), after).unwrap();
    fs::write(arriving.join("echo"), only_queued(&echo.core, a_at_e)).unwrap();
    // Closes the database before it is copied. 写す前に、データベースを閉じる。
    drop(scene);
    for part in [STORE, ARRIVING] {
        copy_files(&made.path().join(part), &folder.join(part));
    }
}

/// A personal and a public mailbox for the owner, and two for bravo that
/// the owner hears of.
/// 持ち主の、自分用と公開の預かり役。bravo にも 2 つ持たせ、持ち主に伝わるようにする。
fn mailboxes(scene: &mut Scene) {
    let pair_key = AuthKey::generate();
    let pair_auth = PairAuth {
        secret: pair_key.to_bytes(),
        public: pair_key.public(),
    };
    for core in [&mut scene.owner, &mut scene.bravo.core] {
        let onion = OnionKey::generate().address();
        let qr = sc_mailbox::Mailbox::new()
            .begin_pairing(&onion, &pair_auth, NOW)
            .unwrap();
        core.add_mailbox("home", &qr, &AuthKey::generate(), [0x11; 32])
            .unwrap();
        let onion = OnionKey::generate().address();
        core.add_public_mailbox("public", &onion, TenantId([0x22; 16]), [0x33; 32])
            .unwrap();
    }

    // As the watcher does: the boxes are told, and a request is signed.
    // 見張りと同じように、箱を伝え、要求に署名する。
    for index in 0..2 {
        scene.owner.registration(index, NOW).unwrap();
        let (_, _, mut key) = scene.owner.mailbox_owner(index, NOW).unwrap();
        key.sign(sc_mailbox::Op::List { ids: Vec::new() });
        scene.owner.save_mailbox_counter(index, &key).unwrap();
    }
    scene.talk();
}

/// Lines with one contact, in every state. bravo takes them; charlie is
/// away and has no mailbox, so what is for it waits.
/// 1 対 1 の行。全ての状態。bravo は受け取る。charlie は不在で預かり役もないので、charlie
/// 宛ては待つ。
fn direct_lines(scene: &mut Scene, charlie: ContactId) {
    let (b, a_at_b) = (scene.b, scene.a_at_b);
    scene.owner.send_text(b, "read by bravo", NOW).unwrap();
    let bravo = &mut scene.bravo.core;
    bravo.send_text(a_at_b, "seen by alpha", NOW).unwrap();
    scene.talk();
    scene.bravo.core.mark_read(a_at_b, NOW).unwrap();
    scene.owner.mark_read(b, NOW).unwrap();
    scene.talk();

    let owner = &mut scene.owner;
    owner.send_text(b, "delivered to bravo", NOW).unwrap();
    owner.send_voice(b, &VOICE, VOICE_SECS, NOW).unwrap();
    let bravo = &mut scene.bravo.core;
    bravo.send_text(a_at_b, "unread from bravo", NOW).unwrap();
    bravo.send_image(a_at_b, &PICTURE, NOW).unwrap();
    scene.talk();
    // Left the device, and bravo does not have it: as at a mailbox.
    // 端末を出たが、bravo には届いていない。預かり役にある状態。
    let owner = &mut scene.owner;
    let sent = owner.send_text(b, "sent to bravo", NOW).unwrap();
    owner.mark_sent(b, &sent).unwrap();

    let late = owner.send_text(charlie, "waiting for charlie", NOW);
    owner
        .set_leaves_at(&late.unwrap(), NOW + u64::from(DELAY_SECS))
        .unwrap();
    owner.send_voice(charlie, &VOICE, VOICE_SECS, NOW).unwrap();
}

/// One of the owner's with a line for two receivers, one it joined and saw
/// grow, one it has not answered.
/// 持ち主が作り、受け手 2 人の行があるもの。参加した後で 1 人増えたもの。まだ答えていない
/// もの。
fn groups(scene: &mut Scene, charlie: ContactId) {
    let (b, a_at_b, delta) = (scene.b, scene.a_at_b, scene.delta);
    let own = scene.owner.group_create(OWN_GROUP, &[b, charlie], NOW);
    scene.talk();
    let at_bravo = group_named(&scene.bravo.core, OWN_GROUP);
    scene.bravo.core.group_accept(at_bravo).unwrap();
    scene.talk();
    let owner = &mut scene.owner;
    owner.group_send_text(own.unwrap(), "to both", NOW).unwrap();
    let bravo = &mut scene.bravo.core;
    bravo.group_send_text(at_bravo, "from bravo", NOW).unwrap();
    scene.talk();

    let bravo = &mut scene.bravo.core;
    let joined = bravo.group_create(JOINED_GROUP, &[a_at_b], NOW).unwrap();
    bravo
        .group_create(ASKED_GROUP, &[a_at_b, delta], NOW)
        .unwrap();
    scene.talk();
    let at_owner = group_named(&scene.owner, JOINED_GROUP);
    scene.owner.group_accept(at_owner).unwrap();
    scene.talk();
    let bravo = &mut scene.bravo.core;
    bravo.group_send_text(joined, "in joined", NOW).unwrap();
    bravo.group_add(joined, delta, NOW).unwrap();
    scene.talk();
}

/// bravo introduces three of its contacts: the owner leaves one unanswered,
/// agrees to one whose other side stays silent, and one is done. Returns
/// the contact that came of the last.
/// bravo が、自分の連絡先 3 人を紹介する。持ち主は、1 つには答えず、1 つは承諾したが相手が
/// 黙ったまま、1 つは済んだ。最後の紹介でできた連絡先を返す。
fn introductions(scene: &mut Scene) -> ContactId {
    let (a_at_b, delta) = (scene.a_at_b, scene.delta);
    let mut golf = peer();
    let bravo = &mut scene.bravo.core;
    let (foxtrot, _) = register(bravo, &mut peer().core, "foxtrot", "bravo");
    let (g_at_b, b_at_g) = register(bravo, &mut golf.core, "golf", "bravo");
    bravo.introduce(a_at_b, delta, OFFER_NOTE, NOW).unwrap();
    bravo
        .introduce(a_at_b, foxtrot, "meet foxtrot", NOW)
        .unwrap();
    bravo.introduce(a_at_b, g_at_b, "meet golf", NOW).unwrap();
    scene.talk();
    settle(&mut scene.bravo.core, g_at_b, &mut golf.core, b_at_g);

    let owner = &mut scene.owner;
    let offer = offer_noted(owner, "meet foxtrot");
    owner.intro_accept(&offer, "foxtrot").unwrap();
    let offer = offer_noted(owner, "meet golf");
    owner.intro_accept(&offer, "golf").unwrap();
    let offer = offer_noted(&golf.core, "meet golf");
    golf.core.intro_accept(&offer, "alpha").unwrap();
    // bravo passes on what the two send each other. 2 人が送り合うものを、bravo が取り次ぐ。
    for _ in 0..SETTLE_ROUNDS {
        scene.talk();
        settle(&mut scene.bravo.core, g_at_b, &mut golf.core, b_at_g);
    }

    let contacts = scene.owner.contacts().unwrap();
    contacts.iter().find(|c| c.label == "golf").unwrap().id
}

/// A contact made from afar with an invitation. More of its messages are
/// missing than can be skipped, so nothing from it can be read any more.
/// 招待で、離れたまま登録した連絡先。飛ばせる数より多くのメッセージが欠けていて、もう何も
/// 読めない。
fn remote_contact(owner: &mut Core) -> ContactId {
    let mut hotel = peer();
    let invite = owner.invite_create(NOW).unwrap();
    let opened = hotel.core.invite_open(&invite.text, &invite.digits, NOW);
    opened.unwrap();
    let kx0 = owner.invite_answer(&invite.id).unwrap();
    exchange(owner, &mut hotel.core, kx0);
    let h = owner.kx_confirm("hotel").unwrap();
    let a_at_h = hotel.core.kx_confirm("alpha").unwrap();
    settle(owner, h, &mut hotel.core, a_at_h);

    let at_hotel = &hotel.core.contacts[&a_at_h];
    let mut ratchet = Ratchet::from_bytes(&at_hotel.ratchet).unwrap();
    let plain = control(Body::Text("lost".into())).unwrap().to_bytes();
    let mut far = Vec::new();
    for _ in 0..MAX_SKIP + 2 {
        far = ratchet.encrypt(&plain).unwrap();
    }
    owner.receive(h, &far, NOW).unwrap();

    h
}

/// A contact deleted after the mailboxes knew of it: they are still to be
/// told to drop its key and its boxes.
/// 預かり役が知った後で削除した連絡先。鍵と箱の取り消しは、まだ預かり役に伝えていない。
fn removed_contact(owner: &mut Core) {
    let (india, _) = register(owner, &mut peer().core, "india", "alpha");
    for index in 0..2 {
        owner.registration(index, NOW).unwrap();
    }
    owner.delete_contact(india, NOW).unwrap();
}

/// What only Tor and the operator's list leave behind.
/// Tor と、運営者の一覧だけが残すもの。
fn tor_leftovers(owner: &mut Core, bravo: ContactId) {
    let carried = Carried {
        name: "sample".into(),
        bytes: vec![7; 40],
    };
    owner.keep_carried(bravo, &[carried]).unwrap();
    let onion = owner.mailbox_list()[1].onion.clone();
    owner.keep_descriptor(&onion, DESCRIPTOR.to_vec()).unwrap();

    let listed = |standing| Listed {
        onion: OnionKey::generate().address(),
        standing,
    };
    let directory = Directory {
        serial: 7,
        mailboxes: vec![listed(Standing::Open), listed(Standing::Closing)],
    };
    let signed = directory.sign(&OPERATOR_SK).unwrap();
    owner.trust_operator_key(sc_crypto::sign_public(&OPERATOR_SK));
    assert!(owner.keep_directory(&signed).unwrap());
}

/// One message sent in local mode, sealed into envelopes that the device
/// carries.
/// ローカルモードで送った 1 通。封筒にして、端末が運んでいる。
fn local_mode(owner: &mut Core, charlie: ContactId) {
    owner.set_mode(Mode::Local);
    owner.tick(NOW).unwrap();
    owner.send_text(charlie, "by hand", NOW).unwrap();
    let envelopes = owner.local_seal(NOW).unwrap();
    let mut carrier = Carrier::default();
    carrier.add_sent(envelopes, NOW).unwrap();
    let unsaved = carrier.drain();
    owner.local_keep(&unsaved.stored, &unsaved.removed).unwrap();
    owner.set_mode(Mode::Internet);
}

/// bravo's app is newer than this one: its last message cannot be read.
/// Returns the one bravo sent before it, which is still on its way.
/// bravo のアプリは、これより新しい。最後の 1 通は、読めない。その前に bravo が送り、
/// まだ届いていない 1 通を返す。
fn newer_version(scene: &mut Scene) -> Vec<u8> {
    let (bravo, a_at_b) = (&mut scene.bravo.core, scene.a_at_b);
    bravo.send_text(a_at_b, AFTER_TEXT, NOW).unwrap();
    let on_its_way = only_queued(bravo, a_at_b);

    let mut newer = control(Body::Text("from the future".into()))
        .unwrap()
        .to_bytes();
    newer[VERSION_AT] = VERSION + 1;
    let mut ratchet = Ratchet::from_bytes(&bravo.contacts[&a_at_b].ratchet).unwrap();
    let ciphertext = ratchet.encrypt(&newer).unwrap();
    scene.owner.receive(scene.b, &ciphertext, NOW).unwrap();

    on_its_way
}

fn settings(owner: &mut Core) {
    // Stamps what is held back. 待たせているものに、時刻を入れる。
    owner.tick(NOW).unwrap();
    owner.set_receipts(Receipts::Withheld).unwrap();
    owner
        .set_send_timing(SendTiming::Within(DELAY_SECS))
        .unwrap();
    let store = owner.store_mut();
    store.set_wipe_days(WIPE_DAYS).unwrap();
    store.set_bridge(BRIDGE).unwrap();
    store
        .set_panic_pin(&Hardware, PANIC_PIN, PASSCODE, NOW)
        .unwrap();
}

/// The owner's contacts. 持ち主の連絡先。
struct Contacts {
    b: ContactId,
    c: ContactId,
    e: ContactId,
    golf: ContactId,
    hotel: ContactId,
}

/// The parts of the records that no call shows: without them the sample
/// would miss what it is for.
/// 記録のうち、どの呼び出しからも見えない部分。これが入っていなければ、見本の意味がない。
fn check_all_is_there(owner: &Core, contacts: &Contacts) {
    let bravo = &owner.contacts[&contacts.b];
    assert_eq!(bravo.peer_mailboxes.len(), 2);
    assert!(bravo.deposit_sk.is_some() && !bravo.carried.is_empty());
    assert!(bravo.peer_version > u64::from(VERSION) && !bravo.seen.is_empty());

    let places = |place| move |queued: &Queued| queued.place == place;
    let charlie = &owner.contacts[&contacts.c];
    assert!(charlie.outbox.iter().any(places(Place::Inline)));
    assert!(charlie.outbox.iter().any(places(Place::OwnRow)));
    assert!(charlie.outbox.iter().any(|q| q.route == Route::Carried));
    assert!(charlie.outbox.iter().any(|q| q.leaves_at.is_some()));
    assert!(charlie.outbox.iter().any(|q| q.written));
    assert!(charlie.outbox.iter().any(|q| !q.written));
    let echo = &owner.contacts[&contacts.e];
    assert!(echo.waiting.iter().any(|held| held.since == Some(NOW)));
    let golf = &owner.contacts[&contacts.golf];
    assert!(golf.sas_prep.is_some() && golf.verify == Verify::Introduced);
    let hotel = &owner.contacts[&contacts.hotel];
    assert!(hotel.receive_broken && hotel.verify == Verify::Remote);

    let parts = |wanted: fn(&IntroPart) -> bool| owner.intros.iter().any(|i| wanted(&i.part));
    assert!(parts(|part| matches!(part, IntroPart::Introducer(_))));
    assert!(parts(|part| matches!(part, IntroPart::Offered(_))));
    assert!(parts(|part| matches!(part, IntroPart::Accepted(_))));
    let mut members = owner.groups.iter().flat_map(|group| &group.members);
    assert!(members.any(|member| member.late));
    let [home, public] = &owner.mailboxes.list[..] else {
        panic!("two mailboxes");
    };
    assert!(home.counter > 0 && home.retired.len() == 1);
    let seat = public.seat.as_ref().unwrap();
    assert!(!seat.pads.is_empty() && seat.first_day.is_some() && !seat.seated.is_empty());
    assert!(public.counter > 0 && !seat.dropped.is_empty());
    assert!(!owner.mailboxes.spare.is_empty());
}
