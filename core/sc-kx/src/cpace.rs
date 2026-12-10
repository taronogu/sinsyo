//! CPace over ristretto255 with SHA-512 (draft-irtf-cfrg-cpace-21, 7.2 and 8.3),
//! in the initiator-responder setting.
//! CPace（ristretto255、SHA-512）。開始側と応答側が決まっている形で使う。

use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::Identity;
use zeroize::Zeroize;

use crate::Error;

/// Encoded group element size. 符号化した群の要素の長さ。
pub(crate) const SHARE_LEN: usize = 32;
/// Intermediate session key size. 中間のセッション鍵の長さ。
pub(crate) const ISK_LEN: usize = 64;

const DSI: &[u8] = b"CPaceRistretto255";
const DSI_ISK: &[u8] = b"CPaceRistretto255_ISK";
// SHA-512 input block size (draft 6.2). SHA-512 の入力ブロック長。
const HASH_BLOCK_LEN: usize = 128;
// ristretto255 scalars keep 252 bits (draft 8.3). スカラーは 252 ビットに切る。
const TOP_BYTE_MASK: u8 = 0x0f;
const LEB128_MORE: u8 = 0x80;
const LEB128_BITS: u32 = 7;

/// Fixed inputs both sides must agree on. 双方で一致していなければならない入力。
pub(crate) struct Inputs<'a> {
    /// Password-related string. パスコード。
    pub prs: &'a [u8],
    /// Channel identifier. チャネルの識別子。
    pub ci: &'a [u8],
    /// Session id. セッション ID。
    pub sid: &'a [u8],
}

/// One side's secret scalar and the public share it sends.
/// 片側の秘密のスカラーと、相手に送る公開値。
pub(crate) struct Share {
    secret: Scalar,
    /// `Ya` or `Yb`. 相手に送る値。
    pub public: [u8; SHARE_LEN],
}

impl Drop for Share {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

/// The two shares and associated data, in A-then-B order whoever sent first.
/// 2 つの公開値と付加データ。送った順に関係なく A、B の順。
pub(crate) struct Transcript<'a> {
    pub ya: &'a [u8; SHARE_LEN],
    pub ada: &'a [u8],
    pub yb: &'a [u8; SHARE_LEN],
    pub adb: &'a [u8],
}

impl Share {
    /// Samples a scalar and computes the share. スカラーを選び、公開値を計算する。
    pub(crate) fn new(inputs: &Inputs<'_>) -> Result<Self, Error> {
        let mut seed = [0u8; SHARE_LEN];
        sc_crypto::fill(&mut seed).map_err(|_| Error::Random)?;
        let share = Self::from_seed(inputs, seed);
        seed.zeroize();

        Ok(share)
    }

    fn from_seed(inputs: &Inputs<'_>, mut seed: [u8; SHARE_LEN]) -> Self {
        // Below 2^252, so already reduced modulo the group order.
        // 2^252 未満なので、群の位数での剰余は不要。
        seed[SHARE_LEN - 1] &= TOP_BYTE_MASK;
        let secret = Scalar::from_bytes_mod_order(seed);
        seed.zeroize();

        let public = (secret * generator(inputs)).compress().to_bytes();
        Self { secret, public }
    }

    /// Derives the ISK from the peer's share. Aborts on an invalid share or
    /// the identity, as the draft requires.
    /// 相手の公開値から ISK を作る。不正な値と単位元では中断する。
    pub(crate) fn finish(
        &self,
        peer: &[u8; SHARE_LEN],
        sid: &[u8],
        transcript: &Transcript<'_>,
    ) -> Result<[u8; ISK_LEN], Error> {
        let point = CompressedRistretto(*peer)
            .decompress()
            .ok_or(Error::PeerShare)?;
        let shared = self.secret * point;
        if shared == RistrettoPoint::identity() {
            return Err(Error::PeerShare);
        }

        let mut k = shared.compress().to_bytes();
        let mut input = lv_cat(&[DSI_ISK, sid, &k]);
        input.extend(lv_cat(&[transcript.ya, transcript.ada]));
        input.extend(lv_cat(&[transcript.yb, transcript.adb]));
        let isk = sc_crypto::sha512(&[&input]);

        k.zeroize();
        input.zeroize();
        Ok(isk)
    }
}

/// `calculate_generator` (draft 8.3): hash the inputs to a group element.
fn generator(inputs: &Inputs<'_>) -> RistrettoPoint {
    let mut hash = sc_crypto::sha512(&[&generator_string(inputs)]);
    let point = RistrettoPoint::from_uniform_bytes(&hash);
    hash.zeroize();

    point
}

/// Zero padding fills the first hash block, so hashing time does not depend
/// on the passcode length (draft 8.1).
/// 最初のハッシュブロックをゼロで埋め、計算時間がパスコードの長さに依存しないようにする。
fn generator_string(inputs: &Inputs<'_>) -> Vec<u8> {
    let used = 1 + prepend_len(inputs.prs).len() + prepend_len(DSI).len();
    let zpad = vec![0u8; HASH_BLOCK_LEN.saturating_sub(used)];

    lv_cat(&[DSI, inputs.prs, &zpad, inputs.ci, inputs.sid])
}

/// Length (LEB128) followed by the data (draft A.1.1).
fn prepend_len(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 2);
    let mut len = data.len();
    loop {
        let low = (len & usize::from(!LEB128_MORE)) as u8;
        len >>= LEB128_BITS;
        if len == 0 {
            out.push(low);
            break;
        }

        out.push(low | LEB128_MORE);
    }

    out.extend_from_slice(data);
    out
}

fn lv_cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.iter().flat_map(|part| prepend_len(part)).collect()
}

#[cfg(test)]
mod tests {
    //! Vectors from draft-irtf-cfrg-cpace-21, appendix A and B.3.
    use super::*;

    const SID: &str = "7e4b4791d6a8ef019b936c79fb7f2c57";
    const CI: &[u8] = b"\x0bA_initiator\x0bB_responder";
    const YA_SEED: &str = "da3d23700a9e5699258aef94dc060dfda5ebb61f02a5ea77fad53f4ff0976d08";
    const YB_SEED: &str = "d2316b454718c35362d83d69df6320f38578ed5984651435e2949762d900b80d";
    const YA: &str = "d6bac480f2c386c394efc7c47adb9925dcd2630b64f240c50f8d0eec482b9157";
    const YB: &str = "3ea7e0b19560d7c0b0f5734f63b955286dfa8232b5ebe63324e2d9e7433f7258";
    const ISK: &str = "b69effbf61b51d56401c0f65601abe428de8206feaaf0e32198896dcae7b35cd\
                       2b38950a39dfd5d4a79164614c2984f7daa460b588c1e80c3fa2068af7900447";

    fn arr(hex_str: &str) -> [u8; 32] {
        hex::decode(hex_str).unwrap().try_into().unwrap()
    }

    fn shares() -> (Vec<u8>, Share, Share) {
        let sid = hex::decode(SID).unwrap();
        let inputs = Inputs {
            prs: b"Password",
            ci: CI,
            sid: &sid,
        };
        let a = Share::from_seed(&inputs, arr(YA_SEED));
        let b = Share::from_seed(&inputs, arr(YB_SEED));

        (sid, a, b)
    }

    #[test]
    fn lv_cat_matches_draft() {
        let got = lv_cat(&[b"1234", b"5", b"", b"678"]);
        assert_eq!(hex::encode(got), "043132333401350003363738");
    }

    #[test]
    fn prepend_len_uses_two_bytes_from_128() {
        assert_eq!(prepend_len(&[7u8; 127])[..1], [127]);
        assert_eq!(prepend_len(&[7u8; 128])[..2], [0x80, 0x01]);
        assert_eq!(prepend_len(&[7u8; 300])[..2], [0xac, 0x02]);
    }

    #[test]
    fn generator_matches_draft() {
        let sid = hex::decode(SID).unwrap();
        let inputs = Inputs {
            prs: b"Password",
            ci: CI,
            sid: &sid,
        };

        assert_eq!(generator_string(&inputs).len(), 170);
        assert_eq!(
            hex::encode(generator(&inputs).compress().to_bytes()),
            "222b6b195fe84b1652badb6f6a3ae3d24341e7306967f0b8115b40d5698c7e56"
        );
    }

    #[test]
    fn shares_match_draft() {
        let (_, a, b) = shares();

        assert_eq!(hex::encode(a.public), YA);
        assert_eq!(hex::encode(b.public), YB);
    }

    #[test]
    fn isk_matches_draft_on_both_sides() {
        let (sid, a, b) = shares();
        let transcript = Transcript {
            ya: &a.public,
            ada: b"ADa",
            yb: &b.public,
            adb: b"ADb",
        };

        assert_eq!(
            hex::encode(a.finish(&b.public, &sid, &transcript).unwrap()),
            ISK
        );
        assert_eq!(
            hex::encode(b.finish(&a.public, &sid, &transcript).unwrap()),
            ISK
        );
    }

    /// Draft B.3.11: an encoding that is not a group element, and the identity.
    #[test]
    fn invalid_shares_abort() {
        let (sid, a, b) = shares();
        let transcript = Transcript {
            ya: &a.public,
            ada: b"",
            yb: &b.public,
            adb: b"",
        };
        let not_a_point = arr("2b3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c");

        assert_eq!(
            a.finish(&not_a_point, &sid, &transcript),
            Err(Error::PeerShare)
        );
        assert_eq!(
            a.finish(&[0u8; 32], &sid, &transcript),
            Err(Error::PeerShare)
        );
    }

    #[test]
    fn different_passcodes_give_different_keys() {
        let sid = [1u8; 16];
        let a = Share::new(&Inputs {
            prs: b"123456",
            ci: b"ci",
            sid: &sid,
        })
        .unwrap();
        let b = Share::new(&Inputs {
            prs: b"123457",
            ci: b"ci",
            sid: &sid,
        })
        .unwrap();
        let transcript = Transcript {
            ya: &a.public,
            ada: b"A",
            yb: &b.public,
            adb: b"B",
        };

        assert_ne!(
            a.finish(&b.public, &sid, &transcript),
            b.finish(&a.public, &sid, &transcript)
        );
    }
}
