//! The app object over the real Tor network, running its own transports as
//! the iOS app does. The lyrebird program (`SC_TEST_BRIDGE_HELPER`) stands in
//! for the library inside the app. Slow, so run on request:
//! `cargo test -p sc-ffi --release --test runner -- --ignored --nocapture`
//! アプリの入口を、実際の Tor で動かす。iOS 版と同じく、偽装通信は呼び出し側が動かす。
//! アプリ内のライブラリの代わりに、lyrebird のプログラムを使う。時間がかかるので、
//! 指定したときだけ動かす。

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use sc_ffi::{
    App, BridgeHelper, BridgeRunner, BridgeTransport, Change, ChangeListener, Keystore, Phase,
};

const PASSCODE: &str = "12345678";
const WIPE_DAYS: u8 = 7;

/// The helper program, run by hand; its ports are the transports' ports.
/// 手で動かす補助プログラム。そのポートが、偽装通信のポートになる。
struct Program {
    child: Child,
    ports: Vec<(BridgeTransport, u16)>,
}

struct HostRunner {
    program: String,
    state: PathBuf,
    running: Mutex<Option<Program>>,
    launches: AtomicU32,
    forgotten: AtomicU32,
}

impl HostRunner {
    fn launch(&self) -> Program {
        let mut child = Command::new(&self.program)
            .env_clear()
            .env("TOR_PT_MANAGED_TRANSPORT_VER", "1")
            .env("TOR_PT_CLIENT_TRANSPORTS", "obfs4,snowflake")
            .env("TOR_PT_STATE_LOCATION", &self.state)
            .env("TOR_PT_EXIT_ON_STDIN_CLOSE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("helper program starts");
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut ports = Vec::new();

        for line in lines.by_ref().map_while(Result::ok) {
            let words: Vec<&str> = line.split_whitespace().collect();
            if line == "CMETHODS DONE" {
                break;
            }
            let ["CMETHOD", name, "socks5", address] = words[..] else {
                continue;
            };
            let transport = match name {
                "obfs4" => BridgeTransport::Obfs4,
                _ => BridgeTransport::Snowflake,
            };
            ports.push((
                transport,
                address.rsplit(':').next().unwrap().parse().unwrap(),
            ));
        }
        // With its output closed, the program ends at its next line.
        // 出力を閉じると、プログラムは次の行を書くときに終わる。
        std::thread::spawn(move || lines.for_each(drop));
        self.launches.fetch_add(1, Ordering::SeqCst);

        Program { child, ports }
    }

    fn is_running(&self) -> bool {
        self.running.lock().unwrap().is_some()
    }

    /// What iOS does to a suspended app: the ports are gone, and the core
    /// is not told.
    /// iOS が、停止させたアプリにすること。ポートがなくなり、共通部品には知らされない。
    fn close_sockets(&self) {
        let mut running = self.running.lock().unwrap();
        let program = running.as_mut().expect("running");

        program.child.kill().unwrap();
        program.child.wait().unwrap();
    }
}

impl BridgeRunner for HostRunner {
    fn start(&self, transport: BridgeTransport) -> Option<u16> {
        let mut running = self.running.lock().unwrap();
        let program = running.get_or_insert_with(|| self.launch());

        program
            .ports
            .iter()
            .find(|(kind, _)| *kind == transport)
            .map(|(_, port)| *port)
    }

    fn stop(&self) {
        if let Some(mut program) = self.running.lock().unwrap().take() {
            let _ = program.child.kill();
            let _ = program.child.wait();
        }
    }

    fn forget(&self) {
        self.forgotten.fetch_add(1, Ordering::SeqCst);
    }
}

/// Keeps the count in memory and seals nothing. 回数をメモリーに持ち、何も包まない。
#[derive(Default)]
struct MemoryKeystore(Mutex<u32>);

impl Keystore for MemoryKeystore {
    fn seal(&self, plain: Vec<u8>) -> Option<Vec<u8>> {
        Some(plain)
    }

    fn unseal(&self, sealed: Vec<u8>) -> Option<Vec<u8>> {
        Some(sealed)
    }

    fn fail_count(&self) -> Option<u32> {
        Some(*self.0.lock().unwrap())
    }

    fn set_fail_count(&self, count: u32) -> bool {
        *self.0.lock().unwrap() = count;
        true
    }

    fn destroy(&self) {}
}

struct Deaf;

impl ChangeListener for Deaf {
    fn on_change(&self, _change: Change, _contact: i64) {}
}

fn timed(what: &str, work: impl FnOnce()) {
    let began = Instant::now();
    work();
    println!("{what}: {:.1}s", began.elapsed().as_secs_f64());
}

/// Set-up through Snowflake, a transport that died behind the core's back,
/// a change to the direct way, and a wipe.
/// Snowflake での初回設定、共通部品の知らないうちに止まった偽装通信、直接への変更、全削除。
#[test]
#[ignore = "needs the Tor network"]
fn the_app_runs_its_own_transports() {
    let dir = tempfile::tempdir().unwrap();
    let runner = Arc::new(HostRunner {
        program: std::env::var("SC_TEST_BRIDGE_HELPER").expect("SC_TEST_BRIDGE_HELPER"),
        state: dir.path().join("pt"),
        running: Mutex::new(None),
        launches: AtomicU32::new(0),
        forgotten: AtomicU32::new(0),
    });
    let helper = BridgeHelper::Runner {
        runner: runner.clone(),
    };
    let app = App::new(
        dir.path().join("app").to_str().unwrap().to_owned(),
        helper,
        Box::new(MemoryKeystore::default()),
        Box::new(Deaf),
    )
    .unwrap();
    let launches = || runner.launches.load(Ordering::SeqCst);

    timed("set up through Snowflake", || {
        app.create(
            PASSCODE.to_owned(),
            None,
            WIPE_DAYS,
            sc_ffi::snowflake_bridges(),
        )
        .unwrap();
    });
    assert_eq!(app.phase(), Phase::Open);
    assert_eq!(launches(), 1);

    // Lock and unlock: the Tor client and the transport are kept.
    // 施錠と解錠。Tor のクライアントと偽装通信は、そのまま使う。
    app.lock();
    timed("unlock, transport alive", || {
        app.unlock(PASSCODE.to_owned()).unwrap()
    });
    assert_eq!(launches(), 1);

    // The transport died: the unlock starts it and Tor again.
    // 偽装通信が止まっていた。解錠で、偽装通信と Tor を起動し直す。
    app.lock();
    runner.close_sockets();
    timed("unlock, transport gone", || {
        app.unlock(PASSCODE.to_owned()).unwrap()
    });
    assert_eq!(launches(), 2);
    assert_eq!(app.phase(), Phase::Open);

    // The direct way: Snowflake is started for the detour and stopped once
    // a relay has answered.
    // 直接。切り替え用に Snowflake を起動し、中継が応答したら止める。
    app.set_route(None, String::new()).unwrap();
    assert!(!runner.is_running());
    timed("unlock, direct", || {
        app.unlock(PASSCODE.to_owned()).unwrap()
    });
    assert_eq!(launches(), 3);
    assert!(!runner.is_running());
    assert!(!app.detoured());

    app.wipe();
    assert_eq!(app.phase(), Phase::Fresh);
    assert_eq!(runner.forgotten.load(Ordering::SeqCst), 1);
}
