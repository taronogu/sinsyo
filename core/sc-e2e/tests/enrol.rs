//! Other ways to register a contact: QR codes, invitations, introductions
//! (spec 14). On an in-memory network.
//! 連絡先のほかの登録方法。QR、招待、紹介（仕様 14 章）。メモリー上のネットワークで動かす。

use sc_e2e::{Device, MemNet, carry, register, wait_for};
use sc_engine::{
    ContactId, Enrol, Error, Event, GROUP_NAME_MAX_BYTES, INTRO_NOTE_MAX_BYTES, INVITES_MAX,
    INVITES_PER_CONTACT, Net, Notice, OFFERS_PER_CONTACT, PASSCODE_TTL_SECS, QR_HELLO_TTL_SECS,
    Verify,
};
use sc_mailbox::{Mailbox, PairAuth};
use sc_proto::{QrJoiner, QrKind, QrProgress};
use sc_tor::{AuthKey, OnionKey};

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

/// Reads a set of codes as a camera does: every one, in turn.
fn scan(codes: &[String]) -> (QrKind, Vec<u8>) {
    let mut joiner = QrJoiner::new();
    for code in codes {
        if let QrProgress::Whole(kind, payload) = joiner.add(code).unwrap() {
            return (kind, payload);
        }
    }

    panic!("the codes do not make a whole");
}

fn texts(device: &Device, chat: ContactId) -> Vec<String> {
    let messages = device.engine.messages(chat).unwrap();

    messages.into_iter().map(|message| message.text).collect()
}

fn sas_of(device: &Device) -> Option<[u8; 4]> {
    device.events.find(|event| match event {
        Event::Enrol(Enrol::Sas(sas)) => Some(*sas),
        _ => None,
    })
}

fn only_contact(device: &Device) -> sc_engine::ContactInfo {
    let mut contacts = device.engine.contacts().unwrap();
    assert_eq!(contacts.len(), 1);

    contacts.remove(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn qr_codes_alone_register_both_sides() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);

    let first = a.engine.scan_show().unwrap();
    assert!(first.len() > 1, "the first code is split");
    let (kind, payload) = scan(&first);
    let second = b.engine.scan_read(kind, &payload).unwrap();
    assert_eq!(second.sas, None);

    let (kind, payload) = scan(&second.show);
    let third = a.engine.scan_read(kind, &payload).unwrap();
    let (kind, payload) = scan(&third.show);
    let last = b.engine.scan_read(kind, &payload).unwrap();
    assert!(last.show.is_empty());
    assert!(third.sas.is_some());
    assert_eq!(third.sas, last.sas);

    let bob = a.engine.kx_confirm("bob").unwrap();
    let alice = b.engine.kx_confirm("alice").unwrap();
    assert_eq!(only_contact(a).verify, Verify::InPerson);
    assert_eq!(only_contact(a).fingerprint, only_contact(b).fingerprint);

    a.engine.open_chat(bob).unwrap();
    a.engine.send_text(bob, "hello").unwrap();
    wait_for("the text arrives", || texts(b, alice) == ["hello"]).await;
}

/// The longest codes there are, with every mailbox a phone can have, stay
/// within the 16 parts a reader takes (spec 14.2).
/// 端末が持てる数の預かり役を全て載せた、いちばん長い QR でも、読む側が受け付ける 16 枚に
/// 収まる（仕様 14.2）。
#[tokio::test(flavor = "multi_thread")]
async fn the_longest_codes_fit_the_parts_a_reader_takes() {
    const PARTS_MAX: usize = 16;
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    for device in [a, b] {
        // Until the phone takes no more. 端末が受け付けなくなるまで。
        while add_own_mailbox(device, p.net.now()).is_ok() {}
    }

    let first = a.engine.scan_show().unwrap();
    let (kind, payload) = scan(&first);
    let second = b.engine.scan_read(kind, &payload).unwrap();
    let (kind, payload) = scan(&second.show);
    let third = a.engine.scan_read(kind, &payload).unwrap();
    let (kind, payload) = scan(&third.show);
    let last = b.engine.scan_read(kind, &payload).unwrap();

    assert!(second.show.len() > first.len(), "the mailboxes are carried");
    for codes in [&first, &second.show, &third.show] {
        assert!(codes.len() <= PARTS_MAX, "{} parts", codes.len());
    }
    assert_eq!(third.sas, last.sas);
}

/// Gives `device` one more personal mailbox, as a pairing would.
/// `device` に、組み合わせを済ませた自分用の預かり役を 1 つ足す。
fn add_own_mailbox(device: &Device, now: u64) -> Result<(), Error> {
    let key = AuthKey::generate();
    let pair_auth = PairAuth {
        secret: key.to_bytes(),
        public: key.public(),
    };
    let onion = OnionKey::generate().address();
    let qr = Mailbox::new()
        .begin_pairing(&onion, &pair_auth, now)
        .unwrap();

    device
        .engine
        .with_core(|core| core.add_mailbox("pc", &qr, &AuthKey::generate(), [1; 32]))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_read_out_of_turn_ends_the_exchange() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let first = a.engine.scan_show().unwrap();
    let (kind, payload) = scan(&first);
    let second = b.engine.scan_read(kind, &payload).unwrap();

    // B reads its own second code back. B が、自分の 2 枚目を読む。
    let (kind, payload) = scan(&second.show);
    assert!(b.engine.scan_read(kind, &payload).is_err());
    assert!(b.engine.kx_confirm("nobody").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_qr_code_takes_the_place_of_the_digits() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);

    let shown = a.engine.kx_show_qr().unwrap();
    assert_eq!(shown.codes.len(), 1);
    let (kind, payload) = scan(&shown.codes);
    let step = b.engine.scan_read(kind, &payload).unwrap();
    // B connects to the service the code names. B は、QR が示すサービスに接続する。
    assert_eq!(step.svc, Some(shown.svc));

    let (sas_a, sas_b) = carry(a, b, shown.kx0);
    assert_eq!(sas_a, sas_b);
    a.engine.kx_confirm("bob").unwrap();
    b.engine.kx_confirm("alice").unwrap();
    assert_eq!(only_contact(b).verify, Verify::InPerson);
}

/// The code is good for 60 seconds (spec 14.2): the side that showed it
/// refuses a peer that begins later, and the exchange is over.
/// QR は 60 秒だけ有効（仕様 14.2）。見せた側は、それより後に始めた相手を拒み、交換を終える。
#[tokio::test(flavor = "multi_thread")]
async fn a_qr_code_is_refused_after_sixty_seconds() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let begin = |wait: u64| {
        let shown = a.engine.kx_show_qr().unwrap();
        let (kind, payload) = scan(&shown.codes);
        p.net.advance(wait);
        b.engine.scan_read(kind, &payload).unwrap();
        let kx1 = b.engine.kx_receive(&shown.kx0).unwrap().send.remove(0);

        (a.engine.kx_receive(&kx1).map(|_| ()), kx1)
    };

    let (in_time, _) = begin(QR_HELLO_TTL_SECS - 1);
    assert_eq!(in_time, Ok(()));

    let (late, kx1) = begin(QR_HELLO_TTL_SECS);
    assert_eq!(late, Err(Error::Expired));
    assert_eq!(a.engine.kx_receive(&kx1).map(|_| ()), Err(Error::NotFound));
}

/// The digits are good for 60 seconds as well (spec 5.1): the side that
/// showed them refuses a peer that begins later, and the exchange is over.
/// 番号も 60 秒だけ有効（仕様 5.1）。見せた側は、それより後に始めた相手を拒み、交換を終える。
#[tokio::test(flavor = "multi_thread")]
async fn digits_are_refused_after_sixty_seconds() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let begin = |wait: u64| {
        let (digits, kx0) = a.engine.kx_start_a().unwrap();
        p.net.advance(wait);
        b.engine.kx_start_b(&digits).unwrap();
        let kx1 = b.engine.kx_receive(&kx0).unwrap().send.remove(0);

        (a.engine.kx_receive(&kx1).map(|_| ()), kx1)
    };

    let (in_time, _) = begin(PASSCODE_TTL_SECS - 1);
    assert_eq!(in_time, Ok(()));

    let (late, kx1) = begin(PASSCODE_TTL_SECS);
    assert_eq!(late, Err(Error::Expired));
    assert_eq!(a.engine.kx_receive(&kx1).map(|_| ()), Err(Error::NotFound));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_and_its_digits_register_from_afar() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);

    let invite = a.engine.invite_create().unwrap();
    assert!(invite.text.starts_with("sc1:"));
    assert_eq!(a.engine.invites().unwrap(), std::slice::from_ref(&invite));

    a.engine.invite_wait(&invite.id).unwrap();
    b.engine.invite_open(&invite.text, &invite.digits).unwrap();
    wait_for("both show emoji", || {
        sas_of(a).is_some() && sas_of(b).is_some()
    })
    .await;
    assert_eq!(sas_of(a), sas_of(b));

    let bob = a.engine.kx_confirm("bob").unwrap();
    let alice = b.engine.kx_confirm("alice").unwrap();
    assert_eq!(only_contact(a).verify, Verify::Remote);
    assert_eq!(only_contact(b).verify, Verify::Remote);
    // It worked once: it is gone. 1 回使えた。もうない。
    assert!(a.engine.invites().unwrap().is_empty());

    a.engine.open_chat(bob).unwrap();
    a.engine.send_text(bob, "from afar").unwrap();
    wait_for("the text arrives", || texts(b, alice) == ["from afar"]).await;

    // Face to face later, the two compare the stored emoji.
    // 後で対面したとき、保存した絵記号を照合する。
    a.engine.verify_contact(bob).unwrap();
    assert_eq!(only_contact(a).verify, Verify::InPerson);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_digits_spend_the_invitation() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let invite = a.engine.invite_create().unwrap();
    let wrong = if invite.digits == "000000" {
        "000001"
    } else {
        "000000"
    };

    a.engine.invite_wait(&invite.id).unwrap();
    b.engine.invite_open(&invite.text, wrong).unwrap();
    let failed = |device: &Device| device.events.saw(Event::Enrol(Enrol::Failed));
    wait_for("both give up", || failed(a) && failed(b)).await;

    assert!(a.engine.invites().unwrap().is_empty());
    assert!(a.engine.contacts().unwrap().is_empty());
    assert!(a.engine.kx_confirm("nobody").is_err());
    assert!(!p.net.is_hosted(&onion_of(&invite.text)));
}

fn onion_of(invite: &str) -> String {
    sc_proto::Invite::from_text(invite).unwrap().onion
}

// The QR that leads on to BLE is a map; its version follows the map head
// and the key 1.
// 続きを BLE で行う QR は map。版は、map の先頭とキー 1 の次にある。
const HELLO_VERSION_AT: usize = 2;
// How an invitation of the next version starts: `a5 01 02 02 50` in base32.
// 次の版の招待の先頭。`a5 01 02 02 50` の base32。
const NEWER_INVITE_HEAD: &str = "sc1:uuaqeasq";

/// What a newer version of the app made is told apart from what is broken,
/// so the app can ask for an update (spec 10).
/// 新しい版のアプリが作ったものを、壊れたものと区別する。アプリが更新を促せるようにする
/// （仕様 10）。
#[tokio::test(flavor = "multi_thread")]
async fn codes_of_a_newer_version_are_told_apart() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let newer = sc_proto::VERSION + 1;

    let (_, mut hello) = scan(&a.engine.kx_show_qr().unwrap().codes);
    hello[HELLO_VERSION_AT] = newer;
    let read = b.engine.scan_read(QrKind::Hello, &hello);
    assert_eq!(read.err(), Some(Error::Newer));

    let (_, mut first) = scan(&a.engine.scan_show().unwrap());
    first[0] = newer;
    let read = b.engine.scan_read(QrKind::Scan1, &first);
    assert_eq!(read.err(), Some(Error::Newer));

    let invite = a.engine.invite_create().unwrap();
    let rest = &invite.text[NEWER_INVITE_HEAD.len()..];
    let opened = b
        .engine
        .invite_open(&format!("{NEWER_INVITE_HEAD}{rest}"), &invite.digits);
    assert_eq!(opened.err(), Some(Error::Newer));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_is_void_after_two_days() {
    let p = phones(2);
    let (a, b) = (&p.list[0], &p.list[1]);
    let invite = a.engine.invite_create().unwrap();

    p.net.advance(48 * 3600);
    let opened = b.engine.invite_open(&invite.text, &invite.digits);
    assert_eq!(opened.err(), Some(Error::Expired));

    // The next round of upkeep drops it on A's side too. 次の定期処理で、A の側でも消える。
    wait_for("dropped", || a.engine.invites().unwrap().is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_takes_the_invitation_onion_down() {
    let p = phones(1);
    let a = &p.list[0];
    let invite = a.engine.invite_create().unwrap();
    let onion = onion_of(&invite.text);

    a.engine.invite_wait(&invite.id).unwrap();
    wait_for("hosted", || p.net.is_hosted(&onion)).await;
    a.engine.kx_cancel();
    wait_for("taken down", || !p.net.is_hosted(&onion)).await;
    // Nobody answered: it can be waited on again. 誰も応じていない。もう一度待てる。
    assert_eq!(a.engine.invites().unwrap().len(), 1);
}

/// C knows A and B; A and B dial C, so C's onions carry both links.
struct Trio {
    p: Phones,
    /// C's contacts for A and B. C から見た A と B。
    c_a: ContactId,
    c_b: ContactId,
    /// A's and B's contact for C. A と B から見た C。
    a_c: ContactId,
    b_c: ContactId,
}

fn trio() -> Trio {
    let p = phones(3);
    let (a_c, c_a) = register(&p.list[0], &p.list[2]);
    let (b_c, c_b) = register(&p.list[1], &p.list[2]);
    p.list[0].engine.open_chat(a_c).unwrap();
    p.list[1].engine.open_chat(b_c).unwrap();

    Trio {
        p,
        c_a,
        c_b,
        a_c,
        b_c,
    }
}

fn other_than(device: &Device, known: ContactId) -> Option<sc_engine::ContactInfo> {
    let contacts = device.engine.contacts().unwrap();

    contacts.into_iter().find(|info| info.id != known)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_introduction_makes_a_contact_that_is_not_compared_yet() {
    let t = trio();
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);

    c.engine.introduce(t.c_a, t.c_b, "from work").unwrap();
    wait_for("both are asked", || {
        a.engine.intro_offers().len() == 1 && b.engine.intro_offers().len() == 1
    })
    .await;
    let offer = a.engine.intro_offers().remove(0);
    assert_eq!((offer.from, offer.note.as_str()), (t.a_c, "from work"));

    a.engine.intro_accept(&offer.id, "bob").unwrap();
    b.engine.intro_accept(&offer.id, "alice").unwrap();
    wait_for("both have the new contact", || {
        other_than(a, t.a_c).is_some() && other_than(b, t.b_c).is_some()
    })
    .await;
    let (bob, alice) = (other_than(a, t.a_c).unwrap(), other_than(b, t.b_c).unwrap());
    assert_eq!(
        (bob.label.as_str(), bob.verify),
        ("bob", Verify::Introduced)
    );
    assert_eq!(bob.fingerprint, alice.fingerprint);
    assert!(!bob.sas_ready);
    assert!(a.engine.verify_contact(bob.id).is_err());

    // The two talk directly now; the emoji steps travel there.
    // これからは 2 人で直接話す。絵記号の手順も、そこで運ぶ。
    a.engine.open_chat(bob.id).unwrap();
    b.engine.open_chat(alice.id).unwrap();
    wait_for("emoji exist on both sides", || {
        let ready = |device: &Device, known| other_than(device, known).unwrap().sas_ready;
        ready(a, t.a_c) && ready(b, t.b_c)
    })
    .await;
    let (bob, alice) = (other_than(a, t.a_c).unwrap(), other_than(b, t.b_c).unwrap());
    assert_eq!(bob.sas, alice.sas);

    a.engine.send_text(bob.id, "hi").unwrap();
    b.engine.send_text(alice.id, "hi yourself").unwrap();
    wait_for("texts cross", || {
        texts(b, alice.id).len() == 2 && texts(a, bob.id).len() == 2
    })
    .await;

    a.engine.verify_contact(bob.id).unwrap();
    assert_eq!(other_than(a, t.a_c).unwrap().verify, Verify::InPerson);
    // C has nothing left of it. C には何も残っていない。
    assert!(c.engine.intro_offers().is_empty());
    assert_eq!(c.engine.contacts().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declined_introduction_tells_nobody() {
    let t = trio();
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);

    c.engine.introduce(t.c_a, t.c_b, "").unwrap();
    wait_for("both are asked", || {
        a.engine.intro_offers().len() == 1 && b.engine.intro_offers().len() == 1
    })
    .await;
    let offer = a.engine.intro_offers().remove(0);
    a.engine.intro_decline(&offer.id).unwrap();
    b.engine.intro_accept(&offer.id, "alice").unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(a.engine.contacts().unwrap().len(), 1);
    assert_eq!(b.engine.contacts().unwrap().len(), 1);
    assert!(a.engine.intro_offers().is_empty());
}

/// An introduction nobody answers is dropped after 7 days, not a second
/// earlier (spec 14.4, INTRO_TTL).
/// 答えのない紹介は 7 日で捨てる。それより前には捨てない（仕様 14.4 の INTRO_TTL）。
#[tokio::test(flavor = "multi_thread")]
async fn an_introduction_nobody_answers_goes_after_seven_days() {
    const INTRO_TTL_SECS: u64 = 7 * 86_400;
    let t = trio();
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    c.engine.introduce(t.c_a, t.c_b, "").unwrap();
    wait_for("both are asked", || {
        a.engine.intro_offers().len() == 1 && b.engine.intro_offers().len() == 1
    })
    .await;
    let offers_after = |secs: u64| {
        t.p.net.advance(secs);
        let now = t.p.net.now();
        for device in [a, b] {
            device.engine.with_core(|core| core.tick(now).unwrap());
        }

        (a.engine.intro_offers().len(), b.engine.intro_offers().len())
    };

    assert_eq!(offers_after(INTRO_TTL_SECS - 1), (1, 1));
    assert_eq!(offers_after(1), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_who_are_registered_already_get_no_second_contact() {
    let t = trio();
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    register(a, b);

    c.engine.introduce(t.c_a, t.c_b, "").unwrap();
    wait_for("both are asked", || {
        a.engine.intro_offers().len() == 1 && b.engine.intro_offers().len() == 1
    })
    .await;
    let offer = a.engine.intro_offers().remove(0);
    a.engine.intro_accept(&offer.id, "bob again").unwrap();
    b.engine.intro_accept(&offer.id, "alice again").unwrap();

    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(a.engine.contacts().unwrap().len(), 2);
    assert_eq!(b.engine.contacts().unwrap().len(), 2);
}

/// The side that waits must be reachable for an introduced contact as for
/// any other, without the chat being opened and without a restart.
#[tokio::test(flavor = "multi_thread")]
async fn an_introduced_contact_is_reachable_at_once() {
    let t = trio();
    let (a, b, c) = (&t.p.list[0], &t.p.list[1], &t.p.list[2]);
    c.engine.introduce(t.c_a, t.c_b, "").unwrap();
    wait_for("both are asked", || {
        a.engine.intro_offers().len() == 1 && b.engine.intro_offers().len() == 1
    })
    .await;
    let offer = a.engine.intro_offers().remove(0);
    a.engine.intro_accept(&offer.id, "bob").unwrap();
    b.engine.intro_accept(&offer.id, "alice").unwrap();
    wait_for("both have the new contact", || {
        other_than(a, t.a_c).is_some() && other_than(b, t.b_c).is_some()
    })
    .await;

    let (bob, alice) = (other_than(a, t.a_c).unwrap(), other_than(b, t.b_c).unwrap());
    let link = |device: &Device, contact| {
        let info = device
            .engine
            .with_core(|core| core.link_info(contact))
            .unwrap();
        (info.dials, info.my_onion.address())
    };
    let ((a_dials, a_onion), (_, b_onion)) = (link(a, bob.id), link(b, alice.id));
    let (caller, callee, waiting_onion) = match a_dials {
        true => ((a, bob.id), (b, alice.id), b_onion),
        false => ((b, alice.id), (a, bob.id), a_onion),
    };
    wait_for("the waiting side is published", || {
        t.p.net.is_hosted(&waiting_onion)
    })
    .await;

    // Only the caller opens the chat. 掛ける側だけがトークを開く。
    caller.0.engine.open_chat(caller.1).unwrap();
    caller
        .0
        .engine
        .send_text(caller.1, "are you there?")
        .unwrap();
    wait_for("the text arrives", || {
        texts(callee.0, callee.1) == ["are you there?"]
    })
    .await;
}

/// Hands everything `from` has queued for `to` over, as a link would, and
/// returns the sizes of the messages.
/// `from` が `to` 宛てに持つ送出待ちを、リンクと同じように全て渡す。メッセージの大きさを返す。
fn hand_over(
    from: &Device,
    to: &Device,
    to_at_from: ContactId,
    from_at_to: ContactId,
    now: u64,
) -> Vec<usize> {
    let sent: Vec<Vec<u8>> = from.engine.with_core(|core| {
        let queued = core.queued(to_at_from);
        let data = queued.iter().map(|id| core.outgoing(to_at_from, id));
        let sent = data.map(|outgoing| outgoing.unwrap().ciphertext).collect();
        for id in &queued {
            core.mark_sent(to_at_from, id).unwrap();
        }

        sent
    });
    for message in &sent {
        to.engine
            .with_core(|core| core.receive(from_at_to, message, now))
            .unwrap();
    }

    sent.iter().map(Vec::len).collect()
}

async fn stopped(count: usize) -> Phones {
    let p = phones(count);
    for device in &p.list {
        device.engine.stop().await;
    }

    p
}

/// A contact cannot fill the list of invitations, nor the store, with
/// groups nobody asked for.
/// 連絡先が、頼まれていないグループで、招待の一覧や保存を埋めることはできない。
#[tokio::test(flavor = "multi_thread")]
async fn a_contact_leaves_only_so_many_group_invitations() {
    let p = stopped(2).await;
    let (a, b) = (&p.list[0], &p.list[1]);
    let (bob, alice) = register(a, b);
    let now = sc_engine::Net::now(&p.net);

    let long = "名".repeat(10_000);
    for _ in 0..3 * INVITES_PER_CONTACT {
        a.engine
            .with_core(|core| core.group_create(&long, &[bob], now))
            .unwrap();
    }
    hand_over(a, b, bob, alice, now);

    let invited = b.engine.groups().unwrap();
    assert_eq!(invited.len(), INVITES_PER_CONTACT);
    assert!(invited[0].name.len() <= GROUP_NAME_MAX_BYTES);
    assert!(long.starts_with(&invited[0].name));
}

/// All contacts together are bounded too. 全ての連絡先の合計にも、上限がある。
#[tokio::test(flavor = "multi_thread")]
async fn all_contacts_together_leave_only_so_many_invitations() {
    let senders = INVITES_MAX / INVITES_PER_CONTACT + 1;
    let p = stopped(senders + 1).await;
    let b = &p.list[senders];
    let now = sc_engine::Net::now(&p.net);

    for a in &p.list[..senders] {
        let (bob, alice) = register(a, b);
        for _ in 0..INVITES_PER_CONTACT {
            a.engine
                .with_core(|core| core.group_create("g", &[bob], now))
                .unwrap();
        }
        hand_over(a, b, bob, alice, now);
    }

    assert_eq!(b.engine.groups().unwrap().len(), INVITES_MAX);
}

/// The same for introductions; and what a contact left goes with it.
/// 紹介も同じ。連絡先が残したものは、その連絡先と一緒に消える。
#[tokio::test(flavor = "multi_thread")]
async fn offers_are_bounded_and_go_with_their_contact() {
    let p = stopped(3).await;
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    let (bob, alice) = register(a, b);
    let (carol, _) = register(a, c);
    let now = sc_engine::Net::now(&p.net);

    let long = "x".repeat(10_000);
    for _ in 0..2 * OFFERS_PER_CONTACT {
        a.engine
            .with_core(|core| core.introduce(bob, carol, &long, now))
            .unwrap();
    }
    a.engine
        .with_core(|core| core.group_create("g", &[bob], now))
        .unwrap();
    hand_over(a, b, bob, alice, now);

    let offers = b.engine.intro_offers();
    assert_eq!(offers.len(), OFFERS_PER_CONTACT);
    assert_eq!(offers[0].note.len(), INTRO_NOTE_MAX_BYTES);
    assert_eq!(b.engine.groups().unwrap().len(), 1);

    b.engine.delete_contact(alice).unwrap();
    assert!(b.engine.intro_offers().is_empty());
    assert!(b.engine.groups().unwrap().is_empty());
}

/// Whether the two who are introduced know each other. 紹介される 2 人が、既に連絡先かどうか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    Strangers,
    Registered,
}

/// Runs an introduction by C between A and B with everything carried by
/// hand, and returns the sizes of what A and B sent to C, step by step.
/// C による A と B の紹介を、全て手で運んで進める。A と B が C に送ったものの大きさを、
/// 手順ごとに返す。
async fn seen_by_the_introducer(before: Before) -> Vec<Vec<usize>> {
    let p = stopped(3).await;
    let (a, b, c) = (&p.list[0], &p.list[1], &p.list[2]);
    let now = sc_engine::Net::now(&p.net);
    let (a_c, c_a) = register(a, c);
    let (b_c, c_b) = register(b, c);
    if before == Before::Registered {
        let (a_b, b_a) = register(a, b);
        hand_over(a, b, a_b, b_a, now);
    }
    let to_c = || {
        let from_a = hand_over(a, c, a_c, c_a, now);
        let from_b = hand_over(b, c, b_c, c_b, now);

        [from_a, from_b].concat()
    };
    let from_c = || {
        hand_over(c, a, c_a, a_c, now);
        hand_over(c, b, c_b, b_c, now);
    };
    // The first empty messages of A and B let C send. A と B の最初の空のメッセージで、C が送れる。
    to_c();

    c.engine
        .with_core(|core| core.introduce(c_a, c_b, "", now))
        .unwrap();
    from_c();
    for device in [a, b] {
        let offer = device.engine.intro_offers().remove(0);
        device.engine.intro_accept(&offer.id, "new").unwrap();
    }
    let mut seen = Vec::new();
    // Bundles to C and on to the other side, then the ciphertexts.
    // 束が C を経て相手に届き、次に暗号文が届く。
    for _ in 0..2 {
        seen.push(to_c());
        from_c();
    }
    seen.push(to_c());
    // C and the other one: made now, or known before. C と、もう 1 人。今できたか、前からいたか。
    for device in [a, b] {
        assert_eq!(device.engine.contacts().unwrap().len(), 2);
    }

    seen
}

/// The introducer must not learn whether the two knew each other (spec
/// 14.4): both cases send it the same messages, of the same sizes.
/// 紹介者に、2 人が既に連絡先だったかどうかが分かってはならない（仕様 14.4）。どちらの
/// 場合も、同じ数、同じ大きさのメッセージを送る。
#[tokio::test(flavor = "multi_thread")]
async fn the_introducer_cannot_tell_who_knew_each_other() {
    let strangers = seen_by_the_introducer(Before::Strangers).await;
    let registered = seen_by_the_introducer(Before::Registered).await;

    assert_eq!(strangers, registered);
    // Two bundles, then two ciphertexts. 束が 2 つ、次に暗号文が 2 つ。
    assert_eq!(strangers[0].len(), 2);
    assert_eq!(strangers[1].len(), 2);
}

/// Carries what every device has queued to every other, a few times over.
/// 全ての端末の送出待ちを、互いに運ぶ。数回繰り返す。
fn carry_all(links: &[(&Device, &Device, ContactId, ContactId)], now: u64) {
    const ROUNDS: usize = 6;
    for _ in 0..ROUNDS {
        for (one, other, other_at_one, one_at_other) in links {
            hand_over(one, other, *other_at_one, *one_at_other, now);
            hand_over(other, one, *one_at_other, *other_at_one, now);
        }
    }
}

/// The creator adds a member after A joined. A agreed to the members it was
/// shown, not to this one: nobody becomes A's contact until A says so, and
/// the change stays in the group's chat.
/// A が参加した後に、作成者がメンバーを足す。A が承諾したのは、見せられたメンバーで、
/// この相手ではない。A が答えるまで、誰も A の連絡先にならない。変更は、トークに残る。
#[tokio::test(flavor = "multi_thread")]
async fn a_member_added_after_i_joined_needs_my_answer() {
    let p = stopped(3).await;
    let (a, b, x) = (&p.list[0], &p.list[1], &p.list[2]);
    let now = sc_engine::Net::now(&p.net);
    let (a_x, x_a) = register(a, x);
    let (b_x, x_b) = register(b, x);
    let links = [(a, x, a_x, x_a), (b, x, b_x, x_b)];
    carry_all(&links, now);

    let at_x = x
        .engine
        .with_core(|core| core.group_create("team", &[x_a], now))
        .unwrap();
    carry_all(&links, now);
    let at_a = a.engine.groups().unwrap()[0].chat;
    a.engine.group_accept(at_a).unwrap();
    assert!(a.engine.messages(at_a).unwrap().is_empty());

    x.engine
        .with_core(|core| core.group_add(at_x, x_b, now))
        .unwrap();
    carry_all(&links, now);
    let at_b = b.engine.groups().unwrap()[0].chat;
    b.engine.group_accept(at_b).unwrap();
    carry_all(&links, now);

    assert_eq!(a.engine.contacts().unwrap().len(), 1);
    let lines = a.engine.messages(at_a).unwrap();
    let notices: Vec<_> = lines.iter().map(|line| line.notice).collect();
    assert_eq!(notices, [Some(Notice::Added)]);
    let added = a.engine.group_members(at_a).unwrap()[2].id;
    assert_eq!(lines[0].member, Some(added));

    // A's answer is the one every introduction needs. A の答えは、どの紹介にも要るもの。
    let offer = a.engine.intro_offers().remove(0);
    a.engine.intro_accept(&offer.id, "newcomer").unwrap();
    carry_all(&links, now);
    assert_eq!(a.engine.contacts().unwrap().len(), 2);
    assert!(a.engine.group_members(at_a).unwrap()[2].contact.is_some());
}
