use minicbor::{Decode, Encode};

use crate::Error;

/// Encodes with the derive rules: integer keys in ascending order, shortest
/// integers, definite lengths. That is the deterministic form of spec 0.
/// 整数キーの昇順、最短の整数、長さの明示で符号化する。仕様 0 章の決定的な形。
pub(crate) fn encode<T: Encode<()>>(value: &T) -> Vec<u8> {
    minicbor::to_vec(value).expect("writing to a Vec cannot fail")
}

/// Decodes, then re-encodes and compares. One value has one accepted byte
/// string, so a relay cannot alter bytes without changing the meaning.
/// 復号した値を符号化し直して比べる。1 つの値に対して受け付けるバイト列は 1 つだけ。
pub(crate) fn decode<'b, T>(bytes: &'b [u8]) -> Result<T, Error>
where
    T: Decode<'b, ()> + Encode<()>,
{
    let value: T = minicbor::decode(bytes).map_err(|_| Error::Malformed)?;
    if encode(&value) != bytes {
        return Err(Error::NonCanonical);
    }

    Ok(value)
}

/// Refuses other versions; a newer one is reported so the app can say so.
/// 他の版を拒む。新しい版はアプリが表示できるよう区別して返す。
pub(crate) fn check_version(version: u64) -> Result<(), Error> {
    let ours = u64::from(crate::VERSION);
    if version > ours {
        return Err(Error::Newer(version));
    }
    if version < ours {
        return Err(Error::Malformed);
    }

    Ok(())
}
