//! Kana helpers: one-byte codes for readings, and hiragana to katakana.
//! かなの補助。読みを 1 文字 1 バイトで表す符号と、ひらがな→カタカナ。

const HIRAGANA_FIRST: u32 = 0x3041; // ぁ
const HIRAGANA_LAST: u32 = 0x3096; // ゖ
const KATAKANA_OFFSET: u32 = 0x60;
const ITERATION_FIRST: u32 = 0x309d; // ゝ
const ITERATION_LAST: u32 = 0x309e; // ゞ
const LONG_MARK: char = 'ー';
const LONG_MARK_CODE: u8 = (HIRAGANA_LAST - HIRAGANA_FIRST + 2) as u8;

/// Code of a character that cannot appear in a reading. 読みに現れない文字の符号。
pub(crate) const RAW: u8 = 0;

/// Reading code: ぁ..ゖ are 1..86, ー is 87, anything else is [`RAW`].
/// 読みの符号。ぁ〜ゖ は 1〜86、ー は 87、それ以外は RAW。
pub(crate) fn code(ch: char) -> u8 {
    let point = u32::from(ch);

    if (HIRAGANA_FIRST..=HIRAGANA_LAST).contains(&point) {
        return (point - HIRAGANA_FIRST + 1) as u8;
    }
    if ch == LONG_MARK {
        return LONG_MARK_CODE;
    }
    RAW
}

/// Inverse of [`code`] for kana codes. かなの符号を文字に戻す。
pub(crate) fn kana(code: u8) -> char {
    if code == LONG_MARK_CODE {
        return LONG_MARK;
    }
    char::from_u32(HIRAGANA_FIRST + u32::from(code) - 1).unwrap_or(LONG_MARK)
}

fn katakana_char(ch: char) -> char {
    let point = u32::from(ch);
    let is_hiragana = (HIRAGANA_FIRST..=HIRAGANA_LAST).contains(&point)
        || (ITERATION_FIRST..=ITERATION_LAST).contains(&point);

    if !is_hiragana {
        return ch;
    }
    char::from_u32(point + KATAKANA_OFFSET).unwrap_or(ch)
}

fn hiragana_char(ch: char) -> char {
    let moved = u32::from(ch).wrapping_sub(KATAKANA_OFFSET);

    match char::from_u32(moved) {
        Some(lower) if katakana_char(lower) == ch && lower != ch => lower,
        _ => ch,
    }
}

/// Hiragana to katakana; other characters stay. ひらがなをカタカナにする。他はそのまま。
pub fn to_katakana(text: &str) -> String {
    text.chars().map(katakana_char).collect()
}

/// Katakana to hiragana; other characters stay. カタカナをひらがなにする。他はそのまま。
pub fn to_hiragana(text: &str) -> String {
    text.chars().map(hiragana_char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for ch in "ぁあんゔゖー".chars() {
            assert_ne!(code(ch), RAW);
            assert_eq!(kana(code(ch)), ch);
        }
        for ch in "アa1、漢ゝ".chars() {
            assert_eq!(code(ch), RAW);
        }
    }

    #[test]
    fn katakana_and_back() {
        assert_eq!(to_katakana("こーひーをのむ1"), "コーヒーヲノム1");
        assert_eq!(to_katakana("ゔぁいおりん"), "ヴァイオリン");
        assert_eq!(to_hiragana("コーヒー・ヴ漢a"), "こーひー・ゔ漢a");
    }
}
