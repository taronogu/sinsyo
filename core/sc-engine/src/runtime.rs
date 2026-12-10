//! The asynchronous half: links, deposits, mailbox watching, timers.
//! 非同期の部分: リンク、預け入れ、預かり役の見張り、消去の時計。

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use futures::stream::{FuturesUnordered, StreamExt};
use sc_kx::SAS_SYMBOLS;
use sc_mailbox::{BoxId, Op, PairQr, Refusal, Reply, Request};
use sc_proto::{
    BODY_MAX, FrameKind, INVITE_ID_LEN, IntroId, Invite, MSG_TAG_LEN, MailboxKind, MediaKind,
    MsgId, QrKind,
};
use sc_tor::link::{self, LinkRx, LinkTx};
use tokio::runtime::Handle;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;

use crate::Error;
use crate::activity::{Activity, Away, Board, Inbox, Joining, LinkState, Outbound};
use crate::carrier::{Carrier, FileRead, MeetStep};
use crate::core::{
    Changes, ChatMessage, ContactInfo, Core, GroupInfo, InviteInfo, KxProgress, LinkInfo,
    MemberInfo, Mode, OfferInfo, OfficialMailbox, Outgoing, OwnMailboxInfo, Registration, ScanStep,
    SendTiming, ShownQr,
};
use crate::line::{Door, Line};
use crate::net::{Net, read_packet, write_packet};
use crate::records::{ContactId, MediaType};

mod local;
mod public;

use local::{LocalSide, local_loop};

const INBOUND_QUEUE: usize = 16;
// Boxes named in one request: what one registration may hold, and a list a
// mailbox reads (140 KiB).
// 要求 1 つに並べる箱の数。登録 1 つが持てる数までで、預かり役が読める長さ（140 KiB）。
const BOX_LIST_MAX: usize = sc_mailbox::TENANT_BOXES_MAX;
const PAIR_DIAL_TRIES: u32 = 3;
// The send interval varies by half its mean in both directions (spec 7.5).
// 送信間隔は、平均の半分だけ前後に揺らす。
const JITTER_PERCENT: u64 = 50;
// As many whole tags as one block carries. 塊 1 つに入る、タグの整数個分。
// A connection to a mailbox that nobody uses is closed after this long, so
// the mailbox does not see how long the app stays open.
// 誰も使っていない預かり役との接続は、この時間で閉じる。アプリを開いている長さを、
// 預かり役に見せないため。
const DEPOT_IDLE: Duration = Duration::from_secs(600);
// How long to wait for a connection kept across a lock to prove it is alive.
// 施錠をまたいで保った接続が、生きていると分かるまで待つ時間。
const RESUME_WAIT: Duration = Duration::from_secs(5);
// A peer that is about to come (met in person, or restarting) is tried
// often. One that stays away is tried less and less: every attempt builds
// several circuits, for as long as the chat stays open.
// もうすぐ来る相手（対面の直後、起動し直し中）は、こまめに試す。来ないままの相手は、だんだん
// 間を空ける。トークを開いている限り、試すたびに回線をいくつも作るため。
const LINK_QUICK_TRIES: u32 = 12;
const LINK_PAUSE_FACTOR_MAX: u32 = 4;
const CONFIRM_MAX: usize = BODY_MAX / MSG_TAG_LEN * MSG_TAG_LEN;
// The peer of an exchange over Tor may take this long over one step
// (spec 11, KX_TIMEOUT).
// Tor の上の交換で、相手が 1 つの手順にかけてよい時間（仕様 11 章の KX_TIMEOUT）。
const KX_STEP_WAIT: Duration = Duration::from_secs(120);
// After its last message the inviting side leaves the connection open this
// long, so the message is not cut off.
// 招待した側は、最後のメッセージの後、この時間だけ接続を開けておく。メッセージが途中で
// 切れないようにする。
const KX_LINGER: Duration = Duration::from_secs(10);
// The largest message a link takes: a picture. A peer cannot make this side
// hold more.
// リンクで受け取るメッセージの上限。画像 1 枚。相手は、これより多くをこちらに持たせられない。
const ASSEMBLY_MAX: usize = MediaKind::Image.sealed_len();
// A message of more blocks than this is a picture or a voice message: it
// goes out without pauses (spec 7.5).
// 塊がこれより多いメッセージは、画像か音声。間を置かずに送る（仕様 7.5）。
const BULK_FROM_BLOCKS: usize = 16;

/// What changed; the app re-reads the affected data. 変わったこと。アプリは該当のデータを読み直す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A contact was added, removed or changed. 連絡先の追加、削除、変更。
    Contacts,
    /// The chat with this contact changed. この連絡先とのトークが変わった。
    Chat(ContactId),
    /// A direct link to this contact is up. この連絡先と直接つながった。
    LinkUp(ContactId),
    /// The direct link is down. 直接の接続が切れた。
    LinkDown(ContactId),
    /// What the engine is busy with changed. 窓口が今していることが変わった。
    Activity,
    /// An exchange over Tor moved on (spec 14.3). Tor の上の交換が進んだ。
    Enrol(Enrol),
}

/// Where an exchange over Tor stands. Tor の上の交換の進み具合。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Enrol {
    /// Waiting for the other side to connect. 相手の接続を待っている。
    Waiting,
    /// Connected; the exchange runs. 接続した。交換を進めている。
    Connected,
    /// Done: the emoji to compare; then `kx_confirm`. 完了。照合する絵記号。次は `kx_confirm`。
    Sas([u8; SAS_SYMBOLS]),
    /// It failed; an invitation that was answered is spent. 失敗した。応じた招待は、使い切った。
    Failed,
}

/// Receives events on engine threads; must return quickly.
/// 窓口のスレッドでイベントを受け取る。すぐに戻ること。
pub trait Listener: Send + Sync + 'static {
    /// Called for every change. 変化のたびに呼ばれる。
    fn on_event(&self, event: Event);
}

/// Timing knobs; tests shorten them. 時間の設定。試験では短くする。
#[derive(Debug, Clone, Copy)]
pub struct Tuning {
    /// Mean interval between blocks on a link (spec 7.5: 3 s).
    /// リンクで塊を送る平均の間隔（仕様 7.5: 3 秒）。
    pub block_interval: Duration,
    /// After this many intervals without a block from the peer, a link is
    /// given up. The peer sends one at every interval, so a longer silence
    /// means it is gone; Tor does not always say so.
    /// 相手から塊が届かないまま、この回数分の間隔が過ぎたら、リンクをあきらめる。相手は間隔
    /// ごとに 1 つ送るので、それより長い沈黙は、相手がいなくなったということ。Tor がそれを
    /// 伝えないことがある。
    pub silent_blocks: u32,
    /// Pause between attempts to reach a peer. 相手への接続を試す間隔。
    pub dial_retry: Duration,
    /// How long one second of the delay lasts that a user chose to put
    /// before sending (spec 6.4). Tests shorten it.
    /// 利用者が送信の前に置くと決めた時間差の、1 秒の長さ（仕様 6.4）。試験では短くする。
    pub delay_second: Duration,
    /// How often deposits and erasure run. 預け入れと消去を行う間隔。
    pub upkeep: Duration,
    /// Longest wait for a mailbox to answer one request.
    /// 預かり役が要求 1 つに答えるのを待つ上限。
    pub mailbox_reply: Duration,
    /// How long my mailbox may hold back the answer while nothing has arrived.
    /// 何も届いていない間、自分の預かり役が応答を待たせてよい時間。
    pub mailbox_hold: Duration,
    /// How long a new onion service takes to make its introduction-point
    /// keys, which are then stored.
    /// 新しいオニオンサービスが紹介点の鍵を作り終えるまでの時間。その後、鍵を保存する。
    pub keys_settle: Duration,
    /// Pause between publishing the onions of two contacts at start.
    /// 起動時に、連絡先 2 人のオニオンを公開する間の待ち時間。
    pub host_stagger: Duration,
}

impl Tuning {
    /// The values from the spec. 仕様の値。
    pub const SPEC: Self = Self {
        block_interval: Duration::from_secs(3),
        silent_blocks: 7,
        dial_retry: Duration::from_secs(5),
        delay_second: Duration::from_secs(1),
        upkeep: Duration::from_secs(30),
        mailbox_reply: Duration::from_secs(30),
        mailbox_hold: Duration::from_secs(60),
        keys_settle: Duration::from_secs(10),
        host_stagger: Duration::from_secs(5),
    };
}

struct Shared<N: Net> {
    core: Mutex<Core>,
    net: N,
    listener: Arc<dyn Listener>,
    tuning: Tuning,
    /// Contacts with a live link; deposits skip them. リンクが生きている連絡先。預け入れの対象から外す。
    linked: Mutex<BTreeSet<ContactId>>,
    /// Wakes the upkeep when something was queued. A wake-up that comes
    /// while it is busy is kept, not lost: a deposit takes seconds on Tor.
    /// 送るものができたときに、預け入れの処理を起こす。処理の最中に来た合図も、失わずに
    /// 取っておく。Tor では、預け入れに何秒もかかる。
    queued: Notify,
    /// Counts the times something was queued: the links send it at once.
    /// 送るものができた回数。リンクが、すぐ送る。
    spoken: watch::Sender<u64>,
    /// When each delayed message may leave. Drawn anew after a restart.
    /// 時間差を置くメッセージごとの、出てよい時刻。再起動の後は、引き直す。
    dues: Mutex<BTreeMap<MsgId, Instant>>,
    /// Contacts whose mailbox refused a deposit, and when to ask again.
    /// 預かり役が預け入れを断った連絡先と、次に試す時刻。
    refused: Mutex<BTreeMap<ContactId, Retry>>,
    /// Mailboxes that were not reached, by address, and when to try again.
    /// 届かなかった預かり役（アドレスごと）と、次に試す時刻。
    down: Mutex<BTreeMap<String, Retry>>,
    /// Messages that are at one mailbox of their contact and still owed to
    /// another, oldest first; `copy_owed` wakes the task that leaves them.
    /// 連絡先の預かり役の 1 つには入り、ほかの預かり役にはまだ預けていないメッセージ。古い順。
    /// `copy_owed` が、預ける処理を起こす。
    copies: Mutex<VecDeque<OwedCopy>>,
    copy_owed: Notify,
    /// Counts changes of the contacts: the watchers tell the mailboxes.
    /// 連絡先の変更を数える。見張りが、預かり役に伝える。
    roster: watch::Sender<u64>,
    /// A mailbox was paired: it needs a watcher. 預かり役と組んだ。見張りが要る。
    paired: Notify,
    /// The user gave up the registration at a public mailbox that runs now.
    /// 今行っている公開の預かり役への登録を、利用者がやめた。
    join_stop: Notify,
    /// The connection a pairing was made on, for the watcher to go on with:
    /// a new one would take the mailbox a minute to let in.
    /// 組み合わせに使った接続。見張りが引き継ぐ。新しい接続は、預かり役が受け付けるまで
    /// 1 分ほどかかる。
    handover: Mutex<Option<Post<N::Stream>>>,
    /// What the background tasks are doing, for the screens.
    /// 裏の処理が今していること。画面に出すためのもの。
    board: Mutex<Board>,
    /// One task per contact whose onion I host: up while the app is open
    /// (spec 9).
    /// 自分がオニオンを公開する連絡先ごとのタスク。アプリを開いている間、動かす（仕様 9）。
    hosting: Mutex<BTreeMap<ContactId, JoinHandle<()>>>,
    /// Set when the engine stops: no service, link or watcher starts after
    /// it, whoever asks (a task that is ending, a call still on its way).
    /// 窓口を止めるときに立てる。その後は、誰が求めても（終わりかけのタスクでも、途中の
    /// 呼び出しでも）、サービス、リンク、見張りを始めない。
    stopped: AtomicBool,
    /// Tells the calls that wait for the network that the engine stopped.
    /// ネットワークを待っている呼び出しに、窓口が止まったことを伝える。
    halt: watch::Sender<bool>,
    handle: Handle,
    /// The chat on screen and the links opened for it. 表示中のトークと、そのために開いたリンク。
    chat: Mutex<OpenChat>,
    /// Present in local mode: then nothing here touches Tor (spec 18.1).
    /// ローカルモードのときだけ入る。その間、Tor には一切触れない。
    local: Option<LocalSide>,
}

/// The chat on screen: one link for a contact, one per member for a group.
/// 表示中のトーク。連絡先ならリンク 1 本、グループならメンバーごとに 1 本。
#[derive(Default)]
struct OpenChat {
    /// Set while a contact's chat is open. 連絡先のトークを開いている間だけ入る。
    contact: Option<ContactId>,
    /// Set while a group's chat is open: members found later get a link too.
    /// グループのトークを開いている間だけ入る。後から見つかったメンバーにも、リンクを張る。
    group: Option<ContactId>,
    links: BTreeMap<ContactId, JoinHandle<()>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hosting {
    /// A hosting task was started. 公開のタスクを始めた。
    Started,
    /// This side dials that contact and owes it nothing that only a link
    /// carries, or the contact is gone.
    /// その連絡先には、こちらから接続し、リンクでしか運べないものも待たせていない。または、
    /// 連絡先がない。
    NotMine,
}

/// How long a link is tried. リンクを試し続ける長さ。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Patience {
    /// Until its task is stopped: the chat is on screen, or the contact
    /// connects to my onion.
    /// タスクを止めるまで。トークを表示中、または相手が自分のオニオンへ接続してくる。
    Standing,
    /// Dialled unasked for what is owed: only the quick tries, which a
    /// peer that unlocked just now needs to bring its onion up.
    /// 待たせているもののために、頼まれずに掛けた。こまめに試す回数だけ（今解錠した相手が
    /// オニオンを公開し終えるのに要る）。
    Owed,
}

impl Patience {
    /// Whether to stop after one more failure than `failures` in a row.
    /// 続けて `failures` 回の後、もう 1 回失敗したところでやめるか。
    fn is_spent(self, failures: u32) -> bool {
        self == Self::Owed && failures + 1 >= LINK_QUICK_TRIES
    }
}

/// The API the apps call. アプリが呼ぶ窓口。
pub struct Engine<N: Net> {
    shared: Arc<Shared<N>>,
    handle: Handle,
    /// The exchange over Tor in progress, if any. 進行中の、Tor の上の交換。
    enrol: Mutex<Option<JoinHandle<()>>>,
    upkeep: Mutex<Option<JoinHandle<()>>>,
    watch: Mutex<Option<JoinHandle<()>>>,
    /// Publishes the onion of a contact that came in by a message.
    /// メッセージでできた連絡先のオニオンを公開する。
    hoster: Mutex<Option<JoinHandle<()>>>,
}

impl<N: Net> Engine<N> {
    /// Starts background work on `handle`. `handle` の上で、裏の処理を始める。
    pub fn new(
        core: Core,
        net: N,
        listener: Arc<dyn Listener>,
        tuning: Tuning,
        handle: Handle,
    ) -> Self {
        Self::start(core, net, listener, tuning, handle, None)
    }

    /// Starts in local mode (spec 18): no Tor; messages travel in the
    /// envelopes of `carrier`. `net` only tells the time.
    /// ローカルモードで始める。Tor を使わず、メッセージは `carrier` の封筒で運ぶ。`net` は、
    /// 時刻を答えるだけ。
    pub fn new_local(
        mut core: Core,
        net: N,
        listener: Arc<dyn Listener>,
        tuning: Tuning,
        handle: Handle,
        carrier: Arc<Mutex<Carrier>>,
    ) -> Self {
        core.set_mode(Mode::Local);

        Self::start(core, net, listener, tuning, handle, Some(carrier))
    }

    fn start(
        core: Core,
        net: N,
        listener: Arc<dyn Listener>,
        tuning: Tuning,
        handle: Handle,
        carrier: Option<Arc<Mutex<Carrier>>>,
    ) -> Self {
        let local = carrier.map(LocalSide::new);
        let shared = Arc::new(Shared {
            core: Mutex::new(core),
            net,
            listener,
            tuning,
            linked: Mutex::new(BTreeSet::new()),
            queued: Notify::new(),
            spoken: watch::Sender::new(0),
            dues: Mutex::new(BTreeMap::new()),
            refused: Mutex::new(BTreeMap::new()),
            down: Mutex::new(BTreeMap::new()),
            copies: Mutex::new(VecDeque::new()),
            copy_owed: Notify::new(),
            roster: watch::Sender::new(0),
            paired: Notify::new(),
            join_stop: Notify::new(),
            handover: Mutex::new(None),
            board: Mutex::new(Board::default()),
            hosting: Mutex::new(BTreeMap::new()),
            stopped: AtomicBool::new(false),
            halt: watch::Sender::new(false),
            handle: handle.clone(),
            chat: Mutex::new(OpenChat::default()),
            local,
        });
        if shared.local.is_some() {
            let turns = handle.spawn(local_loop(shared.clone()));

            return Self {
                shared,
                handle,
                enrol: Mutex::new(None),
                upkeep: Mutex::new(Some(turns)),
                watch: Mutex::new(None),
                hoster: Mutex::new(None),
            };
        }
        let upkeep = handle.spawn(upkeep_loop(shared.clone()));
        let watch = handle.spawn(watch_all(shared.clone()));
        let hoster = handle.spawn(host_newcomers(shared.clone()));
        let engine = Self {
            shared,
            handle,
            enrol: Mutex::new(None),
            upkeep: Mutex::new(Some(upkeep)),
            watch: Mutex::new(Some(watch)),
            hoster: Mutex::new(Some(hoster)),
        };
        engine.shared.host_all();

        engine
    }

    /// How messages travel. メッセージの運び方。
    pub fn mode(&self) -> Mode {
        self.shared.core().mode()
    }

    // Refused before anything is registered at the mailbox, which a
    // refusal afterwards would leave behind.
    // 預かり役に何かを登録する前に断る。後で断ると、登録だけが残る。
    fn room_for_a_mailbox(&self) -> Result<(), Error> {
        if self.mailboxes().len() >= crate::core::MAILBOXES_MAX {
            return Err(Error::Invalid);
        }

        Ok(())
    }

    // Invitations and mailboxes need Tor (spec 18.7, 18.8). 招待と預かり役には、Tor が要る。
    fn needs_tor(&self) -> Result<(), Error> {
        match self.shared.local {
            Some(_) => Err(Error::Mode),
            None => Ok(()),
        }
    }

    /// Local mode: a packet of meeting `id` came over the radio.
    /// ローカルモード。出会い `id` の包みが、無線で届いた。
    pub fn local_packet(&self, id: u64, packet: &[u8]) -> Result<MeetStep, Error> {
        self.shared.local_packet(id, packet)
    }

    /// Local mode: reads a file of envelopes (spec 19). ローカルモード。封筒のファイルを読む。
    pub fn local_import(&self, bytes: &[u8]) -> Result<FileRead, Error> {
        self.shared.local_import(bytes)
    }

    /// Local mode: stores what the carrier changed while nobody looked, and
    /// reads what came.
    /// ローカルモード。誰も見ていない間に運び役が変えたものを保存し、届いたものを読む。
    pub fn local_settle(&self) {
        self.shared.local_settle();
    }

    fn host(&self, contact: ContactId, after: Duration) -> Hosting {
        self.shared.host(contact, after)
    }

    fn hosting(&self) -> MutexGuard<'_, BTreeMap<ContactId, JoinHandle<()>>> {
        self.shared.hosting()
    }

    /// What the engine is busy with: collecting, and, for `contact`, sending
    /// and the direct link.
    /// 窓口が今していること。受け取りと、`contact` への送出、直接の接続。
    pub fn activity(&self, contact: Option<ContactId>) -> Activity {
        // Local mode collects from no mailbox (spec 18.1): none is waited for.
        // ローカルモードは、預かり役から受け取らない。待つ預かり役はない。
        let count = match self.shared.local {
            Some(_) => 0,
            None => self.shared.core().own_mailboxes().len(),
        };
        let inbox = self.shared.board().inbox(count);
        let unsent = self.shared.core().unsent();
        let Some(contact) = contact else {
            return Activity {
                inbox,
                outbound: Outbound::Idle,
                link: LinkState::Closed,
                away: Away::LinkOnly,
                unsent,
            };
        };
        let away = match has_mailbox(&self.shared, contact) {
            true => Away::Mailbox,
            false => Away::LinkOnly,
        };

        Activity {
            inbox,
            outbound: outbound_of(&self.shared, contact),
            link: link_of(&self.shared, contact),
            away,
            unsent,
        }
    }

    /// Runs `f` with the core. For the calls that need no network.
    /// `f` に中心部分を渡して実行する。ネットワークが要らない呼び出しに使う。
    pub fn with_core<T>(&self, f: impl FnOnce(&mut Core) -> T) -> T {
        f(&mut self.shared.core())
    }

    /// See [`Core::kx_start_a`]. パスコードを表示する側として鍵交換を始める。
    pub fn kx_start_a(&self) -> Result<(String, Vec<u8>), Error> {
        let now = self.shared.net.now();

        self.shared.core().kx_start_a(now)
    }

    /// See [`Core::kx_start_b`]. パスコードを入力する側として鍵交換を始める。
    pub fn kx_start_b(&self, digits: &str) -> Result<(), Error> {
        self.shared.core().kx_start_b(digits)
    }

    /// See [`Core::kx_receive`]. 相手からの鍵交換のメッセージを渡す。
    pub fn kx_receive(&self, message: &[u8]) -> Result<KxProgress, Error> {
        let now = self.shared.net.now();

        self.shared.core().kx_receive(message, now)
    }

    /// See [`Core::kx_cancel`]. Also ends an exchange over Tor.
    /// 鍵交換をやめる。Tor の上の交換も終わらせる。
    pub fn kx_cancel(&self) {
        self.enrol_slot(None);
        self.shared.core().kx_cancel();
    }

    /// See [`Core::kx_show_qr`]. 番号の代わりに QR を見せる側として始める。
    pub fn kx_show_qr(&self) -> Result<ShownQr, Error> {
        let now = self.shared.net.now();

        self.shared.core().kx_show_qr(now)
    }

    /// See [`Core::scan_show`]. QR だけの交換を、最初の QR を見せる側として始める。
    pub fn scan_show(&self) -> Result<Vec<String>, Error> {
        self.shared.core().scan_show()
    }

    /// See [`Core::scan_read`]. カメラが読み終えた QR の中身を渡す。
    pub fn scan_read(&self, kind: QrKind, payload: &[u8]) -> Result<ScanStep, Error> {
        self.shared.core().scan_read(kind, payload)
    }

    /// Makes an invitation (spec 14.3). 招待を作る。
    pub fn invite_create(&self) -> Result<InviteInfo, Error> {
        self.needs_tor()?;
        let now = self.shared.net.now();

        self.shared.core().invite_create(now)
    }

    /// The invitations not used yet. まだ使っていない招待。
    pub fn invites(&self) -> Result<Vec<InviteInfo>, Error> {
        self.shared.core().invites()
    }

    /// Drops an invitation. 招待を捨てる。
    pub fn invite_drop(&self, id: &[u8; INVITE_ID_LEN]) -> Result<(), Error> {
        self.shared.core().invite_drop(id)
    }

    /// Waits for the invited side: the invitation's onion is up until the
    /// exchange is over or [`Engine::kx_cancel`]. Progress comes as
    /// [`Event::Enrol`].
    /// 招待した相手を待つ。交換が終わるか `kx_cancel` まで、招待用のオニオンを公開する。
    /// 進み具合は `Event::Enrol` で届く。
    pub fn invite_wait(&self, id: &[u8; INVITE_ID_LEN]) -> Result<(), Error> {
        self.needs_tor()?;
        let (onion, auth_pk) = self.shared.core().invite_host(id)?;
        let waiting = Inviting {
            id: *id,
            onion,
            auth_pk,
        };
        let task = self.handle.spawn(invite_host(self.shared.clone(), waiting));
        self.enrol_slot(Some(task));

        Ok(())
    }

    /// Answers an invitation with the six digits that came another way.
    /// Progress comes as [`Event::Enrol`].
    /// 別の経路で届いた 6 桁で、招待に応じる。進み具合は `Event::Enrol` で届く。
    pub fn invite_open(&self, text: &str, digits: &str) -> Result<(), Error> {
        self.needs_tor()?;
        let now = self.shared.net.now();
        let invite = self.shared.core().invite_open(text, digits, now)?;
        let task = self.handle.spawn(invite_dial(self.shared.clone(), invite));
        self.enrol_slot(Some(task));

        Ok(())
    }

    fn enrol_slot(&self, task: Option<JoinHandle<()>>) {
        let mut slot = self
            .enrol
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(previous) = std::mem::replace(&mut *slot, task) {
            previous.abort();
        }
    }

    /// Stores the contact after the user compared the emoji. 絵記号の照合の後、連絡先を保存する。
    pub fn kx_confirm(&self, label: &str) -> Result<ContactId, Error> {
        let id = self.shared.core().kx_confirm(label)?;
        if self.shared.core().own_mailboxes().is_empty() {
            self.host(id, Duration::ZERO);
        }
        self.shared.emit(Event::Contacts);
        self.shared.wake();
        self.shared.roster.send_modify(|changes| *changes += 1);

        Ok(id)
    }

    /// The contact list. 連絡先の一覧。
    pub fn contacts(&self) -> Result<Vec<ContactInfo>, Error> {
        self.shared.core().contacts()
    }

    /// The chat with one contact. 連絡先 1 人とのトーク。
    pub fn messages(&self, contact: ContactId) -> Result<Vec<ChatMessage>, Error> {
        self.shared.core().messages(contact)
    }

    /// Queues a text and wakes the senders. 文字を送る準備をし、送信側を起こす。
    pub fn send_text(&self, contact: ContactId, text: &str) -> Result<MsgId, Error> {
        let now = self.shared.net.now();
        let id = self.shared.core().send_text(contact, text, now)?;
        self.shared.emit(Event::Chat(contact));
        self.shared.wake();

        Ok(id)
    }

    /// Takes back a message that has not left; true when it was taken back.
    /// まだ出ていないメッセージを取り消す。取り消せたら真。
    pub fn take_back(&self, contact: ContactId, msg_id: &MsgId) -> Result<bool, Error> {
        let taken = self.shared.core().take_back(contact, msg_id)?;
        if taken {
            self.shared.emit(Event::Chat(contact));
        }

        Ok(taken)
    }

    /// The chat is on screen. トークを表示した。
    pub fn mark_read(&self, contact: ContactId) -> Result<(), Error> {
        let now = self.shared.net.now();
        if self.shared.core().mark_read(contact, now)? {
            self.shared.emit(Event::Chat(contact));
            self.shared.wake();
        }

        Ok(())
    }

    /// Sends the same text to several contacts, one message each (spec 16).
    /// 同じ文面を、複数の連絡先に 1 通ずつ送る（仕様 16 章）。
    pub fn broadcast(&self, contacts: &[ContactId], text: &str) -> Result<(), Error> {
        let now = self.shared.net.now();
        self.shared.core().broadcast(contacts, text, now)?;
        for contact in contacts {
            self.shared.emit(Event::Chat(*contact));
        }
        self.shared.wake();

        Ok(())
    }

    /// Queues a picture (JPEG, drawn anew by the app). 画像を送る準備をする。
    pub fn send_image(&self, contact: ContactId, jpeg: &[u8]) -> Result<MsgId, Error> {
        let now = self.shared.net.now();
        let id = self.shared.core().send_image(contact, jpeg, now)?;
        self.sent(contact);

        Ok(id)
    }

    /// Queues a voice message. 音声を送る準備をする。
    pub fn send_voice(
        &self,
        contact: ContactId,
        packed: &[u8],
        seconds: u16,
    ) -> Result<MsgId, Error> {
        let now = self.shared.net.now();
        let id = self
            .shared
            .core()
            .send_voice(contact, packed, seconds, now)?;
        self.sent(contact);

        Ok(id)
    }

    /// The picture or voice data of a chat line. トークの 1 行の、画像または音声のデータ。
    pub fn media(&self, chat: ContactId, msg_id: &MsgId) -> Result<Vec<u8>, Error> {
        self.shared.core().media(chat, msg_id)
    }

    /// A voice message was played. 音声を再生した。
    pub fn mark_played(&self, chat: ContactId, msg_id: &MsgId) -> Result<(), Error> {
        let now = self.shared.net.now();
        if self.shared.core().mark_played(chat, msg_id, now)? {
            self.sent(chat);
        }

        Ok(())
    }

    fn sent(&self, chat: ContactId) {
        self.shared.emit(Event::Chat(chat));
        self.shared.wake();
    }

    /// Renames a contact. 連絡先の名前を変える。
    pub fn rename_contact(&self, contact: ContactId, label: &str) -> Result<(), Error> {
        self.shared.core().rename_contact(contact, label)?;
        self.shared.emit(Event::Contacts);

        Ok(())
    }

    /// The emoji were compared face to face and match (spec 14.1).
    /// 対面で絵記号を照合し、一致した。
    pub fn verify_contact(&self, contact: ContactId) -> Result<(), Error> {
        self.shared.core().verify_contact(contact)?;
        self.shared.emit(Event::Contacts);

        Ok(())
    }

    /// Offers two contacts to each other (spec 14.4). 連絡先の 2 人を引き合わせる。
    pub fn introduce(
        &self,
        first: ContactId,
        second: ContactId,
        note: &str,
    ) -> Result<IntroId, Error> {
        let now = self.shared.net.now();
        let id = self.shared.core().introduce(first, second, note, now)?;
        self.shared.wake();

        Ok(id)
    }

    /// The introductions waiting for an answer. 答えを待っている紹介。
    pub fn intro_offers(&self) -> Vec<OfferInfo> {
        self.shared.core().intro_offers()
    }

    /// Agrees to an introduction. 紹介を承諾する。
    pub fn intro_accept(&self, id: &IntroId, label: &str) -> Result<(), Error> {
        self.shared.core().intro_accept(id, label)?;
        self.roster_changed();

        Ok(())
    }

    /// Declines an introduction; nobody is told. 紹介を断る。誰にも伝えない。
    pub fn intro_decline(&self, id: &IntroId) -> Result<(), Error> {
        self.shared.core().intro_decline(id)?;
        self.shared.emit(Event::Contacts);

        Ok(())
    }

    /// The groups. グループの一覧。
    pub fn groups(&self) -> Result<Vec<GroupInfo>, Error> {
        self.shared.core().groups()
    }

    /// The members of a group. グループのメンバー。
    pub fn group_members(&self, chat: ContactId) -> Result<Vec<MemberInfo>, Error> {
        self.shared.core().group_members(chat)
    }

    /// Makes a group (spec 15). グループを作る。
    pub fn group_create(&self, name: &str, contacts: &[ContactId]) -> Result<ContactId, Error> {
        let now = self.shared.net.now();
        let chat = self.shared.core().group_create(name, contacts, now)?;
        self.roster_changed();

        Ok(chat)
    }

    /// The creator adds a member. 作成者が、メンバーを足す。
    pub fn group_add(&self, chat: ContactId, contact: ContactId) -> Result<(), Error> {
        let now = self.shared.net.now();
        self.shared.core().group_add(chat, contact, now)?;
        self.roster_changed();

        Ok(())
    }

    /// The creator removes a member. 作成者が、メンバーを外す。
    pub fn group_remove(&self, chat: ContactId, contact: ContactId) -> Result<(), Error> {
        self.shared.core().group_remove(chat, contact)?;
        self.roster_changed();

        Ok(())
    }

    /// Agrees to take part in a group. グループへの参加を承諾する。
    pub fn group_accept(&self, chat: ContactId) -> Result<(), Error> {
        self.shared.core().group_accept(chat)?;
        self.roster_changed();

        Ok(())
    }

    /// Leaves or declines a group. グループを抜ける、または断る。
    pub fn group_leave(&self, chat: ContactId) -> Result<(), Error> {
        self.shared.core().group_leave(chat)?;
        self.roster_changed();

        Ok(())
    }

    /// Queues a text for a group. グループに文字を送る準備をする。
    pub fn group_send_text(&self, chat: ContactId, text: &str) -> Result<MsgId, Error> {
        let now = self.shared.net.now();
        let id = self.shared.core().group_send_text(chat, text, now)?;
        self.sent(chat);

        Ok(id)
    }

    /// Queues a picture or a voice message for a group. グループに画像または音声を送る準備をする。
    pub fn group_send_media(
        &self,
        chat: ContactId,
        kind: MediaType,
        data: &[u8],
        seconds: u16,
    ) -> Result<MsgId, Error> {
        let now = self.shared.net.now();
        let id = self
            .shared
            .core()
            .group_send_media(chat, kind, data, seconds, now)?;
        self.sent(chat);

        Ok(id)
    }

    /// The group chat is on screen. グループのトークを表示した。
    pub fn group_mark_read(&self, chat: ContactId) -> Result<(), Error> {
        let now = self.shared.net.now();
        if self.shared.core().group_mark_read(chat, now)? {
            self.shared.emit(Event::Chat(chat));
        }

        Ok(())
    }

    fn roster_changed(&self) {
        self.shared.emit(Event::Contacts);
        self.shared.wake();
        self.shared.roster.send_modify(|changes| *changes += 1);
    }

    /// Removes a contact. 連絡先を消す。
    pub fn delete_contact(&self, contact: ContactId) -> Result<(), Error> {
        let now = self.shared.net.now();
        self.shared.core().delete_contact(contact, now)?;
        if let Some(task) = self.hosting().remove(&contact) {
            task.abort();
        }
        // The members of my groups are told that the contact is out.
        // 自分のグループのメンバーに、その連絡先を外したことを伝える。
        self.roster_changed();

        Ok(())
    }

    /// The emoji indices stored for a contact. 連絡先に保存した絵記号の番号。
    pub fn sas(&self, contact: ContactId) -> Result<[u8; SAS_SYMBOLS], Error> {
        let contacts = self.contacts()?;

        contacts
            .iter()
            .find(|info| info.id == contact)
            .map(|info| info.sas)
            .ok_or(Error::NotFound)
    }

    /// Opens the chat: the link to this contact is tried, or waited for,
    /// until [`Engine::close_chat`]. A contact whose onion is published
    /// anyway needs nothing more (spec 9).
    /// トークを開く。`close_chat` まで、この相手とのリンクを試すか、待つ。既にオニオンを
    /// 公開している相手には、何も足さない（仕様 9）。
    pub fn open_chat(&self, contact: ContactId) -> Result<(), Error> {
        self.shared.core().link_info(contact)?;
        self.close_chat();
        self.shared.open_chat().contact = Some(contact);
        self.shared.link_missing(&[contact]);

        Ok(())
    }

    /// Opens a group's chat: the link to every member this device has found,
    /// or finds later, is tried or waited for until [`Engine::close_chat`].
    /// グループのトークを開く。`close_chat` まで、見つけた（これから見つかる）全メンバーとの
    /// リンクを試すか、待つ。
    pub fn open_group(&self, chat: ContactId) -> Result<(), Error> {
        self.shared.core().group_members(chat)?;
        self.close_chat();
        self.shared.open_chat().group = Some(chat);
        self.shared.link_members();

        Ok(())
    }

    /// Closes the chat and the links that were opened for it.
    /// トークを閉じ、そのために開いたリンクを切る。
    pub fn close_chat(&self) {
        let closed = std::mem::take(&mut *self.shared.open_chat());
        closed.links.values().for_each(JoinHandle::abort);
        self.shared.host_owed_only();
    }

    /// Pairs with a mailbox whose QR code was scanned (spec 6.2). Blocks until done.
    /// QR を読んだ預かり役と組になる（仕様 6.2）。完了まで戻らない。
    pub fn pair_mailbox(&self, label: &str, qr_text: &str) -> Result<(), Error> {
        self.needs_tor()?;
        self.room_for_a_mailbox()?;
        let qr = PairQr::from_text(qr_text).map_err(|_| Error::Invalid)?;
        self.until_stopped(pair_mailbox(&self.shared, label, &qr))??;
        // The news of the mailbox is owed to every contact: the links that
        // carry it start now, not at the next unlock.
        // 預かり役の知らせを、全ての連絡先に待たせている。それを運ぶリンクを、次の解錠を待たず、
        // 今始める。
        self.shared.host_all();
        self.shared.host_owed_only();
        self.shared.wake();
        self.shared.paired.notify_one();

        Ok(())
    }

    /// My mailboxes as (label, onion). 自分の預かり役。
    pub fn own_mailboxes(&self) -> Vec<(String, String)> {
        self.shared.core().own_mailboxes()
    }

    /// My mailboxes with their kind. 自分の預かり役と、その種別。
    pub fn mailboxes(&self) -> Vec<OwnMailboxInfo> {
        self.shared.core().mailbox_list()
    }

    /// True while the mailbox at position `index` of [`Engine::mailboxes`]
    /// shows as [`Inbox::Lost`].
    /// `mailboxes` の `index` 番目の預かり役が、`Inbox::Lost` と出ている間は真。
    pub fn is_mailbox_lost(&self, index: usize) -> bool {
        self.shared.board().inboxes.get(&index) == Some(&Inbox::Lost)
    }

    /// Registers at the public mailbox at `onion` (spec 6.5.2): solves the
    /// puzzle it asks for, which takes a phone tens of seconds, and tells
    /// every contact. Blocks until done; [`Engine::joining`] shows how far
    /// it is.
    /// `onion` の公開の預かり役に登録する（仕様 6.5.2）。預かり役が求める計算の問題を解き
    /// （スマホで数十秒）、全ての連絡先に伝える。完了まで戻らない。進み具合は `joining` で
    /// 分かる。
    pub fn add_public_mailbox(&self, label: &str, onion: &str) -> Result<(), Error> {
        self.needs_tor()?;
        let onion = onion.trim().to_ascii_lowercase();
        let known = |own: &OwnMailboxInfo| own.onion == onion;
        if !sc_tor::is_onion(&onion) || self.mailboxes().iter().any(known) {
            return Err(Error::Invalid);
        }
        self.room_for_a_mailbox()?;

        let joined = self.until_stopped(public::join(&self.shared, label, &onion));
        self.shared.note(|board| board.joining = None);
        joined??;
        // As after a pairing: the links that carry the news start now.
        // 組み合わせの後と同じ。知らせを運ぶリンクを、今始める。
        self.shared.host_all();
        self.shared.host_owed_only();
        self.shared.wake();
        self.shared.paired.notify_one();

        Ok(())
    }

    /// Ends the registration under way while it connects or solves:
    /// [`Engine::add_public_mailbox`] returns [`Error::GivenUp`]. While the
    /// mailbox's answer to the solution is awaited it may hold the
    /// registration, so that one is finished. Does nothing when none runs.
    /// 接続中または問題を解いている登録を終える。`add_public_mailbox` は `GivenUp` を返す。
    /// 解への応答を待つ間は、預かり役に登録ができているかもしれないので、最後まで行う。
    /// 登録の途中でなければ、何もしない。
    pub fn stop_public_join(&self) {
        self.shared.join_stop.notify_waiters();
    }

    /// The operator's public mailboxes as last learned (spec 6.5.6).
    /// 運営者の公開の預かり役。最後に知った内容。
    pub fn official_mailboxes(&self) -> Vec<OfficialMailbox> {
        self.shared.core().official_mailboxes()
    }

    /// Asks the operator's mailboxes for a newer list, one after the other
    /// until one answers, and the bundled ones that the list held does not
    /// name. Blocks while it connects.
    /// 運営者の預かり役に、新しい一覧を求める。どれかが答えるまで、順に試す。持っている一覧に
    /// ない同梱の預かり役にも求める。接続の間ブロックする。
    pub fn refresh_official_mailboxes(&self) -> Result<(), Error> {
        self.needs_tor()?;

        self.until_stopped(public::refresh_directory(&self.shared))?
    }

    /// How far a registration at a public mailbox is; `None` when none runs.
    /// 公開の預かり役への登録の進み具合。登録の途中でなければ `None`。
    pub fn joining(&self) -> Option<Joining> {
        self.shared.board().joining
    }

    /// Stops using my mailbox number `index` (the position in
    /// [`Engine::mailboxes`]) and tells every contact. A public mailbox is
    /// asked to end the registration first; when it cannot be reached, the
    /// registration lapses there after 37 days. Blocks until done.
    /// `index` 番目（`mailboxes` での位置）の自分の預かり役を使うのをやめ、全ての連絡先に
    /// 伝える。公開の預かり役には、先に登録の終了を求める。届かなければ、登録は 37 日で
    /// 預かり役の側から消える。完了まで戻らない。
    pub fn remove_mailbox(&self, index: usize) -> Result<(), Error> {
        self.needs_tor()?;
        let kind = self.mailboxes().get(index).ok_or(Error::NotFound)?.kind;
        // The watchers name mailboxes by position: none may run across the removal.
        // 見張りは、預かり役を位置で指す。取り除く間は、見張りを動かさない。
        let watch = self.watch_slot().take();
        self.handle.block_on(async {
            if let Some(task) = watch {
                task.abort();
                let _ = task.await;
            }
        });
        if kind == MailboxKind::Public
            && let Err(error) = self.until_stopped(public::leave(&self.shared, index))?
        {
            log::info!("mailbox: registration not ended there: {error}");
        }

        let removed = self.shared.core().remove_mailbox(index);
        self.shared.note(|board| board.inboxes.clear());
        if !self.shared.stopped.load(Ordering::SeqCst) {
            let watch = self.handle.spawn(watch_all(self.shared.clone()));
            *self.watch_slot() = Some(watch);
        }
        // Without a mailbox, the direct link is the only way in again.
        // 預かり役がなくなれば、受け取る手段は、また直接の接続だけになる。
        self.shared.host_all();
        self.shared.wake();
        self.shared.emit(Event::Contacts);

        removed
    }

    fn watch_slot(&self) -> MutexGuard<'_, Option<JoinHandle<()>>> {
        self.watch
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Runs deposits and erasure once, now. Blocks until done. Collecting
    /// needs no call: the watchers do it as messages arrive.
    /// 預け入れと消去を今 1 回行う。完了まで戻らない。受け取りは、届いた時点で見張りが行う。
    pub fn sync_now(&self) {
        if self.shared.local.is_some() {
            self.shared.wake();
            return;
        }
        let _ = self.until_stopped(upkeep_once(&self.shared));
        self.shared.wake();
    }

    /// Waits for `work`, a call's part on the network. A stop ends the wait:
    /// whoever locks the app must not wait for Tor.
    /// 呼び出しのうち、ネットワークを使う部分 `work` を待つ。窓口が止まれば、待つのをやめる。
    /// 施錠する側を、Tor のために待たせない。
    fn until_stopped<T>(&self, work: impl Future<Output = T>) -> Result<T, Error> {
        let mut halt = self.shared.halt.subscribe();

        self.handle.block_on(async {
            tokio::select! {
                done = work => Ok(done),
                _ = halt.wait_for(|stopped| *stopped) => Err(Error::Stopped),
            }
        })
    }

    /// Stops all background work and waits until it has ended, so the store
    /// can be opened again safely.
    /// 裏の処理を全て止め、終わるまで待つ。その後は、保存を安全に開き直せる。
    pub async fn stop(&self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.halt.send_replace(true);
        // First the tasks that start services and links: one left running
        // would start them again after they were stopped.
        // 先に、サービスやリンクを始めるタスクを止める。残っていると、止めた後に始め直す。
        for slot in [&self.enrol, &self.upkeep, &self.watch, &self.hoster] {
            let task = slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take();
            let Some(task) = task else { continue };
            task.abort();
            let _ = task.await;
        }
        let hosting = std::mem::take(&mut *self.hosting());
        for task in hosting.into_values() {
            task.abort();
            let _ = task.await;
        }
        let chat = std::mem::take(&mut *self.shared.open_chat());
        for task in chat.links.into_values() {
            task.abort();
            let _ = task.await;
        }
        // The store holds what the services need next time; nothing about
        // them may stay outside it.
        // 次に要るものは保存にある。サービスについて、保存の外には何も残さない。
        self.shared.net.forget_services();
    }
}

impl<N: Net> Drop for Engine<N> {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        self.shared.halt.send_replace(true);
        self.close_chat();
        self.hosting().values().for_each(JoinHandle::abort);
        for slot in [&self.enrol, &self.upkeep, &self.watch, &self.hoster] {
            let task = slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take();
            if let Some(task) = task {
                task.abort();
            }
        }
    }
}

impl<N: Net> Shared<N> {
    /// Without a mailbox the direct link is the only way in, so my onion is
    /// published for every contact that connects to me, one after the other:
    /// all at once would mean hundreds of circuits in a minute. With a
    /// mailbox it is published only for the contacts of [`Self::owes_directly`];
    /// a chat publishes its own. Such a contact that this side dials is
    /// dialled, mailbox or not.
    /// 預かり役がなければ、直接の接続だけが受け取る手段なので、自分へ接続してくる連絡先の
    /// 全員に、専用のオニオンを公開する。一度にやると 1 分で数百本の回線になるので、1 人ずつ
    /// 行う。預かり役があれば、`owes_directly` の連絡先の分だけ公開する（トークを開いたときは、
    /// その分を公開する）。`owes_directly` の連絡先がこちらから掛ける相手なら、預かり役の有無に
    /// かかわらず、掛ける。
    fn host_all(self: &Arc<Self>) {
        let has_mailbox = !self.core().own_mailboxes().is_empty();
        let contacts = self.core().contacts().unwrap_or_default();
        let mut after = Duration::ZERO;
        for info in contacts {
            let unneeded = has_mailbox && !self.owes_directly(info.id);
            if unneeded || self.hosting().contains_key(&info.id) {
                continue;
            }
            if self.host(info.id, after) == Hosting::Started {
                after += self.tuning.host_stagger;
            }
        }
    }

    /// Something waits for `contact` that no mailbox can take: only a link
    /// carries it, and a contact that dials needs my onion for that. The
    /// news of my own new mailbox is such a thing.
    /// `contact` 宛てに、預け先のないものが待っている。運べるのはリンクだけで、相手が接続して
    /// くる側なら、自分のオニオンが要る。自分の新しい預かり役の知らせが、これに当たる。
    fn owes_directly(&self, contact: ContactId) -> bool {
        let waiting = self.core().owes(contact);

        waiting && !has_mailbox(self, contact)
    }

    /// A mailbox takes what arrives from now on: my onions come down, save
    /// for the contacts that still wait for something only a link carries.
    /// Without a mailbox the onions stay, and only the links this side
    /// dialled for what it owed come down.
    /// これからは預かり役が受け取る。オニオンの公開をやめる。ただし、リンクでしか運べない
    /// ものを待っている連絡先の分は、残す。預かり役がなければ、オニオンは残し、待たせていた
    /// もののためにこちらから掛けたリンクだけを切る。
    fn host_owed_only(&self) {
        let onions_stay = self.core().own_mailboxes().is_empty();
        let shown = self.on_screen();
        let hosted: Vec<ContactId> = self.hosting().keys().copied().collect();
        for contact in hosted {
            if onions_stay && !self.dials(contact) {
                continue;
            }
            if shown.contains(&contact) || self.owes_directly(contact) {
                continue;
            }
            if let Some(task) = self.hosting().remove(&contact) {
                task.abort();
            }
        }
    }

    fn dials(&self, contact: ContactId) -> bool {
        let info = self.core().link_info(contact);

        info.is_ok_and(|info| info.dials)
    }

    /// The contacts of the chat on screen: their links stay.
    /// 表示中のトークの連絡先。そのリンクは残す。
    fn on_screen(&self) -> Vec<ContactId> {
        let (contact, group) = {
            let open = self.open_chat();
            (open.contact, open.group)
        };
        let mut shown: Vec<ContactId> = contact.into_iter().collect();
        if let Some(chat) = group {
            let members = self.core().group_members(chat).unwrap_or_default();
            shown.extend(members.iter().filter_map(|member| member.contact));
        }

        shown
    }

    /// Starts the link task for `contact` after a pause: the hosting when
    /// this side hosts; when it dials, a link only for a contact of
    /// [`Self::owes_directly`], who would not be told otherwise until the
    /// chat is opened.
    /// 少し置いてから、`contact` とのリンクのタスクを始める。こちらが待つ側なら公開。掛ける側
    /// なら、`owes_directly` の連絡先にだけ掛ける（掛けなければ、トークを開くまで届かない）。
    fn host(self: &Arc<Self>, contact: ContactId, after: Duration) -> Hosting {
        if self.local.is_some() {
            return Hosting::NotMine;
        }
        let Ok(info) = self.core().link_info(contact) else {
            return Hosting::NotMine;
        };
        if info.dials && !self.owes_directly(contact) {
            return Hosting::NotMine;
        }
        // The open chat's link publishes the same service already: a second
        // task for it would take the service's files from under the first.
        // 開いているトークのリンクが、同じサービスを既に公開している。2 つ目のタスクを
        // 作ると、1 つ目が使っているサービスのファイルを奪う。
        if self.open_chat().links.contains_key(&contact) {
            return Hosting::NotMine;
        }
        let patience = match info.dials {
            true => Patience::Owed,
            false => Patience::Standing,
        };
        let shared = self.clone();
        // Checked with the map locked: stopping takes the map after it sets
        // the flag, so a task is either in the map it takes or never starts.
        // 表のロックを取ってから確かめる。停止は、印を立てた後に表を取り出す。タスクは、
        // 取り出される表に入るか、始まらないかのどちらかになる。
        let mut hosting = self.hosting();
        if self.stopped.load(Ordering::SeqCst) {
            return Hosting::NotMine;
        }
        let task = self.handle.spawn(async move {
            tokio::time::sleep(after).await;
            link_loop(shared, contact, info, patience).await;
        });
        if let Some(previous) = hosting.insert(contact, task) {
            previous.abort();
        }

        Hosting::Started
    }

    fn hosting(&self) -> MutexGuard<'_, BTreeMap<ContactId, JoinHandle<()>>> {
        self.hosting
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn open_chat(&self) -> MutexGuard<'_, OpenChat> {
        self.chat
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Links every member of the group on screen that has no link yet.
    /// 表示中のグループのメンバーのうち、まだリンクのない相手に、リンクを張る。
    fn link_members(self: &Arc<Self>) {
        let Some(chat) = self.open_chat().group else {
            return;
        };
        let members = self.core().group_members(chat).unwrap_or_default();
        let contacts: Vec<ContactId> = members.iter().filter_map(|member| member.contact).collect();
        self.link_missing(&contacts);
    }

    /// Starts a link task for each of `contacts` that has none. A contact
    /// whose onion is published anyway needs nothing more.
    /// `contacts` のうち、リンクのタスクがない相手について、タスクを始める。既にオニオンを公開
    /// している相手には、何も足さない。
    fn link_missing(self: &Arc<Self>, contacts: &[ContactId]) {
        if self.local.is_some() {
            return;
        }
        for contact in contacts {
            let Ok(info) = self.core().link_info(*contact) else {
                continue;
            };
            if !info.dials && self.hosting().contains_key(contact) {
                continue;
            }
            // A link dialled unasked gives up after the quick tries: the
            // chat's own, which does not, takes its place.
            // 頼まれずに掛けたリンクは、こまめに試す回数であきらめる。あきらめないトークの
            // リンクに置き換える。
            let unasked = self.hosting().remove(contact);
            unasked.iter().for_each(JoinHandle::abort);
            let mut open = self.open_chat();
            if open.links.contains_key(contact) || self.stopped.load(Ordering::SeqCst) {
                continue;
            }
            let (shared, contact) = (self.clone(), *contact);
            let standing = async move {
                // The old link has taken its marks away before this one
                // sets its own.
                // 前のリンクが印を消し終えてから、こちらの印を付ける。
                if let Some(unasked) = unasked {
                    let _ = unasked.await;
                }
                link_loop(shared, contact, info, Patience::Standing).await;
            };
            open.links.insert(contact, self.handle.spawn(standing));
        }
    }

    fn core(&self) -> MutexGuard<'_, Core> {
        self.core
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn linked(&self) -> MutexGuard<'_, BTreeSet<ContactId>> {
        self.linked
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn handover(&self) -> MutexGuard<'_, Option<Post<N::Stream>>> {
        self.handover
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Something was queued: wakes the deposits and the links.
    /// 送るものができた。預け入れとリンクを起こす。
    fn wake(&self) {
        self.queued.notify_one();
        self.spoken.send_modify(|count| *count += 1);
    }

    fn dues(&self) -> MutexGuard<'_, BTreeMap<MsgId, Instant>> {
        self.dues
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn refused(&self) -> MutexGuard<'_, BTreeMap<ContactId, Retry>> {
        self.refused
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn down(&self) -> MutexGuard<'_, BTreeMap<String, Retry>> {
        self.down
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn copies(&self) -> MutexGuard<'_, VecDeque<OwedCopy>> {
        self.copies
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// How long message `id` still has to wait for the delay the user
    /// chose; zero when it may leave. The delay is drawn when the message
    /// is first looked at, and its end is kept with the message.
    /// メッセージ `id` が、利用者の選んだ時間差のために、あとどれだけ待つか。出てよければ 0。
    /// 時間差は、そのメッセージを最初に見たときに引き、終わりの時刻をメッセージと一緒に保存する。
    fn held_for(&self, id: &MsgId) -> Duration {
        let SendTiming::Within(secs) = self.core().send_timing() else {
            return Duration::ZERO;
        };
        let known = self.dues().get(id).copied();
        let due = known.unwrap_or_else(|| self.draw_due(id, secs));

        due.saturating_duration_since(Instant::now())
    }

    /// The end of the delay of message `id`: the one kept with it, or a new
    /// one within `secs` seconds.
    /// メッセージ `id` の時間差の終わり。保存してあればそれ、なければ `secs` 秒以内で新しく引く。
    fn draw_due(&self, id: &MsgId, secs: u32) -> Instant {
        let now = self.net.now();
        let drawn = now + random_below(Duration::from_secs(secs.into())).as_secs();
        // In one step: the link and the deposits ask for a new message at
        // the same moment, and each would keep a draw of its own.
        // 1 回の操作で行う。新しいメッセージについて、リンクと預け入れが同時に尋ねる。分けると、
        // それぞれが引いた値を残す。
        let kept = self.core().keep_leaves_at(id, drawn);
        let leaves_at = kept.unwrap_or_else(|error| {
            log::warn!("delay: not saved: {error}");
            drawn
        });
        // No longer than the choice allows, also after the clock went back.
        // 時計が戻った後でも、選んだ長さより長くは待たせない。
        let left = leaves_at.saturating_sub(now).min(secs.into());
        let due = Instant::now() + self.tuning.delay_second * left as u32;

        *self.dues().entry(*id).or_insert(due)
    }

    fn board(&self) -> MutexGuard<'_, Board> {
        self.board
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Notes a change of what is going on, and tells the screens.
    /// していることの変化を書き留め、画面に知らせる。
    fn note(&self, change: impl FnOnce(&mut Board)) {
        change(&mut self.board());
        self.emit(Event::Activity);
    }

    fn emit(&self, event: Event) {
        self.listener.on_event(event);
    }

    /// Tells the screens what a received message changed, and wakes the
    /// senders when it queued an answer.
    /// 受け取ったメッセージで変わったものを画面に知らせる。返事を送る準備ができていれば、
    /// 送信側を起こす。
    fn announce(&self, changes: &Changes) {
        for chat in &changes.chats {
            self.emit(Event::Chat(*chat));
        }
        if changes.roster {
            self.emit(Event::Contacts);
            self.roster.send_modify(|count| *count += 1);
        }
        if changes.queued {
            self.wake();
        }
    }
}

fn outbound_of<N: Net>(shared: &Shared<N>, contact: ContactId) -> Outbound {
    if let Some(noted) = shared.board().outbound.get(&contact) {
        return *noted;
    }
    let waits = !shared.core().queued(contact).is_empty();
    if waits && !has_mailbox(shared, contact) && !shared.linked().contains(&contact) {
        return Outbound::NeedsLink;
    }

    Outbound::Idle
}

fn link_of<N: Net>(shared: &Shared<N>, contact: ContactId) -> LinkState {
    if shared.linked().contains(&contact) {
        return LinkState::Up;
    }
    let board = shared.board();
    if board.dialing.contains(&contact) {
        return LinkState::Dialing;
    }
    if board.waiting.contains(&contact) {
        return LinkState::Waiting;
    }

    LinkState::Closed
}

/// Marks a contact as being linked to, until the task ends or is aborted.
/// 連絡先とのリンクを試している印。タスクが終わるか、中断されるまで付ける。
struct Linking<N: Net> {
    shared: Arc<Shared<N>>,
    contact: ContactId,
}

impl<N: Net> Linking<N> {
    fn start(shared: &Arc<Shared<N>>, contact: ContactId, info: &LinkInfo) -> Self {
        shared.note(|board| {
            let set = match info.dials {
                true => &mut board.dialing,
                false => &mut board.waiting,
            };
            set.insert(contact);
        });

        Self {
            shared: shared.clone(),
            contact,
        }
    }
}

impl<N: Net> Drop for Linking<N> {
    fn drop(&mut self) {
        let contact = self.contact;
        if self.shared.linked().remove(&contact) {
            self.shared.emit(Event::LinkDown(contact));
        }
        let hosted = self.shared.board().waiting.contains(&contact);
        self.shared.note(|board| {
            board.dialing.remove(&contact);
            board.waiting.remove(&contact);
        });
        // The service is down by now: the store holds what it needs next
        // time, and nothing about it may stay outside.
        // サービスはもう止まっている。次に要るものは保存にあり、その外には何も残さない。
        if hosted {
            self.shared.net.forget_service(&service_name(contact));
        }
    }
}

/// Tor's name for my onion service for `contact`. `contact` 専用のオニオンサービスの、Tor での名前。
fn service_name(contact: ContactId) -> String {
    format!("c{:016x}", contact as u64)
}

/// A contact can come in by a message: an introduction that completed. Its
/// onion is published like the others, without waiting for the next start,
/// and when it is a member of the group on screen, it gets its link.
/// 連絡先は、メッセージでできることがある（成立した紹介）。そのオニオンも、次の起動を待たずに、
/// ほかと同じように公開する。表示中のグループのメンバーなら、リンクも張る。
async fn host_newcomers<N: Net>(shared: Arc<Shared<N>>) {
    let mut roster = shared.roster.subscribe();
    while roster.changed().await.is_ok() {
        shared.host_all();
        shared.link_members();
    }
}

// ---- link ----

/// Keeps a link to one contact: connect, talk until it breaks, retry.
/// 連絡先 1 人とのリンクを保つ。接続し、切れるまで話し、やり直す。
async fn link_loop<N: Net>(
    shared: Arc<Shared<N>>,
    contact: ContactId,
    info: LinkInfo,
    patience: Patience,
) {
    let nickname = service_name(contact);
    let _linking = Linking::start(&shared, contact, &info);
    let mut host = match info.dials {
        true => None,
        false => Some(host_until_up(&shared, &nickname, &info).await),
    };

    let mut failures = 0;

    loop {
        let stream = match host.as_mut() {
            Some(host) => match accept_keeping_keys(&shared, contact, &nickname, host).await {
                // Only a service that is gone is worth a pause.
                // 休むのは、サービスがなくなったときだけ。
                Err(sc_tor::Error::Closed) => {
                    tokio::time::sleep(shared.tuning.dial_retry).await;
                    continue;
                }
                accepted => accepted,
            },
            None => {
                reach(
                    &shared,
                    &info.peer_onion,
                    Door::Key(info.my_auth.to_bytes()),
                )
                .await
            }
        };
        let halves = match stream {
            Ok(stream) => greet(&shared, stream, &info).await,
            Err(error) => Err(error),
        };

        match halves {
            Ok((tx, rx)) => {
                log::info!("link: up");
                failures = 0;
                shared.linked().insert(contact);
                shared.emit(Event::LinkUp(contact));
                session(&shared, contact, tx, rx).await;
                shared.linked().remove(&contact);
                shared.emit(Event::LinkDown(contact));
            }
            // The waiting side takes the next connection at once:
            // introductions that arrive while it pauses are not answered.
            // 待つ側は、すぐ次の接続を受ける。休んでいる間に届いた紹介には、応じられないため。
            Err(_) if host.is_some() => {}
            // Not there: what is owed waits for the next unlock or the chat.
            // 相手がいない。待たせているものは、次の解錠か、トークを開くときまで待つ。
            Err(_) if patience.is_spent(failures) => return,
            Err(_) => {
                tokio::time::sleep(link_pause(shared.tuning.dial_retry, failures)).await;
                failures = failures.saturating_add(1);
            }
        }
    }
}

/// The pause before the next attempt at a link, after `failures` attempts in
/// a row that failed: `retry` at first, doubled after every
/// `LINK_QUICK_TRIES` failures, up to `LINK_PAUSE_FACTOR_MAX` times.
/// 続けて `failures` 回失敗した後の、次にリンクを試すまでの間隔。最初は `retry`。
/// `LINK_QUICK_TRIES` 回ごとに倍にし、`LINK_PAUSE_FACTOR_MAX` 倍までとする。
fn link_pause(retry: Duration, failures: u32) -> Duration {
    let doublings = failures / LINK_QUICK_TRIES;
    let factor = 2_u32.saturating_pow(doublings).min(LINK_PAUSE_FACTOR_MAX);

    retry * factor
}

/// Runs the handshake on a new connection. A connection that stays silent
/// is dropped: the waiting side takes one connection at a time, and attempts
/// the caller gave up leave connections behind that never speak.
/// 新しい接続でハンドシェイクを行う。黙ったままの接続は捨てる。待つ側は接続を 1 本ずつ
/// 受けるので、掛ける側があきらめた試行が残した、何も送ってこない接続に止められないようにする。
async fn greet<N: Net>(
    shared: &Shared<N>,
    stream: N::Stream,
    info: &LinkInfo,
) -> Result<(LinkTx<N::Stream>, LinkRx<N::Stream>), sc_tor::Error> {
    log::info!("link: connection made");
    let patience = shared.tuning.block_interval * shared.tuning.silent_blocks;
    let greeting = async {
        match info.dials {
            true => link::initiate(stream, &info.crs).await,
            false => link::accept(stream, &info.crs).await,
        }
    };
    let greeted = match tokio::time::timeout(patience, greeting).await {
        Ok(greeted) => greeted,
        Err(_) => Err(sc_tor::Error::Closed),
    };
    if let Err(error) = &greeted {
        log::info!("link: handshake failed: {error}");
    }

    greeted
}

/// The side that waits must be published before anything else can happen, so
/// keep trying: a service that was just taken down may still be closing.
/// 待つ側は、公開できるまで何も始められないので、試し続ける。直前に止めたサービスが、
/// まだ閉じている途中のことがある。
async fn host_until_up<N: Net>(shared: &Shared<N>, nickname: &str, info: &LinkInfo) -> N::Host {
    // Descriptors published by an earlier run point at these keys and
    // introduction points.
    // 以前の起動で公開した記述子は、この鍵と紹介点を指している。
    shared.net.restore(nickname, &info.carried);

    loop {
        let hosted = shared
            .net
            .host(nickname, &info.my_onion, &[info.peer_auth_pk]);
        match hosted {
            Ok(host) => return host,
            Err(_) => tokio::time::sleep(shared.tuning.dial_retry).await,
        }
    }
}

/// Waits for the contact to connect. The service's introduction-point keys
/// are stored once they exist, and again when the contact has connected:
/// Tor replaces them now and then.
/// 相手の接続を待つ。サービスの紹介点の鍵ができたら保存し、相手がつながったときにも保存する
/// （Tor がときどき鍵を替えるため）。
async fn accept_keeping_keys<N: Net>(
    shared: &Shared<N>,
    contact: ContactId,
    nickname: &str,
    host: &mut N::Host,
) -> Result<N::Stream, sc_tor::Error> {
    let accepting = N::accept(host);
    tokio::pin!(accepting);
    let stream = tokio::select! {
        stream = &mut accepting => stream,
        () = tokio::time::sleep(shared.tuning.keys_settle) => {
            keep_carried(shared, contact, nickname);
            accepting.await
        }
    };
    keep_carried(shared, contact, nickname);

    stream
}

fn keep_carried<N: Net>(shared: &Shared<N>, contact: ContactId, nickname: &str) {
    let carried = shared.net.carried(nickname);
    // Not stored now, they are stored at the next connection.
    // 今回保存できなくても、次の接続のときに保存する。
    let _ = shared.core().keep_carried(contact, &carried);
}

/// A message written to the link, by its tag. リンクに書いたメッセージと、そのタグ。
struct Sending {
    tag: [u8; MSG_TAG_LEN],
    msg_id: MsgId,
}

/// One block of an outgoing message; the last one says which message ends.
/// 送るメッセージの塊 1 つ。最後の塊が、どのメッセージの終わりかを持つ。
struct Part {
    kind: FrameKind,
    body: Vec<u8>,
    ends: Option<Sending>,
}

/// What one connected period keeps track of.
/// 接続している間に覚えておくもの。
///
/// ```text
///  sender                               receiver
///    outbox ── parts ─────────────────▶ assembling ─▶ core
///    unconfirmed ◀── Received(tags) ─── confirm
///    (confirmed: leaves the outbox; link lost first: sent again)
/// ```
#[derive(Default)]
struct Talk {
    parts: Vec<Part>,
    /// Written in full, not yet confirmed by the peer. 書き終えたが、相手の確認がまだのもの。
    unconfirmed: Vec<Sending>,
    assembling: Vec<u8>,
    /// Tags of the messages taken in, to tell the peer. 受け取ったメッセージのタグ。相手に伝える。
    confirm: Vec<u8>,
    /// The message being sent is a picture or a voice message.
    /// 送っている途中のメッセージが、画像または音声。
    bulk: bool,
}

/// One connected period: a block goes out at every interval, real or padding,
/// so an observer cannot tell when a message was sent (spec 7.5).
/// 接続している間の処理。間隔ごとに塊を 1 つ送る。中身があってもなくても送るので、
/// 見ている者には、いつ送ったかが分からない。
async fn session<N: Net>(
    shared: &Shared<N>,
    contact: ContactId,
    mut tx: LinkTx<N::Stream>,
    rx: LinkRx<N::Stream>,
) {
    let (inbound_tx, mut inbound) = mpsc::channel(INBOUND_QUEUE);
    // Stops the reader when this session ends for any reason, including the
    // abort that closes the chat.
    // この処理がどう終わっても（トークを閉じる中断を含む）、読み取りを止める。
    let _reader = AbortOnDrop(tokio::spawn(read_loop(rx, inbound_tx)));
    let mut talk = Talk::default();
    let mut spoken = shared.spoken.subscribe();
    // Kept across the other events, or a peer that sends often would keep
    // pushing this side's turn away.
    // ほかの出来事をまたいで保つ。そうしないと、相手が頻繁に送ってくる間、こちらの番が
    // 来なくなる。
    let mut slot = Instant::now() + jittered(shared.tuning.block_interval);
    let silence = shared.tuning.block_interval * shared.tuning.silent_blocks;
    let mut heard = Instant::now();

    loop {
        let pause = match sends_at_once(shared, contact, &mut talk) {
            true => Duration::ZERO,
            false => slot.saturating_duration_since(Instant::now()),
        };
        tokio::select! {
            frame = inbound.recv() => {
                let Some((kind, body)) = frame else { break };
                heard = Instant::now();
                on_frame(shared, contact, kind, &body, &mut talk);
            }
            // The peer is gone, and nothing said so.
            // 相手がいなくなったのに、何も知らされなかった。
            () = tokio::time::sleep_until((heard + silence).into()) => break,
            () = tokio::time::sleep(pause) => {
                // A peer that went silent stops reading: the write would
                // wait for good, and the silence above would go unseen.
                // 黙った相手は読まなくなる。書き込みが終わらず、上の沈黙にも気付けなくなる。
                let sending = send_next(shared, contact, &mut tx, &mut talk);
                if !matches!(tokio::time::timeout(silence, sending).await, Ok(Ok(()))) {
                    break;
                }
                slot = Instant::now() + jittered(shared.tuning.block_interval);
            }
            // Only to look again at what there is to send.
            // 送るものを見直すためだけに起きる。
            Ok(()) = spoken.changed() => {}
        }
    }
}

/// True when the next block need not wait for its slot. A user who sends at
/// once does not wait while something is ready; one who puts a delay before
/// sending keeps the even pace, with padding in between (spec 7.5).
/// 次の塊が、順番を待たなくてよければ真。「すぐ送る」の利用者は、送るものがある間は
/// 待たない。時間差を置く利用者は、間を埋めながら一定の間隔を保つ（仕様 7.5）。
fn sends_at_once<N: Net>(shared: &Shared<N>, contact: ContactId, talk: &mut Talk) -> bool {
    // A picture or a voice message that has begun goes out in one piece,
    // whatever the user chose for text (spec 7.5).
    // 送り始めた画像や音声は、文字についての利用者の選択にかかわらず、一気に送る。
    if talk.bulk && !talk.parts.is_empty() {
        return true;
    }
    if shared.core().send_timing() != SendTiming::AtOnce {
        return false;
    }
    if talk.parts.is_empty() {
        talk.parts = next_parts(shared, contact, talk);
        talk.bulk = talk.parts.len() > BULK_FROM_BLOCKS;
    }

    !(talk.confirm.is_empty() && talk.parts.is_empty())
}

struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

async fn read_loop<S>(mut rx: LinkRx<S>, out: mpsc::Sender<(FrameKind, Vec<u8>)>)
where
    S: tokio::io::AsyncRead,
{
    while let Ok(frame) = rx.recv().await {
        if out.send(frame).await.is_err() {
            return;
        }
    }
}

fn on_frame<N: Net>(
    shared: &Shared<N>,
    contact: ContactId,
    kind: FrameKind,
    body: &[u8],
    talk: &mut Talk,
) {
    match kind {
        FrameKind::Padding => return,
        FrameKind::Received => return on_confirmed(shared, contact, body, talk),
        FrameKind::MessagePart | FrameKind::MessageEnd => {}
    }

    talk.assembling.extend_from_slice(body);
    // More than any message has: start over rather than hold it.
    // どのメッセージよりも長い。持ち続けずに、捨ててやり直す。
    if talk.assembling.len() > ASSEMBLY_MAX {
        talk.assembling.clear();
        return;
    }
    if kind == FrameKind::MessagePart {
        return;
    }

    let ciphertext = std::mem::take(&mut talk.assembling);
    let now = shared.net.now();
    // The lock must be released before listeners run: they call back in.
    // 通知の前にロックを放す。通知を受けた側が、呼び返してくるため。
    let changed = shared.core().receive(contact, &ciphertext, now);
    log::info!("link: message received, stored: {}", changed.is_ok());
    // A repeat is confirmed too, or the peer would send it for ever. A
    // message that could not be stored is not: the peer must keep it.
    // 重複も確認する。しなければ、相手が送り続ける。保存できなかったものは確認しない。
    // 相手に持っていてもらう。
    if changed.is_ok() {
        talk.confirm.extend(sc_proto::message_tag(&ciphertext));
    }
    if let Ok(changes) = changed {
        shared.announce(&changes);
    }
}

/// The peer has these messages: they can leave the outbox.
/// 相手がこれらのメッセージを受け取った。送出待ちから外してよい。
fn on_confirmed<N: Net>(shared: &Shared<N>, contact: ContactId, tags: &[u8], talk: &mut Talk) {
    for tag in tags.as_chunks::<MSG_TAG_LEN>().0 {
        let found = talk
            .unconfirmed
            .iter()
            .position(|sending| sending.tag == *tag);
        let Some(position) = found else { continue };

        let sending = talk.unconfirmed.remove(position);
        let _ = shared.core().mark_sent(contact, &sending.msg_id);
    }
    // What was owed may be paid now: the onion kept up for it comes down.
    // 待たせていたものを届け終えたなら、そのために残したオニオンを下ろす。
    shared.host_owed_only();

    shared.emit(Event::Chat(contact));
}

/// The parts of the next queued message that is not already on its way.
/// まだ送っていない、次の送出待ちのメッセージを分けたもの。
fn next_parts<N: Net>(shared: &Shared<N>, contact: ContactId, talk: &Talk) -> Vec<Part> {
    let on_its_way = |id: &MsgId| talk.unconfirmed.iter().any(|sending| sending.msg_id == *id);
    // The core's lock is released before the delays are looked up: that
    // takes the lock again.
    // 時間差を調べる前に、中心部分のロックを放す。調べる処理が、同じロックを取るため。
    let waiting = shared.core().queued(contact);
    // A message that is held back holds back the ones written after it.
    // 時間差で待っているメッセージは、後から書いたものも待たせる。
    let next = waiting
        .into_iter()
        .find(|msg_id| !on_its_way(msg_id))
        .filter(|msg_id| shared.held_for(msg_id).is_zero());
    let Some(msg_id) = next else {
        return Vec::new();
    };
    let Some(Outgoing { msg_id, ciphertext }) = shared.core().outgoing(contact, &msg_id) else {
        // Its data is lost: the messages behind it must not wait for it.
        // データが失われている。後ろのメッセージを、これのために待たせない。
        let _ = shared.core().drop_if_lost(contact, &msg_id);
        return Vec::new();
    };

    let mut parts: Vec<Part> = sc_proto::split_message(&ciphertext)
        .into_iter()
        .map(|(kind, body)| Part {
            kind,
            body: body.to_vec(),
            ends: None,
        })
        .collect();
    if let Some(last) = parts.last_mut() {
        last.ends = Some(Sending {
            tag: sc_proto::message_tag(&ciphertext),
            msg_id,
        });
    }

    parts
}

async fn send_next<N: Net>(
    shared: &Shared<N>,
    contact: ContactId,
    tx: &mut LinkTx<N::Stream>,
    talk: &mut Talk,
) -> Result<(), Error> {
    // Confirmations go first: the peer holds each message until it gets one.
    // 確認を先に送る。相手は、確認が届くまでメッセージを手元に残している。
    if !talk.confirm.is_empty() {
        let count = talk.confirm.len().min(CONFIRM_MAX);
        let tags: Vec<u8> = talk.confirm.drain(..count).collect();
        return Ok(tx.send(FrameKind::Received, &tags).await?);
    }

    if talk.parts.is_empty() {
        talk.parts = next_parts(shared, contact, talk);
        talk.bulk = talk.parts.len() > BULK_FROM_BLOCKS;
    }
    if talk.parts.is_empty() {
        return Ok(tx.send(FrameKind::Padding, &[]).await?);
    }

    let part = talk.parts.remove(0);
    tx.send(part.kind, &part.body).await?;
    if let Some(sending) = part.ends {
        talk.unconfirmed.push(sending);
    }

    Ok(())
}

fn jittered(mean: Duration) -> Duration {
    let mut raw = [0u8; 8];
    if sc_crypto::fill(&mut raw).is_err() {
        return mean;
    }

    let span = 2 * JITTER_PERCENT + 1;
    let percent = 100 - JITTER_PERCENT + u64::from_be_bytes(raw) % span;
    mean * percent as u32 / 100
}

// ---- upkeep: deposits, erasure ----

/// Whether the loop starts a round, or only waits on.
/// 預け入れの回を始めるか、待ち続けるだけか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Round {
    Due,
    Wait,
}

// A dial at a dead mailbox takes a minute on Tor: the contacts are served
// side by side. Few at once, so a broadcast does not open dozens of
// circuits in one moment.
// Tor では、なくなった預かり役への接続は 1 分かかる。そのため、連絡先ごとに並べて預ける。
// 一斉送信で、一度に何十もの回線を作らないよう、同時に進める数は少なくする。
const DEPOSITS_AT_ONCE: usize = 4;

/// ```text
///  round: erase, start a deposit per contact that has something to leave
///    |                         (at most DEPOSITS_AT_ONCE, each on its own)
///    v
///  wait: timer | something queued | a deposit ended --> next round
/// ```
/// 回: 消去し、出せるものがある連絡先ごとに預け入れを始める（同時に数件まで、互いに独立）。
/// 待ち: 時計、送るものができた、預け入れが終わった、のどれかで次へ進む。
async fn upkeep_loop<N: Net>(shared: Arc<Shared<N>>) {
    let shared = &*shared;
    let mut going = FuturesUnordered::new();
    let mut busy = BTreeSet::new();
    let mut round = Round::Due;
    // A contact had to wait for a free place, or was busy.
    // 空きを待った連絡先、または預けている最中だった連絡先がある。
    let mut passed_over = false;
    // Beside the rounds, in no contact's place: a mailbox that is down
    // holds up nobody.
    // 回とは別に進める。連絡先の枠を使わないので、不通の預かり役が誰も待たせない。
    let copies = leave_copies(shared);
    tokio::pin!(copies);

    loop {
        if round == Round::Due {
            erase_due(shared);
            passed_over = false;
            for contact in contacts_of(shared) {
                if may_leave(shared, contact).is_empty() {
                    continue;
                }
                if busy.contains(&contact) || going.len() >= DEPOSITS_AT_ONCE {
                    passed_over = true;
                    continue;
                }
                busy.insert(contact);
                going.push(deposit_contact(shared, contact));
            }
            forget_dues(shared);
            shared.net.lines().prune(DEPOT_IDLE);
        }

        round = tokio::select! {
            () = tokio::time::sleep(upkeep_pause(shared)) => Round::Due,
            // Something new to send: the mailboxes that refused are asked at once.
            // 新しく送るものができた。断った預かり役にも、すぐ試す。
            () = shared.queued.notified() => {
                shared.refused().clear();
                Round::Due
            }
            Some(contact) = going.next() => {
                busy.remove(&contact);
                match passed_over {
                    true => Round::Due,
                    false => Round::Wait,
                }
            }
            () = &mut copies => Round::Wait,
        };
    }
}

// Copies kept in memory at most: the oldest goes first. A picture is half a
// megabyte.
// メモリーに持つ写しの数の上限。超えたら古いものから捨てる。画像 1 枚は 0.5 MB。
const COPIES_MAX: usize = 32;
// A copy is given up after this many of the longest pauses between tries
// (about an hour).
// 写しは、試行の間の最長の待ち時間の、この回数分（約 1 時間）であきらめる。
const COPY_KEEP_PAUSES: u32 = 6;

/// A message owed to one more mailbox of its contact (spec 6.4). Kept in
/// memory only: the message itself is at a mailbox already.
/// 連絡先の、もう 1 つの預かり役に預けるメッセージ。メモリーにだけ持つ。メッセージそのものは、
/// 既に預かり役にある。
struct OwedCopy {
    onion: String,
    door: Door,
    id: BoxId,
    blobs: Arc<Vec<Vec<u8>>>,
    /// Given up after this. これを過ぎたら、あきらめる。
    until: Instant,
}

/// Leaves the copies that are owed, one at a time. A mailbox that is not
/// reached is tried again after its pause, as for any deposit.
/// 預けていない写しを、1 つずつ預ける。届かない預かり役は、ほかの預け入れと同じく、
/// 待ち時間の後に試し直す。
async fn leave_copies<N: Net>(shared: &Shared<N>) {
    loop {
        let Some(copy) = next_copy(shared) else {
            tokio::select! {
                () = shared.copy_owed.notified() => {}
                () = tokio::time::sleep(copies_pause(shared)) => {}
            }
            continue;
        };
        let depot = Depot {
            contact: None,
            onion: &copy.onion,
            door: copy.door,
        };
        match put_all(shared, depot, copy.id, &copy.blobs).await {
            Ok(()) => log::info!("deposit: copy left at another mailbox"),
            // It answered and said no: it would say so again.
            // 応答して断った。もう一度試しても、同じ。
            Err(Error::Mailbox) => log::info!("deposit: copy refused"),
            Err(error) => {
                log::info!("deposit: copy not stored: {error}");
                if !is_down(shared, &copy.onion) {
                    note_down(shared, &copy.onion);
                }
                shared.copies().push_front(copy);
            }
        }
    }
}

/// Takes the oldest copy whose mailbox may be tried now, and drops those
/// that are given up.
/// 今試してよい預かり役宛ての、いちばん古い写しを取り出す。あきらめるものは捨てる。
fn next_copy<N: Net>(shared: &Shared<N>) -> Option<OwedCopy> {
    let now = Instant::now();
    shared.copies().retain(|copy| now < copy.until);
    let onions: Vec<String> = shared.copies().iter().map(|c| c.onion.clone()).collect();
    let position = onions.iter().position(|onion| !is_down(shared, onion))?;

    shared.copies().remove(position)
}

/// How long the copies sleep: until a mailbox may be tried again.
/// 写しの処理が眠る長さ。預かり役を試し直せる時刻まで。
fn copies_pause<N: Net>(shared: &Shared<N>) -> Duration {
    let now = Instant::now();
    let down = shared.down();
    let copies = shared.copies();
    let again = copies.iter().filter_map(|copy| down.get(&copy.onion));
    let next = again.map(|retry| retry.again).filter(|at| *at > now).min();

    match next {
        Some(at) => at.saturating_duration_since(now),
        None => shared.tuning.mailbox_hold,
    }
}

/// Notes that the message in `blobs` is still owed to `mailboxes`, each
/// named with the box there.
/// `blobs` のメッセージを、`mailboxes` にまだ預けていないことを、書き留める。預かり役ごとに、
/// そこでの箱を添える。
fn owe_copies<N: Net>(
    shared: &Shared<N>,
    mailboxes: Vec<(String, Door, BoxId)>,
    blobs: &Arc<Vec<Vec<u8>>>,
) {
    if mailboxes.is_empty() {
        return;
    }
    let longest = backoff(shared.tuning.dial_retry, BACKOFF_DOUBLINGS_MAX);
    let until = Instant::now() + longest * COPY_KEEP_PAUSES;
    let mut copies = shared.copies();
    for (onion, door, id) in mailboxes {
        let blobs = blobs.clone();
        copies.push_back(OwedCopy {
            onion,
            door,
            id,
            blobs,
            until,
        });
    }
    while copies.len() > COPIES_MAX {
        copies.pop_front();
    }
    drop(copies);
    shared.copy_owed.notify_one();
}

/// How long the loop sleeps when nothing wakes it.
/// 何も起こさないときに、預け入れの処理が眠る長さ。
fn upkeep_pause<N: Net>(shared: &Shared<N>) -> Duration {
    let now = Instant::now();
    // Only what is still ahead: a time that has passed was served by the
    // round, or nothing waits for it any more.
    // 先の時刻だけを見る。過ぎた時刻は、回が済ませたか、もう待つものがない。
    let ahead = |at: &Instant| *at > now;
    // A refused deposit, and a mailbox that was not reached, are tried
    // again when their pause is over.
    // 断られた預け入れと、届かなかった預かり役は、待ち時間が過ぎたら試し直す。
    let refused: Vec<Instant> = shared.refused().values().map(|wait| wait.again).collect();
    let down: Vec<Instant> = shared.down().values().map(|wait| wait.again).collect();
    // A delayed message leaves when its time comes, not at the next round.
    // 時間差を置いたメッセージは、次の回ではなく、その時刻に出す。
    let dues: Vec<Instant> = shared.dues().values().copied().collect();
    let next = [refused, down, dues]
        .into_iter()
        .flatten()
        .filter(ahead)
        .min();

    match next {
        Some(at) => shared.tuning.upkeep.min(at.saturating_duration_since(now)),
        None => shared.tuning.upkeep,
    }
}

/// A mailbox said no to a deposit, or was not reached: the wait before the
/// next try.
/// 預かり役が預け入れを断った、または預かり役に届かなかった。次に試すまでの待ち。
struct Retry {
    /// How many times in a row. 続けて起きた回数。
    times: u32,
    /// When to try again. 次に試す時刻。
    again: Instant,
}

// A pause doubles this many times at most: 128 times the usual pause, about
// ten minutes.
// 待ち時間を倍にするのは、この回数まで。通常の 128 倍で、約 10 分。
const BACKOFF_DOUBLINGS_MAX: u32 = 7;

/// The pause after `failures` tries in a row at a mailbox that keeps saying
/// no: it will not change its mind in a moment, and it is not to be asked
/// by everyone every few seconds.
/// 断り続ける預かり役に、`failures` 回続けて試した後の待ち時間。すぐには変わらないので、
/// 全員が数秒ごとに試すことがないようにする。
fn backoff(retry: Duration, failures: u32) -> Duration {
    retry * 2u32.pow(failures.min(BACKOFF_DOUBLINGS_MAX))
}

/// Notes that the mailboxes of `contact` refused a deposit.
/// `contact` の預かり役が預け入れを断ったことを、書き留める。
fn note_refused<N: Net>(shared: &Shared<N>, contact: ContactId) {
    let mut refused = shared.refused();
    let times = refused.get(&contact).map_or(1, |before| before.times + 1);
    let again = Instant::now() + backoff(shared.tuning.dial_retry, times);
    refused.insert(contact, Retry { times, again });
}

/// Notes that a deposit for `contact` did not get through: the next try
/// comes soon, and not at once.
/// `contact` への預け入れが通らなかったことを、書き留める。次は、すぐにではなく、少し後に試す。
fn note_failed<N: Net>(shared: &Shared<N>, contact: ContactId) {
    let mut refused = shared.refused();
    let times = refused.get(&contact).map_or(0, |before| before.times);
    let again = Instant::now() + shared.tuning.dial_retry;
    refused.insert(contact, Retry { times, again });
}

/// Notes that the mailbox at `onion` was not reached: it is left alone for
/// a pause that grows, whoever the deposit is for.
/// `onion` の預かり役に届かなかったことを、書き留める。誰宛ての預け入れでも、待ち時間が
/// 過ぎるまで試さない。待ち時間は延びていく。
fn note_down<N: Net>(shared: &Shared<N>, onion: &str) {
    let mut down = shared.down();
    let times = down.get(onion).map_or(1, |before| before.times + 1);
    let again = Instant::now() + backoff(shared.tuning.dial_retry, times);
    down.insert(onion.to_owned(), Retry { times, again });
}

/// True while the mailbox at `onion` is left alone after it was not reached.
/// 届かなかった `onion` の預かり役を、試さずに置いている間は真。
fn is_down<N: Net>(shared: &Shared<N>, onion: &str) -> bool {
    let down = shared.down();

    down.get(onion)
        .is_some_and(|down| Instant::now() < down.again)
}

/// True while a refused deposit for `contact` waits for its next try.
/// `contact` への断られた預け入れが、次に試す時刻を待っている間は真。
fn waits_after_refusal<N: Net>(shared: &Shared<N>, contact: ContactId) -> bool {
    let refused = shared.refused();

    refused
        .get(&contact)
        .is_some_and(|refused| Instant::now() < refused.again)
}

/// Erasure and deposits once, for a user who asked. 利用者が求めたときの、消去と預け入れ 1 回。
async fn upkeep_once<N: Net>(shared: &Shared<N>) {
    erase_due(shared);
    release_all(shared);
    // The user asked: every mailbox is tried, also one that was not reached.
    // 利用者が求めた。届かなかった預かり役も含めて、全て試す。
    shared.refused().clear();
    shared.down().clear();

    let deposits = contacts_of(shared)
        .into_iter()
        .map(|contact| deposit_contact(shared, contact));
    let all = futures::stream::iter(deposits).buffer_unordered(DEPOSITS_AT_ONCE);
    all.collect::<Vec<_>>().await;
    forget_dues(shared);
    shared.net.lines().prune(DEPOT_IDLE);
}

/// Erases what the clock says is over, and tells the screens.
/// 時計で期限が来たものを消し、画面に知らせる。
fn erase_due<N: Net>(shared: &Shared<N>) {
    let erased = shared.core().tick(shared.net.now());
    let Ok(touched) = erased else {
        return;
    };
    for contact in touched {
        shared.emit(Event::Chat(contact));
    }
}

fn contacts_of<N: Net>(shared: &Shared<N>) -> Vec<ContactId> {
    let contacts = shared.core().contacts().unwrap_or_default();

    contacts.into_iter().map(|info| info.id).collect()
}

/// Forgets the delay drawn for what is no longer queued.
/// もう送出待ちにないものについて、引いた時間差を忘れる。
fn forget_dues<N: Net>(shared: &Shared<N>) {
    let mut queued = BTreeSet::new();
    for contact in contacts_of(shared) {
        queued.extend(shared.core().queued(contact));
    }
    shared.dues().retain(|id, _| queued.contains(id));
}

/// Leaves the queued messages of `contact` at its mailboxes, once the delay
/// the user chose has passed, while there is no live link.
/// リンクのない間、利用者の選んだ時間差が過ぎた `contact` 宛ての送出待ちのメッセージを、
/// その預かり役に預ける。
async fn deposit_contact<N: Net>(shared: &Shared<N>, contact: ContactId) -> ContactId {
    let mut progress = Batch::Nothing;
    // What becomes due while a batch is on its way leaves at once: its
    // time has passed by then, and nothing else would wake the loop.
    // 預けている間に時刻が来たものは、続けて出す。その時刻はもう過ぎていて、ほかに起こす
    // ものがない。
    loop {
        let ready = may_leave(shared, contact);
        if ready.is_empty() {
            break;
        }
        let batch = deposit_ready(shared, contact, ready).await;
        // No mark was left and nothing left: without a pause the loop
        // would come straight back.
        // 印を残さず、何も出なかった。待ち時間を置かないと、すぐに戻ってきてしまう。
        let stuck = batch == Batch::Failed || (batch, progress) == (Batch::Nothing, Batch::Nothing);
        if stuck {
            note_failed(shared, contact);
        }
        if batch != Batch::Went {
            break;
        }
        progress = Batch::Went;
    }

    contact
}

/// How one batch of deposits for a contact ended. 連絡先 1 人への預け入れ 1 回分の結果。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Batch {
    /// Everything that was ready is at a mailbox. 出せるものは、全て預けた。
    Went,
    /// Nothing was there to leave any more. 出すものが、もうなかった。
    Nothing,
    /// A mailbox refused: tried again after a pause. 預かり役が断った。間を置いて試し直す。
    Refused,
    /// It did not get through: tried again soon. 通らなかった。少し後に試し直す。
    Failed,
}

/// What may leave for `contact` through a mailbox now; empty while a link
/// carries it, or every mailbox is left alone for a while.
/// `contact` 宛てに、今、預かり役へ出せるもの。リンクが運ぶ間と、どの預かり役も試さずに
/// 置いている間は、空。
fn may_leave<N: Net>(shared: &Shared<N>, contact: ContactId) -> Vec<MsgId> {
    let waiting = shared.core().queued(contact);
    let (ready, held) = split_by_delay(shared, waiting);
    let by_link = shared.linked().contains(&contact) || !has_mailbox(shared, contact);
    // The screen says why the messages wait. 画面に、メッセージが待っている理由を出す。
    let parked = !ready.is_empty() && !by_link && all_down(shared, contact);
    if parked {
        note_parked(shared, contact);
        return Vec::new();
    }
    note_held(shared, contact, held);
    if by_link || waits_after_refusal(shared, contact) {
        return Vec::new();
    }

    ready
}

/// Says on the board that the mailboxes of `contact` were not reached.
/// `contact` の預かり役に届かなかったことを、書き留める。
fn note_parked<N: Net>(shared: &Shared<N>, contact: ContactId) {
    if shared.board().outbound.get(&contact) == Some(&Outbound::Down) {
        return;
    }
    note_outbound(shared, contact, Outbound::Down);
}

/// Deposits `ready` for `contact`, in order. `ready` を、順に `contact` 宛てに預ける。
async fn deposit_ready<N: Net>(shared: &Shared<N>, contact: ContactId, ready: Vec<MsgId>) -> Batch {
    // "Went" only when something left: the caller comes back at once for
    // more, and must not come back for what cannot leave.
    // 「出した」とするのは、実際に何かが出たときだけ。呼び出し側は、続きを出すためにすぐ
    // 戻ってくる。出せないもののために戻らせてはならない。
    let mut batch = Batch::Nothing;
    for msg_id in ready {
        // Gone meanwhile: a link carried it. Or its data is lost for good.
        // その間になくなった。リンクが運んだ。または、データが失われていて、もう出せない。
        let Some(outgoing) = shared.core().outgoing(contact, &msg_id) else {
            let _ = shared.core().drop_if_lost(contact, &msg_id);
            continue;
        };
        let deposited = deposit(shared, contact, &outgoing).await;
        match deposited {
            Ok(()) => {
                let marked = shared.core().mark_sent(contact, &outgoing.msg_id);
                shared.emit(Event::Chat(contact));
                shared.refused().remove(&contact);
                // Still queued: tried again after a pause, not at once.
                // 送出待ちに残った。すぐにではなく、間を置いて試し直す。
                if marked.is_err() {
                    return Batch::Failed;
                }
                batch = Batch::Went;
            }
            // The mailbox answered and said no. The messages behind
            // this one wait with it, so their order is kept.
            // 預かり役が応答して断った。後ろのメッセージも一緒に待たせ、順番を保つ。
            Err(Error::Mailbox) => {
                note_outbound(shared, contact, Outbound::Connecting);
                log::info!("deposit: refused");
                note_refused(shared, contact);
                return Batch::Refused;
            }
            // Not reached. The messages behind this one would fail the
            // same way, a minute each on Tor.
            // 届かなかった。後ろのメッセージも同じように失敗し、Tor では 1 通ごとに 1 分かかる。
            Err(error) => {
                note_outbound(shared, contact, Outbound::Connecting);
                log::info!("deposit: not stored: {error}");
                return Batch::Failed;
            }
        }
    }

    batch
}

/// Ends the delay of every queued message: the user asked to send now.
/// 送出待ちの全てのメッセージの時間差を終わらせる。利用者が、今すぐ送るよう求めた。
fn release_all<N: Net>(shared: &Shared<N>) {
    let contacts = shared.core().contacts().unwrap_or_default();
    let now = Instant::now();
    for info in contacts {
        let waiting = shared.core().queued(info.id);
        for msg_id in waiting {
            // Kept too: a restart must not hold it back again.
            // 保存もする。再起動で、もう一度待たせないため。
            let _ = shared.core().set_leaves_at(&msg_id, shared.net.now());
            shared.dues().insert(msg_id, now);
        }
    }
}

/// The messages that may leave now, and how long the next of the others
/// still waits for the delay the user chose.
/// 今出してよいメッセージと、残りのうち次のものが、利用者の選んだ時間差のためにあとどれだけ
/// 待つか。
fn split_by_delay<N: Net>(
    shared: &Shared<N>,
    waiting: Vec<MsgId>,
) -> (Vec<MsgId>, Option<Duration>) {
    let mut ready = Vec::new();
    let mut held = None;
    for outgoing in waiting {
        // Asked for every one: a delay counts from when its message is
        // first seen, not from when the one before it left.
        // 全てについて尋ねる。時間差は、最初に見たときから数える。前のものが出たときからではない。
        let wait = shared.held_for(&outgoing);
        if held.is_some() {
            continue;
        }
        // What was written later waits behind it, so the order is kept.
        // 後から書いたものは、その後ろで待つ。順番を保つため。
        match wait.is_zero() {
            true => ready.push(outgoing),
            false => held = Some(wait),
        }
    }

    (ready, held)
}

/// Says on the board that messages for `contact` wait for the delay, or
/// that nothing is going on.
/// `contact` 宛てのメッセージが時間差のために待っていること、または何もしていないことを、
/// 書き留める。
fn note_held<N: Net>(shared: &Shared<N>, contact: ContactId, held: Option<Duration>) {
    // In the seconds the user chose, which tests shorten.
    // 利用者が選んだ秒数で数える。試験では、その 1 秒を短くしている。
    let second = shared.tuning.delay_second.as_millis().max(1);
    let state = held.map(|wait| {
        let seconds = wait.as_millis().div_ceil(second);
        Outbound::Held(shared.net.now() + seconds as u64)
    });
    if shared.board().outbound.get(&contact).copied() == state {
        return;
    }
    shared.note(|board| {
        board.outbound.remove(&contact);
        if let Some(state) = state {
            board.outbound.insert(contact, state);
        }
    });
}

fn has_mailbox<N: Net>(shared: &Shared<N>, contact: ContactId) -> bool {
    let targets = shared.core().deposit_targets(contact, shared.net.now());

    targets.is_ok_and(|(mailboxes, ..)| !mailboxes.is_empty())
}

/// True when every mailbox of `contact` is left alone after it was not
/// reached.
/// `contact` の預かり役の全てを、届かなかったために試さずに置いている間は真。
fn all_down<N: Net>(shared: &Shared<N>, contact: ContactId) -> bool {
    let targets = shared.core().deposit_targets(contact, shared.net.now());
    let Ok((mailboxes, ..)) = targets else {
        return false;
    };

    mailboxes
        .iter()
        .all(|(mailbox, _)| is_down(shared, &mailbox.onion))
}

/// Succeeds when one mailbox took the whole message: the user is told
/// "sent" then. The contact's other mailboxes get their copy beside it
/// (spec 6.4): the contact may fetch from any one of them.
/// 預かり役の 1 つがメッセージ全体を受け取れば成功。その時点で「送出済」になる。連絡先の
/// ほかの預かり役には、それとは別に写しを預ける。相手は、どれから取り出すか分からない。
async fn deposit<N: Net>(
    shared: &Shared<N>,
    contact: ContactId,
    outgoing: &Outgoing,
) -> Result<(), Error> {
    let (mailboxes, crs, direction) = shared.core().deposit_targets(contact, shared.net.now())?;
    let blobs = sc_mailbox::seal_message(&crs, direction, &outgoing.ciphertext)
        .map_err(|_| Error::Random)?;
    let blobs = Arc::new(blobs);

    let mut stored = Err(sc_tor::Error::Connect.into());
    let mut owed = Vec::new();
    for (mailbox, box_id) in mailboxes {
        // Without a key, anyone may connect: each box gets a lane of its
        // own, so the mailbox cannot tell that one device deposits for
        // several contacts, or owns a registration there (spec 6.5.5).
        // 鍵がなければ、誰でも接続できる預かり役。箱ごとに別のレーンを使い、同じ端末が複数の
        // 連絡先に預けていること、そこに登録を持つことを、預かり役に分からせない。
        let door = match mailbox.auth_sk {
            Some(key) => Door::Key(key),
            None => Door::lane(&mailbox.onion, &box_id.0),
        };
        if stored.is_ok() || is_down(shared, &mailbox.onion) {
            owed.push((mailbox.onion, door, box_id));
            continue;
        }
        let depot = Depot {
            contact: Some(contact),
            onion: &mailbox.onion,
            door,
        };
        // One success is enough; otherwise report the last failure.
        // 1 つ成功すれば十分。全て失敗なら、最後の失敗を知らせる。
        stored = put_all(shared, depot, box_id, &blobs).await;
        if stored.is_err() {
            owed.push((mailbox.onion, door, box_id));
        }
    }
    if stored.is_ok() {
        owe_copies(shared, owed, &blobs);
    }

    stored
}

/// One request to a mailbox, and its reply. 預かり役への要求 1 つと、その応答。
async fn ask<N: Net>(
    shared: &Shared<N>,
    line: &mut Line<N::Stream>,
    request: &Request,
) -> Result<Reply, Error> {
    line.send(request, shared.tuning.mailbox_reply).await?;

    line.reply(shared.tuning.mailbox_reply).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Put {
    /// The mailbox has every blob. 預かり役が、全ての塊を受け取った。
    Stored,
    /// The mailbox said no; the connection is still good. 預かり役が断った。接続は使える。
    Refused,
}

/// Puts the blobs through the connection kept for this mailbox, or through a
/// new one when there is none or it has died.
/// この預かり役のために保ってある接続で、塊を預ける。接続がないか切れていれば、作り直す。
async fn put_all<N: Net>(
    shared: &Shared<N>,
    depot: Depot<'_>,
    id: BoxId,
    blobs: &[Vec<u8>],
) -> Result<(), Error> {
    let Depot {
        contact,
        onion,
        door,
    } = depot;
    let note = |state| {
        if let Some(contact) = contact {
            note_outbound(shared, contact, state);
        }
    };
    note(Outbound::Depositing);
    let put = match put_on_kept(shared, onion, door, id, blobs).await {
        Some(put) => put,
        None => {
            note(Outbound::Connecting);
            let asked = Instant::now();
            let reached = reach(shared, onion, door).await;
            if reached.is_err() {
                note_down(shared, onion);
            }
            let stream = reached?;
            shared.down().remove(onion);
            log::info!("deposit: connected after {:.1?}", asked.elapsed());
            note(Outbound::Depositing);
            let mut line = Line::new(stream, shared.net.lines(), onion, door);
            put_on(shared, &mut line, id, blobs).await?
        }
    };

    match put {
        Put::Stored => Ok(()),
        Put::Refused => Err(Error::Mailbox),
    }
}

/// A contact's mailbox, and whose messages go there. 連絡先の預かり役と、その宛先の連絡先。
#[derive(Clone, Copy)]
struct Depot<'a> {
    /// `None` for a copy: the screens show nothing of it. 写しでは `None`。画面には出さない。
    contact: Option<ContactId>,
    onion: &'a str,
    door: Door,
}

fn note_outbound<N: Net>(shared: &Shared<N>, contact: ContactId, state: Outbound) {
    shared.note(|board| {
        board.outbound.insert(contact, state);
    });
}

async fn put_on_kept<N: Net>(
    shared: &Shared<N>,
    onion: &str,
    door: Door,
    id: BoxId,
    blobs: &[Vec<u8>],
) -> Option<Put> {
    let mut line = Line::parked(shared.net.lines(), onion, door)?;
    // An earlier run may have stopped before it read a reply.
    // 前回、応答を読む前に止まったかもしれない。
    let owed = line.owed();
    line.skip(owed, resume_wait(shared)).await.ok()?;

    put_on(shared, &mut line, id, blobs).await.ok()
}

fn resume_wait<N: Net>(shared: &Shared<N>) -> Duration {
    shared.tuning.mailbox_reply.min(RESUME_WAIT)
}

async fn put_on<N: Net>(
    shared: &Shared<N>,
    line: &mut Line<N::Stream>,
    id: BoxId,
    blobs: &[Vec<u8>],
) -> Result<Put, Error> {
    for blob in blobs {
        let request = Request::open(Op::Put {
            id,
            blob: blob.clone(),
        });
        if ask(shared, line, &request).await? != Reply::Done {
            return Ok(Put::Refused);
        }
    }

    Ok(Put::Stored)
}

// ---- watching my mailboxes ----

/// My end of the connection to one of my mailboxes.
/// 自分の預かり役 1 つとの接続の、こちら側。
struct Post<S> {
    index: usize,
    line: Line<S>,
    owner: sc_mailbox::OwnerKey,
    /// What the mailbox has been told on this connection. この接続で、預かり役に伝えた内容。
    known: Registration,
    changes: watch::Receiver<u64>,
    /// Parts fetched whose message is not whole yet, by box and number:
    /// they stay at the mailbox, and are not fetched a second time.
    /// 取り出したが、メッセージがまだそろわない部分。箱と番号ごと。預かり役に残してあり、
    /// 2 回は取り出さない。
    leftovers: BTreeMap<(BoxId, u64), Leftover>,
}

/// One part that waits for the rest of its message. メッセージの残りを待つ部分 1 つ。
struct Leftover {
    kind: FrameKind,
    body: Vec<u8>,
    /// When it was first fetched. 最初に取り出した時刻。
    since: Instant,
}

// A part is given up when the rest has not come after this many holds
// (20 minutes): the sender deposits a whole message again, never the
// missing parts alone, and a deposit takes minutes at most.
// 残りが、待ち時間のこの回数分（20 分）届かない部分は、あきらめる。送り手が預け直すのは
// メッセージの全体で、足りない部分だけではない。預け入れは、長くても数分で終わる。
const LEFTOVER_HOLDS: u32 = 20;
// Parts kept per box: two long messages. More are given up, oldest first.
// 箱ごとに持つ部分の数。長い文 2 通分。超えたら、古いものからあきらめる。
const LEFTOVERS_PER_BOX: usize = 16;

/// Requests that were written and not yet answered. 書いたが、まだ応答のない要求。
#[derive(Default)]
struct Told {
    requests: usize,
    retired: Vec<[u8; 32]>,
    /// Boxes a public mailbox was asked to take back. 公開の預かり役に取り消させた箱。
    dropped: Vec<BoxId>,
}

impl Told {
    fn add(&mut self, more: Told) {
        self.requests += more.requests;
        self.retired.extend(more.retired);
        self.dropped.extend(more.dropped);
    }
}

/// Keeps one connection to each of my mailboxes, so a deposit is collected
/// when it arrives, and a new contact is registered without a new connection.
/// 自分の預かり役それぞれに接続を 1 本保つ。預け入れは届いた時点で受け取り、新しい連絡先は
/// 接続を作り直さずに登録する。
///
/// ```text
///  dial ─▶ tell boxes and keys ─▶ Wait ─▶ (held until a blob arrives) ─▶ Get… ─▶ Ack ─┐
///   ▲              ▲                │                                                │
///   │              │                └─ contacts changed: tell now, the Wait ends     │
///   └── on failure └─────────────────────────────────────────────────────────────────┘
/// ```
async fn watch_all<N: Net>(shared: Arc<Shared<N>>) {
    loop {
        let count = shared.core().own_mailboxes().len();
        let watchers = (0..count).map(|index| watch_loop(&shared, index));
        tokio::select! {
            _ = futures::future::join_all(watchers), if count > 0 => {}
            () = shared.paired.notified() => {}
        }
    }
}

/// Tries in a row that reach nothing before the owner is told (spec 6.1).
/// 持ち主に不通を伝えるまでの、届かなかった試行の連続回数。
const DOWN_AFTER: u32 = 2;

async fn watch_loop<N: Net>(shared: &Shared<N>, index: usize) {
    let mut failures = 0;
    let mut unreached = 0;
    loop {
        let began = Instant::now();
        // A mailbox shown as down stays so until it has answered.
        // 不通と出した預かり役は、応答があるまで、不通のままにする。
        if unreached < DOWN_AFTER {
            note_inbox(shared, index, Inbox::Connecting);
        }
        if let Err(error) = watch(shared, index).await {
            log::warn!("mailbox: watch ended: {error}");
            // Shown at once: no later try brings the registration back.
            // すぐに出す。試し直しても、登録は戻らない。
            if error == Error::NotOwner {
                note_inbox(shared, index, Inbox::Lost);
            }
        }
        // Counted by what was reached, not by time: a try at a mailbox
        // that is gone takes about a minute on Tor.
        // 時間ではなく、届いたかどうかで数える。なくなった預かり役への試行は、Tor では約 1 分かかる。
        unreached = match shared.board().inboxes.get(&index) {
            Some(Inbox::Watching) => 0,
            _ => unreached + 1,
        };
        if unreached >= DOWN_AFTER {
            note_inbox(shared, index, Inbox::Down);
        }
        // A period that outlasted one wait was no failure.
        // 待ち 1 回分より長く続いた接続は、失敗に数えない。
        failures = match began.elapsed() < shared.tuning.mailbox_hold {
            true => failures + 1,
            false => 0,
        };
        tokio::time::sleep(watch_pause(shared, index, failures)).await;
    }
}

/// The pause before my mailbox number `index` is tried again. A public
/// mailbox that is down, or has dropped the registration, is tried less and
/// less often: it serves many, and all of them would come at once.
/// `index` 番目の自分の預かり役を、次に試すまでの待ち時間。止まっている、または登録を消した
/// 公開の預かり役は、だんだん間を空けて試す。多数が使うので、全員が一斉に来ることになる。
fn watch_pause<N: Net>(shared: &Shared<N>, index: usize, failures: u32) -> Duration {
    let retry = shared.tuning.dial_retry;

    match shared.core().mailbox_door(index) {
        Ok(Door::Lane(_)) => backoff(retry, failures),
        _ => retry,
    }
}

/// One connected period at my mailbox number `index`; returns when it breaks.
/// `index` 番目の自分の預かり役との、接続 1 回分。切れたら戻る。
async fn watch<N: Net>(shared: &Shared<N>, index: usize) -> Result<(), Error> {
    let handed = shared.handover().take_if(|post| post.index == index);
    let kept = match handed {
        Some(post) => Some(post),
        None => resume(shared, index).await,
    };
    let mut post = match kept {
        Some(post) => post,
        None => connect(shared, index).await?,
    };

    public::learn_directory(shared, &mut post).await?;

    // The first question is answered at once, so the user learns that
    // nothing more is waiting.
    // 最初の問い合わせにはすぐ答えさせる。もう何も残っていないことを、利用者に伝えるため。
    let mut hold = Duration::ZERO;
    note_inbox(shared, index, Inbox::Collecting);
    let mut stale_rounds = 0;

    loop {
        // The boxes move on with the days, so look again on every round.
        // 箱は日ごとに変わるので、毎回確かめる。
        post.changes.borrow_and_update();
        let told = tell(shared, &mut post).await?;
        confirm(shared, &mut post, told).await?;

        let Collected { touched, listing } = collect(shared, &mut post, hold).await?;
        hold = shared.tuning.mailbox_hold;
        note_inbox(shared, index, Inbox::Watching);
        // What arrived may have queued receipts. 届いたものが、受領を送出待ちに入れたかもしれない。
        if !touched.is_empty() {
            shared.wake();
        }
        touched
            .into_iter()
            .for_each(|contact| shared.emit(Event::Chat(contact)));

        stale_rounds = match listing {
            Listing::Stale => stale_rounds + 1,
            Listing::Moved => 0,
        };
        rest_while_stale(shared, &mut post, stale_rounds).await;
    }
}

/// Pauses before the next look when the last `stale_rounds` found only
/// parts that are known already. The mailbox answers at once while
/// anything lies in a box, so without a pause the looks follow each other
/// without end.
/// 直前の `stale_rounds` 回が、既に知っている部分しか見つけなかったときに、次の確認まで
/// 待つ。箱に何かがある間、預かり役はすぐに答えるので、待たないと、確認が切れ目なく続く。
async fn rest_while_stale<N: Net>(
    shared: &Shared<N>,
    post: &mut Post<N::Stream>,
    stale_rounds: u32,
) {
    if stale_rounds == 0 {
        return;
    }
    let pause = backoff(shared.tuning.dial_retry, stale_rounds).min(shared.tuning.mailbox_hold);
    // A change of the contacts is told without waiting. 連絡先の変更は、待たずに伝える。
    tokio::select! {
        () = tokio::time::sleep(pause) => {}
        _ = post.changes.changed() => {}
    }
}

fn note_inbox<N: Net>(shared: &Shared<N>, index: usize, state: Inbox) {
    let shown = shared.board().inboxes.get(&index).copied();
    // Lost stays until an owner's request is answered: reaching the mailbox
    // again proves nothing.
    // 「登録なし」は、持ち主の要求に応答があるまで残す。届くだけでは、何も分からない。
    let stays_lost = shown == Some(Inbox::Lost) && state != Inbox::Watching;
    if shown == Some(state) || stays_lost {
        return;
    }
    shared.note(|board| {
        board.inboxes.insert(index, state);
    });
}

async fn connect<N: Net>(shared: &Shared<N>, index: usize) -> Result<Post<N::Stream>, Error> {
    let (onion, _, owner) = shared.core().mailbox_owner(index, shared.net.now())?;
    let door = shared.core().mailbox_door(index)?;
    let asked = Instant::now();
    let stream = reach(shared, &onion, door).await?;
    log::info!("mailbox: connected after {:.1?}", asked.elapsed());

    Ok(Post {
        index,
        line: Line::new(stream, shared.net.lines(), &onion, door),
        owner,
        known: Registration::default(),
        changes: shared.roster.subscribe(),
        leftovers: BTreeMap::new(),
    })
}

/// Goes on with the connection kept from before the lock, if it answers.
/// The mailbox may still hold back the reply to the last `Wait`; telling it
/// the registration again ends that.
/// 施錠の前から保ってある接続が応えれば、それを使い続ける。預かり役は、最後の `Wait` への
/// 応答をまだ待たせているかもしれない。登録を伝え直すと、その待ちは終わる。
async fn resume<N: Net>(shared: &Shared<N>, index: usize) -> Option<Post<N::Stream>> {
    let now = shared.net.now();
    let (onion, _, owner) = shared.core().mailbox_owner(index, now).ok()?;
    let door = shared.core().mailbox_door(index).ok()?;
    let line = Line::parked(shared.net.lines(), &onion, door)?;
    let owed = line.owed();
    let mut post = Post {
        index,
        line,
        owner,
        known: Registration::default(),
        changes: shared.roster.subscribe(),
        leftovers: BTreeMap::new(),
    };

    let told = tell(shared, &mut post).await.ok()?;
    post.line.skip(owed, resume_wait(shared)).await.ok()?;
    confirm(shared, &mut post, told).await.ok()?;
    log::info!("mailbox: went on with the connection kept");

    Some(post)
}

/// Writes what the mailbox does not know yet: new boxes, new deposit keys,
/// keys to revoke (spec 6.3), and at a public mailbox the boxes to take
/// back, before the new ones so that the total never passes the limit
/// (spec 6.5.2). The replies are read by [`confirm`].
/// 預かり役がまだ知らない内容を書く。新しい箱、新しい預け入れ用の鍵、取り消す鍵（仕様 6.3）。
/// 公開の預かり役では、取り消す箱も書く。合計が上限を超えないよう、新しい箱より先に書く
/// （仕様 6.5.2）。応答は `confirm` が読む。
async fn tell<N: Net>(shared: &Shared<N>, post: &mut Post<N::Stream>) -> Result<Told, Error> {
    let wanted = shared.core().registration(post.index, shared.net.now())?;
    let ids: Vec<BoxId> = wanted
        .boxes
        .difference(&post.known.boxes)
        .copied()
        .collect();
    let added = wanted.keys.difference(&post.known.keys);

    let mut ops: Vec<Op> = added.map(|pk| Op::AuthAdd { pk: *pk }).collect();
    ops.extend(wanted.retired.iter().map(|pk| Op::AuthDel { pk: *pk }));
    ops.extend(box_ops(&wanted.dropped, &ids));

    let told = Told {
        requests: ops.len(),
        retired: wanted.retired.clone(),
        dropped: wanted.dropped.clone(),
    };
    for op in ops {
        let request = post.owner.sign(op);
        shared
            .core()
            .save_mailbox_counter(post.index, &post.owner)?;
        post.line
            .send(&request, shared.tuning.mailbox_reply)
            .await?;
    }
    post.known = wanted;

    Ok(told)
}

/// The requests that take back the boxes `dropped` and then register the
/// boxes `added`.
/// 箱 `dropped` を取り消し、その後に箱 `added` を登録する要求。
fn box_ops(dropped: &[BoxId], added: &[BoxId]) -> Vec<Op> {
    let taken_back = dropped.chunks(BOX_LIST_MAX);
    let registered = added.chunks(BOX_LIST_MAX);
    let taken_back = taken_back.map(|ids| Op::BoxDel { ids: ids.to_vec() });
    let registered = registered.map(|ids| Op::BoxAdd { ids: ids.to_vec() });

    taken_back.chain(registered).collect()
}

/// The error for a reply that is not the one asked for. A mailbox that
/// does not know the owner gets one of its own: the watcher shows it.
/// 求めたものでない応答に対するエラー。持ち主を知らない預かり役には、専用のものを返す。
/// 見張りが、それを画面に出す。
fn unasked(reply: &Reply) -> Error {
    match reply {
        Reply::Refused(Refusal::NotOwner) => Error::NotOwner,
        _ => Error::Mailbox,
    }
}

/// Reads the replies to what [`tell`] wrote. `tell` が書いた要求への応答を読む。
async fn confirm<N: Net>(
    shared: &Shared<N>,
    post: &mut Post<N::Stream>,
    told: Told,
) -> Result<(), Error> {
    for _ in 0..told.requests {
        let reply = post.line.reply(shared.tuning.mailbox_reply).await?;
        if reply != Reply::Done {
            return Err(unasked(&reply));
        }
    }

    shared.core().forget_retired(post.index, &told.retired)?;

    shared.core().forget_dropped(post.index, &told.dropped)
}

/// What a look into my boxes brought. 自分の箱を確認した結果。
struct Collected {
    /// Contacts whose chat changed. トークが変わった連絡先。
    touched: BTreeSet<ContactId>,
    listing: Listing,
}

/// What the mailbox listed. 預かり役が一覧に出したもの。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    /// Nothing, or something that was not fetched before.
    /// 何もない。または、まだ取り出していないものがあった。
    Moved,
    /// Only parts fetched before, whose messages are not whole yet.
    /// 前に取り出した、まだそろわない部分だけ。
    Stale,
}

/// Waits until something lies in my boxes, then fetches it. A change of the
/// contacts is told to the mailbox at once, which ends the wait.
/// 自分の箱に何かが届くまで待ち、取り出す。連絡先が変わったら、すぐ預かり役に伝える。
/// それで待ちは終わる。
async fn collect<N: Net>(
    shared: &Shared<N>,
    post: &mut Post<N::Stream>,
    hold: Duration,
) -> Result<Collected, Error> {
    let boxes = shared.core().poll_boxes(post.index, shared.net.now())?;
    let ids: Vec<BoxId> = boxes.iter().map(|(id, _)| *id).collect();
    let hold_ms = u32::try_from(hold.as_millis()).unwrap_or(u32::MAX);

    let request = post.owner.sign(Op::Wait { ids, hold_ms });
    shared
        .core()
        .save_mailbox_counter(post.index, &post.owner)?;
    post.line
        .send(&request, shared.tuning.mailbox_reply)
        .await?;

    let mut told = Told::default();
    let listed = loop {
        tokio::select! {
            reply = post.line.reply(hold + shared.tuning.mailbox_reply) => break reply?,
            Ok(()) = post.changes.changed() => told.add(tell(shared, post).await?),
        }
    };
    confirm(shared, post, told).await?;
    let Reply::Listed(per_box) = listed else {
        return Err(unasked(&listed));
    };

    let mut touched = BTreeSet::new();
    let mut listed = BTreeSet::new();
    let (mut fresh, mut stale) = (0, 0);
    for ((id, contact), seqs) in boxes.into_iter().zip(per_box) {
        // A box that only fills the list belongs to no contact (spec 6.5.2).
        // 一覧を埋めるだけの箱は、どの連絡先のものでもない（仕様 6.5.2）。
        let Some(contact) = contact else { continue };
        if seqs.is_empty() {
            continue;
        }
        listed.extend(seqs.iter().map(|seq| (id, *seq)));
        let known = |seq: &u64| post.leftovers.contains_key(&(id, *seq));
        if seqs.iter().all(known) {
            stale += 1;
        } else {
            fresh += 1;
            note_inbox(shared, post.index, Inbox::Collecting);
        }

        if fetch_box(shared, post, id, contact, &seqs).await? {
            touched.insert(contact);
        }
    }
    // What is no longer listed is gone from the mailbox. 一覧から消えたものは、預かり役にもうない。
    post.leftovers.retain(|key, _| listed.contains(key));
    let listing = match (fresh, stale) {
        (0, 1..) => Listing::Stale,
        _ => Listing::Moved,
    };

    Ok(Collected { touched, listing })
}

/// Fetches the blobs of one box that were not fetched before, hands whole
/// messages to the core, then has the mailbox delete what was used and what
/// is given up.
/// 箱 1 つの、まだ取り出していない塊を取り出し、そろったメッセージを中心部分に渡してから、
/// 使った分と、あきらめる分を、預かり役に消させる。
async fn fetch_box<N: Net>(
    shared: &Shared<N>,
    post: &mut Post<N::Stream>,
    id: BoxId,
    contact: ContactId,
    seqs: &[u64],
) -> Result<bool, Error> {
    let mut parts = Vec::new();
    let mut gone = Vec::new();
    for seq in seqs {
        if let Some(kept) = post.leftovers.get(&(id, *seq)) {
            parts.push((*seq, kept.kind, kept.body.clone()));
            continue;
        }
        let request = post.owner.sign(Op::Get { id, seq: *seq });
        shared
            .core()
            .save_mailbox_counter(post.index, &post.owner)?;
        let reply = ask(shared, &mut post.line, &request).await?;
        let Reply::Blob(blob) = reply else {
            return Err(unasked(&reply));
        };
        // A blob that does not open is deleted: no key will ever open it,
        // and left there it is listed, and fetched, on every round.
        // 開けない塊は消す。どの鍵でも開けることはなく、残すと、毎回一覧に出て、取り出される。
        let Ok((kind, body)) = shared.core().open_blob(contact, &blob) else {
            log::warn!("mailbox: a blob did not open");
            gone.push(*seq);
            continue;
        };
        parts.push((*seq, kind, body));
    }

    let joined = sc_mailbox::join_parts(&parts);
    let mut changed = false;
    for ciphertext in &joined.messages {
        let received = shared.core().receive(contact, ciphertext, shared.net.now());
        log::info!("mailbox: message collected, stored: {}", received.is_ok());
        let changes = received?;
        changed |= changes.any();
        shared.announce(&changes);
    }
    let grace = shared.tuning.mailbox_hold * LEFTOVER_HOLDS;
    gone.extend(keep_leftovers(post, id, parts, &joined.done, grace));
    gone.extend(joined.done);
    if gone.is_empty() {
        return Ok(changed);
    }

    let seqs = gone;
    let request = post.owner.sign(Op::Ack { id, seqs });
    shared
        .core()
        .save_mailbox_counter(post.index, &post.owner)?;
    ask(shared, &mut post.line, &request).await?;
    Ok(changed)
}

/// Remembers the parts of box `id` that are not in `done`, and returns the
/// numbers of those that are given up: a large blob is a whole message by
/// itself, so one that completed nothing never will; a small part goes
/// when it has waited for `grace`, or when the box holds too many.
/// 箱 `id` の部分のうち、`done` にないものを覚える。あきらめるものの番号を返す。大きい塊は、
/// 1 つでメッセージの全体なので、そろわなかったものは、この先もそろわない。小さい部分は、
/// `grace` だけ待ったとき、または箱に多すぎるときに、あきらめる。
fn keep_leftovers<S>(
    post: &mut Post<S>,
    id: BoxId,
    parts: Vec<(u64, FrameKind, Vec<u8>)>,
    done: &[u64],
    grace: Duration,
) -> Vec<u64> {
    let now = Instant::now();
    let mut given_up = Vec::new();
    let mut kept = 0;
    // The newest first: the oldest are the ones over the limit.
    // 新しいものから見る。上限を超えるのは、古いもの。
    for (seq, kind, body) in parts.into_iter().rev() {
        let key = (id, seq);
        if done.contains(&seq) {
            post.leftovers.remove(&key);
            continue;
        }
        let since = post.leftovers.get(&key).map_or(now, |part| part.since);
        let small = body.len() <= sc_proto::BLOCK_LEN;
        let waits = small && now.duration_since(since) < grace && kept < LEFTOVERS_PER_BOX;
        if !waits {
            post.leftovers.remove(&key);
            given_up.push(seq);
            continue;
        }
        kept += 1;
        let part = Leftover { kind, body, since };
        post.leftovers.entry(key).or_insert(part);
    }

    given_up
}

async fn pair_mailbox<N: Net>(shared: &Shared<N>, label: &str, qr: &PairQr) -> Result<(), Error> {
    let admin = sc_tor::AuthKey::generate();
    let mut mrk = [0u8; 32];
    sc_crypto::fill(&mut mrk).map_err(|_| Error::Random)?;

    let admin_pk = admin.public();
    let request = Request::open(Op::Pair {
        proof: qr.proof(&admin_pk, &mrk),
        admin_pk,
        mrk,
    });
    // A mailbox that was just started may not be reachable on the first try.
    // 起動した直後の預かり役は、1 回目では届かないことがある。
    // The connection is kept under the owner's key: the watcher goes on with it.
    // 接続は、持ち主の鍵の名義で保つ。見張りが引き継ぐ。
    let stream = dial_with_retry(shared, &qr.onion, Door::Key(qr.pair_auth_sk)).await?;
    let admin_door = Door::Key(admin.to_bytes());
    let mut line = Line::new(stream, shared.net.lines(), &qr.onion, admin_door);
    match ask(shared, &mut line, &request).await? {
        Reply::Done => {}
        Reply::Refused(Refusal::NoPairing) => return Err(Error::NoPairing),
        _ => return Err(Error::Mailbox),
    }

    shared.core().add_mailbox(label, qr, &admin, mrk)?;
    shared.emit(Event::Contacts);

    // Register now, on this connection: the app may be closed at any moment,
    // and until the boxes exist every deposit is refused. A failure here is
    // made up for by the watcher.
    // この接続のうちに登録する。アプリはいつ閉じられるか分からず、箱ができるまで預け入れは
    // 全て断られる。ここで失敗しても、見張りが登録する。
    let mut post = Post {
        index: shared.core().own_mailboxes().len() - 1,
        line,
        owner: sc_mailbox::OwnerKey::new(sc_crypto::Secret::new(mrk), 0),
        known: Registration::default(),
        changes: shared.roster.subscribe(),
        leftovers: BTreeMap::new(),
    };
    let registered = match tell(shared, &mut post).await {
        Ok(told) => confirm(shared, &mut post, told).await,
        Err(error) => Err(error),
    };
    match registered {
        Ok(()) => *shared.handover() = Some(post),
        Err(error) => log::warn!("mailbox: not registered at pairing: {error}"),
    }

    Ok(())
}

/// Connects to a service this device connects to again and again. The
/// descriptor stored at an earlier connection is handed in first, and the
/// one that worked is stored.
/// 何度も接続するサービスにつなぐ。以前の接続で保存した記述子を先に渡し、使えた記述子を
/// 保存する。
async fn reach<N: Net>(
    shared: &Shared<N>,
    onion: &str,
    door: Door,
) -> Result<N::Stream, sc_tor::Error> {
    let stored = shared.core().descriptor(onion);
    if let Some(stored) = &stored {
        shared.net.offer_descriptor(onion, stored);
    }
    let stream = dial(shared, onion, door).await?;

    if let Some(used) = shared.net.descriptor(onion)
        && let Err(error) = shared.core().keep_descriptor(onion, used)
    {
        log::info!("descriptor not stored: {error}");
    }

    Ok(stream)
}

async fn dial<N: Net>(
    shared: &Shared<N>,
    onion: &str,
    door: Door,
) -> Result<N::Stream, sc_tor::Error> {
    match door {
        Door::Key(auth_sk) => shared.net.dial(onion, Some(auth_sk)).await,
        Door::Lane(lane) => shared.net.dial_apart(onion, lane).await,
    }
}

async fn dial_with_retry<N: Net>(
    shared: &Shared<N>,
    onion: &str,
    door: Door,
) -> Result<N::Stream, Error> {
    let mut last = sc_tor::Error::Connect;
    for _ in 0..PAIR_DIAL_TRIES {
        match dial(shared, onion, door).await {
            Ok(stream) => return Ok(stream),
            Err(error) => last = error,
        }
        tokio::time::sleep(shared.tuning.dial_retry).await;
    }

    Err(last.into())
}

// ---- exchange over Tor (spec 14.3) ----

/// What the inviting side publishes while it waits. 招待した側が、待つ間に公開するもの。
struct Inviting {
    id: [u8; INVITE_ID_LEN],
    onion: sc_tor::OnionKey,
    auth_pk: [u8; 32],
}

/// Takes the invitation's onion down when the task ends or is aborted.
/// タスクが終わるか中断されたときに、招待用のオニオンを片付ける。
struct InviteService<N: Net> {
    shared: Arc<Shared<N>>,
    nickname: String,
}

impl<N: Net> Drop for InviteService<N> {
    fn drop(&mut self) {
        self.shared.net.forget_service(&self.nickname);
    }
}

fn invite_name(id: &[u8; INVITE_ID_LEN]) -> String {
    let hex: String = id
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect();

    format!("i{hex}")
}

/// Publishes the invitation's onion, waits for the invited side and runs
/// the exchange as the side that knows the digits.
/// 招待用のオニオンを公開し、招待した相手を待ち、番号を知っている側として交換を行う。
async fn invite_host<N: Net>(shared: Arc<Shared<N>>, inviting: Inviting) {
    let nickname = invite_name(&inviting.id);
    let _service = InviteService {
        shared: shared.clone(),
        nickname: nickname.clone(),
    };
    let mut host = loop {
        let hosted = shared
            .net
            .host(&nickname, &inviting.onion, &[inviting.auth_pk]);
        match hosted {
            Ok(host) => break host,
            Err(_) => tokio::time::sleep(shared.tuning.dial_retry).await,
        }
    };
    shared.emit(Event::Enrol(Enrol::Waiting));

    let mut stream = loop {
        match N::accept(&mut host).await {
            Ok(stream) => break stream,
            Err(_) => tokio::time::sleep(shared.tuning.dial_retry).await,
        }
    };
    shared.emit(Event::Enrol(Enrol::Connected));

    let answered = async {
        let kx0 = shared.core().invite_answer(&inviting.id)?;
        write_packet(&mut stream, &kx0).await?;
        let sas = kx_pump(&shared, &mut stream).await?;
        // The last message is on its way: wait for the peer to hang up.
        // 最後のメッセージを送った。相手が切るのを待つ。
        let _ = tokio::time::timeout(KX_LINGER, read_packet(&mut stream)).await;

        Ok(sas)
    };
    enrol_done(&shared, answered.await);
}

/// Connects to the invitation's onion and runs the exchange as the side
/// that typed the digits.
/// 招待用のオニオンに接続し、番号を入力した側として交換を行う。
async fn invite_dial<N: Net>(shared: Arc<Shared<N>>, invite: Invite) {
    shared.emit(Event::Enrol(Enrol::Waiting));
    // The two open their screens at about the same time, not at the same
    // moment: keep trying.
    // 2 人は、だいたい同じ時刻に画面を開く。同時ではないので、試し続ける。
    let mut stream = loop {
        match shared.net.dial(&invite.onion, Some(invite.auth_sk)).await {
            Ok(stream) => break stream,
            Err(_) => tokio::time::sleep(shared.tuning.dial_retry).await,
        }
    };
    shared.emit(Event::Enrol(Enrol::Connected));

    let done = kx_pump(&shared, &mut stream).await;
    enrol_done(&shared, done);
}

/// Carries the exchange's messages until the emoji exist.
/// 絵記号ができるまで、交換のメッセージを運ぶ。
async fn kx_pump<N: Net>(
    shared: &Shared<N>,
    stream: &mut N::Stream,
) -> Result<[u8; SAS_SYMBOLS], Error> {
    loop {
        let read = tokio::time::timeout(KX_STEP_WAIT, read_packet(stream)).await;
        let message = read.map_err(|_| Error::Tor(sc_tor::Error::Closed))??;
        let progress = shared.core().kx_receive(&message, shared.net.now())?;
        for reply in &progress.send {
            write_packet(stream, reply).await?;
        }
        if let Some(sas) = progress.sas {
            return Ok(sas);
        }
    }
}

fn enrol_done<N: Net>(shared: &Shared<N>, done: Result<[u8; SAS_SYMBOLS], Error>) {
    let state = match done {
        Ok(sas) => Enrol::Sas(sas),
        Err(error) => {
            log::info!("exchange over Tor failed: {error}");
            shared.core().kx_cancel();
            Enrol::Failed
        }
    };
    shared.emit(Event::Enrol(state));
}

fn random_below(max: Duration) -> Duration {
    let mut raw = [0u8; 8];
    let millis = max.as_millis() as u64;
    if millis == 0 || sc_crypto::fill(&mut raw).is_err() {
        return Duration::ZERO;
    }

    Duration::from_millis(u64::from_be_bytes(raw) % millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_pause_grows_after_many_failures() {
        let retry = Duration::from_secs(5);

        assert_eq!(link_pause(retry, 0), retry);
        assert_eq!(link_pause(retry, LINK_QUICK_TRIES - 1), retry);
        assert_eq!(link_pause(retry, LINK_QUICK_TRIES), retry * 2);
        assert_eq!(
            link_pause(retry, LINK_QUICK_TRIES * 2),
            retry * LINK_PAUSE_FACTOR_MAX
        );
        assert_eq!(link_pause(retry, u32::MAX), retry * LINK_PAUSE_FACTOR_MAX);
    }

    /// The first registration of many contacts names more boxes than one
    /// request may: the mailbox reads no request longer than a picture.
    #[test]
    fn many_boxes_are_registered_in_several_requests() {
        let boxes: Vec<BoxId> = (0..2 * BOX_LIST_MAX + 1)
            .map(|n| BoxId([n as u8; 32]))
            .collect();

        let ops = box_ops(&boxes[..1], &boxes);

        let added = |op: &Op| match op {
            Op::BoxAdd { ids } => ids.clone(),
            _ => Vec::new(),
        };
        assert_eq!(
            ops[0],
            Op::BoxDel {
                ids: vec![boxes[0]]
            }
        );
        assert_eq!(ops.len(), 4);
        assert!(ops.iter().all(|op| added(op).len() <= BOX_LIST_MAX));
        assert_eq!(ops.iter().flat_map(added).collect::<Vec<_>>(), boxes);
        assert!(box_ops(&[], &[]).is_empty());
    }
}
