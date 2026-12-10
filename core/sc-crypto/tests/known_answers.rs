//! Known answers from published vectors: a library that computes something
//! else than the standard would pass every round-trip test.
//! 公開されている試験値との照合。標準と違う計算をするライブラリーでも、往復の試験は通るため。

use argon2::{Algorithm, Argon2, AssociatedData, Params, ParamsBuilder, Version};
use libcrux_ml_kem::mlkem768::MlKem768PublicKey;
use libcrux_ml_kem::mlkem768::portable;
use sc_crypto::{KEM_CT_LEN, KEM_SEED_LEN, PwCost, SALT_LEN, Secret};
use shake::{ExtendableOutput, Shake128, Update, XofReader};

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    hex::decode(text).unwrap().try_into().unwrap()
}

/// draft-irtf-cfrg-xchacha-03, A.3.1. `seal` picks its own nonce, so only
/// the opening side can be checked against the vector.
/// `seal` はノンスを自分で選ぶので、試験値と照合できるのは、開く側だけ。
#[test]
fn xchacha20_poly1305_opens_the_draft_vector() {
    let key = Secret::new(unhex(
        "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f",
    ));
    let aad = hex::decode("50515253c0c1c2c3c4c5c6c7").unwrap();
    let nonce = "404142434445464748494a4b4c4d4e4f5051525354555657";
    let ciphertext = "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb\
                      731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452\
                      2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
                      21f9664c97637da9768812f615c68b13b52e";
    let tag = "c0875924c1c7987947deafd8780acf49";
    let sealed = hex::decode([nonce, ciphertext, tag].concat()).unwrap();

    let plain = sc_crypto::open(&key, &aad, &sealed).unwrap();

    assert_eq!(
        plain,
        b"Ladies and Gentlemen of the class of '99: If I could offer you \
          only one tip for the future, sunscreen would be it."
    );
}

/// RFC 9106, 5.3 (Argon2id, version 0x13). The vector has a secret and
/// associated data, which `stretch` never passes: it checks the library.
/// 試験値は、秘密と付加データを使う。`stretch` はどちらも渡さないので、確かめるのは
/// ライブラリー。
#[test]
fn argon2id_matches_rfc9106() {
    let params = ParamsBuilder::new()
        .m_cost(32)
        .t_cost(3)
        .p_cost(4)
        .data(AssociatedData::new(&[0x04; 12]).unwrap())
        .build()
        .unwrap();
    let hasher =
        Argon2::new_with_secret(&[0x03; 8], Algorithm::Argon2id, Version::V0x13, params).unwrap();
    let mut tag = [0u8; 32];
    hasher
        .hash_password_into(&[0x01; 32], &[0x02; 16], &mut tag)
        .unwrap();

    assert_eq!(
        hex::encode(tag),
        "0d640df58d78766c08c037a34a8b53c9d01ef0452d75b65eb52520e96b01e659"
    );
}

/// Ties `stretch` to the library checked above: the same algorithm and
/// version, no secret, no associated data.
/// `stretch` を、上で確かめたライブラリーに結び付ける。同じ方式と版で、秘密と付加データはなし。
#[test]
fn stretch_is_plain_argon2id_v13() {
    let cost = PwCost {
        mem_kib: 32,
        passes: 3,
        lanes: 4,
    };
    let params = Params::new(cost.mem_kib, cost.passes, cost.lanes, Some(32)).unwrap();
    let mut expected = [0u8; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(&[0x01; 32], &[0x02; SALT_LEN], &mut expected)
        .unwrap();

    let stretched = sc_crypto::stretch(&[0x01; 32], &[0x02; SALT_LEN], cost).unwrap();

    assert_eq!(stretched.bytes(), &expected);
}

// The first 100 of the "accumulated" ML-KEM-768 vectors (C2SP CCTV; the
// value is the one in Go's crypto/mlkem tests).
// ML-KEM-768 の「累積」試験値の最初の 100 件（C2SP CCTV。値は Go の crypto/mlkem の試験と同じ）。
const KEM_ROUNDS: usize = 100;
const KEM_ACCUMULATED: &str = "1114b1b6699ed191734fa339376afa7e285c9e6acf6ff0177d346696ce564415";

/// FIPS 203 key generation, encapsulation and decapsulation, the rejection
/// of a random ciphertext included. `kem_encap` picks its own randomness,
/// so the vectors' randomness goes to the library directly.
/// FIPS 203 の鍵生成、共有鍵の作成と取り出し。乱数の暗号文を退ける場合も含む。`kem_encap` は
/// 乱数を自分で選ぶので、試験値の乱数は、ライブラリーに直接渡す。
#[test]
fn ml_kem_768_matches_the_accumulated_vectors() {
    let mut inputs = Shake128::default().finalize_xof();
    let mut outputs = Shake128::default();

    for _ in 0..KEM_ROUNDS {
        let mut seed = [0u8; KEM_SEED_LEN];
        inputs.read(&mut seed);
        let (secret, ek) = sc_crypto::kem_from_seed(seed);
        outputs.update(&ek);

        let mut coins = [0u8; 32];
        inputs.read(&mut coins);
        let (ct, shared) = portable::encapsulate(&MlKem768PublicKey::from(ek), coins);
        outputs.update(ct.as_ref());
        outputs.update(&shared);
        let opened = sc_crypto::kem_decap(&secret, ct.as_ref()).unwrap();
        assert_eq!(opened.bytes(), &shared);

        let mut forged = [0u8; KEM_CT_LEN];
        inputs.read(&mut forged);
        let rejected = sc_crypto::kem_decap(&secret, &forged).unwrap();
        outputs.update(rejected.bytes());
    }

    let mut digest = [0u8; 32];
    outputs.finalize_xof().read(&mut digest);
    assert_eq!(hex::encode(digest), KEM_ACCUMULATED);
}
