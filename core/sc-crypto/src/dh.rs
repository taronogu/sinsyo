//! X25519 key agreement for the ratchet (spec 3).
//! ラチェットに使う X25519 の鍵共有（仕様 3 章）。

use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroize;

use crate::Error;
use crate::random::fill;
use crate::secret::{KEY_LEN, Secret};

/// An X25519 private key; wiped on drop by the library.
/// X25519 の秘密鍵。破棄時にライブラリが消去する。
#[derive(Clone)]
pub struct DhSecret(StaticSecret);

impl DhSecret {
    /// Generates a key from the OS random source. OS の乱数から鍵を作る。
    pub fn random() -> Result<Self, Error> {
        let mut seed = [0u8; KEY_LEN];
        fill(&mut seed)?;
        let secret = StaticSecret::from(seed);
        seed.zeroize();

        Ok(Self(secret))
    }

    /// Restores a stored key. 保存した鍵を復元する。
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(StaticSecret::from(bytes))
    }

    /// Raw bytes, for encrypted storage only. 暗号化して保存するためだけに取り出す。
    pub fn to_bytes(&self) -> [u8; KEY_LEN] {
        self.0.to_bytes()
    }

    /// The matching public key. 対応する公開鍵。
    pub fn public(&self) -> [u8; KEY_LEN] {
        PublicKey::from(&self.0).to_bytes()
    }

    /// Shared secret with `peer`. A low-order peer key would force a known
    /// output, so it is refused.
    /// `peer` との共有値。位数の小さい公開鍵は出力を固定できるので拒む。
    pub fn agree(&self, peer: &[u8; KEY_LEN]) -> Result<Secret, Error> {
        let shared = self.0.diffie_hellman(&PublicKey::from(*peer));
        if !shared.was_contributory() {
            return Err(Error::Dh);
        }

        Ok(Secret::new(shared.to_bytes()))
    }
}
