//! The PC mailbox app. Runs without a screen; the pairing QR is drawn as text.
//!
//!     sc-mailbox <data directory> [bridges.toml]
//!     sc-mailbox --public [--effort <n>] [--registrations <n>] <data directory> [bridges.toml]
//!
//! Set SC_MAILBOX_LOG (for example `info,tor_hsservice=debug`) to see what
//! the Tor side is doing. Arti hides addresses in these lines. In public
//! mode the variable is ignored: nothing is logged (spec 6.5.3).
//! SC_MAILBOX_LOG を設定すると、Tor 側の動きが見える。アドレスは Arti が伏せる。公開モード
//! では、この変数を無視し、何もログに出さない（仕様 6.5.3）。
//!
//! 画面なしで動く PC の預かり専用アプリ。組み合わせの QR は文字で描く。`--public` を付けると、
//! 公開の預かり役（仕様 6.5）として動く。

use std::path::{Path, PathBuf};

use qrcode::QrCode;
use qrcode::render::unicode::Dense1x2;
use sc_engine::TorNet;
use sc_mailboxd::{Daemon, PublicConfig, PublicDaemon};
use sc_tor::{Tor, TorDirs};

const USAGE: &str = "usage: sc-mailbox [--public [--effort <n>] [--registrations <n>]] \
                     <data directory> [bridges.toml]";
const LOG_VAR: &str = "SC_MAILBOX_LOG";
const PUBLIC_FLAG: &str = "--public";
const EFFORT_FLAG: &str = "--effort";
const REGISTRATIONS_FLAG: &str = "--registrations";

/// Whom the mailbox serves. 預かり役が誰に応えるか。
enum Mode {
    /// One owner, paired by QR (spec 6.2). 持ち主 1 人。QR で組になる。
    Personal,
    /// Anyone who registers (spec 6.5). 登録した誰でも。
    Public,
}

/// The command line. コマンドラインの内容。
struct Args {
    mode: Mode,
    effort: Option<u32>,
    registrations: Option<usize>,
    dir: PathBuf,
    bridges: Option<PathBuf>,
}

impl Args {
    fn parse(mut words: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut mode = Mode::Personal;
        let (mut effort, mut registrations) = (None, None);
        let mut paths = Vec::new();
        while let Some(word) = words.next() {
            match word.as_str() {
                PUBLIC_FLAG => mode = Mode::Public,
                EFFORT_FLAG => effort = Some(number(words.next())?),
                REGISTRATIONS_FLAG => registrations = Some(number(words.next())?),
                _ => paths.push(PathBuf::from(word)),
            }
        }

        let mut paths = paths.into_iter();
        let dir = paths.next().ok_or(USAGE)?;
        let bridges = paths.next();
        if paths.next().is_some() {
            return Err(USAGE.into());
        }

        Ok(Self {
            mode,
            effort,
            registrations,
            dir,
            bridges,
        })
    }
}

fn number<T: std::str::FromStr>(word: Option<String>) -> Result<T, String> {
    let parsed = word.and_then(|word| word.parse().ok());

    parsed.ok_or_else(|| USAGE.to_owned())
}

#[tokio::main]
async fn main() {
    if let Err(message) = run().await {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let args = Args::parse(std::env::args().skip(1))?;
    // A public mailbox keeps no record of connections or operations; the
    // lines of the Tor side would be one.
    // 公開の預かり役は、接続や操作の記録を残さない。Tor 側の行は、その記録になる。
    if let (Mode::Personal, Ok(filters)) = (&args.mode, std::env::var(LOG_VAR)) {
        env_logger::Builder::new().parse_filters(&filters).init();
    }

    let bridges = match &args.bridges {
        Some(path) => std::fs::read_to_string(path).map_err(|error| format!("bridges: {error}"))?,
        None => String::new(),
    };

    println!("connecting to Tor ...");
    let dirs = TorDirs {
        state: args.dir.join("tor-state"),
        cache: args.dir.join("tor-cache"),
    };
    let tor = Tor::start(&dirs, &bridges, None)
        .await
        .map_err(|error| error.to_string())?;
    let net = TorNet::new(tor, 0).map_err(|error| error.to_string())?;

    match args.mode {
        Mode::Personal => run_personal(net, &args.dir).await,
        Mode::Public => run_public(net, &args).await,
    }
}

async fn run_personal(net: TorNet, dir: &Path) -> Result<(), String> {
    let daemon = Daemon::open(net, dir).map_err(|error| error.to_string())?;
    if !daemon.is_paired() {
        show_pairing(&daemon, dir)?;
    }

    println!("mailbox running");
    daemon.run().await.map_err(|error| error.to_string())
}

async fn run_public(net: TorNet, args: &Args) -> Result<(), String> {
    let mut config = PublicConfig::new(&args.dir);
    if let Some(effort) = args.effort {
        config.settings.effort = effort;
    }
    if let Some(registrations) = args.registrations {
        config.settings.tenants_max = registrations;
    }
    let disk = config.disk.clone();
    let daemon = PublicDaemon::open(net, &args.dir, config).map_err(|error| error.to_string())?;
    // Measured once the folder exists. フォルダーができてから測る。
    let disk_percent = disk();

    println!("public mailbox running");
    println!("address: {}", daemon.onion());
    println!(
        "registrations: {}, disk used: {disk_percent} %",
        daemon.tenants()
    );
    println!("Anyone who knows the address can register. Nothing is logged.");
    daemon.run().await.map_err(|error| error.to_string())
}

fn show_pairing(daemon: &Daemon<TorNet>, dir: &Path) -> Result<(), String> {
    let qr = daemon.begin_pairing().map_err(|error| error.to_string())?;
    let code = QrCode::new(qr.to_text()).map_err(|error| error.to_string())?;

    println!("{}", code.render::<Dense1x2>().quiet_zone(true).build());
    // The same content as text, for terminals that cannot draw the code.
    // 同じ内容の文字列。QR を描けない端末のために出す。
    println!("{}", qr.to_text());
    println!("Scan this code with the app within 10 minutes. It works once.");
    println!("Do not let anyone else see or photograph it.");
    println!("To pair again later, delete {} and restart.", dir.display());
    Ok(())
}
