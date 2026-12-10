//! Known-answer tests against published vectors, plus tamper tests.
//! 公開の試験値との照合と、改ざんの試験。

use sc_crypto::{Error, Label, PwCost, SALT_LEN, Secret};

fn key(byte: u8) -> Secret {
    Secret::new([byte; sc_crypto::KEY_LEN])
}

#[test]
fn sha256_abc() {
    let want = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert_eq!(hex::encode(sc_crypto::sha256(&[b"a", b"bc"])), want);
}

#[test]
fn sha512_abc() {
    let want = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
                2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";
    assert_eq!(hex::encode(sc_crypto::sha512(&[b"abc"])), want);
}

/// RFC 4231 test case 2, with the key zero-padded to our key size.
/// HMAC pads short keys with zeros, so the tag is unchanged.
#[test]
fn hmac_rfc4231_case2() {
    let mut raw = [0u8; sc_crypto::KEY_LEN];
    raw[..4].copy_from_slice(b"Jefe");
    let want = "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843";

    let tag = sc_crypto::mac(&Secret::new(raw), &[b"what do ya want ", b"for nothing?"]);

    assert_eq!(hex::encode(tag), want);
}

#[test]
fn mac_rejects_altered_tag() {
    let k = key(7);
    let mut tag = sc_crypto::mac(&k, &[b"msg"]);
    assert!(sc_crypto::mac_matches(&k, &[b"msg"], &tag));

    tag[0] ^= 1;

    assert!(!sc_crypto::mac_matches(&k, &[b"msg"], &tag));
    assert!(!sc_crypto::mac_matches(&k, &[b"msg"], &tag[..8]));
}

/// Expected values come from an independent HKDF-SHA-256 written in Python
/// and checked against RFC 5869 test case 1.
#[test]
fn derive_matches_independent_hkdf() {
    let plain = sc_crypto::derive(&[9u8; 32], Label::MailBox, &[&[1], &[0, 0, 0x4f, 0x1a]]);
    let salted = sc_crypto::derive_salted(&[1u8; 64], &[3u8; 64], Label::ContactRoot, &[]);

    assert_eq!(
        hex::encode(plain.bytes()),
        "a37523da15c5de082dcf2fbe8a65e922fd7c8c2481da46f68ca5e5bcd013c563"
    );
    assert_eq!(
        hex::encode(salted.bytes()),
        "913f69d2930224740eae6ada3644e4ef49644627138c44b091586aea3296e3b0"
    );
}

#[test]
fn derive_separates_labels_and_context() {
    let ikm = [9u8; 32];
    let a = sc_crypto::derive(&ikm, Label::KxKemA, &[]);
    let b = sc_crypto::derive(&ikm, Label::KxKemB, &[]);
    let c = sc_crypto::derive(&ikm, Label::MailBox, &[&[1], &[0, 0, 0, 5]]);
    let d = sc_crypto::derive(&ikm, Label::MailBox, &[&[2], &[0, 0, 0, 5]]);

    assert_ne!(a.bytes(), b.bytes());
    assert_ne!(c.bytes(), d.bytes());
    assert_eq!(
        a.bytes(),
        sc_crypto::derive(&ikm, Label::KxKemA, &[]).bytes()
    );
}

#[test]
fn derive_salted_depends_on_salt() {
    let ikm = [3u8; 64];
    let a = sc_crypto::derive_salted(&[1u8; 64], &ikm, Label::ContactRoot, &[]);
    let b = sc_crypto::derive_salted(&[2u8; 64], &ikm, Label::ContactRoot, &[]);

    assert_ne!(a.bytes(), b.bytes());
}

#[test]
fn seal_open_roundtrip() {
    let k = key(1);
    let sealed = sc_crypto::seal(&k, b"aad", b"hello").unwrap();

    assert_eq!(sealed.len(), sc_crypto::NONCE_LEN + 5 + sc_crypto::TAG_LEN);
    assert_eq!(sc_crypto::open(&k, b"aad", &sealed).unwrap(), b"hello");
}

#[test]
fn seal_uses_fresh_nonce() {
    let k = key(1);
    let a = sc_crypto::seal(&k, b"", b"same").unwrap();
    let b = sc_crypto::seal(&k, b"", b"same").unwrap();

    assert_ne!(a, b);
}

#[test]
fn open_rejects_tampering() {
    let k = key(1);
    let sealed = sc_crypto::seal(&k, b"aad", b"hello").unwrap();

    for i in 0..sealed.len() {
        let mut bad = sealed.clone();
        bad[i] ^= 0x80;
        assert_eq!(
            sc_crypto::open(&k, b"aad", &bad),
            Err(Error::Auth),
            "byte {i}"
        );
    }

    assert_eq!(sc_crypto::open(&key(2), b"aad", &sealed), Err(Error::Auth));
    assert_eq!(sc_crypto::open(&k, b"other", &sealed), Err(Error::Auth));
    assert_eq!(
        sc_crypto::open(&k, b"aad", &sealed[..10]),
        Err(Error::Short)
    );
}

#[test]
fn stretch_depends_on_passcode_and_salt() {
    // Small cost keeps the test fast; the algorithm is the same.
    let cost = PwCost {
        mem_kib: 64,
        passes: 1,
        lanes: 1,
    };
    let salt = [5u8; SALT_LEN];

    let a = sc_crypto::stretch(b"123456", &salt, cost).unwrap();
    let b = sc_crypto::stretch(b"123457", &salt, cost).unwrap();
    let c = sc_crypto::stretch(b"123456", &[6u8; SALT_LEN], cost).unwrap();

    assert_ne!(a.bytes(), b.bytes());
    assert_ne!(a.bytes(), c.bytes());
    assert_eq!(
        a.bytes(),
        sc_crypto::stretch(b"123456", &salt, cost).unwrap().bytes()
    );
}

#[test]
fn stretch_rejects_invalid_cost() {
    let cost = PwCost {
        mem_kib: 1,
        passes: 0,
        lanes: 1,
    };

    assert_eq!(
        sc_crypto::stretch(b"1", &[0u8; SALT_LEN], cost).err(),
        Some(Error::PwHash)
    );
}

#[test]
fn secret_debug_hides_bytes() {
    assert_eq!(format!("{:?}", key(0xAB)), "Secret(..)");
}

#[test]
fn kem_roundtrip_and_sizes() {
    let (secret, ek) = sc_crypto::kem_keypair().unwrap();
    let (ct, sent) = sc_crypto::kem_encap(&ek).unwrap();

    assert_eq!(
        (ek.len(), ct.len()),
        (sc_crypto::KEM_EK_LEN, sc_crypto::KEM_CT_LEN)
    );
    assert_eq!(
        sc_crypto::kem_decap(&secret, &ct).unwrap().bytes(),
        sent.bytes()
    );
}

#[test]
fn kem_forged_ciphertext_gives_other_key() {
    let (secret, ek) = sc_crypto::kem_keypair().unwrap();
    let (mut ct, sent) = sc_crypto::kem_encap(&ek).unwrap();

    ct[0] ^= 1;

    assert_ne!(
        sc_crypto::kem_decap(&secret, &ct).unwrap().bytes(),
        sent.bytes()
    );
}

#[test]
fn kem_rejects_malformed_inputs() {
    let (secret, ek) = sc_crypto::kem_keypair().unwrap();

    // Coefficients of 0xFFF are above the modulus, which FIPS 203 forbids.
    let mut out_of_range = ek;
    out_of_range[..32].fill(0xff);

    assert_eq!(sc_crypto::kem_encap(&ek[..100]).err(), Some(Error::Kem));
    assert_eq!(sc_crypto::kem_encap(&out_of_range).err(), Some(Error::Kem));
    assert_eq!(
        sc_crypto::kem_decap(&secret, &[0u8; 10]).err(),
        Some(Error::Kem)
    );
}

/// RFC 7748 section 6.1.
#[test]
fn dh_matches_rfc7748() {
    let key = |hex_str: &str| -> [u8; 32] { hex::decode(hex_str).unwrap().try_into().unwrap() };
    let alice = sc_crypto::DhSecret::from_bytes(key(
        "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
    ));
    let bob = sc_crypto::DhSecret::from_bytes(key(
        "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb",
    ));
    let shared = "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742";

    assert_eq!(
        hex::encode(alice.public()),
        "8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"
    );
    assert_eq!(
        hex::encode(alice.agree(&bob.public()).unwrap().bytes()),
        shared
    );
    assert_eq!(
        hex::encode(bob.agree(&alice.public()).unwrap().bytes()),
        shared
    );
}

#[test]
fn dh_refuses_low_order_key() {
    let secret = sc_crypto::DhSecret::random().unwrap();

    assert_eq!(secret.agree(&[0u8; 32]).err(), Some(Error::Dh));
}
