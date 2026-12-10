//! Ways to register a contact: digits over BLE, a QR code and BLE, QR codes
//! alone, an invitation over Tor (spec 5, 14.2, 14.3).
//! 連絡先の登録の方法。番号と BLE、QR と BLE、QR のみ、Tor の上の招待。

use sc_kx::{Exchange, Outcome, Passcode, SAS_SYMBOLS, ScanA, ScanB};
use sc_proto::{Body, INVITE_ID_LEN, Invite, QrHello, QrKind, qr_split};
use sc_ratchet::Ratchet;
use sc_tor::{AuthKey, OnionKey};

use super::{
    Core, FreshKeys, INTROS_SETTING, INVITES_SETTING, KxProgress, control, queue, random_id,
};
use crate::Error;
use crate::records::{ContactId, ContactRecord, IntroPart, InviteRecord, SasPrep, Side, Verify};

/// An invitation is void 48 hours after it was made (spec 14.3, provisional).
/// 招待は、作ってから 48 時間で無効になる（暫定）。
pub const INVITE_TTL_SECS: u64 = 48 * 3600;
/// An introduction nobody answered is dropped after 7 days (spec 14.4).
/// 答えのない紹介は、7 日で捨てる。
pub const INTRO_TTL_SECS: u64 = 7 * 86_400;
/// The digits of an exchange are good for 60 seconds (spec 5.1).
/// 交換の番号は、60 秒だけ有効（仕様 5.1）。
pub const PASSCODE_TTL_SECS: u64 = 60;
/// A QR code that leads on to BLE is good for 60 seconds (spec 14.2 a).
/// 続きを BLE で行う QR は、60 秒だけ有効（仕様 14.2 a）。
pub const QR_HELLO_TTL_SECS: u64 = 60;
const UUID_LEN: usize = 16;

/// The exchange in progress, by the way its messages travel.
/// 進行中の交換。メッセージの運び方ごとの形。
enum Method {
    /// KX0 to KX11, over BLE or over Tor. KX0〜KX11。BLE または Tor で運ぶ。
    Steps(Box<Exchange>),
    /// QR only: I showed the first code. QR のみ。最初の QR を見せた。
    ShownFirst(Box<ScanA>),
    /// QR only: I showed the second code. QR のみ。2 枚目の QR を見せた。
    ShownSecond(Box<ScanB>),
    /// Nothing more to exchange. もう交わすものはない。
    Done,
}

pub(super) struct PendingKx {
    method: Method,
    side: Side,
    keys: FreshKeys,
    outcome: Option<Outcome>,
    verify: Verify,
    /// The peer's first message counts up to this trusted time; `None` once
    /// it came, or when the way has no such limit.
    /// 相手の最初のメッセージを受け付ける、信頼できる時刻の期限。届いた後と、期限のない方法
    /// では `None`。
    begin_by: Option<u64>,
}

/// What the app does after a QR code was read. QR を読んだ後に、アプリがすること。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ScanStep {
    /// QR codes to show in turn; empty when there is nothing to show.
    /// 順に見せる QR。見せるものがなければ空。
    pub show: Vec<String>,
    /// Emoji to compare, once the exchange is complete. 完了したら、照合する絵記号。
    pub sas: Option<[u8; SAS_SYMBOLS]>,
    /// The BLE service to connect to, when the code says the exchange goes
    /// on over BLE.
    /// 続きを BLE で行う QR だったときの、接続する BLE のサービス。
    pub svc: Option<[u8; UUID_LEN]>,
}

/// What the side that shows a QR code needs to go on over BLE.
/// QR を見せる側が、続きを BLE で行うために要るもの。
#[derive(Debug, PartialEq, Eq)]
pub struct ShownQr {
    /// The code to show. 見せる QR。
    pub codes: Vec<String>,
    /// The BLE service to advertise. 発信する BLE のサービス。
    pub svc: [u8; UUID_LEN],
    /// The first message to send once the peer connects. 相手が接続したら最初に送るメッセージ。
    pub kx0: Vec<u8>,
}

/// An invitation as the app shows it. アプリが表示する招待。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteInfo {
    /// Names the invitation. 招待の番号。
    pub id: [u8; INVITE_ID_LEN],
    /// The text to hand over; also the content of its QR code.
    /// 相手に渡す文字列。QR の中身も同じ。
    pub text: String,
    /// The six digits to pass on another way. 別の経路で伝える 6 桁。
    pub digits: String,
    /// Trusted time after which it is void. これを過ぎたら無効になる、信頼できる時刻。
    pub expires: u64,
}

impl Core {
    // ---- digits or a QR code, then BLE ----

    /// Starts as the side that shows the passcode. Returns the digits and KX0.
    /// パスコードを表示する側として始める。数字と KX0 を返す。
    pub fn kx_start_a(&mut self, now: u64) -> Result<(String, Vec<u8>), Error> {
        let passcode = Passcode::random()?;
        let digits = passcode.digits().to_owned();
        let keys = self.fresh_keys()?;
        let (exchange, kx0) = Exchange::start_a(passcode, keys.payload(&self.mailboxes))?;
        self.begin(
            Method::Steps(Box::new(exchange)),
            Side::A,
            keys,
            Verify::InPerson,
        );
        // Digits read off the screen are of no use later.
        // 画面の番号を見られても、後からは使えない。
        if let Some(pending) = self.kx.as_mut() {
            pending.begin_by = Some(now + PASSCODE_TTL_SECS);
        }

        Ok((digits, kx0))
    }

    /// Starts as the side that types the passcode. パスコードを入力する側として始める。
    pub fn kx_start_b(&mut self, digits: &str) -> Result<(), Error> {
        self.start_typing(digits, Verify::InPerson)
    }

    fn start_typing(&mut self, digits: &str, verify: Verify) -> Result<(), Error> {
        let passcode = Passcode::parse(digits).ok_or(Error::Invalid)?;
        let keys = self.fresh_keys()?;
        let exchange = Exchange::start_b(passcode, keys.payload(&self.mailboxes));
        self.begin(Method::Steps(Box::new(exchange)), Side::B, keys, verify);

        Ok(())
    }

    /// Starts as the side that shows a QR code instead of digits (spec
    /// 14.2 a).
    /// 番号の代わりに QR を見せる側として始める（仕様 14.2 a）。
    pub fn kx_show_qr(&mut self, now: u64) -> Result<ShownQr, Error> {
        let hello = QrHello::random().map_err(|_| Error::Random)?;
        let keys = self.fresh_keys()?;
        let mine = keys.payload(&self.mailboxes);
        let (exchange, kx0) = Exchange::start_a_scanned(hello.secret, hello.sid, mine);
        self.begin(
            Method::Steps(Box::new(exchange)),
            Side::A,
            keys,
            Verify::InPerson,
        );
        // A code photographed off the screen is of no use later.
        // 画面を撮影されても、後からは使えない。
        if let Some(pending) = self.kx.as_mut() {
            pending.begin_by = Some(now + QR_HELLO_TTL_SECS);
        }

        Ok(ShownQr {
            codes: qr_split(QrKind::Hello, &hello.to_bytes()),
            svc: hello.svc,
            kx0,
        })
    }

    /// Feeds one message from the peer. Any error ends the exchange (spec 5.6).
    /// 相手からのメッセージを 1 つ渡す。エラーが出たら交換は終わる。
    pub fn kx_receive(&mut self, message: &[u8], now: u64) -> Result<KxProgress, Error> {
        let pending = self.kx.as_mut().ok_or(Error::NotFound)?;
        if pending.begin_by.take().is_some_and(|limit| now >= limit) {
            self.kx_cancel();
            return Err(Error::Expired);
        }
        let Method::Steps(exchange) = &mut pending.method else {
            return Err(Error::NotFound);
        };
        let reply = match exchange.receive(message) {
            Ok(reply) => reply,
            Err(error) => {
                self.kx_cancel();
                return Err(error.into());
            }
        };

        let sas = reply.outcome.as_ref().map(|outcome| outcome.sas);
        if reply.outcome.is_some() {
            pending.outcome = reply.outcome;
            pending.method = Method::Done;
        }

        Ok(KxProgress {
            send: reply.send,
            sas,
        })
    }

    // ---- QR codes alone ----

    /// Starts the exchange by QR codes alone as the side that shows the
    /// first code (spec 14.2 b).
    /// QR だけの交換を、最初の QR を見せる側として始める（仕様 14.2 b）。
    pub fn scan_show(&mut self) -> Result<Vec<String>, Error> {
        let keys = self.fresh_keys()?;
        let (scan, qr1) = ScanA::start(keys.payload(&self.mailboxes))?;
        self.begin(
            Method::ShownFirst(Box::new(scan)),
            Side::A,
            keys,
            Verify::InPerson,
        );

        Ok(qr_split(QrKind::Scan1, &qr1))
    }

    /// Takes a QR payload the camera read whole, whatever its kind.
    /// カメラが読み終えた QR の中身を、種類を問わず受け取る。
    pub fn scan_read(&mut self, kind: QrKind, payload: &[u8]) -> Result<ScanStep, Error> {
        let step = match kind {
            QrKind::Hello => self.read_hello(payload),
            QrKind::Scan1 => self.read_first(payload),
            QrKind::Scan2 => self.read_second(payload),
            QrKind::Scan3 => self.read_third(payload),
        };
        if step.is_err() {
            self.kx_cancel();
        }

        step
    }

    fn read_hello(&mut self, payload: &[u8]) -> Result<ScanStep, Error> {
        let hello = QrHello::from_bytes(payload).map_err(unreadable)?;
        let keys = self.fresh_keys()?;
        let mine = keys.payload(&self.mailboxes);
        let exchange = Exchange::start_b_scanned(hello.secret, hello.sid, mine);
        self.begin(
            Method::Steps(Box::new(exchange)),
            Side::B,
            keys,
            Verify::InPerson,
        );

        Ok(ScanStep {
            svc: Some(hello.svc),
            ..ScanStep::default()
        })
    }

    fn read_first(&mut self, qr1: &[u8]) -> Result<ScanStep, Error> {
        let keys = self.fresh_keys()?;
        let (scan, qr2) = ScanB::start(qr1, &keys.payload(&self.mailboxes))?;
        self.begin(
            Method::ShownSecond(Box::new(scan)),
            Side::B,
            keys,
            Verify::InPerson,
        );

        Ok(ScanStep {
            show: qr_split(QrKind::Scan2, &qr2),
            ..ScanStep::default()
        })
    }

    fn read_second(&mut self, qr2: &[u8]) -> Result<ScanStep, Error> {
        let pending = self.kx.as_mut().ok_or(Error::NotFound)?;
        let Method::ShownFirst(scan) = std::mem::replace(&mut pending.method, Method::Done) else {
            return Err(Error::NotFound);
        };
        let (qr3, outcome) = scan.receive(qr2)?;
        let sas = outcome.sas;
        pending.outcome = Some(outcome);

        Ok(ScanStep {
            show: qr_split(QrKind::Scan3, &qr3),
            sas: Some(sas),
            svc: None,
        })
    }

    fn read_third(&mut self, qr3: &[u8]) -> Result<ScanStep, Error> {
        let pending = self.kx.as_mut().ok_or(Error::NotFound)?;
        let Method::ShownSecond(scan) = std::mem::replace(&mut pending.method, Method::Done) else {
            return Err(Error::NotFound);
        };
        let outcome = scan.receive(qr3)?;
        let sas = outcome.sas;
        pending.outcome = Some(outcome);

        Ok(ScanStep {
            sas: Some(sas),
            ..ScanStep::default()
        })
    }

    // ---- common to every way ----

    fn begin(&mut self, method: Method, side: Side, keys: FreshKeys, verify: Verify) {
        self.kx_cancel();
        self.kx = Some(PendingKx {
            method,
            side,
            keys,
            outcome: None,
            verify,
            begin_by: None,
        });
    }

    /// Keys for one new contact. A spare deposit key that an unfinished
    /// exchange or introduction holds is not given out again: two contacts
    /// with one key lose it together when one of them is deleted.
    /// 新しい連絡先 1 人のための鍵。終わっていない交換や紹介が持っている予備の預け入れ用の
    /// 鍵は、もう一度は渡さない。2 人が同じ鍵を持つと、1 人を消したときに、もう 1 人も失う。
    pub(super) fn fresh_keys(&self) -> Result<FreshKeys, Error> {
        let exchange = self
            .kx
            .iter()
            .map(|pending| pending.keys.deposit.to_bytes());
        let accepted = self.intros.iter().filter_map(|intro| match &intro.part {
            IntroPart::Accepted(state) => Some(state.deposit_sk),
            _ => None,
        });
        let promised: Vec<[u8; 32]> = exchange.chain(accepted).collect();
        let mut spares = self.mailboxes.spare.iter().map(|spare| **spare);

        FreshKeys::new(spares.find(|spare| !promised.contains(spare)))
    }

    /// Drops the exchange and its secrets. 交換と、その秘密を捨てる。
    pub fn kx_cancel(&mut self) {
        let Some(pending) = self.kx.take() else {
            return;
        };
        // The peer may have seen the key, so it must not go to someone else.
        // 相手が鍵を見たかもしれないので、他の相手には使わない。
        if let Err(error) = self.retire(&pending.keys.deposit) {
            log::warn!("exchange: deposit key not retired: {error}");
        }
    }

    /// The user confirmed that both screens show the same emoji: store the contact.
    /// 利用者が絵記号の一致を確かめた。連絡先を保存する。
    pub fn kx_confirm(&mut self, label: &str) -> Result<ContactId, Error> {
        let pending = self.kx.take().ok_or(Error::NotFound)?;
        let outcome = pending.outcome.ok_or(Error::NotFound)?;
        let joining = Joining {
            label,
            side: pending.side,
            verify: pending.verify,
            sas: Some(outcome.sas),
        };

        self.add_contact(joining, pending.keys, &outcome)
    }

    /// Stores a new contact from the keys made for it and what the peer
    /// handed over.
    /// 新しい連絡先を、そのために作った鍵と、相手から受け取ったものから保存する。
    pub(super) fn add_contact(
        &mut self,
        joining: Joining<'_>,
        keys: FreshKeys,
        outcome: &Outcome,
    ) -> Result<ContactId, Error> {
        let ratchet = match joining.side {
            Side::A => Ratchet::new_a(&outcome.crs, &outcome.peer.ratchet_pk)
                .map_err(|_| Error::Invalid)?,
            Side::B => Ratchet::new_b(&outcome.crs, keys.ratchet_sk.clone()),
        };
        let mut record = ContactRecord {
            label: joining.label.to_owned(),
            crs: *outcome.crs.bytes(),
            side: joining.side,
            my_onion_sk: keys.my_onion.to_bytes(),
            peer_onion: outcome.peer.peer_onion.clone(),
            my_auth_sk: keys.my_auth.to_bytes(),
            peer_auth_pk: outcome.peer.auth_pk,
            ratchet: ratchet.to_bytes().to_vec(),
            peer_mailboxes: super::bounded(outcome.peer.mailboxes.clone()),
            sas: joining.sas.unwrap_or_default(),
            outbox: Vec::new(),
            waiting: Vec::new(),
            seen: Vec::new(),
            deposit_sk: Some(keys.deposit.to_bytes()),
            carried: Vec::new(),
            verify: joining.verify,
            sas_prep: joining.sas.is_none().then(SasPrep::default),
            receive_broken: false,
            peer_version: 0,
        };

        // B cannot send until it has a message from A, so A sends an empty one now.
        // B は A から 1 通届くまで送れないので、A は空のメッセージを今送る。
        if joining.side == Side::A {
            let hello = control(Body::Receipt(Vec::new()))?;
            queue(&mut record, &hello, self.mode.route())?;
        }

        let id = random_id()?;
        self.contacts.insert(id, record);
        self.save_contact(id)?;

        // The key now belongs to this contact. その鍵は、この連絡先のものになった。
        let used = keys.deposit.to_bytes();
        let spares = self.mailboxes.spare.len();
        self.mailboxes.spare.retain(|spare| **spare != used);
        if self.mailboxes.spare.len() != spares {
            self.save_mailboxes()?;
        }

        Ok(id)
    }

    // ---- invitations ----

    /// Makes an invitation and its six digits (spec 14.3).
    /// 招待と、その 6 桁を作る（仕様 14.3）。
    pub fn invite_create(&mut self, now: u64) -> Result<InviteInfo, Error> {
        let record = InviteRecord {
            invite_id: super::random_bytes()?,
            onion_sk: OnionKey::generate().to_bytes(),
            auth_sk: AuthKey::generate().to_bytes(),
            digits: Passcode::random()?.digits().to_owned(),
            expires: now + INVITE_TTL_SECS,
        };
        let info = invite_info(&record)?;
        self.invites.push(record);
        self.save_invites()?;

        Ok(info)
    }

    /// The invitations not used yet. まだ使っていない招待。
    pub fn invites(&self) -> Result<Vec<InviteInfo>, Error> {
        self.invites.iter().map(invite_info).collect()
    }

    /// Drops an invitation and its keys. 招待と、その鍵を捨てる。
    pub fn invite_drop(&mut self, id: &[u8; INVITE_ID_LEN]) -> Result<(), Error> {
        let count = self.invites.len();
        self.invites.retain(|invite| invite.invite_id != *id);
        if self.invites.len() == count {
            return Ok(());
        }

        self.save_invites()
    }

    /// The onion to publish while the user waits for the invited side, and
    /// the key that may connect to it.
    /// 招待した相手を待つ間に公開するオニオンと、そこへ接続できる鍵。
    pub fn invite_host(&self, id: &[u8; INVITE_ID_LEN]) -> Result<(OnionKey, [u8; 32]), Error> {
        let invite = self.invite(id)?;
        let onion = OnionKey::from_bytes(invite.onion_sk)?;

        Ok((onion, AuthKey::from_bytes(invite.auth_sk).public()))
    }

    /// The invited side has connected: starts the exchange and returns KX0.
    /// The invitation is spent here. Whoever connects learns from the next
    /// message whether one guess at the digits was right, so there is no
    /// second try (spec 14.3).
    /// 招待した相手が接続してきた。交換を始め、KX0 を返す。招待は、ここで使い切る。接続して
    /// きた者は、次のメッセージで、番号の推測 1 つが当たったかどうかを知る。2 回目はない。
    pub fn invite_answer(&mut self, id: &[u8; INVITE_ID_LEN]) -> Result<Vec<u8>, Error> {
        let digits = self.invite(id)?.digits.clone();
        self.invite_drop(id)?;

        let passcode = Passcode::parse(&digits).ok_or(Error::Invalid)?;
        let keys = self.fresh_keys()?;
        let (exchange, kx0) = Exchange::start_a(passcode, keys.payload(&self.mailboxes))?;
        self.begin(
            Method::Steps(Box::new(exchange)),
            Side::A,
            keys,
            Verify::Remote,
        );

        Ok(kx0)
    }

    /// Starts as the invited side with the digits that came another way.
    /// Returns where to connect.
    /// 別の経路で届いた 6 桁で、招待された側として始める。接続先を返す。
    pub fn invite_open(&mut self, text: &str, digits: &str, now: u64) -> Result<Invite, Error> {
        let invite = Invite::from_text(text).map_err(unreadable)?;
        if invite.expires <= now {
            return Err(Error::Expired);
        }
        self.start_typing(digits, Verify::Remote)?;

        Ok(invite)
    }

    fn invite(&self, id: &[u8; INVITE_ID_LEN]) -> Result<&InviteRecord, Error> {
        self.invites
            .iter()
            .find(|invite| invite.invite_id == *id)
            .ok_or(Error::NotFound)
    }

    fn save_invites(&mut self) -> Result<(), Error> {
        let invites = self.invites.clone();

        self.save_list(INVITES_SETTING, &invites)
    }

    /// Drops invitations and introductions whose time has passed.
    /// 期限の過ぎた招待と紹介を捨てる。
    pub(super) fn expire_enrolments(&mut self, now: u64) -> Result<(), Error> {
        let invites = self.invites.len();
        self.invites.retain(|invite| invite.expires > now);
        if self.invites.len() != invites {
            self.save_invites()?;
        }

        let intros = self.intros.len();
        self.intros
            .retain(|intro| intro.created + INTRO_TTL_SECS > now);
        if self.intros.len() != intros {
            let intros = self.intros.clone();
            self.save_list(INTROS_SETTING, &intros)?;
        }

        Ok(())
    }
}

/// How a new contact comes in. 新しい連絡先の入り方。
pub(super) struct Joining<'a> {
    pub label: &'a str,
    pub side: Side,
    pub verify: Verify,
    /// `None` for an introduced contact: its emoji are made afterwards.
    /// 紹介で登録した連絡先では `None`。絵記号は、後から作る。
    pub sas: Option<[u8; SAS_SYMBOLS]>,
}

/// Why a code or an invitation was not read: one a newer version made is
/// told apart (spec 10).
/// QR や招待を読めなかった理由。新しい版が作ったものは、区別して返す（仕様 10）。
fn unreadable(error: sc_proto::Error) -> Error {
    match error {
        sc_proto::Error::Newer(_) => Error::Newer,
        _ => Error::Invalid,
    }
}

fn invite_info(record: &InviteRecord) -> Result<InviteInfo, Error> {
    let onion = OnionKey::from_bytes(record.onion_sk)?;
    let invite = Invite::new(
        record.invite_id,
        onion.address(),
        record.auth_sk,
        record.expires,
    );

    Ok(InviteInfo {
        id: record.invite_id,
        text: invite.to_text(),
        digits: record.digits.clone(),
        expires: record.expires,
    })
}
