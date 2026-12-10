use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use arti_client::config::{CfgPath, Reconfigure, TorClientConfig, TorClientConfigBuilder};
use arti_client::{DataStream, IsolationToken, KeystoreSelector, StreamPrefs, TorClient};
use futures::StreamExt;
use futures::stream::BoxStream;
use rand::seq::SliceRandom;
use safelog::DisplayRedacted;
use tor_hscrypto::pk::{HsId, HsIntroPtSessionIdKeypair, HsSvcNtorKeypair};
use tor_hsservice::config::{OnionServiceConfig, OnionServiceConfigBuilder};
use tor_hsservice::{RunningOnionService, StreamRequest, handle_rend_requests};
use tor_keymgr::{ArtiPath, KeyMgr, KeyPathPattern, KeystoreEntry};
use tor_llcrypto::pk::{curve25519, ed25519};
use tor_netdir::Timeliness;
use tor_rtcompat::PreferredRuntime;

use crate::Error;
use crate::keys::{AUTH_KEY_LEN, AuthKey, OnionKey, SERVICE_KEY_LEN, allowed_client, parse_onion};
use crate::progress;

/// The one virtual port every onion service of this protocol uses.
/// このプロトコルのオニオンサービスが使う、ただ 1 つの仮想ポート。
pub const ONION_PORT: u16 = 80;

// Keys stay in memory; our own store keeps them encrypted, Arti's files would not.
// 鍵はメモリー上にだけ置く。Arti のファイルは暗号化されないので、自前の保存を使う。
const KEYSTORE_TOML: &str = "[storage.keystore.primary]\nkind = \"ephemeral\"\n";

// Tor learns how long circuits take and gives up on slower ones. On a fast
// line it learned about 1.5 s, and an onion service then failed to build most
// of the circuits it owes its callers, who waited in vain. This floor keeps
// the slower circuits.
// Tor は回線を作る時間を学習し、遅い回線を捨てる。速い回線では約 1.5 秒と学習し、オニオン
// サービスが、相手に返す回線のほとんどを作れなかった（相手は待ち続けた）。この下限で、
// 遅い回線も使う。
// C Tor pads the auth-client lines of a descriptor to a multiple of this
// (rend-spec-v3 2.5.1.2). Arti writes one line per key and no more.
// C Tor は、記述子の auth-client 行をこの倍数まで埋める。Arti は鍵の数だけしか書かない。
const AUTH_CLIENTS_STEP: usize = 16;

const CIRCUIT_TIMEOUT_PARAM: &str = "cbtmintimeout";
const CIRCUIT_TIMEOUT_MIN_MS: i32 = 10_000;
// Until Tor has learned how long circuits take, it waits a full minute for
// each. An entry relay that is too busy drops the request without a word,
// and every such circuit then cost that minute before another was tried.
// Above the floor on purpose: after a run of timeouts Tor doubles this wait
// whenever its learned value has reached it, and the learned value is
// usually the floor. Arti applies the parameter only with our change to
// tor-circmgr (vendor/tor-circmgr/CHANGES.md).
// Tor は、回線を作る時間を学習するまで、1 本ごとに 1 分待つ。混んでいる入口の中継は、
// 依頼を黙って捨てる。そのたびに、次を試すまで 1 分かかっていた。
// 下限より大きくしてある。時間切れが続くと、Tor は学習した値がこの値に届いているたびに
// この値を倍にし、学習した値はたいてい下限になるため。Arti がこの設定を使うのは、
// tor-circmgr に入れた変更があるときだけ（vendor/tor-circmgr/CHANGES.md）。
const CIRCUIT_TIMEOUT_FIRST_PARAM: &str = "cbtinitialtimeout";
const CIRCUIT_TIMEOUT_FIRST_MS: i32 = 15_000;

// Where Arti files the two keys of each introduction point, by path ending.
// Arti が紹介点ごとの 2 つの鍵を置く場所。パスの末尾で見分ける。
const SESSION_KEY_MARK: &str = "/ipts/k_sid+";
const NTOR_KEY_MARK: &str = "/ipts/k_hss_ntor+";

/// Marks a [`Carried`] item as a state file. [`Carried`] が状態のファイルであることを示す。
pub const STATE_PREFIX: &str = "state/";
// Where Tor keeps the records of its onion services, under the state
// directory, and the files of one service that matter after a restart.
// 状態のフォルダーの中で、Tor がオニオンサービスの記録を置く場所と、再起動の後に要るファイル。
const SERVICES_DIR: &str = "hss";
const SERVICE_FILES: [&str; 2] = ["ipts.json", "iptpub.json"];

const CHANNELS_POLL: Duration = Duration::from_millis(100);
// How long a stopped client may take to let go of its state files.
// 止めたクライアントが、状態のファイルを手放すまでに待つ上限。
const STOP_MAX: Duration = Duration::from_secs(10);
// Tor's tasks mostly wait for the network.
// Tor の作業は、ほとんどがネットワーク待ち。
const WORKER_THREADS: usize = 2;
// Longest wait for the answer to an incoming connection to go out.
// 受けた接続への応答を送り出すのを待つ上限。
const ANSWER_MAX: Duration = Duration::from_secs(5);

/// A stream to or from a peer. 相手との接続。
pub type Stream = DataStream;

/// Where Arti keeps guard and directory state. Arti がガードやディレクトリの状態を置く場所。
pub struct TorDirs {
    /// Guard choices; kept across runs so the entry point stays stable.
    /// ガードの選択。入口を変えないよう、起動をまたいで保持する。
    pub state: PathBuf,
    /// Downloaded directory documents. 取得したディレクトリ文書。
    pub cache: PathBuf,
}

/// Another way to Tor, taken when the first way gets no answer.
/// 最初のつなぎ方で応答がないときに使う、別のつなぎ方。
#[derive(Clone, Copy)]
pub struct Detour<'a> {
    /// How long the first way may take to reach a relay.
    /// 最初のつなぎ方で、中継に届くまで待つ時間。
    pub after: Duration,
    /// The TOML of a `[bridges]` section. `[bridges]` の TOML。
    pub bridges: &'a str,
}

/// Which way led to Tor. どのつなぎ方で Tor に届いたか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The way asked for. 指定したつなぎ方。
    Planned,
    /// The detour. 別のつなぎ方。
    Detour,
}

/// The threads Tor's own tasks run on. Ending them ends every task, also
/// those Arti keeps for minutes after its client is dropped (a circuit that
/// stalled while it was built holds the client until Arti gives it up).
/// Tor 自身の作業が動くスレッド。これを終えると、作業がすべて終わる。Arti がクライアントの
/// 破棄後も数分残す作業（作りかけで止まった回線は、Arti があきらめるまでクライアントを握る）
/// も終わる。
struct Workers(Mutex<Option<tokio::runtime::Runtime>>);

impl Workers {
    fn start() -> Result<Self, Error> {
        let threads = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(WORKER_THREADS)
            .thread_name("sc-tor")
            .enable_all()
            .build()
            .map_err(|_| Error::Config)?;

        Ok(Self(Mutex::new(Some(threads))))
    }

    /// Runs `make` with these threads as the current runtime.
    /// このスレッドを現在の実行環境にして、`make` を実行する。
    fn enter<T>(&self, make: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        let threads = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(threads) = threads.as_ref() else {
            return Err(Error::Config);
        };
        let _current = threads.enter();

        make()
    }

    /// Ends the threads without waiting; safe to call from a task.
    /// 待たずにスレッドを終える。タスクの中から呼んでよい。
    fn end(&self) {
        let threads = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(threads) = threads {
            threads.shutdown_background();
        }
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.end();
    }
}

/// A bootstrapped Tor client. 接続済みの Tor クライアント。
#[derive(Clone)]
pub struct Tor {
    client: Arc<TorClient<PreferredRuntime>>,
    workers: Arc<Workers>,
    way: Way,
    /// Where Tor records its onion services. Tor がオニオンサービスを記録する場所。
    services: PathBuf,
    /// One isolation group per lane of [`Tor::dial_apart`].
    /// `dial_apart` のレーンごとの、回線を分ける単位。
    lanes: Arc<Mutex<BTreeMap<u64, IsolationToken>>>,
}

/// A running onion service; dropping it takes the service down.
/// 動作中のオニオンサービス。破棄すると止まる。
pub struct Hosted {
    nickname: String,
    running: Arc<RunningOnionService>,
    incoming: BoxStream<'static, Result<Stream, Error>>,
    meetings: Arc<AtomicU64>,
}

/// Something a hosted service must carry over to its next start, so that
/// the descriptors it has published stay usable: a secret key of an
/// introduction point, or a file in which Tor records those points. Tor
/// keeps the keys in memory only and would leave the files on disk in the
/// clear; the caller stores both encrypted instead.
/// 公開したサービスが、次の起動へ持ち越すもの。公開済みの記述子を使い続けるために要る。
/// 紹介点の秘密鍵、または Tor が紹介点を記録するファイル。Tor は鍵をメモリーにだけ持ち、
/// ファイルは平文で端末に残す。代わりに、呼び出し側が両方を暗号化して保存する。
#[derive(Clone, PartialEq, Eq)]
pub struct Carried {
    /// Tor's name for a key, or [`STATE_PREFIX`] and a file name.
    /// Tor での鍵の名前。ファイルなら、[`STATE_PREFIX`] とファイル名。
    pub name: String,
    /// The secret key, or the file's content. 秘密鍵、またはファイルの中身。
    pub bytes: Vec<u8>,
}

fn configure(dirs: &TorDirs, bridges: &str) -> Result<TorClientConfig, Error> {
    let text = format!("{KEYSTORE_TOML}\n{bridges}");
    let mut builder: TorClientConfigBuilder = toml::from_str(&text).map_err(|_| Error::Config)?;
    builder
        .storage()
        .state_dir(CfgPath::new_literal(&dirs.state))
        .cache_dir(CfgPath::new_literal(&dirs.cache));
    builder
        .override_net_params()
        .insert(CIRCUIT_TIMEOUT_PARAM.to_owned(), CIRCUIT_TIMEOUT_MIN_MS);
    builder.override_net_params().insert(
        CIRCUIT_TIMEOUT_FIRST_PARAM.to_owned(),
        CIRCUIT_TIMEOUT_FIRST_MS,
    );

    builder.build().map_err(|_| Error::Config)
}

/// Checks that Arti accepts `bridges` (the TOML of a `[bridges]` section)
/// without connecting, so a mistyped bridge line is reported at once.
/// 接続せずに、Arti が `bridges`（`[bridges]` の TOML）を受け付けるかを確かめる。
/// 打ち間違えたブリッジの行を、すぐに知らせるため。
pub fn check_config(dirs: &TorDirs, bridges: &str) -> Result<(), Error> {
    configure(dirs, bridges).map(|_| ())
}

impl Tor {
    /// Connects to the Tor network. `bridges` is empty for a direct connection,
    /// or the TOML text of a `[bridges]` section.
    /// Tor のネットワークに接続する。`bridges` は、直接なら空、ブリッジを使うなら TOML。
    ///
    /// Returns once a relay has answered: with a recent directory on disk,
    /// Arti is "bootstrapped" at once, even where the way to Tor is blocked.
    /// 中継が応答してから戻る。新しいディレクトリが手元にあると、Tor への道が塞がれていても、
    /// Arti はすぐ「接続済み」になるため。
    pub async fn start(
        dirs: &TorDirs,
        bridges: &str,
        detour: Option<Detour<'_>>,
    ) -> Result<Self, Error> {
        // Arti uses rustls, which needs its crypto backend chosen once per process.
        // Arti が使う rustls は、暗号の実装をプロセスで 1 回選ぶ必要がある。
        let _ = rustls::crypto::ring::default_provider().install_default();
        progress::begin();

        let config = configure(dirs, bridges)?;
        let other = detour
            .map(|detour| configure(dirs, detour.bridges))
            .transpose()?;

        let workers = Arc::new(Workers::start()?);
        // Arti takes the runtime that is current when its client is made.
        // Arti は、クライアントを作る時点の実行環境を使う。
        let client = workers.enter(|| {
            TorClient::builder()
                .config(config)
                .create_unbootstrapped()
                .map_err(|_| Error::Config)
        })?;
        let answered = async {
            let (Some(detour), Some(other)) = (detour, other) else {
                return relay_answered(&client).await.map(|()| Way::Planned);
            };
            if let Ok(answer) = tokio::time::timeout(detour.after, relay_answered(&client)).await {
                return answer.map(|()| Way::Planned);
            }
            log::info!("no relay answered, taking the detour");
            progress::detour();
            client
                .reconfigure(&other, Reconfigure::AllOrNothing)
                .map_err(|error| {
                    log::info!("detour: {}", chain(&error));
                    Error::Config
                })?;

            relay_answered(&client).await.map(|()| Way::Detour)
        };
        let bootstrapped = async {
            client.bootstrap().await.map_err(|error| {
                log::info!("bootstrap: {}", chain(&error));
                Error::Bootstrap
            })
        };
        // Arti's estimate is followed for as long as the start goes on.
        // 起動が続いている間、Arti の見積もりを追う。
        let watched = async {
            let mut events = client.bootstrap_events();
            while let Some(status) = events.next().await {
                progress::directory(status.as_frac());
            }
            std::future::pending::<()>().await;
        };
        let (way, ()) = tokio::select! {
            started = async { tokio::try_join!(answered, bootstrapped) } => started?,
            () = watched => return Err(Error::Bootstrap),
        };
        progress::ready();

        let tor = Self {
            client,
            workers,
            way,
            services: dirs.state.join(SERVICES_DIR),
            lanes: Arc::default(),
        };
        // Left by a run that ended without stopping. 止めずに終わった起動が残したもの。
        tor.forget_services();

        Ok(tor)
    }

    /// Ends this client and waits until its state files are free. A client
    /// with bridges cannot start while an earlier one still holds them.
    /// Other copies of this client must be gone, or the wait runs out.
    /// このクライアントを終え、状態のファイルが空くまで待つ。前のクライアントがファイルを
    /// 握っている間は、ブリッジを使うクライアントを起動できない。ほかの複製が残っていると、
    /// 待ち時間が尽きる。
    pub async fn stop(self) {
        Self::forget_descriptors();
        let stopped = self.client.wait_for_stop();
        self.workers.end();
        drop(self);
        if tokio::time::timeout(STOP_MAX, stopped).await.is_err() {
            log::info!("stop: the client is still in use");
        }
    }

    /// Which way led to Tor. どのつなぎ方で Tor に届いたか。
    pub fn way(&self) -> Way {
        self.way
    }

    /// The consensus valid-after time in UTC seconds (spec 7.6).
    /// 合意文書の valid-after（UTC の通算秒）。
    pub fn time(&self) -> Result<u64, Error> {
        let dirmgr = self.client.dirmgr().map_err(|_| Error::NoTime)?;
        let netdir = dirmgr
            .netdir(Timeliness::Timely)
            .map_err(|_| Error::NoTime)?;
        let since_epoch = netdir
            .lifetime()
            .valid_after()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::NoTime)?;

        Ok(since_epoch.as_secs())
    }

    /// Publishes an onion service that only the holders of `allowed` keys can
    /// find. `nickname` must be unique among running services.
    /// `allowed` の鍵の持ち主だけが発見できるオニオンサービスを公開する。
    pub fn host(
        &self,
        nickname: &str,
        key: &OnionKey,
        allowed: &[[u8; AUTH_KEY_LEN]],
    ) -> Result<Hosted, Error> {
        let config = service_config(nickname, allowed)?;
        // The first launch stores the key in Arti's in-memory keystore; a later
        // launch of the same service must use the stored key instead.
        // 初回の起動で、鍵が Arti のメモリー上の鍵保管に入る。同じサービスを起動し直すときは、
        // 保管済みの鍵を使う。
        let first = self
            .client
            .launch_onion_service_with_hsid(config.clone(), key.keypair());
        let launched = match first {
            Ok(launched) => launched.map(|(running, requests)| (running, requests.boxed())),
            Err(_) => self
                .client
                .launch_onion_service(config)
                .map_err(|_| Error::Service)?
                .map(|(running, requests)| (running, requests.boxed())),
        };
        let (running, requests) = launched.ok_or(Error::Service)?;
        let meetings = Arc::new(AtomicU64::new(0));
        let counted = meetings.clone();
        let requests = requests.inspect(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
        });

        Ok(Hosted {
            nickname: nickname.to_owned(),
            running,
            incoming: handle_rend_requests(requests).then(answer).boxed(),
            meetings,
        })
    }

    /// What service `nickname` must carry over to its next start, for
    /// encrypted storage.
    /// サービス `nickname` が次の起動へ持ち越すもの。暗号化して保存するために取り出す。
    pub fn carried(&self, nickname: &str) -> Vec<Carried> {
        let Ok(keymgr) = self.client.keymgr() else {
            return Vec::new();
        };
        let pattern = KeyPathPattern::Arti(format!("{SERVICES_DIR}/{nickname}/ipts/*"));
        let entries = keymgr.list_matching(&pattern).unwrap_or_default();
        let keys = entries.iter().filter_map(|entry| read_key(keymgr, entry));
        let dir = self.services.join(nickname);
        let files = SERVICE_FILES.iter().filter_map(|file| {
            let bytes = std::fs::read(dir.join(file)).ok()?;
            Some(Carried {
                name: format!("{STATE_PREFIX}{file}"),
                bytes,
            })
        });

        keys.chain(files).collect()
    }

    /// Puts back what service `nickname` carried over, before it is hosted.
    /// Keys that are already there, and items that cannot be read, are
    /// skipped.
    /// サービス `nickname` が持ち越したものを、公開する前に戻す。既にある鍵と、読めないものは
    /// 飛ばす。
    pub fn restore(&self, nickname: &str, carried: &[Carried]) {
        let Ok(keymgr) = self.client.keymgr() else {
            return;
        };
        for item in carried {
            match item.name.strip_prefix(STATE_PREFIX) {
                Some(file) => self.write_state(nickname, file, &item.bytes),
                None => write_key(keymgr, item),
            }
        }
    }

    fn write_state(&self, nickname: &str, file: &str, bytes: &[u8]) {
        if !SERVICE_FILES.contains(&file) {
            return;
        }
        let dir = self.services.join(nickname);
        if private_dir(&dir).is_err() {
            return;
        }
        let _ = std::fs::write(dir.join(file), bytes);
    }

    /// Removes what Tor wrote about the service `nickname`. Call it once
    /// that service is down.
    /// Tor がサービス `nickname` について書いたものを消す。そのサービスを止めた後に呼ぶ。
    pub fn forget_service(&self, nickname: &str) {
        let _ = std::fs::remove_dir_all(self.services.join(nickname));
        let _ = std::fs::remove_file(self.services.join(format!("{nickname}.lock")));
    }

    /// Removes what Tor wrote about onion services: one folder per service,
    /// with the relays it uses and when. Call it once the services are
    /// down.
    /// Tor がオニオンサービスについて書いたものを消す。サービスごとのフォルダーに、使う中継と
    /// 時刻が入っている。サービスを止めた後に呼ぶ。
    pub fn forget_services(&self) {
        let _ = std::fs::remove_dir_all(&self.services);
    }

    /// The newest descriptor known for `onion`, for the caller to store
    /// after a connection. Handed back with `offer_descriptor` after a
    /// restart, it saves the fetch, the slowest step of a connection.
    /// `onion` の、知っているいちばん新しい記述子。接続の後に呼び出し側が保存する。再起動の
    /// 後に `offer_descriptor` で戻すと、接続でいちばん遅い「記述子の取得」を省ける。
    pub fn descriptor(&self, onion: &str) -> Option<Vec<u8>> {
        let id = parse_onion(onion).ok()?;

        tor_hsclient::shelf::kept(&id).map(String::into_bytes)
    }

    /// Hands in a descriptor stored earlier. It is checked like a fetched
    /// one. When it leads nowhere, a newer one is fetched.
    /// 以前に保存した記述子を渡す。取得したものと同じ検査を通る。つながらなければ、新しい
    /// ものを取得する。
    pub fn offer_descriptor(&self, onion: &str, stored: &[u8]) {
        let (Ok(id), Ok(text)) = (parse_onion(onion), std::str::from_utf8(stored)) else {
            return;
        };
        tor_hsclient::shelf::offer(id, text.to_owned());
    }

    /// Forgets every descriptor kept in memory. They name the services this
    /// device connects to.
    /// メモリーに覚えている記述子をすべて忘れる。この端末の接続先がわかる情報のため。
    pub fn forget_descriptors() {
        tor_hsclient::shelf::clear();
    }

    /// Connects to a peer's onion service, proving the right to find it with `auth`.
    /// 相手のオニオンサービスに接続する。`auth` で発見の許可を示す。
    pub async fn dial(&self, onion: &str, auth: Option<&AuthKey>) -> Result<Stream, Error> {
        let id = parse_onion(onion)?;
        if let Some(auth) = auth {
            self.show_key(id, auth)?;
        }

        self.connect(id, &StreamPrefs::new()).await
    }

    /// Connects to `onion` the way a caller new to it would, and closes:
    /// the descriptor is fetched from the network and the circuit is made
    /// for this one try. Success means the service can be found and
    /// answers right now.
    /// `onion` を初めて知った相手と同じ手順で接続し、閉じる。記述子はネットワークから取得し、
    /// 回線はこの 1 回のために作る。成功すれば、サービスは今、発見できて応答する。
    pub async fn probe(&self, onion: &str, auth: &AuthKey) -> Result<(), Error> {
        let id = parse_onion(onion)?;
        self.show_key(id, auth)?;
        tor_hsclient::shelf::forget(&id);

        self.connect(id, &StreamPrefs::new()).await.map(drop)
    }

    /// Sets the key that proves the right to find service `id`.
    /// サービス `id` を発見する許可を示す鍵を設定する。
    fn show_key(&self, id: HsId, auth: &AuthKey) -> Result<(), Error> {
        // Replace any key left from an earlier dial to the same address.
        // 同じアドレスへの以前の接続で残った鍵を置き換える。
        let _ = self
            .client
            .remove_service_discovery_key(KeystoreSelector::Primary, id);
        self.client
            .insert_service_discovery_key(KeystoreSelector::Primary, id, auth.secret())
            .map_err(|_| Error::Key)?;

        Ok(())
    }

    /// Connects to an onion service that asks for no key, on circuits used
    /// by this `lane` alone. The service sees one circuit per lane and
    /// cannot tell that two lanes come from one device: a public mailbox
    /// must not link an owner to the boxes that owner deposits into
    /// (spec 6.5.5).
    /// 鍵を求めないオニオンサービスに、この `lane` だけが使う回線で接続する。サービスには
    /// レーンごとに別の回線が見え、2 つのレーンが同じ端末のものだとは分からない。公開の
    /// 預かり役に、持ち主と、その持ち主が預け入れる箱を結び付けさせないため（仕様 6.5.5）。
    pub async fn dial_apart(&self, onion: &str, lane: u64) -> Result<Stream, Error> {
        let id = parse_onion(onion)?;
        let token = *self
            .lanes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(lane)
            .or_insert_with(IsolationToken::new);
        let mut prefs = StreamPrefs::new();
        prefs.set_isolation(token);

        self.connect(id, &prefs).await
    }

    async fn connect(&self, id: HsId, prefs: &StreamPrefs) -> Result<Stream, Error> {
        let target = format!("{}:{ONION_PORT}", id.display_unredacted());
        let connecting = self.client.connect_with_prefs(target.as_str(), prefs);

        connecting.await.map_err(|error| {
            log::info!("dial: {}", chain(&error));
            // The next dial makes its own circuit.
            // 次の接続は、回線を作り直す。
            tor_hsclient::shelf::circuit_failed(id);
            Error::Connect
        })
    }
}

/// Waits until a full handshake with a relay (or bridge) has succeeded.
/// 中継（またはブリッジ）との接続の手順が、最後まで成功するのを待つ。
async fn relay_answered(client: &TorClient<PreferredRuntime>) -> Result<(), Error> {
    // The channel manager exists a moment after the bootstrap began.
    // 接続の管理は、起動の処理が始まって少ししてから現れる。
    let channels = loop {
        if let Ok(channels) = client.chanmgr() {
            break channels;
        }
        tokio::time::sleep(CHANNELS_POLL).await;
    };
    let mut events = channels.bootstrap_events();
    while let Some(status) = events.next().await {
        if status.usable() {
            progress::answered();
            return Ok(());
        }
    }

    Err(Error::Bootstrap)
}

/// `allowed` with made-up keys added up to the next multiple of 16, in
/// random order. The descriptor has one line per key, which whoever holds a
/// key can count: the number of contacts must not show. The made-up keys
/// are new every time: Tor encrypts every line anew for each descriptor, so
/// lines cannot be followed, and the random order hides where the real
/// ones are.
/// `allowed` に架空の鍵を足して 16 の倍数にし、順不同に並べる。記述子には鍵 1 つにつき 1 行が
/// あり、鍵を持つ者は行を数えられる。連絡先の数を見せない。架空の鍵は毎回作り直す。Tor は
/// 記述子ごとに全ての行を暗号化し直すので、行は追跡できない。順不同にして、実在の行の位置を隠す。
fn padded_clients(allowed: &[[u8; AUTH_KEY_LEN]]) -> Vec<[u8; AUTH_KEY_LEN]> {
    let total = allowed.len().next_multiple_of(AUTH_CLIENTS_STEP);
    let mut clients = allowed.to_vec();
    clients.resize_with(total, || AuthKey::generate().public());
    clients.shuffle(&mut rand::rng());

    clients
}

fn service_config(
    nickname: &str,
    allowed: &[[u8; AUTH_KEY_LEN]],
) -> Result<OnionServiceConfig, Error> {
    let mut toml = format!("nickname = \"{nickname}\"\n");
    if !allowed.is_empty() {
        toml.push_str(
            "[restricted_discovery]\nenabled = true\n[restricted_discovery.static_keys]\n",
        );
    }
    // Arti writes the lines in the order of the names: the digits keep the
    // shuffled order.
    // Arti は名前の順に行を書く。桁をそろえて、並べ替えた順を保つ。
    for (index, public) in padded_clients(allowed).iter().enumerate() {
        toml.push_str(&format!("k{index:05} = \"{}\"\n", allowed_client(public)));
    }

    let builder: OnionServiceConfigBuilder = toml::from_str(&toml).map_err(|_| Error::Service)?;
    builder.build().map_err(|_| Error::Service)
}

/// Makes `dir` and its parents, for this user only: Tor refuses state
/// folders that others can read.
/// `dir` とその親を、この利用者だけが使える形で作る。ほかの利用者が読めるフォルダーは、
/// Tor が受け付けない。
fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, PRIVATE_DIR_MODE);

    builder.create(dir)
}

#[cfg(unix)]
const PRIVATE_DIR_MODE: u32 = 0o700;

fn read_key(keymgr: &KeyMgr, entry: &KeystoreEntry) -> Option<Carried> {
    let name = entry.key_path().arti()?.as_ref().to_owned();
    let secret = if name.contains(SESSION_KEY_MARK) {
        let key: HsIntroPtSessionIdKeypair = keymgr.get_entry(entry).ok()??;
        ed25519::Keypair::from(key).to_bytes()
    } else if name.contains(NTOR_KEY_MARK) {
        let key: HsSvcNtorKeypair = keymgr.get_entry(entry).ok()??;
        curve25519::StaticKeypair::from(key).secret.to_bytes()
    } else {
        return None;
    };

    Some(Carried {
        name,
        bytes: secret.to_vec(),
    })
}

fn write_key(keymgr: &KeyMgr, key: &Carried) {
    let Ok(path) = ArtiPath::new(key.name.clone()) else {
        return;
    };
    let Ok(secret) = <[u8; SERVICE_KEY_LEN]>::try_from(key.bytes.as_slice()) else {
        return;
    };
    let selector = KeystoreSelector::Primary;
    if key.name.contains(SESSION_KEY_MARK) {
        let pair = ed25519::Keypair::from_bytes(&secret);
        let _ = keymgr.insert(
            HsIntroPtSessionIdKeypair::from(pair),
            &path,
            selector,
            false,
        );
    } else if key.name.contains(NTOR_KEY_MARK) {
        let secret = curve25519::StaticSecret::from(secret);
        let public = curve25519::PublicKey::from(&secret);
        let pair = curve25519::StaticKeypair { secret, public };
        let _ = keymgr.insert(HsSvcNtorKeypair::from(pair), &path, selector, false);
    }
}

impl Hosted {
    /// Changes who can find the service while it stays up: connections and
    /// introduction points are kept, only the descriptor is published again.
    /// サービスを止めずに、発見できる相手を変える。接続と紹介点は保ち、記述子だけを公開し直す。
    pub fn allow(&self, allowed: &[[u8; AUTH_KEY_LEN]]) -> Result<(), Error> {
        let config = service_config(&self.nickname, allowed)?;

        self.running
            .reconfigure(config, Reconfigure::AllOrNothing)
            .map_err(|_| Error::Service)
    }

    /// How many times a caller has asked this service to meet it: once per
    /// circuit a caller builds, also for one that then fails. A connection
    /// that arrives without a new meeting shares a circuit with an earlier
    /// one, so the service knows both come from one caller.
    /// 掛けてきた側が、このサービスに待ち合わせを求めた回数。相手が回線を 1 本作るたびに
    /// 1 回（失敗した回線も数える）。新しい待ち合わせなしに届いた接続は、前の接続と同じ回線を
    /// 使っている。サービスには、同じ相手だと分かる。
    pub fn meetings(&self) -> u64 {
        self.meetings.load(Ordering::Relaxed)
    }

    /// Waits for the next incoming connection. A caller that stops waiting
    /// loses none: a connection being answered stays in `incoming`.
    /// 次の接続を待つ。待つのをやめても、接続は失われない。応答している途中の接続は、
    /// `incoming` に残る。
    pub async fn accept(&mut self) -> Result<Stream, Error> {
        self.incoming.next().await.ok_or(Error::Closed)?
    }
}

/// Accepts one caller's connection. 掛けてきた相手の接続を 1 つ受け付ける。
async fn answer(request: StreamRequest) -> Result<Stream, Error> {
    let connected = tor_cell::relaycell::msg::Connected::new_empty();
    // The answer goes out at once on a circuit that works. On one the
    // caller gave up, it must not keep the next caller waiting.
    // 通っている回線なら、応答はすぐ出る。掛ける側があきらめた回線で、次の相手を
    // 待たせないようにする。
    let answering = tokio::time::timeout(ANSWER_MAX, request.accept(connected));

    match answering.await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(_)) | Err(_) => Err(Error::Connect),
    }
}

/// An error with its causes, for the diagnostic log. Arti redacts addresses.
/// エラーと、その原因の連なり。診断のログ用。アドレスは Arti が伏せる。
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(inner) = cause {
        text.push_str(": ");
        text.push_str(&inner.to_string());
        cause = inner.source();
    }

    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    type Keys = Vec<[u8; AUTH_KEY_LEN]>;

    fn keys(count: u8) -> Keys {
        (1..=count).map(|n| [n; AUTH_KEY_LEN]).collect()
    }

    #[test]
    fn clients_are_padded_to_a_multiple_of_16() {
        let padded = |count| padded_clients(&keys(count)).len();

        assert_eq!([1, 15, 16, 17, 33].map(padded), [16, 16, 16, 32, 48]);
        // No key: anyone may find the service, and nothing is added.
        assert_eq!(padded(0), 0);
    }

    #[test]
    fn padding_keeps_every_real_key_and_adds_distinct_ones() {
        let real = keys(3);
        let padded = padded_clients(&real);
        let unique: BTreeSet<_> = padded.iter().collect();

        assert!(real.iter().all(|key| padded.contains(key)));
        assert_eq!(unique.len(), 16);
    }

    #[test]
    fn padding_is_new_and_the_order_random_every_time() {
        let real = keys(1);
        let rounds: Vec<Keys> = (0..32).map(|_| padded_clients(&real)).collect();
        let place = |padded: &Keys| padded.iter().position(|key| *key == real[0]);
        let places: BTreeSet<_> = rounds.iter().map(place).collect();
        let made_up = |padded: &Keys| -> Keys {
            let added = padded.iter().filter(|key| **key != real[0]);

            added.copied().collect()
        };

        // 32 draws from 16 places all alike: once in 16^31.
        assert!(places.len() > 1);
        assert_eq!(made_up(&rounds[0]).len(), 15);
        assert!(
            made_up(&rounds[0])
                .iter()
                .all(|key| !rounds[1].contains(key))
        );
    }

    #[test]
    fn a_padded_list_makes_a_service_configuration() {
        assert!(service_config("padded", &keys(1)).is_ok());
        assert!(service_config("crowded", &keys(17)).is_ok());
        assert!(service_config("open", &[]).is_ok());
    }
}
