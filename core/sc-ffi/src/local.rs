//! Local mode for the apps (spec 18, 19): the switch, and the calls the
//! radio code makes. The envelopes are held here, outside the engine, so a
//! locked app can go on carrying them.
//! アプリのためのローカルモード（仕様 18、19）。切り替えと、無線のコードが呼ぶ入口。封筒は
//! 窓口の外のここに置くので、施錠したアプリも運び続けられる。
//!
//! ```text
//!  radio ─▶ local_meet_packet ─▶ unlocked: Engine (stores, reads)
//!                              └▶ locked:   Carrier only (stored at the next unlock)
//! ```

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use sc_engine::{Carrier, Core, Engine, MeetStep, TorNet, Tuning};

use crate::{App, AppError, Forwarder};

/// How messages travel (spec 18.1). メッセージの運び方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Mode {
    /// Through Tor. Tor を通す。
    Internet,
    /// From device to device nearby; no Tor. 近くの端末から端末へ。Tor は使わない。
    Local,
}

/// A meeting with a nearby device that has just begun. 始まったばかりの、近くの端末との出会い。
#[derive(uniffi::Record)]
pub struct LocalMeet {
    /// Names the meeting in later calls. 以後の呼び出しで、出会いを指す番号。
    pub id: u64,
    /// The packet to send first. 最初に送る包み。
    pub first: Vec<u8>,
}

/// What to do after a packet from the nearby device. 近くの端末からの包みの後に、すること。
#[derive(uniffi::Record)]
pub struct LocalStep {
    /// Packets to send, in order. 送る包み。この順に送る。
    pub send: Vec<Vec<u8>>,
    /// Both sides are done: disconnect. 双方が終えた。切断する。
    pub finished: bool,
}

/// Numbers for the relay screen. 中継の画面に出す数。
#[derive(uniffi::Record)]
pub struct LocalStatus {
    /// Envelopes held. 持っている封筒。
    pub held: u32,
    /// Of those, for our contacts. そのうち、自分の連絡先宛て。
    pub ours: u32,
    /// Of those, made here. そのうち、この端末で作ったもの。
    pub sent: u32,
    /// The most a device holds. 持てる上限。
    pub capacity: u32,
    /// Given to other devices since the app started. アプリの起動から、他の端末に渡した数。
    pub given: u64,
    /// Taken from other devices since the app started. アプリの起動から、他の端末から受けた数。
    pub taken: u64,
}

/// What reading a file of envelopes did (spec 19). 封筒のファイルの読み込みで起きたこと。
#[derive(uniffi::Record)]
pub struct LocalFile {
    /// Envelopes in the file. ファイルの中の封筒。
    pub read: u32,
    /// Of those, already held. そのうち、既に持っていたもの。
    pub known: u32,
    /// Newly stored. 新しく保存したもの。
    pub stored: u32,
    /// Of the new ones, for our contacts. 新しいもののうち、自分の連絡先宛て。
    pub ours: u32,
}

/// The switch and the envelopes; both outlive a lock. 切り替えと封筒。どちらも、施錠をまたぐ。
#[derive(Default)]
pub(crate) struct LocalState {
    on: AtomicBool,
    carrier: Arc<Mutex<Carrier>>,
}

impl LocalState {
    pub(crate) fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    fn carrier(&self) -> MutexGuard<'_, Carrier> {
        self.carrier
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Ends local mode and drops the envelopes held in memory: after a wipe,
    /// or when the user goes back to Tor.
    /// ローカルモードを終え、メモリー上の封筒を捨てる。全削除の後と、利用者が Tor に戻るとき。
    pub(crate) fn end(&self) {
        self.on.store(false, Ordering::SeqCst);
        *self.carrier() = Carrier::default();
    }
}

/// The device's own clock in UTC seconds: the only one local mode has
/// (spec 18.2).
/// 端末の時計（UTC の通算秒）。ローカルモードには、これしかない。
pub(crate) fn device_clock() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);

    since.map_or(0, |elapsed| elapsed.as_secs())
}

#[uniffi::export]
impl App {
    /// How messages travel now. 今の、メッセージの運び方。
    pub fn mode(&self) -> Mode {
        if self.local.is_on() {
            return Mode::Local;
        }

        Mode::Internet
    }

    /// Changes the mode and locks: the next unlock opens in the new one.
    /// Only the user changes it; a lost connection never does (spec 18.1).
    /// Tor ends when local mode begins.
    /// モードを変え、施錠する。次の解錠から、新しいモードで開く。変えるのは利用者だけで、
    /// 回線が切れても変わらない。ローカルモードに入るとき、Tor を終える。
    pub fn set_mode(&self, mode: Mode) {
        self.lock();
        match mode {
            Mode::Local => {
                self.local.on.store(true, Ordering::SeqCst);
                self.stop_connecting();
                self.stop_tor();
            }
            Mode::Internet => self.local.end(),
        }
    }

    /// The radio found a device at `peer`. `None` when it was met a moment
    /// ago, or outside local mode. Works while locked.
    /// 無線が `peer` の端末を見つけた。少し前に会ったばかりのとき、ローカルモードでないときは
    /// `None`。施錠中も使える。
    pub fn local_meet_open(&self, peer: String) -> Option<LocalMeet> {
        if !self.local.is_on() {
            return None;
        }
        let (id, first) = self.local.carrier().meet_open(&peer, device_clock())?;

        Some(LocalMeet { id, first })
    }

    /// A packet of meeting `id` came in. An error means: disconnect.
    /// 出会い `id` の包みが届いた。エラーなら、切断する。
    pub fn local_meet_packet(&self, id: u64, packet: Vec<u8>) -> Result<LocalStep, AppError> {
        let step = match self.entered() {
            Some((_call, engine)) => engine.local_packet(id, &packet)?,
            // Locked: nobody can tell which envelopes are for this device.
            // 施錠中。どの封筒がこの端末宛てかは、誰にも分からない。
            None => self.carried_packet(id, &packet)?,
        };

        Ok(LocalStep {
            send: step.send,
            finished: step.finished,
        })
    }

    /// The connection of meeting `id` is gone. 出会い `id` の接続が切れた。
    pub fn local_meet_close(&self, id: u64) {
        self.local.carrier().meet_close(id);
    }

    /// Numbers for the relay screen. 中継の画面に出す数。
    pub fn local_status(&self) -> LocalStatus {
        let status = self.local.carrier().status();

        LocalStatus {
            held: status.held,
            ours: status.ours,
            sent: status.sent,
            capacity: status.capacity,
            given: status.given,
            taken: status.taken,
        }
    }

    /// Every envelope held, as one file (spec 19). 持っている封筒の全てを、1 つのファイルにする。
    pub fn local_export(&self) -> Result<Vec<u8>, AppError> {
        self.engine(|_| Ok(self.local.carrier().export()))
    }

    /// Reads a file of envelopes (spec 19). 封筒のファイルを読む。
    pub fn local_import(&self, bytes: Vec<u8>) -> Result<LocalFile, AppError> {
        let read = self.engine(|engine| engine.local_import(&bytes))?;

        Ok(LocalFile {
            read: read.read,
            known: read.known,
            stored: read.stored,
            ours: read.ours,
        })
    }

    /// The longest voice message that can be sent now, in seconds.
    /// 今送れる音声の上限（秒）。
    pub fn voice_limit(&self) -> u32 {
        if self.local.is_on() {
            return u32::from(sc_engine::LOCAL_VOICE_MAX_SECS);
        }

        crate::voice_max_seconds()
    }
}

impl App {
    fn carried_packet(&self, id: u64, packet: &[u8]) -> Result<MeetStep, AppError> {
        let taken = self
            .local
            .carrier()
            .meet_packet(id, packet, &|_| false, device_clock());

        taken.map_err(|_| AppError::Invalid)
    }

    /// Opens in local mode: the time check and the data by the device's own
    /// clock, and no Tor (spec 18.2).
    /// ローカルモードで開く。時刻の検査とデータは端末の時計で行い、Tor は使わない。
    pub(crate) fn open_local(
        &self,
        entered: sc_store::Entered,
        began: u64,
    ) -> Result<(), AppError> {
        let clock = device_clock();
        let store = entered
            .open_local(&self.platform(), clock)
            .map_err(|error| self.erased(error))?;

        let core = Core::new(store)?;
        let listener = Arc::new(Forwarder::start(self.listener.clone(), self.enrol.clone()));
        let engine = Engine::new_local(
            core,
            TorNet::offline(clock),
            listener,
            Tuning::SPEC,
            self.runtime.handle().clone(),
            self.local.carrier.clone(),
        );

        self.set_open(engine, began)
    }
}
