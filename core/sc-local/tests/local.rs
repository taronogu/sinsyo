//! Local mode without radio: envelopes, the pouch's limits, meetings and files.

use sc_crypto::Secret;
use sc_local::{
    CHUNK_MAX, ENVELOPE_LEN, Envelope, Error, HOLD_SECS, Handed, Holder, MEET_GAP_SECS,
    MESSAGE_MAX, Meeting, PARTS_MAX, POUCH_MAX, Pouch, Reader, TAKE_MAX, TAKE_WINDOW_SECS, Taken,
    Way, export_file, import_file, open_part, seal_parts, tag_for,
};

const NOW: u64 = 1_800_000_000;
const HOUR: u64 = 3600;

fn crs(seed: u8) -> Secret {
    Secret::new([seed; 32])
}

fn nobody(_: &[u8]) -> bool {
    false
}

/// An envelope nobody here can open, different for each `n`.
fn stray(n: u32) -> Envelope {
    let mut bytes = [0u8; ENVELOPE_LEN];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    bytes[100] = 1;

    Envelope::from_bytes(&bytes).unwrap()
}

/// A device: what it carries and whose envelopes it reads.
struct Device {
    name: &'static str,
    pouch: Pouch,
    reader: Reader<u8>,
    got: Vec<Vec<u8>>,
}

impl Device {
    fn new(name: &'static str, contacts: Vec<(u8, Secret, Way)>) -> Self {
        let mut reader = Reader::default();
        reader.set_contacts(contacts, NOW);

        Self {
            name,
            pouch: Pouch::default(),
            reader,
            got: Vec::new(),
        }
    }

    fn send(&mut self, crs: &Secret, way: Way, message: &[u8], now: u64) {
        for envelope in seal_parts(crs, way, now, message).unwrap() {
            self.pouch.add_sent(envelope, now, 0);
        }
    }
}

/// Runs one meeting to its end, as two radios would.
fn meet(a: &mut Device, b: &mut Device, now: u64) {
    let (mut at_a, first_a) = Meeting::open(&mut a.pouch, b.name, now);
    let (mut at_b, first_b) = Meeting::open(&mut b.pouch, a.name, now);
    let mut to_b = vec![first_a];
    let mut to_a = vec![first_b];
    let mut done = (false, false);

    while !to_a.is_empty() || !to_b.is_empty() {
        for packet in std::mem::take(&mut to_b) {
            let owns = |tag: &[u8]| b.reader.owns(tag);
            let step = at_b.receive(&mut b.pouch, &owns, &packet, now).unwrap();
            for kept in &step.stored {
                b.got
                    .extend(b.reader.read(&kept.envelope).map(|whole| whole.message));
            }
            to_a.extend(step.send);
            done.1 = step.finished;
        }
        for packet in std::mem::take(&mut to_a) {
            let owns = |tag: &[u8]| a.reader.owns(tag);
            let step = at_a.receive(&mut a.pouch, &owns, &packet, now).unwrap();
            for kept in &step.stored {
                a.got
                    .extend(a.reader.read(&kept.envelope).map(|whole| whole.message));
            }
            to_b.extend(step.send);
            done.0 = step.finished;
        }
    }
    assert_eq!(done, (true, true), "both sides finish");
}

#[test]
fn a_message_is_cut_and_joined_again() {
    let secret = crs(1);
    let long: Vec<u8> = (0..CHUNK_MAX * 3 + 10).map(|i| i as u8).collect();

    for message in [Vec::new(), b"hello".to_vec(), vec![7u8; CHUNK_MAX], long] {
        let envelopes = seal_parts(&secret, Way::AToB, NOW, &message).unwrap();
        let parts = message.len().div_ceil(CHUNK_MAX).max(1);
        assert_eq!(envelopes.len(), if parts == 1 { 1 } else { 5 });

        let mut reader = Reader::default();
        reader.set_contacts(vec![(9u8, crs(1), Way::AToB)], NOW);
        let mut whole = None;
        // Parts may arrive in any order. 部分は、どの順に届いてもよい。
        for envelope in envelopes.iter().rev() {
            whole = reader.read(envelope).or(whole);
        }
        let whole = whole.expect("joined");
        assert_eq!((whole.contact, whole.message), (9, message));
    }
}

/// Who carries the envelopes counts 1, 5, 9 or 16 of them, not the exact
/// number of parts: a voice message shows as "up to 5 s" or "up to 10 s",
/// not its length to the second.
#[test]
fn envelopes_come_in_steps() {
    let steps = [1, 5, 5, 5, 5, 9, 9, 9, 9, 16, 16, 16, 16, 16, 16, 16];

    for (parts, expected) in (1..=PARTS_MAX).zip(steps) {
        let message = vec![7u8; parts * CHUNK_MAX];
        let envelopes = seal_parts(&crs(1), Way::AToB, NOW, &message).unwrap();
        let opened = |envelope: &Envelope| open_part(&crs(1), Way::AToB, envelope);
        let ids: std::collections::BTreeSet<_> = envelopes.iter().map(Envelope::id).collect();

        assert_eq!(envelopes.len(), expected, "{parts} parts");
        // A filler has the tag of the parts and no part in it.
        assert_eq!(envelopes.iter().filter_map(opened).count(), parts);
        assert!(envelopes.iter().all(|one| one.tag() == envelopes[0].tag()));
        assert_eq!(ids.len(), expected);
    }
}

/// The receiver needs the parts only: fillers that come alone, first or
/// twice change nothing.
#[test]
fn fillers_are_dropped_by_the_receiver() {
    let message = vec![7u8; CHUNK_MAX * 2];
    let envelopes = seal_parts(&crs(1), Way::AToB, NOW, &message).unwrap();
    let (parts, fillers) = envelopes.split_at(2);
    let mut reader = Reader::default();
    reader.set_contacts(vec![(9u8, crs(1), Way::AToB)], NOW);

    for filler in fillers.iter().chain(fillers) {
        assert_eq!(reader.read(filler), None);
    }
    assert_eq!(reader.read(&parts[0]), None);
    let whole = reader.read(&parts[1]).expect("joined without the fillers");
    assert_eq!(whole.message, message);
}

/// Voice at 6 kbit/s is 46 bytes for every 60 ms after 2 bytes, and the
/// encrypted message is about 160 bytes longer (measured: 153). One second
/// fits one envelope, like a text.
#[test]
fn a_voice_message_takes_5_or_9_envelopes() {
    const AROUND: usize = 160;
    let envelopes = |seconds: usize| {
        let packed = 2 + 46 * (seconds * 1000).div_ceil(60);

        seal_parts(&crs(1), Way::AToB, NOW, &vec![0u8; packed + AROUND])
            .unwrap()
            .len()
    };

    assert_eq!(
        (1..=10).map(envelopes).collect::<Vec<_>>(),
        [1, 5, 5, 5, 5, 5, 9, 9, 9, 9]
    );
}

#[test]
fn too_long_a_message_is_refused() {
    let at_limit = vec![0u8; MESSAGE_MAX];
    assert!(seal_parts(&crs(1), Way::AToB, NOW, &at_limit).is_ok());

    let over = vec![0u8; MESSAGE_MAX + 1];
    assert_eq!(
        seal_parts(&crs(1), Way::AToB, NOW, &over),
        Err(Error::TooLong)
    );
}

#[test]
fn envelopes_tell_an_outsider_nothing() {
    let short = seal_parts(&crs(1), Way::AToB, NOW, b"a").unwrap();
    let long = seal_parts(&crs(1), Way::AToB, NOW, &vec![1u8; CHUNK_MAX * 2]).unwrap();

    // Same hour, same pair: the same tag; a new hour or the other way: another.
    assert_eq!(short[0].tag(), long[1].tag());
    assert_eq!(short[0].tag(), tag_for(&crs(1), Way::AToB, NOW / HOUR));
    assert_ne!(short[0].tag(), tag_for(&crs(1), Way::AToB, NOW / HOUR + 1));
    assert_ne!(short[0].tag(), tag_for(&crs(1), Way::BToA, NOW / HOUR));
    assert_ne!(short[0].tag(), tag_for(&crs(2), Way::AToB, NOW / HOUR));

    // The same message sealed twice differs: no envelope repeats.
    let again = seal_parts(&crs(1), Way::AToB, NOW, b"a").unwrap();
    assert_ne!(short[0].bytes()[17..], again[0].bytes()[17..]);

    // Only the contact's secret and way open it.
    assert!(open_part(&crs(1), Way::AToB, &short[0]).is_some());
    assert!(open_part(&crs(2), Way::AToB, &short[0]).is_none());
    assert!(open_part(&crs(1), Way::BToA, &short[0]).is_none());
}

#[test]
fn a_changed_or_retagged_envelope_does_not_open() {
    let envelope = seal_parts(&crs(1), Way::AToB, NOW, b"hello")
        .unwrap()
        .remove(0);

    let mut flipped = *envelope.bytes();
    flipped[500] ^= 1;
    let flipped = Envelope::from_bytes(&flipped).unwrap();
    assert!(open_part(&crs(1), Way::AToB, &flipped).is_none());

    // The body under the next hour's tag: the tag is bound into the seal.
    let mut moved = *envelope.bytes();
    moved[..16].copy_from_slice(&tag_for(&crs(1), Way::AToB, NOW / HOUR + 1));
    let moved = Envelope::from_bytes(&moved).unwrap();
    assert!(open_part(&crs(1), Way::AToB, &moved).is_none());
}

// Nothing in an envelope tells the device that wrote it from one that
// carries it (spec 18.4).
// 封筒には、書いた端末と運ぶだけの端末を見分けるものが、何もない。
#[test]
fn a_carried_envelope_is_byte_for_byte_the_written_one() {
    let mut alice = Device::new("alice", vec![(1, crs(1), Way::BToA)]);
    let mut carrier = Device::new("carrier", Vec::new());
    let mut other = Device::new("other", Vec::new());
    alice.send(&crs(1), Way::AToB, b"hello", NOW);
    let written = alice.pouch.all().next().unwrap().envelope.clone();

    meet(&mut alice, &mut carrier, NOW);
    meet(&mut carrier, &mut other, NOW + 60);

    for device in [&carrier, &other] {
        let carried = &device.pouch.all().next().unwrap().envelope;
        assert_eq!(carried.bytes(), written.bytes());
    }
    assert_eq!(export_file(&other.pouch)[7..], written.bytes()[..]);
}

#[test]
fn a_repeated_envelope_is_read_once() {
    let mut reader = Reader::default();
    reader.set_contacts(vec![(1u8, crs(1), Way::AToB)], NOW);
    let envelope = seal_parts(&crs(1), Way::AToB, NOW, b"once")
        .unwrap()
        .remove(0);

    assert!(reader.read(&envelope).is_some());
    assert!(reader.read(&envelope).is_none());
}

/// What was read could not be stored: once forgotten, the same envelope
/// gives the message again.
/// 読んだものを保存できなかった。忘れさせると、同じ封筒から、もう一度メッセージが出る。
#[test]
fn a_forgotten_envelope_is_read_again() {
    let mut reader = Reader::default();
    reader.set_contacts(vec![(1u8, crs(1), Way::AToB)], NOW);
    let envelope = seal_parts(&crs(1), Way::AToB, NOW, b"again")
        .unwrap()
        .remove(0);
    assert!(reader.read(&envelope).is_some());

    reader.forget_read();

    assert!(reader.read(&envelope).is_some());
}

#[test]
fn a_message_travels_through_a_stranger() {
    let secret = crs(1);
    let mut alice = Device::new("alice", vec![(1, crs(1), Way::BToA)]);
    let mut carrier = Device::new("carrier", vec![(1, crs(5), Way::AToB)]);
    let mut bob = Device::new("bob", vec![(1, crs(1), Way::AToB)]);
    // Two parts, and three fillers with them.
    let message = vec![3u8; CHUNK_MAX + 50];
    alice.send(&secret, Way::AToB, &message, NOW);

    // Alice never meets Bob. アリスはボブに会わない。
    meet(&mut alice, &mut carrier, NOW);
    assert!(carrier.got.is_empty());
    assert_eq!(carrier.pouch.counts().held, 5);
    assert_eq!(carrier.pouch.counts().ours, 0);

    meet(&mut carrier, &mut bob, NOW + 60);
    assert_eq!(bob.got, [message]);
    assert_eq!(bob.pouch.counts().ours, 5);

    // Bob goes on carrying it: who the receiver is does not show (spec 18.6).
    let mut other = Device::new("other", Vec::new());
    meet(&mut bob, &mut other, NOW + 120);
    assert_eq!(other.pouch.counts().held, 5);

    // Meeting again moves nothing. もう一度会っても、何も動かない。
    meet(&mut carrier, &mut bob, NOW + 180);
    assert_eq!(bob.got.len(), 1);
}

#[test]
fn both_sides_give_in_one_meeting() {
    let mut alice = Device::new("alice", vec![(1, crs(1), Way::BToA)]);
    let mut bob = Device::new("bob", vec![(1, crs(1), Way::AToB)]);
    alice.send(&crs(1), Way::AToB, b"to bob", NOW);
    bob.send(&crs(1), Way::BToA, b"to alice", NOW);

    meet(&mut alice, &mut bob, NOW);

    assert_eq!(alice.got, [b"to alice".to_vec()]);
    assert_eq!(bob.got, [b"to bob".to_vec()]);
}

#[test]
fn a_new_envelope_waits_before_it_is_offered() {
    let mut pouch = Pouch::default();
    let envelope = seal_parts(&crs(1), Way::AToB, NOW, b"x").unwrap().remove(0);
    let (kept, _) = pouch.add_sent(envelope, NOW, 15);

    assert!(pouch.offered(NOW + 14).is_empty());
    assert_eq!(pouch.offered(NOW + 15), [kept.id]);
    for _ in 0..200 {
        assert!(Pouch::release_delay().unwrap() <= 20);
    }
}

#[test]
fn the_first_hand_over_of_our_own_is_reported_once() {
    let mut alice = Device::new("alice", Vec::new());
    alice.send(&crs(1), Way::AToB, b"x", NOW);
    let id = alice.pouch.offered(NOW)[0];

    let first = alice.pouch.note_handed(&id).expect("first time");
    assert_eq!(first.handed, Handed::Once);
    assert!(alice.pouch.note_handed(&id).is_none());

    // Carried envelopes are never reported. 運ぶだけの封筒は、報告しない。
    let Taken::New { kept, .. } = alice.pouch.take("p", &stray(1), Holder::Relayed, NOW) else {
        panic!("stored");
    };
    assert!(alice.pouch.note_handed(&kept.id).is_none());
}

#[test]
fn envelopes_are_dropped_after_a_day() {
    let mut pouch = Pouch::default();
    pouch.take("p", &stray(1), Holder::Relayed, NOW);
    pouch.take("p", &stray(2), Holder::Ours, NOW + 10);

    assert!(pouch.expire(NOW + HOLD_SECS - 1).is_empty());
    assert_eq!(pouch.expire(NOW + HOLD_SECS), [stray(1).id()]);
    assert_eq!(pouch.expire(NOW + HOLD_SECS + 10), [stray(2).id()]);
    assert_eq!(pouch.counts().held, 0);
}

/// What a full pouch sheds says nothing about whose the envelopes are: a
/// device that floods this one, then reads the list, learns nothing
/// (spec 18.6).
/// 一杯の入れ物から消えるものは、封筒が誰のものかを示さない。大量に送り付けてから一覧を
/// 読む端末は、何も知ることができない（仕様 18.6）。
#[test]
fn a_full_pouch_sheds_the_oldest_whoever_it_is_for() {
    let mut pouch = Pouch::default();
    let own = seal_parts(&crs(1), Way::AToB, NOW, b"mine")
        .unwrap()
        .remove(0);
    let (own, _) = pouch.add_sent(own, NOW, 0);
    pouch.take("first", &stray(0), Holder::Ours, NOW + 1);
    // Many devices, so that no single one reaches its limit.
    for n in 1..POUCH_MAX as u32 - 1 {
        let peer = format!("p{}", n / 100);
        let taken = pouch.take(&peer, &stray(n), Holder::Relayed, NOW + 2 + u64::from(n));
        assert!(matches!(taken, Taken::New { ref dropped, .. } if dropped.is_empty()));
    }
    assert_eq!(pouch.counts().held as usize, POUCH_MAX);

    let mut dropped = Vec::new();
    for n in [9998, 9999] {
        let taken = pouch.take("last", &stray(n), Holder::Relayed, NOW + 5000);
        let Taken::New { dropped: gone, .. } = taken else {
            panic!("stored");
        };
        dropped.extend(gone);
    }

    // The two oldest go, though one was made here and one is for a contact.
    // 古い 2 通が消える。この端末で作ったものと、連絡先宛てのものであっても。
    assert_eq!(dropped, [own.id, stray(0).id()]);
    assert_eq!(pouch.counts().held as usize, POUCH_MAX);
}

#[test]
fn one_device_gives_at_most_200_in_ten_minutes() {
    let mut pouch = Pouch::default();
    for n in 0..TAKE_MAX as u32 {
        assert!(matches!(
            pouch.take("p", &stray(n), Holder::Relayed, NOW),
            Taken::New { .. }
        ));
    }

    assert_eq!(
        pouch.take("p", &stray(1000), Holder::Relayed, NOW + 1),
        Taken::Refused
    );
    // What is already held does not count. 既に持っているものは、数えない。
    assert_eq!(
        pouch.take("p", &stray(5), Holder::Relayed, NOW + 1),
        Taken::Known
    );
    // Another device, or a later time, is taken again.
    assert!(matches!(
        pouch.take("q", &stray(1000), Holder::Relayed, NOW + 1),
        Taken::New { .. }
    ));
    let later = NOW + TAKE_WINDOW_SECS;
    assert!(matches!(
        pouch.take("p", &stray(1001), Holder::Relayed, later),
        Taken::New { .. }
    ));
}

#[test]
fn a_meeting_gives_at_most_200_and_the_rest_next_time() {
    let mut full = Device::new("full", Vec::new());
    let mut empty = Device::new("empty", Vec::new());
    for n in 0..300u32 {
        full.pouch
            .take(&format!("p{}", n / 100), &stray(n), Holder::Relayed, NOW);
    }

    meet(&mut full, &mut empty, NOW);
    assert_eq!(empty.pouch.counts().held as usize, TAKE_MAX);

    meet(&mut full, &mut empty, NOW + TAKE_WINDOW_SECS);
    assert_eq!(empty.pouch.counts().held, 300);
}

#[test]
fn the_same_address_is_met_again_after_30_seconds() {
    let mut pouch = Pouch::default();
    assert!(pouch.may_meet("p", NOW));

    let _ = Meeting::open(&mut pouch, "p", NOW);
    assert!(!pouch.may_meet("p", NOW + MEET_GAP_SECS - 1));
    assert!(pouch.may_meet("p", NOW + MEET_GAP_SECS));
    assert!(pouch.may_meet("q", NOW));
}

#[test]
fn a_meeting_refuses_what_the_steps_do_not_allow() {
    let mut pouch = Pouch::default();
    let (mut meeting, have) = Meeting::open(&mut pouch, "p", NOW);
    assert_eq!(have, [1, 1]);

    let bad = |meeting: &mut Meeting, pouch: &mut Pouch, packet: &[u8]| {
        meeting.receive(pouch, &nobody, packet, NOW).unwrap_err()
    };
    assert_eq!(bad(&mut meeting, &mut pouch, &[]), Error::Malformed);
    assert_eq!(bad(&mut meeting, &mut pouch, &[2, 1]), Error::Newer);
    assert_eq!(bad(&mut meeting, &mut pouch, &[1, 9]), Error::Malformed);
    assert_eq!(
        bad(&mut meeting, &mut pouch, &[1, 1, 0, 0, 0]),
        Error::Malformed
    );
    assert_eq!(
        bad(&mut meeting, &mut pouch, &[1, 2, 0, 0, 0]),
        Error::Malformed
    );

    // A second list, or an envelope after DONE. 2 回目の一覧と、DONE の後の封筒。
    meeting.receive(&mut pouch, &nobody, &[1, 1], NOW).unwrap();
    assert_eq!(bad(&mut meeting, &mut pouch, &[1, 1]), Error::Malformed);
    let step = meeting.receive(&mut pouch, &nobody, &[1, 3], NOW).unwrap();
    assert!(step.finished);
    let mut late = vec![1, 2];
    late.extend_from_slice(stray(1).bytes());
    assert_eq!(bad(&mut meeting, &mut pouch, &late), Error::Malformed);
}

#[test]
fn what_is_kept_survives_storing() {
    let mut pouch = Pouch::default();
    let envelope = seal_parts(&crs(1), Way::AToB, NOW, b"x").unwrap().remove(0);
    let (sent, _) = pouch.add_sent(envelope, NOW, 7);
    let Taken::New { kept, .. } = pouch.take("p", &stray(1), Holder::Ours, NOW + 1) else {
        panic!("stored");
    };

    for one in [sent, *kept] {
        assert_eq!(sc_local::Kept::from_bytes(&one.to_bytes()).unwrap(), one);
    }
    assert!(sc_local::Kept::from_bytes(&[0u8; 10]).is_err());

    let stored: Vec<_> = pouch.all().cloned().collect();
    let restored = Pouch::restore(stored);
    assert_eq!(restored.counts(), pouch.counts());
    assert_eq!(restored.offered(NOW + 7), pouch.offered(NOW + 7));
}

#[test]
fn a_file_carries_every_envelope() {
    let mut alice = Device::new("alice", vec![(1, crs(1), Way::BToA)]);
    let mut bob = Device::new("bob", vec![(1, crs(1), Way::AToB)]);
    alice.send(&crs(1), Way::AToB, b"by file", NOW);
    alice.pouch.take("p", &stray(1), Holder::Relayed, NOW);
    alice.pouch.take("p", &stray(2), Holder::Relayed, NOW);
    bob.pouch.take("p", &stray(2), Holder::Relayed, NOW);

    let file = export_file(&alice.pouch);
    assert_eq!(&file[..7], b"SC1X\x01\x00\x03");
    assert_eq!(file.len(), 7 + 3 * ENVELOPE_LEN);

    let taken = {
        let owns = |tag: &[u8]| bob.reader.owns(tag);
        import_file(&mut bob.pouch, &owns, &file, NOW).unwrap()
    };
    assert_eq!((taken.read, taken.known, taken.stored.len()), (3, 1, 2));
    let ours: Vec<_> = taken
        .stored
        .iter()
        .filter(|kept| kept.holder == Holder::Ours)
        .collect();
    assert_eq!(ours.len(), 1);
    assert_eq!(
        bob.reader.read(&ours[0].envelope).unwrap().message,
        b"by file"
    );

    // Reading it again changes nothing. もう一度読んでも、何も変わらない。
    let owns = |tag: &[u8]| bob.reader.owns(tag);
    let again = import_file(&mut bob.pouch, &owns, &file, NOW).unwrap();
    assert_eq!((again.known, again.stored.len()), (3, 0));
}

#[test]
fn a_broken_file_is_refused() {
    let mut pouch = Pouch::default();
    let read =
        |pouch: &mut Pouch, bytes: &[u8]| import_file(pouch, &nobody, bytes, NOW).map(|_| ());

    assert_eq!(read(&mut pouch, b"SC1"), Err(Error::Malformed));
    assert_eq!(read(&mut pouch, b"XXXX\x01\x00\x00"), Err(Error::Malformed));
    assert_eq!(read(&mut pouch, b"SC1X\x02\x00\x00"), Err(Error::Newer));
    assert_eq!(read(&mut pouch, b"SC1X\x01\x00\x01"), Err(Error::Malformed));
    assert_eq!(read(&mut pouch, b"SC1X\x01\x00\x00"), Ok(()));
}
