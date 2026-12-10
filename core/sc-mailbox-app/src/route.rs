//! The way to Tor the user chose, as stored and as handed to Tor.
//!
//! ```text
//!  route file ─▶ Route ─▶ plan(helper) ─▶ Plan { bridges TOML, detour TOML }
//!   "direct" | "snowflake" | "obfs4" + bridge lines
//! ```
//! 利用者が選んだ Tor へのつなぎ方。保存の形と、Tor に渡す形。

use std::path::Path;

use sc_tor::{Helper, SNOWFLAKE_BRIDGES, TorDirs};

/// File in the data folder that holds the chosen way. 選んだつなぎ方を置くファイル。
pub const ROUTE_FILE: &str = "route.conf";
const ROUTE_TMP: &str = "route.conf.tmp";
const KIND_DIRECT: &str = "direct";
const KIND_SNOWFLAKE: &str = "snowflake";
const KIND_OBFS4: &str = "obfs4";

/// How to reach Tor; the same three choices as the phone app.
/// Tor へのつなぎ方。本体アプリと同じ 3 つ。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    /// No bridge; Snowflake is taken when no relay answers.
    /// ブリッジなし。中継が応答しなければ Snowflake に切り替える。
    #[default]
    Direct,
    /// The built-in Snowflake bridges. 組み込みの Snowflake。
    Snowflake,
    /// Bridge lines the user pasted, one per line. 利用者が貼ったブリッジの行（1 行に 1 つ）。
    Obfs4(String),
}

/// Why a route cannot be used. つなぎ方を使えない理由。
#[derive(Clone, Copy, Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// The bridge lines do not parse. ブリッジの行を解釈できない。
    #[error("bad bridge lines")]
    Lines,
    /// The bridge program is not beside the executable. ブリッジ用プログラムが隣にない。
    #[error("bridge program missing")]
    NoHelper,
    /// The choice could not be stored. 選択を保存できない。
    #[error("storage failed")]
    Storage,
}

/// What Tor is started with. Tor の起動に渡すもの。
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// TOML of the `[bridges]` section; empty for direct. `[bridges]` の TOML。直接なら空。
    pub bridges: String,
    /// The same for the way taken when the first gets no answer.
    /// 最初のつなぎ方に応答がないときに使う、同じ形の設定。
    pub detour: Option<String>,
}

impl Route {
    /// Reads the stored choice; direct when nothing readable is stored.
    /// 保存した選択を読む。読めるものがなければ直接。
    pub fn load(dir: &Path) -> Self {
        Self::stored(dir).unwrap_or_default()
    }

    /// The stored choice, or `None` when none can be read: nothing is stored
    /// yet, or the file is damaged. Asking again is safer than a direct
    /// connection the user may have chosen against.
    /// 保存した選択。読めなければ `None`（未保存、またはファイルの破損）。利用者が避けた
    /// かもしれない直接接続をするより、選び直してもらう。
    pub(crate) fn stored(dir: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(dir.join(ROUTE_FILE)).ok()?;
        let (kind, lines) = text.split_once('\n').unwrap_or((&text, ""));

        match kind.trim() {
            KIND_DIRECT => Some(Self::Direct),
            KIND_SNOWFLAKE => Some(Self::Snowflake),
            KIND_OBFS4 => Some(Self::Obfs4(lines.to_owned())),
            _ => None,
        }
    }

    /// Stores the choice, whole or not at all. 選択を保存する。途中で落ちても壊れない。
    pub fn save(&self, dir: &Path) -> Result<(), Error> {
        let text = match self {
            Self::Direct => KIND_DIRECT.to_owned(),
            Self::Snowflake => KIND_SNOWFLAKE.to_owned(),
            Self::Obfs4(lines) => format!("{KIND_OBFS4}\n{lines}"),
        };
        let tmp = dir.join(ROUTE_TMP);
        std::fs::write(&tmp, text).map_err(|_| Error::Storage)?;

        std::fs::rename(&tmp, dir.join(ROUTE_FILE)).map_err(|_| Error::Storage)
    }

    /// The settings for Tor, checked without connecting, so that a mistyped
    /// line is refused before it is stored.
    /// Tor に渡す設定。接続せずに確かめる。打ち間違えた行を、保存の前に断るため。
    pub fn plan(&self, dirs: &TorDirs, helper: Option<&Path>) -> Result<Plan, Error> {
        let plan = match self {
            // Without the helper a direct connection simply has no detour.
            // 補助プログラムがなければ、直接の接続に切り替え先がないだけ。
            Self::Direct => Plan {
                bridges: String::new(),
                detour: section(SNOWFLAKE_BRIDGES, helper).ok(),
            },
            Self::Snowflake => Plan {
                bridges: section(SNOWFLAKE_BRIDGES, helper)?,
                detour: None,
            },
            Self::Obfs4(lines) if lines.trim().is_empty() => return Err(Error::Lines),
            Self::Obfs4(lines) => Plan {
                bridges: section(lines, helper)?,
                detour: None,
            },
        };
        sc_tor::check_config(dirs, &plan.bridges).map_err(|_| Error::Lines)?;

        Ok(plan)
    }
}

fn section(lines: &str, helper: Option<&Path>) -> Result<String, Error> {
    let helper = helper.ok_or(Error::NoHelper)?;

    sc_tor::bridge_config(lines, Some(Helper::Program(helper))).map_err(|_| Error::Lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OBFS4_LINE: &str = "obfs4 192.0.2.1:443 0123456789ABCDEF0123456789ABCDEF01234567 \
        cert=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA iat-mode=0";

    fn dirs(dir: &Path) -> TorDirs {
        TorDirs {
            state: dir.join("state"),
            cache: dir.join("cache"),
        }
    }

    #[test]
    fn stored_choice_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Route::load(dir.path()), Route::Direct);

        for route in [
            Route::Snowflake,
            Route::Obfs4(format!("{OBFS4_LINE}\n{OBFS4_LINE}")),
            Route::Direct,
        ] {
            route.save(dir.path()).unwrap();
            assert_eq!(Route::load(dir.path()), route);
        }
    }

    #[test]
    fn nothing_stored_is_no_choice() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Route::stored(dir.path()), None);

        // Direct too is a choice, once the user has stored it.
        // 直接も、利用者が保存すれば選択の 1 つ。
        Route::Direct.save(dir.path()).unwrap();
        assert_eq!(Route::stored(dir.path()), Some(Route::Direct));
    }

    #[test]
    fn an_unreadable_file_is_no_choice() {
        let dir = tempfile::tempdir().unwrap();

        for stored in [&b"bogus\n"[..], b"", b"\xFF\xFE"] {
            std::fs::write(dir.path().join(ROUTE_FILE), stored).unwrap();
            assert_eq!(Route::stored(dir.path()), None);
        }
    }

    #[test]
    fn direct_takes_snowflake_as_detour_only_with_the_helper() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("lyrebird");

        let alone = Route::Direct.plan(&dirs(dir.path()), None).unwrap();
        assert_eq!(alone.bridges, "");
        assert_eq!(alone.detour, None);

        let helped = Route::Direct
            .plan(&dirs(dir.path()), Some(&helper))
            .unwrap();
        assert!(helped.detour.unwrap().contains("snowflake"));
    }

    #[test]
    fn bridges_need_the_helper() {
        let dir = tempfile::tempdir().unwrap();

        let planned = Route::Snowflake.plan(&dirs(dir.path()), None);

        assert_eq!(planned, Err(Error::NoHelper));
    }

    #[test]
    fn mistyped_lines_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("lyrebird");
        let plan = |lines: &str| Route::Obfs4(lines.into()).plan(&dirs(dir.path()), Some(&helper));

        assert_eq!(plan(""), Err(Error::Lines));
        assert_eq!(plan("vanilla 192.0.2.1:443"), Err(Error::Lines));
        assert_eq!(plan("obfs4 not-an-address"), Err(Error::Lines));
        assert!(plan(OBFS4_LINE).unwrap().bridges.contains("obfs4"));
    }
}
