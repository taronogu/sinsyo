//! Two exchanges wired back to back in memory, plus an attacker in between.
//! 2 つの交換をメモリー上でつなぐ。間に割り込む者の試験も行う。

use sc_kx::{Error, Exchange, Outcome, Passcode, Reply};
use sc_proto::{ContactPayload, Mailbox, MailboxKind};

const ONION_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.onion";
const ONION_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.onion";

fn payload(onion: &str) -> ContactPayload {
    let mailbox = Mailbox {
        onion: onion.into(),
        auth_sk: None,
        kind: MailboxKind::Public,
    };
    ContactPayload::new(onion.into(), [1; 32], [2; 32], vec![mailbox], 0)
}

fn code(digits: &str) -> Passcode {
    Passcode::parse(digits).unwrap()
}

fn pair(code_a: &str, code_b: &str) -> (Exchange, Exchange, Vec<u8>) {
    let (a, kx0) = Exchange::start_a(code(code_a), payload(ONION_A)).unwrap();
    let b = Exchange::start_b(code(code_b), payload(ONION_B));

    (a, b, kx0)
}

/// Delivers messages until both sides stop, passing each through `edit`.
/// `edit` receives the running message number, starting at 0 for KX0.
fn run(
    mut a: Exchange,
    mut b: Exchange,
    kx0: Vec<u8>,
    mut edit: impl FnMut(usize, &mut Vec<u8>),
) -> (
    Result<Option<Outcome>, Error>,
    Result<Option<Outcome>, Error>,
) {
    let mut to_b = vec![kx0];
    let mut to_a: Vec<Vec<u8>> = Vec::new();
    let (mut done_a, mut done_b) = (Ok(None), Ok(None));
    let mut count = 0;

    while !to_a.is_empty() || !to_b.is_empty() {
        for mut message in std::mem::take(&mut to_b) {
            edit(count, &mut message);
            count += 1;
            match b.receive(&message) {
                Ok(Reply { send, outcome }) => {
                    to_a.extend(send);
                    done_b = Ok(outcome.or(done_b.unwrap_or(None)));
                }
                Err(error) => return (done_a, Err(error)),
            }
        }

        for mut message in std::mem::take(&mut to_a) {
            edit(count, &mut message);
            count += 1;
            match a.receive(&message) {
                Ok(Reply { send, outcome }) => {
                    to_b.extend(send);
                    done_a = Ok(outcome.or(done_a.unwrap_or(None)));
                }
                Err(error) => return (Err(error), done_b),
            }
        }
    }

    (done_a, done_b)
}

fn no_edit(_: usize, _: &mut Vec<u8>) {}

#[test]
fn both_sides_agree() {
    let (a, b, kx0) = pair("123456", "123456");
    let (done_a, done_b) = run(a, b, kx0, no_edit);
    let (out_a, out_b) = (done_a.unwrap().unwrap(), done_b.unwrap().unwrap());

    assert_eq!(out_a.crs.bytes(), out_b.crs.bytes());
    assert_eq!(out_a.sas, out_b.sas);
    assert!(out_a.sas.iter().all(|symbol| *symbol < 64));
    assert_eq!(out_a.peer, payload(ONION_B));
    assert_eq!(out_b.peer, payload(ONION_A));
}

#[test]
fn each_run_gives_a_new_secret() {
    let (a, b, kx0) = pair("123456", "123456");
    let first = run(a, b, kx0, no_edit).0.unwrap().unwrap();
    let (a, b, kx0) = pair("123456", "123456");
    let second = run(a, b, kx0, no_edit).0.unwrap().unwrap();

    assert_ne!(first.crs.bytes(), second.crs.bytes());
}

#[test]
fn wrong_passcode_stops_at_key_confirmation() {
    let (a, b, kx0) = pair("123456", "123457");
    let (done_a, done_b) = run(a, b, kx0, no_edit);

    assert!(matches!(done_b, Err(Error::Confirm)));
    assert!(matches!(done_a, Ok(None)));
}

/// KX10 carries Rb in the clear with no MAC, by design: the emoji are the check.
const RB_MESSAGE: usize = 10;

fn flip_last_bit(target: usize) -> impl FnMut(usize, &mut Vec<u8>) {
    move |count, message| {
        if count == target {
            let last = message.len() - 1;
            message[last] ^= 1;
        }
    }
}

/// Flipping one bit in any message except Rb must stop the exchange with an
/// error on one side.
#[test]
fn altered_message_stops_the_exchange() {
    for target in (0..12).filter(|target| *target != RB_MESSAGE) {
        let (a, b, kx0) = pair("123456", "123456");
        let (done_a, done_b) = run(a, b, kx0, flip_last_bit(target));

        assert!(done_a.is_err() || done_b.is_err(), "message {target}");
    }
}

/// An altered Rb lets both sides finish, but with different emoji, so the
/// users refuse the contact.
#[test]
fn altered_rb_gives_different_emoji() {
    let (a, b, kx0) = pair("123456", "123456");
    let (done_a, done_b) = run(a, b, kx0, flip_last_bit(RB_MESSAGE));

    assert_ne!(done_a.unwrap().unwrap().sas, done_b.unwrap().unwrap().sas);
}

#[test]
fn altered_reveal_fails_the_commit_check() {
    let (a, b, kx0) = pair("123456", "123456");
    let (_, done_b) = run(a, b, kx0, |count, message| {
        if count == 11 {
            message[1] ^= 1;
        }
    });

    assert!(matches!(done_b, Err(Error::Commit)));
}

#[test]
fn out_of_order_and_repeated_messages_are_refused() {
    let (mut a, mut b, kx0) = pair("123456", "123456");
    let kx1 = b.receive(&kx0).unwrap().send.remove(0);

    assert!(matches!(b.receive(&kx0), Err(Error::Unexpected)));
    // The error closed B; even a valid next message is refused now.
    let kx2 = a.receive(&kx1).unwrap().send.remove(0);
    assert!(matches!(b.receive(&kx2), Err(Error::Unexpected)));
    assert!(matches!(a.receive(&[]), Err(Error::Unexpected)));
}

#[test]
fn wrong_size_is_refused() {
    let (_, mut b, mut kx0) = pair("123456", "123456");
    kx0.push(0);

    assert!(matches!(b.receive(&kx0), Err(Error::Unexpected)));
}

/// An attacker who saw the passcode runs one exchange with each victim.
/// Both exchanges succeed, but the victims' emoji differ, which is what the
/// users compare (spec 5.5).
#[test]
fn man_in_the_middle_gives_different_emoji() {
    let (a, mallory_b, kx0) = pair("123456", "123456");
    let victim_a = run(a, mallory_b, kx0, no_edit).0.unwrap().unwrap();
    let (mallory_a, b, kx0) = pair("123456", "123456");
    let victim_b = run(mallory_a, b, kx0, no_edit).1.unwrap().unwrap();

    assert_ne!(victim_a.crs.bytes(), victim_b.crs.bytes());
    assert_ne!(victim_a.sas, victim_b.sas);
}

/// Spec 5.5: `SAS = HKDF(CRS, "SC1 sas" || Ra || Rb)`, the first 24 bits
/// as four 6-bit numbers. The expected value comes from an independent
/// HKDF-SHA-256 written in Python (first bytes `a1 53 f5`).
/// 仕様 5.5 の式。期待値は、Python で別に書いた HKDF-SHA-256 で計算した。
#[test]
fn the_emoji_follow_the_formula_of_the_spec() {
    let crs = sc_crypto::Secret::new([9; 32]);

    assert_eq!(
        sc_kx::sas_symbols(&crs, &[1; 32], &[2; 32]),
        [40, 21, 15, 53]
    );
    assert_ne!(
        sc_kx::sas_symbols(&crs, &[2; 32], &[1; 32]),
        [40, 21, 15, 53]
    );
}
