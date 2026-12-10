//! Public mailbox tests: registration, owner proof, separation of
//! registrations, limits, expiry, storage.
//! 公開の預かり役の試験: 登録、持ち主の証明、登録どうしの分離、上限、期限、保存。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use sc_crypto::Secret;
use sc_mailbox::{
    BLOB_TTL_SECS, BOX_QUOTA_BYTES, BOX_TTL_SECS, Blobs, BoxId, CHALLENGE_TTL_SECS, Error, Load,
    Mailbox, Op, OwnerKey, PUZZLE_SOLUTION_LEN, PublicMailbox, PublicSettings, Puzzle,
    REG_EFFORT_MAX, Refusal, Reply, Request, STRAY_HOLD_SECS, Save, TENANT_BOXES_MAX,
    TENANT_IDLE_SECS, TENANT_QUOTA_BYTES, TenantId,
};
use sc_proto::BLOCK_LEN;

const NOW: u64 = 1_800_000_000;
const ONION: &str = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.onion";
const MRK: [u8; 32] = [5; 32];
const BOX: BoxId = BoxId([1; 32]);
const IMAGE_BLOB: usize = 512 * 1024;
const IDLE: Load = Load { disk_percent: 10 };
// Every proof passes at effort 1, so a test registers in one try.
const EASY: PublicSettings = PublicSettings {
    effort: 1,
    tenants_max: 1000,
    boxes_max: 100_000,
};

/// Blobs in memory that the test can still look at.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<BTreeMap<u64, Vec<u8>>>>);

impl Blobs for Shared {
    fn put(&mut self, seq: u64, blob: &[u8]) -> Result<(), Error> {
        self.0.borrow_mut().insert(seq, blob.to_vec());
        Ok(())
    }

    fn get(&self, seq: u64) -> Option<Vec<u8>> {
        self.0.borrow().get(&seq).cloned()
    }

    fn delete(&mut self, seq: u64) {
        self.0.borrow_mut().remove(&seq);
    }
}

impl Shared {
    fn count(&self) -> usize {
        self.0.borrow().len()
    }
}

type Public = PublicMailbox<Shared>;

fn mailbox() -> (Public, Shared) {
    let blobs = Shared::default();

    (
        PublicMailbox::with_blobs(ONION, EASY, blobs.clone()).unwrap(),
        blobs,
    )
}

fn send_at(mailbox: &mut Public, now: u64, load: Load, request: Request) -> Reply {
    Reply::from_bytes(&mailbox.handle(now, load, &request.to_bytes()).reply).unwrap()
}

fn send(mailbox: &mut Public, now: u64, request: Request) -> Reply {
    send_at(mailbox, now, IDLE, request)
}

fn challenge(mailbox: &mut Public, now: u64) -> (Vec<u8>, u32) {
    match send(mailbox, now, Request::open(Op::RegHello)) {
        Reply::Challenge { challenge, effort } => (challenge, effort),
        other => panic!("no challenge: {other:?}"),
    }
}

fn solve(onion: &str, challenge: &[u8], effort: u32) -> Vec<u8> {
    let solution = Puzzle::new(onion, challenge, effort).solve([0; 16], || true);

    solution.unwrap().to_vec()
}

fn register_request(challenge: &[u8], solution: &[u8]) -> Request {
    Request::open(Op::Register {
        challenge: challenge.to_vec(),
        solution: solution.to_vec(),
        mrk: MRK,
    })
}

/// Registers and returns the owner's signing state.
fn register(mailbox: &mut Public, now: u64) -> OwnerKey {
    let (challenge, effort) = challenge(mailbox, now);
    let solution = solve(ONION, &challenge, effort);
    let Reply::Registered(tenant) = send(mailbox, now, register_request(&challenge, &solution))
    else {
        panic!("not registered");
    };

    OwnerKey::for_tenant(Secret::new(MRK), 0, tenant)
}

/// A registration with one box.
fn registered() -> (Public, Shared, OwnerKey) {
    let (mut mailbox, blobs) = mailbox();
    let mut owner = register(&mut mailbox, NOW);
    let added = send(&mut mailbox, NOW, owner.sign(Op::BoxAdd { ids: vec![BOX] }));
    assert_eq!(added, Reply::Done);

    (mailbox, blobs, owner)
}

fn put_of(id: BoxId, byte: u8, len: usize) -> Request {
    Request::open(Op::Put {
        id,
        blob: vec![byte; len],
    })
}

fn put(mailbox: &mut Public, now: u64, id: BoxId, byte: u8) -> Reply {
    send(mailbox, now, put_of(id, byte, BLOCK_LEN))
}

/// True when a deposit into a box the mailbox does not know was answered
/// like an accepted one and nothing was kept (spec 6.4).
fn dropped(mailbox: &mut Public, now: u64, id: BoxId, byte: u8) -> bool {
    let before = mailbox.stored_seqs();
    let reply = put(mailbox, now, id, byte);
    let kept = mailbox.stored_seqs();

    reply == Reply::Done && kept.iter().all(|seq| before.contains(seq))
}

fn list(mailbox: &mut Public, now: u64, owner: &mut OwnerKey, ids: Vec<BoxId>) -> Reply {
    send(mailbox, now, owner.sign(Op::List { ids }))
}

fn refused(why: Refusal) -> Reply {
    Reply::Refused(why)
}

fn box_ids(first: u32, count: u32) -> Vec<BoxId> {
    let id_of = |n: u32| {
        let mut id = [0xbb; 32];
        id[..4].copy_from_slice(&n.to_be_bytes());
        BoxId(id)
    };

    (first..first + count).map(id_of).collect()
}

// ---- registration ----

#[test]
fn a_registered_owner_collects_what_anyone_deposits() {
    let (mut mailbox, _, mut owner) = registered();
    assert_eq!(mailbox.tenants(), 1);

    // A sender needs no key, only the box number.
    let stored = mailbox.handle(NOW, IDLE, &put_of(BOX, 7, BLOCK_LEN).to_bytes());
    assert_eq!(Reply::from_bytes(&stored.reply).unwrap(), Reply::Done);
    assert!(stored.deposit_for.is_some());
    assert_eq!(put(&mut mailbox, NOW, BOX, 8), Reply::Done);

    let listed = list(&mut mailbox, NOW, &mut owner, vec![BoxId([9; 32]), BOX]);
    assert_eq!(listed, Reply::Listed(vec![vec![], vec![0, 1]]));
    let got = send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 1 }));
    assert_eq!(got, Reply::Blob(vec![8; BLOCK_LEN]));

    let ack = owner.sign(Op::Ack {
        id: BOX,
        seqs: vec![0],
    });
    assert_eq!(send(&mut mailbox, NOW, ack), Reply::Done);
    let listed = list(&mut mailbox, NOW, &mut owner, vec![BOX]);
    assert_eq!(listed, Reply::Listed(vec![vec![1]]));
    let gone = send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 0 }));
    assert_eq!(gone, refused(Refusal::BadBlob));
}

#[test]
fn a_challenge_registers_once() {
    let (mut mailbox, _) = mailbox();
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let request = register_request(&challenge, &solve(ONION, &challenge, effort));

    assert!(matches!(
        send(&mut mailbox, NOW, request.clone()),
        Reply::Registered(_)
    ));
    assert_eq!(
        send(&mut mailbox, NOW, request),
        refused(Refusal::BadPuzzle)
    );
    assert_eq!(mailbox.tenants(), 1);
}

#[test]
fn a_challenge_expires() {
    let (mut mailbox, _) = mailbox();
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let request = register_request(&challenge, &solve(ONION, &challenge, effort));
    let late = NOW + CHALLENGE_TTL_SECS;

    assert_eq!(
        send(&mut mailbox, late, request.clone()),
        refused(Refusal::BadPuzzle)
    );
    assert!(matches!(
        send(&mut mailbox, late - 1, request),
        Reply::Registered(_)
    ));
}

#[test]
fn a_changed_or_foreign_challenge_is_refused() {
    let (mut mailbox, _) = mailbox();
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let solution = solve(ONION, &challenge, effort);

    // Every byte is under the MAC: the expiry and the effort cannot be changed.
    for at in 0..challenge.len() {
        let mut changed = challenge.clone();
        changed[at] ^= 1;
        let request = register_request(&changed, &solve(ONION, &changed, effort));
        assert_eq!(
            send(&mut mailbox, NOW, request),
            refused(Refusal::BadPuzzle),
            "byte {at}"
        );
    }
    for cut in [&challenge[1..], &[][..]] {
        let request = register_request(cut, &solution);
        assert_eq!(
            send(&mut mailbox, NOW, request),
            refused(Refusal::BadPuzzle)
        );
    }

    // Another mailbox's challenge, also one with the same address after a
    // restart: the key that signs challenges is new at every start.
    let (mut other, _) = self::mailbox();
    let request = register_request(&challenge, &solution);
    assert_eq!(send(&mut other, NOW, request), refused(Refusal::BadPuzzle));
    assert_eq!(mailbox.tenants() + other.tenants(), 0);
}

#[test]
fn a_wrong_solution_is_refused() {
    let (mut mailbox, _) = mailbox();
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let solution = solve(ONION, &challenge, effort);

    // Solved for the address of another mailbox: a challenge passed on.
    let relayed = solve("another.onion", &challenge, effort);
    let mut changed = solution.clone();
    changed[20] ^= 1;
    let wrong = [
        relayed,
        changed,
        vec![0; PUZZLE_SOLUTION_LEN],
        solution[1..].to_vec(),
        vec![0; 4096],
    ];
    for solution in wrong {
        let request = register_request(&challenge, &solution);
        assert_eq!(
            send(&mut mailbox, NOW, request),
            refused(Refusal::BadPuzzle)
        );
    }

    // The challenge is still good for the right solution.
    let request = register_request(&challenge, &solution);
    assert!(matches!(
        send(&mut mailbox, NOW, request),
        Reply::Registered(_)
    ));
}

#[test]
fn the_solution_must_reach_the_effort_asked() {
    let hard = PublicSettings {
        effort: REG_EFFORT_MAX,
        ..EASY
    };
    let mut mailbox = PublicMailbox::new(ONION, hard).unwrap();
    let Reply::Challenge { challenge, effort } = Reply::from_bytes(
        &mailbox
            .handle(NOW, IDLE, &Request::open(Op::RegHello).to_bytes())
            .reply,
    )
    .unwrap() else {
        panic!("no challenge");
    };
    assert_eq!(effort, REG_EFFORT_MAX);

    // Solved as if the mailbox had asked for effort 1.
    let cheap = solve(ONION, &challenge, 1);
    let reply = mailbox.handle(NOW, IDLE, &register_request(&challenge, &cheap).to_bytes());
    assert_eq!(
        Reply::from_bytes(&reply.reply).unwrap(),
        refused(Refusal::BadPuzzle)
    );
}

#[test]
fn effort_rises_with_registrations_and_fullness() {
    let settings = PublicSettings {
        effort: 3,
        tenants_max: 80,
        boxes_max: 100_000,
    };
    let blobs = Shared::default();
    let mut mailbox = PublicMailbox::with_blobs(ONION, settings, blobs).unwrap();
    let effort_at = |mailbox: &mut Public, now: u64, disk_percent: u8| {
        let hello = Request::open(Op::RegHello);
        match send_at(mailbox, now, Load { disk_percent }, hello) {
            Reply::Challenge { effort, .. } => effort,
            other => panic!("no challenge: {other:?}"),
        }
    };
    assert_eq!(effort_at(&mut mailbox, NOW, 10), 3);

    // 32 registrations within the hour double it.
    for _ in 0..32 {
        register(&mut mailbox, NOW);
    }
    assert_eq!(effort_at(&mut mailbox, NOW, 10), 6);
    // They still count in the next hour, and no longer two hours on.
    assert_eq!(effort_at(&mut mailbox, NOW + 3600, 10), 6);
    assert_eq!(effort_at(&mut mailbox, NOW + 7200, 10), 3);

    // Half full (40 of 80 registrations) doubles it; so does a disk at
    // half, three quarters and seven eighths of the 80 % limit.
    let later = NOW + 7200;
    for _ in 0..8 {
        register(&mut mailbox, later);
    }
    let quiet = later + 7200;
    assert_eq!(effort_at(&mut mailbox, quiet, 10), 6);
    assert_eq!(effort_at(&mut mailbox, quiet, 60), 12);
    assert_eq!(effort_at(&mut mailbox, quiet, 70), 24);
    // Never more than four doublings, and never above the fixed ceiling.
    for _ in 0..32 {
        register(&mut mailbox, quiet);
    }
    assert_eq!(effort_at(&mut mailbox, quiet, 79), 48);

    let steep = PublicSettings {
        effort: u32::MAX,
        ..EASY
    };
    let mut mailbox = PublicMailbox::with_blobs(ONION, steep, Shared::default()).unwrap();
    assert_eq!(effort_at(&mut mailbox, NOW, 10), REG_EFFORT_MAX);
}

// ---- owner proof ----

#[test]
fn owner_operations_need_the_registration_and_its_secret() {
    let (mut mailbox, _, mut owner) = registered();
    put(&mut mailbox, NOW, BOX, 7);
    let op = || Op::List { ids: vec![BOX] };
    let tenant = owner.sign(op()).tenant().unwrap();

    let mut wrong_secret = OwnerKey::for_tenant(Secret::new([6; 32]), 100, tenant);
    let mut unknown = OwnerKey::for_tenant(Secret::new(MRK), 100, TenantId([9; 16]));
    // The right secret without the registration's number, as for a personal mailbox.
    let mut unnamed = OwnerKey::new(Secret::new(MRK), 100);
    let strangers = [
        wrong_secret.sign(op()),
        unknown.sign(op()),
        unnamed.sign(op()),
        Request::open(op()),
    ];
    for request in strangers {
        assert_eq!(send(&mut mailbox, NOW, request), refused(Refusal::NotOwner));
    }

    assert_eq!(
        list(&mut mailbox, NOW, &mut owner, vec![BOX]),
        Reply::Listed(vec![vec![0]])
    );
}

#[test]
fn replayed_and_older_owner_requests_are_refused() {
    let (mut mailbox, _, mut owner) = registered();
    let first = owner.sign(Op::BoxAdd { ids: box_ids(0, 1) });
    let second = owner.sign(Op::BoxDel { ids: box_ids(0, 1) });

    // Out of order: the later request first, then the earlier one.
    assert_eq!(send(&mut mailbox, NOW, second.clone()), Reply::Done);
    assert_eq!(send(&mut mailbox, NOW, first), refused(Refusal::NotOwner));
    assert_eq!(send(&mut mailbox, NOW, second), refused(Refusal::NotOwner));
}

#[test]
fn a_request_signed_for_another_registration_is_refused() {
    let (mut mailbox, _, mut owner) = registered();
    // A second registration with the same secret: its number is under the MAC.
    let mut twin = register(&mut mailbox, NOW);
    let for_twin = twin.sign(Op::Unregister).tenant().unwrap();
    let mut crossed = OwnerKey::for_tenant(Secret::new([6; 32]), 100, for_twin);

    assert_eq!(
        send(&mut mailbox, NOW, crossed.sign(Op::Unregister)),
        refused(Refusal::NotOwner)
    );
    assert_eq!(mailbox.tenants(), 2);
    assert_eq!(
        list(&mut mailbox, NOW, &mut owner, vec![BOX]),
        Reply::Listed(vec![vec![]])
    );
}

#[test]
fn operations_of_personal_mailboxes_and_garbage_are_refused() {
    let (mut mailbox, _, mut owner) = registered();
    let pair = Op::Pair {
        proof: [0; 32],
        admin_pk: [0; 32],
        mrk: MRK,
    };
    let key_ops = [Op::AuthAdd { pk: [8; 32] }, Op::AuthDel { pk: [8; 32] }];

    assert_eq!(
        send(&mut mailbox, NOW, Request::open(pair)),
        refused(Refusal::Malformed)
    );
    for op in key_ops {
        assert_eq!(
            send(&mut mailbox, NOW, owner.sign(op)),
            refused(Refusal::Malformed)
        );
    }
    for garbage in [&[][..], &[1, 2, 3], &[0xff; 64]] {
        let reply = mailbox.handle(NOW, IDLE, garbage);
        assert_eq!(
            Reply::from_bytes(&reply.reply).unwrap(),
            refused(Refusal::Malformed)
        );
    }
    // A reply is no request.
    let reply = mailbox.handle(NOW, IDLE, &Reply::Done.to_bytes());
    assert_eq!(
        Reply::from_bytes(&reply.reply).unwrap(),
        refused(Refusal::Malformed)
    );
}

// ---- one registration cannot touch another ----

#[test]
fn another_registration_cannot_read_or_delete_blobs() {
    let (mut mailbox, blobs, mut owner) = registered();
    let mut other = register(&mut mailbox, NOW);
    put(&mut mailbox, NOW, BOX, 7);

    // The box reads as empty, the blob as unknown, and nothing is deleted.
    assert_eq!(
        list(&mut mailbox, NOW, &mut other, vec![BOX]),
        Reply::Listed(vec![vec![]])
    );
    let get = other.sign(Op::Get { id: BOX, seq: 0 });
    assert_eq!(send(&mut mailbox, NOW, get), refused(Refusal::BadBlob));
    let ack = other.sign(Op::Ack {
        id: BOX,
        seqs: vec![0],
    });
    assert_eq!(send(&mut mailbox, NOW, ack), Reply::Done);
    let delete = other.sign(Op::BoxDel { ids: vec![BOX] });
    assert_eq!(send(&mut mailbox, NOW, delete), Reply::Done);
    assert_eq!(
        send(&mut mailbox, NOW, other.sign(Op::Unregister)),
        Reply::Done
    );

    assert_eq!(blobs.count(), 1);
    assert_eq!(
        list(&mut mailbox, NOW, &mut owner, vec![BOX]),
        Reply::Listed(vec![vec![0]])
    );
    let got = send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 0 }));
    assert_eq!(got, Reply::Blob(vec![7; BLOCK_LEN]));
}

#[test]
fn a_box_belongs_to_the_registration_that_added_it_first() {
    let (mut mailbox, _, mut owner) = registered();
    let mut squatter = register(&mut mailbox, NOW);
    let own = BoxId([2; 32]);

    // Taking a box that is in use is passed over without a word; the rest
    // of the request is carried out.
    let add = squatter.sign(Op::BoxAdd {
        ids: vec![BOX, own],
    });
    assert_eq!(send(&mut mailbox, NOW, add), Reply::Done);
    put(&mut mailbox, NOW, BOX, 7);
    put(&mut mailbox, NOW, own, 8);

    assert_eq!(
        list(&mut mailbox, NOW, &mut squatter, vec![BOX, own]),
        Reply::Listed(vec![vec![], vec![1]])
    );
    assert_eq!(
        list(&mut mailbox, NOW, &mut owner, vec![BOX, own]),
        Reply::Listed(vec![vec![0], vec![]])
    );

    // Once the first owner lets go of it, the box is free.
    let delete = owner.sign(Op::BoxDel { ids: vec![BOX] });
    assert_eq!(send(&mut mailbox, NOW, delete), Reply::Done);
    assert!(dropped(&mut mailbox, NOW, BOX, 9));
    let add = squatter.sign(Op::BoxAdd { ids: vec![BOX] });
    assert_eq!(send(&mut mailbox, NOW, add), Reply::Done);
    assert_eq!(put(&mut mailbox, NOW, BOX, 9), Reply::Done);
}

/// A new contact may deposit a moment before the owner registers its box.
/// The answer cannot say so, so the blob waits for the registration.
#[test]
fn a_deposit_shortly_before_its_box_is_registered_is_kept() {
    let (mut mailbox, blobs, mut owner) = registered();
    let (early, late) = (BoxId([8; 32]), BoxId([9; 32]));

    assert!(dropped(&mut mailbox, NOW, early, 7));
    assert!(dropped(&mut mailbox, NOW, late, 7));
    assert_eq!(blobs.count(), 0);

    let soon = NOW + STRAY_HOLD_SECS - 1;
    let add = owner.sign(Op::BoxAdd { ids: vec![early] });
    assert_eq!(send(&mut mailbox, soon, add), Reply::Done);
    assert_eq!(
        list(&mut mailbox, soon, &mut owner, vec![early]),
        Reply::Listed(vec![vec![0]])
    );
    assert_eq!(blobs.count(), 1);

    // Registered too late: the blob is gone.
    let add = owner.sign(Op::BoxAdd { ids: vec![late] });
    assert_eq!(send(&mut mailbox, soon + 1, add), Reply::Done);
    assert_eq!(
        list(&mut mailbox, soon + 1, &mut owner, vec![late]),
        Reply::Listed(vec![vec![]])
    );
}

/// A blob that waited for its box is stored like any deposit: taken back
/// when the app could not store the registration.
#[test]
fn a_held_deposit_is_taken_back_when_storing_fails() {
    let (mut mailbox, blobs, mut owner) = registered();
    mailbox.take_changes();
    mailbox.settle(Save::Done);
    let early = BoxId([8; 32]);
    assert!(dropped(&mut mailbox, NOW, early, 7));

    let add = owner.sign(Op::BoxAdd { ids: vec![early] });
    assert_eq!(send(&mut mailbox, NOW, add), Reply::Done);
    assert_eq!(blobs.count(), 1);
    mailbox.take_changes();
    mailbox.settle(Save::Failed);

    assert_eq!((mailbox.boxes(), blobs.count()), (1, 0));
}

// ---- limits ----

#[test]
fn deposits_need_a_registered_box_and_a_fixed_size() {
    let (mut mailbox, _, _) = registered();

    assert!(dropped(&mut mailbox, NOW, BoxId([9; 32]), 7));
    for (len, taken) in [
        (64 * 1024, true),
        (IMAGE_BLOB, true),
        (2048, false),
        (0, false),
    ] {
        let reply = send(&mut mailbox, NOW, put_of(BOX, 0, len));
        assert_eq!(reply == Reply::Done, taken, "{len}");
    }
}

#[test]
fn a_full_box_and_a_full_registration_refuse_deposits() {
    let (mut mailbox, _, mut owner) = registered();
    let boxes = box_ids(0, 5);
    let add = owner.sign(Op::BoxAdd { ids: boxes.clone() });
    send(&mut mailbox, NOW, add);
    let per_box = BOX_QUOTA_BYTES / IMAGE_BLOB;

    // 16 MB fill one box; four boxes hold the registration's 64 MB.
    for id in &boxes[..4] {
        for _ in 0..per_box {
            assert_eq!(
                send(&mut mailbox, NOW, put_of(*id, 0, IMAGE_BLOB)),
                Reply::Done
            );
        }
    }
    assert_eq!(per_box * 4 * IMAGE_BLOB, TENANT_QUOTA_BYTES);
    assert_eq!(
        send(&mut mailbox, NOW, put_of(boxes[0], 0, BLOCK_LEN)),
        refused(Refusal::Full)
    );
    assert_eq!(
        send(&mut mailbox, NOW, put_of(boxes[4], 0, BLOCK_LEN)),
        refused(Refusal::Full)
    );

    // Another registration is not affected.
    let mut other = register(&mut mailbox, NOW);
    let theirs = BoxId([3; 32]);
    send(
        &mut mailbox,
        NOW,
        other.sign(Op::BoxAdd { ids: vec![theirs] }),
    );
    assert_eq!(put(&mut mailbox, NOW, theirs, 0), Reply::Done);

    // Collecting makes room again.
    let ack = owner.sign(Op::Ack {
        id: boxes[0],
        seqs: vec![0],
    });
    send(&mut mailbox, NOW, ack);
    assert_eq!(
        send(&mut mailbox, NOW, put_of(boxes[4], 0, IMAGE_BLOB)),
        Reply::Done
    );
}

#[test]
fn a_registration_holds_4096_boxes() {
    let (mut mailbox, _, mut owner) = registered();
    let most = box_ids(0, TENANT_BOXES_MAX as u32 - 1);

    assert_eq!(
        send(
            &mut mailbox,
            NOW,
            owner.sign(Op::BoxAdd { ids: most.clone() })
        ),
        Reply::Done
    );
    // Adding known boxes again only renews them.
    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::BoxAdd { ids: most })),
        Reply::Done
    );
    let more = box_ids(1_000_000, 2);
    assert_eq!(
        send(
            &mut mailbox,
            NOW,
            owner.sign(Op::BoxAdd { ids: more.clone() })
        ),
        refused(Refusal::TooMany)
    );
    // Refused as a whole: none of the two was added.
    assert!(dropped(&mut mailbox, NOW, more[0], 0));

    // After one is taken back, one fits.
    let delete = owner.sign(Op::BoxDel { ids: vec![BOX] });
    send(&mut mailbox, NOW, delete);
    let one = owner.sign(Op::BoxAdd {
        ids: more[..1].to_vec(),
    });
    assert_eq!(send(&mut mailbox, NOW, one), Reply::Done);
}

#[test]
fn the_mailbox_holds_no_more_boxes_and_registrations_than_set() {
    let small = PublicSettings {
        effort: 1,
        tenants_max: 2,
        boxes_max: 3,
    };
    let mut mailbox = PublicMailbox::with_blobs(ONION, small, Shared::default()).unwrap();
    let mut first = register(&mut mailbox, NOW);
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let mut second = register(&mut mailbox, NOW);

    // Full: no challenge is given, and one solved earlier is no longer taken.
    assert_eq!(
        send(&mut mailbox, NOW, Request::open(Op::RegHello)),
        refused(Refusal::NoRoom)
    );
    let late = register_request(&challenge, &solve(ONION, &challenge, effort));
    assert_eq!(send(&mut mailbox, NOW, late), refused(Refusal::NoRoom));

    let add = first.sign(Op::BoxAdd { ids: box_ids(0, 2) });
    assert_eq!(send(&mut mailbox, NOW, add), Reply::Done);
    let add = second.sign(Op::BoxAdd {
        ids: box_ids(10, 2),
    });
    assert_eq!(send(&mut mailbox, NOW, add), refused(Refusal::NoRoom));

    // A registration that ends makes room for another.
    assert_eq!(
        send(&mut mailbox, NOW, first.sign(Op::Unregister)),
        Reply::Done
    );
    register(&mut mailbox, NOW);
}

#[test]
fn a_filling_disk_stops_registrations_then_deposits() {
    let (mut mailbox, _, _) = registered();
    let at = |disk_percent| Load { disk_percent };
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let solved = register_request(&challenge, &solve(ONION, &challenge, effort));

    // 80 %: no challenge, no registration; deposits go on.
    assert!(matches!(
        send_at(&mut mailbox, NOW, at(79), Request::open(Op::RegHello)),
        Reply::Challenge { .. }
    ));
    assert_eq!(
        send_at(&mut mailbox, NOW, at(80), Request::open(Op::RegHello)),
        refused(Refusal::NoRoom)
    );
    assert_eq!(
        send_at(&mut mailbox, NOW, at(80), solved),
        refused(Refusal::NoRoom)
    );
    assert_eq!(
        send_at(&mut mailbox, NOW, at(89), put_of(BOX, 0, BLOCK_LEN)),
        Reply::Done
    );

    // 90 %: no deposit, and the same answer for a box that is not
    // registered.
    assert_eq!(
        send_at(&mut mailbox, NOW, at(90), put_of(BOX, 0, BLOCK_LEN)),
        refused(Refusal::NoRoom)
    );
    assert_eq!(
        send_at(
            &mut mailbox,
            NOW,
            at(90),
            put_of(BoxId([9; 32]), 0, BLOCK_LEN)
        ),
        refused(Refusal::NoRoom)
    );
    assert_eq!(mailbox.tenants(), 1);
}

// ---- expiry ----

#[test]
fn a_registration_ends_when_its_owner_stays_away_37_days() {
    let (mut mailbox, blobs, mut owner) = registered();
    put(&mut mailbox, NOW, BOX, 7);
    // Renewed on day 30, so the boxes outlive the registration's idle time.
    let day_30 = NOW + 30 * 86_400;
    send(
        &mut mailbox,
        day_30,
        owner.sign(Op::BoxAdd { ids: vec![BOX] }),
    );
    mailbox.take_changes();

    // A deposit is not a visit by the owner.
    let last_day = day_30 + TENANT_IDLE_SECS - 1;
    assert_eq!(put(&mut mailbox, last_day, BOX, 8), Reply::Done);
    assert_eq!(mailbox.tenants(), 1);

    let gone = day_30 + TENANT_IDLE_SECS;
    assert!(dropped(&mut mailbox, gone, BOX, 9));
    assert_eq!(
        list(&mut mailbox, gone, &mut owner, vec![BOX]),
        refused(Refusal::NotOwner)
    );
    assert_eq!((mailbox.tenants(), blobs.count()), (0, 0));
    let changes = mailbox.take_changes();
    assert_eq!(changes.removed.len(), 1);
    assert!(changes.saved.is_empty());
}

#[test]
fn a_visit_keeps_the_registration() {
    let (mut mailbox, _, mut owner) = registered();
    let visit = NOW + TENANT_IDLE_SECS - 1;

    assert_eq!(
        list(&mut mailbox, visit, &mut owner, vec![BOX]),
        Reply::Listed(vec![vec![]])
    );
    assert_eq!(
        list(
            &mut mailbox,
            visit + TENANT_IDLE_SECS - 1,
            &mut owner,
            vec![]
        ),
        Reply::Listed(vec![])
    );
}

#[test]
fn the_sweep_removes_what_nobody_asks_about() {
    let (mut mailbox, blobs, _) = registered();
    put(&mut mailbox, NOW, BOX, 7);
    mailbox.take_changes();

    mailbox.sweep(NOW + BLOB_TTL_SECS);
    assert_eq!((mailbox.tenants(), blobs.count()), (1, 0));
    assert_eq!(mailbox.take_changes().saved.len(), 1);

    mailbox.sweep(NOW + TENANT_IDLE_SECS);
    assert_eq!(mailbox.tenants(), 0);
    assert_eq!(mailbox.take_changes().removed.len(), 1);
}

#[test]
fn blobs_expire_after_seven_days_and_boxes_lapse() {
    let (mut mailbox, blobs, mut owner) = registered();
    put(&mut mailbox, NOW, BOX, 7);

    let before = list(&mut mailbox, NOW + BLOB_TTL_SECS - 1, &mut owner, vec![BOX]);
    let after = list(&mut mailbox, NOW + BLOB_TTL_SECS, &mut owner, vec![BOX]);
    assert_eq!(before, Reply::Listed(vec![vec![0]]));
    assert_eq!(after, Reply::Listed(vec![vec![]]));
    assert_eq!(blobs.count(), 0);

    // The owner keeps coming but does not renew the box: it lapses, and
    // another registration may then take the number.
    let lapsed = NOW + BOX_TTL_SECS;
    list(&mut mailbox, lapsed - 86_400, &mut owner, vec![]);
    assert_eq!(put(&mut mailbox, lapsed - 1, BOX, 8), Reply::Done);
    assert!(dropped(&mut mailbox, lapsed, BOX, 9));
    assert_eq!(blobs.count(), 0);
}

#[test]
fn unregistering_removes_boxes_and_blobs() {
    let (mut mailbox, blobs, mut owner) = registered();
    put(&mut mailbox, NOW, BOX, 7);
    mailbox.take_changes();

    assert_eq!(
        send(&mut mailbox, NOW, owner.sign(Op::Unregister)),
        Reply::Done
    );

    assert_eq!((mailbox.tenants(), blobs.count()), (0, 0));
    assert!(dropped(&mut mailbox, NOW, BOX, 8));
    assert_eq!(
        list(&mut mailbox, NOW, &mut owner, vec![BOX]),
        refused(Refusal::NotOwner)
    );
    let changes = mailbox.take_changes();
    assert_eq!((changes.saved.len(), changes.removed.len()), (0, 1));
}

// ---- storage ----

/// A blob file can be lost or damaged (a power cut before it reached the
/// disk). The owner must not be stuck on it: it is listed no more.
#[test]
fn a_blob_the_keeper_lost_is_listed_no_more() {
    let (mut mailbox, mut blobs, mut owner) = registered();
    put(&mut mailbox, NOW, BOX, 7);
    put(&mut mailbox, NOW, BOX, 8);
    blobs.delete(0);

    let lost = send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 0 }));
    assert_eq!(lost, refused(Refusal::BadBlob));
    assert_eq!(
        list(&mut mailbox, NOW, &mut owner, vec![BOX]),
        Reply::Listed(vec![vec![1]])
    );
    let kept = send(&mut mailbox, NOW, owner.sign(Op::Get { id: BOX, seq: 1 }));
    assert_eq!(kept, Reply::Blob(vec![8; BLOCK_LEN]));
}

#[test]
fn registrations_survive_storage_one_record_each() {
    let (mut mailbox, blobs, mut owner) = registered();
    let mut other = register(&mut mailbox, NOW);
    put(&mut mailbox, NOW, BOX, 7);
    let first = mailbox.take_changes();
    assert_eq!(first.saved.len(), 2);
    let reserved = first.seq_reserved.unwrap();

    // Only what changed is stored again, and no record holds a blob.
    let add = other.sign(Op::BoxAdd { ids: box_ids(0, 1) });
    send(&mut mailbox, NOW, add);
    let second = mailbox.take_changes();
    assert_eq!(second.saved.len(), 1);
    assert!(second.seq_reserved.is_none());
    assert!(first.saved.iter().all(|(_, record)| record.len() < 300));

    let mut records: BTreeMap<TenantId, Vec<u8>> = first.saved.into_iter().collect();
    records.extend(second.saved);
    let mut restored = PublicMailbox::with_blobs(ONION, EASY, blobs).unwrap();
    for record in records.values() {
        restored.load_tenant(record, &[]).unwrap();
    }
    restored.skip_seqs(reserved);

    assert_eq!(restored.tenants(), 2);
    assert_eq!(restored.stored_seqs(), [0]);
    let got = send(&mut restored, NOW, owner.sign(Op::Get { id: BOX, seq: 0 }));
    assert_eq!(got, Reply::Blob(vec![7; BLOCK_LEN]));
    // The counter was stored: the request the other owner sent before is a
    // replay now.
    let mut replayed = OwnerKey::for_tenant(
        Secret::new(MRK),
        0,
        other.sign(Op::Unregister).tenant().unwrap(),
    );
    let again = replayed.sign(Op::BoxAdd { ids: box_ids(0, 1) });
    assert_eq!(send(&mut restored, NOW, again), refused(Refusal::NotOwner));

    // No blob number is handed out twice, whatever was deleted meanwhile.
    put(&mut restored, NOW, BOX, 8);
    assert_eq!(
        list(&mut restored, NOW, &mut owner, vec![BOX]),
        Reply::Listed(vec![vec![0, reserved]])
    );
}

#[test]
fn damaged_and_doubled_records_are_refused() {
    let (mut mailbox, blobs, _) = registered();
    let record = mailbox.take_changes().saved.remove(0).1;
    let mut restored = PublicMailbox::with_blobs(ONION, EASY, blobs).unwrap();

    assert!(restored.load_tenant(&record[1..], &[]).is_err());
    assert!(restored.load_tenant(&[], &[]).is_err());
    assert!(restored.load_tenant(&record, &[vec![0xff]]).is_err());
    assert_eq!(restored.tenants(), 0);
    restored.load_tenant(&record, &[]).unwrap();
    assert!(restored.load_tenant(&record, &[]).is_err());
    assert_eq!(restored.tenants(), 1);
}

/// A deposit must cost the store the same however much the registration
/// holds: one short journal entry, not the record again.
/// 預け入れで保存に書く量は、登録が持つ量によらず同じにする。短い追記 1 件だけで、記録は
/// 書き直さない。
#[test]
fn a_deposit_is_stored_as_one_short_entry() {
    let (mut mailbox, blobs, mut owner) = registered();
    for byte in 0..50 {
        put(&mut mailbox, NOW, BOX, byte);
    }
    let record = mailbox.take_changes().saved.remove(0).1;
    mailbox.settle(Save::Done);

    let mut journal = Vec::new();
    for byte in 50..52 {
        assert_eq!(put(&mut mailbox, NOW, BOX, byte), Reply::Done);
        let changes = mailbox.take_changes();
        mailbox.settle(Save::Done);
        assert!(changes.saved.is_empty());
        assert_eq!(changes.appended.len(), 1);
        journal.extend(changes.appended.into_iter().map(|(_, entry)| entry));
    }
    assert!(journal.iter().all(|entry| entry.len() < 100));
    assert!(record.len() > 500);

    // The record and its journal bring everything back; the app then folds
    // the journal into the record.
    let mut restored = PublicMailbox::with_blobs(ONION, EASY, blobs).unwrap();
    restored.load_tenant(&record, &journal).unwrap();
    assert_eq!(restored.stored_seqs().len(), 52);
    assert_eq!(restored.take_changes().saved.len(), 1);
    let listed = list(&mut restored, NOW, &mut owner, vec![BOX]);
    assert_eq!(listed, Reply::Listed(vec![(0..52).collect()]));
}

/// An entry the app could not append may be half on disk: the deposit is
/// taken back, and the next change writes the whole record.
/// 追記できなかった記録は、途中まで書かれているかもしれない。預け入れを取り消し、次の変更
/// では記録の全体を書く。
#[test]
fn after_a_failed_entry_the_whole_record_is_stored() {
    let (mut mailbox, blobs, _) = registered();
    mailbox.take_changes();
    mailbox.settle(Save::Done);

    put(&mut mailbox, NOW, BOX, 7);
    assert_eq!(mailbox.take_changes().appended.len(), 1);
    mailbox.settle(Save::Failed);
    assert_eq!(blobs.count(), 0);

    put(&mut mailbox, NOW, BOX, 8);
    let changes = mailbox.take_changes();
    assert_eq!((changes.saved.len(), changes.appended.len()), (1, 0));
}

/// When the record is written again it holds what the journal held. Entries
/// the app could not remove since must not bring a fetched blob back.
/// 記録を書き直すと、追記の内容は記録に入る。その後アプリが消せなかった追記で、受け取り
/// 済みの塊を戻してはならない。
#[test]
fn journal_entries_older_than_the_record_are_passed_over() {
    let (mut mailbox, blobs, mut owner) = registered();
    mailbox.take_changes();
    mailbox.settle(Save::Done);
    put(&mut mailbox, NOW, BOX, 7);
    let journal = vec![mailbox.take_changes().appended.remove(0).1];
    mailbox.settle(Save::Done);

    let ack = owner.sign(Op::Ack {
        id: BOX,
        seqs: vec![0],
    });
    assert_eq!(send(&mut mailbox, NOW, ack), Reply::Done);
    let record = mailbox.take_changes().saved.remove(0).1;

    let mut restored = PublicMailbox::with_blobs(ONION, EASY, blobs).unwrap();
    restored.load_tenant(&record, &journal).unwrap();
    assert!(restored.stored_seqs().is_empty());
}

/// A deposit journaled and a change to the registration in one go: the
/// record alone is stored, and it holds the deposit.
/// 追記にする預け入れと、登録の変更が重なったら、記録だけを保存する。預け入れは記録に入る。
#[test]
fn a_changed_registration_is_stored_whole() {
    let (mut mailbox, blobs, mut owner) = registered();
    mailbox.take_changes();
    mailbox.settle(Save::Done);

    put(&mut mailbox, NOW, BOX, 7);
    list(&mut mailbox, NOW, &mut owner, vec![BOX]);
    let mut changes = mailbox.take_changes();
    assert!(changes.appended.is_empty());

    let mut restored = PublicMailbox::with_blobs(ONION, EASY, blobs).unwrap();
    let record = changes.saved.remove(0).1;
    restored.load_tenant(&record, &[]).unwrap();
    assert_eq!(restored.stored_seqs(), [0]);
}

/// The two kinds of mailbox do not take each other's owners.
/// What the app could not store did not happen: the state goes back to what
/// the store holds, and the caller, who was refused, can ask again.
/// アプリが保存できなかった変更は、なかったことにする。状態は保存済みの内容に戻り、
/// 断られた相手は、もう一度求められる。
#[test]
fn what_was_not_stored_is_taken_back() {
    let (mut mailbox, blobs, mut owner) = registered();
    mailbox.take_changes();
    mailbox.settle(Save::Done);

    // A deposit: neither listed nor kept.
    assert_eq!(put(&mut mailbox, NOW, BOX, 7), Reply::Done);
    mailbox.take_changes();
    mailbox.settle(Save::Failed);
    assert_eq!(blobs.count(), 0);

    // An owner's request: its counter is free again, the box is not added.
    let other = BoxId([2; 32]);
    let add = owner.sign(Op::BoxAdd { ids: vec![other] });
    assert_eq!(send(&mut mailbox, NOW, add.clone()), Reply::Done);
    mailbox.take_changes();
    mailbox.settle(Save::Failed);
    assert_eq!(mailbox.boxes(), 1);
    assert!(dropped(&mut mailbox, NOW, other, 7));
    assert_eq!(send(&mut mailbox, NOW, add), Reply::Done);
    assert_eq!(mailbox.boxes(), 2);

    // A registration: gone, and the same solution registers again.
    mailbox.take_changes();
    mailbox.settle(Save::Done);
    let (challenge, effort) = challenge(&mut mailbox, NOW);
    let request = register_request(&challenge, &solve(ONION, &challenge, effort));
    assert!(matches!(
        send(&mut mailbox, NOW, request.clone()),
        Reply::Registered(_)
    ));
    mailbox.take_changes();
    mailbox.settle(Save::Failed);
    assert_eq!(mailbox.tenants(), 1);
    assert!(matches!(
        send(&mut mailbox, NOW, request),
        Reply::Registered(_)
    ));
}

/// Unregistering that was not stored leaves the registration and its boxes;
/// the blobs are gone, as the owner wanted.
/// 保存できなかった登録の取り消しでは、登録と箱が残る。塊は、持ち主の望みどおり消えている。
#[test]
fn a_removal_that_was_not_stored_is_taken_back() {
    let (mut mailbox, _, mut owner) = registered();
    mailbox.take_changes();
    mailbox.settle(Save::Done);

    let leave = owner.sign(Op::Unregister);
    assert_eq!(send(&mut mailbox, NOW, leave.clone()), Reply::Done);
    let changes = mailbox.take_changes();
    assert_eq!(changes.removed.len(), 1);
    mailbox.settle(Save::Failed);

    assert_eq!((mailbox.tenants(), mailbox.boxes()), (1, 1));
    assert_eq!(put(&mut mailbox, NOW, BOX, 7), Reply::Done);
    // The store may hold a part of what failed: the record goes out again.
    assert_eq!(mailbox.take_changes().saved.len(), 1);
    mailbox.settle(Save::Done);
    assert_eq!(send(&mut mailbox, NOW, leave), Reply::Done);
    assert_eq!(mailbox.tenants(), 0);
}

/// A reservation of blob numbers that was not stored is handed out again.
/// 保存できなかった塊の番号の予約は、もう一度渡す。
#[test]
fn a_reservation_that_was_not_stored_goes_out_again() {
    let (mut mailbox, _, _) = registered();
    put(&mut mailbox, NOW, BOX, 7);
    let reserved = mailbox.take_changes().seq_reserved;
    assert!(reserved.is_some());
    mailbox.settle(Save::Failed);

    assert_eq!(mailbox.take_changes().seq_reserved, reserved);
}

#[test]
fn a_personal_owner_request_means_nothing_here() {
    let (mut mailbox, _, _) = registered();
    let mut personal = OwnerKey::new(Secret::new(MRK), 0);
    let request = personal.sign(Op::BoxAdd { ids: vec![BOX] });

    assert_eq!(
        send(&mut mailbox, NOW, request.clone()),
        refused(Refusal::NotOwner)
    );
    // And the personal mailbox ignores registrations.
    let mut home = Mailbox::new();
    let reply = home.handle(NOW, &Request::open(Op::RegHello).to_bytes());
    assert_eq!(
        Reply::from_bytes(&reply).unwrap(),
        refused(Refusal::NotOwner)
    );
}
