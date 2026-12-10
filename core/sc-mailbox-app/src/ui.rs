//! The window: the phone app's terminal look, drawn from [`Status`].
//!
//! ```text
//!  ┌ title ─────────────── way to Tor ┐   every frame: read Status ─▶ pick the scene
//!  │ body (QR / state / settings)     │   a key pressed ─▶ Action ─▶ Service command
//!  │ notice                           │
//!  └ [key] [key] [key] ───────────────┘
//! ```
//! 画面。本体アプリと同じ端末風の見た目で、[`Status`] を描く。

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, Color32, ColorImage, FontData, FontDefinitions, FontFamily, FontId, Layout,
    Margin, Rect, RichText, Sense, Stroke, TextStyle, TextureHandle, TextureOptions, Vec2,
};
use sc_mailbox::BLOB_TTL_SECS;
use sc_mailbox_app::paths;
use sc_mailbox_app::qr;
use sc_mailbox_app::route::{self, Route};
use sc_mailbox_app::service::{Fault, Pairing, Phase, Reach, Service, Status};
use sc_tor::Way;

use crate::autostart::{self, Autostart};
use crate::text::{Text, fill, text};

// Colours of the phone app's "D 端末" theme. 本体アプリの「D 端末」の配色。
const BACK: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
const TEXT: Color32 = Color32::from_rgb(0xAA, 0xB7, 0xAF);
const BRIGHT: Color32 = Color32::from_rgb(0xD6, 0xE2, 0xDA);
const GREEN: Color32 = Color32::from_rgb(0x4A, 0xF2, 0xA1);
// Light enough to read at the small size (contrast 5.8 on black).
// 小さい文字でも読める明るさ（黒地との対比 5.8）。
const DIM: Color32 = Color32::from_rgb(0x7A, 0x8A, 0x80);
const WARN: Color32 = Color32::from_rgb(0xE8, 0xC5, 0x47);
const RED: Color32 = Color32::from_rgb(0xFF, 0x5A, 0x4F);
const LINE: Color32 = Color32::from_rgb(0x1C, 0x26, 0x20);
const ENTRY_BACK: Color32 = Color32::from_rgb(0x0A, 0x0F, 0x0C);

const BODY_SIZE: f32 = 15.0;
const SMALL_SIZE: f32 = 12.0;
const BIG_SIZE: f32 = 30.0;
const SIDE_MARGIN: i8 = 18;
const KEYS_HEIGHT: f32 = 48.0;
const LABEL_WIDTH: f32 = 110.0;
const ENTRY_ROWS: usize = 6;
const WINDOW_SIZE: Vec2 = Vec2::new(640.0, 860.0);
const WINDOW_MIN: Vec2 = Vec2::new(520.0, 600.0);
/// Side of `assets/icon-256.rgba`, in pixels. `assets/icon-256.rgba` の一辺の画素数。
const ICON_SIDE: u32 = 256;

// OFL 1.1; see licenses/MPLUS1Code-OFL.txt. ライセンスは licenses/ にある。
const FONT: &[u8] = include_bytes!("../assets/MPLUS1Code-Regular.ttf");
const FONT_NAME: &str = "mplus-1-code";

/// A line that moves while work is going on, so a wait does not look like a
/// fault.
/// 作業中に動く印。待ちが故障に見えないようにする。
const WORKING_MARKS: [char; 4] = ['|', '/', '-', '\\'];
const WORKING_STEPS_PER_SEC: f64 = 4.0;
const TICK: Duration = Duration::from_millis(250);
// Long enough to read a notice; then it would only describe the past.
// 知らせを読むのに足りる時間。それを過ぎると、過去の説明でしかなくなる。
const NOTICE_FOR: Duration = Duration::from_secs(8);
// The key that confirms a reset sits where the key that asked for it was: a
// double click must not confirm.
// 初期化を確定するキーは、初期化を求めたキーと同じ場所にある。2 度押しで確定させない。
const CONFIRM_PAUSE: Duration = Duration::from_secs(1);
const SECS_PER_DAY: u64 = 86_400;
const SECS_PER_MIN: u64 = 60;
/// The name and version in the corner of the title bar: major.minor, as in
/// the phone app's bar.
/// 題の帯の端に出す名前と版。本体アプリの帯と同じく、major.minor まで。
const APP_TAG: &str = concat!(
    "sinsyo keeper ",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR"),
);

/// How the window first appears. ウィンドウの最初の出し方。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// On screen. 画面に出す。
    Shown,
    /// Out of the way, after a start at login. ログイン時の起動なので、最小化しておく。
    Minimized,
}

/// What the window runs on. ウィンドウが表示する対象。
pub enum Backend {
    /// The mailbox. 預かり役。
    Running(Service),
    /// The data folder could not be taken. データのフォルダーを使えなかった。
    Refused(paths::Error),
}

/// The window's icon, drawn by tools/make-icon.py. On macOS the bundle's icon
/// shows instead.
/// ウィンドウのアイコン。tools/make-icon.py が描く。macOS では .app のアイコンが出る。
fn icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("../assets/icon-256.rgba").to_vec(),
        width: ICON_SIDE,
        height: ICON_SIDE,
    }
}

/// Opens the window and returns when it is closed. Closing ends the mailbox.
/// `start` runs once the window exists: where no window can open, nothing
/// connects to Tor.
/// ウィンドウを開き、閉じられたら戻る。閉じると預かり役も終わる。`start` は、ウィンドウが
/// できてから実行する。ウィンドウを開けない環境では、Tor に接続しない。
pub fn run(start: impl FnOnce() -> Backend + 'static, opening: Opening) -> eframe::Result {
    let text = text();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(text.app)
            .with_icon(icon())
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size(WINDOW_MIN),
        ..Default::default()
    };

    eframe::run_native(
        text.app,
        options,
        Box::new(move |created| {
            theme(&created.egui_ctx);
            Ok(Box::new(App::new(text, start(), opening)))
        }),
    )
}

fn theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    fonts
        .font_data
        .insert(FONT_NAME.into(), Arc::new(FontData::from_static(FONT)));
    for family in [FontFamily::Monospace, FontFamily::Proportional] {
        fonts.families.insert(family, vec![FONT_NAME.into()]);
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        for (text_style, size) in [
            (TextStyle::Body, BODY_SIZE),
            (TextStyle::Button, BODY_SIZE),
            (TextStyle::Monospace, BODY_SIZE),
            (TextStyle::Small, SMALL_SIZE),
            (TextStyle::Heading, BIG_SIZE),
        ] {
            style
                .text_styles
                .insert(text_style, FontId::monospace(size));
        }
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);

        let visuals = &mut style.visuals;
        visuals.panel_fill = BACK;
        visuals.window_fill = BACK;
        visuals.extreme_bg_color = ENTRY_BACK;
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = LINE;
        visuals.selection.stroke = Stroke::new(1.0, GREEN);
        visuals.text_cursor.stroke = Stroke::new(2.0, GREEN);
    });
}

/// The screen the user has opened over the state. 利用者が状態の上に開いた画面。
enum Screen {
    State,
    /// Since when the confirmation is on show. 確認を表示し始めた時刻。
    Reset(Instant),
    Route(Draft),
    /// The window was asked to close while the mailbox keeps blobs.
    /// 預かり中に、ウィンドウを閉じる操作があった。
    Quit,
}

/// A route being edited. 編集中のつなぎ方。
struct Draft {
    choice: Choice,
    lines: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Direct,
    Snowflake,
    Obfs4,
}

/// Whether routes through bridges can be chosen. ブリッジ経由のつなぎ方を選べるか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Bridges {
    Usable,
    /// The bridge program is not shipped. ブリッジ用プログラムを同梱していない。
    NoHelper,
}

/// How one choice is drawn. 選択肢 1 つの描き方。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Offer {
    Chosen,
    Open,
    /// Shown, but cannot be picked. 表示するが、選べない。
    Closed,
}

impl Draft {
    fn of(route: Route) -> Self {
        match route {
            Route::Direct => Self {
                choice: Choice::Direct,
                lines: String::new(),
            },
            Route::Snowflake => Self {
                choice: Choice::Snowflake,
                lines: String::new(),
            },
            Route::Obfs4(lines) => Self {
                choice: Choice::Obfs4,
                lines,
            },
        }
    }

    fn route(&self) -> Route {
        match self.choice {
            Choice::Direct => Route::Direct,
            Choice::Snowflake => Route::Snowflake,
            Choice::Obfs4 => Route::Obfs4(self.lines.clone()),
        }
    }
}

/// What a function key does. ファンクションキーの動作。
#[derive(Clone, Copy)]
enum Action {
    OpenRoute,
    SaveRoute,
    ChooseRoute,
    OpenReset,
    RunReset,
    ToggleAutostart,
    Back,
    Retry,
    Quit,
}

/// A function key in the bottom bar. 下の帯のファンクションキー。
struct Key {
    label: String,
    color: Color32,
    action: Action,
}

impl Key {
    fn new(label: impl Into<String>, color: Color32, action: Action) -> Self {
        Self {
            label: label.into(),
            color,
            action,
        }
    }
}

/// The QR as a texture, kept while the same code is on show.
/// テクスチャにした QR。同じ QR を表示している間、使い回す。
struct QrView {
    text: String,
    side: usize,
    texture: TextureHandle,
}

/// The outcome of the last key, shown for a while. 直前の操作の結果。しばらく表示する。
struct Notice {
    text: &'static str,
    since: Instant,
}

struct App {
    text: &'static Text,
    backend: Backend,
    screen: Screen,
    /// The route being picked before the first connection.
    /// 最初の接続の前に選んでいるつなぎ方。
    first: Draft,
    notice: Option<Notice>,
    qr: Option<QrView>,
    autostart: Autostart,
    opening: Opening,
    /// The user confirmed the end: the next request to close goes through.
    /// 利用者が終了を確定した。次の「閉じる」は、そのまま通す。
    quitting: bool,
}

impl App {
    fn new(text: &'static Text, backend: Backend, opening: Opening) -> Self {
        Self {
            text,
            backend,
            screen: Screen::State,
            first: Draft::of(Route::default()),
            notice: None,
            qr: None,
            autostart: autostart::state(),
            opening,
            quitting: false,
        }
    }

    fn status(&self) -> Option<Status> {
        match &self.backend {
            Backend::Running(service) => Some(service.status()),
            Backend::Refused(_) => None,
        }
    }

    fn service(&self) -> Option<&Service> {
        match &self.backend {
            Backend::Running(service) => Some(service),
            Backend::Refused(_) => None,
        }
    }

    fn title(&self, status: Option<&Status>) -> &'static str {
        match (&self.screen, status.map(|status| &status.phase)) {
            (Screen::Reset(_), _) => self.text.title_reset,
            (Screen::Route(_), _) => self.text.title_route,
            (Screen::Quit, _) => self.text.title_quit,
            (Screen::State, Some(Phase::Choosing)) => self.text.title_route,
            (Screen::State, Some(Phase::Connecting)) => self.text.title_wait,
            (Screen::State, Some(Phase::Pairing(_))) => self.text.title_pair,
            (Screen::State, Some(Phase::Keeping)) => self.text.title_keep,
            (Screen::State, Some(Phase::Stopped(_)) | None) => self.text.title_fault,
        }
    }

    fn keys(&self, status: Option<&Status>) -> Vec<Key> {
        let text = self.text;
        let Some(status) = status else {
            return vec![Key::new(text.key_quit, TEXT, Action::Quit)];
        };
        let route = Key::new(text.key_route, TEXT, Action::OpenRoute);
        let autostart = Key::new(
            fill(text.key_autostart, self.on_off(self.autostart)),
            TEXT,
            Action::ToggleAutostart,
        );

        match (&self.screen, &status.phase) {
            (Screen::Reset(_), _) => vec![
                Key::new(text.key_back, TEXT, Action::Back),
                Key::new(text.key_reset_run, RED, Action::RunReset),
            ],
            (Screen::Quit, _) => vec![
                Key::new(text.key_back, TEXT, Action::Back),
                Key::new(text.key_quit, RED, Action::Quit),
            ],
            (Screen::Route(_), _) => vec![
                Key::new(text.key_back, TEXT, Action::Back),
                Key::new(text.key_save, GREEN, Action::SaveRoute),
            ],
            // Nothing else makes sense before there is a way to Tor.
            // Tor へのつなぎ方が決まるまで、ほかの操作には意味がない。
            (Screen::State, Phase::Choosing) => {
                vec![Key::new(text.key_connect, GREEN, Action::ChooseRoute)]
            }
            (Screen::State, Phase::Connecting) => vec![route],
            // Damaged storage does not mend by trying again: a reset is
            // the way out.
            // 壊れた保存領域は、やり直しても直らない。初期化が、抜け出す手段になる。
            (Screen::State, Phase::Stopped(Fault::Storage)) => vec![
                route,
                Key::new(text.key_retry, GREEN, Action::Retry),
                Key::new(text.key_reset, RED, Action::OpenReset),
            ],
            (Screen::State, Phase::Stopped(_)) => {
                vec![route, Key::new(text.key_retry, GREEN, Action::Retry)]
            }
            (Screen::State, Phase::Pairing(_)) => vec![route, autostart],
            (Screen::State, Phase::Keeping) => vec![
                route,
                autostart,
                Key::new(text.key_reset, RED, Action::OpenReset),
            ],
        }
    }

    fn on_off(&self, autostart: Autostart) -> &'static str {
        match autostart {
            Autostart::On => self.text.on,
            Autostart::Off => self.text.off,
        }
    }

    fn notify(&mut self, text: &'static str) {
        self.notice = Some(Notice {
            text,
            since: Instant::now(),
        });
    }

    fn apply(&mut self, action: Action, ctx: &egui::Context) {
        self.notice = None;
        match action {
            Action::OpenRoute => {
                let stored = self.service().map(Service::route).unwrap_or_default();
                self.screen = Screen::Route(Draft::of(stored));
            }
            Action::SaveRoute => self.save_route(),
            Action::ChooseRoute => self.choose_route(),
            Action::OpenReset => self.screen = Screen::Reset(Instant::now()),
            Action::RunReset => self.run_reset(),
            Action::ToggleAutostart => self.toggle_autostart(),
            Action::Back => self.screen = Screen::State,
            Action::Retry => {
                if let Some(service) = self.service() {
                    service.reconnect();
                }
            }
            Action::Quit => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn run_reset(&mut self) {
        let Screen::Reset(shown) = self.screen else {
            return;
        };
        if shown.elapsed() < CONFIRM_PAUSE {
            return;
        }

        if let Some(service) = self.service() {
            service.reset();
        }
        self.notify(self.text.reset_done);
        self.screen = Screen::State;
    }

    /// Closing ends the mailbox, and nothing tells the owner: ask first while
    /// it keeps blobs for one.
    /// 閉じると預かり役が止まり、持ち主には何も伝わらない。持ち主がいる間は、先に確かめる。
    fn holds_closing(&self, status: Option<&Status>) -> bool {
        let keeping = status.is_some_and(|status| status.phase == Phase::Keeping);

        keeping && !self.quitting
    }

    fn save_route(&mut self) {
        let (Screen::Route(draft), Some(service)) = (&self.screen, self.service()) else {
            return;
        };

        match service.reroute(&draft.route()) {
            Ok(()) => {
                self.notify(self.text.route_saved);
                self.screen = Screen::State;
            }
            Err(error) => self.notify(route_refusal(self.text, error)),
        }
    }

    /// Stores the first choice; the worker connects once it is stored.
    /// 最初の選択を保存する。保存されると、作業スレッドが接続する。
    fn choose_route(&mut self) {
        let Some(service) = self.service() else {
            return;
        };

        if let Err(error) = service.reroute(&self.first.route()) {
            self.notify(route_refusal(self.text, error));
        }
    }

    fn toggle_autostart(&mut self) {
        let (wanted, done) = match self.autostart {
            Autostart::On => (Autostart::Off, self.text.autostart_off),
            Autostart::Off => (Autostart::On, self.text.autostart_on),
        };
        match autostart::set(wanted) {
            Ok(()) => self.notify(done),
            Err(_) => self.notify(self.text.failed),
        }
        self.autostart = autostart::state();
    }

    fn body(&mut self, ui: &mut egui::Ui, status: Option<&Status>) {
        let text = self.text;
        if !matches!(status.map(|status| &status.phase), Some(Phase::Pairing(_))) {
            // The code is a secret: off the graphics memory once not on show.
            // QR は秘密。表示しなくなったら、描画用のメモリーからも消す。
            self.qr = None;
        }
        let Some(status) = status else {
            let Backend::Refused(error) = &self.backend else {
                return;
            };
            return line(ui, refusal(text, error), RED, BODY_SIZE);
        };

        let bridges = if self.service().is_some_and(Service::has_helper) {
            Bridges::Usable
        } else {
            Bridges::NoHelper
        };
        match &mut self.screen {
            Screen::Reset(_) => reset_body(ui, text),
            Screen::Quit => quit_body(ui, text),
            Screen::Route(draft) => route_body(ui, text, draft, bridges),
            Screen::State => self.state_body(ui, status, bridges),
        }
    }

    fn state_body(&mut self, ui: &mut egui::Ui, status: &Status, bridges: Bridges) {
        let text = self.text;
        match &status.phase {
            Phase::Choosing => {
                line(ui, text.route_first, GREEN, BODY_SIZE);
                route_body(ui, text, &mut self.first, bridges);
            }
            Phase::Connecting => connecting_body(ui, text, status),
            Phase::Stopped(fault) => stopped_body(ui, text, *fault, status),
            Phase::Pairing(pairing) => {
                pairing_lines(ui, text, pairing, status.reach);
                self.draw_qr(ui, &pairing.text);
            }
            Phase::Keeping => {
                let (state, state_color) = match status.reach {
                    Reach::Publishing => (text.keep_publishing, WARN),
                    Reach::Reachable => (text.keep_reachable, GREEN),
                    Reach::Lost => (text.keep_lost, RED),
                };
                let rows = [
                    (text.keep_state, state.to_owned(), state_color),
                    (text.keep_route, way_name(text, status).to_owned(), TEXT),
                    (
                        text.keep_period,
                        fill(text.keep_period_value, BLOB_TTL_SECS / SECS_PER_DAY),
                        TEXT,
                    ),
                    (
                        text.keep_kept,
                        fill(text.keep_kept_value, status.kept),
                        TEXT,
                    ),
                    (text.keep_stored, size_text(status.stored_bytes), TEXT),
                    (text.keep_records, text.keep_records_value.to_owned(), TEXT),
                    (
                        text.keep_start,
                        self.on_off(self.autostart).to_owned(),
                        TEXT,
                    ),
                ];
                keeping_body(ui, text, &rows);
            }
        }
    }

    /// Draws the code as large as fits, each module a whole number of
    /// screen pixels, so the edges stay sharp for a camera.
    /// QR を収まる最大の大きさで描く。升目を画面の画素の整数倍にして、カメラに対して
    /// 輪郭をくっきり保つ。
    fn draw_qr(&mut self, ui: &mut egui::Ui, text: &str) {
        if self.qr.as_ref().is_none_or(|view| view.text != text) {
            self.qr = load_qr(ui.ctx(), text);
        }
        let Some(view) = &self.qr else {
            return;
        };

        let pixels_per_point = ui.ctx().pixels_per_point();
        let room = ui.available_size();
        let room_pixels = room.x.min(room.y) * pixels_per_point;
        let module_pixels = (room_pixels / view.side as f32).floor().max(1.0);
        let size = view.side as f32 * module_pixels / pixels_per_point;

        let (area, _) = ui.allocate_exact_size(Vec2::new(room.x, size), Sense::hover());
        let corner = area.center() - Vec2::splat(size / 2.0);
        let snapped = (corner.to_vec2() * pixels_per_point).round() / pixels_per_point;
        let square = Rect::from_min_size(snapped.to_pos2(), Vec2::splat(size));
        let whole = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter()
            .image(view.texture.id(), square, whole, Color32::WHITE);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // The marks and the countdowns move without input.
        // 作業中の印と残り時間は、入力がなくても動く。
        ctx.request_repaint_after(TICK);
        if self.opening == Opening::Minimized {
            // Out of sight, the first choice would not be made, and nothing would run.
            // 見えない所に置くと、最初の選択がされず、何も動かない。
            let choosing = self
                .status()
                .is_some_and(|status| status.phase == Phase::Choosing);
            if !choosing {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
            self.opening = Opening::Shown;
        }

        let status = self.status();
        let status = status.as_ref();
        let asked_to_close = ctx.input(|input| input.viewport().close_requested());
        if asked_to_close && self.holds_closing(status) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.screen = Screen::Quit;
        }
        let title = self.title(status);
        let keys = self.keys(status);
        self.notice
            .take_if(|notice| notice.since.elapsed() > NOTICE_FOR);
        let notice = self.notice.as_ref().map_or("", |notice| notice.text);
        let way = status
            .map(|status| way_tag(self.text, status))
            .unwrap_or_default();

        title_bar(ui, title, &way);
        let pressed = key_bar(ui, &keys);
        notice_bar(ui, notice);
        egui::CentralPanel::default()
            .frame(panel(10))
            .show(ui, |ui| self.body(ui, status));

        if let Some(action) = pressed {
            self.apply(action, &ctx);
        }
    }
}

fn panel(vertical: i8) -> egui::Frame {
    egui::Frame::NONE
        .fill(BACK)
        .inner_margin(Margin::symmetric(SIDE_MARGIN, vertical))
}

fn title_bar(ui: &mut egui::Ui, title: &str, way: &str) {
    egui::Panel::top("title")
        .frame(panel(8))
        .show_separator_line(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                line(ui, title, GREEN, SMALL_SIZE);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    line(ui, APP_TAG, DIM, SMALL_SIZE);
                    line(ui, way, DIM, SMALL_SIZE);
                });
            });
        });
    rule(ui, egui::Panel::top("title-rule"));
}

/// Draws the keys and returns the action of the one pressed.
/// キーを描き、押されたキーの動作を返す。
fn key_bar(ui: &mut egui::Ui, keys: &[Key]) -> Option<Action> {
    let mut pressed = None;
    egui::Panel::bottom("keys")
        .frame(egui::Frame::NONE.fill(BACK))
        .show_separator_line(false)
        .exact_size(KEYS_HEIGHT)
        .show(ui, |ui| {
            ui.columns(keys.len(), |cells| {
                for (cell, key) in cells.iter_mut().zip(keys) {
                    let label = RichText::new(&key.label).color(key.color).size(BODY_SIZE);
                    let button = egui::Button::new(label).frame(false);
                    if cell
                        .centered_and_justified(|cell| cell.add(button))
                        .inner
                        .clicked()
                    {
                        pressed = Some(key.action);
                    }
                }
            });
        });
    rule(ui, egui::Panel::bottom("keys-rule"));

    pressed
}

fn notice_bar(ui: &mut egui::Ui, notice: &str) {
    if notice.is_empty() {
        return;
    }
    egui::Panel::bottom("notice")
        .frame(panel(6))
        .show_separator_line(false)
        .show(ui, |ui| line(ui, notice, WARN, SMALL_SIZE));
}

fn rule(ui: &mut egui::Ui, edge: egui::Panel) {
    edge.frame(egui::Frame::NONE.fill(LINE))
        .show_separator_line(false)
        .exact_size(1.0)
        .show(ui, |_| {});
}

fn line(ui: &mut egui::Ui, text: &str, color: Color32, size: f32) {
    ui.label(RichText::new(text).color(color).size(size));
}

fn working(ui: &mut egui::Ui, text: &str) {
    let step = ui.input(|input| input.time * WORKING_STEPS_PER_SEC) as usize;
    let mark = WORKING_MARKS[step % WORKING_MARKS.len()];

    line(ui, &format!("{mark} {text}"), WARN, SMALL_SIZE);
}

/// The start of Tor as the core reports it: the switch to Snowflake, whether
/// a relay answered, and Arti's estimate.
/// 共通部品が伝える Tor の起動の様子。Snowflake への切り替え、中継の応答、Arti の見積もり。
fn tor_lines(ui: &mut egui::Ui, text: &Text, progress: sc_tor::Progress) {
    if progress.detour {
        line(ui, text.tor_detour, WARN, SMALL_SIZE);
    }
    if progress.answered {
        line(ui, text.tor_answered, GREEN, SMALL_SIZE);
    } else {
        working(ui, text.tor_answer_wait);
    }
    line(
        ui,
        &fill(text.tor_percent, u64::from(progress.percent)),
        GREEN,
        SMALL_SIZE,
    );
}

fn connecting_body(ui: &mut egui::Ui, text: &Text, status: &Status) {
    line(ui, text.connecting, GREEN, BODY_SIZE);
    tor_lines(ui, text, sc_mailbox_app::service::tor_progress());
    working(
        ui,
        &fill(text.working_secs, status.since.elapsed().as_secs()),
    );
    line(ui, text.connecting_note, DIM, SMALL_SIZE);
}

fn stopped_body(ui: &mut egui::Ui, text: &Text, fault: Fault, status: &Status) {
    let what = match fault {
        Fault::Network => text.connect_failed,
        Fault::Route(route::Error::NoHelper) => text.helper_missing,
        Fault::Route(_) => text.route_unusable,
        Fault::Storage => text.storage_failed,
    };
    line(ui, what, RED, BODY_SIZE);

    if let Some(retry_at) = status.retry_at {
        let left = retry_at.saturating_duration_since(Instant::now()).as_secs();
        working(ui, &fill(text.retry_in_secs, left));
        line(ui, text.connect_failed_note, DIM, SMALL_SIZE);
    }
}

fn pairing_lines(ui: &mut egui::Ui, text: &Text, pairing: &Pairing, reach: Reach) {
    let left = pairing
        .expires
        .saturating_duration_since(Instant::now())
        .as_secs();
    let clock = format!("{}:{:02}", left / SECS_PER_MIN, left % SECS_PER_MIN);

    line(ui, text.pair_head, GREEN, BODY_SIZE);
    line(ui, text.pair_how, TEXT, BODY_SIZE);
    line(ui, text.pair_secret, RED, BODY_SIZE);
    line(ui, &fill(text.pair_valid, clock), WARN, SMALL_SIZE);
    line(ui, text.pair_renews, DIM, SMALL_SIZE);
    match reach {
        Reach::Publishing => working(ui, text.pair_publishing),
        Reach::Reachable => line(ui, text.pair_ready, GREEN, SMALL_SIZE),
        Reach::Lost => working(ui, text.pair_lost),
    }
    ui.add_space(6.0);
}

fn keeping_body(ui: &mut egui::Ui, text: &Text, rows: &[(&str, String, Color32)]) {
    ui.label(RichText::new(text.keep_head).color(BRIGHT).size(BIG_SIZE));
    ui.add_space(8.0);

    for (label, value, color) in rows {
        ui.horizontal(|ui| {
            let (cell, _) =
                ui.allocate_exact_size(Vec2::new(LABEL_WIDTH, BODY_SIZE), Sense::hover());
            ui.painter().text(
                cell.left_center(),
                egui::Align2::LEFT_CENTER,
                label,
                FontId::monospace(BODY_SIZE),
                DIM,
            );
            line(ui, value, *color, BODY_SIZE);
        });
    }

    ui.add_space(12.0);
    line(ui, text.close_note, WARN, SMALL_SIZE);
}

fn reset_body(ui: &mut egui::Ui, text: &Text) {
    line(ui, text.reset_head, RED, BODY_SIZE);
    ui.add_space(6.0);
    for what in [text.reset_what, text.reset_address, text.reset_phone] {
        line(ui, what, TEXT, BODY_SIZE);
    }
    line(ui, text.reset_final, WARN, SMALL_SIZE);
}

fn quit_body(ui: &mut egui::Ui, text: &Text) {
    line(ui, text.quit_head, RED, BODY_SIZE);
    ui.add_space(6.0);
    for what in [text.quit_what, text.quit_keep] {
        line(ui, what, TEXT, BODY_SIZE);
    }
}

fn route_body(ui: &mut egui::Ui, text: &Text, draft: &mut Draft, bridges: Bridges) {
    line(ui, text.route_head, TEXT, BODY_SIZE);
    line(ui, text.route_note, DIM, SMALL_SIZE);
    ui.add_space(8.0);

    let choices = [
        (Choice::Direct, text.route_direct, text.route_direct_note),
        (
            Choice::Snowflake,
            text.route_snowflake,
            text.route_snowflake_note,
        ),
        (Choice::Obfs4, text.route_obfs4, text.route_obfs4_note),
    ];
    for (choice, name, note) in choices {
        if choice_row(ui, name, note, offer_of(choice, draft.choice, bridges)) {
            draft.choice = choice;
        }
    }
    if bridges == Bridges::NoHelper {
        line(ui, text.route_no_helper, WARN, SMALL_SIZE);
    }
    if draft.choice != Choice::Obfs4 {
        return;
    }

    ui.add_space(8.0);
    line(ui, text.route_lines_head, TEXT, BODY_SIZE);
    egui::ScrollArea::vertical().show(ui, |ui| {
        ui.add(
            egui::TextEdit::multiline(&mut draft.lines)
                .font(FontId::monospace(SMALL_SIZE))
                .text_color(BRIGHT)
                .hint_text(RichText::new(text.route_lines_hint).color(DIM))
                .desired_rows(ENTRY_ROWS)
                .desired_width(f32::INFINITY),
        );
    });
}

fn offer_of(choice: Choice, chosen: Choice, bridges: Bridges) -> Offer {
    if choice == chosen {
        return Offer::Chosen;
    }
    if choice != Choice::Direct && bridges == Bridges::NoHelper {
        return Offer::Closed;
    }

    Offer::Open
}

/// One choice with its note; true when it was picked just now.
/// 選択肢 1 つと、その説明。今選ばれたら真。
fn choice_row(ui: &mut egui::Ui, name: &str, note: &str, offer: Offer) -> bool {
    let (mark, color) = match offer {
        Offer::Chosen => ('>', GREEN),
        Offer::Open => (' ', BRIGHT),
        Offer::Closed => (' ', DIM),
    };
    let label = RichText::new(format!("{mark} {name}"))
        .color(color)
        .size(BODY_SIZE);
    // The whole row answers a click, not only the letters.
    // 文字の上だけでなく、行のどこを押しても反応する。
    let row = Layout::top_down_justified(Align::LEFT);
    let button = egui::Button::new(label).frame(false);
    let picked = ui
        .with_layout(row, |ui| ui.add_enabled(offer != Offer::Closed, button))
        .inner
        .clicked();
    line(ui, &format!("  {note}"), DIM, SMALL_SIZE);
    ui.add_space(4.0);

    picked
}

fn refusal<'a>(text: &'a Text, error: &paths::Error) -> &'a str {
    match error {
        paths::Error::InUse => text.in_use,
        paths::Error::NoHome | paths::Error::Io(_) => text.storage_failed,
    }
}

/// What the user is told when a route is refused. つなぎ方を断ったときに、利用者に伝える文言。
fn route_refusal(text: &'static Text, error: route::Error) -> &'static str {
    match error {
        route::Error::Lines => text.invalid,
        route::Error::NoHelper => text.route_no_helper,
        route::Error::Storage => text.failed,
    }
}

/// The way to Tor in use, for the corner of the title bar; empty until
/// connected.
/// 題の帯の端に出す、使用中の Tor へのつなぎ方。接続するまでは空。
fn way_tag(text: &Text, status: &Status) -> String {
    match status.way {
        Some(Way::Detour) => format!("tor: {}", text.route_snowflake),
        Some(Way::Planned) => format!("tor: {}", route_name(text, status)),
        None => String::new(),
    }
}

fn way_name<'a>(text: &'a Text, status: &Status) -> &'a str {
    if status.way == Some(Way::Detour) {
        return text.route_detoured;
    }

    route_name(text, status)
}

fn route_name<'a>(text: &'a Text, status: &Status) -> &'a str {
    match &status.route {
        Some(Route::Snowflake) => text.route_snowflake,
        Some(Route::Obfs4(_)) => text.route_obfs4,
        Some(Route::Direct) | None => text.route_direct,
    }
}

/// A size as people read it: `512 B`, `12.3 KB`, `4.0 MB`.
/// 人が読む形の大きさ。
fn size_text(bytes: u64) -> String {
    const STEP: f64 = 1024.0;
    let kib = bytes as f64 / STEP;
    if kib < 1.0 {
        return format!("{bytes} B");
    }
    if kib < STEP {
        return format!("{kib:.1} KB");
    }

    format!("{:.1} MB", kib / STEP)
}

fn load_qr(ctx: &egui::Context, text: &str) -> Option<QrView> {
    let grid = qr::grid(text)?;
    let image = ColorImage::from_gray([grid.side, grid.side], &grid.grey);
    // Nearest: modules are scaled up as hard-edged squares.
    // 最近傍。升目を、輪郭のはっきりした正方形のまま拡大する。
    let texture = ctx.load_texture("pairing-qr", image, TextureOptions::NEAREST);

    Some(QrView {
        text: text.to_owned(),
        side: grid.side,
        texture,
    })
}

#[cfg(test)]
mod tests {
    use sc_mailbox_app::service::{Setup, Ways};

    use super::*;
    use crate::text::EN;

    /// The app on a data folder with no way to Tor stored: nothing connects.
    /// Tor へのつなぎ方が未保存のフォルダーで動かしたアプリ。何も接続しない。
    fn first_start(dir: &std::path::Path, opening: Opening) -> App {
        let service = Service::start(Setup {
            dir: dir.to_path_buf(),
            helper: None,
            ways: Ways::Stored,
        })
        .unwrap();

        App::new(&EN, Backend::Running(service), opening)
    }

    /// One frame of `app`; no window is opened.
    /// `app` の 1 回の描画。ウィンドウは開かない。
    fn frame_of(app: &mut App) -> egui::FullOutput {
        let ctx = egui::Context::default();
        theme(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, WINDOW_SIZE)),
            ..Default::default()
        };

        let mut output = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        // No painter is here to take the font texture.
        // フォントのテクスチャを受け取る描画先が、ここにはない。
        output.textures_delta.clear();

        output
    }

    /// The lines one frame of `app` paints. `app` が 1 回の描画で出す行。
    fn painted(app: &mut App) -> Vec<String> {
        let texts = frame_of(app)
            .shapes
            .into_iter()
            .filter_map(|clipped| match clipped.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            });
        texts.collect()
    }

    #[test]
    fn first_start_shows_the_choice_and_one_key() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = first_start(dir.path(), Opening::Shown);
        let status = app.status();

        let keys = app.keys(status.as_ref());
        let lines = painted(&mut app);

        let labels: Vec<_> = keys.iter().map(|key| key.label.as_str()).collect();
        assert_eq!(labels, [EN.key_connect]);
        assert!(matches!(keys[0].action, Action::ChooseRoute));
        let shown = |line: &str| lines.iter().any(|painted| painted.trim_start() == line);
        for line in [
            EN.title_route,
            APP_TAG,
            EN.route_first,
            EN.route_head,
            EN.route_direct_note,
            EN.route_snowflake_note,
            EN.route_obfs4_note,
            EN.key_connect,
        ] {
            assert!(shown(line), "{line}");
        }
        assert!(!shown(EN.connecting));
    }

    #[test]
    fn a_refused_first_choice_stores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = first_start(dir.path(), Opening::Shown);
        // This setup has no bridge program. この設定には、ブリッジ用プログラムがない。
        app.first.choice = Choice::Snowflake;

        app.choose_route();

        let notice = app.notice.as_ref().map(|notice| notice.text);
        let phase = app.status().map(|status| status.phase);
        assert_eq!(notice, Some(EN.route_no_helper));
        assert!(!dir.path().join(route::ROUTE_FILE).exists());
        assert!(phase == Some(Phase::Choosing));
    }

    /// Asks every viewport of one frame whether the window was minimized.
    /// 1 回の描画で、ウィンドウが最小化されたか。
    fn minimized(output: &egui::FullOutput) -> bool {
        let mut commands = output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands);

        commands.any(|command| matches!(command, egui::ViewportCommand::Minimized(true)))
    }

    #[test]
    fn a_start_at_login_keeps_the_first_choice_on_screen() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = first_start(dir.path(), Opening::Minimized);

        assert!(!minimized(&frame_of(&mut app)));

        // With a way stored the window goes out of the way; Snowflake without
        // the bridge program stops before anything connects.
        // つなぎ方が保存されていれば、最小化する。ブリッジ用プログラムのない Snowflake は、
        // 接続の前に止まる。
        let dir = tempfile::tempdir().unwrap();
        Route::Snowflake.save(dir.path()).unwrap();
        let mut app = first_start(dir.path(), Opening::Minimized);

        assert!(minimized(&frame_of(&mut app)));
    }
}
