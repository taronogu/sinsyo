use sha2::{Digest, Sha256, Sha512};

/// SHA-256 output size. SHA-256 の出力長。
pub const SHA256_LEN: usize = 32;
/// SHA-512 output size. SHA-512 の出力長。
pub const SHA512_LEN: usize = 64;

/// Hashes the parts as one concatenated input. 各部分を連結した入力のハッシュ。
pub fn sha256(parts: &[&[u8]]) -> [u8; SHA256_LEN] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }

    hasher.finalize().into()
}

/// Transcript hash (TH) and CPace use SHA-512. 交換の記録と CPace は SHA-512 を使う。
pub fn sha512(parts: &[&[u8]]) -> [u8; SHA512_LEN] {
    let mut hasher = Sha512::new();
    for part in parts {
        hasher.update(part);
    }

    hasher.finalize().into()
}
