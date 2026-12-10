//! Wrappers around audited primitives and the KDF labels (spec 3).
//!
//! Upper layers name a purpose, never an algorithm.
//! 上の層は用途を指定し、アルゴリズムを直接は呼ばない。

mod aead;
mod dh;
mod hash;
mod kdf;
mod kem;
mod label;
mod pwhash;
mod random;
mod secret;
mod sign;

pub use aead::{NONCE_LEN, TAG_LEN, open, seal};
pub use dh::DhSecret;
pub use hash::{SHA256_LEN, SHA512_LEN, sha256, sha512};
pub use kdf::{derive, derive_salted, mac, mac_matches};
pub use kem::{
    KEM_CT_LEN, KEM_EK_LEN, KEM_SEED_LEN, KemSecret, kem_decap, kem_encap, kem_from_seed,
    kem_keypair,
};
pub use label::Label;
pub use pwhash::{PwCost, SALT_LEN, stretch};
pub use random::fill;
pub use secret::{KEY_LEN, Secret};
pub use sign::{SIGN_PK_LEN, SIGN_SK_LEN, SIGNATURE_LEN, sign, sign_public, signature_valid};

/// Failures a caller can act on. 呼び出し側が対処できる失敗。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// Wrong key, or the data was altered. 鍵が違う、または改ざんされた。
    #[error("authentication failed")]
    Auth,
    /// Input shorter than nonce plus tag. 入力がノンスとタグより短い。
    #[error("input too short")]
    Short,
    /// The OS random source failed. OS の乱数が失敗した。
    #[error("random source failed")]
    Random,
    /// The peer's X25519 key is a low-order point. 相手の X25519 公開鍵の位数が小さい。
    #[error("key agreement failed")]
    Dh,
    /// ML-KEM key or ciphertext is malformed. ML-KEM の鍵または暗号文が不正。
    #[error("key encapsulation failed")]
    Kem,
    /// Argon2id rejected the parameters. Argon2id がパラメーターを拒んだ。
    #[error("password hashing failed")]
    PwHash,
}
