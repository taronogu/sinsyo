//! Mailbox state tests: pairing, deposits, owner proof, expiry.
//! 預かり役の状態の試験: 組み合わせ、預け入れ、持ち主の証明、期限。

use sc_crypto::Secret;
use sc_mailbox::{
    BLOB_TTL_SECS, BOX_QUOTA_BYTES, BOX_TTL_SECS, Blobs, BoxDirection, BoxId, MAILBOX_QUOTA_BYTES,
    Mailbox, MemBlobs, Op, OwnerKey, PAIR_TTL_SECS, PairAuth, PairQr, Refusal, Reply, Request,
    STRAY_HOLD_SECS, STRAYS_MAX_BYTES, TenantId,
};
use sc_proto::{BLOCK_LEN, BlockSize, FrameKind, MediaKind};

const NOW: u64 = 1_800_000_000;
const ONION: &str = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.onion";
const ADMIN_PK: [u8; 32] = [4; 32];
const MRK: [u8; 32] = [5; 32];
const BOX: BoxId = BoxId([1; 32]);

fn pair_auth() -> PairAuth {
    PairAuth {
        secret: [2; 32],
        public: [3; 32],
    }
}

fn send(mailbox: &mut Mailbox, now: u64, request: Request) -> Reply {
    Reply::from_bytes(&mailbox.handle(now, &request.to_bytes())).unwrap()
}

fn pair_request(qr: &PairQr) -> Request {
    Request::open(Op::Pair {
        proof: qr.proof(&ADMIN_PK, &MRK),
        admin_pk: ADMIN_PK,
        mrk: MRK,
    })
}

/// A paired mailbox with one registered box, and the owner's key.
fn paired() -> (Mailbox, OwnerKey) {
    let mut mailbox = Mailbox::new();
    let qr = mailbox.begin_pairing(ONION, &pair_auth(), NOW).unwrap();
    assert_eq!(send(&mut mailbox, NOW, pair_request(&qr)), Reply::Done);

    let mut owner = OwnerKey::new(Secret::new(MRK), 0);
    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::BoxAdd { ids: vec![BOX] })),
        Reply::Done
    );

    (mailbox, owner)
}

fn blob(byte: u8) -> Vec<u8> {
    vec![byte; BLOCK_LEN]
}

fn put(mailbox: &mut Mailbox, now: u64, id: BoxId, byte: u8) -> Reply {
    send(
        mailbox,
        now,
        Request::open(Op::Put {
            id,
            blob: blob(byte),
        }),
    )
}

/// True when a deposit into a box the mailbox does not know was answered
/// like an accepted one and nothing was kept (spec 6.4).
fn dropped(mailbox: &mut Mailbox, now: u64, id: BoxId, byte: u8) -> bool {
    let before = mailbox.stored_seqs();
    let reply = put(mailbox, now, id, byte);

    reply == Reply::Done && mailbox.stored_seqs() == before
}

#[test]
fn qr_roundtrip() {
    let mut mailbox = Mailbox::new();
    let qr = mailbox.begin_pairing(ONION, &pair_auth(), NOW).unwrap();

    assert_eq!(PairQr::from_bytes(&qr.to_bytes()).unwrap(), qr);
    assert_eq!((qr.onion.as_str(), qr.pair_auth_sk), (ONION, [2; 32]));
}

#[test]
fn pairing_works_once() {
    let mut mailbox = Mailbox::new();
    let qr = mailbox.begin_pairing(ONION, &pair_auth(), NOW).unwrap();

    assert_eq!(mailbox.allowed_keys(NOW), [[3; 32]]);
    assert_eq!(send(&mut mailbox, NOW, pair_request(&qr)), Reply::Done);
    // The QR's key is gone; only the owner's key is allowed now.
    assert_eq!(mailbox.allowed_keys(NOW), [ADMIN_PK]);
    assert_eq!(
        send(&mut mailbox, NOW, pair_request(&qr)),
        Reply::Refused(Refusal::NoPairing)
    );
    assert!(mailbox.begin_pairing(ONION, &pair_auth(), NOW).is_err());
}

#[test]
fn pairing_needs_the_qr_secret_and_expires() {
    let mut mailbox = Mailbox::new();
    let qr = mailbox.begin_pairing(ONION, &pair_auth(), NOW).unwrap();
    let forged = Request::open(Op::Pair {
        proof: [0; 32],
        admin_pk: ADMIN_PK,
        mrk: MRK,
    });

    assert_eq!(
        send(&mut mailbox, NOW, forged),
        Reply::Refused(Refusal::NoPairing)
    );
    assert_eq!(
        send(&mut mailbox, NOW + PAIR_TTL_SECS, pair_request(&qr)),
        Reply::Refused(Refusal::NoPairing)
    );
    assert!(mailbox.allowed_keys(NOW + PAIR_TTL_SECS).is_empty());
}

#[test]
fn deposit_and_collect() {
    let (mut mailbox, mut owner) = paired();
    assert_eq!(put(&mut mailbox, NOW, BOX, 7), Reply::Done);
    assert_eq!(put(&mut mailbox, NOW, BOX, 8), Reply::Done);

    let listed = send(
        &mut mailbox,
        NOW,
        owner.sign(Op::List {
            ids: vec![BoxId([9; 32]), BOX],
        }),
    );
    assert_eq!(listed, Reply::Listed(vec![vec![], vec![0, 1]]));
    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 1 })),
        Reply::Blob(blob(8))
    );

    assert_eq!(
        send(
            &mut mailbox,
            NOW,
            owner.sign(Op::Ack {
                id: BOX,
                seqs: vec![0]
            })
        ),
        Reply::Done
    );
    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::List { ids: vec![BOX] })),
        Reply::Listed(vec![vec![1]])
    );
    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 0 })),
        Reply::Refused(Refusal::BadBlob)
    );
}

#[test]
fn deposits_need_a_registered_box_and_the_fixed_size() {
    let (mut mailbox, _) = paired();
    let short = Request::open(Op::Put {
        id: BOX,
        blob: vec![0; BLOCK_LEN - 1],
    });

    assert!(dropped(&mut mailbox, NOW, BoxId([9; 32]), 7));
    assert_eq!(
        send(&mut mailbox, NOW, short),
        Reply::Refused(Refusal::BadBlob)
    );
}

/// A new contact may deposit a moment before the owner registers its box.
/// The answer cannot say so, so the blob waits for the registration.
#[test]
fn a_deposit_shortly_before_its_box_is_registered_is_kept() {
    let (mut mailbox, mut owner) = paired();
    let (early, late) = (BoxId([8; 32]), BoxId([9; 32]));
    let mut add = |mailbox: &mut Mailbox, now: u64, id: BoxId| {
        send(mailbox, now, owner.sign(Op::BoxAdd { ids: vec![id] }));
    };

    assert!(dropped(&mut mailbox, NOW, early, 7));
    assert!(dropped(&mut mailbox, NOW, late, 7));

    add(&mut mailbox, NOW + STRAY_HOLD_SECS - 1, early);
    assert_eq!(mailbox.waiting(&[early]), [[0]]);
    // Registered too late: the blob is gone.
    add(&mut mailbox, NOW + STRAY_HOLD_SECS, late);
    assert_eq!(mailbox.waiting(&[late]), [Vec::<u64>::new()]);
    // Registering again brings nothing twice.
    add(&mut mailbox, NOW + STRAY_HOLD_SECS, early);
    assert_eq!(mailbox.waiting(&[early]), [[0]]);
}

/// What waits for a registration is held in memory, and little of it: the
/// oldest goes when more than 1 MiB waits.
#[test]
fn deposits_held_for_unknown_boxes_are_bounded() {
    let (mut mailbox, mut owner) = paired();
    let image = BlockSize::Image.bytes();
    let ids: Vec<BoxId> = (10..13).map(|n| BoxId([n; 32])).collect();
    assert!(2 * image <= STRAYS_MAX_BYTES && 3 * image > STRAYS_MAX_BYTES);

    for id in &ids {
        let blob = vec![0; image];
        let put = Request::open(Op::Put { id: *id, blob });
        assert_eq!(send(&mut mailbox, NOW, put), Reply::Done);
    }
    send(
        &mut mailbox,
        NOW,
        owner.sign(Op::BoxAdd { ids: ids.clone() }),
    );

    assert_eq!(mailbox.waiting(&ids), [vec![], vec![0], vec![1]]);
}

#[test]
fn full_box_refuses_deposits() {
    let (mut mailbox, _) = paired();
    for _ in 0..BOX_QUOTA_BYTES / BLOCK_LEN {
        assert_eq!(put(&mut mailbox, NOW, BOX, 0), Reply::Done);
    }

    assert_eq!(
        put(&mut mailbox, NOW, BOX, 0),
        Reply::Refused(Refusal::Full)
    );
}

#[test]
fn owner_operations_need_the_secret() {
    let (mut mailbox, _) = paired();
    let mut stranger = OwnerKey::new(Secret::new([6; 32]), 100);

    let reply = send(
        &mut mailbox,
        NOW,
        stranger.sign(Op::List { ids: vec![BOX] }),
    );
    assert_eq!(reply, Reply::Refused(Refusal::NotOwner));
    assert_eq!(
        send(
            &mut mailbox,
            NOW,
            Request::open(Op::List { ids: vec![BOX] })
        ),
        Reply::Refused(Refusal::NotOwner)
    );
}

#[test]
fn replayed_owner_request_is_refused() {
    let (mut mailbox, mut owner) = paired();
    let request = owner.sign(Op::AuthAdd { pk: [8; 32] });

    assert_eq!(send(&mut mailbox, NOW, request.clone()), Reply::Done);
    assert_eq!(
        send(&mut mailbox, NOW, request),
        Reply::Refused(Refusal::NotOwner)
    );
}

#[test]
fn deposit_keys_are_added_and_revoked() {
    let (mut mailbox, mut owner) = paired();
    send(&mut mailbox, NOW, owner.sign(Op::AuthAdd { pk: [8; 32] }));
    send(&mut mailbox, NOW, owner.sign(Op::AuthAdd { pk: [8; 32] }));
    assert_eq!(mailbox.allowed_keys(NOW), [[8; 32], ADMIN_PK]);

    send(&mut mailbox, NOW, owner.sign(Op::AuthDel { pk: [8; 32] }));
    assert_eq!(mailbox.allowed_keys(NOW), [ADMIN_PK]);
}

#[test]
fn kept_counts_the_blobs_in_every_box() {
    let (mut mailbox, mut owner) = paired();
    let other = BoxId([6; 32]);
    send(
        &mut mailbox,
        NOW,
        owner.sign(Op::BoxAdd { ids: vec![other] }),
    );
    assert_eq!(mailbox.kept(), 0);

    put(&mut mailbox, NOW, BOX, 7);
    put(&mut mailbox, NOW, BOX, 8);
    put(&mut mailbox, NOW, other, 9);
    assert_eq!(mailbox.kept(), 3);

    let ack = Op::Ack {
        id: BOX,
        seqs: vec![0],
    };
    send(&mut mailbox, NOW, owner.sign(ack));
    assert_eq!(mailbox.kept(), 2);
}

#[test]
fn blobs_expire_after_seven_days() {
    let (mut mailbox, mut owner) = paired();
    put(&mut mailbox, NOW, BOX, 7);

    let before = send(
        &mut mailbox,
        NOW + BLOB_TTL_SECS - 1,
        owner.sign(Op::List { ids: vec![BOX] }),
    );
    let after = send(
        &mut mailbox,
        NOW + BLOB_TTL_SECS,
        owner.sign(Op::List { ids: vec![BOX] }),
    );
    assert_eq!(before, Reply::Listed(vec![vec![0]]));
    assert_eq!(after, Reply::Listed(vec![vec![]]));
}

#[test]
fn box_registration_lapses_and_can_be_renewed() {
    let (mut mailbox, mut owner) = paired();
    assert!(dropped(&mut mailbox, NOW + BOX_TTL_SECS, BOX, 7));

    let (mut mailbox, _) = paired();
    send(
        &mut mailbox,
        NOW + 86_400,
        owner.sign(Op::BoxAdd { ids: vec![BOX] }),
    );
    assert_eq!(put(&mut mailbox, NOW + BOX_TTL_SECS, BOX, 7), Reply::Done);
}

#[test]
fn state_survives_storage() {
    let (mut mailbox, mut owner) = paired();
    put(&mut mailbox, NOW, BOX, 7);

    // The state holds no blob: it is restored over the blobs it refers to.
    let state = mailbox.to_bytes();
    assert!(state.len() < BLOCK_LEN);
    let mut restored = Mailbox::restore(&state, mailbox.into_blobs()).unwrap();

    assert!(restored.is_paired());
    assert_eq!(restored.stored_seqs(), [0]);
    assert_eq!(
        send(&mut restored, NOW, owner.sign(Op::Get { id: BOX, seq: 0 })),
        Reply::Blob(blob(7))
    );
    assert!(Mailbox::restore(&[0xff], MemBlobs::default()).is_err());
}

/// What a mailbox no longer refers to must leave the blob keeper too.
#[test]
fn acked_and_expired_blobs_leave_the_keeper() {
    let (mut mailbox, mut owner) = paired();
    for byte in [7, 8, 9] {
        put(&mut mailbox, NOW, BOX, byte);
    }
    let ack = owner.sign(Op::Ack {
        id: BOX,
        seqs: vec![1],
    });
    send(&mut mailbox, NOW, ack);
    let state = mailbox.to_bytes();
    let blobs = mailbox.into_blobs();
    assert!(blobs.get(0).is_some() && blobs.get(1).is_none() && blobs.get(2).is_some());

    let mut mailbox = Mailbox::restore(&state, blobs).unwrap();
    send(
        &mut mailbox,
        NOW + BLOB_TTL_SECS,
        owner.sign(Op::List { ids: vec![BOX] }),
    );
    let blobs = mailbox.into_blobs();
    assert!(blobs.get(0).is_none() && blobs.get(2).is_none());
}

/// A blob file can be lost or damaged. The owner must not be stuck on it.
#[test]
fn a_blob_the_keeper_lost_is_listed_no_more() {
    let (mut mailbox, mut owner) = paired();
    put(&mut mailbox, NOW, BOX, 7);
    put(&mut mailbox, NOW, BOX, 8);
    let state = mailbox.to_bytes();
    let mut blobs = mailbox.into_blobs();
    blobs.delete(0);
    let mut mailbox = Mailbox::restore(&state, blobs).unwrap();

    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 0 })),
        Reply::Refused(Refusal::BadBlob)
    );
    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::List { ids: vec![BOX] })),
        Reply::Listed(vec![vec![1]])
    );
}

/// Requests to a personal mailbox must keep their bytes: phones and
/// mailboxes are updated at different times.
#[test]
fn personal_requests_keep_their_wire_form() {
    let hex = |bytes: Vec<u8>| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let put = Request::open(Op::Put {
        id: BOX,
        blob: vec![7; 4],
    });
    let mut owner = OwnerKey::new(Secret::new(MRK), 41);
    let add = owner.sign(Op::BoxAdd {
        ids: vec![BoxId([2; 32])],
    });

    assert_eq!(
        hex(put.to_bytes()),
        "81820282582001010101010101010101010101010101010101010101010101010101010101014407070707"
    );
    assert_eq!(
        hex(add.to_bytes()),
        "82820181815820020202020202020202020202020202020202020202020202020202020202020282182a\
         5820f01d6e99fafa2307a685bbf0cfc29460b6e5a6b328e4ac0e36e052b569ba0d4c"
    );
    assert_eq!(hex(Reply::Refused(Refusal::Full).to_bytes()), "82038102");
}

/// The operations of public mailboxes mean nothing here, whoever sends them.
#[test]
fn public_operations_are_refused() {
    let (mut mailbox, mut owner) = paired();
    let register = Op::Register {
        challenge: vec![0; 60],
        solution: vec![0; 32],
        mrk: MRK,
    };
    let delete = Op::BoxDel { ids: vec![BOX] };

    for op in [Op::RegHello, register.clone(), Op::Unregister] {
        let reply = send(&mut mailbox, NOW, Request::open(op));
        assert_eq!(reply, Reply::Refused(Refusal::NotOwner));
    }
    for op in [Op::RegHello, register, Op::Unregister, delete] {
        let reply = send(&mut mailbox, NOW, owner.sign(op));
        assert_eq!(reply, Reply::Refused(Refusal::Malformed));
    }
    assert_eq!(put(&mut mailbox, NOW, BOX, 7), Reply::Done);
}

/// A request signed for a registration at a public mailbox is not the
/// owner's, even with the owner's secret.
#[test]
fn request_naming_a_registration_is_refused() {
    let (mut mailbox, _) = paired();
    let mut tenant = OwnerKey::for_tenant(Secret::new(MRK), 100, TenantId([9; 16]));

    let reply = send(&mut mailbox, NOW, tenant.sign(Op::List { ids: vec![BOX] }));
    assert_eq!(reply, Reply::Refused(Refusal::NotOwner));
}

#[test]
fn garbage_request_is_refused() {
    let (mut mailbox, _) = paired();

    assert_eq!(
        Reply::from_bytes(&mailbox.handle(NOW, &[1, 2, 3])).unwrap(),
        Reply::Refused(Refusal::Malformed)
    );
}

#[test]
fn box_numbers_differ_by_day_direction_contact_and_mailbox() {
    let (crs, other) = (Secret::new([1; 32]), Secret::new([2; 32]));
    let epoch = sc_mailbox::epoch_of(NOW);
    let (ab, ba) = (BoxDirection::AToB, BoxDirection::BToA);
    let id = sc_mailbox::box_id(&crs, ab, epoch, "one.onion");

    assert_ne!(id, sc_mailbox::box_id(&crs, ab, epoch + 1, "one.onion"));
    assert_ne!(id, sc_mailbox::box_id(&crs, ba, epoch, "one.onion"));
    assert_ne!(id, sc_mailbox::box_id(&other, ab, epoch, "one.onion"));
    assert_ne!(id, sc_mailbox::box_id(&crs, ab, epoch, "two.onion"));
    let later = sc_mailbox::epoch_of(NOW + 1);
    assert_eq!(id, sc_mailbox::box_id(&crs, ab, later, "one.onion"));
}

#[test]
fn blobs_have_one_size_and_open_only_for_the_pair() {
    let (crs, other) = (Secret::new([1; 32]), Secret::new([2; 32]));
    let seal = |part: &[u8]| {
        let (to, kind) = (BoxDirection::AToB, FrameKind::MessageEnd);
        sc_mailbox::seal_blob(&crs, to, kind, part, BlockSize::Text).unwrap()
    };
    let (short, long) = (seal(b"hi"), seal(&[1; 900]));

    assert_eq!((short.len(), long.len()), (BLOCK_LEN, BLOCK_LEN));
    let opened = sc_mailbox::open_blob(&crs, BoxDirection::AToB, &short).unwrap();
    assert_eq!(opened, (FrameKind::MessageEnd, b"hi".to_vec()));
    assert!(sc_mailbox::open_blob(&other, BoxDirection::AToB, &short).is_err());
    assert!(sc_mailbox::open_blob(&crs, BoxDirection::BToA, &short).is_err());
}

/// Opens the blobs of a box as the owner does, numbering them from 1.
fn opened(crs: &Secret, blobs: &[&Vec<u8>]) -> Vec<(u64, FrameKind, Vec<u8>)> {
    blobs
        .iter()
        .zip(1..)
        .map(|(blob, seq)| {
            let (kind, body) = sc_mailbox::open_blob(crs, BoxDirection::AToB, blob).unwrap();
            (seq, kind, body)
        })
        .collect()
}

#[test]
fn long_message_is_joined_from_its_parts() {
    let crs = Secret::new([1; 32]);
    let message: Vec<u8> = (0..2500u32).map(|n| n as u8).collect();
    let blobs = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &message).unwrap();

    // Three parts and a filler.
    assert_eq!(blobs.len(), 4);
    assert!(blobs.iter().all(|blob| blob.len() == BLOCK_LEN));
    let joined = sc_mailbox::join_parts(&opened(&crs, &blobs.iter().collect::<Vec<_>>()));
    assert_eq!(joined.messages, [message]);
    assert_eq!(joined.done, [4, 1, 2, 3]);
}

/// The mailbox sees 1, 2, 4 or 8 small blobs, not the exact number of parts:
/// the length of a text and the kind of a control message show less.
#[test]
fn small_blobs_come_in_powers_of_two() {
    const CHUNK: usize = sc_proto::BODY_MAX - sc_proto::MSG_TAG_LEN - sc_proto::DEPOSIT_INDEX_LEN;
    let crs = Secret::new([1; 32]);

    for (parts, expected) in (1..=8).zip([1, 2, 4, 4, 8, 8, 8, 8]) {
        let message = vec![7u8; parts * CHUNK];
        let blobs = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &message).unwrap();

        assert_eq!(blobs.len(), expected, "{parts} parts");
        assert!(blobs.iter().all(|blob| blob.len() == BLOCK_LEN));
        let joined = sc_mailbox::join_parts(&opened(&crs, &blobs.iter().collect::<Vec<_>>()));
        assert_eq!(joined.messages, [message]);
        assert_eq!(joined.done.len(), expected);
    }
}

/// A filler is deleted wherever it is found, also before its message is
/// whole.
#[test]
fn a_filler_is_deleted_without_its_message() {
    let crs = Secret::new([1; 32]);
    let blobs = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &[7u8; 2500]).unwrap();

    let joined = sc_mailbox::join_parts(&opened(&crs, &[&blobs[0], &blobs[3]]));

    assert!(joined.messages.is_empty());
    assert_eq!(joined.done, [2]);
}

#[test]
fn media_is_one_blob_of_its_size() {
    let crs = Secret::new([1; 32]);
    for kind in [MediaKind::Voice, MediaKind::Image] {
        let message = vec![7; kind.sealed_len()];
        let blobs = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &message).unwrap();

        assert_eq!(blobs.len(), 1);
        assert_eq!(blobs[0].len(), kind.block().bytes());
        let joined = sc_mailbox::join_parts(&opened(&crs, &[&blobs[0]]));
        assert_eq!(joined.messages, [message]);
    }
}

#[test]
fn a_message_too_long_for_any_blob_is_refused() {
    let crs = Secret::new([1; 32]);
    let message = vec![7; MediaKind::Image.sealed_len() + 1];

    assert!(sc_mailbox::seal_message(&crs, BoxDirection::AToB, &message).is_err());
}

#[test]
fn the_mailbox_takes_the_three_blob_sizes_only() {
    let (mut mailbox, _) = paired();

    for (len, taken) in [(64 * 1024, true), (512 * 1024, true), (2048, false)] {
        let put = Request::open(Op::Put {
            id: BOX,
            blob: vec![0; len],
        });

        assert_eq!(send(&mut mailbox, NOW, put) == Reply::Done, taken, "{len}");
    }
}

#[test]
fn repeated_parts_are_joined_once() {
    let crs = Secret::new([1; 32]);
    let message = vec![7u8; 2500];
    let first = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &message).unwrap();
    let again = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &message).unwrap();
    let in_box = [&first[0], &again[0], &again[1], &again[2]];

    let joined = sc_mailbox::join_parts(&opened(&crs, &in_box));

    assert_eq!(joined.messages, [message]);
    assert_eq!(joined.done, [1, 2, 3, 4]);
}

#[test]
fn unfinished_message_stays_at_the_mailbox() {
    let crs = Secret::new([1; 32]);
    let (long, short) = (vec![7u8; 2500], b"short".to_vec());
    let unfinished = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &long).unwrap();
    let whole = sc_mailbox::seal_message(&crs, BoxDirection::AToB, &short).unwrap();
    let in_box = [&unfinished[0], &whole[0], &unfinished[2]];

    let joined = sc_mailbox::join_parts(&opened(&crs, &in_box));

    assert_eq!(joined.messages, [short]);
    assert_eq!(joined.done, [2]);
}

#[test]
fn part_without_a_header_is_deleted() {
    let joined = sc_mailbox::join_parts(&[(4, FrameKind::MessageEnd, b"short".to_vec())]);

    assert!(joined.messages.is_empty());
    assert_eq!(joined.done, [4]);
}

/// Takes every blob and keeps none: the limits count sizes, not contents.
/// どの塊も受け取り、保管しない。上限が数えるのは大きさで、中身ではない。
struct Nowhere;

impl Blobs for Nowhere {
    fn put(&mut self, _: u64, _: &[u8]) -> Result<(), sc_mailbox::Error> {
        Ok(())
    }

    fn get(&self, _: u64) -> Option<Vec<u8>> {
        None
    }

    fn delete(&mut self, _: u64) {}
}

/// Each box has room left, yet the mailbox as a whole is full: the disk of
/// its owner is not there to be filled box by box.
/// どの箱にも空きがあるが、預かり役の全体が一杯。持ち主のディスクは、箱を増やせば
/// いくらでも埋められるものではない。
#[test]
fn full_mailbox_refuses_deposits() {
    let image = vec![0; BlockSize::Image.bytes()];
    let per_box = BOX_QUOTA_BYTES / image.len();
    let full_boxes = MAILBOX_QUOTA_BYTES / (per_box * image.len());
    let ids: Vec<BoxId> = (0..=full_boxes).map(|at| BoxId([at as u8; 32])).collect();

    let mut mailbox = Mailbox::with_blobs(Nowhere);
    let qr = mailbox.begin_pairing(ONION, &pair_auth(), NOW).unwrap();
    let mut ask =
        |request: Request| Reply::from_bytes(&mailbox.handle(NOW, &request.to_bytes())).unwrap();
    assert_eq!(ask(pair_request(&qr)), Reply::Done);
    let mut owner = OwnerKey::new(Secret::new(MRK), 0);
    assert_eq!(
        ask(owner.sign(Op::BoxAdd { ids: ids.clone() })),
        Reply::Done
    );
    let mut put = |id: BoxId| {
        let blob = image.clone();

        ask(Request::open(Op::Put { id, blob }))
    };

    for id in &ids[..full_boxes] {
        for _ in 0..per_box {
            assert_eq!(put(*id), Reply::Done);
        }
    }

    assert_eq!(put(ids[full_boxes]), Reply::Refused(Refusal::Full));
    // The same answer for a box that is not registered.
    assert_eq!(put(BoxId([0xff; 32])), Reply::Refused(Refusal::Full));
}
