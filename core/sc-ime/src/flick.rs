//! The 12-key kana layout and the ゛゜小 key, as data both platforms share.
//! 12 キーのかな配列と「゛゜小」キー。両プラットフォームで共有するデータ。
//!
//! ```text
//!  あ か さ        う
//!  た な は      い あ え    tap = centre, flick = left / up / right / down
//!  ま や ら        お
//!  ゛ わ 、
//! ```

use crate::kana;

/// Columns of the key grid; keys are listed row by row. 列数。キーは行ごとに並ぶ。
pub const FLICK_COLUMNS: u32 = 3;

/// What a key does. キーの働き。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlickAction {
    /// Inserts the character for the tap or flick. タップかフリックの文字を入力する。
    Insert,
    /// Changes the character before the cursor ([`kana_cycle_last`]).
    /// カーソルの前の文字を変える。
    Modify,
}

/// One key. Directions without a character are empty strings.
/// キー 1 つ。文字のない向きは空文字列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlickKey {
    /// What the key does. キーの働き。
    pub action: FlickAction,
    /// Tap: the character, or the label of the modify key. タップの文字。変更キーでは表示名。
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

/// Tap, left, up, right, down for each character key. 文字キーごとの、タップ・左・上・右・下。
const INSERT_KEYS: [[&str; 5]; 11] = [
    ["あ", "い", "う", "え", "お"],
    ["か", "き", "く", "け", "こ"],
    ["さ", "し", "す", "せ", "そ"],
    ["た", "ち", "つ", "て", "と"],
    ["な", "に", "ぬ", "ね", "の"],
    ["は", "ひ", "ふ", "へ", "ほ"],
    ["ま", "み", "む", "め", "も"],
    ["や", "「", "ゆ", "」", "よ"],
    ["ら", "り", "る", "れ", "ろ"],
    ["わ", "を", "ん", "ー", "〜"],
    ["、", "。", "？", "！", "…"],
];
/// Grid position of the modify key: bottom left. 変更キーの位置。左下。
const MODIFY_INDEX: usize = 9;
const MODIFY_LABEL: &str = "゛゜小";

/// Forms a kana moves through on the modify key, in order.
/// 変更キーで移り変わるかなの形。順に並べたもの。
const CYCLES: &[&str] = &[
    "あぁ",
    "いぃ",
    "うぅゔ",
    "えぇ",
    "おぉ",
    "かが",
    "きぎ",
    "くぐ",
    "けげ",
    "こご",
    "さざ",
    "しじ",
    "すず",
    "せぜ",
    "そぞ",
    "ただ",
    "ちぢ",
    "つっづ",
    "てで",
    "とど",
    "はばぱ",
    "ひびぴ",
    "ふぶぷ",
    "へべぺ",
    "ほぼぽ",
    "やゃ",
    "ゆゅ",
    "よょ",
    "わゎ",
];

/// The 12 keys, row by row from the top left. 12 個のキー。左上から行ごと。
pub fn flick_keys() -> Vec<FlickKey> {
    let mut keys: Vec<FlickKey> = INSERT_KEYS
        .iter()
        .map(|[tap, left, up, right, down]| FlickKey {
            action: FlickAction::Insert,
            tap: tap.to_string(),
            left: left.to_string(),
            up: up.to_string(),
            right: right.to_string(),
            down: down.to_string(),
        })
        .collect();

    let modify = FlickKey {
        action: FlickAction::Modify,
        tap: MODIFY_LABEL.to_string(),
        left: String::new(),
        up: String::new(),
        right: String::new(),
        down: String::new(),
    };
    keys.insert(MODIFY_INDEX, modify);
    keys
}

/// Next form of a kana on the ゛゜小 key: か→が→か, は→ば→ぱ→は, つ→っ→づ→つ,
/// や→ゃ→や. Katakana follows the same order. `None` when the character has
/// no other form.
/// 「゛゜小」キーでの次の形。カタカナも同じ順。他の形がない文字は None。
pub fn kana_cycle(ch: char) -> Option<char> {
    let hiragana = kana::to_hiragana(ch.encode_utf8(&mut [0; 4]));
    let base = hiragana.chars().next()?;
    let is_katakana = base != ch;

    let cycle = CYCLES.iter().find(|cycle| cycle.contains(base))?;
    let after = cycle.chars().skip_while(|&form| form != base).nth(1);
    let next = after.or(cycle.chars().next())?;

    if is_katakana {
        return kana::to_katakana(next.encode_utf8(&mut [0; 4]))
            .chars()
            .next();
    }
    Some(next)
}

/// Applies [`kana_cycle`] to the last character of `text`; returns `text`
/// unchanged when that character has no other form.
/// text の最後の文字に kana_cycle を適用する。他の形がなければそのまま返す。
pub fn kana_cycle_last(text: &str) -> String {
    let mut chars = text.chars();
    let Some(next) = chars.next_back().and_then(kana_cycle) else {
        return text.to_string();
    };

    let mut changed = chars.as_str().to_string();
    changed.push(next);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cycle(start: char, times: usize) -> String {
        let mut forms = String::new();
        let mut ch = start;
        for _ in 0..times {
            ch = kana_cycle(ch).unwrap();
            forms.push(ch);
        }
        forms
    }

    #[test]
    fn layout() {
        let keys = flick_keys();
        let taps: String = keys.iter().map(|key| key.tap.as_str()).collect();

        assert_eq!(keys.len(), 12);
        assert_eq!(taps, "あかさたなはまやら゛゜小わ、");
        assert_eq!(keys[MODIFY_INDEX].action, FlickAction::Modify);
        assert_eq!(
            keys.iter()
                .filter(|k| k.action == FlickAction::Insert)
                .count(),
            11
        );

        let ka = &keys[1];
        assert_eq!(
            [&ka.tap, &ka.left, &ka.up, &ka.right, &ka.down],
            ["か", "き", "く", "け", "こ"]
        );
        let wa = &keys[10];
        assert_eq!([&wa.left, &wa.up, &wa.right], ["を", "ん", "ー"]);
    }

    #[test]
    fn flicks_cover_the_basic_kana() {
        let mut all = String::new();
        for key in flick_keys().iter().take(MODIFY_INDEX + 2) {
            for text in [&key.tap, &key.left, &key.up, &key.right, &key.down] {
                all.push_str(text);
            }
        }
        for ch in "あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわをんー".chars() {
            assert!(all.contains(ch), "{ch}");
        }
    }

    #[test]
    fn toggles() {
        assert_eq!(cycle('か', 2), "がか");
        assert_eq!(cycle('は', 3), "ばぱは");
        assert_eq!(cycle('つ', 3), "っづつ");
        assert_eq!(cycle('や', 2), "ゃや");
        assert_eq!(cycle('あ', 2), "ぁあ");
        assert_eq!(cycle('う', 3), "ぅゔう");
        assert_eq!(cycle('わ', 2), "ゎわ");
        assert_eq!(cycle('ぴ', 1), "ひ");
        assert_eq!(cycle('ハ', 3), "バパハ");
        assert_eq!(cycle('ツ', 3), "ッヅツ");
    }

    #[test]
    fn chars_without_other_forms() {
        for ch in "なまらんをー、a1漢".chars() {
            assert_eq!(kana_cycle(ch), None, "{ch}");
        }
    }

    #[test]
    fn all_marked_kana_reachable() {
        for ch in "がぎぐげござじずぜぞだぢづでどばびぶべぼぱぴぷぺぽぁぃぅぇぉゃゅょっゎゔ".chars()
        {
            let reachable = CYCLES.iter().any(|cycle| cycle.contains(ch));
            assert!(reachable, "{ch}");
        }
    }

    #[test]
    fn cycle_last() {
        assert_eq!(kana_cycle_last("かき"), "かぎ");
        assert_eq!(kana_cycle_last("きつ"), "きっ");
        assert_eq!(kana_cycle_last("あな"), "あな");
        assert_eq!(kana_cycle_last(""), "");
    }
}
