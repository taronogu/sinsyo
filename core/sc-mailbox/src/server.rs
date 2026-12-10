use std::collections::BTreeMap;

use minicbor::{Decode, Encode};
use sc_crypto::{KEY_LEN, Label, SHA256_LEN, Secret};

use crate::Error;
use crate::blobs::{BOX_QUOTA_BYTES, Blobs, MAILBOX_QUOTA_BYTES, MemBlobs, Slot, is_blob_size};
use crate::strays::Strays;
use crate::wire::{BoxId, Op, Refusal, Reply, Request};

/// A box registration lasts 39 days: the longest auto-wipe period (30), the
/// blob lifetime (7) and a margin (2).
/// 箱の登録は 39 日有効。自動全削除の最長（30）、塊の保存（7）、余裕（2）の合計。
pub const BOX_TTL_SECS: u64 = 39 * 86_400;
/// The pairing QR is valid for 10 minutes (spec 6.2). 組み合わせの QR は 10 分有効。
pub const PAIR_TTL_SECS: u64 = 600;

const PAIR_SECRET_LEN: usize = 16;
// Version 2 keeps the blobs outside the state.
// 版 2 から、塊を状態の外に置く。
const STATE_VERSION: u64 = 2;
const QR_VERSION: u64 = 1;
const QR_PREFIX: &str = "SCMB1:";

/// What the pairing QR carries (spec 6.2). 組み合わせの QR の中身。
#[derive(Debug, Clone, PartialEq, Eq, Encode, Decode)]
#[cbor(map)]
pub struct PairQr {
    #[n(1)]
    version: u64,
    /// The mailbox onion address. 預かり役の .onion。
    #[n(2)]
    pub onion: String,
    /// Client-auth key for this pairing only. この組み合わせ専用のクライアント認証鍵。
    #[cbor(n(3), with = "minicbor::bytes")]
    pub pair_auth_sk: [u8; KEY_LEN],
    /// One-time secret. 1 回限りの秘密。
    #[cbor(n(4), with = "minicbor::bytes")]
    pub pair_secret: [u8; PAIR_SECRET_LEN],
}

impl PairQr {
    /// Bytes to put into the QR code. QR に入れるバイト列。
    pub fn to_bytes(&self) -> Vec<u8> {
        minicbor::to_vec(self).expect("writing to a Vec cannot fail")
    }

    /// Parses a scanned QR code. 読み取った QR を解釈する。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let qr: Self = minicbor::decode(bytes).map_err(|_| Error::Malformed)?;
        if qr.version != QR_VERSION {
            return Err(Error::Malformed);
        }

        Ok(qr)
    }

    /// Text for the QR code: a prefix and upper-case hex, which QR codes store
    /// compactly.
    /// QR に入れる文字列。接頭辞と大文字の 16 進。QR はこの文字種を効率よく格納できる。
    pub fn to_text(&self) -> String {
        let hex: String = self
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect();

        format!("{QR_PREFIX}{hex}")
    }

    /// Parses the text of a scanned QR code. 読み取った QR の文字列を解釈する。
    pub fn from_text(text: &str) -> Result<Self, Error> {
        let hex = text
            .trim()
            .strip_prefix(QR_PREFIX)
            .ok_or(Error::Malformed)?;
        if hex.len() % 2 != 0 || !hex.is_ascii() {
            return Err(Error::Malformed);
        }

        let bytes: Option<Vec<u8>> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
            .collect();
        Self::from_bytes(&bytes.ok_or(Error::Malformed)?)
    }

    /// The proof the owner sends in `Pair`. 持ち主が `Pair` で送る証明。
    pub fn proof(&self, admin_pk: &[u8; KEY_LEN], mrk: &[u8; KEY_LEN]) -> [u8; SHA256_LEN] {
        pair_proof(&self.pair_secret, admin_pk, mrk)
    }
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
struct Pairing {
    #[cbor(n(1), with = "minicbor::bytes")]
    secret: [u8; PAIR_SECRET_LEN],
    #[n(2)]
    expires: u64,
    /// Public half of the QR's client-auth key. QR のクライアント認証鍵の公開鍵。
    #[cbor(n(3), with = "minicbor::bytes")]
    auth_pk: [u8; KEY_LEN],
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
struct Owner {
    #[cbor(n(1), with = "minicbor::bytes")]
    mrk: [u8; KEY_LEN],
    #[n(2)]
    counter: u64,
    #[cbor(n(3), with = "minicbor::bytes")]
    admin_pk: [u8; KEY_LEN],
}

/// The mailbox state without the blobs: small enough to store after every
/// change.
/// 塊を除いた預かり役の状態。変更のたびに保存できる大きさ。
#[derive(Default, Encode, Decode)]
#[cbor(map)]
struct State {
    #[n(1)]
    version: u64,
    #[n(2)]
    owner: Option<Owner>,
    #[n(3)]
    pairing: Option<Pairing>,
    #[n(4)]
    deposit_keys: Vec<minicbor::bytes::ByteArray<KEY_LEN>>,
    #[n(5)]
    boxes: BTreeMap<BoxId, Slot>,
    #[n(6)]
    next_seq: u64,
}

/// A personal mailbox: one owner, deposit keys, boxes. The app stores
/// [`Mailbox::to_bytes`] after every change; the blobs live in `S`.
/// 自分用の預かり役。持ち主 1 人、預け入れ用の鍵、箱。アプリは、変更のたびに
/// [`Mailbox::to_bytes`] を保存する。塊は `S` に置く。
pub struct Mailbox<S: Blobs = MemBlobs> {
    state: State,
    blobs: S,
    strays: Strays,
}

impl Mailbox {
    /// An unpaired mailbox with its blobs in memory. 持ち主のいない預かり役。塊はメモリーに置く。
    pub fn new() -> Self {
        Self::with_blobs(MemBlobs::default())
    }
}

impl Default for Mailbox {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Blobs> Mailbox<S> {
    /// An unpaired mailbox that keeps its blobs in `blobs`.
    /// 持ち主のいない預かり役。塊は `blobs` に置く。
    pub fn with_blobs(blobs: S) -> Self {
        let state = State {
            version: STATE_VERSION,
            ..State::default()
        };

        Self {
            state,
            blobs,
            strays: Strays::default(),
        }
    }

    /// The state without the blobs, for storage. 塊を除いた状態。保存するバイト列。
    pub fn to_bytes(&self) -> Vec<u8> {
        minicbor::to_vec(&self.state).expect("writing to a Vec cannot fail")
    }

    /// Restores stored state over the blobs it refers to.
    /// 保存した状態を、それが指す塊の上に復元する。
    pub fn restore(bytes: &[u8], blobs: S) -> Result<Self, Error> {
        let state: State = minicbor::decode(bytes).map_err(|_| Error::Malformed)?;
        if state.version != STATE_VERSION {
            return Err(Error::Malformed);
        }

        Ok(Self {
            state,
            blobs,
            strays: Strays::default(),
        })
    }

    /// Gives the blob keeper back. 塊の保管場所を返す。
    pub fn into_blobs(self) -> S {
        self.blobs
    }

    /// The numbers of every blob the state refers to; anything else in the
    /// blob keeper is left over from a crash.
    /// 状態が指している塊の番号の全部。保管場所にそれ以外があれば、異常終了の残り。
    pub fn stored_seqs(&self) -> Vec<u64> {
        let boxes = self.state.boxes.values();

        boxes.flat_map(Slot::seqs).collect()
    }

    /// How many blobs are kept, over all boxes. A long message or an image
    /// is several blobs.
    /// 全ての箱で保管している塊の数。長いメッセージや画像は、複数の塊になる。
    pub fn kept(&self) -> usize {
        let boxes = self.state.boxes.values();

        boxes.map(|slot| slot.blobs.len()).sum()
    }

    /// True once an owner has paired. 持ち主が組になっていれば真。
    pub fn is_paired(&self) -> bool {
        self.state.owner.is_some()
    }

    /// Opens pairing and returns what to show as a QR code. Refused when an
    /// owner already exists: reset the mailbox first.
    /// 組み合わせを始め、QR にする内容を返す。持ち主がいる場合は断る（先に初期化する）。
    pub fn begin_pairing(
        &mut self,
        onion: &str,
        pair_auth: &PairAuth,
        now: u64,
    ) -> Result<PairQr, Error> {
        if self.is_paired() {
            return Err(Error::Malformed);
        }

        let mut secret = [0u8; PAIR_SECRET_LEN];
        sc_crypto::fill(&mut secret).map_err(|_| Error::Random)?;
        self.state.pairing = Some(Pairing {
            secret,
            expires: now + PAIR_TTL_SECS,
            auth_pk: pair_auth.public,
        });

        Ok(PairQr {
            version: QR_VERSION,
            onion: onion.into(),
            pair_auth_sk: pair_auth.secret,
            pair_secret: secret,
        })
    }

    /// Client-auth keys the onion service must allow right now.
    /// 今、オニオンサービスが許可すべきクライアント認証鍵。
    pub fn allowed_keys(&self, now: u64) -> Vec<[u8; KEY_LEN]> {
        let mut keys: Vec<[u8; KEY_LEN]> =
            self.state.deposit_keys.iter().map(|key| **key).collect();
        if let Some(owner) = &self.state.owner {
            keys.push(owner.admin_pk);
        }
        if let Some(pairing) = self
            .state
            .pairing
            .as_ref()
            .filter(|pairing| pairing.expires > now)
        {
            keys.push(pairing.auth_pk);
        }

        keys
    }

    /// Handles one request and returns the reply bytes. 要求を 1 つ処理し、応答を返す。
    pub fn handle(&mut self, now: u64, request: &[u8]) -> Vec<u8> {
        self.expire(now);
        let reply = match Request::from_bytes(request) {
            Ok(request) => self.apply(now, &request),
            Err(_) => Reply::Refused(Refusal::Malformed),
        };

        reply.to_bytes()
    }

    fn apply(&mut self, now: u64, request: &Request) -> Reply {
        match &request.op {
            Op::Pair {
                proof,
                admin_pk,
                mrk,
            } => self.pair(now, proof, admin_pk, mrk),
            Op::Put { id, blob } => self.put(now, id, blob),
            _ => self.apply_owner(now, request),
        }
    }

    fn apply_owner(&mut self, now: u64, request: &Request) -> Reply {
        if !self.accept_owner(request) {
            return Reply::Refused(Refusal::NotOwner);
        }

        match &request.op {
            Op::BoxAdd { ids } => self.box_add(now, ids),
            Op::List { ids } | Op::Wait { ids, .. } => Reply::Listed(self.waiting(ids)),
            Op::Get { id, seq } => self.get(id, *seq),
            Op::Ack { id, seqs } => self.ack(id, seqs),
            Op::AuthAdd { pk } => self.auth_add(pk),
            Op::AuthDel { pk } => self.auth_del(pk),
            // The rest belongs to public mailboxes (spec 6.5).
            // 残りは、公開の預かり役の操作（仕様 6.5）。
            Op::Pair { .. }
            | Op::Put { .. }
            | Op::BoxDel { .. }
            | Op::RegHello
            | Op::Register { .. }
            | Op::Unregister
            | Op::Directory => Reply::Refused(Refusal::Malformed),
        }
    }

    /// Checks the MAC and that the counter moved forward, then stores the counter.
    /// MAC を確かめ、番号が進んでいることを確かめてから、番号を保存する。
    fn accept_owner(&mut self, request: &Request) -> bool {
        let Some(owner) = self.state.owner.as_mut() else {
            return false;
        };
        // Signed for a registration at a public mailbox, not for this one.
        // 公開の預かり役の登録に向けて署名された要求。この預かり役宛てではない。
        if request.tenant().is_some() {
            return false;
        }
        let Some(counter) = request.owner_counter(&Secret::new(owner.mrk)) else {
            return false;
        };
        if counter <= owner.counter {
            return false;
        }

        owner.counter = counter;
        true
    }

    fn pair(
        &mut self,
        now: u64,
        proof: &[u8; SHA256_LEN],
        admin_pk: &[u8; KEY_LEN],
        mrk: &[u8; KEY_LEN],
    ) -> Reply {
        let Some(pairing) = self
            .state
            .pairing
            .as_ref()
            .filter(|pairing| pairing.expires > now)
        else {
            return Reply::Refused(Refusal::NoPairing);
        };
        if self.state.owner.is_some() || !proves_pairing(&pairing.secret, admin_pk, mrk, proof) {
            return Reply::Refused(Refusal::NoPairing);
        }

        // One use only: the QR's key and secret are dropped here.
        // 1 回限り。QR の鍵と秘密は、ここで捨てる。
        self.state.pairing = None;
        self.state.owner = Some(Owner {
            mrk: *mrk,
            counter: 0,
            admin_pk: *admin_pk,
        });
        Reply::Done
    }

    fn box_add(&mut self, now: u64, ids: &[BoxId]) -> Reply {
        for id in ids {
            let known = self.state.boxes.contains_key(id);
            self.state.boxes.entry(*id).or_default().expires = now + BOX_TTL_SECS;
            if known {
                continue;
            }
            // What was deposited a moment before the box was registered.
            // 箱を登録する少し前に預けられたもの。
            for blob in self.strays.claim(now, id) {
                self.keep(now, id, &blob);
            }
        }

        Reply::Done
    }

    fn put(&mut self, now: u64, id: &BoxId, blob: &[u8]) -> Reply {
        if !is_blob_size(blob.len()) {
            return Reply::Refused(Refusal::BadBlob);
        }

        // All boxes together: a box is cheap to add, the disk is not.
        // 全ての箱の合計。箱は簡単に増やせるが、ディスクは増えない。
        let kept: usize = self.state.boxes.values().map(Slot::used).sum();
        if kept + blob.len() > MAILBOX_QUOTA_BYTES {
            return Reply::Refused(Refusal::Full);
        }
        // A box that is not registered: answered like a deposit that was
        // taken. A refusal would tell a contact how far ahead the owner
        // registered, so its auto-wipe period and last visit. The blob is
        // held for a while, then dropped.
        // 登録のない箱。受け取ったときと同じ応答をする。断ると、持ち主が何日先まで登録したか、
        // つまり自動全削除の期限と最後に接続した日が、連絡先に分かる。塊は、しばらく持ってから
        // 捨てる。
        if !self.state.boxes.contains_key(id) {
            self.strays.hold(now, *id, blob);
            return Reply::Done;
        }

        self.keep(now, id, blob)
    }

    /// Stores `blob` in the registered box `id`. 登録済みの箱 `id` に `blob` を保管する。
    fn keep(&mut self, now: u64, id: &BoxId, blob: &[u8]) -> Reply {
        let seq = self.state.next_seq;
        let Some(slot) = self.state.boxes.get_mut(id) else {
            return Reply::Done;
        };
        if slot.used() + blob.len() > BOX_QUOTA_BYTES {
            return Reply::Refused(Refusal::Full);
        }
        // A blob that could not be kept must not be reported as taken.
        // 保管できなかった塊を、受け取ったと答えてはならない。
        if self.blobs.put(seq, blob).is_err() {
            return Reply::Refused(Refusal::Full);
        }

        slot.note(seq, now, blob.len());
        self.state.next_seq += 1;
        Reply::Done
    }

    /// Blob numbers per box, in the order asked. For the app that serves a
    /// `Wait` it has already let through.
    /// 箱ごとの塊の番号。問い合わせた順。受け付け済みの `Wait` に答えるアプリが使う。
    pub fn waiting(&self, ids: &[BoxId]) -> Vec<Vec<u64>> {
        let seqs_of = |id: &BoxId| self.state.boxes.get(id).map_or(Vec::new(), Slot::seqs);

        ids.iter().map(seqs_of).collect()
    }

    fn get(&mut self, id: &BoxId, seq: u64) -> Reply {
        let slot = self.state.boxes.get_mut(id);
        let Some(slot) = slot.filter(|slot| slot.holds(seq)) else {
            return Reply::Refused(Refusal::BadBlob);
        };
        let Some(blob) = self.blobs.get(seq) else {
            // The blob is gone from the keeper (a file lost or damaged):
            // listed again, the owner would ask for it for ever.
            // 塊が保管場所にない（ファイルの消失や破損）。一覧に残すと、持ち主が取りに来続ける。
            slot.remove(&[seq]);
            return Reply::Refused(Refusal::BadBlob);
        };

        Reply::Blob(blob)
    }

    fn ack(&mut self, id: &BoxId, seqs: &[u64]) -> Reply {
        let removed = match self.state.boxes.get_mut(id) {
            Some(slot) => slot.remove(seqs),
            None => Vec::new(),
        };
        self.drop_blobs(&removed);

        Reply::Done
    }

    fn auth_add(&mut self, pk: &[u8; KEY_LEN]) -> Reply {
        if !self.state.deposit_keys.iter().any(|key| **key == *pk) {
            self.state.deposit_keys.push((*pk).into());
        }

        Reply::Done
    }

    fn auth_del(&mut self, pk: &[u8; KEY_LEN]) -> Reply {
        self.state.deposit_keys.retain(|key| **key != *pk);

        Reply::Done
    }

    /// Drops blobs older than 7 days, lapsed boxes and a lapsed pairing.
    /// Also runs from [`Self::handle`]; the app calls it when no request
    /// comes.
    /// 7 日を過ぎた塊、期限切れの箱、期限切れの組み合わせを消す。`handle` からも動く。要求が
    /// 来ない間は、アプリが呼ぶ。
    pub fn expire(&mut self, now: u64) {
        let mut gone = Vec::new();
        for slot in self.state.boxes.values_mut() {
            gone.extend(slot.expire(now));
            if slot.expires <= now {
                gone.extend(slot.seqs());
            }
        }
        self.state.boxes.retain(|_, slot| slot.expires > now);
        self.drop_blobs(&gone);

        if self
            .state
            .pairing
            .as_ref()
            .is_some_and(|pairing| pairing.expires <= now)
        {
            self.state.pairing = None;
        }
    }

    fn drop_blobs(&mut self, seqs: &[u64]) {
        for seq in seqs {
            self.blobs.delete(*seq);
        }
    }
}

/// The client-auth key pair shown in the QR. QR に載せるクライアント認証鍵の組。
pub struct PairAuth {
    /// Secret half, given to the owner through the QR. 秘密鍵。QR で持ち主に渡す。
    pub secret: [u8; KEY_LEN],
    /// Public half, allowed on the onion service while pairing is open.
    /// 公開鍵。組み合わせの間、オニオンサービスで許可する。
    pub public: [u8; KEY_LEN],
}

fn pair_proof(
    secret: &[u8; PAIR_SECRET_LEN],
    admin_pk: &[u8; KEY_LEN],
    mrk: &[u8; KEY_LEN],
) -> [u8; SHA256_LEN] {
    // The 16-byte secret is stretched to a MAC key through the labelled KDF.
    // 16 バイトの秘密を、ラベル付きの KDF で MAC 鍵にする。
    let key = sc_crypto::derive(secret, Label::Pair, &[]);

    sc_crypto::mac(&key, &[admin_pk, mrk])
}

/// Checks a proof in constant time. 証明を、一定の時間で確かめる。
fn proves_pairing(
    secret: &[u8; PAIR_SECRET_LEN],
    admin_pk: &[u8; KEY_LEN],
    mrk: &[u8; KEY_LEN],
    proof: &[u8; SHA256_LEN],
) -> bool {
    let key = sc_crypto::derive(secret, Label::Pair, &[]);

    sc_crypto::mac_matches(&key, &[admin_pk, mrk], proof)
}
