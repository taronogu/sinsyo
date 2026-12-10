//! A public mailbox: run for many owners, who register from afar (spec 6.5).
//! 公開の預かり役。多数の持ち主のために動かす。持ち主は遠隔で登録する（仕様 6.5）。
//!
//! ```text
//!  anyone ── REG_HELLO ─────────────────────────▶ challenge, effort     (nothing remembered)
//!  anyone ── REGISTER{challenge, solution, MRK} ─▶ tenant_id            (the puzzle is checked)
//!  owner  ── tenant_id, counter, HMAC(MRK, ..) ──▶ BOX_ADD  BOX_DEL  LIST  WAIT  GET  ACK  UNREGISTER
//!  sender ── PUT(box_id, blob) ─────────────────▶ kept if some owner registered the box
//! ```
//!
//! What it learns is the left column of the table in spec 6.5.5. It keeps no
//! record of connections or operations: only the state below, which the app
//! stores one registration at a time ([`PublicMailbox::take_changes`]).
//! 知りうるのは、仕様 6.5.5 の表の左の列まで。接続や操作の記録は持たない。持つのは下の状態
//! だけで、アプリが登録 1 つずつ保存する。

use std::collections::{BTreeMap, BTreeSet};

use minicbor::{Decode, Encode};
use sc_crypto::{KEY_LEN, SHA256_LEN, Secret};

use crate::Error;
use crate::blobs::{BOX_QUOTA_BYTES, Blobs, MemBlobs, Slot, Stored, is_blob_size};
use crate::directory::DIRECTORY_MAX_BYTES;
use crate::puzzle::{PUZZLE_SOLUTION_LEN, Puzzle};
use crate::server::BOX_TTL_SECS;
use crate::strays::Strays;
use crate::wire::{BoxId, Op, Refusal, Reply, Request, TENANT_ID_LEN, TenantId};

/// Capacity of one registration (spec 6.5.3, provisional). 登録 1 つの容量（暫定）。
pub const TENANT_QUOTA_BYTES: usize = 64 * 1024 * 1024;
/// Boxes one registration may have (spec 6.5.3, provisional). 登録 1 つが持てる箱の数（暫定）。
pub const TENANT_BOXES_MAX: usize = 4096;
/// A registration whose owner stays away this long is removed: the longest
/// auto-wipe period (30 days) and the blob lifetime (7).
/// 持ち主がこの期間来なければ、登録を消す。自動全削除の最長（30 日）と塊の保存（7 日）の合計。
pub const TENANT_IDLE_SECS: u64 = 37 * 86_400;
/// From this disk usage on, no new registration (spec 6.5.3).
/// ディスクの使用率がこれ以上なら、新しい登録を断る。
pub const DISK_REGISTER_PERCENT: u8 = 80;
/// From this disk usage on, no new deposit (spec 6.5.3).
/// ディスクの使用率がこれ以上なら、新しい預け入れを断る。
pub const DISK_DEPOSIT_PERCENT: u8 = 90;
/// A challenge can be answered for this long. 問題に答えられる期間。
pub const CHALLENGE_TTL_SECS: u64 = 30 * 60;
/// Effort of the puzzle at a quiet, empty mailbox (spec 11, PUBLIC_REG_EFFORT):
/// 500 nonces on average. Measured: one core of an Apple M4 Pro tries 30 a
/// second, so 17 s on one core and 8 s on two. Assumed, not measured: a phone
/// core is 0.3 to 0.6 times as fast, which gives 14 to 28 s on two cores.
/// 空いていて混んでいない預かり役での、問題の重さ。平均でノンス 500 個。実測: Apple M4 Pro の
/// 1 コアは毎秒 30 個で、1 コアなら 17 秒、2 コアなら 8 秒。仮定（未測定）: スマホの 1 コアは
/// その 0.3〜0.6 倍の速さで、2 コアなら 14〜28 秒。
pub const REG_EFFORT: u32 = 1_000;
/// No mailbox asks for more than this; a phone refuses to start on more.
/// どの預かり役も、これより重い問題は出さない。端末は、これを超える問題を解き始めない。
pub const REG_EFFORT_MAX: u32 = REG_EFFORT << 6;

// The effort doubles once per this many registrations in the running and the
// last full hour, and once each when the mailbox is half, three quarters and
// seven eighths full; at most four times in all.
// effort は、今の 1 時間と前の 1 時間の登録がこの数に達するごとに倍にする。預かり役が
// 半分、4 分の 3、8 分の 7 まで埋まったときにも、それぞれ倍にする。倍にするのは合計 4 回まで。
const REGS_PER_STEP: u32 = 32;
const EFFORT_STEPS_MAX: u32 = 4;
const HOUR_SECS: u64 = 3600;
// Expired registrations, boxes and blobs are cleared out this often; each is
// also checked when it is used.
// 期限の切れた登録、箱、塊を片付ける間隔。使うときにも、その都度確かめる。
const SWEEP_EVERY_SECS: u64 = 300;
// Blob numbers are promised to the store this many ahead, so that a restart
// never hands one out twice.
// 塊の番号は、この数だけ先まで予約して保存する。再起動しても、同じ番号を 2 度使わない。
const SEQ_RESERVE: u64 = 4096;
const TENANT_VERSION: u64 = 1;

const NONCE_LEN: usize = 16;
const EXPIRES_END: usize = 8;
const EFFORT_END: usize = EXPIRES_END + 4;
const NONCE_END: usize = EFFORT_END + NONCE_LEN;
// `expires(8) | effort(4) | nonce(16) | HMAC(key of this start, onion | the three)(32)`
const CHALLENGE_LEN: usize = NONCE_END + SHA256_LEN;

/// What the operator sets. 運営者が決める値。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublicSettings {
    /// Effort of the puzzle while the mailbox is quiet and empty.
    /// 空いていて混んでいないときの、問題の重さ。
    pub effort: u32,
    /// Registrations kept at most. 登録の数の上限。
    pub tenants_max: usize,
    /// Boxes kept at most, over all registrations: they are what the state
    /// costs in memory (about 130 bytes each).
    /// 全ての登録を合わせた箱の数の上限。状態が使うメモリーは、箱の数で決まる（1 つ約 130 バイト）。
    pub boxes_max: usize,
}

impl Default for PublicSettings {
    fn default() -> Self {
        Self {
            effort: REG_EFFORT,
            tenants_max: 5_000,
            boxes_max: 2_000_000,
        }
    }
}

/// What the app measures for each request. アプリが、要求のたびに測って渡すもの。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Load {
    /// How full the disk is, in percent. ディスクの使用率（%）。
    pub disk_percent: u8,
}

/// The answer to one request. 要求 1 つへの答え。
pub struct Handled {
    /// Reply bytes. 応答のバイト列。
    pub reply: Vec<u8>,
    /// The registration a blob was just kept for: its owner may be waiting.
    /// 塊を預かった登録。その持ち主が、待っているかもしれない。
    pub deposit_for: Option<TenantId>,
}

/// What to store before the reply leaves. 応答を返す前に保存するもの。
#[derive(Default)]
pub struct Changes {
    /// Registrations that changed, with their records. 変わった登録と、その記録。
    pub saved: Vec<(TenantId, Vec<u8>)>,
    /// Deposits to append to the journals of registrations whose records
    /// stay as they are, in order.
    /// 記録を書き直さない登録の追記に、順に足す預け入れ。
    pub appended: Vec<(TenantId, Vec<u8>)>,
    /// Registrations that are gone. なくなった登録。
    pub removed: Vec<TenantId>,
    /// Blob numbers below this may be in use: hand it to
    /// [`PublicMailbox::skip_seqs`] after a restart.
    /// これより小さい塊の番号は使われているかもしれない。再起動の後、`skip_seqs` に渡す。
    pub seq_reserved: Option<u64>,
}

/// Whether the app stored the last [`Changes`]. アプリが、直前の [`Changes`] を保存できたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Save {
    /// All of it is in the store. 全て保存した。
    Done,
    /// Some of it is not. 保存できなかったものがある。
    Failed,
}

#[derive(Clone, Encode, Decode)]
#[cbor(map)]
struct Tenant {
    #[n(1)]
    version: u64,
    #[n(2)]
    id: TenantId,
    #[cbor(n(3), with = "minicbor::bytes")]
    mrk: [u8; KEY_LEN],
    #[n(4)]
    counter: u64,
    /// When the owner last showed its secret. 持ち主が最後に秘密を示した時刻。
    #[n(5)]
    seen: u64,
    #[n(6)]
    boxes: BTreeMap<BoxId, Slot>,
    /// How many times the record was written. A journal entry counts only
    /// with the same number: the record already holds what older ones say.
    /// Absent, and read as 0, in records written before there were journals.
    /// 記録を書いた回数。追記は、同じ番号のものだけを数える。古い追記の内容は、記録に
    /// 入っている。追記ができる前に書かれた記録にはなく、0 として読む。
    #[cbor(n(7), default)]
    journal: u64,
}

/// One deposit, as the app appends it to the journal of a registration.
/// 預け入れ 1 件。アプリが、登録の追記に足す。
#[derive(Encode, Decode)]
#[cbor(map)]
struct Deposit {
    /// [`Tenant::journal`] of the record this entry follows.
    /// この追記の前提になる記録の [`Tenant::journal`]。
    #[n(1)]
    journal: u64,
    #[n(2)]
    box_id: BoxId,
    #[n(3)]
    blob: Stored,
}

impl Tenant {
    fn is_idle(&self, now: u64) -> bool {
        now.saturating_sub(self.seen) >= TENANT_IDLE_SECS
    }

    fn used(&self) -> usize {
        self.boxes.values().map(Slot::used).sum()
    }

    fn seqs(&self) -> Vec<u64> {
        self.boxes.values().flat_map(Slot::seqs).collect()
    }

    /// Notes a journaled deposit, unless it was made before this record
    /// was written.
    /// 追記された預け入れを書き留める。この記録を書く前の追記は、飛ばす。
    fn replay(&mut self, deposit: Deposit) {
        if deposit.journal != self.journal {
            return;
        }
        if let Some(slot) = self.boxes.get_mut(&deposit.box_id) {
            slot.blobs.push(deposit.blob);
        }
    }
}

/// Registrations in the running hour and the one before. 今の 1 時間と、その前の 1 時間の登録数。
#[derive(Default)]
struct Rate {
    hour: u64,
    running: u32,
    last: u32,
}

impl Rate {
    fn roll(&mut self, now: u64) {
        let hour = now / HOUR_SECS;
        if hour == self.hour {
            return;
        }
        self.last = match hour == self.hour + 1 {
            true => self.running,
            false => 0,
        };
        self.running = 0;
        self.hour = hour;
    }

    fn recent(&mut self, now: u64) -> u32 {
        self.roll(now);

        self.running + self.last
    }

    fn note(&mut self, now: u64) {
        self.roll(now);
        self.running += 1;
    }
}

/// What is needed to take back the changes the app has not stored yet.
/// アプリがまだ保存していない変更を、取り消すために要るもの。
#[derive(Default)]
struct Unsaved {
    /// Registrations as they were before their first change; `None`: absent.
    /// 最初の変更の前の登録。`None` は、登録がなかったことを表す。
    before: BTreeMap<TenantId, Option<Tenant>>,
    /// Blobs kept since. その後に預かった塊。
    seqs: Vec<u64>,
    /// Challenges answered since. その後に答えられた問題。
    nonces: Vec<[u8; NONCE_LEN]>,
    /// Registrations handed to the app to store or remove.
    /// 保存または削除のために、アプリに渡した登録。
    handed: BTreeSet<TenantId>,
    /// True when a reservation of blob numbers was handed to the app.
    /// 塊の番号の予約をアプリに渡していれば真。
    reserved: bool,
}

/// The state of a public mailbox. 公開の預かり役の状態。
pub struct PublicMailbox<S: Blobs = MemBlobs> {
    onion: String,
    settings: PublicSettings,
    /// Signs challenges; new at every start, so none outlives a restart.
    /// 問題に署名する鍵。起動のたびに新しくするので、再起動をまたいで使える問題はない。
    challenge_key: Secret,
    tenants: BTreeMap<TenantId, Tenant>,
    /// Which registration a box belongs to: one only. 箱がどの登録のものか。1 つだけ。
    owners: BTreeMap<BoxId, TenantId>,
    /// Nonces of answered challenges, until they expire. 答え済みの問題のノンス。期限まで覚える。
    used: BTreeMap<[u8; NONCE_LEN], u64>,
    rate: Rate,
    next_seq: u64,
    seq_reserved: u64,
    swept: u64,
    changed: BTreeSet<TenantId>,
    /// Deposits at registrations that did not change otherwise.
    /// ほかに変更のない登録への、預け入れ。
    appended: Vec<(TenantId, Vec<u8>)>,
    removed: Vec<TenantId>,
    reserved_now: bool,
    unsaved: Unsaved,
    blobs: S,
    strays: Strays,
    /// The operator's signed list, passed on unread (spec 6.5.6).
    /// 運営者の署名つきの一覧。読まずに渡す。
    directory: Vec<u8>,
}

impl PublicMailbox {
    /// A mailbox with no registrations and its blobs in memory.
    /// 登録のない預かり役。塊はメモリーに置く。
    pub fn new(onion: &str, settings: PublicSettings) -> Result<Self, Error> {
        Self::with_blobs(onion, settings, MemBlobs::default())
    }
}

impl<S: Blobs> PublicMailbox<S> {
    /// A mailbox with no registrations that keeps its blobs in `blobs`.
    /// `onion` is its own address, to which its challenges are bound.
    /// 登録のない預かり役。塊は `blobs` に置く。`onion` は自分のアドレスで、問題をこれに結び付ける。
    pub fn with_blobs(onion: &str, settings: PublicSettings, blobs: S) -> Result<Self, Error> {
        let mut key = [0u8; KEY_LEN];
        sc_crypto::fill(&mut key).map_err(|_| Error::Random)?;

        Ok(Self {
            onion: onion.to_owned(),
            settings,
            challenge_key: Secret::new(key),
            tenants: BTreeMap::new(),
            owners: BTreeMap::new(),
            used: BTreeMap::new(),
            rate: Rate::default(),
            next_seq: 0,
            seq_reserved: 0,
            swept: 0,
            changed: BTreeSet::new(),
            appended: Vec::new(),
            removed: Vec::new(),
            reserved_now: false,
            unsaved: Unsaved::default(),
            blobs,
            strays: Strays::default(),
            directory: Vec::new(),
        })
    }

    /// Sets the signed list handed to whoever asks. One that is too long
    /// is dropped: the apps would refuse it.
    /// 求められたら渡す署名つきの一覧を置く。長すぎるものは捨てる。アプリが受け取らないため。
    pub fn set_directory(&mut self, signed: Vec<u8>) {
        self.directory = if signed.len() <= DIRECTORY_MAX_BYTES {
            signed
        } else {
            Vec::new()
        };
    }

    /// Puts back a stored registration: its record, then the deposits
    /// journaled since. One with a journal counts as changed, so that the
    /// app writes the record again and removes the journal.
    /// 保存した登録を戻す。記録の後、追記された預け入れを適用する。追記があった登録は、
    /// 変更ありとして扱う。アプリは記録を書き直し、追記を消す。
    pub fn load_tenant(&mut self, record: &[u8], journal: &[Vec<u8>]) -> Result<TenantId, Error> {
        let mut tenant: Tenant = minicbor::decode(record).map_err(|_| Error::Malformed)?;
        if tenant.version != TENANT_VERSION || self.tenants.contains_key(&tenant.id) {
            return Err(Error::Malformed);
        }
        for entry in journal {
            tenant.replay(minicbor::decode(entry).map_err(|_| Error::Malformed)?);
        }
        if !journal.is_empty() {
            self.changed.insert(tenant.id);
        }

        let id = tenant.id;
        for (box_id, slot) in &tenant.boxes {
            // One registration per box, also for records someone tampered with.
            // 箱は 1 つの登録のもの。記録を書き換えられていても、そう扱う。
            if self.owners.insert(*box_id, id).is_some() {
                return Err(Error::Malformed);
            }
            let newest = slot.seqs().into_iter().max();
            self.next_seq = self.next_seq.max(newest.map_or(0, |seq| seq + 1));
        }
        self.tenants.insert(id, tenant);

        Ok(id)
    }

    /// After a restart: never hand out a blob number below `reserved` again.
    /// 再起動の後に呼ぶ。`reserved` より小さい塊の番号を、二度と使わない。
    pub fn skip_seqs(&mut self, reserved: u64) {
        self.next_seq = self.next_seq.max(reserved);
        self.seq_reserved = self.seq_reserved.max(reserved);
    }

    /// How many registrations there are. 登録の数。
    pub fn tenants(&self) -> usize {
        self.tenants.len()
    }

    /// How many boxes there are, over all registrations. 全ての登録を合わせた箱の数。
    pub fn boxes(&self) -> usize {
        self.owners.len()
    }

    /// The numbers of every blob the state refers to; anything else in the
    /// blob keeper is left over from a crash.
    /// 状態が指している塊の番号の全部。保管場所にそれ以外があれば、異常終了の残り。
    pub fn stored_seqs(&self) -> Vec<u64> {
        self.tenants.values().flat_map(Tenant::seqs).collect()
    }

    /// What changed since the last call. Store it, then call
    /// [`Self::settle`].
    /// 前回の呼び出しから変わったもの。保存してから、`settle` を呼ぶ。
    pub fn take_changes(&mut self) -> Changes {
        let changed = std::mem::take(&mut self.changed);
        let mut appended = std::mem::take(&mut self.appended);
        // A record written again holds the deposit; a registration that is
        // gone has no journal.
        // 書き直す記録には、預け入れが入っている。なくなった登録には、追記がない。
        appended.retain(|(id, _)| !changed.contains(id) && self.tenants.contains_key(id));
        let saved: Vec<(TenantId, Vec<u8>)> = changed
            .into_iter()
            .filter_map(|id| self.record(id))
            .collect();
        let removed = std::mem::take(&mut self.removed);
        let reserved = std::mem::take(&mut self.reserved_now);
        let handed = saved.iter().chain(&appended).map(|(id, _)| *id);
        self.unsaved.handed.extend(handed);
        self.unsaved.handed.extend(&removed);
        self.unsaved.reserved |= reserved;

        Changes {
            saved,
            appended,
            removed,
            seq_reserved: reserved.then_some(self.seq_reserved),
        }
    }

    /// The record of `id` to store, under a new journal number: the entries
    /// journaled so far are in it.
    /// 保存する `id` の記録。追記の番号を新しくする。これまでの追記は、記録に入っている。
    fn record(&mut self, id: TenantId) -> Option<(TenantId, Vec<u8>)> {
        let tenant = self.tenants.get_mut(&id)?;
        tenant.journal += 1;
        let bytes = minicbor::to_vec(&*tenant).expect("writing to a Vec cannot fail");

        Some((id, bytes))
    }

    /// Tells the state whether the app stored what [`Self::take_changes`]
    /// gave it. After a failure, everything since the last success is taken
    /// back, so the state and the store agree; refuse the caller.
    /// `take_changes` が渡したものを、アプリが保存できたかを伝える。失敗なら、最後の成功より
    /// 後の変更を全て取り消し、状態を保存の内容に合わせる。相手には断ること。
    pub fn settle(&mut self, save: Save) {
        let unsaved = std::mem::take(&mut self.unsaved);
        if save == Save::Failed {
            self.take_back(unsaved);
        }
    }

    /// Remembers the registration `id` as it is, before its first change
    /// since the app last stored.
    /// アプリの最後の保存より後の、最初の変更の前に、登録 `id` の今の内容を覚えておく。
    fn touch(&mut self, id: TenantId) {
        let before = self.unsaved.before.entry(id);
        before.or_insert_with(|| self.tenants.get(&id).cloned());
    }

    fn take_back(&mut self, unsaved: Unsaved) {
        // Blobs deleted meanwhile stay deleted: their owner had fetched or
        // dropped them, or they were too old.
        // その間に消した塊は、消えたまま。持ち主が受け取ったか手放したもの、または期限切れ。
        self.drop_blobs(&unsaved.seqs);
        for nonce in &unsaved.nonces {
            self.used.remove(nonce);
        }

        // All boxes leave before any returns: one may have changed hands.
        // 箱は、全て外してから戻す。持ち主が替わった箱があるかもしれない。
        for id in unsaved.before.keys() {
            let boxes = self.tenants.remove(id).map(|tenant| tenant.boxes);
            for box_id in boxes.unwrap_or_default().keys() {
                self.owners.remove(box_id);
            }
        }
        let mut again = unsaved.handed;
        again.extend(unsaved.before.keys().copied());
        for (id, tenant) in unsaved.before {
            let Some(tenant) = tenant else {
                continue;
            };
            for box_id in tenant.boxes.keys() {
                self.owners.insert(*box_id, id);
            }
            self.tenants.insert(id, tenant);
        }

        // The store may hold a part of what failed: all of it goes out again.
        // 失敗した保存の一部は、書かれているかもしれない。全てを、もう一度渡す。
        self.removed.retain(|id| !again.contains(id));
        self.appended.retain(|(id, _)| !again.contains(id));
        for id in again {
            if self.tenants.contains_key(&id) {
                self.changed.insert(id);
                continue;
            }
            self.changed.remove(&id);
            self.removed.push(id);
        }
        self.reserved_now |= unsaved.reserved;
    }

    /// Handles one request. 要求を 1 つ処理する。
    pub fn handle(&mut self, now: u64, load: Load, request: &[u8]) -> Handled {
        if now.saturating_sub(self.swept) >= SWEEP_EVERY_SECS {
            self.sweep(now);
        }

        let mut deposit_for = None;
        let reply = match Request::from_bytes(request) {
            Ok(request) => self.apply(now, load, &request, &mut deposit_for),
            Err(_) => Reply::Refused(Refusal::Malformed),
        };

        Handled {
            reply: reply.to_bytes(),
            deposit_for,
        }
    }

    fn apply(
        &mut self,
        now: u64,
        load: Load,
        request: &Request,
        deposit_for: &mut Option<TenantId>,
    ) -> Reply {
        match &request.op {
            Op::RegHello => self.challenge(now, load),
            Op::Directory => Reply::Directory(self.directory.clone()),
            Op::Register {
                challenge,
                solution,
                mrk,
            } => self.register(now, load, challenge, solution, mrk),
            Op::Put { id, blob } => {
                let (reply, tenant) = self.put(now, load, id, blob);
                *deposit_for = tenant;
                reply
            }
            // A public mailbox has no pairing and no deposit keys (spec 6.4).
            // 公開の預かり役には、組み合わせも預け入れ用の鍵もない。
            Op::Pair { .. } | Op::AuthAdd { .. } | Op::AuthDel { .. } => {
                Reply::Refused(Refusal::Malformed)
            }
            _ => self.apply_owner(now, request),
        }
    }

    // ---- registration ----

    fn has_room(&self, load: Load) -> bool {
        load.disk_percent < DISK_REGISTER_PERCENT && self.tenants.len() < self.settings.tenants_max
    }

    /// Answers `REG_HELLO`. Nothing is stored: the challenge carries its own
    /// expiry and effort under a MAC.
    /// `REG_HELLO` に答える。何も保存しない。問題そのものに、期限と effort を MAC 付きで入れる。
    fn challenge(&mut self, now: u64, load: Load) -> Reply {
        if !self.has_room(load) {
            return Reply::Refused(Refusal::NoRoom);
        }
        let mut nonce = [0u8; NONCE_LEN];
        if sc_crypto::fill(&mut nonce).is_err() {
            return Reply::Refused(Refusal::NoRoom);
        }

        let effort = self.effort_now(now, load);
        let expires = now + CHALLENGE_TTL_SECS;
        let mut challenge = Vec::with_capacity(CHALLENGE_LEN);
        challenge.extend_from_slice(&expires.to_be_bytes());
        challenge.extend_from_slice(&effort.to_be_bytes());
        challenge.extend_from_slice(&nonce);
        let tag = sc_crypto::mac(&self.challenge_key, &[self.onion.as_bytes(), &challenge]);
        challenge.extend_from_slice(&tag);

        Reply::Challenge { challenge, effort }
    }

    /// The effort to ask for now (see `REGS_PER_STEP`). 今求める effort。
    fn effort_now(&mut self, now: u64, load: Load) -> u32 {
        let by_rate = self.rate.recent(now) / REGS_PER_STEP;
        let steps = (by_rate + self.fill_steps(load)).min(EFFORT_STEPS_MAX);
        let effort = self.settings.effort.max(1).saturating_mul(1 << steps);

        effort.min(REG_EFFORT_MAX)
    }

    /// 0 to 3: how many of the marks half, three quarters and seven eighths
    /// the fullest of registrations, boxes and disk has passed.
    /// 0〜3。登録、箱、ディスクのうち最も埋まっているものが、半分、4 分の 3、8 分の 7 の
    /// いくつを超えたか。
    fn fill_steps(&self, load: Load) -> u32 {
        let fills = [
            (self.tenants.len(), self.settings.tenants_max),
            (self.owners.len(), self.settings.boxes_max),
            (
                usize::from(load.disk_percent),
                usize::from(DISK_REGISTER_PERCENT),
            ),
        ];
        let steps_of = |(used, limit): (usize, usize)| {
            let marks = [(1, 2), (3, 4), (7, 8)];
            let passed = |(over, under): &(usize, usize)| used * under >= limit * over;

            marks.iter().filter(|mark| passed(mark)).count() as u32
        };

        fills.into_iter().map(steps_of).max().unwrap_or(0)
    }

    /// The expiry, effort and nonce of a challenge this mailbox made since
    /// its last start.
    /// この預かり役が、今回の起動の後に作った問題の、期限、effort、ノンス。
    fn read_challenge(&self, challenge: &[u8]) -> Option<(u64, u32, [u8; NONCE_LEN])> {
        if challenge.len() != CHALLENGE_LEN {
            return None;
        }
        let (body, tag) = challenge.split_at(NONCE_END);
        if !sc_crypto::mac_matches(&self.challenge_key, &[self.onion.as_bytes(), body], tag) {
            return None;
        }

        let expires = u64::from_be_bytes(body[..EXPIRES_END].try_into().ok()?);
        let effort = u32::from_be_bytes(body[EXPIRES_END..EFFORT_END].try_into().ok()?);
        let nonce = body[EFFORT_END..].try_into().ok()?;

        Some((expires, effort, nonce))
    }

    fn register(
        &mut self,
        now: u64,
        load: Load,
        challenge: &[u8],
        solution: &[u8],
        mrk: &[u8; KEY_LEN],
    ) -> Reply {
        if !self.has_room(load) {
            return Reply::Refused(Refusal::NoRoom);
        }
        // Cheapest first: lengths, MAC, expiry, reuse; the puzzle last.
        // 軽いものから確かめる。長さ、MAC、期限、再利用。問題の検算は最後。
        if solution.len() != PUZZLE_SOLUTION_LEN {
            return Reply::Refused(Refusal::BadPuzzle);
        }
        let Some((expires, effort, nonce)) = self.read_challenge(challenge) else {
            return Reply::Refused(Refusal::BadPuzzle);
        };
        if expires <= now || self.used.contains_key(&nonce) {
            return Reply::Refused(Refusal::BadPuzzle);
        }
        if !Puzzle::new(&self.onion, challenge, effort).verify(solution) {
            return Reply::Refused(Refusal::BadPuzzle);
        }
        let Ok(id) = self.fresh_tenant_id() else {
            return Reply::Refused(Refusal::NoRoom);
        };

        // One registration per challenge. 問題 1 つで登録は 1 つ。
        self.used.retain(|_, expires| *expires > now);
        self.used.insert(nonce, expires);
        self.unsaved.nonces.push(nonce);
        self.rate.note(now);
        let tenant = Tenant {
            version: TENANT_VERSION,
            id,
            mrk: *mrk,
            counter: 0,
            seen: now,
            boxes: BTreeMap::new(),
            journal: 0,
        };
        self.touch(id);
        self.tenants.insert(id, tenant);
        self.changed.insert(id);

        Reply::Registered(id)
    }

    fn fresh_tenant_id(&self) -> Result<TenantId, Error> {
        loop {
            let mut id = [0u8; TENANT_ID_LEN];
            sc_crypto::fill(&mut id).map_err(|_| Error::Random)?;
            if !self.tenants.contains_key(&TenantId(id)) {
                return Ok(TenantId(id));
            }
        }
    }

    // ---- deposits ----

    fn put(&mut self, now: u64, load: Load, id: &BoxId, blob: &[u8]) -> (Reply, Option<TenantId>) {
        let refused = |why| (Reply::Refused(why), None);
        if !is_blob_size(blob.len()) {
            return refused(Refusal::BadBlob);
        }
        // Before the box is looked up: the answer is the same for any box.
        // 箱を調べる前に断る。どの箱でも同じ応答になる。
        if load.disk_percent >= DISK_DEPOSIT_PERCENT {
            return refused(Refusal::NoRoom);
        }
        // A box that is not registered: answered like a deposit that was
        // taken. A refusal would tell how far ahead its owner registered
        // and when it last came (spec 6.4). The blob is held for a while,
        // then dropped.
        // 登録のない箱。受け取ったときと同じ応答をする。断ると、持ち主が何日先まで登録したか、
        // 最後にいつ来たかが分かる（仕様 6.4）。塊は、しばらく持ってから捨てる。
        let Some(owner) = self.box_owner(now, id) else {
            self.strays.hold(now, *id, blob);
            return (Reply::Done, None);
        };

        self.keep(now, owner, id, blob)
    }

    /// The registration that takes deposits into box `id` now.
    /// 今、箱 `id` への預け入れを受け取る登録。
    fn box_owner(&mut self, now: u64, id: &BoxId) -> Option<TenantId> {
        let owner = self.owners.get(id).copied()?;
        if self.tenants.get(&owner)?.is_idle(now) {
            return None;
        }
        // Lapsed boxes and blobs past their 7 days go first: they no longer count.
        // 期限の切れた箱と、7 日を過ぎた塊を先に捨てる。容量には数えない。
        self.tidy(owner, now);
        let boxes = &self.tenants.get(&owner)?.boxes;

        boxes.contains_key(id).then_some(owner)
    }

    /// Stores `blob` in box `id` of the registration `owner`.
    /// 登録 `owner` の箱 `id` に、`blob` を保管する。
    fn keep(
        &mut self,
        now: u64,
        owner: TenantId,
        id: &BoxId,
        blob: &[u8],
    ) -> (Reply, Option<TenantId>) {
        let refused = |why| (Reply::Refused(why), None);
        let Some(tenant) = self.tenants.get_mut(&owner) else {
            return (Reply::Done, None);
        };
        let Some(slot) = tenant.boxes.get(id) else {
            return (Reply::Done, None);
        };
        let size = blob.len();
        if slot.used() + size > BOX_QUOTA_BYTES || tenant.used() + size > TENANT_QUOTA_BYTES {
            return refused(Refusal::Full);
        }

        let seq = self.next_seq;
        if self.blobs.put(seq, blob).is_err() {
            return refused(Refusal::Full);
        }
        self.unsaved.seqs.push(seq);
        self.next_seq += 1;
        if self.next_seq > self.seq_reserved {
            self.seq_reserved = self.next_seq + SEQ_RESERVE;
            self.reserved_now = true;
        }
        let journal = tenant.journal;
        self.touch(owner);
        let tenant = self.tenants.get_mut(&owner);
        if let Some(slot) = tenant.and_then(|tenant| tenant.boxes.get_mut(id)) {
            slot.note(seq, now, blob.len());
        }
        // The record is not written again for a deposit alone: near the
        // quota it is hundreds of times as long as this entry.
        // 預け入れだけでは、記録を書き直さない。上限の近くでは、記録はこの追記の数百倍長い。
        if !self.changed.contains(&owner) {
            let deposit = Deposit {
                journal,
                box_id: *id,
                blob: Stored {
                    seq,
                    stored_at: now,
                    len: blob.len() as u32,
                },
            };
            let entry = minicbor::to_vec(&deposit).expect("writing to a Vec cannot fail");
            self.appended.push((owner, entry));
        }

        (Reply::Done, Some(owner))
    }

    // ---- owner operations ----

    fn apply_owner(&mut self, now: u64, request: &Request) -> Reply {
        let Some(id) = self.accept_owner(now, request) else {
            return Reply::Refused(Refusal::NotOwner);
        };
        self.tidy(id, now);

        match &request.op {
            Op::BoxAdd { ids } => self.box_add(id, now, ids),
            Op::BoxDel { ids } => self.box_del(id, ids),
            Op::List { ids } | Op::Wait { ids, .. } => Reply::Listed(self.waiting(&id, ids)),
            Op::Get { id: box_id, seq } => self.get(id, box_id, *seq),
            Op::Ack { id: box_id, seqs } => self.ack(id, box_id, seqs),
            Op::Unregister => {
                self.remove_tenant(id);
                Reply::Done
            }
            _ => Reply::Refused(Refusal::Malformed),
        }
    }

    /// Checks the MAC and that the counter moved forward, then stores the
    /// counter and the time. An unknown registration costs the same MAC, so
    /// the time to refuse does not tell whether a number exists.
    /// MAC を確かめ、番号が進んでいることを確かめてから、番号と時刻を保存する。登録のない番号
    /// でも同じ MAC を計算する。断るまでの時間から、番号があるかどうかが分からないようにする。
    fn accept_owner(&mut self, now: u64, request: &Request) -> Option<TenantId> {
        let id = request.tenant()?;
        let Some(tenant) = self.tenants.get_mut(&id) else {
            let _ = request.owner_counter(&self.challenge_key);
            return None;
        };
        if tenant.is_idle(now) {
            self.remove_tenant(id);
            return None;
        }

        let counter = request.owner_counter(&Secret::new(tenant.mrk))?;
        if counter <= tenant.counter {
            return None;
        }
        self.touch(id);
        let tenant = self.tenants.get_mut(&id)?;
        tenant.counter = counter;
        tenant.seen = now;
        self.changed.insert(id);

        Some(id)
    }

    /// Drops this registration's lapsed boxes and old blobs.
    /// この登録の、期限の切れた箱と古い塊を捨てる。
    fn tidy(&mut self, id: TenantId, now: u64) {
        let is_stale = |slot: &Slot| slot.expires <= now || slot.has_old(now);
        let tenant = self.tenants.get(&id);
        if !tenant.is_some_and(|tenant| tenant.boxes.values().any(is_stale)) {
            return;
        }
        self.touch(id);
        let Some(tenant) = self.tenants.get_mut(&id) else {
            return;
        };
        let mut gone = Vec::new();
        for (box_id, slot) in &mut tenant.boxes {
            gone.extend(slot.expire(now));
            if slot.expires <= now {
                gone.extend(slot.seqs());
                self.owners.remove(box_id);
            }
        }
        tenant.boxes.retain(|_, slot| slot.expires > now);
        self.changed.insert(id);
        self.drop_blobs(&gone);
    }

    fn box_add(&mut self, id: TenantId, now: u64, ids: &[BoxId]) -> Reply {
        let Some(tenant) = self.tenants.get_mut(&id) else {
            return Reply::Refused(Refusal::NotOwner);
        };
        // A box that another registration holds is passed over without a
        // word: saying so would tell that the number is in use here.
        // ほかの登録が持つ箱は、黙って飛ばす。断ると、その番号がここで使われていると分かる。
        let fresh: BTreeSet<BoxId> = ids
            .iter()
            .filter(|box_id| !self.owners.contains_key(box_id))
            .copied()
            .collect();
        if tenant.boxes.len() + fresh.len() > TENANT_BOXES_MAX {
            return Reply::Refused(Refusal::TooMany);
        }
        if self.owners.len() + fresh.len() > self.settings.boxes_max {
            return Reply::Refused(Refusal::NoRoom);
        }

        let expires = now + BOX_TTL_SECS;
        for box_id in ids {
            if let Some(slot) = tenant.boxes.get_mut(box_id) {
                slot.expires = expires;
            }
        }
        for box_id in &fresh {
            self.owners.insert(*box_id, id);
            tenant.boxes.entry(*box_id).or_default().expires = expires;
        }
        // What was deposited a moment before the box was registered.
        // 箱を登録する少し前に預けられたもの。
        for box_id in &fresh {
            for blob in self.strays.claim(now, box_id) {
                self.keep(now, id, box_id, &blob);
            }
        }

        Reply::Done
    }

    fn box_del(&mut self, id: TenantId, ids: &[BoxId]) -> Reply {
        let Some(tenant) = self.tenants.get_mut(&id) else {
            return Reply::Refused(Refusal::NotOwner);
        };
        let mut gone = Vec::new();
        for box_id in ids {
            let Some(slot) = tenant.boxes.remove(box_id) else {
                continue;
            };
            gone.extend(slot.seqs());
            self.owners.remove(box_id);
        }
        self.drop_blobs(&gone);

        Reply::Done
    }

    /// Blob numbers per box, in the order asked; boxes of other
    /// registrations read as empty. For the app that serves a `Wait` it has
    /// already let through.
    /// 箱ごとの塊の番号。問い合わせた順。ほかの登録の箱は、空に見える。受け付け済みの `Wait`
    /// に答えるアプリが使う。
    pub fn waiting(&self, id: &TenantId, ids: &[BoxId]) -> Vec<Vec<u64>> {
        let boxes = self.tenants.get(id).map(|tenant| &tenant.boxes);
        let seqs_of = |box_id: &BoxId| {
            let slot = boxes.and_then(|boxes| boxes.get(box_id));

            slot.map_or(Vec::new(), Slot::seqs)
        };

        ids.iter().map(seqs_of).collect()
    }

    fn get(&mut self, id: TenantId, box_id: &BoxId, seq: u64) -> Reply {
        let slot = self
            .tenants
            .get_mut(&id)
            .and_then(|tenant| tenant.boxes.get_mut(box_id));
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

    fn ack(&mut self, id: TenantId, box_id: &BoxId, seqs: &[u64]) -> Reply {
        let slot = self
            .tenants
            .get_mut(&id)
            .and_then(|tenant| tenant.boxes.get_mut(box_id));
        let removed = slot.map_or(Vec::new(), |slot| slot.remove(seqs));
        self.drop_blobs(&removed);

        Reply::Done
    }

    // ---- expiry ----

    /// Removes registrations whose owner stayed away for 37 days, lapsed
    /// boxes and blobs older than 7 days. Also runs from [`Self::handle`];
    /// the app calls it when no request comes.
    /// 持ち主が 37 日来なかった登録、期限の切れた箱、7 日を過ぎた塊を消す。`handle` からも
    /// 動く。要求が来ない間は、アプリが呼ぶ。
    pub fn sweep(&mut self, now: u64) {
        self.swept = now;
        self.used.retain(|_, expires| *expires > now);

        let ids: Vec<TenantId> = self.tenants.keys().copied().collect();
        for id in ids {
            let idle = self
                .tenants
                .get(&id)
                .is_some_and(|tenant| tenant.is_idle(now));
            match idle {
                true => self.remove_tenant(id),
                false => self.tidy(id, now),
            }
        }
    }

    fn remove_tenant(&mut self, id: TenantId) {
        self.touch(id);
        let Some(tenant) = self.tenants.remove(&id) else {
            return;
        };
        for box_id in tenant.boxes.keys() {
            self.owners.remove(box_id);
        }
        self.drop_blobs(&tenant.seqs());
        self.changed.remove(&id);
        self.removed.push(id);
    }

    fn drop_blobs(&mut self, seqs: &[u64]) {
        for seq in seqs {
            self.blobs.delete(*seq);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The record as it was written before there were journals.
    /// 追記ができる前に書かれた形の記録。
    #[derive(Encode)]
    #[cbor(map)]
    struct OldTenant {
        #[n(1)]
        version: u64,
        #[n(2)]
        id: TenantId,
        #[cbor(n(3), with = "minicbor::bytes")]
        mrk: [u8; KEY_LEN],
        #[n(4)]
        counter: u64,
        #[n(5)]
        seen: u64,
        #[n(6)]
        boxes: BTreeMap<BoxId, Slot>,
    }

    #[test]
    fn a_record_written_before_there_were_journals_is_read() {
        let old = OldTenant {
            version: TENANT_VERSION,
            id: TenantId([3; TENANT_ID_LEN]),
            mrk: [5; KEY_LEN],
            counter: 4,
            seen: 9,
            boxes: BTreeMap::from([(BoxId([1; 32]), Slot::default())]),
        };
        let record = minicbor::to_vec(&old).unwrap();
        let mut mailbox = PublicMailbox::new("m.onion", PublicSettings::default()).unwrap();

        assert_eq!(mailbox.load_tenant(&record, &[]), Ok(old.id));
        assert_eq!(mailbox.boxes(), 1);
    }
}
