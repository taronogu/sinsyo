//! UniFFI bindings for Kotlin and Swift.
//!
//! One object, [`App`], moves through three phases:
//!
//! ```text
//!  Fresh ──create──▶ Open ──lock──▶ Locked ──unlock──▶ Open
//!    ▲                 │                │
//!    └──── wipe, panic PIN, 10 wrong passcodes, clock rollback, idle too long
//! ```
//!
//! `create`, `unlock`, `pair_mailbox` and `sync_now` block while they use the
//! network; call them off the UI thread.
//! `create`、`unlock`、`pair_mailbox`、`sync_now` はネットワークを使う間ブロックする。
//! 画面のスレッド以外から呼ぶこと。

// The engine's futures over the Tor client nest deeper than the
// compiler's default allows when it computes their size.
// Tor のクライアントを使う窓口の future は入れ子が深く、大きさを計算するときに、
// コンパイラの既定の上限を超える。
#![recursion_limit = "256"]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use sc_crypto::PwCost;
use sc_engine::{
    Away, Core, Engine, Event, Inbox, LinkState, Listener, MessageState, Outbound, SendTiming,
    TorNet, Tuning,
};
use sc_store::{Platform, PlatformError, Setup};
use sc_tor::{Detour, Tor, TorDirs, Way};
use tokio::runtime::Runtime;
use tokio::sync::Notify;

mod bridge;
mod keeper;
mod keys;
mod local;
mod more;
mod public;
mod sound;

pub use bridge::{BridgeHelper, BridgeRunner, BridgeTransport};
pub use keeper::{KeeperReach, KeeperStatus};
pub use keys::*;
pub use local::*;
pub use more::*;
pub use sound::*;

uniffi::setup_scaffolding!();

const STORE_DIR: &str = "store";
const TOR_STATE_DIR: &str = "tor-state";
const TOR_CACHE_DIR: &str = "tor-cache";
// Where Tor records its onion services, inside its state directory.
// Tor が、状態のフォルダーの中でオニオンサービスを記録する場所。
const TOR_SERVICES_DIR: &str = "hss";
// App-private storage on Android does not match the ownership rules Arti
// checks for on desktop systems.
// Android のアプリ専用の保存領域は、Arti が PC で確かめる所有者の規則に合わない。
#[cfg(target_os = "android")]
const TOR_PLATFORM_CONFIG: &str = "[storage.permissions]\ndangerously_trust_everyone = true\n";
#[cfg(not(target_os = "android"))]
const TOR_PLATFORM_CONFIG: &str = "";
const BOOTSTRAP_MAX: Duration = Duration::from_secs(300);
// Where Tor is not blocked, the first relay answers a direct connection in a
// few seconds. After this long without an answer, Snowflake is used.
// Tor が塞がれていなければ、直接の接続には数秒で最初の中継が応答する。これだけ待っても
// 応答がなければ、Snowflake を使う。
const DIRECT_PATIENCE: Duration = Duration::from_secs(20);
// Stored in place of bridge lines by a user who connects directly and has
// turned the switch to Snowflake off.
// 直接つなぎ、Snowflake への切り替えを切った利用者の場合に、ブリッジの行の代わりに保存する。
const DIRECT_ONLY: &str = "direct-only";

/// What went wrong, in terms the screens can act on. 画面が対処できる形の失敗。
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum AppError {
    /// Wrong passcode. パスコードが違う。
    #[error("wrong passcode")]
    WrongPasscode {
        /// Attempts left before everything is erased. 全削除までの残り回数。
        left: u32,
    },
    /// Too soon after wrong passcodes; nothing was checked or counted.
    /// 誤りの直後で、まだ試せない。照合も、回数の加算もしていない。
    #[error("wait")]
    Wait {
        /// Seconds until the next attempt. 次に試せるまでの秒数。
        secs: u64,
    },
    /// Everything was erased: show the first-run screen and say nothing.
    /// 全て消去した。初回の画面を出し、何も表示しない。
    #[error("erased")]
    Wiped,
    /// Input is out of range or malformed. 入力が範囲外、または形式が違う。
    #[error("invalid input")]
    Invalid,
    /// Tor, the peer or the mailbox could not be reached. Tor、相手、預かり役に接続できない。
    #[error("network failed")]
    Network,
    /// The key exchange stopped; start again with a new passcode.
    /// 鍵交換が止まった。新しいパスコードでやり直す。
    #[error("key exchange failed")]
    Exchange,
    /// Not open, or no such contact. 開いていない、または連絡先がない。
    #[error("not available")]
    NotAvailable,
    /// The OS keystore or storage failed. OS の鍵保管庫または保存の失敗。
    #[error("device storage failed")]
    Device,
    /// The invitation's time has passed. 招待の期限が過ぎている。
    #[error("expired")]
    Expired,
    /// The contact cannot be sent to yet. まだこの相手には送れない。
    #[error("not ready")]
    NotReady,
    /// Local mode: the device's clock points too far back; nothing was
    /// opened or erased (spec 18.2).
    /// ローカルモードで、端末の時計が戻りすぎている。何も開かず、何も消していない。
    #[error("clock error")]
    Clock,
    /// The mailbox's pairing code was used before: reset the mailbox (spec 6.2).
    /// 預かり役のペアリングは使用済み。預かり役を初期化する。
    #[error("pairing used")]
    NoPairing,
    /// A newer version of the app made what was read: update this app
    /// (spec 10).
    /// 読んだものは、新しい版のアプリが作ったもの。このアプリを更新する（仕様 10）。
    #[error("made by a newer version")]
    Newer,
}

impl From<sc_engine::Error> for AppError {
    fn from(error: sc_engine::Error) -> Self {
        match error {
            sc_engine::Error::Store(error) => error.into(),
            sc_engine::Error::Kx(_) => Self::Exchange,
            sc_engine::Error::Tor(_) | sc_engine::Error::Mailbox => Self::Network,
            // The watcher makes it, and shows it in `activity`. 見張りが作り、`activity` に出す。
            sc_engine::Error::NotOwner => Self::Network,
            // The screens asked for it: no error of its own. 画面が求めたこと。専用のエラーは設けない。
            sc_engine::Error::GivenUp => Self::Network,
            sc_engine::Error::NoPairing => Self::NoPairing,
            sc_engine::Error::NotFound | sc_engine::Error::Stopped => Self::NotAvailable,
            sc_engine::Error::Invalid => Self::Invalid,
            sc_engine::Error::Random => Self::Device,
            sc_engine::Error::Expired => Self::Expired,
            sc_engine::Error::NotReady => Self::NotReady,
            sc_engine::Error::Mode => Self::NotAvailable,
            sc_engine::Error::Newer => Self::Newer,
        }
    }
}

impl From<sc_store::Error> for AppError {
    fn from(error: sc_store::Error) -> Self {
        match error {
            sc_store::Error::WrongPasscode { left } => Self::WrongPasscode { left },
            sc_store::Error::Wait { secs } => Self::Wait { secs },
            sc_store::Error::Wiped => Self::Wiped,
            sc_store::Error::Invalid | sc_store::Error::SamePin => Self::Invalid,
            sc_store::Error::Missing => Self::NotAvailable,
            sc_store::Error::Clock => Self::Clock,
            sc_store::Error::Platform | sc_store::Error::Io | sc_store::Error::Corrupt => {
                Self::Device
            }
        }
    }
}

/// The OS keystore, implemented by the app (spec 7). OS の鍵保管庫。アプリ側で実装する。
#[uniffi::export(callback_interface)]
pub trait Keystore: Send + Sync {
    /// Wraps bytes with the hardware key; `None` on failure. ハードウェアの鍵で包む。失敗なら `None`。
    fn seal(&self, plain: Vec<u8>) -> Option<Vec<u8>>;
    /// Reverses `seal`; `None` on failure. `seal` の逆。失敗なら `None`。
    fn unseal(&self, sealed: Vec<u8>) -> Option<Vec<u8>>;
    /// Wrong-passcode count; `None` on failure. 誤り回数。失敗なら `None`。
    fn fail_count(&self) -> Option<u32>;
    /// Stores the count durably; false on failure. 回数を確実に保存する。失敗なら偽。
    fn set_fail_count(&self, count: u32) -> bool;
    /// Deletes the hardware key and the count. ハードウェアの鍵と回数を消す。
    fn destroy(&self);
}

/// What changed. 変わったこと。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Change {
    /// The contact list. 連絡先の一覧。
    Contacts,
    /// The chat with `contact`. `contact` とのトーク。
    Chat,
    /// A direct link to `contact` came up. `contact` と直接つながった。
    LinkUp,
    /// The direct link went down. 直接の接続が切れた。
    LinkDown,
    /// What the core is busy with changed; see [`App::activity`].
    /// 共通部品が今していることが変わった。
    Activity,
    /// An exchange over Tor moved on; see [`App::enrol`].
    /// Tor の上の交換が進んだ。
    Enrol,
}

/// What a direct connection does when no relay answers.
/// 直接の接続で、中継が応答しないときの動作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Fallback {
    /// Switch to Snowflake. Snowflake に切り替える。
    Snowflake,
    /// Keep trying directly. 直接のまま試し続ける。
    Never,
}

/// Collecting what waits at my mailboxes. 自分の預かり役からの受け取り。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum InboxState {
    /// A mailbox answers, and does not know this registration any more.
    /// 預かり役は応答するが、この登録をもう知らない。
    Lost,
    /// A mailbox is not reached; it is tried again. 預かり役に届かない。試し直している。
    Down,
    /// Connecting to a mailbox. 預かり役に接続している。
    Connecting,
    /// Fetching what has arrived. 届いたものを取り出している。
    Collecting,
    /// Everything is fetched. 全て受け取った。
    Watching,
    /// No mailbox. 預かり役を持っていない。
    NoMailbox,
}

/// Messages on their way to a contact. 連絡先へ送る途中のメッセージ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OutboundState {
    /// Nothing waits. 送出待ちはない。
    Idle,
    /// Connecting to the contact's mailbox. 相手の預かり役に接続している。
    Connecting,
    /// Handing over to the mailbox. 預かり役に預けている。
    Depositing,
    /// Waiting for the direct link; the contact has no mailbox.
    /// 直接つながるのを待っている。相手は預かり役を持たない。
    NeedsLink,
    /// Waiting for the delay the user chose; see `held_until`.
    /// 利用者が選んだ時間差を待っている。`held_until` を参照。
    Held,
    /// The contact's mailboxes were not reached; tried again later.
    /// 相手の預かり役に届かなかった。後で試し直す。
    Down,
}

/// The direct link to a contact. 連絡先との直接の接続。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LinkPhase {
    /// Not tried. 試していない。
    Closed,
    /// Waiting for the contact to connect. 相手の接続を待っている。
    Waiting,
    /// Connecting to the contact. 相手に接続している。
    Dialing,
    /// Connected. つながっている。
    Up,
}

/// How a message reaches a contact while no link is up.
/// 直接の接続がない間、メッセージが連絡先に届く経路。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AwayPath {
    /// A mailbox of the contact takes it. 相手の預かり役が受け取る。
    Mailbox,
    /// It waits on this device for a link. 接続ができるまで、この端末で待つ。
    LinkOnly,
}

/// What the core is busy with. 共通部品が今していること。
#[derive(Debug, Clone, uniffi::Record)]
pub struct ActivityRow {
    /// Incoming. 受け取り。
    pub inbox: InboxState,
    /// Outgoing to the contact asked about. 尋ねた連絡先への送出。
    pub outbound: OutboundState,
    /// When the next held message leaves (trusted UTC seconds); 0 if none is
    /// held.
    /// 時間差で待っている次のメッセージが出る時刻（信頼できる時刻の通算秒）。なければ 0。
    pub held_until: u64,
    /// The link to that contact. その連絡先との直接の接続。
    pub link: LinkPhase,
    /// The way to that contact without a link. 接続がないときの、その連絡先への経路。
    pub away: AwayPath,
    /// Something the user wrote is still on this device, for whichever
    /// contact; the same whatever `contact` is asked about.
    /// 利用者が書いたものが、まだこの端末にある（どの連絡先宛てでも）。どの `contact` を
    /// 尋ねても同じ。
    pub unsent: bool,
}

/// Receives changes on a background thread. 変化を、裏のスレッドで受け取る。
#[uniffi::export(callback_interface)]
pub trait ChangeListener: Send + Sync {
    /// `contact` is 0 for `Contacts`. `Contacts` のとき `contact` は 0。
    fn on_change(&self, change: Change, contact: i64);
}

/// Where the app stands. アプリの段階。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Phase {
    /// Nothing stored: show first-run setup. 何も保存されていない。初回設定を出す。
    Fresh,
    /// Stored but locked: ask for the passcode. 施錠中。パスコードを求める。
    Locked,
    /// Unlocked and connected. 解錠して接続済み。
    Open,
    /// Set up as a mailbox only (spec 6.1): no passcode, no contacts.
    /// 預かり専用として設定済み。パスコードも連絡先もない。
    Keeper,
}

/// One row of the contact list. 連絡先の一覧の 1 行。
#[derive(Debug, Clone, uniffi::Record)]
pub struct ContactRow {
    /// Contact id. 連絡先の番号。
    pub id: i64,
    /// Local name. この端末での呼び名。
    pub label: String,
    /// Fingerprint such as `a3f9:07c2`. 指紋。
    pub fingerprint: String,
    /// Four emoji indices, 0 to 63. 絵記号の番号 4 つ。
    pub sas: Vec<u8>,
    /// Unread messages. 未読の数。
    pub unread: u32,
    /// False while waiting for the peer's first message. 相手の最初の 1 通を待つ間は偽。
    pub can_send: bool,
    /// How far the keys were checked (spec 14.1). 確認の段階。
    pub verify: VerifyLevel,
    /// False until the emoji of an introduced contact exist. 紹介で登録した連絡先の絵記号ができるまで偽。
    pub sas_ready: bool,
    /// Nothing from this contact can be read any more: enrol again (spec 8.1).
    /// この相手からのものは、もう読めない。登録し直す。
    pub receive_broken: bool,
    /// The contact uses a newer version: update this app (spec 10).
    /// 相手の版が新しい。このアプリを更新する。
    pub peer_newer: bool,
}

/// What changed about a member of a group, as a line in its chat (spec 15).
/// グループのメンバーについて変わったこと。トークの行として出る。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GroupNotice {
    Added,
    Removed,
    Left,
    /// The creator's introduction led to another contact; the seat was kept.
    /// 作成者の紹介が別の連絡先に行き着いた。席は変えていない。
    Conflict,
}

/// Delivery state of a message (spec 17). 受領の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Delivery {
    /// Outgoing, still on this device. 送信: 待機。
    Waiting,
    /// Outgoing, left the device. 送信: 送出済み。
    Sent,
    /// Outgoing, on the peer's device. 送信: 届いた。
    Delivered,
    /// Outgoing, shown to the peer. 送信: 既読。
    Read,
    /// Incoming, not shown yet. 受信: 未読。
    Unread,
    /// Incoming, shown. 受信: 表示済み。
    Seen,
}

/// One line of a chat. トークの 1 行。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MessageRow {
    /// Message id. msg_id。
    pub id: Vec<u8>,
    /// True when this device sent it. この端末が送ったものなら真。
    pub outgoing: bool,
    /// The text. 本文。
    pub text: String,
    /// Trusted time it was created or received (UTC seconds). 作成または受信の時刻。
    pub at: u64,
    /// Delivery state. 受領の状態。
    pub delivery: Delivery,
    /// Trusted time it will be erased (UTC seconds). 消える時刻。
    pub erase_at: u64,
    /// Text, picture or voice. 文字、画像、音声のどれか。
    pub kind: LineKind,
    /// Size of the picture or voice data. 画像や音声のデータの大きさ。
    pub media_bytes: u32,
    /// Length of a voice message in seconds. 音声の長さ（秒）。
    pub seconds: u16,
    /// Group chat, incoming: the sender's member number. グループの受信: 送ったメンバーの番号。
    pub member: Option<Vec<u8>>,
    /// Group chat, outgoing: members it has left for. グループの送信: 送出できた人数。
    pub reached: u8,
    /// Group chat, outgoing: members it goes to. グループの送信: 送る相手の人数。
    pub targets: u8,
    /// Group chat: not a message, but what changed about `member`.
    /// グループ: メッセージではなく、`member` について変わったこと。
    pub notice: Option<GroupNotice>,
}

/// The first step of a key exchange for the side showing the passcode.
/// パスコードを表示する側の、鍵交換の最初の一歩。
#[derive(Debug, Clone, uniffi::Record)]
pub struct KxStart {
    /// Six digits to show. 表示する 6 桁の数字。
    pub digits: String,
    /// The first message to send to the peer. 相手に送る最初のメッセージ。
    pub message: Vec<u8>,
}

/// What to do after one key-exchange message. 鍵交換のメッセージを 1 つ処理した後にすること。
#[derive(Debug, Clone, uniffi::Record)]
pub struct KxStep {
    /// Messages to send to the peer, in order. 相手に送るメッセージ。
    pub send: Vec<Vec<u8>>,
    /// Emoji indices to compare, once complete. 完了したら、照合する絵記号の番号。
    pub sas: Option<Vec<u8>>,
}

/// A mailbox this device owns. この端末が持ち主の預かり役。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MailboxRow {
    /// Local name. 呼び名。
    pub label: String,
    /// Onion address. .onion アドレス。
    pub onion: String,
}

/// The times this device recorded before, for the clock of a new Tor
/// client to go on from.
/// この端末が以前に記録した時刻。新しい Tor のクライアントの時計を、そこから続ける。
#[derive(Clone, Copy)]
struct Since {
    /// The largest trusted time. 信頼できる時刻の最大値。
    recorded: u64,
    /// What the device's own clock shows, or last showed in local mode if
    /// that is later. It closes the lag of the consensus time (spec 7.6).
    /// 端末の時計の時刻。ローカルモードで最後に示した時刻のほうが後なら、そちら。合意文書の
    /// 時刻の遅れを埋める。
    clock: u64,
}

impl Since {
    /// For an unlock: the times `entered` holds, and the clock now.
    /// 解錠用。`entered` が持つ時刻と、今の時計。
    fn of(entered: &sc_store::Entered) -> Self {
        let local = entered.local_time().unwrap_or(0);

        Self {
            recorded: entered.last_time(),
            clock: local.max(local::device_clock()),
        }
    }

    /// For first-run set-up: nothing is recorded yet. 初回設定用。記録は、まだない。
    fn fresh() -> Self {
        Self {
            recorded: 0,
            clock: local::device_clock(),
        }
    }
}

enum State {
    Closed,
    Open(Arc<Engine<TorNet>>, Arc<Calls>),
}

/// Counts the calls that are inside one engine.
/// 1 つの窓口の中にいる呼び出しを数える。
///
/// ```text
///  call:  enter ── work on the engine ── leave
///  lock:  close the state ─▶ stop the engine ─▶ wait until none is inside
/// ```
#[derive(Default)]
struct Calls {
    inside: Mutex<usize>,
    left: Condvar,
}

/// One call inside; leaves when dropped. 中にいる呼び出し 1 つ。破棄で出る。
struct Call(Arc<Calls>);

impl Calls {
    fn enter(self: &Arc<Self>) -> Call {
        *self.inside() += 1;

        Call(self.clone())
    }

    /// Returns once no call is inside. 中の呼び出しがなくなったら戻る。
    fn wait_idle(&self) {
        let mut inside = self.inside();
        while *inside > 0 {
            inside = self
                .left
                .wait(inside)
                .unwrap_or_else(|poison| poison.into_inner());
        }
    }

    fn inside(&self) -> MutexGuard<'_, usize> {
        self.inside
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        *self.0.inside() -= 1;
        self.0.left.notify_all();
    }
}

/// The app's handle on the shared core. アプリが共通部品を使うための入口。
#[derive(uniffi::Object)]
pub struct App {
    dir: PathBuf,
    bridges: bridge::Bridges,
    keystore: Arc<dyn Keystore>,
    listener: Arc<dyn ChangeListener>,
    runtime: Runtime,
    state: Mutex<State>,
    /// How often the app was locked. An unlock that began before the last
    /// lock must not open the app after it.
    /// 施錠した回数。最後の施錠より前に始まった解錠が、その後にアプリを開けてはならない。
    locks: AtomicU64,
    net: Mutex<Option<TorNet>>,
    /// Ends a connection attempt to Tor that is under way. 進行中の Tor への接続を打ち切る。
    giving_up: Notify,
    /// True when the direct way got no answer and Snowflake is in use.
    /// 直接では応答がなく、Snowflake を使っているなら真。
    detoured: AtomicBool,
    /// Collects the QR codes of a key exchange. 鍵交換の QR を集める。
    joiner: Mutex<sc_proto::QrJoiner>,
    /// Where the exchange over Tor stands. Tor の上の交換の進み具合。
    enrol: Arc<more::EnrolState>,
    /// Local mode: set by the user, kept until the app ends (spec 18.1).
    /// ローカルモード。利用者が選び、アプリを終えるまで保つ。
    local: local::LocalState,
    /// The mailbox this device runs in mailbox-only mode (spec 6.1).
    /// 預かり専用のモードで、この端末が動かす預かり役。
    keeper: keeper::Keeper,
}

/// The Snowflake bridges to offer when the user has none of their own.
/// 利用者が自分のブリッジを持たないときに使う、Snowflake のブリッジ。
#[uniffi::export]
pub fn snowflake_bridges() -> String {
    sc_tor::SNOWFLAKE_BRIDGES.to_owned()
}

/// The pictures for the emoji indices of a key exchange (spec 5.5).
/// 鍵交換の絵記号の番号に対応する絵（仕様 5.5）。
#[uniffi::export]
pub fn sas_emoji() -> Vec<String> {
    sc_kx::SAS_EMOJI
        .iter()
        .map(|picture| (*picture).to_owned())
        .collect()
}

#[uniffi::export]
impl App {
    /// `dir` is the app's private data directory. `bridge_helper` speaks
    /// obfs4 and Snowflake on this platform.
    /// `dir` はアプリ専用のデータフォルダー。`bridge_helper` は、この環境で obfs4 と
    /// Snowflake を話すもの。
    #[uniffi::constructor]
    pub fn new(
        dir: String,
        bridge_helper: BridgeHelper,
        keystore: Box<dyn Keystore>,
        listener: Box<dyn ChangeListener>,
    ) -> Result<Arc<Self>, AppError> {
        let runtime = Runtime::new().map_err(|_| AppError::Device)?;
        start_diagnostics();
        // A process that was killed could not remove Tor's records of the
        // onion services: one folder per contact, in the clear.
        // 強制終了されたプロセスは、Tor のオニオンサービスの記録を消せていない。連絡先ごとの
        // フォルダーが、平文で残っている。
        let _ = std::fs::remove_dir_all(
            PathBuf::from(&dir)
                .join(TOR_STATE_DIR)
                .join(TOR_SERVICES_DIR),
        );

        Ok(Arc::new(Self {
            dir: PathBuf::from(dir),
            bridges: bridge::Bridges::new(bridge_helper),
            keystore: Arc::from(keystore),
            listener: Arc::from(listener),
            runtime,
            state: Mutex::new(State::Closed),
            locks: AtomicU64::new(0),
            net: Mutex::new(None),
            giving_up: Notify::new(),
            detoured: AtomicBool::new(false),
            joiner: Mutex::new(sc_proto::QrJoiner::new()),
            enrol: Arc::new(more::EnrolState::default()),
            local: local::LocalState::default(),
            keeper: keeper::Keeper::default(),
        }))
    }

    /// The current phase. 現在の段階。
    pub fn phase(&self) -> Phase {
        if matches!(*self.state(), State::Open(..)) {
            return Phase::Open;
        }
        if sc_store::exists(&self.store_dir()) {
            return Phase::Locked;
        }
        if self.is_keeper() {
            return Phase::Keeper;
        }

        Phase::Fresh
    }

    /// First-run setup. Connects to Tor first, because the trusted time must
    /// be known before anything is stored (spec 7.6). `bridges` holds one
    /// bridge per line, or nothing for a direct connection.
    /// 初回設定。保存の前に信頼できる時刻が要るので、先に Tor に接続する。`bridges` は
    /// 1 行に 1 つのブリッジ。直接つなぐなら空。
    pub fn create(
        &self,
        passcode: String,
        panic_pin: Option<String>,
        wipe_days: u8,
        bridges: String,
    ) -> Result<(), AppError> {
        // A mailbox-only device holds no contacts (spec 6.1). 預かり専用の端末は、連絡先を持たない。
        if self.is_keeper() {
            return Err(AppError::Invalid);
        }
        let began = self.locks.load(Ordering::SeqCst);
        let net = self.connect(&bridges, Since::fresh())?;
        let setup = Setup {
            passcode: passcode.as_bytes(),
            panic_pin: panic_pin.as_ref().map(|pin| pin.as_bytes()),
            bridge: bridges.as_bytes(),
            wipe_days,
            now: sc_engine::Net::now(&net),
            cost: PwCost::SPEC_V1,
        };
        let mut store = sc_store::create(&self.platform(), &self.store_dir(), &setup)?;
        store.record_consensus(net.consensus().map_err(|_| AppError::Network)?)?;

        self.open(store, net, began)
    }

    /// Unlocks: passcode, then Tor, then the time check, then the data (spec 7.3).
    /// 解錠する。パスコード、Tor、時刻の検査、データの順（仕様 7.3）。
    pub fn unlock(&self, passcode: String) -> Result<(), AppError> {
        let began = self.locks.load(Ordering::SeqCst);
        let platform = self.platform();
        let clock = local::device_clock();
        let entered = sc_store::enter(&platform, &self.store_dir(), passcode.as_bytes(), clock)
            .map_err(|error| self.erased(error))?;
        if self.local.is_on() {
            return self.open_local(entered, began);
        }
        let stored = String::from_utf8(entered.bridge().to_vec()).map_err(|_| AppError::Device)?;
        let net = self.connect(&stored, Since::of(&entered))?;
        let time = sc_store::TorTime {
            now: sc_engine::Net::now(&net),
            consensus: net.consensus().map_err(|_| AppError::Network)?,
        };
        let store = entered
            .open(&platform, time)
            .map_err(|error| self.erased(error))?;

        self.open(store, net, began)
    }

    /// Seconds until a passcode may be tried again after wrong ones; 0 when
    /// it may be tried now. For the lock screen and the passcode screens.
    /// 誤りの後、次にパスコードを試せるまでの秒数。今試せるなら 0。施錠の画面と、パスコードを
    /// 求める画面で使う。
    pub fn passcode_wait(&self) -> u64 {
        let clock = local::device_clock();
        let wait = sc_store::wait_secs(&self.platform(), &self.store_dir(), clock);

        wait.unwrap_or(0)
    }

    /// Ends a `create` or `unlock` that is still connecting to Tor; it fails
    /// with a network error. For the user who wants to change the way to Tor
    /// instead of waiting.
    /// Tor に接続中の `create` や `unlock` を打ち切る（ネットワークのエラーで終わる）。
    /// 待たずに、つなぎ方を変えたい利用者のため。
    pub fn stop_connecting(&self) {
        self.giving_up.notify_waiters();
    }

    /// True when the stored way is a direct connection, but it got no answer
    /// and Snowflake is in use instead, until the app ends or the way is
    /// changed.
    /// 保存したつなぎ方は直接だが、応答がなかったので、代わりに Snowflake を使っているなら真。
    /// アプリを終えるか、つなぎ方を変えるまで続く。
    pub fn detoured(&self) -> bool {
        self.detoured.load(Ordering::SeqCst)
    }

    /// True when `create` takes `bridges` for their form. For the first
    /// set-up, which asks before its passcode steps: nothing starts,
    /// connects or is stored.
    /// `create` が `bridges` を形式の点で受け付けるなら真。初回設定が、パスコードの手順の前に
    /// 尋ねるためのもの。起動、接続、保存は行わない。
    pub fn bridges_ok(&self, bridges: String) -> bool {
        self.check_bridges(way_of(&bridges).0).is_ok()
    }

    /// Stores another way to Tor (one bridge per line, or nothing for a
    /// direct connection), then locks: the next unlock connects that way.
    /// While locked, the passcode is needed (spec 7.3).
    /// Tor への別のつなぎ方（1 行に 1 つのブリッジ。直接なら空）を保存し、施錠する。
    /// 次の解錠から、その方法でつなぐ。施錠中は、パスコードが要る（仕様 7.3）。
    pub fn set_route(&self, passcode: Option<String>, bridges: String) -> Result<(), AppError> {
        self.check_bridges(&bridges)?;
        match passcode {
            Some(passcode) => {
                let platform = self.platform();
                let clock = local::device_clock();
                let dir = self.store_dir();
                let mut entered = sc_store::enter(&platform, &dir, passcode.as_bytes(), clock)
                    .map_err(|error| self.erased(error))?;
                let stored = keeping_fallback(entered.bridge(), &bridges);
                entered.set_bridge(stored.as_bytes())?;
            }
            None => self.engine(|engine| {
                let saved = engine.with_core(|core| {
                    let stored = keeping_fallback(core.store_mut().bridge(), &bridges);
                    core.store_mut().set_bridge(stored.as_bytes())
                });
                Ok(saved?)
            })?,
        }

        // The running Tor client was started with the old settings.
        // 動いている Tor のクライアントは、古い設定で起動したもの。
        self.lock();
        self.stop_tor();

        Ok(())
    }

    /// What a direct connection does when no relay answers.
    /// 直接の接続で、中継が応答しないときの動作。
    pub fn fallback(&self) -> Result<Fallback, AppError> {
        self.engine(|engine| {
            Ok(engine.with_core(|core| way_of(&stored_way(core.store_mut().bridge())).1))
        })
    }

    /// Changes it, for a user who connects directly. It applies from the
    /// next connection to Tor.
    /// それを変える。直接つなぐ利用者だけが使える。次に Tor へ接続するときから効く。
    pub fn set_fallback(&self, fallback: Fallback) -> Result<(), AppError> {
        self.engine(|engine| {
            engine.with_core(|core| {
                let stored = stored_way(core.store_mut().bridge());
                if !way_of(&stored).0.trim().is_empty() {
                    return Err(sc_engine::Error::Invalid);
                }
                let wanted = match fallback {
                    Fallback::Snowflake => "",
                    Fallback::Never => DIRECT_ONLY,
                };

                Ok(core.store_mut().set_bridge(wanted.as_bytes())?)
            })
        })
    }

    /// What the core is busy with: collecting, and, for `contact`, sending
    /// and the direct link. For the progress lines on the screens.
    /// 共通部品が今していること。受け取りと、`contact` への送出、直接の接続。
    /// 画面の進み具合の表示に使う。
    pub fn activity(&self, contact: Option<i64>) -> Result<ActivityRow, AppError> {
        self.engine(|engine| {
            let activity = engine.activity(contact);

            Ok(ActivityRow {
                inbox: match activity.inbox {
                    Inbox::Lost => InboxState::Lost,
                    Inbox::Down => InboxState::Down,
                    Inbox::Connecting => InboxState::Connecting,
                    Inbox::Collecting => InboxState::Collecting,
                    Inbox::Watching => InboxState::Watching,
                    Inbox::NoMailbox => InboxState::NoMailbox,
                },
                outbound: match activity.outbound {
                    Outbound::Idle => OutboundState::Idle,
                    Outbound::Connecting => OutboundState::Connecting,
                    Outbound::Depositing => OutboundState::Depositing,
                    Outbound::NeedsLink => OutboundState::NeedsLink,
                    Outbound::Held(_) => OutboundState::Held,
                    Outbound::Down => OutboundState::Down,
                },
                held_until: match activity.outbound {
                    Outbound::Held(until) => until,
                    _ => 0,
                },
                link: match activity.link {
                    LinkState::Closed => LinkPhase::Closed,
                    LinkState::Waiting => LinkPhase::Waiting,
                    LinkState::Dialing => LinkPhase::Dialing,
                    LinkState::Up => LinkPhase::Up,
                },
                away: match activity.away {
                    Away::Mailbox => AwayPath::Mailbox,
                    Away::LinkOnly => AwayPath::LinkOnly,
                },
                unsent: activity.unsent,
            })
        })
    }

    /// The stored way to Tor, as given to `create` or `set_route`.
    /// 保存してある Tor へのつなぎ方。`create` や `set_route` に渡した形。
    pub fn route(&self) -> Result<String, AppError> {
        let stored = self
            .engine(|engine| Ok(engine.with_core(|core| stored_way(core.store_mut().bridge()))))?;

        Ok(way_of(&stored).0.to_owned())
    }

    /// Locks: stops all work and forgets the keys. Returns once the calls
    /// under way have ended; those that wait for the network end at once.
    /// 施錠する。全ての処理を止め、鍵を忘れる。途中の呼び出しが終わってから戻る。
    /// ネットワークを待っている呼び出しは、すぐ終わる。
    pub fn lock(&self) {
        let previous = {
            let mut state = self.state();
            self.locks.fetch_add(1, Ordering::SeqCst);
            std::mem::replace(&mut *state, State::Closed)
        };
        self.close(previous);
    }

    /// Erases everything now (spec 7.4). 今すぐ全て消去する（仕様 7.4）。
    pub fn wipe(&self) {
        self.lock();
        // Tor goes first: a mailbox connection still open would write into
        // the folder being erased.
        // 先に Tor を止める。預かり役の接続が残っていると、消している途中のフォルダーに書き込む。
        self.keeper_stop();
        self.stop_tor();
        self.erase_keeper();
        self.local.end();
        sc_store::wipe(&self.platform(), &self.store_dir());
        self.remove_tor_files();
    }

    /// Starts a key exchange as the side that shows the passcode.
    /// パスコードを表示する側として、鍵交換を始める。
    pub fn kx_start_a(&self) -> Result<KxStart, AppError> {
        let (digits, message) = self.engine(|engine| engine.kx_start_a())?;

        Ok(KxStart { digits, message })
    }

    /// Starts a key exchange as the side that types the passcode.
    /// パスコードを入力する側として、鍵交換を始める。
    pub fn kx_start_b(&self, digits: String) -> Result<(), AppError> {
        self.engine(|engine| engine.kx_start_b(&digits))
    }

    /// Feeds one message received from the peer. 相手から受け取ったメッセージを 1 つ渡す。
    pub fn kx_receive(&self, message: Vec<u8>) -> Result<KxStep, AppError> {
        let progress = self.engine(|engine| engine.kx_receive(&message))?;

        Ok(KxStep {
            send: progress.send,
            sas: progress.sas.map(|sas| sas.to_vec()),
        })
    }

    /// Abandons the exchange. 鍵交換をやめる。
    pub fn kx_cancel(&self) {
        self.enrol.clear();
        self.scan_reset();
        let _ = self.engine(|engine| {
            engine.kx_cancel();
            Ok(())
        });
    }

    /// Stores the contact once the user has compared the emoji.
    /// 利用者が絵記号を照合したら、連絡先を保存する。
    pub fn kx_confirm(&self, label: String) -> Result<i64, AppError> {
        self.engine(|engine| engine.kx_confirm(&label))
    }

    /// The contact list. 連絡先の一覧。
    pub fn contacts(&self) -> Result<Vec<ContactRow>, AppError> {
        let contacts = self.engine(|engine| engine.contacts())?;

        Ok(contacts
            .into_iter()
            .map(|info| ContactRow {
                id: info.id,
                label: info.label,
                fingerprint: info.fingerprint,
                sas: info.sas.to_vec(),
                unread: info.unread as u32,
                can_send: info.can_send,
                verify: info.verify.into(),
                sas_ready: info.sas_ready,
                receive_broken: info.receive_broken,
                peer_newer: info.peer_newer,
            })
            .collect())
    }

    /// The chat with one contact. 連絡先 1 人とのトーク。
    pub fn messages(&self, contact: i64) -> Result<Vec<MessageRow>, AppError> {
        let messages = self.engine(|engine| engine.messages(contact))?;

        Ok(messages
            .into_iter()
            .map(|message| MessageRow {
                id: message.id.to_vec(),
                outgoing: message.outgoing,
                text: message.text,
                at: message.at,
                delivery: delivery(message.state),
                erase_at: message.erase_at,
                kind: line_kind(message.kind),
                media_bytes: message.media_bytes,
                seconds: message.seconds,
                member: message.member.map(|member| member.to_vec()),
                reached: message.reached.0,
                targets: message.reached.1,
                notice: message.notice.map(group_notice),
            })
            .collect())
    }

    /// Takes back a message of one's own that has not left the device; true
    /// when it was taken back.
    /// まだ端末を出ていない自分のメッセージを取り消す。取り消せたら真。
    pub fn take_back(&self, contact: i64, id: Vec<u8>) -> Result<bool, AppError> {
        let id = id.as_slice().try_into().map_err(|_| AppError::Invalid)?;

        self.engine(|engine| engine.take_back(contact, &id))
    }

    /// Sends a text. 文字を送る。
    pub fn send_text(&self, contact: i64, text: String) -> Result<(), AppError> {
        self.engine(|engine| engine.send_text(contact, &text).map(|_| ()))
    }

    /// The chat is on screen: mark it read. トークを表示した。既読にする。
    pub fn mark_read(&self, contact: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.mark_read(contact))
    }

    /// Opens the chat and keeps a direct link while it stays open.
    /// トークを開く。開いている間、直接の接続を保つ。
    pub fn open_chat(&self, contact: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.open_chat(contact))
    }

    /// Closes the chat. トークを閉じる。
    pub fn close_chat(&self) {
        let _ = self.engine(|engine| {
            engine.close_chat();
            Ok(())
        });
    }

    /// Removes a contact and its messages. 連絡先と、そのメッセージを消す。
    pub fn delete_contact(&self, contact: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.delete_contact(contact))
    }

    /// Pairs with a mailbox from its QR text (spec 6.2). QR の文字列から、預かり役と組になる。
    pub fn pair_mailbox(&self, label: String, qr_text: String) -> Result<(), AppError> {
        self.engine(|engine| engine.pair_mailbox(&label, &qr_text))
    }

    /// The mailboxes this device owns. この端末が持ち主の預かり役。
    pub fn mailboxes(&self) -> Result<Vec<MailboxRow>, AppError> {
        let list = self.engine(|engine| Ok(engine.own_mailboxes()))?;

        Ok(list
            .into_iter()
            .map(|(label, onion)| MailboxRow { label, onion })
            .collect())
    }

    /// Deposits and erases once, now. 預け入れと消去を今 1 回行う。
    pub fn sync_now(&self) -> Result<(), AppError> {
        self.engine(|engine| {
            engine.sync_now();
            Ok(())
        })
    }

    /// Trusted time in UTC seconds; 0 while not connected. 信頼できる時刻。未接続なら 0。
    pub fn now(&self) -> u64 {
        if self.local.is_on() {
            return local::device_clock();
        }

        self.net().as_ref().map_or(0, sc_engine::Net::now)
    }

    /// Auto-wipe period in days. 自動全削除の期限（日）。
    pub fn wipe_days(&self) -> Result<u8, AppError> {
        self.engine(|engine| Ok(engine.with_core(|core| core.store_mut().wipe_days())))
    }

    /// Changes the auto-wipe period (1 to 30 days). 自動全削除の期限を変える（1〜30 日）。
    pub fn set_wipe_days(&self, days: u8) -> Result<(), AppError> {
        self.engine(|engine| Ok(engine.with_core(|core| core.store_mut().set_wipe_days(days))?))
    }

    /// The longest random delay, in seconds, that the user puts before a
    /// message leaves the device; 0 sends at once.
    /// メッセージが端末を出る前に、利用者が置くランダムな時間差の上限（秒）。0 はすぐ送る。
    pub fn send_delay(&self) -> Result<u32, AppError> {
        self.engine(|engine| {
            Ok(match engine.with_core(|core| core.send_timing()) {
                SendTiming::AtOnce => 0,
                SendTiming::Within(secs) => secs,
            })
        })
    }

    /// Changes it. Messages that already wait keep the delay they drew.
    /// それを変える。既に待っているメッセージは、引いた時間差のまま。
    pub fn set_send_delay(&self, secs: u32) -> Result<(), AppError> {
        let timing = match secs {
            0 => SendTiming::AtOnce,
            secs => SendTiming::Within(secs),
        };

        self.engine(|engine| engine.with_core(|core| core.set_send_timing(timing)))
    }

    /// Sets or replaces the panic PIN; needs the current passcode. A wrong
    /// one counts as at the lock screen.
    /// パニック削除 PIN を設定または置き換える。現在のパスコードが要る。誤りは、施錠の画面と
    /// 同じに数える。
    pub fn set_panic_pin(&self, pin: String, passcode: String) -> Result<(), AppError> {
        let platform = self.platform();
        let clock = local::device_clock();
        let set = self.engine(|engine| {
            let result = engine.with_core(|core| {
                core.store_mut().set_panic_pin(
                    &platform,
                    pin.as_bytes(),
                    passcode.as_bytes(),
                    clock,
                )
            });
            Ok(result?)
        });

        self.erased_while_open(set)
    }
}

impl App {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn net(&self) -> MutexGuard<'_, Option<TorNet>> {
        self.net.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    fn store_dir(&self) -> PathBuf {
        self.dir.join(STORE_DIR)
    }

    fn platform(&self) -> KeystoreAdapter {
        KeystoreAdapter(self.keystore.clone())
    }

    fn engine<T>(
        &self,
        f: impl FnOnce(&Engine<TorNet>) -> Result<T, sc_engine::Error>,
    ) -> Result<T, AppError> {
        // The lock is released before `f` runs, so a slow call (pairing, sync)
        // does not block the others, and a change callback may call back in.
        // `f` の前にロックを放す。時間のかかる呼び出しが他を止めず、変化の通知の中から
        // 呼び返されても止まらない。
        let (_call, engine) = self.entered().ok_or(AppError::NotAvailable)?;

        Ok(f(&engine)?)
    }

    /// The open engine, entered as a call: [`App::lock`] waits for it.
    /// Dropped in this order, the engine goes before the call has left.
    /// 開いている窓口。呼び出しとして中に入った状態で返す（`lock` が終わりを待つ）。
    /// この順で破棄すると、呼び出しが出る前に、窓口を手放す。
    pub(crate) fn entered(&self) -> Option<(Call, Arc<Engine<TorNet>>)> {
        match &*self.state() {
            State::Open(engine, calls) => Some((calls.enter(), engine.clone())),
            State::Closed => None,
        }
    }

    /// Stops the engine that was open and waits for the calls inside it:
    /// they hold the keys, and would write beside the next engine.
    /// 開いていた窓口を止め、中の呼び出しを待つ。呼び出しは鍵を持ち、次の窓口の横で
    /// 保存に書くことになる。
    fn close(&self, previous: State) {
        let State::Open(engine, calls) = previous else {
            return;
        };
        self.runtime.block_on(engine.stop());
        calls.wait_idle();
    }

    /// Reuses the Tor client across lock and unlock; starting it takes many seconds.
    /// 施錠と解錠をまたいで Tor のクライアントを使い回す。起動には何秒もかかる。
    fn connect(&self, stored: &str, since: Since) -> Result<TorNet, AppError> {
        // A client whose transport is gone would dial a dead port for good.
        // 偽装通信がなくなったクライアントは、通じないポートにつなぎ続ける。
        if !self.bridges.listening() {
            self.stop_tor();
        }
        if let Some(net) = self.net().as_ref() {
            return Ok(net.clone());
        }

        let net = self
            .start_tor(stored, since)
            .inspect_err(|_| self.bridges.stop())?;
        *self.net() = Some(net.clone());

        Ok(net)
    }

    fn start_tor(&self, stored: &str, since: Since) -> Result<TorNet, AppError> {
        let (bridges, fallback) = way_of(stored);

        let dirs = self.tor_dirs();
        self.check_bridges(bridges)?;
        self.bridges.start(bridges)?;
        let config = self.tor_config(self.bridges.section(bridges)?)?;
        let snowflake = match fallback {
            Fallback::Snowflake => self.snowflake_for(bridges),
            Fallback::Never => None,
        };
        let detour = snowflake.as_deref().map(|bridges| Detour {
            after: DIRECT_PATIENCE,
            bridges,
        });

        // Arti keeps trying while bridges are unreachable; give up so the
        // screen can say that the connection failed.
        // ブリッジに届かない間、Arti は試し続ける。打ち切って、接続の失敗を画面に出せるようにする。
        let tor = self
            .runtime
            .block_on(async {
                tokio::select! {
                    started = tokio::time::timeout(BOOTSTRAP_MAX, Tor::start(&dirs, &config, detour)) => {
                        started.map_err(|_| AppError::Network)
                    }
                    () = self.giving_up.notified() => Err(AppError::Network),
                }
            })?
            .map_err(|_| AppError::Network)?;
        self.detoured
            .store(tor.way() == Way::Detour, Ordering::SeqCst);
        // The Snowflake started for the detour would listen unused: an open
        // port other apps on the device can find.
        // 切り替え用に起動した Snowflake が、使われないまま待ち受けることになる。
        // 開いたポートは、端末のほかのアプリから見つけられる。
        if is_direct(bridges) && tor.way() == Way::Planned {
            self.bridges.stop();
        }

        TorNet::with_clock(tor, since.recorded, Some(since.clock)).map_err(|_| AppError::Network)
    }

    /// The Snowflake settings to fall back on, for a user who connects
    /// directly where Snowflake can be used. A transport the app runs must
    /// listen before Tor starts, so it is started here.
    /// 直接つなぐ利用者のための、代わりに使う Snowflake の設定。Snowflake を使える環境で
    /// だけ返す。アプリが動かす偽装通信は、Tor の起動より前に待ち受けている必要があるので、
    /// ここで起動する。
    fn snowflake_for(&self, bridges: &str) -> Option<String> {
        if !is_direct(bridges) {
            return None;
        }
        self.bridges.start(sc_tor::SNOWFLAKE_BRIDGES).ok()?;
        let section = self.bridges.section(sc_tor::SNOWFLAKE_BRIDGES).ok()?;

        self.tor_config(section).ok()
    }

    /// A mistyped bridge line is the user's to fix, so it is refused before
    /// anything starts, connects or is stored.
    /// 打ち間違えたブリッジの行は、利用者が直すもの。起動、接続、保存の前に断る。
    fn check_bridges(&self, bridges: &str) -> Result<(), AppError> {
        let section = self.bridges.check(bridges)?;

        self.tor_config(section).map(|_| ())
    }

    /// The Tor settings with `section`, the `[bridges]` part, once Arti
    /// accepts them.
    /// `section`（`[bridges]` の部分）を含む Tor の設定。Arti が受け付けたものだけ返す。
    fn tor_config(&self, section: String) -> Result<String, AppError> {
        let config = format!("{TOR_PLATFORM_CONFIG}{section}");
        sc_tor::check_config(&self.tor_dirs(), &config).map_err(|_| AppError::Invalid)?;

        Ok(config)
    }

    fn tor_dirs(&self) -> TorDirs {
        TorDirs {
            state: self.dir.join(TOR_STATE_DIR),
            cache: self.dir.join(TOR_CACHE_DIR),
        }
    }

    fn open(&self, store: sc_store::Store, net: TorNet, began: u64) -> Result<(), AppError> {
        let core = Core::new(store)?;
        let listener = Arc::new(Forwarder::start(self.listener.clone(), self.enrol.clone()));
        let engine = Engine::new(
            core,
            net,
            listener,
            Tuning::SPEC,
            self.runtime.handle().clone(),
        );

        self.set_open(engine, began)
    }

    /// Makes `engine` the open one, unless the app was locked since the
    /// unlock began at lock count `began`: the user left meanwhile, and must
    /// find the app locked. An engine that was open goes.
    /// `engine` を、開いている窓口にする。ただし、解錠が始まった時点（施錠の回数が `began`）
    /// より後に施錠されていたら、開かない。その間に利用者が離れているので、戻ったときに
    /// 施錠されていなければならない。それまで開いていた窓口は、止める。
    pub(crate) fn set_open(&self, engine: Engine<TorNet>, began: u64) -> Result<(), AppError> {
        let replaced = {
            let mut state = self.state();
            if self.locks.load(Ordering::SeqCst) != began {
                drop(state);
                self.runtime.block_on(engine.stop());
                return Err(AppError::NotAvailable);
            }
            let opened = State::Open(Arc::new(engine), Arc::default());
            std::mem::replace(&mut *state, opened)
        };
        self.close(replaced);

        Ok(())
    }

    /// The tenth wrong passcode in the open app erased the store: the rest
    /// goes too, and the app is locked.
    /// 開いているアプリでの 10 回目の誤りで、保存が消えた。残りも消し、施錠する。
    pub(crate) fn erased_while_open(&self, done: Result<(), AppError>) -> Result<(), AppError> {
        if matches!(done, Err(AppError::Wiped)) {
            self.wipe();
        }

        done
    }

    /// After a wipe by the store, the Tor files go too (spec 7.4, step 2).
    /// 保存が全削除を行った後、Tor のファイルも消す（仕様 7.4 の 2）。
    fn erased(&self, error: sc_store::Error) -> AppError {
        if error == sc_store::Error::Wiped {
            self.local.end();
            self.remove_tor_files();
        }

        error.into()
    }

    /// Ends the Tor client, if one runs, and waits until the next one can
    /// start. The transports the app runs end with it.
    /// Tor のクライアントが動いていれば終え、次を起動できるようになるまで待つ。
    /// アプリが動かす偽装通信も、一緒に止める。
    fn stop_tor(&self) {
        let running = self.net().take();
        if let Some(net) = running {
            self.runtime.block_on(net.stop());
        }
        self.bridges.stop();
    }

    fn remove_tor_files(&self) {
        self.stop_tor();
        self.bridges.forget();
        let _ = std::fs::remove_dir_all(self.dir.join(TOR_STATE_DIR));
        let _ = std::fs::remove_dir_all(self.dir.join(TOR_CACHE_DIR));
    }
}

// Arti's onion-service client explains a failed connection only at debug
// level, and tells which circuits time out, and at which hop, only at trace.
// Arti のオニオンサービスのクライアントは、接続の失敗の理由を debug でしか出さない。どの回線が
// どの区間で時間切れになったかは、trace でしか出さない。
#[cfg(all(target_os = "android", feature = "android_logger"))]
const DIAGNOSTIC_FILTER: &str = "info,tor_hsclient=debug,tor_hsservice=debug,tor_circmgr::hspool=trace,tor_circmgr::timeouts=trace,tor_circmgr::build=trace";

/// Test builds only: sends the core's diagnostic lines to the Android log.
/// They name what failed and never carry keys, ids or text.
/// 試験版だけ。共通部品の診断の行を Android のログに出す。失敗の種類だけで、鍵、番号、
/// 本文は含まない。
#[cfg(all(target_os = "android", feature = "android_logger"))]
fn start_diagnostics() {
    let config = android_logger::Config::default()
        .with_max_level(log::LevelFilter::Trace)
        .with_tag("sc-core")
        .with_filter(
            android_logger::FilterBuilder::new()
                .parse(DIAGNOSTIC_FILTER)
                .build(),
        );
    android_logger::init_once(config);
}

#[cfg(not(all(target_os = "android", feature = "android_logger")))]
fn start_diagnostics() {}

struct KeystoreAdapter(Arc<dyn Keystore>);

impl Platform for KeystoreAdapter {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        self.0.seal(plain.to_vec()).ok_or(PlatformError)
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        self.0.unseal(sealed.to_vec()).ok_or(PlatformError)
    }

    fn fail_count(&self) -> Result<u32, PlatformError> {
        self.0.fail_count().ok_or(PlatformError)
    }

    fn set_fail_count(&self, count: u32) -> Result<(), PlatformError> {
        if !self.0.set_fail_count(count) {
            return Err(PlatformError);
        }

        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        self.0.destroy();
        Ok(())
    }
}

/// Hands events to one dedicated thread, which calls the app. A callback then
/// never runs inside another callback or on an engine thread: the app's
/// handler may call back into the core freely.
/// イベントを専用のスレッドに渡し、そのスレッドがアプリを呼ぶ。通知が別の通知の中や
/// 窓口のスレッドの上で動くことがないので、アプリは通知の中から自由に呼び返せる。
struct Forwarder(std::sync::mpsc::Sender<Event>);

impl Forwarder {
    fn start(listener: Arc<dyn ChangeListener>, enrol: Arc<more::EnrolState>) -> Self {
        let (sender, events) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Ends when the engine, which owns the sender, is dropped.
            // 送り手を持つ窓口が破棄されると終わる。
            for event in events {
                if let Event::Enrol(state) = event {
                    enrol.note(state);
                }
                let (change, contact) = describe(event);
                listener.on_change(change, contact);
            }
        });

        Self(sender)
    }
}

impl Listener for Forwarder {
    fn on_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

fn describe(event: Event) -> (Change, i64) {
    match event {
        Event::Contacts => (Change::Contacts, 0),
        Event::Chat(contact) => (Change::Chat, contact),
        Event::LinkUp(contact) => (Change::LinkUp, contact),
        Event::LinkDown(contact) => (Change::LinkDown, contact),
        Event::Activity => (Change::Activity, 0),
        Event::Enrol(_) => (Change::Enrol, 0),
    }
}

fn is_direct(bridges: &str) -> bool {
    bridges.trim().is_empty()
}

fn stored_way(bridge: &[u8]) -> String {
    String::from_utf8_lossy(bridge).into_owned()
}

/// Splits the stored way to Tor into the bridge lines and the fallback.
/// 保存したつなぎ方を、ブリッジの行と、応答がないときの動作に分ける。
fn way_of(stored: &str) -> (&str, Fallback) {
    match stored.trim() == DIRECT_ONLY {
        true => ("", Fallback::Never),
        false => (stored, Fallback::Snowflake),
    }
}

/// What to store for `bridges`: a user who turned the fallback off and
/// stays with, or returns to, a direct connection keeps it off.
/// `bridges` として保存する内容。切り替えを切った利用者が直接のままにする、または直接に
/// 戻すときは、切ったままにする。
fn keeping_fallback(current: &[u8], bridges: &str) -> String {
    let fallback = way_of(&stored_way(current)).1;
    if bridges.trim().is_empty() && fallback == Fallback::Never {
        return DIRECT_ONLY.to_owned();
    }

    bridges.to_owned()
}

fn line_kind(kind: sc_engine::ChatKind) -> LineKind {
    match kind {
        sc_engine::ChatKind::Text => LineKind::Text,
        sc_engine::ChatKind::Image => LineKind::Image,
        sc_engine::ChatKind::Voice => LineKind::Voice,
    }
}

fn group_notice(notice: sc_engine::Notice) -> GroupNotice {
    match notice {
        sc_engine::Notice::Added => GroupNotice::Added,
        sc_engine::Notice::Removed => GroupNotice::Removed,
        sc_engine::Notice::Left => GroupNotice::Left,
        sc_engine::Notice::Conflict => GroupNotice::Conflict,
    }
}

fn delivery(state: MessageState) -> Delivery {
    match state {
        MessageState::Waiting => Delivery::Waiting,
        MessageState::Sent => Delivery::Sent,
        MessageState::Delivered => Delivery::Delivered,
        MessageState::Read => Delivery::Read,
        MessageState::Unread => Delivery::Unread,
        MessageState::Seen => Delivery::Seen,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    const PASSCODE: &str = "12345678";
    const PATIENCE: Duration = Duration::from_secs(60);
    const NOT_YET: Duration = Duration::from_millis(300);
    const COST: PwCost = PwCost {
        mem_kib: 64,
        passes: 1,
        lanes: 1,
    };

    /// A keystore that seals nothing. 何も封じない鍵保管庫。
    struct Plain;

    impl Keystore for Plain {
        fn seal(&self, plain: Vec<u8>) -> Option<Vec<u8>> {
            Some(plain)
        }

        fn unseal(&self, sealed: Vec<u8>) -> Option<Vec<u8>> {
            Some(sealed)
        }

        fn fail_count(&self) -> Option<u32> {
            Some(0)
        }

        fn set_fail_count(&self, _: u32) -> bool {
            true
        }

        fn destroy(&self) {}
    }

    /// The screens tell "update this app" apart from an exchange that
    /// failed (spec 10).
    /// 画面は、「このアプリを更新する」を、失敗した交換と区別する（仕様 10）。
    #[test]
    fn a_newer_version_has_an_error_of_its_own() {
        let newer = sc_kx::Error::Payload(sc_proto::Error::Newer(2));
        let shown = AppError::from(sc_engine::Error::from(newer));

        assert!(matches!(shown, AppError::Newer), "{shown:?}");
    }

    struct Quiet;

    impl ChangeListener for Quiet {
        fn on_change(&self, _: Change, _: i64) {}
    }

    /// An open app in local mode: first-run set-up needs Tor.
    /// ローカルモードで開いたアプリ。初回設定には Tor が要るため。
    fn open_app() -> (Arc<App>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let setup = Setup {
            passcode: PASSCODE.as_bytes(),
            panic_pin: None,
            bridge: b"",
            wipe_days: 7,
            now: clock.as_secs(),
            cost: COST,
        };
        let platform = KeystoreAdapter(Arc::new(Plain));
        drop(sc_store::create(&platform, &dir.path().join(STORE_DIR), &setup).unwrap());

        let path = dir.path().to_str().unwrap().to_owned();
        let app = App::new(path, BridgeHelper::None, Box::new(Plain), Box::new(Quiet)).unwrap();
        app.set_mode(Mode::Local);
        app.unlock(PASSCODE.to_owned()).unwrap();

        (app, dir)
    }

    /// The first set-up asks about pasted bridge lines before its passcode
    /// steps: there is no store yet, and nothing connects.
    /// 初回設定は、パスコードの手順の前に、貼り付けたブリッジの行を確かめる。保存はまだなく、
    /// 接続もしない。
    #[test]
    fn bridge_lines_are_checked_without_a_store() {
        const OBFS4: &str = "obfs4 192.0.2.7:443 D9A82D2F9C2F65A18407B1D2B764F130847F8B5D \
            cert=bjRaMrr1BRiAW8IE9U5z27fQaYgOhX1UCmOpg2pFpoMvo6ZgQMzLsaTzzQNTlm7hNcb+Sg iat-mode=0";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap().to_owned();
        let helper = BridgeHelper::Program {
            path: "/app/lib/liblyrebird.so".to_owned(),
        };
        let app = App::new(path, helper, Box::new(Plain), Box::new(Quiet)).unwrap();

        assert!(app.bridges_ok(OBFS4.to_owned()));
        assert!(app.bridges_ok(String::new()));
        assert!(!app.bridges_ok("obfs4 192.0.2.7:443".to_owned()));
        assert!(!app.bridges_ok("192.0.2.7:443".to_owned()));
        assert!(!sc_store::exists(&app.store_dir()));
    }

    /// A call still inside the core holds the keys and may write to the
    /// store. The lock returns only once it has ended: the next unlock must
    /// not open the store beside it.
    /// 共通部品の中にいる呼び出しは、鍵を持ち、保存に書くことがある。施錠は、それが終わって
    /// から戻る。次の解錠が、その横で保存を開いてはならない。
    #[test]
    fn a_lock_waits_for_a_call_under_way() {
        let (app, _dir) = open_app();
        let (inside, is_inside) = mpsc::channel();
        let (go_on, may_go_on) = mpsc::channel::<()>();
        let calling = {
            let app = app.clone();
            std::thread::spawn(move || {
                app.engine(|_| {
                    inside.send(()).unwrap();
                    may_go_on.recv().unwrap();
                    Ok(())
                })
            })
        };
        is_inside.recv_timeout(PATIENCE).unwrap();
        let (locked, is_locked) = mpsc::channel();
        let locking = {
            let app = app.clone();
            std::thread::spawn(move || {
                app.lock();
                locked.send(()).unwrap();
            })
        };

        assert!(is_locked.recv_timeout(NOT_YET).is_err());
        go_on.send(()).unwrap();
        is_locked.recv_timeout(PATIENCE).unwrap();
        locking.join().unwrap();
        calling.join().unwrap().unwrap();
    }
}
