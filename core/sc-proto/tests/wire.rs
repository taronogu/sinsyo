//! Wire-format tests. Expected bytes come from an independent CBOR encoder
//! written in Python, not from this crate.
//! 期待するバイト列は、このクレートではなく Python で別に書いた符号化で作った。

use sc_crypto::Secret;
use sc_proto::{
    BLOCK_LEN, BODY_MAX, Body, ContactPayload, Direction, Error, FrameKind, GroupRef, Mailbox,
    MailboxKind, Message,
};

const ONION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.onion";
const TEXT: &str = "a40101025011111111111111111111111111111111030104626869";
const GROUP: &str = "a5010102501111111111111111111111111111111103010462686905a201502222222222222222222222222222222202483333333333333333";
const READ: &str = "a401010250111111111111111111111111111111110305048250444444444444444444444444444444445055555555555555555555555555555555";
const UPDATE: &str = "a40101025011111111111111111111111111111111030a04a10182a301783e61616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161612e6f6e696f6e02582066666666666666666666666666666666666666666666666666666666666666660300a201783e61616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161612e6f6e696f6e0301";
const CONTACT: &str = "a6010102783e61616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161612e6f6e696f6e035820010101010101010101010101010101010101010101010101010101010101010104582002020202020202020202020202020202020202020202020202020202020202020581a201783e61616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161616161612e6f6e696f6e03010619012c";
const NEWER: &str = "a40102025011111111111111111111111111111111030104626869";
// Kind 4 (a fragment) is not used by this version. 種類 4（断片）は、この版では使わない。
const FRAGMENT: &str =
    "a40101025011111111111111111111111111111111030404a1015000000000000000000000000000000000";
const EXTRA_KEY: &str = "a6010102501111111111111111111111111111111103010462686905a2015022222222222222222222222222222222024833333333333333330600";

fn text() -> Message {
    Message {
        id: [0x11; 16],
        body: Body::Text("hi".into()),
        group: None,
    }
}

fn public_box() -> Mailbox {
    Mailbox {
        onion: ONION.into(),
        auth_sk: None,
        kind: MailboxKind::Public,
    }
}

fn own_box() -> Mailbox {
    Mailbox {
        onion: ONION.into(),
        auth_sk: Some([0x66; 32]),
        kind: MailboxKind::Own,
    }
}

fn check(message: &Message, want: &str) {
    assert_eq!(hex::encode(message.to_bytes()), want);
    assert_eq!(
        &Message::from_bytes(&hex::decode(want).unwrap()).unwrap(),
        message
    );
}

#[test]
fn text_matches_vector() {
    check(&text(), TEXT);
}

#[test]
fn group_text_matches_vector() {
    let group = GroupRef {
        group_id: [0x22; 16],
        member_id: [0x33; 8],
    };
    check(
        &Message {
            group: Some(group),
            ..text()
        },
        GROUP,
    );
}

#[test]
fn read_matches_vector() {
    let body = Body::Read(vec![[0x44; 16], [0x55; 16]]);
    check(&Message { body, ..text() }, READ);
}

#[test]
fn mailbox_update_matches_vector() {
    let body = Body::MailboxUpdate(vec![own_box(), public_box()]);
    check(&Message { body, ..text() }, UPDATE);
}

#[test]
fn contact_matches_vector() {
    let payload = ContactPayload::new(ONION.into(), [1; 32], [2; 32], vec![public_box()], 300);

    assert_eq!(hex::encode(payload.to_bytes()), CONTACT);
    assert_eq!(
        ContactPayload::from_bytes(&hex::decode(CONTACT).unwrap()).unwrap(),
        payload
    );
}

#[test]
fn newer_version_is_reported() {
    assert_eq!(
        Message::from_bytes(&hex::decode(NEWER).unwrap()),
        Err(Error::Newer(2))
    );
}

#[test]
fn unhandled_kind_is_reported() {
    assert_eq!(
        Message::from_bytes(&hex::decode(FRAGMENT).unwrap()),
        Err(Error::Unsupported(4))
    );
}

#[test]
fn unknown_key_is_refused() {
    assert_eq!(
        Message::from_bytes(&hex::decode(EXTRA_KEY).unwrap()),
        Err(Error::Malformed)
    );
}

#[test]
fn trailing_byte_is_refused() {
    let mut bytes = hex::decode(TEXT).unwrap();
    bytes.push(0);

    assert_eq!(Message::from_bytes(&bytes), Err(Error::NonCanonical));
}

/// The version `1` written in two bytes (0x18 0x01) instead of one.
#[test]
fn long_integer_form_is_refused() {
    let bytes = hex::decode(TEXT.replacen("a40101", "a4011801", 1)).unwrap();

    assert_eq!(Message::from_bytes(&bytes), Err(Error::NonCanonical));
}

#[test]
fn truncated_input_is_refused() {
    let bytes = hex::decode(TEXT).unwrap();

    for len in 0..bytes.len() {
        assert!(Message::from_bytes(&bytes[..len]).is_err(), "length {len}");
    }
}

#[test]
fn contact_with_unknown_key_is_refused() {
    // Map of 6 entries becomes 7, with key 7 -> 0 appended.
    let bytes = hex::decode(format!("a7{}0700", &CONTACT[2..])).unwrap();

    assert_eq!(ContactPayload::from_bytes(&bytes), Err(Error::NonCanonical));
}

#[test]
fn mailbox_debug_hides_key() {
    assert!(!format!("{:?}", own_box()).contains("102"));
}

fn key() -> Secret {
    Secret::new([7; 32])
}

#[test]
fn frame_roundtrip_has_fixed_size() {
    for body in [&b""[..], b"x", &[9u8; BODY_MAX]] {
        let block =
            sc_proto::seal_frame(&key(), Direction::ToResponder, FrameKind::MessageEnd, body)
                .unwrap();

        assert_eq!(block.len(), BLOCK_LEN);
        let opened = sc_proto::open_frame(&key(), Direction::ToResponder, &block).unwrap();
        assert_eq!(opened, (FrameKind::MessageEnd, body.to_vec()));
    }
}

#[test]
fn frame_refuses_oversized_body() {
    let body = [0u8; BODY_MAX + 1];

    assert_eq!(
        sc_proto::seal_frame(&key(), Direction::ToResponder, FrameKind::MessageEnd, &body),
        Err(Error::Size)
    );
}

#[test]
fn frame_refuses_reflection_and_tampering() {
    let mut block =
        sc_proto::seal_frame(&key(), Direction::ToResponder, FrameKind::Padding, b"").unwrap();

    assert_eq!(
        sc_proto::open_frame(&key(), Direction::ToInitiator, &block),
        Err(Error::Auth)
    );
    assert_eq!(
        sc_proto::open_frame(&key(), Direction::ToResponder, &block[1..]),
        Err(Error::Size)
    );

    block[500] ^= 1;
    assert_eq!(
        sc_proto::open_frame(&key(), Direction::ToResponder, &block),
        Err(Error::Auth)
    );
}

#[test]
fn split_marks_only_the_last_part() {
    let long = vec![1u8; BODY_MAX * 2 + 5];
    let parts = sc_proto::split_message(&long);
    let kinds: Vec<FrameKind> = parts.iter().map(|part| part.0).collect();

    assert_eq!(
        kinds,
        [
            FrameKind::MessagePart,
            FrameKind::MessagePart,
            FrameKind::MessageEnd
        ]
    );
    assert_eq!(
        parts.iter().map(|part| part.1.len()).sum::<usize>(),
        long.len()
    );
    assert_eq!(
        sc_proto::split_message(&[]),
        [(FrameKind::MessageEnd, &[][..])]
    );
}
