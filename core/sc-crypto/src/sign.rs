//! Ed25519 signatures, for lists the operator publishes (spec 6.5.6).
//! Ed25519 の署名。運営者が出す一覧に使う（仕様 6.5.6）。

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

/// Size of a signing key's public half. 署名鍵の公開鍵の長さ。
pub const SIGN_PK_LEN: usize = 32;
/// Size of a signing key's secret half. 署名鍵の秘密鍵の長さ。
pub const SIGN_SK_LEN: usize = 32;
/// Size of a signature. 署名の長さ。
pub const SIGNATURE_LEN: usize = 64;

/// The public half of secret key `sk`. 秘密鍵 `sk` に対応する公開鍵。
pub fn sign_public(sk: &[u8; SIGN_SK_LEN]) -> [u8; SIGN_PK_LEN] {
    SigningKey::from_bytes(sk).verifying_key().to_bytes()
}

/// Signs `message` with `sk`. `sk` で `message` に署名する。
pub fn sign(sk: &[u8; SIGN_SK_LEN], message: &[u8]) -> [u8; SIGNATURE_LEN] {
    SigningKey::from_bytes(sk).sign(message).to_bytes()
}

/// True when `signature` is `pk`'s over `message`. Weak keys and
/// non-canonical signatures are refused.
/// `signature` が、`pk` による `message` への署名なら真。弱い鍵と、正規形でない署名は拒む。
pub fn signature_valid(
    pk: &[u8; SIGN_PK_LEN],
    message: &[u8],
    signature: &[u8; SIGNATURE_LEN],
) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(pk) else {
        return false;
    };

    key.verify_strict(message, &Signature::from_bytes(signature))
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SK: [u8; SIGN_SK_LEN] = [7; SIGN_SK_LEN];

    #[test]
    fn a_signature_holds_for_its_key_and_message_only() {
        let pk = sign_public(&SK);
        let signature = sign(&SK, b"list");

        assert!(signature_valid(&pk, b"list", &signature));
        assert!(!signature_valid(&pk, b"lisT", &signature));
        assert!(!signature_valid(
            &sign_public(&[8; SIGN_SK_LEN]),
            b"list",
            &signature
        ));
    }

    #[test]
    fn a_changed_signature_is_refused() {
        let pk = sign_public(&SK);
        let mut signature = sign(&SK, b"list");
        signature[0] ^= 1;

        assert!(!signature_valid(&pk, b"list", &signature));
    }
}
