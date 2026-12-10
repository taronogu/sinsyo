use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

use crate::Error;
use crate::random::fill;
use crate::secret::Secret;

/// XChaCha20 nonce size; long enough to pick at random. 乱数で選べる長さのノンス。
pub const NONCE_LEN: usize = 24;
/// Poly1305 tag size. Poly1305 のタグ長。
pub const TAG_LEN: usize = 16;

/// Encrypts to `nonce || ciphertext || tag` with a fresh random nonce.
/// 新しい乱数のノンスで `ノンス || 暗号文 || タグ` に暗号化する。
pub fn seal(key: &Secret, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, Error> {
    let mut nonce = [0u8; NONCE_LEN];
    fill(&mut nonce)?;

    let sealed = cipher(key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| Error::Auth)?;

    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Reverses [`seal`]. Fails on a wrong key, wrong aad, or any altered byte.
/// [`seal`] の逆。鍵や aad の違い、1 バイトの改ざんでも失敗する。
pub fn open(key: &Secret, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, Error> {
    if sealed.len() < NONCE_LEN + TAG_LEN {
        return Err(Error::Short);
    }

    let (nonce, body) = sealed.split_at(NONCE_LEN);
    let nonce = XNonce::try_from(nonce).map_err(|_| Error::Short)?;
    cipher(key)
        .decrypt(&nonce, Payload { msg: body, aad })
        .map_err(|_| Error::Auth)
}

fn cipher(key: &Secret) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.bytes().into())
}
