//! The PC mailbox app (spec 6.1): one program for macOS, Windows and Linux.
//!
//!     sc-mailbox-app                                    the window
//!     sc-mailbox-app --headless <data directory> [bridges.toml]
//!
//! Set SC_MAILBOX_LOG (for example `info,tor_hsservice=debug`) to see what
//! the Tor side is doing. Arti hides addresses in these lines.
//! SC_MAILBOX_LOG を設定すると、Tor 側の動きが見える。アドレスは Arti が伏せる。
//!
//! PC の預かり専用アプリ。macOS、Windows、Linux で同じプログラム。

// No console window beside the app's own. With it, the headless mode prints
// only where its output is redirected or piped.
// アプリのウィンドウの横に、コンソールを出さない。その代わり、画面なしのモードの出力は、
// リダイレクトかパイプで受けたときだけ見える。
#![cfg_attr(windows, windows_subsystem = "windows")]

mod autostart;
mod headless;
mod text;
mod ui;

use std::path::PathBuf;

use sc_mailbox_app::paths;
use sc_mailbox_app::service::{Service, Setup, Ways};

use crate::ui::{Backend, Opening};

const USAGE: &str = "usage: sc-mailbox-app [--minimized]
       sc-mailbox-app --headless <data directory> [bridges.toml]";
const HEADLESS_FLAG: &str = "--headless";
const HELP_FLAGS: [&str; 2] = ["--help", "-h"];
const LOG_VAR: &str = "SC_MAILBOX_LOG";

/// What the command line asks for. コマンド行が求める動作。
enum Mode {
    Window(Opening),
    Headless {
        dir: PathBuf,
        bridges: Option<PathBuf>,
    },
    Help,
}

fn main() {
    if let Ok(filters) = std::env::var(LOG_VAR) {
        env_logger::Builder::new().parse_filters(&filters).init();
    }

    let outcome = match mode(std::env::args().skip(1)) {
        Ok(Mode::Window(opening)) => ui::run(backend, opening).map_err(|error| error.to_string()),
        Ok(Mode::Headless { dir, bridges }) => headless::run(&dir, bridges.as_deref()),
        Ok(Mode::Help) => {
            println!("{USAGE}");
            Ok(())
        }
        Err(message) => Err(message),
    };

    if let Err(message) = outcome {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

fn mode(mut args: impl Iterator<Item = String>) -> Result<Mode, String> {
    let Some(first) = args.next() else {
        return Ok(Mode::Window(Opening::Shown));
    };
    if first == autostart::MINIMIZED_FLAG {
        return Ok(Mode::Window(Opening::Minimized));
    }
    if HELP_FLAGS.contains(&first.as_str()) {
        return Ok(Mode::Help);
    }
    if first != HEADLESS_FLAG {
        return Err(USAGE.into());
    }

    let dir = args.next().ok_or(USAGE)?;
    Ok(Mode::Headless {
        dir: dir.into(),
        bridges: args.next().map(PathBuf::from),
    })
}

/// Takes the per-user data folder and starts the mailbox on it.
/// 利用者ごとのデータのフォルダーを確保し、その上で預かり役を起動する。
fn backend() -> Backend {
    let started = paths::data_dir().and_then(|dir| {
        Service::start(Setup {
            dir,
            helper: paths::helper(),
            ways: Ways::Stored,
        })
    });

    match started {
        Ok(service) => Backend::Running(service),
        Err(error) => Backend::Refused(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Mode, String> {
        mode(args.iter().map(|arg| (*arg).to_owned()))
    }

    #[test]
    fn no_argument_opens_the_window() {
        assert!(matches!(parsed(&[]), Ok(Mode::Window(Opening::Shown))));
        assert!(matches!(
            parsed(&["--minimized"]),
            Ok(Mode::Window(Opening::Minimized))
        ));
    }

    #[test]
    fn headless_needs_a_directory() {
        assert!(parsed(&["--headless"]).is_err());
        assert!(parsed(&["--unknown"]).is_err());

        let Ok(Mode::Headless { dir, bridges }) = parsed(&["--headless", "data", "b.toml"]) else {
            panic!("not headless");
        };
        assert_eq!(dir, PathBuf::from("data"));
        assert_eq!(bridges, Some(PathBuf::from("b.toml")));
    }
}
