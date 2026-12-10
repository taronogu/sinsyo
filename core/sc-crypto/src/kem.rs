//! ML-KEM-768 (FIPS 203). Uses the portable code path, the one covered by
//! formal verification.
//! ML-KEM-768。形式検証の対象である移植版の実装を使う。

use libcrux_ml_kem::mlkem768::portable;
use libcrux_ml_kem::mlkem768::{MlKem768Ciphertext, MlKem768PrivateKey, MlKem768PublicKey};
use zeroize::Zeroize;

use crate::Error;
use crate::random::fill;
use crate::secret::{KEY_LEN, Secret};

/// Encapsulation key size. 公開鍵の長さ。
pub const KEM_EK_LEN: usize = 1184;
/// Ciphertext size. 暗号文の長さ。
pub const KEM_CT_LEN: usize = 1088;

/// Size of the seed a key pair is made from. 鍵の組のもとになる乱数の長さ。
pub const KEM_SEED_LEN: usize = 64;

/// Decapsulation key; lives for one exchange only. 秘密鍵。1 回の交換でだけ使う。
pub struct KemSecret(MlKem768PrivateKey);

impl Drop for KemSecret {
    fn drop(&mut self) {
        // The type exposes no mutable access, so overwrite it with a zero key.
        // 可変の参照を取れないので、ゼロの鍵で上書きする。
        self.0 = MlKem768PrivateKey::default();
        // Read after the write: a write nobody reads may be optimised away.
        // 書いた後に読む。誰も読まない書き込みは、最適化で消されることがある。
        std::hint::black_box(&self.0);
    }
}

/// Makes a key pair; the public half goes to the peer. 鍵の組を作る。公開鍵を相手に送る。
pub fn kem_keypair() -> Result<(KemSecret, [u8; KEM_EK_LEN]), Error> {
    let mut seed = [0u8; KEM_SEED_LEN];
    fill(&mut seed)?;
    let pair = kem_from_seed(seed);
    seed.zeroize();

    Ok(pair)
}

/// The key pair a seed stands for. An introduction takes days, so its seed
/// is kept in the encrypted store and the keys are made again from it.
/// 乱数から決まる鍵の組。紹介は日をまたぐので、乱数を暗号化した保存に置き、鍵を作り直す。
pub fn kem_from_seed(seed: [u8; KEM_SEED_LEN]) -> (KemSecret, [u8; KEM_EK_LEN]) {
    let (secret, public) = portable::generate_key_pair(seed).into_parts();

    (KemSecret(secret), public.into())
}

/// Encapsulates to the peer's key. FIPS 203 requires checking the key first.
/// 相手の公開鍵に対して共有鍵を作る。FIPS 203 に従い、先に公開鍵を検査する。
pub fn kem_encap(peer_ek: &[u8]) -> Result<([u8; KEM_CT_LEN], Secret), Error> {
    let ek = MlKem768PublicKey::try_from(peer_ek).map_err(|_| Error::Kem)?;
    if !portable::validate_public_key(&ek) {
        return Err(Error::Kem);
    }

    let mut coins = [0u8; KEY_LEN];
    fill(&mut coins)?;
    let (ciphertext, shared) = portable::encapsulate(&ek, coins);
    coins.zeroize();

    Ok((ciphertext.into(), Secret::new(shared)))
}

/// Recovers the shared key. A forged ciphertext yields an unrelated key, not
/// an error, so the caller must confirm the key by using it.
/// 共有鍵を取り出す。偽の暗号文はエラーにならず無関係の鍵になるので、使って確かめる。
pub fn kem_decap(secret: &KemSecret, ciphertext: &[u8]) -> Result<Secret, Error> {
    let ct = MlKem768Ciphertext::try_from(ciphertext).map_err(|_| Error::Kem)?;

    Ok(Secret::new(portable::decapsulate(&secret.0, &ct)))
}
