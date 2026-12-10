//! The operator's signed list of public mailboxes (spec 6.5.6).
//! 運営者が署名した、公開の預かり役の一覧（仕様 6.5.6）。
//!
//! ```text
//!  operator ── sign(list) ──▶ file on every mailbox ── DIRECTORY ──▶ app
//!  app: signature by a key it ships with?  serial above the one it holds?
//! ```
//!
//! The mailboxes pass the bytes on unread; only the signing key can change
//! the list.
//! 預かり役は、バイト列を読まずに渡すだけ。一覧を変えられるのは、署名鍵だけ。

use minicbor::{Decode, Decoder, Encode};
use sc_crypto::{SIGN_PK_LEN, SIGN_SK_LEN, SIGNATURE_LEN};

use crate::Error;

/// A signed list is at most this long. 署名つきの一覧の長さの上限。
pub const DIRECTORY_MAX_BYTES: usize = 4096;
/// A list names at most this many mailboxes. 一覧に載せる預かり役の数の上限。
pub const DIRECTORY_MAX_ENTRIES: usize = 16;

// Keeps a signature made for this list from passing for anything else.
// この一覧のための署名を、ほかの用途に使い回せないようにする。
const DOMAIN: &[u8] = b"SC1 directory";
const ONION_SUFFIX: &str = ".onion";
const ONION_NAME_LEN: usize = 56;

/// Whether a mailbox takes new registrations. 預かり役が新しい登録を受けるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Encode, Decode)]
#[cbor(index_only)]
pub enum Standing {
    /// In service. 運用中。
    #[n(0)]
    Open,
    /// Going away: those registered should leave. 終了予定。登録している利用者は、離れるべき。
    #[n(1)]
    Closing,
}

/// One mailbox of the list. 一覧の中の預かり役 1 台。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct Listed {
    /// Its address. アドレス。
    #[n(0)]
    pub onion: String,
    /// See [`Standing`]. 状態。
    #[cbor(n(1), decode_with = "standing_or_closing")]
    pub standing: Standing,
}

/// A standing that a later version adds reads as closing: one value this
/// version does not know must not cost it the whole list.
/// 後の版が足した状態は、終了予定と読む。知らない値 1 つのために、一覧の全体を失わない。
fn standing_or_closing<C>(
    decoder: &mut Decoder<'_>,
    ctx: &mut C,
) -> Result<Standing, minicbor::decode::Error> {
    let known = decoder.probe().decode_with(ctx);
    decoder.skip()?;

    Ok(known.unwrap_or(Standing::Closing))
}

/// The list. A mailbox that is not in it is no longer the operator's.
/// 一覧。載っていない預かり役は、もう運営者のものではない。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
pub struct Directory {
    /// Grows with every list; an app takes no list below the one it holds.
    /// 一覧を出すたびに増やす。アプリは、持っているものより小さい番号の一覧を受け取らない。
    #[n(0)]
    pub serial: u64,
    /// The mailboxes. 預かり役。
    #[n(1)]
    pub mailboxes: Vec<Listed>,
}

#[derive(Encode, Decode)]
struct Signed {
    #[cbor(n(0), with = "minicbor::bytes")]
    body: Vec<u8>,
    #[cbor(n(1), with = "minicbor::bytes")]
    signature: [u8; SIGNATURE_LEN],
}

impl Directory {
    /// The list signed with `sk`, as the mailboxes hand it out.
    /// `sk` で署名した一覧。預かり役が配る形。
    pub fn sign(&self, sk: &[u8; SIGN_SK_LEN]) -> Result<Vec<u8>, Error> {
        if !self.is_sound() {
            return Err(Error::Malformed);
        }
        let body = minicbor::to_vec(self).expect("writing to a Vec cannot fail");
        let signature = sc_crypto::sign(sk, &signed_bytes(&body));
        let bytes =
            minicbor::to_vec(Signed { body, signature }).expect("writing to a Vec cannot fail");
        if bytes.len() > DIRECTORY_MAX_BYTES {
            return Err(Error::Malformed);
        }

        Ok(bytes)
    }

    /// Reads a signed list; `None` unless one of `keys` signed it and it is
    /// well formed.
    /// 署名つきの一覧を読む。`keys` のどれかの署名があり、形が正しいときだけ返す。
    pub fn open(bytes: &[u8], keys: &[[u8; SIGN_PK_LEN]]) -> Option<Self> {
        if bytes.len() > DIRECTORY_MAX_BYTES {
            return None;
        }
        let signed: Signed = minicbor::decode(bytes).ok()?;
        let message = signed_bytes(&signed.body);
        let is_signed = keys
            .iter()
            .any(|key| sc_crypto::signature_valid(key, &message, &signed.signature));
        if !is_signed {
            return None;
        }
        let directory: Self = minicbor::decode(&signed.body).ok()?;

        directory.is_sound().then_some(directory)
    }

    fn is_sound(&self) -> bool {
        self.mailboxes.len() <= DIRECTORY_MAX_ENTRIES
            && self.mailboxes.iter().all(|listed| is_onion(&listed.onion))
    }
}

fn signed_bytes(body: &[u8]) -> Vec<u8> {
    [DOMAIN, body].concat()
}

/// True for the shape of a v3 onion address. v3 のオニオンアドレスの形なら真。
pub fn is_onion(address: &str) -> bool {
    let Some(name) = address.strip_suffix(ONION_SUFFIX) else {
        return false;
    };

    name.len() == ONION_NAME_LEN
        && name
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'2'..=b'7'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SK: [u8; SIGN_SK_LEN] = [3; SIGN_SK_LEN];
    const FIRST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.onion";
    const SECOND: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.onion";

    fn list(onions: &[&str]) -> Directory {
        Directory {
            serial: 4,
            mailboxes: onions
                .iter()
                .map(|onion| Listed {
                    onion: (*onion).to_owned(),
                    standing: Standing::Open,
                })
                .collect(),
        }
    }

    #[test]
    fn a_signed_list_reads_back_with_its_key() {
        let directory = list(&[FIRST, SECOND]);
        let bytes = directory.sign(&SK).unwrap();

        assert_eq!(
            Directory::open(&bytes, &[sc_crypto::sign_public(&SK)]),
            Some(directory)
        );
    }

    // A standing this version does not have. この版にない状態。
    const LATER_STANDING: u8 = 2;

    /// A later version may add a standing: this one reads it as closing,
    /// and keeps the rest of the list.
    /// 後の版が状態を足しても、この版は終了予定と読み、一覧の残りを保つ。
    #[test]
    fn a_standing_of_a_later_version_reads_as_closing() {
        let mut directory = list(&[FIRST, SECOND]);
        // The body ends with the standing of the last mailbox.
        // 本体の最後は、最後の預かり役の状態。
        let mut body = minicbor::to_vec(&directory).unwrap();
        *body.last_mut().unwrap() = LATER_STANDING;
        let signature = sc_crypto::sign(&SK, &signed_bytes(&body));
        let bytes = minicbor::to_vec(Signed { body, signature }).unwrap();

        directory.mailboxes[1].standing = Standing::Closing;
        assert_eq!(
            Directory::open(&bytes, &[sc_crypto::sign_public(&SK)]),
            Some(directory)
        );
    }

    #[test]
    fn another_key_or_a_changed_byte_is_refused() {
        let mut bytes = list(&[FIRST]).sign(&SK).unwrap();
        let other = sc_crypto::sign_public(&[9; SIGN_SK_LEN]);

        assert_eq!(Directory::open(&bytes, &[other]), None);
        assert_eq!(Directory::open(&bytes, &[]), None);

        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert_eq!(
            Directory::open(&bytes, &[sc_crypto::sign_public(&SK)]),
            None
        );
    }

    #[test]
    fn an_address_of_another_shape_is_not_signed() {
        assert_eq!(list(&["example.com"]).sign(&SK), Err(Error::Malformed));
        assert_eq!(
            list(&[&FIRST.to_uppercase()]).sign(&SK),
            Err(Error::Malformed)
        );
    }

    #[test]
    fn too_many_mailboxes_are_not_signed() {
        let many = vec![FIRST; DIRECTORY_MAX_ENTRIES + 1];

        assert_eq!(list(&many).sign(&SK), Err(Error::Malformed));
    }
}
