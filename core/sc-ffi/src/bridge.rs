//! What speaks the bridge transports on this platform, and, where the app
//! runs them itself (iOS), when they start and stop.
//!
//! ```text
//!  connect ─▶ start(lines) ─▶ runner.start(Snowflake) ─▶ port 50123
//!             section(lines) ─▶ `proxy_addr = "127.0.0.1:50123"` ─▶ Tor::start
//!  Tor stops, or the direct way answered ─▶ stop ─▶ runner.stop()
//!  everything is erased ─▶ stop, forget ─▶ runner.forget()
//! ```
//! この環境で、ブリッジの偽装通信を話すもの。アプリが自分で動かす場合（iOS）は、
//! いつ起動し、いつ止めるかも受け持つ。

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sc_tor::{Helper, Listener, Transport};

use crate::AppError;

// Stands in for the port of a transport that is not started yet, in settings
// that are only checked.
// まだ起動していない偽装通信のポートの代わり。検査するだけの設定で使う。
const UNSTARTED_PORT: u16 = 1;
// A listener on this device answers at once. この端末の待ち受けは、すぐ応答する。
const PROBE_MAX: Duration = Duration::from_secs(1);

/// A way to disguise the connection to a bridge. ブリッジへの接続を偽装する方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BridgeTransport {
    /// Looks like random bytes. 乱数の列に見せる。
    Obfs4,
    /// Looks like a video call. ビデオ通話に見せる。
    Snowflake,
}

impl From<Transport> for BridgeTransport {
    fn from(transport: Transport) -> Self {
        match transport {
            Transport::Obfs4 => Self::Obfs4,
            Transport::Snowflake => Self::Snowflake,
        }
    }
}

/// Runs the bridge transports inside the app, implemented by the app where
/// no helper program can be started (iOS).
/// ブリッジの偽装通信をアプリの中で動かす。補助プログラムを起動できない環境（iOS）で、
/// アプリ側が実装する。
#[uniffi::export(with_foreign)]
pub trait BridgeRunner: Send + Sync {
    /// Starts `transport` and returns the port on 127.0.0.1 where it takes
    /// SOCKS5 connections; `None` on failure.
    /// `transport` を起動し、SOCKS5 の接続を受ける 127.0.0.1 のポートを返す。失敗なら `None`。
    fn start(&self, transport: BridgeTransport) -> Option<u16>;
    /// Stops every transport. 全ての偽装通信を止める。
    fn stop(&self);
    /// Removes what the transports stored. 偽装通信が保存したものを消す。
    fn forget(&self);
}

/// What speaks the bridge transports. ブリッジの偽装通信を話すもの。
#[derive(uniffi::Enum)]
pub enum BridgeHelper {
    /// Nothing: bridges cannot be used. なし。ブリッジは使えない。
    None,
    /// A program the app ships; Tor starts it on demand.
    /// アプリに同梱したプログラム。必要になったときに Tor が起動する。
    Program {
        /// Where the program is. プログラムの場所。
        path: String,
    },
    /// The app itself. アプリ自身。
    Runner {
        /// Starts and stops the transports. 偽装通信を起動し、止める。
        runner: Arc<dyn BridgeRunner>,
    },
}

/// The helper, with the transports it has running.
/// 補助と、動かしている偽装通信。
pub(crate) struct Bridges {
    helper: BridgeHelper,
    /// What the runner started, with the ports. Empty with a program.
    /// アプリが起動した偽装通信と、そのポート。プログラムの場合は空。
    running: Mutex<Vec<Listener>>,
}

impl Bridges {
    pub(crate) fn new(helper: BridgeHelper) -> Self {
        Self {
            helper,
            running: Mutex::new(Vec::new()),
        }
    }

    /// The `[bridges]` settings for `lines`, for checking the lines only:
    /// nothing is started.
    /// `lines` に対応する `[bridges]` の設定。行の検査にだけ使う。何も起動しない。
    pub(crate) fn check(&self, lines: &str) -> Result<String, AppError> {
        if !matches!(self.helper, BridgeHelper::Runner { .. }) {
            return self.section(lines);
        }
        let unstarted = [Transport::Obfs4, Transport::Snowflake].map(|transport| Listener {
            transport,
            port: UNSTARTED_PORT,
        });

        sc_tor::bridge_config(lines, Some(Helper::Running(&unstarted)))
            .map_err(|_| AppError::Invalid)
    }

    /// Starts the transports `lines` need and are not running yet.
    /// `lines` が必要とする偽装通信のうち、まだ動いていないものを起動する。
    pub(crate) fn start(&self, lines: &str) -> Result<(), AppError> {
        let BridgeHelper::Runner { runner } = &self.helper else {
            return Ok(());
        };
        let needed = sc_tor::transports_of(lines).map_err(|_| AppError::Invalid)?;

        let mut running = self.running();
        for transport in needed {
            if running.iter().any(|at| at.transport == transport) {
                continue;
            }
            let port = runner.start(transport.into()).ok_or(AppError::Network)?;
            running.push(Listener { transport, port });
        }

        Ok(())
    }

    /// The `[bridges]` settings for `lines`, to connect with: they name the
    /// program, or the ports of what `start` started.
    /// `lines` に対応する `[bridges]` の設定。接続に使う。プログラム、または `start` が
    /// 起動したもののポートを指す。
    pub(crate) fn section(&self, lines: &str) -> Result<String, AppError> {
        let running = self.running();
        let helper = match &self.helper {
            BridgeHelper::None => None,
            BridgeHelper::Program { path } => Some(Helper::Program(Path::new(path))),
            BridgeHelper::Runner { .. } => Some(Helper::Running(&running)),
        };

        sc_tor::bridge_config(lines, helper).map_err(|_| AppError::Invalid)
    }

    /// Stops what the app runs. アプリが動かしているものを止める。
    pub(crate) fn stop(&self) {
        let BridgeHelper::Runner { runner } = &self.helper else {
            return;
        };

        runner.stop();
        self.running().clear();
    }

    /// Removes what the stopped transports stored. 止めた偽装通信が保存したものを消す。
    pub(crate) fn forget(&self) {
        if let BridgeHelper::Runner { runner } = &self.helper {
            runner.forget();
        }
    }

    /// False when a started transport no longer takes connections: iOS
    /// closes the sockets of an app it has suspended.
    /// 起動した偽装通信が接続を受けなくなっていれば偽。iOS は、停止させたアプリの
    /// ソケットを閉じる。
    pub(crate) fn listening(&self) -> bool {
        self.running().iter().all(|listener| {
            let address = SocketAddr::from((Ipv4Addr::LOCALHOST, listener.port));

            TcpStream::connect_timeout(&address, PROBE_MAX).is_ok()
        })
    }

    fn running(&self) -> MutexGuard<'_, Vec<Listener>> {
        self.running
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

    const OBFS4: &str = "obfs4 192.0.2.7:443 D9A82D2F9C2F65A18407B1D2B764F130847F8B5D \
        cert=bjRaMrr1BRiAW8IE9U5z27fQaYgOhX1UCmOpg2pFpoMvo6ZgQMzLsaTzzQNTlm7hNcb+Sg iat-mode=0";
    const PROGRAM: &str = "/app/lib/liblyrebird.so";

    /// What a runner may be unable to do. 起動役にできないことがあるもの。
    #[derive(Clone, Copy, PartialEq)]
    enum Ability {
        Starts,
        FailsToStart,
    }

    /// Stands for the app: each started transport is a real listening port.
    /// アプリの代わり。起動した偽装通信は、実際に待ち受けるポートになる。
    struct FakeRunner {
        ability: Ability,
        open: Mutex<Vec<(BridgeTransport, TcpListener)>>,
        calls: Mutex<Vec<String>>,
    }

    impl FakeRunner {
        fn bridges(ability: Ability) -> (Arc<Self>, Bridges) {
            let runner = Arc::new(Self {
                ability,
                open: Mutex::new(Vec::new()),
                calls: Mutex::new(Vec::new()),
            });
            let helper = BridgeHelper::Runner {
                runner: runner.clone(),
            };

            (runner, Bridges::new(helper))
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }

        fn port_of(&self, transport: BridgeTransport) -> u16 {
            let open = self.open.lock().unwrap();
            let (_, listener) = open.iter().find(|(kind, _)| *kind == transport).unwrap();

            listener.local_addr().unwrap().port()
        }

        /// What iOS does to a suspended app. iOS が、停止させたアプリにすること。
        fn close_sockets(&self) {
            self.open.lock().unwrap().clear();
        }
    }

    impl BridgeRunner for FakeRunner {
        fn start(&self, transport: BridgeTransport) -> Option<u16> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("start {transport:?}"));
            if self.ability == Ability::FailsToStart {
                return None;
            }
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            self.open.lock().unwrap().push((transport, listener));

            Some(port)
        }

        fn stop(&self) {
            self.calls.lock().unwrap().push("stop".to_owned());
            self.close_sockets();
        }

        fn forget(&self) {
            self.calls.lock().unwrap().push("forget".to_owned());
        }
    }

    fn proxy_line(port: u16) -> String {
        format!("proxy_addr = \"127.0.0.1:{port}\"")
    }

    #[test]
    fn a_program_needs_no_start() {
        let bridges = Bridges::new(BridgeHelper::Program {
            path: PROGRAM.to_owned(),
        });

        assert!(bridges.start(OBFS4).is_ok());
        let section = bridges.section(OBFS4).unwrap();
        assert!(section.contains(PROGRAM));
        assert_eq!(bridges.check(OBFS4).unwrap(), section);
        assert!(bridges.listening());
    }

    #[test]
    fn without_a_helper_only_the_direct_way_passes() {
        let bridges = Bridges::new(BridgeHelper::None);

        assert_eq!(bridges.check("").unwrap(), "");
        assert!(matches!(bridges.check(OBFS4), Err(AppError::Invalid)));
        assert!(matches!(bridges.section(OBFS4), Err(AppError::Invalid)));
    }

    #[test]
    fn checking_lines_starts_nothing() {
        let (runner, bridges) = FakeRunner::bridges(Ability::Starts);
        let both = format!("{OBFS4}\n{}", sc_tor::SNOWFLAKE_BRIDGES);

        assert!(bridges.check(&both).is_ok());
        assert!(matches!(
            bridges.check("meek_lite 192.0.2.20:80"),
            Err(AppError::Invalid)
        ));
        assert!(runner.calls().is_empty());
    }

    #[test]
    fn only_what_the_lines_need_is_started_once() {
        let (runner, bridges) = FakeRunner::bridges(Ability::Starts);

        bridges.start(sc_tor::SNOWFLAKE_BRIDGES).unwrap();
        bridges.start(sc_tor::SNOWFLAKE_BRIDGES).unwrap();

        assert_eq!(runner.calls(), ["start Snowflake"]);
        let section = bridges.section(sc_tor::SNOWFLAKE_BRIDGES).unwrap();
        assert!(section.contains(&proxy_line(runner.port_of(BridgeTransport::Snowflake))));
        // obfs4 was not started, so nothing listens for it.
        assert!(matches!(bridges.section(OBFS4), Err(AppError::Invalid)));
    }

    #[test]
    fn each_transport_gets_its_own_port() {
        let (runner, bridges) = FakeRunner::bridges(Ability::Starts);
        let both = format!("{OBFS4}\n{}", sc_tor::SNOWFLAKE_BRIDGES);

        bridges.start(&both).unwrap();

        let section = bridges.section(&both).unwrap();
        assert!(section.contains(&proxy_line(runner.port_of(BridgeTransport::Obfs4))));
        assert!(section.contains(&proxy_line(runner.port_of(BridgeTransport::Snowflake))));
    }

    #[test]
    fn a_transport_that_does_not_start_fails_the_connection() {
        let (_runner, bridges) = FakeRunner::bridges(Ability::FailsToStart);

        assert!(matches!(bridges.start(OBFS4), Err(AppError::Network)));
        assert!(matches!(bridges.section(OBFS4), Err(AppError::Invalid)));
    }

    #[test]
    fn stopping_forgets_the_ports() {
        let (runner, bridges) = FakeRunner::bridges(Ability::Starts);
        bridges.start(OBFS4).unwrap();

        bridges.stop();

        assert_eq!(runner.calls(), ["start Obfs4", "stop"]);
        assert!(matches!(bridges.section(OBFS4), Err(AppError::Invalid)));
        bridges.start(OBFS4).unwrap();
        assert_eq!(runner.calls().len(), 3);
    }

    #[test]
    fn forgetting_reaches_the_runner() {
        let (runner, bridges) = FakeRunner::bridges(Ability::Starts);

        bridges.forget();

        assert_eq!(runner.calls(), ["forget"]);
    }

    #[test]
    fn closed_sockets_are_noticed() {
        let (runner, bridges) = FakeRunner::bridges(Ability::Starts);
        assert!(bridges.listening());

        bridges.start(OBFS4).unwrap();
        assert!(bridges.listening());

        runner.close_sockets();
        assert!(!bridges.listening());
    }
}
