//! The phone as a mailbox and nothing else (spec 6.1): the same daemon the
//! desktop mailbox app runs. A device in this mode holds no contacts and no
//! messages; leaving it erases everything.
//! スマホを預かり専用にする（仕様 6.1）。PC の預かり専用アプリと同じ預かり役を動かす。この
//! モードの端末は、連絡先もメッセージも持たない。やめるときは、全て消す。
//!
//! ```text
//!  keeper_start ─▶ Tor ─▶ Daemon ─▶ QR (10 minutes, renewed) ─▶ paired: serves the owner
//! ```

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use sc_engine::Net;
use sc_mailboxd::{Daemon, Reach};
use tokio::task::JoinHandle;

use crate::{App, AppError, Since};

const KEEPER_DIR: &str = "keeper";
const ROUTE_FILE: &str = "route";
// The pairing code works for ten minutes (spec 6.2). 組み合わせの QR は、10 分だけ使える。
const PAIR_TTL: Duration = Duration::from_secs(sc_mailbox::PAIR_TTL_SECS);
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// What the mailbox-only screen shows. 預かり専用の画面に出すもの。
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct KeeperStatus {
    /// The daemon runs. 預かり役が動いている。
    pub running: bool,
    /// An owner has paired. 持ち主が組になっている。
    pub paired: bool,
    /// The pairing code to show; nothing once paired. 表示する組み合わせの QR。組になった後は、なし。
    pub qr: Option<String>,
    /// Whether the mailbox reached itself through Tor. A code on show can
    /// be scanned once it has.
    /// 預かり役が、Tor を通して自分自身に接続できたか。できていれば、表示中の QR を読んでよい。
    pub reach: KeeperReach,
    /// The mailbox's onion address. 預かり役の .onion。
    pub onion: String,
    /// Bytes stored for the owner. 持ち主のために保存しているバイト数。
    pub stored_bytes: u64,
}

/// Whether the mailbox's connection to itself gets through.
/// 預かり役の、自分自身への接続が通るか。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Enum)]
pub enum KeeperReach {
    /// The onion service is still being published. オニオンサービスを公開している途中。
    #[default]
    Publishing,
    /// The last probe got through. 直前の確認が通った。
    Reachable,
    /// It was reached, and the probes fail now. 接続できていたが、今は確認が失敗している。
    Lost,
}

impl From<Reach> for KeeperReach {
    fn from(reach: Reach) -> Self {
        match reach {
            Reach::Publishing => Self::Publishing,
            Reach::Reachable => Self::Reachable,
            Reach::Lost => Self::Lost,
        }
    }
}

/// The running daemon and what the screen reads. 動いている預かり役と、画面が読むもの。
#[derive(Default)]
pub(crate) struct Keeper {
    task: Mutex<Option<JoinHandle<()>>>,
    status: Arc<Mutex<KeeperStatus>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[uniffi::export]
impl App {
    /// Starts the phone as a mailbox. `bridges` is the way to Tor on the
    /// first start; `None` uses the one stored then. Blocks until Tor is
    /// up. Refused when the device is set up as a messenger.
    /// スマホを預かり役として動かす。`bridges` は、初回の Tor へのつなぎ方。`None` なら、
    /// そのとき保存したものを使う。Tor に接続するまで戻らない。通常のモードで設定済みの
    /// 端末では、断る。
    pub fn keeper_start(&self, bridges: Option<String>) -> Result<(), AppError> {
        if sc_store::exists(&self.store_dir()) {
            return Err(AppError::Invalid);
        }
        let dir = self.keeper_dir();
        let stored = std::fs::read_to_string(dir.join(ROUTE_FILE)).ok();
        let route = bridges.or(stored).ok_or(AppError::NotAvailable)?;
        self.check_bridges(crate::way_of(&route).0)?;
        self.keeper_stop();

        let net = self.connect(&route, Since::fresh())?;
        std::fs::create_dir_all(&dir).map_err(|_| AppError::Device)?;
        std::fs::write(dir.join(ROUTE_FILE), &route).map_err(|_| AppError::Device)?;
        let daemon = Daemon::open(net.clone(), &dir).map_err(|_| AppError::Device)?;

        let status = self.keeper.status.clone();
        *lock(&status) = KeeperStatus {
            running: true,
            onion: daemon.onion(),
            ..KeeperStatus::default()
        };
        let task = self.runtime.spawn(keep(Arc::new(daemon), status));
        *lock(&self.keeper.task) = Some(task);

        Ok(())
    }

    /// What the mailbox-only screen shows. 預かり専用の画面に出すもの。
    pub fn keeper_status(&self) -> KeeperStatus {
        lock(&self.keeper.status).clone()
    }

    /// Stops the mailbox; the data stays. 預かり役を止める。データは残る。
    pub fn keeper_stop(&self) {
        let task = lock(&self.keeper.task).take();
        if let Some(task) = task {
            task.abort();
            let _ = self.runtime.block_on(task);
        }
        lock(&self.keeper.status).running = false;
    }
}

impl App {
    fn keeper_dir(&self) -> PathBuf {
        self.dir.join(KEEPER_DIR)
    }

    /// True when this device is set up as a mailbox. この端末が、預かり役として設定済みなら真。
    pub(crate) fn is_keeper(&self) -> bool {
        self.keeper_dir().exists()
    }

    /// Stops the mailbox and erases what it holds (spec 7.4). 預かり役を止め、持っているものを消す。
    pub(crate) fn erase_keeper(&self) {
        self.keeper_stop();
        let _ = std::fs::remove_dir_all(self.keeper_dir());
        *lock(&self.keeper.status) = KeeperStatus::default();
    }
}

/// Serves until the task is dropped. While no owner has paired, a pairing
/// code is on show and is replaced when it lapses.
/// タスクが破棄されるまで動かす。持ち主がいない間は QR を表示し、期限が来たら取り替える。
async fn keep<N: Net>(daemon: Arc<Daemon<N>>, status: Arc<Mutex<KeeperStatus>>) {
    loop {
        show_code(&daemon, &status);
        // The service learns the code's key when it starts. It runs inside
        // this task, not in one of its own: stopping this task must take the
        // service down with it.
        // サービスは、起動のときに QR の鍵を知る。別のタスクにせず、このタスクの中で動かす。
        // このタスクを止めたら、サービスも一緒に下りなければならない。
        tokio::select! {
            _ = daemon.run() => {}
            () = watch(&daemon, &status) => {}
        }
    }
}

/// Opens pairing and shows its code, unless an owner has paired.
/// 持ち主がいなければ、組み合わせを始めて QR を出す。
fn show_code<N: Net>(daemon: &Daemon<N>, status: &Arc<Mutex<KeeperStatus>>) {
    if daemon.is_paired() {
        return;
    }
    let Ok(qr) = daemon.begin_pairing() else {
        return;
    };

    // The service that reached itself is gone; the new one is not up yet.
    // 自分自身に接続できたサービスは、もうない。新しいサービスは、まだ公開されていない。
    let mut shown = lock(status);
    shown.qr = Some(qr.to_text());
    shown.reach = KeeperReach::Publishing;
}

/// Keeps the status current; returns when the code on show has lapsed.
/// 状態を更新し続ける。表示中の QR の期限が来たら戻る。
async fn watch<N: Net>(daemon: &Daemon<N>, status: &Arc<Mutex<KeeperStatus>>) {
    let lapses = Instant::now() + PAIR_TTL;
    loop {
        tokio::time::sleep(WATCH_EVERY).await;
        let paired = daemon.is_paired();
        {
            let mut shown = lock(status);
            shown.paired = paired;
            shown.reach = daemon.reach().into();
            shown.stored_bytes = daemon.stored_bytes();
            if paired {
                shown.qr = None;
            }
        }
        if !paired && Instant::now() >= lapses {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use sc_e2e::{MemNet, wait_for};

    use super::*;

    /// Stopping the keeper takes its onion service down before the stop
    /// returns: a wipe that follows must not leave a mailbox answering.
    /// 預かり役を止めると、止める処理が戻るまでに、オニオンサービスも下りる。続く全消去の後に、
    /// 預かり役が応え続けてはならない。
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_keeper_serves_no_more() {
        let net = MemNet::new();
        let dir = tempfile::tempdir().unwrap();
        let daemon = Arc::new(Daemon::open(net.clone(), dir.path()).unwrap());
        let onion = daemon.onion();
        let task = tokio::spawn(keep(daemon, Arc::default()));
        wait_for("the mailbox is up", || net.is_hosted(&onion)).await;

        task.abort();
        let _ = task.await;

        assert!(!net.is_hosted(&onion));
    }
}
