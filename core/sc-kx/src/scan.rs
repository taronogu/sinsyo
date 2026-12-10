//! Exchange by QR codes alone, for when BLE cannot be used (spec 14.2 b).
//! QR だけで行う交換。BLE が使えないときのためのもの（仕様 14.2 b）。
//!
//! ```text
//!  A                                                   B
//!  │ QR1: ver, sid, pk_a, ek, commit(Ra) ─────────────▶│
//!  │◀──────────── QR2: pk_b, ct, Rb, sealed contact B  │
//!  │ QR3: Ra, sealed contact A ───────────────────────▶│
//!  │        both show the same four emoji              │
//! ```
//!
//! The codes carry public keys and ciphertexts only, so a photograph of
//! them gives no key. A swapped screen shows in the emoji.
//! QR に載るのは公開鍵と暗号文だけなので、撮影されても鍵は作れない。画面のすり替えは
//! 絵記号で分かる。

use sc_crypto::{
    DhSecret, KEM_CT_LEN, KEM_EK_LEN, KEY_LEN, KemSecret, Label, SHA256_LEN, SHA512_LEN, Secret,
};
use sc_proto::ContactPayload;
use zeroize::Zeroizing;

use crate::Error;
use crate::exchange::{NONCE_LEN, Outcome, SID_LEN, sas_symbols};

const QR1_LEN: usize = 1 + SID_LEN + KEY_LEN + KEM_EK_LEN + SHA256_LEN;
/// The part of QR2 before the sealed contact data. QR2 のうち、連絡先データより前の部分。
const QR2_HEAD_LEN: usize = KEY_LEN + KEM_CT_LEN + NONCE_LEN;
// Bound into the sealed contact data, so one cannot stand in for the other.
// 連絡先データの暗号文に結び付ける。片方をもう片方として使えないようにする。
const AD_CONTACT_A: u8 = 3;
const AD_CONTACT_B: u8 = 2;

/// A's side between QR1 and QR2. QR1 を出してから QR2 を読むまでの A。
pub struct ScanA {
    mine: ContactPayload,
    qr1: Vec<u8>,
    dh: DhSecret,
    kem: KemSecret,
    ra: Zeroizing<[u8; NONCE_LEN]>,
}

/// B's side between QR2 and QR3. QR2 を出してから QR3 を読むまでの B。
pub struct ScanB {
    crs: Secret,
    commit: [u8; SHA256_LEN],
    rb: [u8; NONCE_LEN],
}

impl ScanA {
    /// Starts as the side that shows the first code. Returns QR1.
    /// 最初の QR を見せる側として始める。QR1 を返す。
    pub fn start(mine: ContactPayload) -> Result<(Self, Vec<u8>), Error> {
        let mut sid = [0u8; SID_LEN];
        let mut ra = Zeroizing::new([0u8; NONCE_LEN]);
        sc_crypto::fill(&mut sid).map_err(|_| Error::Random)?;
        sc_crypto::fill(ra.as_mut()).map_err(|_| Error::Random)?;
        let dh = DhSecret::random().map_err(|_| Error::Random)?;
        let (kem, ek) = sc_crypto::kem_keypair().map_err(|_| Error::Random)?;

        let commit = sc_crypto::sha256(&[ra.as_ref()]);
        let qr1 = [&[sc_proto::VERSION][..], &sid, &dh.public(), &ek, &commit].concat();
        let exchange = Self {
            mine,
            qr1: qr1.clone(),
            dh,
            kem,
            ra,
        };

        Ok((exchange, qr1))
    }

    /// Takes QR2. Returns QR3 to show, and the result.
    /// QR2 を受け取る。見せる QR3 と、結果を返す。
    pub fn receive(self, qr2: &[u8]) -> Result<(Vec<u8>, Outcome), Error> {
        let (head, sealed) = qr2
            .split_at_checked(QR2_HEAD_LEN)
            .ok_or(Error::Unexpected)?;
        let (pk_b, rest) = head.split_at(KEY_LEN);
        let (ct, rb) = rest.split_at(KEM_CT_LEN);
        let pk_b: [u8; KEY_LEN] = pk_b.try_into().map_err(|_| Error::Unexpected)?;
        let rb: [u8; NONCE_LEN] = rb.try_into().map_err(|_| Error::Unexpected)?;

        let k1 = self.dh.agree(&pk_b).map_err(|_| Error::PeerShare)?;
        let k2 = sc_crypto::kem_decap(&self.kem, ct).map_err(|_| Error::Kem)?;
        let crs = root(&self.qr1, head, &k1, &k2);

        let plain = sc_crypto::open(
            &contact_key(&crs, Label::KxPayloadB),
            &[AD_CONTACT_B],
            sealed,
        )
        .map_err(|_| Error::Auth)?;
        let peer = ContactPayload::from_bytes(&plain).map_err(Error::Payload)?;

        let sealed = sc_crypto::seal(
            &contact_key(&crs, Label::KxPayloadA),
            &[AD_CONTACT_A],
            &self.mine.to_bytes(),
        )
        .map_err(|_| Error::Random)?;
        let qr3 = [self.ra.as_ref(), &sealed[..]].concat();
        let sas = sas_symbols(&crs, &self.ra, &rb);

        Ok((qr3, Outcome { crs, peer, sas }))
    }
}

impl ScanB {
    /// Takes QR1. Returns QR2 to show. Rb is chosen only now, after the
    /// commit was read.
    /// QR1 を受け取り、見せる QR2 を返す。Rb は、約束を読んだ後の今、決める。
    pub fn start(qr1: &[u8], mine: &ContactPayload) -> Result<(Self, Vec<u8>), Error> {
        if qr1.len() != QR1_LEN {
            return Err(Error::Unexpected);
        }
        if qr1[0] != sc_proto::VERSION {
            return Err(Error::Payload(version_error(qr1[0])));
        }
        let keys = &qr1[1 + SID_LEN..];
        let (pk_a, rest) = keys.split_at(KEY_LEN);
        let (ek, commit) = rest.split_at(KEM_EK_LEN);
        let pk_a: [u8; KEY_LEN] = pk_a.try_into().map_err(|_| Error::Unexpected)?;
        let commit: [u8; SHA256_LEN] = commit.try_into().map_err(|_| Error::Unexpected)?;

        let dh = DhSecret::random().map_err(|_| Error::Random)?;
        let k1 = dh.agree(&pk_a).map_err(|_| Error::PeerShare)?;
        let (ct, k2) = sc_crypto::kem_encap(ek).map_err(|_| Error::Kem)?;
        let mut rb = [0u8; NONCE_LEN];
        sc_crypto::fill(&mut rb).map_err(|_| Error::Random)?;

        let head = [&dh.public()[..], &ct, &rb].concat();
        let crs = root(qr1, &head, &k1, &k2);
        let sealed = sc_crypto::seal(
            &contact_key(&crs, Label::KxPayloadB),
            &[AD_CONTACT_B],
            &mine.to_bytes(),
        )
        .map_err(|_| Error::Random)?;
        let qr2 = [&head[..], &sealed].concat();

        Ok((Self { crs, commit, rb }, qr2))
    }

    /// Takes QR3. A revealed Ra that does not match the commit ends the
    /// exchange.
    /// QR3 を受け取る。公開された Ra が約束と一致しなければ、交換は終わる。
    pub fn receive(self, qr3: &[u8]) -> Result<Outcome, Error> {
        let (ra, sealed) = qr3
            .split_first_chunk::<NONCE_LEN>()
            .ok_or(Error::Unexpected)?;
        if sc_crypto::sha256(&[ra]) != self.commit {
            return Err(Error::Commit);
        }

        let plain = sc_crypto::open(
            &contact_key(&self.crs, Label::KxPayloadA),
            &[AD_CONTACT_A],
            sealed,
        )
        .map_err(|_| Error::Auth)?;
        let peer = ContactPayload::from_bytes(&plain).map_err(Error::Payload)?;
        let sas = sas_symbols(&self.crs, ra, &self.rb);

        Ok(Outcome {
            crs: self.crs,
            peer,
            sas,
        })
    }
}

fn version_error(version: u8) -> sc_proto::Error {
    if version > sc_proto::VERSION {
        return sc_proto::Error::Newer(u64::from(version));
    }

    sc_proto::Error::Malformed
}

/// `CRS = HKDF(TH, K1 || K2, "SC1 contact root")`, TH over QR1 and the head
/// of QR2, each with its length in front.
/// TH は、QR1 と QR2 の前半を、それぞれ長さを前置して連結したもののハッシュ。
fn root(qr1: &[u8], qr2_head: &[u8], k1: &Secret, k2: &Secret) -> Secret {
    let th: [u8; SHA512_LEN] = sc_crypto::sha512(&[
        &(qr1.len() as u32).to_be_bytes(),
        qr1,
        &(qr2_head.len() as u32).to_be_bytes(),
        qr2_head,
    ]);
    let ikm = Zeroizing::new([k1.bytes().as_slice(), k2.bytes()].concat());

    sc_crypto::derive_salted(&th, &ikm, Label::ContactRoot, &[])
}

fn contact_key(crs: &Secret, label: Label) -> Secret {
    sc_crypto::derive(crs.bytes(), label, &[])
}
