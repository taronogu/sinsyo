//! The parts of the app's interface beyond text between two contacts:
//! other ways to register, pictures, groups, settings.
//! アプリの入口のうち、2 人の間の文字より先の部分。ほかの登録方法、画像、グループ、設定。

use std::sync::Mutex;

use qrcode::{Color, EcLevel, QrCode};
use sc_engine::{Enrol, GroupState, MediaType, Receipts, Verify};
use sc_proto::{MediaKind, QrJoiner, QrProgress};

use crate::{App, AppError};

const MSG_ID_LEN: usize = 16;
const ID_LEN: usize = 16;
// Prefixes of the texts a camera may read. カメラが読みうる文字列の接頭辞。
const PART_PREFIX: &str = "SC1Q";
const INVITE_PREFIX: &str = "sc1:";
const MAILBOX_PREFIX: &str = "SCMB1:";

/// How far a contact's keys were checked (spec 14.1). 確認の段階。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VerifyLevel {
    /// Face to face. 対面確認済。
    InPerson,
    /// From afar, with six digits. 遠隔・合言葉。
    Remote,
    /// Introduced; not compared. 紹介・未照合。
    Introduced,
}

impl From<Verify> for VerifyLevel {
    fn from(verify: Verify) -> Self {
        match verify {
            Verify::InPerson => Self::InPerson,
            Verify::Remote => Self::Remote,
            Verify::Introduced => Self::Introduced,
        }
    }
}

/// What a chat line holds. トークの 1 行の中身の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum LineKind {
    /// Text. 文字。
    Text,
    /// A picture; see [`App::picture`]. 画像。
    Image,
    /// A voice message; see [`App::media`]. 音声。
    Voice,
}

/// What kind of text a camera read. カメラが読んだ文字列の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ScannedKind {
    /// One code of a key exchange; give it to [`App::scan_add`]. 鍵交換の QR の 1 枚。
    ExchangePart,
    /// An invitation; ask for the six digits. 招待。6 桁を尋ねる。
    Invite,
    /// A mailbox to pair with. 組み合わせる預かり役。
    Mailbox,
    /// Nothing this app knows. このアプリのものではない。
    Unknown,
}

/// What the side that shows a QR code needs (spec 14.2 a). QR を見せる側に要るもの。
#[derive(Debug, Clone, uniffi::Record)]
pub struct QrShown {
    /// Texts of the codes to show in turn. 順に見せる QR の文字列。
    pub codes: Vec<String>,
    /// The BLE service to advertise, 16 bytes. 発信する BLE のサービス（16 バイト）。
    pub svc: Vec<u8>,
    /// The first message to send once the peer connects. 相手が接続したら最初に送るメッセージ。
    pub message: Vec<u8>,
}

/// Where the reading of a set of QR codes stands, and what to do when it is
/// whole.
/// QR の組の読み取りの進み具合と、そろったときにすること。
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct ScanRow {
    /// Codes read so far. 読めた枚数。
    pub have: u8,
    /// Codes in all; 0 before the first. 全体の枚数。1 枚目の前は 0。
    pub total: u8,
    /// True when every code was read and the exchange moved on.
    /// 全て読めて、交換が進んだら真。
    pub whole: bool,
    /// Codes to show in turn now; empty when there is nothing to show.
    /// 今から順に見せる QR。見せるものがなければ空。
    pub show: Vec<String>,
    /// Emoji indices to compare, once complete. 完了したら、照合する絵記号の番号。
    pub sas: Option<Vec<u8>>,
    /// The BLE service to connect to, when the exchange goes on over BLE.
    /// 続きを BLE で行うときの、接続するサービス。
    pub svc: Option<Vec<u8>>,
}

/// The dark and light squares of a QR code, row by row. QR の黒と白のマス。行ごと。
#[derive(Debug, Clone, uniffi::Record)]
pub struct QrSquares {
    /// Squares per side. 1 辺のマスの数。
    pub side: u32,
    /// `side * side` bytes: 1 is dark. `side * side` バイト。1 が黒。
    pub dark: Vec<u8>,
}

/// How far the start of Tor has come (see `sc_tor::Progress`). Tor の起動の進み具合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TorProgress {
    /// Arti's estimate, 0 to 100. Arti の見積もり（0〜100）。
    pub percent: u8,
    /// A relay or bridge has answered. 中継かブリッジが応答した。
    pub answered: bool,
    /// The planned way was given up for Snowflake. 予定のつなぎ方をやめ、Snowflake に切り替えた。
    pub detour: bool,
}

/// The progress of the start of Tor under way, or of the last one. It does
/// not wait, so a screen can ask while the core is busy connecting.
/// 進行中、または直前の Tor の起動の進み具合。待たないので、共通部品が接続している間でも
/// 画面から呼べる。
#[uniffi::export]
pub fn tor_progress() -> TorProgress {
    let progress = sc_tor::progress();

    TorProgress {
        percent: progress.percent,
        answered: progress.answered,
        detour: progress.detour,
    }
}

/// An invitation (spec 14.3). 招待。
#[derive(Debug, Clone, uniffi::Record)]
pub struct InviteRow {
    /// Names the invitation. 招待の番号。
    pub id: Vec<u8>,
    /// The text to hand over; also its QR code. 相手に渡す文字列。QR の中身も同じ。
    pub text: String,
    /// The six digits to pass on another way. 別の経路で伝える 6 桁。
    pub digits: String,
    /// Trusted time after which it is void. これを過ぎたら無効になる時刻。
    pub expires: u64,
}

/// Where an exchange over Tor stands. Tor の上の交換の進み具合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum EnrolPhase {
    /// None is running. 動いていない。
    #[default]
    Idle,
    /// Waiting for the other side. 相手を待っている。
    Waiting,
    /// Connected; exchanging. 接続した。交換を進めている。
    Connected,
    /// Done: compare the emoji, then `kx_confirm`. 完了。絵記号を照合し、`kx_confirm` を呼ぶ。
    Done,
    /// It failed. 失敗した。
    Failed,
}

/// The state of the exchange over Tor. Tor の上の交換の状態。
#[derive(Debug, Clone, Default, uniffi::Record)]
pub struct EnrolRow {
    /// Where it stands. 進み具合。
    pub phase: EnrolPhase,
    /// Emoji indices, once done. 完了したら、絵記号の番号。
    pub sas: Option<Vec<u8>>,
}

/// Kept by the app object; the event thread writes it. アプリの入口が持つ。イベントのスレッドが書く。
#[derive(Default)]
pub(crate) struct EnrolState(Mutex<EnrolRow>);

impl EnrolState {
    pub(crate) fn note(&self, enrol: Enrol) {
        let row = match enrol {
            Enrol::Waiting => phase_only(EnrolPhase::Waiting),
            Enrol::Connected => phase_only(EnrolPhase::Connected),
            Enrol::Failed => phase_only(EnrolPhase::Failed),
            Enrol::Sas(sas) => EnrolRow {
                phase: EnrolPhase::Done,
                sas: Some(sas.to_vec()),
            },
        };
        self.set(row);
    }

    pub(crate) fn clear(&self) {
        self.set(EnrolRow::default());
    }

    fn set(&self, row: EnrolRow) {
        *self.0.lock().unwrap_or_else(|poison| poison.into_inner()) = row;
    }

    fn get(&self) -> EnrolRow {
        self.0
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

fn phase_only(phase: EnrolPhase) -> EnrolRow {
    EnrolRow { phase, sas: None }
}

/// An introduction waiting for an answer (spec 14.4). 答えを待っている紹介。
#[derive(Debug, Clone, uniffi::Record)]
pub struct OfferRow {
    /// Names the introduction. 紹介の番号。
    pub id: Vec<u8>,
    /// The contact who introduces. 紹介する連絡先。
    pub from: i64,
    /// A word from the introducer. 紹介者のひとこと。
    pub note: String,
}

/// A group (spec 15). グループ。
#[derive(Debug, Clone, uniffi::Record)]
pub struct GroupRow {
    /// The id its chat is read and written under. トークの読み書きに使う番号。
    pub chat: i64,
    /// The group's name. グループの名前。
    pub name: String,
    /// True until the user agrees to take part. 利用者が参加を承諾するまで真。
    pub invited: bool,
    /// Members besides this device. この端末を除くメンバーの数。
    pub others: u8,
    /// Of those, the ones this device can send to. そのうち、送れる人数。
    pub reachable: u8,
    /// Unread messages. 未読の数。
    pub unread: u32,
    /// True when this device made the group. この端末が作ったグループなら真。
    pub mine: bool,
}

/// A member of a group. グループのメンバー。
#[derive(Debug, Clone, uniffi::Record)]
pub struct MemberRow {
    /// The member's number, 8 bytes. メンバーの番号（8 バイト）。
    pub id: Vec<u8>,
    /// The contact for this member, once found. このメンバーに当たる連絡先。
    pub contact: Option<i64>,
    /// True for this device. この端末なら真。
    pub me: bool,
}

/// Decoded pixels of a picture. 復号した画像の画素。
#[derive(Debug, Clone, uniffi::Record)]
pub struct PictureRow {
    /// Width in pixels. 幅。
    pub width: u32,
    /// Height in pixels. 高さ。
    pub height: u32,
    /// Four bytes a pixel: red, green, blue, opacity. 1 画素 4 バイト（赤、緑、青、不透明度）。
    pub rgba: Vec<u8>,
}

/// Whether senders are told that their messages arrived and were read.
/// 届いたこと、読んだことを、送り手に伝えるか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReceiptMode {
    /// Tell them. 伝える。
    Returned,
    /// Say nothing. 伝えない。
    Withheld,
}

/// Tells what kind of text a camera read, by its prefix. 読んだ文字列の種類を、接頭辞で見分ける。
#[uniffi::export]
pub fn scanned_kind(text: String) -> ScannedKind {
    let text = text.trim();
    if text.starts_with(PART_PREFIX) {
        return ScannedKind::ExchangePart;
    }
    if text.to_ascii_lowercase().starts_with(INVITE_PREFIX) {
        return ScannedKind::Invite;
    }
    if text.starts_with(MAILBOX_PREFIX) {
        return ScannedKind::Mailbox;
    }

    ScannedKind::Unknown
}

/// The squares of the QR code for `text`. Upper case keeps the code small.
/// `text` の QR のマス。大文字にすると、QR が小さく済む。
#[uniffi::export]
pub fn qr_squares(text: String) -> Result<QrSquares, AppError> {
    let code = QrCode::with_error_correction_level(text.to_ascii_uppercase(), EcLevel::M)
        .map_err(|_| AppError::Invalid)?;
    let dark = code
        .to_colors()
        .into_iter()
        .map(|color| u8::from(color == Color::Dark))
        .collect();

    Ok(QrSquares {
        side: code.width() as u32,
        dark,
    })
}

/// Longest text of one message, in bytes. メッセージ 1 通の文字の上限（バイト）。
#[uniffi::export]
pub fn text_max_bytes() -> u32 {
    sc_engine::TEXT_MAX_BYTES as u32
}

#[uniffi::export]
impl App {
    // ---- registration ----

    /// Starts as the side that shows a QR code instead of digits.
    /// 番号の代わりに QR を見せる側として始める。
    pub fn kx_show_qr(&self) -> Result<QrShown, AppError> {
        let shown = self.engine(|engine| engine.kx_show_qr())?;

        Ok(QrShown {
            codes: shown.codes,
            svc: shown.svc.to_vec(),
            message: shown.kx0,
        })
    }

    /// Starts the exchange by QR codes alone; returns the first codes.
    /// QR だけの交換を始める。最初の QR を返す。
    pub fn scan_show(&self) -> Result<Vec<String>, AppError> {
        self.scan_reset();

        self.engine(|engine| engine.scan_show())
    }

    /// Forgets the codes read so far. これまでに読んだ QR を忘れる。
    pub fn scan_reset(&self) {
        *self.joiner() = QrJoiner::new();
    }

    /// Takes the text of one code the camera read. When the set is whole
    /// the exchange moves on, and the row says what to do next.
    /// カメラが読んだ QR 1 枚の文字列を渡す。そろったら交換が進み、次にすることが返る。
    pub fn scan_add(&self, text: String) -> Result<ScanRow, AppError> {
        let progress = self.joiner().add(&text).map_err(|_| AppError::Invalid)?;
        let (kind, payload) = match progress {
            QrProgress::Partial { have, total } => {
                return Ok(ScanRow {
                    have,
                    total,
                    ..ScanRow::default()
                });
            }
            QrProgress::Whole(kind, payload) => (kind, payload),
        };
        self.scan_reset();
        let step = self.engine(|engine| engine.scan_read(kind, &payload))?;

        Ok(ScanRow {
            have: 0,
            total: 0,
            whole: true,
            show: step.show,
            sas: step.sas.map(|sas| sas.to_vec()),
            svc: step.svc.map(|svc| svc.to_vec()),
        })
    }

    /// Makes an invitation. 招待を作る。
    pub fn invite_create(&self) -> Result<InviteRow, AppError> {
        let info = self.engine(|engine| engine.invite_create())?;

        Ok(invite_row(info))
    }

    /// The invitations not used yet. まだ使っていない招待。
    pub fn invites(&self) -> Result<Vec<InviteRow>, AppError> {
        let list = self.engine(|engine| engine.invites())?;

        Ok(list.into_iter().map(invite_row).collect())
    }

    /// Drops an invitation. 招待を捨てる。
    pub fn invite_drop(&self, id: Vec<u8>) -> Result<(), AppError> {
        let id = fixed::<ID_LEN>(&id)?;

        self.engine(|engine| engine.invite_drop(&id))
    }

    /// Waits for the invited side; follow [`App::enrol`]. 招待した相手を待つ。
    pub fn invite_wait(&self, id: Vec<u8>) -> Result<(), AppError> {
        let id = fixed::<ID_LEN>(&id)?;
        self.enrol.set(phase_only(EnrolPhase::Waiting));

        self.engine(|engine| engine.invite_wait(&id))
    }

    /// Answers an invitation with its six digits; follow [`App::enrol`].
    /// 6 桁で招待に応じる。
    pub fn invite_open(&self, text: String, digits: String) -> Result<(), AppError> {
        self.enrol.set(phase_only(EnrolPhase::Waiting));

        self.engine(|engine| engine.invite_open(&text, &digits))
    }

    /// Where the exchange over Tor stands. Tor の上の交換の進み具合。
    pub fn enrol(&self) -> EnrolRow {
        self.enrol.get()
    }

    /// Renames a contact. 連絡先の名前を変える。
    pub fn rename_contact(&self, contact: i64, label: String) -> Result<(), AppError> {
        self.engine(|engine| engine.rename_contact(contact, &label))
    }

    /// The stored emoji were compared face to face and match.
    /// 保存した絵記号を対面で照合し、一致した。
    pub fn verify_contact(&self, contact: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.verify_contact(contact))
    }

    /// Offers two contacts to each other. 連絡先の 2 人を引き合わせる。
    pub fn introduce(&self, first: i64, second: i64, note: String) -> Result<(), AppError> {
        self.engine(|engine| engine.introduce(first, second, &note).map(|_| ()))
    }

    /// The introductions waiting for an answer. 答えを待っている紹介。
    pub fn intro_offers(&self) -> Result<Vec<OfferRow>, AppError> {
        let offers = self.engine(|engine| Ok(engine.intro_offers()))?;
        let row = |offer: sc_engine::OfferInfo| OfferRow {
            id: offer.id.to_vec(),
            from: offer.from,
            note: offer.note,
        };

        Ok(offers.into_iter().map(row).collect())
    }

    /// Agrees to an introduction and names the contact to come.
    /// 紹介を承諾し、これからできる連絡先に名前を付ける。
    pub fn intro_accept(&self, id: Vec<u8>, label: String) -> Result<(), AppError> {
        let id = fixed::<ID_LEN>(&id)?;

        self.engine(|engine| engine.intro_accept(&id, &label))
    }

    /// Declines an introduction; nobody is told. 紹介を断る。誰にも伝えない。
    pub fn intro_decline(&self, id: Vec<u8>) -> Result<(), AppError> {
        let id = fixed::<ID_LEN>(&id)?;

        self.engine(|engine| engine.intro_decline(&id))
    }

    // ---- pictures and voice ----

    /// Sends a picture given as RGBA pixels: it is redrawn without metadata
    /// and made to fit (spec 8.3).
    /// RGBA の画素で渡した画像を送る。メタデータなしで描き直し、上限に収める。
    pub fn send_picture(
        &self,
        contact: i64,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<(), AppError> {
        let jpeg = redraw(&rgba, width, height)?;

        self.engine(|engine| engine.send_image(contact, &jpeg).map(|_| ()))
    }

    /// The pixels of a picture in a chat. トークの画像の画素。
    pub fn picture(&self, chat: i64, msg_id: Vec<u8>) -> Result<PictureRow, AppError> {
        let id = fixed::<MSG_ID_LEN>(&msg_id)?;
        let jpeg = self.engine(|engine| engine.media(chat, &id))?;
        let picture = sc_image::open(&jpeg).map_err(|_| AppError::Invalid)?;

        Ok(PictureRow {
            width: picture.width,
            height: picture.height,
            rgba: picture.rgba,
        })
    }

    /// The stored data of a voice message. 保存した音声のデータ。
    pub fn media(&self, chat: i64, msg_id: Vec<u8>) -> Result<Vec<u8>, AppError> {
        let id = fixed::<MSG_ID_LEN>(&msg_id)?;

        self.engine(|engine| engine.media(chat, &id))
    }

    /// A voice message was played. 音声を再生した。
    pub fn mark_played(&self, chat: i64, msg_id: Vec<u8>) -> Result<(), AppError> {
        let id = fixed::<MSG_ID_LEN>(&msg_id)?;

        self.engine(|engine| engine.mark_played(chat, &id))
    }

    // ---- groups and sending to many ----

    /// Sends one text to several contacts, one message each (spec 16).
    /// 同じ文面を、複数の連絡先に 1 通ずつ送る。
    pub fn broadcast(&self, contacts: Vec<i64>, text: String) -> Result<(), AppError> {
        self.engine(|engine| engine.broadcast(&contacts, &text))
    }

    /// The groups. グループの一覧。
    pub fn groups(&self) -> Result<Vec<GroupRow>, AppError> {
        let groups = self.engine(|engine| engine.groups())?;
        let row = |info: sc_engine::GroupInfo| GroupRow {
            chat: info.chat,
            name: info.name,
            invited: info.state == GroupState::Invited,
            others: info.others,
            reachable: info.reachable,
            unread: info.unread as u32,
            mine: info.mine,
        };

        Ok(groups.into_iter().map(row).collect())
    }

    /// The members of a group, the creator first. グループのメンバー。先頭が作成者。
    pub fn group_members(&self, chat: i64) -> Result<Vec<MemberRow>, AppError> {
        let members = self.engine(|engine| engine.group_members(chat))?;
        let row = |member: sc_engine::MemberInfo| MemberRow {
            id: member.id.to_vec(),
            contact: member.contact,
            me: member.me,
        };

        Ok(members.into_iter().map(row).collect())
    }

    /// Makes a group of some contacts; returns its chat id. グループを作り、トークの番号を返す。
    pub fn group_create(&self, name: String, contacts: Vec<i64>) -> Result<i64, AppError> {
        self.engine(|engine| engine.group_create(&name, &contacts))
    }

    /// The creator adds a member. 作成者が、メンバーを足す。
    pub fn group_add(&self, chat: i64, contact: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.group_add(chat, contact))
    }

    /// The creator removes a member. 作成者が、メンバーを外す。
    pub fn group_remove(&self, chat: i64, contact: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.group_remove(chat, contact))
    }

    /// Agrees to take part in a group. グループへの参加を承諾する。
    pub fn group_accept(&self, chat: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.group_accept(chat))
    }

    /// Leaves or declines a group. グループを抜ける、または断る。
    pub fn group_leave(&self, chat: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.group_leave(chat))
    }

    /// Opens a group's chat and keeps links to its members while it stays
    /// open; close it with `close_chat`.
    /// グループのトークを開く。開いている間、メンバーとの接続を保つ。閉じるのは `close_chat`。
    pub fn open_group(&self, chat: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.open_group(chat))
    }

    /// Sends a text to a group. グループに文字を送る。
    pub fn group_send_text(&self, chat: i64, text: String) -> Result<(), AppError> {
        self.engine(|engine| engine.group_send_text(chat, &text).map(|_| ()))
    }

    /// Sends a picture, given as RGBA pixels, to a group. グループに画像を送る。
    pub fn group_send_picture(
        &self,
        chat: i64,
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    ) -> Result<(), AppError> {
        let jpeg = redraw(&rgba, width, height)?;
        let kind = MediaType::Image;

        self.engine(|engine| engine.group_send_media(chat, kind, &jpeg, 0).map(|_| ()))
    }

    /// The group chat is on screen. グループのトークを表示した。
    pub fn group_mark_read(&self, chat: i64) -> Result<(), AppError> {
        self.engine(|engine| engine.group_mark_read(chat))
    }

    // ---- settings ----

    /// Whether arrival and reading are reported to senders. 受領と既読を送り手に伝えるか。
    pub fn receipts(&self) -> Result<ReceiptMode, AppError> {
        self.engine(|engine| {
            Ok(match engine.with_core(|core| core.receipts()) {
                Receipts::Returned => ReceiptMode::Returned,
                Receipts::Withheld => ReceiptMode::Withheld,
            })
        })
    }

    /// Changes it. それを変える。
    pub fn set_receipts(&self, mode: ReceiptMode) -> Result<(), AppError> {
        let receipts = match mode {
            ReceiptMode::Returned => Receipts::Returned,
            ReceiptMode::Withheld => Receipts::Withheld,
        };

        self.engine(|engine| engine.with_core(|core| core.set_receipts(receipts)))
    }

    /// Changes the passcode; needs the current one. A wrong one counts as
    /// at the lock screen. `panic_pin` replaces the panic PIN with it; one
    /// that is refused changes nothing.
    /// パスコードを変える。現在のパスコードが要る。誤りは、施錠の画面と同じに数える。
    /// `panic_pin` は、同時にパニック削除 PIN を置き換える。断られる PIN では何も変えない。
    pub fn change_passcode(
        &self,
        current: String,
        new: String,
        panic_pin: Option<String>,
    ) -> Result<(), AppError> {
        let platform = self.platform();
        let clock = crate::local::device_clock();
        let changed = self.engine(|engine| {
            let changed = engine.with_core(|core| {
                core.store_mut().change_passcode(
                    &platform,
                    current.as_bytes(),
                    new.as_bytes(),
                    panic_pin.as_deref().map(str::as_bytes),
                    clock,
                )
            });

            Ok(changed?)
        });

        self.erased_while_open(changed)
    }
}

impl App {
    fn joiner(&self) -> std::sync::MutexGuard<'_, QrJoiner> {
        self.joiner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

fn invite_row(info: sc_engine::InviteInfo) -> InviteRow {
    InviteRow {
        id: info.id.to_vec(),
        text: info.text,
        digits: info.digits,
        expires: info.expires,
    }
}

fn fixed<const N: usize>(bytes: &[u8]) -> Result<[u8; N], AppError> {
    bytes.try_into().map_err(|_| AppError::Invalid)
}

fn redraw(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, AppError> {
    sc_image::redraw(rgba, width, height, MediaKind::Image.data_max())
        .map_err(|_| AppError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanned_texts_are_told_apart() {
        let kind = |text: &str| scanned_kind(text.to_owned());

        assert_eq!(kind("SC1QAEBAGBA"), ScannedKind::ExchangePart);
        assert_eq!(kind(" sc1:abcd"), ScannedKind::Invite);
        assert_eq!(kind("SC1:ABCD"), ScannedKind::Invite);
        assert_eq!(kind("SCMB1:00FF"), ScannedKind::Mailbox);
        assert_eq!(kind("https://example.com"), ScannedKind::Unknown);
    }

    #[test]
    fn a_qr_code_is_a_square_of_dark_and_light() {
        let squares = qr_squares("sc1:abcdefgh".to_owned()).unwrap();

        assert_eq!(squares.dark.len(), (squares.side * squares.side) as usize);
        assert!(squares.dark.iter().all(|square| *square <= 1));
        // The corner of a finder pattern. 位置検出パターンの角。
        assert_eq!(squares.dark[0], 1);
    }

    #[test]
    fn a_part_of_an_exchange_fits_a_phone_screen() {
        let codes = sc_proto::qr_split(sc_proto::QrKind::Scan1, &[7; 1265]);
        let largest = codes
            .iter()
            .map(|code| qr_squares(code.clone()).unwrap().side);

        // 77 squares is version 15: about 0.8 mm a square on a 6 cm screen.
        // 77 マスは 15 型。幅 6 cm の画面で、1 マス約 0.8 mm。
        assert!(largest.max().unwrap() <= 77);
    }
}
