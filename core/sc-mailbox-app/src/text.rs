//! Every line the window shows, in one table per language.
//! 画面に出す文言。言語ごとに 1 つの表にまとめる。

use std::sync::OnceLock;

/// The marker a number or name replaces in a line. 行の中で、数や名前に置き換える印。
const SLOT: &str = "{}";

/// The lines of one language. 1 つの言語の文言。
pub struct Text {
    /// Window title. ウィンドウの題。
    pub app: &'static str,

    // Frame titles, in the phone app's shell-prompt style.
    // 枠の題。本体アプリと同じ、シェルのプロンプト風。
    pub title_wait: &'static str,
    pub title_pair: &'static str,
    pub title_keep: &'static str,
    pub title_reset: &'static str,
    pub title_route: &'static str,
    pub title_fault: &'static str,
    pub title_quit: &'static str,

    pub connecting: &'static str,
    pub working_secs: &'static str,
    pub tor_answer_wait: &'static str,
    pub tor_answered: &'static str,
    pub tor_detour: &'static str,
    pub tor_percent: &'static str,
    pub connecting_note: &'static str,
    pub connect_failed: &'static str,
    pub retry_in_secs: &'static str,
    pub connect_failed_note: &'static str,
    pub route_unusable: &'static str,
    pub helper_missing: &'static str,
    pub storage_failed: &'static str,
    pub in_use: &'static str,

    pub pair_head: &'static str,
    pub pair_how: &'static str,
    pub pair_secret: &'static str,
    pub pair_valid: &'static str,
    pub pair_renews: &'static str,
    pub pair_publishing: &'static str,
    pub pair_ready: &'static str,
    pub pair_lost: &'static str,

    pub keep_head: &'static str,
    pub keep_state: &'static str,
    pub keep_reachable: &'static str,
    pub keep_publishing: &'static str,
    pub keep_lost: &'static str,
    pub keep_kept: &'static str,
    pub keep_kept_value: &'static str,
    pub keep_stored: &'static str,
    pub keep_period: &'static str,
    pub keep_period_value: &'static str,
    pub keep_route: &'static str,
    pub keep_records: &'static str,
    pub keep_records_value: &'static str,
    pub keep_start: &'static str,
    pub close_note: &'static str,

    pub route_direct: &'static str,
    pub route_snowflake: &'static str,
    pub route_obfs4: &'static str,
    pub route_detoured: &'static str,
    pub route_first: &'static str,
    pub route_head: &'static str,
    pub route_note: &'static str,
    pub route_direct_note: &'static str,
    pub route_snowflake_note: &'static str,
    pub route_obfs4_note: &'static str,
    pub route_lines_head: &'static str,
    pub route_lines_hint: &'static str,
    pub route_no_helper: &'static str,
    pub route_saved: &'static str,
    pub invalid: &'static str,
    pub failed: &'static str,

    pub reset_head: &'static str,
    pub reset_what: &'static str,
    pub reset_address: &'static str,
    pub reset_phone: &'static str,
    pub reset_final: &'static str,
    pub reset_done: &'static str,

    pub quit_head: &'static str,
    pub quit_what: &'static str,
    pub quit_keep: &'static str,

    pub on: &'static str,
    pub off: &'static str,
    pub autostart_on: &'static str,
    pub autostart_off: &'static str,

    pub key_route: &'static str,
    pub key_autostart: &'static str,
    pub key_reset: &'static str,
    pub key_reset_run: &'static str,
    pub key_back: &'static str,
    pub key_save: &'static str,
    pub key_connect: &'static str,
    pub key_retry: &'static str,
    pub key_quit: &'static str,
}

/// Japanese, in the short system style of the phone app.
/// 日本語。本体アプリと同じ、短いシステム風の文体。
pub const JA: Text = Text {
    app: "SINSYO Keeper",

    title_wait: "$ mailbox wait",
    title_pair: "$ mailbox pair",
    title_keep: "$ mailbox",
    title_reset: "$ mailbox reset",
    title_route: "$ mailbox route",
    title_fault: "$ mailbox",
    title_quit: "$ mailbox quit",

    connecting: "tor: 接続中 ...",
    working_secs: "処理中（経過 {} 秒）",
    tor_answer_wait: "中継応答待機",
    tor_answered: "[ ok ] 中継応答",
    tor_detour: "[warn] 直接接続不可 · Snowflake 切替",
    tor_percent: "経路情報 {}%",
    connecting_note: "Tor 経路構築中。通常 10-30 秒。超過時: 接続方法変更可",
    connect_failed: "tor: 接続失敗",
    retry_in_secs: "自動再試行残 {} 秒",
    connect_failed_note: "要確認: 回線、接続方法",
    route_unusable: "ブリッジ設定不正。要接続方法再設定",
    helper_missing: "ブリッジ用プログラム (lyrebird): 未検出。要再インストール/直接接続変更",
    storage_failed: "保存領域入出力失敗。要確認: 空容量、権限",
    in_use: "起動済。同一データ二重起動不可",

    pair_head: "所有者未登録。ペアリング待機中",
    pair_how: "本体アプリ保管役登録: 下記 QR 読取",
    pair_secret: "第三者提示禁止。撮影禁止",
    pair_valid: "有効 10 分・1 回限。残 {}",
    pair_renews: "期限後: 新 QR 自動更新",
    pair_publishing: "オニオンサービス公開処理中。完了前読取不可（通常 1 分以内）",
    pair_ready: "オニオンサービス接続確認済。読取可",
    pair_lost: "オニオンサービス接続確認不可。再確認中（読取不可）",

    keep_head: "保管中",
    keep_state: "状態",
    keep_reachable: "稼働中（オニオンサービス接続確認済）",
    keep_publishing: "オニオンサービス公開処理中（通常 1 分以内）",
    keep_lost: "オニオンサービス接続確認不可（再確認中）",
    keep_kept: "保管数",
    keep_kept_value: "{} 個",
    keep_stored: "保存量",
    keep_period: "保管期間",
    keep_period_value: "{} 日（経過分自動消去）",
    keep_route: "接続方法",
    keep_records: "接続記録",
    keep_records_value: "非保存",
    keep_start: "自動起動",
    close_note: "本ウィンドウ閉鎖: 保管停止。要常時起動維持",

    route_direct: "直接接続",
    route_snowflake: "Snowflake 経由",
    route_obfs4: "obfs4 ブリッジ経由",
    route_detoured: "直接接続不可。Snowflake 経由接続",
    route_first: "初回設定。保存前 Tor 未接続",
    route_head: "Tor 接続方法選択",
    route_note: "Tor 遮断環境: ブリッジ使用",
    route_direct_note: "Tor 利用、通信事業者判明。接続不可時: Snowflake 切替",
    route_snowflake_note: "ビデオ通話偽装。設定不要",
    route_obfs4_note: "入手済ブリッジ行貼付",
    route_lines_head: "obfs4 ブリッジ入力 · 1 行 1 件",
    route_lines_hint: "obfs4 192.0.2.1:443 ...",
    route_no_helper: "ブリッジ用プログラム: 未検出。直接接続限定",
    route_saved: "保存完了。再接続中",
    invalid: "入力不正",
    failed: "失敗",

    reset_head: "初期化",
    reset_what: "所有者登録・保管中全データ削除",
    reset_address: "保管役アドレス変更。要新 QR 再登録",
    reset_phone: "本体アプリ側: 要旧保管役削除",
    reset_final: "取消不可",
    reset_done: "初期化完了。再接続中",

    quit_head: "終了",
    quit_what: "終了時: 保管停止。不在中着信保管不可",
    quit_keep: "保管継続: 「復帰」。最小化可",

    on: "有効",
    off: "無効",
    autostart_on: "ログイン時自動起動登録",
    autostart_off: "ログイン時自動起動解除",

    key_route: "接続方法",
    key_autostart: "自動起動: {}",
    key_reset: "初期化",
    key_reset_run: "初期化実行",
    key_back: "復帰",
    key_save: "保存・再接続",
    key_connect: "保存・接続",
    key_retry: "即時再試行",
    key_quit: "終了",
};

pub const EN: Text = Text {
    app: "SINSYO Keeper",

    title_wait: "$ mailbox wait",
    title_pair: "$ mailbox pair",
    title_keep: "$ mailbox",
    title_reset: "$ mailbox reset",
    title_route: "$ mailbox route",
    title_fault: "$ mailbox",
    title_quit: "$ mailbox quit",

    connecting: "tor: connecting ...",
    working_secs: "working ({} s elapsed)",
    tor_answer_wait: "waiting for relay",
    tor_answered: "[ ok ] relay answered",
    tor_detour: "[warn] direct blocked · switching to Snowflake",
    tor_percent: "directory {}%",
    connecting_note: "building Tor circuit. usually 10-30 s. if longer: change the route",
    connect_failed: "tor: connection failed",
    retry_in_secs: "retrying in {} s",
    connect_failed_note: "check: the network, the route",
    route_unusable: "bridge settings are wrong. set the route again",
    helper_missing: "bridge program (lyrebird) not found. reinstall, or change to direct",
    storage_failed: "storage read/write failed. check: free space, permissions",
    in_use: "already running. the same data cannot be opened twice",

    pair_head: "no owner yet. waiting for pairing",
    pair_how: "in the phone app, register a mailbox: scan the QR below",
    pair_secret: "show no one else. do not photograph",
    pair_valid: "valid 10 min · single use. left {}",
    pair_renews: "after that: a new QR replaces it",
    pair_publishing: "publishing onion service. not ready to scan (usually under 1 min)",
    pair_ready: "onion service reachable. ready to scan",
    pair_lost: "onion service not reachable. checking again (not ready to scan)",

    keep_head: "keeping",
    keep_state: "status",
    keep_reachable: "running (onion service reachable)",
    keep_publishing: "publishing onion service (usually under 1 min)",
    keep_lost: "onion service not reachable (checking again)",
    keep_kept: "items kept",
    keep_kept_value: "{}",
    keep_stored: "stored",
    keep_period: "kept for",
    keep_period_value: "{} days (older mail is erased)",
    keep_route: "route",
    keep_records: "connection records",
    keep_records_value: "not kept",
    keep_start: "start at login",
    close_note: "closing this window stops the mailbox. keep it running",

    route_direct: "direct",
    route_snowflake: "via Snowflake",
    route_obfs4: "via obfs4 bridge",
    route_detoured: "direct blocked. connected via Snowflake",
    route_first: "first step. nothing connects to Tor until you save",
    route_head: "choose the Tor route",
    route_note: "where Tor is blocked: use a bridge",
    route_direct_note: "your carrier sees Tor use. if it cannot connect: Snowflake",
    route_snowflake_note: "looks like a video call. nothing to set",
    route_obfs4_note: "paste bridge lines you obtained",
    route_lines_head: "obfs4 bridges · one a line",
    route_lines_hint: "obfs4 192.0.2.1:443 ...",
    route_no_helper: "bridge program not found. direct only",
    route_saved: "saved. reconnecting",
    invalid: "invalid input",
    failed: "failed",

    reset_head: "reset",
    reset_what: "erases the owner's registration and all stored mail",
    reset_address: "the mailbox address changes. register again with a new QR",
    reset_phone: "in the phone app: remove the old mailbox",
    reset_final: "cannot be undone",
    reset_done: "reset done. reconnecting",

    quit_head: "quit",
    quit_what: "quitting stops the mailbox. mail sent while it is off is not kept",
    quit_keep: "to keep going: \"back\". minimizing is fine",

    on: "on",
    off: "off",
    autostart_on: "start at login: on",
    autostart_off: "start at login: off",

    key_route: "route",
    key_autostart: "start at login: {}",
    key_reset: "reset",
    key_reset_run: "reset now",
    key_back: "back",
    key_save: "save · reconnect",
    key_connect: "save · connect",
    key_retry: "retry now",
    key_quit: "quit",
};

/// The language tag of Japanese, as systems report it ("ja", "ja-JP").
/// 日本語の言語タグ。システムは「ja」「ja-JP」のように返す。
const JAPANESE: &str = "ja";

/// The lines to show: Japanese on a Japanese system, English on every other.
/// 表示する文言。システムが日本語なら日本語、それ以外は英語。
pub fn text() -> &'static Text {
    static CHOSEN: OnceLock<&'static Text> = OnceLock::new();

    CHOSEN.get_or_init(|| table_for(sys_locale::get_locale().as_deref()))
}

/// The table for a system language tag; an unknown system reads English.
/// システムの言語タグに合う表。言語が分からないときは英語。
fn table_for(locale: Option<&str>) -> &'static Text {
    let language = locale
        .and_then(|tag| tag.split(['-', '_']).next())
        .unwrap_or_default();
    if language.eq_ignore_ascii_case(JAPANESE) {
        return &JA;
    }

    &EN
}

/// Puts `value` into the slot of `line`. `line` の印の位置に `value` を入れる。
pub fn fill(line: &str, value: impl std::fmt::Display) -> String {
    line.replacen(SLOT, &value.to_string(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_goes_into_the_slot() {
        assert_eq!(fill(JA.working_secs, 12), "処理中（経過 12 秒）");
        assert_eq!(fill(JA.pair_valid, "9:41"), "有効 10 分・1 回限。残 9:41");
    }

    #[test]
    fn japanese_systems_read_japanese() {
        for tag in ["ja", "ja-JP", "ja_JP", "JA-jp"] {
            assert_eq!(table_for(Some(tag)).keep_head, JA.keep_head, "{tag}");
        }
    }

    #[test]
    fn other_systems_read_english() {
        for tag in [Some("en-US"), Some("fi-FI"), Some("jam"), Some(""), None] {
            assert_eq!(table_for(tag).keep_head, EN.keep_head, "{tag:?}");
        }
    }

    #[test]
    fn both_languages_take_the_same_values() {
        let pairs = [
            (JA.working_secs, EN.working_secs),
            (JA.tor_percent, EN.tor_percent),
            (JA.retry_in_secs, EN.retry_in_secs),
            (JA.pair_valid, EN.pair_valid),
            (JA.keep_kept_value, EN.keep_kept_value),
            (JA.keep_period_value, EN.keep_period_value),
            (JA.key_autostart, EN.key_autostart),
        ];
        for (japanese, english) in pairs {
            assert_eq!(japanese.matches(SLOT).count(), 1, "{japanese}");
            assert_eq!(english.matches(SLOT).count(), 1, "{english}");
        }
    }
}
