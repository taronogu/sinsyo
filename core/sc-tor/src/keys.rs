use tor_hscrypto::pk::{HsClientDescEncKey, HsClientDescEncSecretKey, HsId, HsIdKey, HsIdKeypair};
use tor_llcrypto::pk::{curve25519, ed25519};

use crate::Error;

/// Stored size of an onion identity (expanded Ed25519 secret key).
/// 保存するオニオンの秘密鍵（展開済みの Ed25519）の長さ。
pub const ONION_SECRET_LEN: usize = 64;
/// Client-auth key size (X25519). クライアント認証鍵（X25519）の長さ。
pub const AUTH_KEY_LEN: usize = 32;
/// Size of an introduction-point secret key. 紹介点の秘密鍵の長さ。
pub const SERVICE_KEY_LEN: usize = 32;

/// An onion service identity. Made without Tor, because the address is handed
/// over during the key exchange (spec 5.4).
/// オニオンサービスの鍵。鍵交換でアドレスを渡すので、Tor なしで作る。
pub struct OnionKey(ed25519::ExpandedKeypair);

impl OnionKey {
    /// A new identity. 新しい鍵を作る。
    pub fn generate() -> Self {
        let keypair = ed25519::Keypair::generate(&mut rand::rng());

        Self(ed25519::ExpandedKeypair::from(&keypair))
    }

    /// Restores a stored identity. 保存した鍵を復元する。
    pub fn from_bytes(secret: [u8; ONION_SECRET_LEN]) -> Result<Self, Error> {
        ed25519::ExpandedKeypair::from_secret_key_bytes(secret)
            .map(Self)
            .ok_or(Error::Key)
    }

    /// Secret bytes, for encrypted storage only. 暗号化して保存するためだけに取り出す。
    pub fn to_bytes(&self) -> [u8; ONION_SECRET_LEN] {
        self.0.to_secret_key_bytes()
    }

    /// The `….onion` address. `.onion` アドレス。
    pub fn address(&self) -> String {
        use safelog::DisplayRedacted;
        let id: HsId = HsIdKey::from(*self.0.public()).id();

        id.display_unredacted().to_string()
    }

    pub(crate) fn keypair(&self) -> HsIdKeypair {
        HsIdKeypair::from(
            ed25519::ExpandedKeypair::from_secret_key_bytes(self.to_bytes())
                .expect("key was valid"),
        )
    }
}

/// A client-auth key pair: the public half lets its holder be allowed to find
/// an onion service; the secret half does the finding.
/// クライアント認証の鍵の組。公開鍵を登録された者だけが、そのオニオンサービスを発見できる。
pub struct AuthKey(curve25519::StaticSecret);

impl AuthKey {
    /// A new key pair. 新しい鍵の組を作る。
    pub fn generate() -> Self {
        Self(curve25519::StaticSecret::random_from_rng(&mut rand::rng()))
    }

    /// Restores a stored key. 保存した鍵を復元する。
    pub fn from_bytes(secret: [u8; AUTH_KEY_LEN]) -> Self {
        Self(curve25519::StaticSecret::from(secret))
    }

    /// Secret bytes, for encrypted storage only. 暗号化して保存するためだけに取り出す。
    pub fn to_bytes(&self) -> [u8; AUTH_KEY_LEN] {
        self.0.to_bytes()
    }

    /// The public half, sent to the service owner. 公開鍵。サービスの持ち主に渡す。
    pub fn public(&self) -> [u8; AUTH_KEY_LEN] {
        curve25519::PublicKey::from(&self.0).to_bytes()
    }

    pub(crate) fn secret(&self) -> HsClientDescEncSecretKey {
        HsClientDescEncSecretKey::from(curve25519::StaticSecret::from(self.to_bytes()))
    }
}

/// The form Arti's configuration expects for an allowed client.
/// 許可するクライアントを Arti の設定に書くときの形。
pub(crate) fn allowed_client(public: &[u8; AUTH_KEY_LEN]) -> String {
    HsClientDescEncKey::from(curve25519::PublicKey::from(*public)).to_string()
}

pub(crate) fn parse_onion(address: &str) -> Result<HsId, Error> {
    address.parse().map_err(|_| Error::Key)
}

/// True when `address` is a well-formed `….onion` address, checksum included.
/// For addresses a user typed.
/// `address` が、チェックサムまで含めて正しい形の `.onion` アドレスなら真。利用者が手で
/// 入力したアドレスを確かめる。
pub fn is_onion(address: &str) -> bool {
    parse_onion(address).is_ok()
}
