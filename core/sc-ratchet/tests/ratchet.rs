//! Conversation tests: ordering, loss, replay, forgery, key compromise.
//! 会話の試験: 順序、欠落、再送、偽造、鍵の漏洩。

use sc_crypto::{DhSecret, KEY_LEN, Label, Secret};
use sc_ratchet::{Error, HEADER_LEN, MAX_SKIP, Ratchet, SKIP_TTL_SECS};

const NOW: u64 = 1_000_000;

fn pair() -> (Ratchet, Ratchet) {
    let crs = Secret::new([7; 32]);
    let b_key = DhSecret::random().unwrap();
    let a = Ratchet::new_a(&crs, &b_key.public()).unwrap();
    let b = Ratchet::new_b(&crs, b_key);

    (a, b)
}

/// A pair in which both sides have already sent and received.
fn warm() -> (Ratchet, Ratchet) {
    let (mut a, mut b) = pair();
    let hello = a.encrypt(b"").unwrap();
    b.decrypt(NOW, &hello).unwrap();
    let reply = b.encrypt(b"").unwrap();
    a.decrypt(NOW, &reply).unwrap();

    (a, b)
}

#[test]
fn b_cannot_send_before_a() {
    let (a, mut b) = pair();

    assert!(a.can_send());
    assert!(!b.can_send());
    assert_eq!(b.encrypt(b"x"), Err(Error::NotReady));
}

#[test]
fn ping_pong() {
    let (mut a, mut b) = pair();

    for round in 0..20u8 {
        let to_b = a.encrypt(&[round]).unwrap();
        assert_eq!(b.decrypt(NOW, &to_b).unwrap(), [round]);
        let to_a = b.encrypt(&[round, round]).unwrap();
        assert_eq!(a.decrypt(NOW, &to_a).unwrap(), [round, round]);
    }
}

#[test]
fn same_plaintext_never_repeats_on_the_wire() {
    let (mut a, _) = pair();
    let first = a.encrypt(b"same").unwrap();
    let second = a.encrypt(b"same").unwrap();

    assert_ne!(first, second);
    assert_ne!(first[..HEADER_LEN], second[..HEADER_LEN]);
}

#[test]
fn reordered_within_a_chain() {
    let (mut a, mut b) = warm();
    let messages: Vec<Vec<u8>> = (0..5u8).map(|i| a.encrypt(&[i]).unwrap()).collect();

    for i in [3usize, 0, 4, 1, 2] {
        assert_eq!(b.decrypt(NOW, &messages[i]).unwrap(), [i as u8]);
    }
}

#[test]
fn late_message_from_an_earlier_chain() {
    let (mut a, mut b) = warm();
    let early = a.encrypt(b"early").unwrap();
    let later = a.encrypt(b"later").unwrap();

    // `later` arrives, B answers, A moves to a new chain, then `early` arrives.
    b.decrypt(NOW, &later).unwrap();
    let reply = b.encrypt(b"reply").unwrap();
    a.decrypt(NOW, &reply).unwrap();
    let newest = a.encrypt(b"newest").unwrap();

    assert_eq!(b.decrypt(NOW, &newest).unwrap(), b"newest");
    assert_eq!(b.decrypt(NOW, &early).unwrap(), b"early");
}

#[test]
fn lost_messages_do_not_block_later_ones() {
    let (mut a, mut b) = warm();
    let _lost = a.encrypt(b"lost").unwrap();
    let kept = a.encrypt(b"kept").unwrap();

    assert_eq!(b.decrypt(NOW, &kept).unwrap(), b"kept");
}

#[test]
fn replay_is_refused() {
    let (mut a, mut b) = warm();
    let message = a.encrypt(b"once").unwrap();
    b.decrypt(NOW, &message).unwrap();

    assert_eq!(b.decrypt(NOW, &message), Err(Error::Auth));
}

#[test]
fn replay_of_a_late_message_is_refused() {
    let (mut a, mut b) = warm();
    let first = a.encrypt(b"first").unwrap();
    let second = a.encrypt(b"second").unwrap();
    b.decrypt(NOW, &second).unwrap();
    b.decrypt(NOW, &first).unwrap();

    assert_eq!(b.decrypt(NOW, &first), Err(Error::Auth));
}

#[test]
fn any_altered_byte_is_refused_and_changes_nothing() {
    let (mut a, mut b) = warm();
    let message = a.encrypt(b"hello").unwrap();

    for i in 0..message.len() {
        let mut forged = message.clone();
        forged[i] ^= 1;
        assert_eq!(b.decrypt(NOW, &forged), Err(Error::Auth), "byte {i}");
    }

    assert_eq!(
        b.decrypt(NOW, &message[..HEADER_LEN - 1]),
        Err(Error::Short)
    );
    assert_eq!(b.decrypt(NOW, &message).unwrap(), b"hello");
}

#[test]
fn sender_cannot_read_own_message() {
    let (mut a, _) = warm();
    let message = a.encrypt(b"x").unwrap();

    assert_eq!(a.decrypt(NOW, &message), Err(Error::Auth));
}

#[test]
fn other_conversation_cannot_read() {
    let (mut a, _) = warm();
    let (_, mut other_b) = warm();
    let message = a.encrypt(b"x").unwrap();

    assert_eq!(other_b.decrypt(NOW, &message), Err(Error::Auth));
}

#[test]
fn skip_limit_is_enforced() {
    let (mut a, mut b) = warm();
    let mut last = Vec::new();
    for _ in 0..=MAX_SKIP + 1 {
        last = a.encrypt(b"x").unwrap();
    }

    assert_eq!(b.decrypt(NOW, &last), Err(Error::Skip));

    // The refusal changed nothing: the next in-order message still opens.
    let (mut a, mut b) = warm();
    let first = a.encrypt(b"first").unwrap();
    assert_eq!(b.decrypt(NOW, &first).unwrap(), b"first");
}

/// A full store of skipped keys does not stop the conversation: the oldest
/// keys give way. A mailbox or a lossy route that drops messages must not
/// be able to lock the two out for days.
/// 飛ばした鍵が上限まで溜まっても、会話は止まらない。古い鍵から捨てる。メッセージを落とす
/// 預かり役や経路が、2 人を何日も締め出せてはならない。
#[test]
fn a_full_store_of_skipped_keys_drops_the_oldest() {
    let (mut a, mut b) = pair();
    let sent: Vec<Vec<u8>> = (0..MAX_SKIP + 10)
        .map(|_| a.encrypt(b"x").unwrap())
        .collect();
    b.decrypt(NOW, &sent[0]).unwrap();
    // 999 lost, then one more: the store is full.
    b.decrypt(NOW, &sent[MAX_SKIP]).unwrap();
    b.decrypt(NOW, &sent[MAX_SKIP + 2]).unwrap();

    // Later losses are still survived, in this chain and in the next.
    b.decrypt(NOW, &sent[MAX_SKIP + 5]).unwrap();
    b.decrypt(NOW, &sent[MAX_SKIP + 9]).unwrap();
    let reply = b.encrypt(b"reply").unwrap();
    a.decrypt(NOW, &reply).unwrap();
    let next = a.encrypt(b"next chain").unwrap();
    assert_eq!(b.decrypt(NOW, &next).unwrap(), b"next chain");

    // The oldest keys went; the newest late ones still open.
    assert_eq!(b.decrypt(NOW, &sent[1]), Err(Error::Auth));
    assert_eq!(b.decrypt(NOW, &sent[MAX_SKIP + 8]).unwrap(), b"x");
    assert!(Ratchet::from_bytes(&b.to_bytes()).is_some());
}

#[test]
fn skipped_keys_expire_after_seven_days() {
    let (mut a, mut b) = warm();
    let late = a.encrypt(b"late").unwrap();
    let next = a.encrypt(b"next").unwrap();
    b.decrypt(NOW, &next).unwrap();

    b.expire(NOW + SKIP_TTL_SECS - 1);
    let mut still_valid = b.clone();
    assert_eq!(still_valid.decrypt(NOW, &late).unwrap(), b"late");

    b.expire(NOW + SKIP_TTL_SECS);
    assert_eq!(b.decrypt(NOW, &late), Err(Error::Auth));
}

/// Forward secrecy: a state captured now cannot open messages received before.
#[test]
fn captured_state_cannot_read_the_past() {
    let (mut a, mut b) = warm();
    let old = a.encrypt(b"old").unwrap();
    b.decrypt(NOW, &old).unwrap();

    let mut captured = b.clone();

    assert_eq!(captured.decrypt(NOW, &old), Err(Error::Auth));
}

/// Healing: after one round trip with fresh DH keys, a state captured earlier
/// can no longer follow the conversation.
#[test]
fn captured_state_loses_the_conversation_after_a_round_trip() {
    let (mut a, mut b) = warm();
    let mut captured = b.clone();

    let to_b = a.encrypt(b"1").unwrap();
    b.decrypt(NOW, &to_b).unwrap();
    let to_a = b.encrypt(b"2").unwrap();
    a.decrypt(NOW, &to_a).unwrap();
    let after = a.encrypt(b"3").unwrap();

    // The captured copy can still read `to_b`, sent on the chain it knew.
    assert!(captured.decrypt(NOW, &to_b).is_ok());
    // A has since mixed in a DH secret the captured copy never had.
    assert_eq!(captured.decrypt(NOW, &after), Err(Error::Auth));
    assert_eq!(b.decrypt(NOW, &after).unwrap(), b"3");
}

#[test]
fn stored_state_continues_the_conversation() {
    let (mut a, mut b) = warm();
    let late = a.encrypt(b"late").unwrap();
    let next = a.encrypt(b"next").unwrap();
    b.decrypt(NOW, &next).unwrap();

    let mut a = Ratchet::from_bytes(&a.to_bytes()).unwrap();
    let mut b = Ratchet::from_bytes(&b.to_bytes()).unwrap();

    assert_eq!(b.decrypt(NOW, &late).unwrap(), b"late");
    let reply = b.encrypt(b"reply").unwrap();
    assert_eq!(a.decrypt(NOW, &reply).unwrap(), b"reply");
}

#[test]
fn fresh_b_state_survives_storage() {
    let (mut a, b) = pair();
    let mut b = Ratchet::from_bytes(&b.to_bytes()).unwrap();
    let hello = a.encrypt(b"hello").unwrap();

    assert!(!b.can_send());
    assert_eq!(b.decrypt(NOW, &hello).unwrap(), b"hello");
}

#[test]
fn damaged_stored_state_is_refused() {
    let (a, _) = warm();
    let bytes = a.to_bytes();

    assert!(Ratchet::from_bytes(&bytes[..bytes.len() - 1]).is_none());
    assert!(Ratchet::from_bytes(&[bytes.as_slice(), &[0]].concat()).is_none());
    assert!(Ratchet::from_bytes(&[9]).is_none());
    assert!(Ratchet::from_bytes(&[]).is_none());
}

/// Spec 8.1: the header is `DH(32) || PN(4) || N(4)`, sealed to 80 bytes
/// with A's first header key `HKDF(CRS, "SC1 ratchet header A")`.
/// 仕様 8.1: ヘッダーは `DH(32) || PN(4) || N(4)`。A の最初のヘッダー鍵で封じて 80 バイト。
#[test]
fn the_first_header_opens_with_the_key_of_the_spec() {
    let crs = Secret::new([7; KEY_LEN]);
    let b_key = DhSecret::random().unwrap();
    let mut a = Ratchet::new_a(&crs, &b_key.public()).unwrap();
    let header_key = sc_crypto::derive(crs.bytes(), Label::RatchetHeaderA, &[]);
    assert_eq!(HEADER_LEN, 80);

    for n in 0..3u8 {
        let message = a.encrypt(b"x").unwrap();
        let header = sc_crypto::open(&header_key, &[], &message[..HEADER_LEN]).unwrap();

        assert_eq!(header.len(), KEY_LEN + 8);
        assert_ne!(header[..KEY_LEN], [0; KEY_LEN]);
        assert_eq!(header[KEY_LEN..], [0, 0, 0, 0, 0, 0, 0, n]);
    }
}

/// Spec 8.1 (must): a DH key of low order is refused, at the start and in a
/// received header, and the state stays as it was.
/// 仕様 8.1（必須）: 位数の小さい DH 鍵は、開始のときも、届いたヘッダーでも拒む。状態は変わらない。
#[test]
fn a_low_order_ratchet_key_is_refused_and_changes_nothing() {
    const LOW_ORDER: [u8; KEY_LEN] = [0; KEY_LEN];
    let crs = Secret::new([7; KEY_LEN]);
    assert_eq!(Ratchet::new_a(&crs, &LOW_ORDER).err(), Some(Error::Dh));

    // A header only the contact can make, naming the low-order key.
    let mut b = Ratchet::new_b(&crs, DhSecret::random().unwrap());
    let before = b.to_bytes();
    let header_key = sc_crypto::derive(crs.bytes(), Label::RatchetHeaderA, &[]);
    let header = [&LOW_ORDER[..], &[0; 8]].concat();
    let mut message = sc_crypto::seal(&header_key, &[], &header).unwrap();
    message.extend_from_slice(&[0; 64]);

    assert_eq!(b.decrypt(NOW, &message), Err(Error::Dh));
    assert_eq!(*b.to_bytes(), *before);
}

/// Spec 8.1: 1000 keys may be skipped in each chain. A message that turns
/// the ratchet may skip that many in the old chain and again in the new
/// one; the oldest keys then go, and one more in either chain is refused.
/// 仕様 8.1: 飛ばせるのは、鎖ごとに 1000 個まで。ラチェットを回すメッセージは、古い鎖と
/// 新しい鎖でそれぞれ 1000 個まで飛ばせる。古い鍵から捨て、どちらかが 1 つでも多ければ拒む。
#[test]
fn the_skip_limit_counts_each_chain() {
    let (mut a, mut b) = warm();
    let old: Vec<_> = (0..MAX_SKIP).map(|_| a.encrypt(b"old").unwrap()).collect();
    b.decrypt(NOW, &a.encrypt(b"seen").unwrap()).unwrap();
    let lost: Vec<_> = (0..MAX_SKIP).map(|_| a.encrypt(b"lost").unwrap()).collect();

    // A turns the ratchet, then loses another thousand.
    a.decrypt(NOW, &b.encrypt(b"turn").unwrap()).unwrap();
    for _ in 0..MAX_SKIP {
        a.encrypt(b"lost too").unwrap();
    }
    let turned = a.encrypt(b"arrives").unwrap();
    assert_eq!(b.decrypt(NOW, &turned).unwrap(), b"arrives");

    // Only the newest thousand keys are left.
    assert_eq!(b.decrypt(NOW, &old[0]), Err(Error::Auth));
    assert_eq!(b.decrypt(NOW, &lost[MAX_SKIP - 1]), Err(Error::Auth));

    // One more than a thousand in the new chain alone is refused.
    for _ in 0..=MAX_SKIP {
        a.encrypt(b"lost").unwrap();
    }
    assert_eq!(
        b.decrypt(NOW, &a.encrypt(b"late").unwrap()),
        Err(Error::Skip)
    );
}
