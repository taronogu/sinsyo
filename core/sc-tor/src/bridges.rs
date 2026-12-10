//! Bridge settings (spec 9): the lines a user enters, turned into the
//! `[bridges]` section Arti reads.
//!
//! ```text
//!  "obfs4 1.2.3.4:443 FP cert=… iat-mode=0"   ┐
//!  "snowflake 192.0.2.3:80 FP url=… ice=…"    ┴─▶ bridge_config ─▶ TOML ─▶ Tor::start
//!                                       helper ─┘
//!  helper: a program    (Arti starts it on demand)             Android, PC
//!       or local ports  (transports that already run in-app)   iOS
//! ```
//! ブリッジの設定（仕様 9）。利用者が入力した行を、Arti が読む `[bridges]` に変える。

use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;

use toml::{Table, Value};

use crate::Error;

/// A way to disguise the connection to a bridge. ブリッジへの接続を偽装する方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// Looks like random bytes. 乱数の列に見せる。
    Obfs4,
    /// Looks like a video call. ビデオ通話に見せる。
    Snowflake,
}

impl Transport {
    const ALL: [Self; 2] = [Self::Obfs4, Self::Snowflake];

    /// The name in bridge lines and in Arti's settings. ブリッジの行と Arti の設定での名前。
    fn name(self) -> &'static str {
        match self {
            Self::Obfs4 => "obfs4",
            Self::Snowflake => "snowflake",
        }
    }

    fn of_line(line: &str) -> Option<Self> {
        let name = line.split_whitespace().next()?;

        Self::ALL
            .into_iter()
            .find(|transport| transport.name() == name)
    }
}

/// A transport that already runs, as a SOCKS5 port on this device.
/// 既に動いている偽装通信。この端末の SOCKS5 のポートで待ち受けている。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listener {
    /// What it speaks. 話す方式。
    pub transport: Transport,
    /// Its port on 127.0.0.1. 127.0.0.1 でのポート。
    pub port: u16,
}

/// What speaks the transports. 偽装通信を話すもの。
#[derive(Clone, Copy, Debug)]
pub enum Helper<'a> {
    /// A program that speaks every transport; Arti starts it on demand.
    /// 全ての方式を話すプログラム。必要になったときに Arti が起動する。
    Program(&'a Path),
    /// Transports the caller runs, where no program can be started (iOS).
    /// 呼び出し側が動かしている偽装通信。プログラムを起動できない環境（iOS）で使う。
    Running(&'a [Listener]),
}

/// The Snowflake bridges built into Tor Browser: `conf/builtin.json` of
/// rdsys-admin at the commit tor-browser-build pins (same on 2026-12-09).
/// They change rarely, but they do change: compare before each release.
/// Tor Browser に組み込まれている Snowflake のブリッジ。rdsys-admin の `conf/builtin.json`
/// （tor-browser-build が固定するコミット。2026-12-09 に一致を確認）。まれに変わるので、
/// 版を出す前に見比べる。
pub const SNOWFLAKE_BRIDGES: &str = "\
snowflake 192.0.2.3:80 2B280B23E1107BB62ABFC40DDCC8824814F80A72 fingerprint=2B280B23E1107BB62ABFC40DDCC8824814F80A72 url=https://1098762253.rsc.cdn77.org/ fronts=app.datapacket.com,www.datapacket.com ice=stun:stun.epygi.com:3478,stun:stun.uls.co.za:3478,stun:stun.voipgate.com:3478,stun:stun.mixvoip.com:3478,stun:stun.telnyx.com:3478,stun:stun.hot-chilli.net:3478,stun:stun.fitauto.ru:3478,stun:stun.m-online.net:3478 utls-imitate=hellorandomizedalpn
snowflake 192.0.2.4:80 8838024498816A039FCBBAB14E6F40A0843051FA fingerprint=8838024498816A039FCBBAB14E6F40A0843051FA url=https://1098762253.rsc.cdn77.org/ fronts=app.datapacket.com,www.datapacket.com ice=stun:stun.epygi.com:3478,stun:stun.uls.co.za:3478,stun:stun.voipgate.com:3478,stun:stun.mixvoip.com:3478,stun:stun.telnyx.com:3478,stun:stun.hot-chilli.net:3478,stun:stun.fitauto.ru:3478,stun:stun.m-online.net:3478 utls-imitate=hellorandomizedalpn
";

/// Turns bridge lines (one per line; blank lines are skipped) into the TOML
/// for [`crate::Tor::start`]. No lines means a direct connection and gives an
/// empty string. A line whose transport `helper` does not speak is refused.
/// ブリッジの行（1 行に 1 つ。空行は飛ばす）を、[`crate::Tor::start`] に渡す TOML に変える。
/// 行がなければ直接の接続で、空の文字列を返す。`helper` が話せない方式の行は断る。
pub fn bridge_config(lines: &str, helper: Option<Helper<'_>>) -> Result<String, Error> {
    let needed = transports_of(lines)?;
    if needed.is_empty() {
        return Ok(String::new());
    }
    let transports = match helper.ok_or(Error::Config)? {
        Helper::Program(program) => vec![program_table(program)?],
        Helper::Running(running) => running_tables(running, &needed)?,
    };
    let lines: Vec<&str> = bridge_lines(lines).collect();

    let mut bridges = Table::new();
    bridges.insert("enabled".into(), true.into());
    bridges.insert("bridges".into(), lines.into());
    bridges.insert("transports".into(), transports.into());
    let mut root = Table::new();
    root.insert("bridges".into(), bridges.into());

    toml::to_string(&root).map_err(|_| Error::Config)
}

/// The transports `lines` need, each once, so the caller knows what to run.
/// A line with another transport, or none, is refused.
/// `lines` が必要とする方式（重複なし）。呼び出し側が、何を動かすかを知るため。
/// それ以外の方式の行と、方式のない行は断る。
pub fn transports_of(lines: &str) -> Result<Vec<Transport>, Error> {
    let mut needed = Vec::new();
    for line in bridge_lines(lines) {
        let transport = Transport::of_line(line).ok_or(Error::Config)?;
        if !needed.contains(&transport) {
            needed.push(transport);
        }
    }

    Ok(needed)
}

fn bridge_lines(lines: &str) -> impl Iterator<Item = &str> {
    lines.lines().map(str::trim).filter(|line| !line.is_empty())
}

fn program_table(program: &Path) -> Result<Value, Error> {
    let program = program.to_str().ok_or(Error::Config)?;
    let protocols: Vec<&str> = Transport::ALL.into_iter().map(Transport::name).collect();

    // A literal path: Arti would otherwise expand `$` and `~` in it.
    // 文字どおりのパスとして渡す。そうしないと、Arti が `$` や `~` を展開する。
    let mut path = Table::new();
    path.insert("literal".into(), program.into());
    let mut transport = Table::new();
    transport.insert("protocols".into(), protocols.into());
    transport.insert("path".into(), path.into());

    Ok(Value::Table(transport))
}

// One table per transport: each listens on its own port.
// 方式ごとに 1 つの表。それぞれ別のポートで待ち受けている。
fn running_tables(running: &[Listener], needed: &[Transport]) -> Result<Vec<Value>, Error> {
    let all_run = needed
        .iter()
        .all(|transport| running.iter().any(|at| at.transport == *transport));
    if !all_run {
        return Err(Error::Config);
    }

    Ok(running.iter().map(listener_table).collect())
}

fn listener_table(listener: &Listener) -> Value {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, listener.port));
    let mut transport = Table::new();
    transport.insert("protocols".into(), vec![listener.transport.name()].into());
    transport.insert("proxy_addr".into(), address.to_string().into());

    Value::Table(transport)
}
