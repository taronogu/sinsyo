//! The KX0..KX11 exchange (spec 5.3) as a state machine without I/O: bytes
//! in, bytes out. The app carries the bytes over BLE.
//! KX0〜KX11 の交換。入出力を持たない状態機械で、バイト列の運搬はアプリが行う。

use sc_crypto::{KemSecret, Label, SHA256_LEN, SHA512_LEN, Secret};
use sc_proto::ContactPayload;
use zeroize::{Zeroize, Zeroizing};

use crate::Error;
use crate::cpace::{ISK_LEN, Inputs, SHARE_LEN, Share, Transcript};
use crate::passcode::Passcode;

/// Session id size (KX0). sid の長さ。
pub const SID_LEN: usize = 16;
/// Size of the secret a QR code carries in place of the passcode (spec 14.2).
/// パスコードの代わりに QR が運ぶ秘密の長さ（仕様 14.2）。
pub const QR_SECRET_LEN: usize = 32;
/// Size of Ra and Rb. Ra と Rb の長さ。
pub(crate) const NONCE_LEN: usize = 32;
/// Emoji shown to the users. 利用者に見せる絵記号の数。
pub const SAS_SYMBOLS: usize = 4;
const SAS_BITS: u32 = 6;
const SAS_MASK: u32 = 0x3f;

const CI_PREFIX: &[u8] = b"SC1-KX";
const AD_A: &[u8] = b"A";
const AD_B: &[u8] = b"B";

/// Which side this device plays. この端末の役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// Shows the passcode and sends KX0. パスコードを表示し、KX0 を送る。
    A,
    /// Types the passcode. パスコードを入力する。
    B,
}

/// Message numbers; the first byte of every message. 各メッセージの先頭 1 バイト。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Step {
    Sid = 0,
    ShareB = 1,
    ShareA = 2,
    ConfirmA = 3,
    ConfirmB = 4,
    KemKey = 5,
    KemCt = 6,
    PayloadA = 7,
    PayloadB = 8,
    Commit = 9,
    NonceB = 10,
    NonceA = 11,
    /// Nothing more is accepted. これ以上は受け付けない。
    Closed = 255,
}

/// What a finished exchange yields. 交換が完了したときに得られるもの。
pub struct Outcome {
    /// Contact root secret. 連絡先の根の秘密。
    pub crs: Secret,
    /// The peer's contact data. 相手の連絡先データ。
    pub peer: ContactPayload,
    /// Indices into the 64-emoji table; both screens must show the same four.
    /// 64 種の絵記号の表の番号。双方の画面で同じ 4 つになる。
    pub sas: [u8; SAS_SYMBOLS],
}

/// What to do after feeding one received message. 受信を 1 つ処理した後にすること。
#[derive(Default)]
pub struct Reply {
    /// Messages to send, in order. 送るメッセージ。この順に送る。
    pub send: Vec<Vec<u8>>,
    /// Present once the exchange is complete. 交換が完了したときだけ入る。
    pub outcome: Option<Outcome>,
}

/// What both sides must know before the exchange: CPace's PRS.
/// 交換の前に双方が知っている秘密。CPace の PRS。
enum Prs {
    /// Six digits read off the other screen (spec 5.1). 相手の画面で読んだ 6 桁。
    Digits(Passcode),
    /// Random bytes read from a QR code (spec 14.2). QR で読んだ乱数。
    Scanned(Zeroizing<[u8; QR_SECRET_LEN]>),
}

impl Prs {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Digits(passcode) => passcode.bytes(),
            Self::Scanned(secret) => secret.as_ref(),
        }
    }
}

/// One run of the exchange. Dropping it wipes every temporary secret.
/// 交換 1 回分。破棄すると一時の秘密を全て消す。
pub struct Exchange {
    role: Role,
    expect: Step,
    prs: Prs,
    /// The sid B already knows from the QR code; KX0 must repeat it.
    /// B が QR で知っている sid。KX0 は同じ値でなければならない。
    known_sid: Option<[u8; SID_LEN]>,
    mine: ContactPayload,
    transcript: Vec<u8>,
    sid: [u8; SID_LEN],
    share: Option<Share>,
    ya: [u8; SHARE_LEN],
    yb: [u8; SHARE_LEN],
    k1: Zeroizing<[u8; ISK_LEN]>,
    kem: Option<KemSecret>,
    crs: Option<Secret>,
    peer: Option<ContactPayload>,
    commit: [u8; SHA256_LEN],
    ra: Zeroizing<[u8; NONCE_LEN]>,
}

impl Exchange {
    /// Starts as A and returns KX0 to send. A として始め、送る KX0 を返す。
    pub fn start_a(passcode: Passcode, mine: ContactPayload) -> Result<(Self, Vec<u8>), Error> {
        let mut sid = [0u8; SID_LEN];
        sc_crypto::fill(&mut sid).map_err(|_| Error::Random)?;
        let exchange = Self::new(Role::A, Step::ShareB, Prs::Digits(passcode), mine);

        Ok(exchange.send_sid(sid))
    }

    /// Starts as B and waits for KX0. B として始め、KX0 を待つ。
    pub fn start_b(passcode: Passcode, mine: ContactPayload) -> Self {
        Self::new(Role::B, Step::Sid, Prs::Digits(passcode), mine)
    }

    /// Starts as A with the secret and sid it shows in a QR code (spec
    /// 14.2 a) and returns KX0.
    /// QR に出した秘密と sid で、A として始め、KX0 を返す（仕様 14.2 a）。
    pub fn start_a_scanned(
        secret: [u8; QR_SECRET_LEN],
        sid: [u8; SID_LEN],
        mine: ContactPayload,
    ) -> (Self, Vec<u8>) {
        let prs = Prs::Scanned(Zeroizing::new(secret));
        let exchange = Self::new(Role::A, Step::ShareB, prs, mine);

        exchange.send_sid(sid)
    }

    /// Starts as B with the secret and sid read from A's QR code.
    /// A の QR で読んだ秘密と sid で、B として始める。
    pub fn start_b_scanned(
        secret: [u8; QR_SECRET_LEN],
        sid: [u8; SID_LEN],
        mine: ContactPayload,
    ) -> Self {
        let prs = Prs::Scanned(Zeroizing::new(secret));
        let mut exchange = Self::new(Role::B, Step::Sid, prs, mine);
        exchange.known_sid = Some(sid);

        exchange
    }

    fn send_sid(mut self, sid: [u8; SID_LEN]) -> (Self, Vec<u8>) {
        self.sid = sid;
        let kx0 = self.emit(Step::Sid, &sid);

        (self, kx0)
    }

    /// Feeds one received message. After any error the exchange is closed and
    /// its secrets are wiped (spec 5.6).
    /// 受信したメッセージを 1 つ渡す。エラーの後は交換を閉じ、秘密を消す（仕様 5.6）。
    pub fn receive(&mut self, message: &[u8]) -> Result<Reply, Error> {
        let result = self.dispatch(message);
        if result.is_err() {
            self.close();
        }

        result
    }

    fn new(role: Role, expect: Step, prs: Prs, mine: ContactPayload) -> Self {
        Self {
            role,
            expect,
            prs,
            known_sid: None,
            mine,
            transcript: Vec::new(),
            sid: [0; SID_LEN],
            share: None,
            ya: [0; SHARE_LEN],
            yb: [0; SHARE_LEN],
            k1: Zeroizing::new([0; ISK_LEN]),
            kem: None,
            crs: None,
            peer: None,
            commit: [0; SHA256_LEN],
            ra: Zeroizing::new([0; NONCE_LEN]),
        }
    }

    fn dispatch(&mut self, message: &[u8]) -> Result<Reply, Error> {
        let (&step, body) = message.split_first().ok_or(Error::Unexpected)?;
        if self.expect == Step::Closed || step != self.expect as u8 {
            return Err(Error::Unexpected);
        }

        // MACs cover the transcript before the message that carries them.
        // MAC は、それを運ぶメッセージより前の記録を対象にする。
        let before = self.th();
        self.record(message);

        match self.expect {
            Step::Sid => self.on_sid(body),
            Step::ShareB => self.on_share_b(body),
            Step::ShareA => self.on_share_a(body),
            Step::ConfirmA => self.on_confirm_a(body, &before),
            Step::ConfirmB => self.on_confirm_b(body, &before),
            Step::KemKey => self.on_kem_key(body),
            Step::KemCt => self.on_kem_ct(body),
            Step::PayloadA => self.on_payload_a(body),
            Step::PayloadB => self.on_payload_b(body),
            Step::Commit => self.on_commit(body),
            Step::NonceB => self.on_nonce_b(body),
            Step::NonceA => self.on_nonce_a(body),
            Step::Closed => Err(Error::Unexpected),
        }
    }

    // ---- B: KX0 -> KX1 ----
    fn on_sid(&mut self, body: &[u8]) -> Result<Reply, Error> {
        self.sid = body.try_into().map_err(|_| Error::Unexpected)?;
        if self.known_sid.is_some_and(|known| known != self.sid) {
            return Err(Error::Unexpected);
        }
        let share = self.new_share()?;
        self.yb = share.public;
        self.share = Some(share);
        self.expect = Step::ShareA;

        let yb = self.yb;
        Ok(sending(vec![self.emit(Step::ShareB, &yb)]))
    }

    // ---- A: KX1 -> KX2, KX3 ----
    fn on_share_b(&mut self, body: &[u8]) -> Result<Reply, Error> {
        self.yb = body.try_into().map_err(|_| Error::Unexpected)?;
        let share = self.new_share()?;
        self.ya = share.public;
        self.k1 = Zeroizing::new(share.finish(&self.yb, &self.sid, &self.cpace_transcript())?);
        self.expect = Step::ConfirmB;

        let ya = self.ya;
        let kx2 = self.emit(Step::ShareA, &ya);
        let mac = self.confirm_mac(AD_A, &self.th());
        Ok(sending(vec![kx2, self.emit(Step::ConfirmA, &mac)]))
    }

    // ---- B: KX2 ----
    fn on_share_a(&mut self, body: &[u8]) -> Result<Reply, Error> {
        self.ya = body.try_into().map_err(|_| Error::Unexpected)?;
        let share = self.share.take().ok_or(Error::Unexpected)?;
        self.k1 = Zeroizing::new(share.finish(&self.ya, &self.sid, &self.cpace_transcript())?);
        self.expect = Step::ConfirmA;

        Ok(Reply::default())
    }

    // ---- B: KX3 -> KX4. A wrong passcode fails here. ----
    fn on_confirm_a(&mut self, body: &[u8], before: &[u8; SHA512_LEN]) -> Result<Reply, Error> {
        self.check_confirm(AD_A, before, body)?;
        self.expect = Step::KemKey;

        let mac = self.confirm_mac(AD_B, &self.th());
        Ok(sending(vec![self.emit(Step::ConfirmB, &mac)]))
    }

    // ---- A: KX4 -> KX5 ----
    fn on_confirm_b(&mut self, body: &[u8], before: &[u8; SHA512_LEN]) -> Result<Reply, Error> {
        self.check_confirm(AD_B, before, body)?;
        let (secret, ek) = sc_crypto::kem_keypair().map_err(|_| Error::Random)?;
        self.kem = Some(secret);
        self.expect = Step::KemCt;

        let sealed = self.seal(&self.k1_key(Label::KxKemA), Step::KemKey, &ek)?;
        Ok(sending(vec![self.emit(Step::KemKey, &sealed)]))
    }

    // ---- B: KX5 -> KX6 ----
    fn on_kem_key(&mut self, body: &[u8]) -> Result<Reply, Error> {
        let ek = self.open(&self.k1_key(Label::KxKemA), Step::KemKey, body)?;
        let (ct, k2) = sc_crypto::kem_encap(&ek).map_err(|_| Error::Kem)?;
        let sealed = self.seal(&self.k1_key(Label::KxKemB), Step::KemCt, &ct)?;
        let kx6 = self.emit(Step::KemCt, &sealed);

        // CRS covers everything up to and including KX6.
        // CRS は KX6 までの全てを対象にする。
        self.crs = Some(self.root(&k2));
        self.expect = Step::PayloadA;
        Ok(sending(vec![kx6]))
    }

    // ---- A: KX6 -> KX7 ----
    fn on_kem_ct(&mut self, body: &[u8]) -> Result<Reply, Error> {
        let ct = self.open(&self.k1_key(Label::KxKemB), Step::KemCt, body)?;
        let secret = self.kem.take().ok_or(Error::Unexpected)?;
        let k2 = sc_crypto::kem_decap(&secret, &ct).map_err(|_| Error::Kem)?;
        self.crs = Some(self.root(&k2));
        self.expect = Step::PayloadB;

        let sealed = self.seal(
            &self.crs_key(Label::KxPayloadA)?,
            Step::PayloadA,
            &self.mine.to_bytes(),
        )?;
        Ok(sending(vec![self.emit(Step::PayloadA, &sealed)]))
    }

    // ---- B: KX7 -> KX8 ----
    fn on_payload_a(&mut self, body: &[u8]) -> Result<Reply, Error> {
        let plain = self.open(&self.crs_key(Label::KxPayloadA)?, Step::PayloadA, body)?;
        self.peer = Some(ContactPayload::from_bytes(&plain).map_err(Error::Payload)?);
        self.expect = Step::Commit;

        let sealed = self.seal(
            &self.crs_key(Label::KxPayloadB)?,
            Step::PayloadB,
            &self.mine.to_bytes(),
        )?;
        Ok(sending(vec![self.emit(Step::PayloadB, &sealed)]))
    }

    // ---- A: KX8 -> KX9. Ra is chosen only now (spec 5.3). ----
    fn on_payload_b(&mut self, body: &[u8]) -> Result<Reply, Error> {
        let plain = self.open(&self.crs_key(Label::KxPayloadB)?, Step::PayloadB, body)?;
        self.peer = Some(ContactPayload::from_bytes(&plain).map_err(Error::Payload)?);
        sc_crypto::fill(self.ra.as_mut()).map_err(|_| Error::Random)?;
        self.expect = Step::NonceB;

        let commit = sc_crypto::sha256(&[self.ra.as_ref()]);
        Ok(sending(vec![self.emit(Step::Commit, &commit)]))
    }

    // ---- B: KX9 -> KX10. Rb is chosen only after the commit arrives. ----
    fn on_commit(&mut self, body: &[u8]) -> Result<Reply, Error> {
        self.commit = body.try_into().map_err(|_| Error::Unexpected)?;
        // B keeps Rb in the `ra` slot until Ra arrives.
        // B は Ra が届くまで、Rb を `ra` の場所に置く。
        sc_crypto::fill(self.ra.as_mut()).map_err(|_| Error::Random)?;
        self.expect = Step::NonceA;

        let rb = *self.ra;
        Ok(sending(vec![self.emit(Step::NonceB, &rb)]))
    }

    // ---- A: KX10 -> KX11, done ----
    fn on_nonce_b(&mut self, body: &[u8]) -> Result<Reply, Error> {
        let rb: [u8; NONCE_LEN] = body.try_into().map_err(|_| Error::Unexpected)?;
        let ra = *self.ra;
        let kx11 = self.emit(Step::NonceA, &ra);

        let outcome = self.finish(&ra, &rb)?;
        Ok(Reply {
            send: vec![kx11],
            outcome: Some(outcome),
        })
    }

    // ---- B: KX11, done ----
    fn on_nonce_a(&mut self, body: &[u8]) -> Result<Reply, Error> {
        let ra: [u8; NONCE_LEN] = body.try_into().map_err(|_| Error::Unexpected)?;
        if sc_crypto::sha256(&[&ra]) != self.commit {
            return Err(Error::Commit);
        }

        let rb = *self.ra;
        let outcome = self.finish(&ra, &rb)?;
        Ok(Reply {
            send: Vec::new(),
            outcome: Some(outcome),
        })
    }

    fn finish(&mut self, ra: &[u8; NONCE_LEN], rb: &[u8; NONCE_LEN]) -> Result<Outcome, Error> {
        let crs = self.crs.take().ok_or(Error::Unexpected)?;
        let peer = self.peer.take().ok_or(Error::Unexpected)?;
        let sas = sas_symbols(&crs, ra, rb);
        self.close();

        Ok(Outcome { crs, peer, sas })
    }

    fn new_share(&self) -> Result<Share, Error> {
        let mut ci = CI_PREFIX.to_vec();
        ci.push(sc_proto::VERSION);

        Share::new(&Inputs {
            prs: self.prs.bytes(),
            ci: &ci,
            sid: &self.sid,
        })
    }

    fn cpace_transcript(&self) -> Transcript<'_> {
        Transcript {
            ya: &self.ya,
            ada: AD_A,
            yb: &self.yb,
            adb: AD_B,
        }
    }

    /// `MAC_X = HMAC(HKDF(K1, "SC1 kx confirm"), X || TH)`.
    fn confirm_mac(&self, who: &[u8], th: &[u8; SHA512_LEN]) -> [u8; SHA256_LEN] {
        sc_crypto::mac(&self.k1_key(Label::KxConfirm), &[who, th])
    }

    fn check_confirm(&self, who: &[u8], th: &[u8; SHA512_LEN], tag: &[u8]) -> Result<(), Error> {
        if !sc_crypto::mac_matches(&self.k1_key(Label::KxConfirm), &[who, th], tag) {
            return Err(Error::Confirm);
        }

        Ok(())
    }

    fn k1_key(&self, label: Label) -> Secret {
        sc_crypto::derive(self.k1.as_ref(), label, &[])
    }

    fn crs_key(&self, label: Label) -> Result<Secret, Error> {
        let crs = self.crs.as_ref().ok_or(Error::Unexpected)?;

        Ok(sc_crypto::derive(crs.bytes(), label, &[]))
    }

    /// `CRS = HKDF(TH, K1 || K2, "SC1 contact root")`: depends on both the
    /// passcode exchange and ML-KEM.
    /// CRS は、パスコードの交換と ML-KEM の両方に依存する。
    fn root(&self, k2: &Secret) -> Secret {
        let mut ikm = Zeroizing::new(Vec::with_capacity(ISK_LEN + k2.bytes().len()));
        ikm.extend_from_slice(self.k1.as_ref());
        ikm.extend_from_slice(k2.bytes());

        sc_crypto::derive_salted(&self.th(), &ikm, Label::ContactRoot, &[])
    }

    // The step number is bound as associated data, so a sealed body cannot be
    // moved to another step.
    // 手順の番号を付加データにし、暗号文を別の手順に流用できないようにする。
    fn seal(&self, key: &Secret, step: Step, plain: &[u8]) -> Result<Vec<u8>, Error> {
        sc_crypto::seal(key, &[step as u8], plain).map_err(|_| Error::Random)
    }

    fn open(&self, key: &Secret, step: Step, sealed: &[u8]) -> Result<Vec<u8>, Error> {
        sc_crypto::open(key, &[step as u8], sealed).map_err(|_| Error::Auth)
    }

    /// Builds an outgoing message and adds it to the transcript.
    /// 送るメッセージを作り、記録に加える。
    fn emit(&mut self, step: Step, body: &[u8]) -> Vec<u8> {
        let mut message = Vec::with_capacity(1 + body.len());
        message.push(step as u8);
        message.extend_from_slice(body);
        self.record(&message);

        message
    }

    // Length-prefixed, so message boundaries cannot be shifted.
    // 長さを前置し、メッセージの境界をずらせないようにする。
    fn record(&mut self, message: &[u8]) {
        self.transcript
            .extend_from_slice(&(message.len() as u32).to_be_bytes());
        self.transcript.extend_from_slice(message);
    }

    fn th(&self) -> [u8; SHA512_LEN] {
        sc_crypto::sha512(&[&self.transcript])
    }

    fn close(&mut self) {
        self.expect = Step::Closed;
        self.share = None;
        self.kem = None;
        self.crs = None;
        forget_deposit_keys(&mut self.mine);
        if let Some(mut peer) = self.peer.take() {
            forget_deposit_keys(&mut peer);
        }
        self.k1.zeroize();
        self.ra.zeroize();
        self.sid.zeroize();
        self.transcript.zeroize();
    }

    /// Which side this is. どちらの役割か。
    pub fn role(&self) -> Role {
        self.role
    }
}

fn sending(send: Vec<Vec<u8>>) -> Reply {
    Reply {
        send,
        outcome: None,
    }
}

// An exchange given up (time-out, disconnect, cancel) is dropped without
// reaching its end (spec 5.6).
// あきらめた交換（時間切れ、切断、取り消し）は、最後まで進まずに破棄される（仕様 5.6）。
impl Drop for Exchange {
    fn drop(&mut self) {
        self.close();
    }
}

/// Wipes the deposit keys a payload carries. 束が運ぶ預け入れ用の鍵を消す。
fn forget_deposit_keys(payload: &mut ContactPayload) {
    for mailbox in &mut payload.mailboxes {
        mailbox.auth_sk.zeroize();
    }
}

/// `SAS = HKDF(CRS, "SC1 sas" || Ra || Rb)`: first 24 bits as four 6-bit
/// indices (spec 5.5).
/// 先頭 24 ビットを 6 ビットずつ 4 つに分ける（仕様 5.5）。
pub fn sas_symbols(crs: &Secret, ra: &[u8; NONCE_LEN], rb: &[u8; NONCE_LEN]) -> [u8; SAS_SYMBOLS] {
    let key = sc_crypto::derive(crs.bytes(), Label::Sas, &[ra, rb]);
    let bytes = key.bytes();
    let bits = u32::from(bytes[0]) << 16 | u32::from(bytes[1]) << 8 | u32::from(bytes[2]);

    let mut symbols = [0u8; SAS_SYMBOLS];
    for (i, symbol) in symbols.iter_mut().enumerate() {
        let shift = SAS_BITS * (SAS_SYMBOLS - 1 - i) as u32;
        *symbol = ((bits >> shift) & SAS_MASK) as u8;
    }

    symbols
}

#[cfg(test)]
mod tests {
    use sc_proto::{Mailbox, MailboxKind};

    use super::*;

    /// Closing wipes what spec 5.6 lists, and the deposit keys in my bundle.
    /// 閉じると、仕様 5.6 が挙げるものと、自分の束の預け入れ用の鍵を消す。
    #[test]
    fn closing_wipes_the_temporary_secrets() {
        let mailbox = Mailbox {
            onion: "m.onion".into(),
            auth_sk: Some([5; 32]),
            kind: MailboxKind::Own,
        };
        let mine = ContactPayload::new("a.onion".into(), [1; 32], [2; 32], vec![mailbox], 0);
        let passcode = Passcode::parse("123456").unwrap();
        let (mut exchange, _kx0) = Exchange::start_a(passcode, mine).unwrap();
        assert_ne!(exchange.sid, [0; SID_LEN]);

        exchange.close();

        assert_eq!(exchange.sid, [0; SID_LEN]);
        assert!(exchange.transcript.is_empty());
        assert_eq!(exchange.mine.mailboxes[0].auth_sk, None);
    }
}
