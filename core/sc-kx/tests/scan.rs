//! The QR-only exchange (spec 14.2 b). QR だけの交換。

use sc_kx::{Error, Exchange, QR_SECRET_LEN, SID_LEN, ScanA, ScanB};
use sc_proto::ContactPayload;

const ONION_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.onion";
const ONION_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.onion";

fn payload(onion: &str) -> ContactPayload {
    ContactPayload::new(onion.to_owned(), [1; 32], [2; 32], Vec::new(), 0)
}

#[test]
fn both_sides_agree() {
    let (a, qr1) = ScanA::start(payload(ONION_A)).unwrap();
    let (b, qr2) = ScanB::start(&qr1, &payload(ONION_B)).unwrap();
    let (qr3, seen_by_a) = a.receive(&qr2).unwrap();
    let seen_by_b = b.receive(&qr3).unwrap();

    assert_eq!(seen_by_a.crs.bytes(), seen_by_b.crs.bytes());
    assert_eq!(seen_by_a.sas, seen_by_b.sas);
    assert_eq!(seen_by_a.peer.peer_onion, ONION_B);
    assert_eq!(seen_by_b.peer.peer_onion, ONION_A);
}

#[test]
fn altered_first_code_gives_no_contact() {
    let (a, mut qr1) = ScanA::start(payload(ONION_A)).unwrap();
    // The sid is not a key, yet both sides must have read the same code.
    // sid は鍵ではないが、双方が同じ QR を読んでいなければならない。
    qr1[1] ^= 1;
    let (_, qr2) = ScanB::start(&qr1, &payload(ONION_B)).unwrap();

    assert_eq!(a.receive(&qr2).err(), Some(Error::Auth));
}

#[test]
fn altered_reveal_fails_the_commit_check() {
    let (a, qr1) = ScanA::start(payload(ONION_A)).unwrap();
    let (b, qr2) = ScanB::start(&qr1, &payload(ONION_B)).unwrap();
    let (mut qr3, _) = a.receive(&qr2).unwrap();
    qr3[0] ^= 1;

    assert_eq!(b.receive(&qr3).err(), Some(Error::Commit));
}

#[test]
fn altered_rb_is_refused() {
    let (a, qr1) = ScanA::start(payload(ONION_A)).unwrap();
    let (_, mut qr2) = ScanB::start(&qr1, &payload(ONION_B)).unwrap();
    // Rb sits just before the sealed contact data. Rb は、連絡先データの直前にある。
    qr2[32 + 1088] ^= 1;

    assert_eq!(a.receive(&qr2).err(), Some(Error::Auth));
}

#[test]
fn someone_in_the_middle_gives_different_emoji() {
    let (a, qr1_a) = ScanA::start(payload(ONION_A)).unwrap();
    // The one in the middle shows B a code of its own and answers A itself.
    // 割り込む者は、B には自分の QR を見せ、A には自分で応じる。
    let (m_as_a, qr1_m) = ScanA::start(payload(ONION_A)).unwrap();
    let (b, qr2_b) = ScanB::start(&qr1_m, &payload(ONION_B)).unwrap();
    let (m_as_b, qr2_m) = ScanB::start(&qr1_a, &payload(ONION_B)).unwrap();

    let (qr3_a, seen_by_a) = a.receive(&qr2_m).unwrap();
    let (qr3_m, _) = m_as_a.receive(&qr2_b).unwrap();
    let seen_by_b = b.receive(&qr3_m).unwrap();
    let _ = m_as_b.receive(&qr3_a).unwrap();

    assert_ne!(seen_by_a.sas, seen_by_b.sas);
}

#[test]
fn truncated_codes_are_refused() {
    let (a, qr1) = ScanA::start(payload(ONION_A)).unwrap();
    assert!(ScanB::start(&qr1[..qr1.len() - 1], &payload(ONION_B)).is_err());
    assert_eq!(a.receive(&[0; 10]).err(), Some(Error::Unexpected));
}

fn scanned_pair(
    secret_b: [u8; QR_SECRET_LEN],
    sid_b: [u8; SID_LEN],
) -> (Exchange, Exchange, Vec<u8>) {
    let (a, kx0) = Exchange::start_a_scanned([7; QR_SECRET_LEN], [9; SID_LEN], payload(ONION_A));
    let b = Exchange::start_b_scanned(secret_b, sid_b, payload(ONION_B));

    (a, b, kx0)
}

/// Runs the exchange to its end or its first error. 最後まで、または最初のエラーまで進める。
fn run(mut a: Exchange, mut b: Exchange, kx0: Vec<u8>) -> Result<([u8; 4], [u8; 4]), Error> {
    let mut to_b = vec![kx0];
    let mut sas = (None, None);
    while !to_b.is_empty() {
        let mut to_a = Vec::new();
        for message in to_b.drain(..) {
            let reply = b.receive(&message)?;
            sas.1 = reply.outcome.map(|outcome| outcome.sas).or(sas.1);
            to_a.extend(reply.send);
        }
        for message in to_a {
            let reply = a.receive(&message)?;
            sas.0 = reply.outcome.map(|outcome| outcome.sas).or(sas.0);
            to_b.extend(reply.send);
        }
    }

    Ok((sas.0.unwrap(), sas.1.unwrap()))
}

#[test]
fn scanned_secret_replaces_the_passcode() {
    let (a, b, kx0) = scanned_pair([7; QR_SECRET_LEN], [9; SID_LEN]);
    let (sas_a, sas_b) = run(a, b, kx0).unwrap();

    assert_eq!(sas_a, sas_b);
}

#[test]
fn another_secret_stops_at_key_confirmation() {
    let (a, b, kx0) = scanned_pair([8; QR_SECRET_LEN], [9; SID_LEN]);

    assert_eq!(run(a, b, kx0).err(), Some(Error::Confirm));
}

#[test]
fn another_sid_is_refused() {
    let (a, b, kx0) = scanned_pair([7; QR_SECRET_LEN], [1; SID_LEN]);

    assert_eq!(run(a, b, kx0).err(), Some(Error::Unexpected));
}
