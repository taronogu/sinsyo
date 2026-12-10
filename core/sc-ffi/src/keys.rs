//! The in-app keyboard's engine (spec 7.7): text never passes through the
//! OS keyboard. The apps draw the keys; what a key does is decided here, so
//! both apps convert alike.
//! アプリ内キーボードのエンジン（仕様 7.7）。文字は OS のキーボードを通らない。キーを描くのは
//! アプリで、キーの働きはここで決める。両方のアプリで、変換の動きがそろう。

use std::sync::{Arc, Mutex, MutexGuard};

use sc_ime::{Composer, Engine, Erase, FlickAction, Resize, View};

use crate::{App, AppError};

/// What the text field does after a key. 打鍵の後に、入力欄がすること。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ImeErase {
    /// Nothing is removed. 何も消さない。
    Nothing,
    /// The character before the cursor goes. カーソルの前の 1 文字を消す。
    OneBefore,
}

/// The keyboard's answer to one key. 1 打鍵に対する、キーボードの答え。
#[derive(Debug, Clone, uniffi::Record)]
pub struct ImeView {
    /// Text that became final: append it to the field. 確定した文字。入力欄に足す。
    pub commit: String,
    /// Whether the field removes a character. 入力欄が 1 文字消すか。
    pub erase: ImeErase,
    /// What is being composed, shown after the field's text. 変換中の文字。
    pub composing: String,
    /// Written forms to choose from, best first. 選べる表記。良い順。
    pub candidates: Vec<String>,
    /// The candidate the convert key has moved to. 変換キーで選択中の候補。
    pub selected: Option<u32>,
}

impl From<View> for ImeView {
    fn from(view: View) -> Self {
        Self {
            commit: view.commit,
            erase: match view.erase {
                Erase::Nothing => ImeErase::Nothing,
                Erase::OneBefore => ImeErase::OneBefore,
            },
            composing: view.composing,
            candidates: view.candidates,
            selected: view.selected,
        }
    }
}

/// Which way the first segment's end moves. 先頭の文節の末尾を動かす向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SegmentChange {
    /// One character shorter. 1 文字短く。
    Shrink,
    /// One character longer. 1 文字長く。
    Grow,
}

/// One key of the 12-key kana layout. Directions without a character are
/// empty.
/// 12 キーのかな配列のキー 1 つ。文字のない向きは空。
#[derive(Debug, Clone, uniffi::Record)]
pub struct FlickKeyRow {
    /// True for the ゛゜小 key, which changes the last kana. 最後のかなを変える「゛゜小」キーなら真。
    pub modifies: bool,
    /// Tap. タップ。
    pub tap: String,
    /// Flick left. 左フリック。
    pub left: String,
    /// Flick up. 上フリック。
    pub up: String,
    /// Flick right. 右フリック。
    pub right: String,
    /// Flick down. 下フリック。
    pub down: String,
}

/// The 12 kana keys, row by row from the top left, three to a row.
/// 12 個のかなのキー。左上から行ごと、1 行に 3 つ。
#[uniffi::export]
pub fn flick_keys() -> Vec<FlickKeyRow> {
    let row = |key: sc_ime::FlickKey| FlickKeyRow {
        modifies: key.action == FlickAction::Modify,
        tap: key.tap,
        left: key.left,
        up: key.up,
        right: key.right,
        down: key.down,
    };

    sc_ime::flick_keys().into_iter().map(row).collect()
}

/// The dictionary, loaded once and shared by every text field.
/// 辞書。1 回読み込み、全ての入力欄で共有する。
#[derive(uniffi::Object)]
pub struct ImeDict(Arc<Engine>);

#[uniffi::export]
impl ImeDict {
    /// Loads the dictionary file shipped with the app. アプリに同梱した辞書ファイルを読み込む。
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, AppError> {
        let engine = Engine::open(&path).map_err(|_| AppError::Device)?;

        Ok(Arc::new(Self(Arc::new(engine))))
    }

    /// Loads the dictionary from memory, for platforms that hand out
    /// shipped files as bytes.
    /// メモリ上の辞書を読み込む。同梱ファイルをバイト列で渡す環境のためのもの。
    #[uniffi::constructor]
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Arc<Self>, AppError> {
        let engine = Engine::from_bytes(bytes).map_err(|_| AppError::Device)?;

        Ok(Arc::new(Self(Arc::new(engine))))
    }
}

/// The composing state of one text field. It learns nothing and keeps
/// nothing after a commit or a clear.
/// 入力欄 1 つの、変換中の状態。学習せず、確定や消去の後には何も残さない。
#[derive(uniffi::Object)]
pub struct Ime(Mutex<Composer>);

#[uniffi::export]
impl Ime {
    /// A fresh state over the shared dictionary. 共有の辞書を使う、新しい状態。
    #[uniffi::constructor]
    pub fn new(dict: Arc<ImeDict>) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Composer::new(dict.0.clone()))))
    }

    /// A letter typed on the romaji keyboard. ローマ字のキーボードで打った 1 文字。
    pub fn type_romaji(&self, letter: String) -> ImeView {
        let mut composer = self.composer();
        let mut view = View::default();
        for typed in letter.chars() {
            view = composer.type_romaji(typed);
        }

        view.into()
    }

    /// Kana from the flick keyboard. フリックのキーボードからのかな。
    pub fn type_kana(&self, kana: String) -> ImeView {
        self.composer().type_kana(&kana).into()
    }

    /// The ゛゜小 key. 「゛゜小」キー。
    pub fn cycle_last(&self) -> ImeView {
        self.composer().cycle_last().into()
    }

    /// Text that is not converted: Latin letters, digits, signs.
    /// 変換しない文字。英字、数字、記号。
    pub fn type_plain(&self, text: String) -> ImeView {
        self.composer().type_plain(&text).into()
    }

    /// The delete key. 削除キー。
    pub fn backspace(&self) -> ImeView {
        self.composer().backspace().into()
    }

    /// The convert key: moves to the next candidate. 変換キー。次の候補へ移る。
    pub fn advance(&self) -> ImeView {
        self.composer().advance().into()
    }

    /// The user tapped a candidate. 利用者が候補を押した。
    pub fn pick(&self, index: u32) -> ImeView {
        self.composer().pick(index).into()
    }

    /// The commit key. 確定キー。
    pub fn commit(&self) -> ImeView {
        self.composer().commit().into()
    }

    /// Makes the first segment longer or shorter. 先頭の文節を長く、または短くする。
    pub fn resize(&self, change: SegmentChange) -> ImeView {
        let change = match change {
            SegmentChange::Shrink => Resize::Shrink,
            SegmentChange::Grow => Resize::Grow,
        };

        self.composer().resize(change).into()
    }

    /// Drops what is being composed. 変換中のものを捨てる。
    pub fn clear(&self) {
        self.composer().clear();
    }
}

impl Ime {
    fn composer(&self) -> MutexGuard<'_, Composer> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}

const KANA_KEYS_SETTING: &str = "kana_keys";

/// How kana is typed. かなの入力方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum KanaKeys {
    /// Latin letters that become kana. ローマ字入力。
    Romaji,
    /// Twelve kana keys with flicks. 12 キーのフリック入力。
    Flick,
}

#[uniffi::export]
impl App {
    /// How the user types kana. 利用者のかなの入力方式。
    pub fn kana_keys(&self) -> Result<KanaKeys, AppError> {
        let stored = self.engine(|engine| {
            let read = engine.with_core(|core| core.store_mut().setting(KANA_KEYS_SETTING));

            Ok(read?)
        })?;

        Ok(match stored.as_deref().map(Vec::as_slice) {
            Some([1]) => KanaKeys::Flick,
            _ => KanaKeys::Romaji,
        })
    }

    /// Changes how the user types kana. かなの入力方式を変える。
    pub fn set_kana_keys(&self, keys: KanaKeys) -> Result<(), AppError> {
        let stored = [u8::from(keys == KanaKeys::Flick)];

        self.engine(|engine| {
            let written = engine.with_core(|core| {
                let batch = core.store_mut().batch()?;
                batch.put_setting(KANA_KEYS_SETTING, &stored)?;
                batch.commit()
            });

            Ok(written?)
        })
    }
}
