//! "Start at login", per OS: a launchd agent on macOS, the `Run` key on
//! Windows, an XDG autostart entry elsewhere.
//! 「ログイン時に起動」。macOS は launchd のエージェント、Windows は `Run` キー、
//! それ以外は XDG の自動起動。

use std::path::Path;

/// Passed at login so the window starts out of the way.
/// ログイン時の起動で渡す。ウィンドウを最小化して始める。
pub const MINIMIZED_FLAG: &str = "--minimized";
// The folder macOS makes the passing copies of quarantined apps in.
// macOS が、隔離中のアプリの一時的な写しを作るフォルダー。
const TRANSLOCATION_DIR: &str = "AppTranslocation";

/// Whether the app starts when the user logs in. ログイン時にアプリを起動するか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autostart {
    /// Starts at login. ログイン時に起動する。
    On,
    /// Does not. 起動しない。
    Off,
}

/// What is set now. An entry for a copy of the app that has moved counts as off.
/// 今の設定。移動前のアプリを指す登録は、無効と数える。
pub fn state() -> Autostart {
    let Ok(exe) = std::env::current_exe() else {
        return Autostart::Off;
    };

    if os::registered().is_some_and(|entry| entry == os::entry(&exe)) {
        return Autostart::On;
    }

    Autostart::Off
}

/// Registers this executable, or removes the registration.
/// この実行ファイルを登録する。または登録を消す。
pub fn set(wanted: Autostart) -> std::io::Result<()> {
    match wanted {
        Autostart::On => register(&std::env::current_exe()?),
        Autostart::Off => os::unregister(),
    }
}

/// Registers `exe`, unless an entry for it would not start it.
/// `exe` を登録する。登録しても起動できない場合は、登録しない。
fn register(exe: &Path) -> std::io::Result<()> {
    if !can_register(exe) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }

    os::register(&os::entry(exe))
}

/// False when the OS could not start `exe` from an entry written for it.
/// `exe` のための登録を書いても、OS が起動できないなら偽。
fn can_register(exe: &Path) -> bool {
    // A desktop entry has one line per key, and `Exec` has no way to
    // write a line break.
    // desktop entry は 1 行に 1 項目。`Exec` には、改行を書く方法がない。
    let breaks_entry = cfg!(all(unix, not(target_os = "macos"))) && has_line_break(exe);
    // macOS runs an app that is still in quarantine from a copy at a path
    // made for that run: nothing is there at the next login.
    // macOS は、隔離が解けていないアプリを、その回のために作った場所の写しから動かす。
    // 次のログインのとき、そこには何もない。
    let is_passing = cfg!(target_os = "macos") && is_translocated(exe);

    !breaks_entry && !is_passing
}

/// True for a path App Translocation made, such as
/// `/private/var/folders/../T/AppTranslocation/<id>/d/<app>/..`.
/// App Translocation が作った場所なら真。
fn is_translocated(exe: &Path) -> bool {
    exe.components()
        .any(|part| part.as_os_str() == TRANSLOCATION_DIR)
}

fn has_line_break(exe: &Path) -> bool {
    exe.to_string_lossy().contains(['\n', '\r'])
}

#[cfg(target_os = "macos")]
mod os {
    use super::*;

    const LABEL: &str = "app.sc.term.mailbox";
    const AGENTS_DIR: &str = "Library/LaunchAgents";

    /// The launchd agent for `exe`. `exe` を起動する launchd のエージェント。
    pub fn entry(exe: &Path) -> String {
        let exe = xml_text(&exe.to_string_lossy());

        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe}</string>
        <string>{MINIMIZED_FLAG}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
        )
    }

    fn xml_text(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    fn agent_file() -> Option<std::path::PathBuf> {
        let home = std::env::var_os("HOME")?;

        Some(
            Path::new(&home)
                .join(AGENTS_DIR)
                .join(format!("{LABEL}.plist")),
        )
    }

    pub fn registered() -> Option<String> {
        std::fs::read_to_string(agent_file()?).ok()
    }

    pub fn register(entry: &str) -> std::io::Result<()> {
        let file = agent_file().ok_or(std::io::ErrorKind::NotFound)?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }

        std::fs::write(file, entry)
    }

    pub fn unregister() -> std::io::Result<()> {
        let file = agent_file().ok_or(std::io::ErrorKind::NotFound)?;

        remove_if_there(&file)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use super::*;

    const ENTRY_FILE: &str = "autostart/sinsyo-keeper.desktop";

    /// The XDG autostart entry for `exe`. `exe` を起動する XDG の自動起動の登録。
    pub fn entry(exe: &Path) -> String {
        let exe = quoted(&exe.to_string_lossy());

        format!(
            "[Desktop Entry]\nType=Application\nName=SINSYO Keeper\n\
             Exec={exe} {MINIMIZED_FLAG}\n"
        )
    }

    fn entry_file() -> Option<std::path::PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|config| !config.is_empty());
        let config = match config {
            Some(config) => std::path::PathBuf::from(config),
            None => Path::new(&std::env::var_os("HOME")?).join(".config"),
        };

        Some(config.join(ENTRY_FILE))
    }

    pub fn registered() -> Option<String> {
        std::fs::read_to_string(entry_file()?).ok()
    }

    pub fn register(entry: &str) -> std::io::Result<()> {
        let file = entry_file().ok_or(std::io::ErrorKind::NotFound)?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }

        std::fs::write(file, entry)
    }

    pub fn unregister() -> std::io::Result<()> {
        let file = entry_file().ok_or(std::io::ErrorKind::NotFound)?;

        remove_if_there(&file)
    }
}

#[cfg(windows)]
mod os {
    use super::*;
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "SINSYO Keeper";

    /// The command line Windows runs at login. Windows がログイン時に実行するコマンド行。
    pub fn entry(exe: &Path) -> String {
        format!("\"{}\" {MINIMIZED_FLAG}", exe.display())
    }

    pub fn registered() -> Option<String> {
        let run = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(RUN_KEY)
            .ok()?;

        run.get_value(VALUE).ok()
    }

    pub fn register(entry: &str) -> std::io::Result<()> {
        let (run, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;

        run.set_value(VALUE, &entry)
    }

    pub fn unregister() -> std::io::Result<()> {
        let (run, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;

        match run.delete_value(VALUE) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// Quotes as the Desktop Entry spec asks for `Exec` arguments: a backslash
/// before `"`, `` ` ``, `$` and `\`, each backslash then doubled as in any
/// string value, and `%`, which begins a field code, doubled.
/// Desktop Entry の仕様が `Exec` の引数に求める形で引用する。`"`、`` ` ``、`$`、`\` の前に
/// バックスラッシュを置き、文字列の値の規則に従ってバックスラッシュを 2 つ重ねる。`%` は
/// フィールドコードの始まりなので、2 つ重ねる。
#[cfg(any(all(unix, not(target_os = "macos")), test))]
fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for letter in text.chars() {
        match letter {
            '"' | '`' | '$' => quoted.push_str(r"\\"),
            '\\' => quoted.push_str(r"\\\"),
            '%' => quoted.push('%'),
            _ => {}
        }
        quoted.push(letter);
    }
    quoted.push('"');

    quoted
}

#[cfg(unix)]
fn remove_if_there(file: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(file) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registers this test program with the OS and removes it again.
    /// この試験のプログラムを OS に登録し、消す。
    #[test]
    #[ignore = "changes this user's login items"]
    fn registration_round_trip() {
        set(Autostart::On).unwrap();
        assert_eq!(state(), Autostart::On);

        set(Autostart::Off).unwrap();
        assert_eq!(state(), Autostart::Off);
        assert_eq!(os::registered(), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn agent_runs_the_executable_minimized() {
        let entry = os::entry(Path::new("/Applications/a & b/sc-mailbox-app"));

        assert!(entry.contains("<string>/Applications/a &amp; b/sc-mailbox-app</string>"));
        assert!(entry.contains("<string>--minimized</string>"));
        assert!(entry.contains("<key>RunAtLoad</key>\n    <true/>"));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn desktop_entry_quotes_the_path() {
        let entry = os::entry(Path::new("/opt/my $apps/sc-mailbox-app"));

        assert!(entry.contains("Exec=\"/opt/my \\\\$apps/sc-mailbox-app\" --minimized\n"));
    }

    #[test]
    fn a_translocated_app_is_not_registered_on_macos() {
        let passing = Path::new(
            "/private/var/folders/x1/abc/T/AppTranslocation/6E9F-01/d/SINSYO Keeper.app\
             /Contents/MacOS/sc-mailbox-app",
        );
        let installed = Path::new("/Applications/mailbox.app/Contents/MacOS/sc-mailbox-app");

        assert!(is_translocated(passing));
        assert!(!is_translocated(installed));
        assert_eq!(can_register(passing), !cfg!(target_os = "macos"));
        assert!(can_register(installed));
    }

    #[test]
    fn a_path_with_a_line_break_is_not_put_in_a_desktop_entry() {
        let broken = Path::new("/opt/a\nb/sc-mailbox-app");
        let on_desktop_entries = cfg!(all(unix, not(target_os = "macos")));

        assert!(has_line_break(broken));
        assert!(has_line_break(Path::new("/opt/a\rb/sc-mailbox-app")));
        assert!(!has_line_break(Path::new("/opt/a b/sc-mailbox-app")));
        assert_eq!(can_register(broken), !on_desktop_entries);
        assert!(can_register(Path::new("/opt/a b/sc-mailbox-app")));
    }

    /// The value is read twice: as a string (`\\` is one backslash), then
    /// as a command line (`\$` is a dollar sign, `%%` a percent sign).
    /// 値は 2 回解釈される。まず文字列として（`\\` はバックスラッシュ 1 つ）、次にコマンド行
    /// として（`\$` はドル記号、`%%` はパーセント記号）。
    #[test]
    fn an_exec_argument_survives_both_readings() {
        assert_eq!(quoted("/opt/a b/app"), r#""/opt/a b/app""#);
        assert_eq!(quoted("/opt/100%/app"), r#""/opt/100%%/app""#);
        assert_eq!(quoted(r#"/opt/$a`b"c"#), r#""/opt/\\$a\\`b\\"c""#);
        assert_eq!(quoted(r"/opt/a\b"), r#""/opt/a\\\\b""#);
    }

    #[cfg(windows)]
    #[test]
    fn run_value_quotes_the_path() {
        let entry = os::entry(Path::new(r"C:\Program Files\sc\sc-mailbox-app.exe"));

        assert_eq!(
            entry,
            r#""C:\Program Files\sc\sc-mailbox-app.exe" --minimized"#
        );
    }
}
