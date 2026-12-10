use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::hash::SHA256_LEN;
use crate::label::Label;
use crate::secret::{KEY_LEN, Secret};

/// `HKDF(ikm, label || context)` in the spec: HKDF-SHA-256, zero salt, 32 bytes.
/// 仕様書の `HKDF(ikm, ラベル || 付加情報)`。ソルトはゼロ、出力は 32 バイト。
pub fn derive(ikm: &[u8], label: Label, context: &[&[u8]]) -> Secret {
    expand(None, ikm, label, context)
}

/// `HKDF(salt, ikm, label)` in the spec. 仕様書の `HKDF(salt, ikm, ラベル)`。
pub fn derive_salted(salt: &[u8], ikm: &[u8], label: Label, context: &[&[u8]]) -> Secret {
    expand(Some(salt), ikm, label, context)
}

fn expand(salt: Option<&[u8]>, ikm: &[u8], label: Label, context: &[&[u8]]) -> Secret {
    let mut info = label.bytes().to_vec();
    for part in context {
        info.extend_from_slice(part);
    }

    // 32 bytes never exceeds the HKDF-SHA-256 limit of 8160.
    // 32 バイトは HKDF-SHA-256 の上限 8160 を超えない。
    let mut out = [0u8; KEY_LEN];
    Hkdf::<Sha256>::new(salt, ikm)
        .expand(&info, &mut out)
        .expect("32 bytes is a valid HKDF length");

    Secret::new(out)
}

/// HMAC-SHA-256 over the concatenated parts. 連結した入力の HMAC-SHA-256。
pub fn mac(key: &Secret, parts: &[&[u8]]) -> [u8; SHA256_LEN] {
    keyed(key, parts).finalize().into_bytes().into()
}

/// Constant-time check, so timing does not leak how many bytes matched.
/// 一致したバイト数が時間から漏れないよう、定数時間で比べる。
pub fn mac_matches(key: &Secret, parts: &[&[u8]], tag: &[u8]) -> bool {
    keyed(key, parts).verify_slice(tag).is_ok()
}

fn keyed(key: &Secret, parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut hmac =
        Hmac::<Sha256>::new_from_slice(key.bytes()).expect("HMAC accepts any key length");
    for part in parts {
        hmac.update(part);
    }

    hmac
}
