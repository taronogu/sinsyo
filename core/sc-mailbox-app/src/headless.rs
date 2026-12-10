//! The mode without a window, for servers: what `sc-mailbox` does, with the
//! pairing QR drawn as text and renewed when it lapses.
//! 画面なしのモード。サーバー用。`sc-mailbox` と同じ動きで、組み合わせの QR を文字で描き、
//! 期限が来たら描き直す。

use std::path::Path;
use std::time::Duration;

use sc_mailbox_app::qr;
use sc_mailbox_app::service::{Fault, Phase, Reach, Service, Setup, Ways};

const POLL: Duration = Duration::from_millis(500);

/// Runs until the process is ended, or a fault needs the operator.
/// プロセスが終わるまで動く。管理者の対処が要る失敗では戻る。
pub fn run(dir: &Path, bridges: Option<&Path>) -> Result<(), String> {
    let bridges = match bridges {
        Some(path) => std::fs::read_to_string(path).map_err(|error| format!("bridges: {error}"))?,
        None => String::new(),
    };
    let service = Service::start(Setup {
        dir: dir.to_path_buf(),
        helper: None,
        ways: Ways::Fixed(bridges),
    })
    .map_err(|error| error.to_string())?;

    let mut printed: Option<Phase> = None;
    let mut reach = Reach::Publishing;
    loop {
        let status = service.status();
        if printed.as_ref() != Some(&status.phase) {
            print(&status.phase, dir)?;
            printed = Some(status.phase.clone());
            reach = Reach::Publishing;
        }
        if status.reach != reach {
            print_reach(&status.phase, status.reach);
            reach = status.reach;
        }
        std::thread::sleep(POLL);
    }
}

/// Tells whether the mailbox reached itself through Tor. The times show
/// outages of the network, nothing the owner did.
/// 預かり役が、Tor を通して自分自身に接続できたかを出力する。時刻から分かるのは回線の不通
/// だけで、持ち主の操作は分からない。
fn print_reach(phase: &Phase, reach: Reach) {
    match (phase, reach) {
        (Phase::Choosing | Phase::Connecting | Phase::Stopped(_), _) | (_, Reach::Publishing) => {}
        (Phase::Pairing(_), Reach::Reachable) => {
            println!("The onion service can be reached: the code can be scanned now.");
        }
        (Phase::Keeping, Reach::Reachable) => println!("The onion service can be reached."),
        (_, Reach::Lost) => println!("The onion service cannot be reached; checking again."),
    }
}

fn print(phase: &Phase, dir: &Path) -> Result<(), String> {
    match phase {
        // Not in this mode: its way to Tor is given at start.
        // このモードでは起きない。Tor へのつなぎ方は、起動のときに渡される。
        Phase::Choosing => {}
        Phase::Connecting => println!("connecting to Tor ..."),
        Phase::Pairing(pairing) => print_pairing(&pairing.text, dir),
        Phase::Keeping => println!("mailbox running"),
        Phase::Stopped(Fault::Network) => println!("Tor did not connect; trying again"),
        Phase::Stopped(Fault::Route(_)) => return Err("bad Tor configuration".into()),
        Phase::Stopped(Fault::Storage) => return Err("storage failed".into()),
    }

    Ok(())
}

fn print_pairing(text: &str, dir: &Path) {
    if let Some(blocks) = qr::blocks(text) {
        println!("{blocks}");
    }
    // The same content as text, for terminals that cannot draw the code.
    // 同じ内容の文字列。QR を描けない端末のために出す。
    println!("{text}");
    println!("Scan this code with the app within 10 minutes. It works once.");
    println!("Do not let anyone else see or photograph it.");
    println!("A new code is drawn when this one lapses.");
    println!("Publishing the onion service; the code works once that is done (about a minute).");
    println!(
        "To pair again later, stop this program, delete {} and start it again.",
        dir.display()
    );
}
