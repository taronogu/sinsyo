//! Statements of the protocol spec that had no test (audit of 2026-12-04).
//! 仕様のうち、試験のなかった記述（2026-12-04 の監査）。

use std::collections::BTreeSet;

use sc_crypto::Secret;
use sc_e2e::{Device, MemNet, register};
use sc_engine::{ContactId, Net, TEXT_MAX_BYTES, UNREAD_TTL_SECS};
use sc_mailbox::{BoxDirection, BoxId, EPOCH_SECS, Op, OwnerKey, Reply, Request, TenantId};

struct Pair {
    net: MemNet,
    a: Device,
    b: Device,
    bob: ContactId,
    alice: ContactId,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

/// Two registered devices whose engines are stopped: the tests drive the
/// cores by hand.
/// 登録を済ませ、エンジンを止めた 2 台。試験が中核を直接動かす。
async fn stopped_pair() -> Pair {
    let net = MemNet::new();
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let a = Device::create(&net, dirs.0.path());
    let b = Device::create(&net, dirs.1.path());
    let (bob, alice) = register(&a, &b);
    a.engine.stop().await;
    b.engine.stop().await;

    Pair {
        net,
        a,
        b,
        bob,
        alice,
        _dirs: dirs,
    }
}

fn shown(device: &Device, contact: ContactId) -> usize {
    device.engine.messages(contact).unwrap().len()
}

/// Sends `text` from A's core and hands the ciphertext over.
/// A の中核から `text` を送り、暗号文を取り出す。
fn sent(p: &Pair, text: &str, now: u64) -> Vec<u8> {
    p.a.engine.with_core(|core| {
        let id = core.send_text(p.bob, text, now).unwrap();
        core.outgoing(p.bob, &id).unwrap().ciphertext
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Spec 8.4: what was never read goes 7 days after it arrived, and the
/// sender's copy 7 days after it was sent. Not a second earlier.
/// 仕様 8.4: 未読のものは受信から 7 日、送った側の控えは送信から 7 日で消す。それより前には
/// 消さない。
#[tokio::test(flavor = "multi_thread")]
async fn unread_messages_go_after_seven_days_on_both_sides() {
    let p = stopped_pair().await;
    let now = p.net.now();
    let message = sent(&p, "never read", now);
    p.b.engine
        .with_core(|core| core.receive(p.alice, &message, now).unwrap());

    let last = now + UNREAD_TTL_SECS - 1;
    p.a.engine.with_core(|core| core.tick(last).unwrap());
    p.b.engine.with_core(|core| core.tick(last).unwrap());
    assert_eq!((shown(&p.a, p.bob), shown(&p.b, p.alice)), (1, 1));

    p.a.engine.with_core(|core| core.tick(last + 1).unwrap());
    p.b.engine.with_core(|core| core.tick(last + 1).unwrap());
    assert_eq!((shown(&p.a, p.bob), shown(&p.b, p.alice)), (0, 0));
}

/// Spec 8.2: a text is at most 6,000 bytes; one more is refused and
/// nothing is queued.
/// 仕様 8.2: 文字は 6,000 バイトまで。1 バイトでも多ければ拒み、送信待ちにも入れない。
#[tokio::test(flavor = "multi_thread")]
async fn a_text_over_the_limit_is_refused() {
    let p = stopped_pair().await;
    let now = p.net.now();
    assert_eq!(TEXT_MAX_BYTES, 6000);

    let a = &p.a.engine;
    let waiting = a.with_core(|core| core.queued(p.bob));
    let over = "x".repeat(TEXT_MAX_BYTES + 1);
    assert!(a.with_core(|core| core.send_text(p.bob, &over, now).is_err()));
    assert_eq!(shown(&p.a, p.bob), 0);
    assert_eq!(a.with_core(|core| core.queued(p.bob)), waiting);

    let full = "x".repeat(TEXT_MAX_BYTES);
    let message = sent(&p, &full, now);
    p.b.engine
        .with_core(|core| core.receive(p.alice, &message, now).unwrap());
    assert_eq!(p.b.engine.messages(p.alice).unwrap()[0].text, full);
}

/// Spec 8.1: a message that arrives twice is shown once and breaks nothing.
/// 仕様 8.1: 同じメッセージが 2 回届いても、表示は 1 回。その後も読める。
#[tokio::test(flavor = "multi_thread")]
async fn a_message_that_arrives_twice_is_shown_once() {
    let p = stopped_pair().await;
    let now = p.net.now();
    let first = sent(&p, "once", now);
    let second = sent(&p, "next", now);

    let b = &p.b.engine;
    for message in [&first, &first, &second, &first, &second] {
        b.with_core(|core| core.receive(p.alice, message, now).unwrap());
    }

    assert_eq!(shown(&p.b, p.alice), 2);
}

// The mailbox the boxes are at (spec 6.3: the number depends on it).
// 箱を置く預かり役。番号は、預かり役ごとに違う。
const ONION: &str = "m.onion";

/// The boxes B deposits into for A on each of `days`, counted from today.
/// B が A 宛てに預ける箱。今日から数えた `days` の各日の分。
fn deposit_boxes(p: &Pair, days: impl Iterator<Item = i64>) -> BTreeSet<BoxId> {
    let now = p.net.now() as i64;
    days.map(|day| {
        let at = (now + day * EPOCH_SECS as i64) as u64;
        let (_, crs, direction) =
            p.b.engine
                .with_core(|core| core.deposit_targets(p.alice, at).unwrap());

        BoxId(sc_mailbox::box_id(
            &crs,
            direction,
            sc_mailbox::epoch_of(at),
            ONION,
        ))
    })
    .collect()
}

/// Spec 6.3: the personal mailbox is told the boxes from today to the day
/// after this device would erase itself, whatever the period is.
/// 仕様 6.3: 自分用の預かり役には、今日から、自動で全削除される日の翌日までの箱を伝える。
#[tokio::test(flavor = "multi_thread")]
async fn boxes_are_registered_up_to_the_day_after_the_wipe() {
    let p = stopped_pair().await;
    let now = p.net.now();

    for wipe_days in [1u8, 7, 30] {
        let registered: BTreeSet<BoxId> = p.a.engine.with_core(|core| {
            core.store_mut().set_wipe_days(wipe_days).unwrap();
            core.boxes_to_register(ONION, now)
                .unwrap()
                .into_iter()
                .collect()
        });

        assert_eq!(
            registered,
            deposit_boxes(&p, 0..=i64::from(wipe_days) + 1),
            "{wipe_days} days"
        );
    }
}

/// Spec 6.3: the boxes of the last 7 days, today and tomorrow are polled:
/// 9 per contact, the same ones the contact deposits into.
/// 仕様 6.3: 照会するのは、過去 7 日、今日、明日の箱。連絡先 1 人につき 9 個で、相手が預ける箱と
/// 同じもの。
#[tokio::test(flavor = "multi_thread")]
async fn boxes_are_polled_from_seven_days_back_to_tomorrow() {
    let p = stopped_pair().await;
    let now = p.net.now();

    let polled: BTreeSet<BoxId> = p.a.engine.with_core(|core| {
        let boxes = core.my_boxes(ONION, now).unwrap();
        boxes.into_iter().map(|(id, _)| id).collect()
    });

    assert_eq!(polled.len(), 9);
    assert_eq!(polled, deposit_boxes(&p, -7..=1));
}

/// Spec 6.3: `box_id = HKDF(CRS, "SC1 box" || direction(1) || day(4) || onion)`.
/// The expected values come from an independent HKDF-SHA-256 in Python.
/// 仕様 6.3 の式。期待値は、Python で別に書いた HKDF-SHA-256 で計算した。
#[test]
fn the_box_number_follows_the_formula_of_the_spec() {
    const DAY: u32 = 20_000;
    let crs = Secret::new([9; 32]);

    assert_eq!(
        hex(&sc_mailbox::box_id(&crs, BoxDirection::AToB, DAY, ONION)),
        "6707d32f99edf9759c0ddc0e6726228b8ae379f7ffe1ed256bb6c53a07decd0b"
    );
    assert_eq!(
        hex(&sc_mailbox::box_id(&crs, BoxDirection::BToA, DAY, ONION)),
        "06b83e6ec117ce34560f114b42860d6dbfdfde07771d87f2638e5e327cee7b9e"
    );
}

/// Spec 6.5.2: requests to a public mailbox must keep their bytes: the
/// operation numbers 9 to 12, the reply numbers 4 and 5, and the owner's
/// MAC over `counter(8) || tenant_id(16) || operation`. The MAC below was
/// checked with HMAC-SHA-256 in Python.
/// 仕様 6.5.2: 公開の預かり役への要求は、バイト列を変えない。操作 9〜12、応答 4 と 5、
/// 持ち主の MAC の対象。下の MAC は、Python の HMAC-SHA-256 で確かめた。
#[test]
fn public_requests_keep_their_wire_form() {
    let tenant = TenantId([3; 16]);
    let mut owner = OwnerKey::for_tenant(Secret::new([5; 32]), 41, tenant);
    let drop_box = owner.sign(Op::BoxDel {
        ids: vec![BoxId([2; 32])],
    });
    let register = Request::open(Op::Register {
        challenge: vec![1; 2],
        solution: vec![2; 2],
        mrk: [5; 32],
    });

    assert_eq!(
        hex(&drop_box.to_bytes()),
        "83820981815820020202020202020202020202020202020202020202020202020202020202020282182a\
         58206a920f655aab24c4bcd49342ee89889716f7a53ec4a6f8da2997c27d5295e255\
         5003030303030303030303030303030303"
    );
    assert_eq!(hex(&Request::open(Op::RegHello).to_bytes()), "81820a80");
    assert_eq!(
        hex(&register.to_bytes()),
        "81820b8342010142020258200505050505050505050505050505050505050505050505050505050505050505"
    );
    assert_eq!(
        hex(&owner.sign(Op::Unregister).to_bytes()),
        "83820c8082182b5820bbe5c110a41327a578bc734ff241584c4b6250998e765f19ca40c7c47d73e8e9\
         5003030303030303030303030303030303"
    );
    assert_eq!(
        hex(&Reply::Registered(tenant).to_bytes()),
        "8205815003030303030303030303030303030303"
    );
}
