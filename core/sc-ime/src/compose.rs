//! What the keyboard holds while a word is being typed: the reading not yet
//! converted, and the candidates for it. Both apps drive the same state
//! machine, so they convert alike.
//! 語を入力している間にキーボードが持つもの。まだ変換していない読みと、その候補。両方の
//! アプリが同じ状態機械を使うので、変換の動きがそろう。
//!
//! ```text
//!  keys ─▶ reading (kana) + pending (romaji) ─▶ candidates
//!                │ pick / commit                    │
//!                ▼                                  ▼
//!          text for the field ◀──── the chosen written form
//! ```
//!
//! Nothing typed is kept after it is committed or cleared.
//! 入力した内容は、確定または消去の後には残らない。

use std::sync::Arc;

use crate::engine::{Engine, Resize};
use crate::flick::kana_cycle_last;
use crate::kana::to_katakana;
use crate::romaji::{romaji_feed, romaji_flush};

/// What the text field does after a key. 打鍵の後に、入力欄がすること。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Erase {
    /// Nothing is removed. 何も消さない。
    #[default]
    Nothing,
    /// The character before the cursor goes: nothing was being composed.
    /// カーソルの前の 1 文字を消す。変換中のものがなかった。
    OneBefore,
}

/// The keyboard's answer to one key. 1 打鍵に対する、キーボードの答え。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Text that became final: append it to the field. 確定した文字。入力欄に足す。
    pub commit: String,
    /// Whether the field removes a character. 入力欄が 1 文字消すか。
    pub erase: Erase,
    /// What is being composed, shown after the field's text. 変換中の文字。入力欄の文字の後ろに出す。
    pub composing: String,
    /// Written forms to choose from, best first. 選べる表記。良い順。
    pub candidates: Vec<String>,
    /// The candidate the convert key has moved to. 変換キーで選択中の候補。
    pub selected: Option<u32>,
}

/// One written form and how much of the reading it stands for.
/// 表記 1 つと、それが読みの何文字ぶんに当たるか。
#[derive(Clone)]
struct Choice {
    text: String,
    covers: usize,
}

/// The composing state of one text field. 入力欄 1 つの、変換中の状態。
pub struct Composer {
    engine: Arc<Engine>,
    /// Kana not converted yet. まだ変換していないかな。
    reading: String,
    /// Romaji letters that do not make a kana yet. まだかなにならないローマ字。
    pending: String,
    /// Length of the first segment, when the user changed it.
    /// 利用者が変えた、先頭の文節の長さ。
    first_len: Option<u32>,
    choices: Vec<Choice>,
    selected: Option<usize>,
}

impl Composer {
    /// A composer over a loaded dictionary. 読み込んだ辞書を使う変換器。
    pub fn new(engine: Arc<Engine>) -> Self {
        Self {
            engine,
            reading: String::new(),
            pending: String::new(),
            first_len: None,
            choices: Vec::new(),
            selected: None,
        }
    }

    /// A letter typed on the romaji keyboard. ローマ字のキーボードで打った 1 文字。
    pub fn type_romaji(&mut self, letter: char) -> View {
        let step = romaji_feed(&self.pending, letter);
        self.reading.push_str(&step.kana);
        self.pending = step.pending;

        self.changed()
    }

    /// Kana from the flick keyboard. フリックのキーボードからのかな。
    pub fn type_kana(&mut self, kana: &str) -> View {
        self.reading.push_str(kana);

        self.changed()
    }

    /// The ゛゜小 key: changes the last kana. 「゛゜小」キー。最後のかなを変える。
    pub fn cycle_last(&mut self) -> View {
        self.reading = kana_cycle_last(&self.reading);

        self.changed()
    }

    /// Text that is not converted (Latin letters, digits, signs): what is
    /// being composed is committed as it stands, then the text.
    /// 変換しない文字（英字、数字、記号）。変換中のものをそのまま確定し、続けてその文字を足す。
    pub fn type_plain(&mut self, text: &str) -> View {
        let mut commit = self.take_all();
        commit.push_str(text);

        View {
            commit,
            ..View::default()
        }
    }

    /// The delete key. 削除キー。
    pub fn backspace(&mut self) -> View {
        if self.pending.pop().is_some() {
            return self.changed();
        }
        if self.reading.pop().is_some() {
            return self.changed();
        }

        View {
            erase: Erase::OneBefore,
            ..View::default()
        }
    }

    /// The convert key: moves to the next candidate. 変換キー。次の候補へ移る。
    pub fn advance(&mut self) -> View {
        self.settle_pending();
        if self.choices.is_empty() {
            return self.view(String::new());
        }
        let next = self.selected.map_or(0, |selected| selected + 1);
        self.selected = Some(next % self.choices.len());

        self.view(String::new())
    }

    /// The user tapped candidate `index`. 利用者が、候補 `index` を押した。
    pub fn pick(&mut self, index: u32) -> View {
        self.settle_pending();
        let Some(choice) = self.choices.get(index as usize).cloned() else {
            return self.view(String::new());
        };
        self.reading = self.reading.chars().skip(choice.covers).collect();
        self.first_len = None;
        self.refresh();

        self.view(choice.text)
    }

    /// The commit key: the candidate the convert key moved to, or the
    /// reading as typed.
    /// 確定キー。変換キーで選択中の候補、選択がなければ入力したままの読みを確定する。
    pub fn commit(&mut self) -> View {
        if let Some(selected) = self.selected {
            return self.pick(selected as u32);
        }
        let commit = self.take_all();

        View {
            commit,
            ..View::default()
        }
    }

    /// Makes the first segment one character longer or shorter.
    /// 先頭の文節を、1 文字長く、または短くする。
    pub fn resize(&mut self, change: Resize) -> View {
        self.settle_pending();
        let total = self.reading.chars().count() as u32;
        if total == 0 {
            return self.view(String::new());
        }
        let current = self.first_len.unwrap_or_else(|| self.first_segment_len());
        let wanted = match change {
            Resize::Shrink => current.saturating_sub(1).max(1),
            Resize::Grow => (current + 1).min(total),
        };
        self.first_len = Some(wanted);
        self.refresh();

        self.view(String::new())
    }

    /// Drops what is being composed. 変換中のものを捨てる。
    pub fn clear(&mut self) {
        self.reading.clear();
        self.pending.clear();
        self.first_len = None;
        self.choices.clear();
        self.selected = None;
    }

    fn changed(&mut self) -> View {
        self.first_len = None;
        self.refresh();

        self.view(String::new())
    }

    /// Letters that wait for more input become final when the user converts.
    /// 続きを待っていた文字は、変換のときに確定する。
    fn settle_pending(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let flushed = romaji_flush(&self.pending);
        self.reading.push_str(&flushed);
        self.pending.clear();
        self.refresh();
    }

    /// Everything being composed, as typed; nothing stays behind.
    /// 変換中のもの全てを、入力したままの形で取り出す。後には何も残さない。
    fn take_all(&mut self) -> String {
        let mut text = std::mem::take(&mut self.reading);
        text.push_str(&romaji_flush(&self.pending));
        self.clear();

        text
    }

    fn first_segment_len(&self) -> u32 {
        let segments = self.engine.convert(&self.reading, &[]);

        segments
            .first()
            .map_or(0, |first| first.reading.chars().count() as u32)
    }

    /// Works out the candidates: the whole reading converted, then the forms
    /// of its first segment, then the reading in kana.
    /// 候補を作る。読み全体の変換、先頭の文節の表記、読みのかな、の順。
    fn refresh(&mut self) {
        self.selected = None;
        self.choices.clear();
        let total = self.reading.chars().count();
        if total == 0 {
            return;
        }

        let fixed: Vec<u32> = self.first_len.into_iter().collect();
        let segments = self.engine.convert(&self.reading, &fixed);
        let whole: String = segments
            .iter()
            .filter_map(|segment| segment.candidates.first().cloned())
            .collect();
        self.offer(whole, total);
        if let Some(first) = segments.first().filter(|_| segments.len() > 1) {
            let covers = first.reading.chars().count();
            for form in first.candidates.clone() {
                self.offer(form, covers);
            }
        }
        if let Some(only) = segments.first().filter(|_| segments.len() == 1) {
            for form in only.candidates.clone() {
                self.offer(form, total);
            }
        }
        self.offer(self.reading.clone(), total);
        self.offer(to_katakana(&self.reading), total);
    }

    fn offer(&mut self, text: String, covers: usize) {
        let known = self.choices.iter().any(|choice| choice.text == text);
        if text.is_empty() || known {
            return;
        }
        self.choices.push(Choice { text, covers });
    }

    fn view(&self, commit: String) -> View {
        View {
            commit,
            erase: Erase::Nothing,
            composing: format!("{}{}", self.reading, self.pending),
            candidates: self
                .choices
                .iter()
                .map(|choice| choice.text.clone())
                .collect(),
            selected: self.selected.map(|selected| selected as u32),
        }
    }
}
