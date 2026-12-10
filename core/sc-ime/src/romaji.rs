//! Romaji to hiragana, one key at a time (QWERTY mode). The caller keeps the
//! pending letters; nothing is stored here.
//! ローマ字をひらがなにする。1 打鍵ずつ処理する。未確定の文字は呼び出し側が持ち、
//! ここには何も保存しない。

const VOWELS: &str = "aiueo";

/// Consonant prefix, then the kana for a, i, u, e, o ("" where none).
/// 子音の並びと、a i u e o それぞれのかな（無い所は ""）。
const ROWS: &[(&str, [&str; 5])] = &[
    ("", ["あ", "い", "う", "え", "お"]),
    ("k", ["か", "き", "く", "け", "こ"]),
    ("ky", ["きゃ", "きぃ", "きゅ", "きぇ", "きょ"]),
    ("kw", ["くぁ", "くぃ", "くぅ", "くぇ", "くぉ"]),
    ("g", ["が", "ぎ", "ぐ", "げ", "ご"]),
    ("gy", ["ぎゃ", "ぎぃ", "ぎゅ", "ぎぇ", "ぎょ"]),
    ("gw", ["ぐぁ", "ぐぃ", "ぐぅ", "ぐぇ", "ぐぉ"]),
    ("s", ["さ", "し", "す", "せ", "そ"]),
    ("sy", ["しゃ", "しぃ", "しゅ", "しぇ", "しょ"]),
    ("sh", ["しゃ", "し", "しゅ", "しぇ", "しょ"]),
    ("z", ["ざ", "じ", "ず", "ぜ", "ぞ"]),
    ("zy", ["じゃ", "じぃ", "じゅ", "じぇ", "じょ"]),
    ("j", ["じゃ", "じ", "じゅ", "じぇ", "じょ"]),
    ("jy", ["じゃ", "じぃ", "じゅ", "じぇ", "じょ"]),
    ("t", ["た", "ち", "つ", "て", "と"]),
    ("ty", ["ちゃ", "ちぃ", "ちゅ", "ちぇ", "ちょ"]),
    ("ch", ["ちゃ", "ち", "ちゅ", "ちぇ", "ちょ"]),
    ("cy", ["ちゃ", "ちぃ", "ちゅ", "ちぇ", "ちょ"]),
    ("ts", ["つぁ", "つぃ", "つ", "つぇ", "つぉ"]),
    ("th", ["てゃ", "てぃ", "てゅ", "てぇ", "てょ"]),
    ("tw", ["とぁ", "とぃ", "とぅ", "とぇ", "とぉ"]),
    ("d", ["だ", "ぢ", "づ", "で", "ど"]),
    ("dy", ["ぢゃ", "ぢぃ", "ぢゅ", "ぢぇ", "ぢょ"]),
    ("dh", ["でゃ", "でぃ", "でゅ", "でぇ", "でょ"]),
    ("dw", ["どぁ", "どぃ", "どぅ", "どぇ", "どぉ"]),
    ("n", ["な", "に", "ぬ", "ね", "の"]),
    ("ny", ["にゃ", "にぃ", "にゅ", "にぇ", "にょ"]),
    ("h", ["は", "ひ", "ふ", "へ", "ほ"]),
    ("hy", ["ひゃ", "ひぃ", "ひゅ", "ひぇ", "ひょ"]),
    ("f", ["ふぁ", "ふぃ", "ふ", "ふぇ", "ふぉ"]),
    ("fy", ["ふゃ", "ふぃ", "ふゅ", "ふぇ", "ふょ"]),
    ("b", ["ば", "び", "ぶ", "べ", "ぼ"]),
    ("by", ["びゃ", "びぃ", "びゅ", "びぇ", "びょ"]),
    ("p", ["ぱ", "ぴ", "ぷ", "ぺ", "ぽ"]),
    ("py", ["ぴゃ", "ぴぃ", "ぴゅ", "ぴぇ", "ぴょ"]),
    ("m", ["ま", "み", "む", "め", "も"]),
    ("my", ["みゃ", "みぃ", "みゅ", "みぇ", "みょ"]),
    ("y", ["や", "い", "ゆ", "いぇ", "よ"]),
    ("r", ["ら", "り", "る", "れ", "ろ"]),
    ("ry", ["りゃ", "りぃ", "りゅ", "りぇ", "りょ"]),
    ("w", ["わ", "うぃ", "う", "うぇ", "を"]),
    ("wh", ["うぁ", "うぃ", "う", "うぇ", "うぉ"]),
    ("v", ["ゔぁ", "ゔぃ", "ゔ", "ゔぇ", "ゔぉ"]),
    ("vy", ["ゔゃ", "ゔぃ", "ゔゅ", "ゔぇ", "ゔょ"]),
    ("x", ["ぁ", "ぃ", "ぅ", "ぇ", "ぉ"]),
    ("l", ["ぁ", "ぃ", "ぅ", "ぇ", "ぉ"]),
    ("xy", ["ゃ", "ぃ", "ゅ", "ぇ", "ょ"]),
    ("ly", ["ゃ", "ぃ", "ゅ", "ぇ", "ょ"]),
    ("c", ["か", "し", "く", "せ", "こ"]),
    ("q", ["くぁ", "くぃ", "く", "くぇ", "くぉ"]),
];

/// Spellings that do not end in a vowel, or stand alone. 母音で終わらない綴りと、単独の綴り。
const EXTRA: &[(&str, &str)] = &[
    ("nn", "ん"),
    ("n'", "ん"),
    ("xn", "ん"),
    ("xtu", "っ"),
    ("xtsu", "っ"),
    ("ltu", "っ"),
    ("ltsu", "っ"),
    ("xwa", "ゎ"),
    ("lwa", "ゎ"),
    ("xka", "ゕ"),
    ("lka", "ゕ"),
    ("xke", "ゖ"),
    ("lke", "ゖ"),
    ("wyi", "ゐ"),
    ("wye", "ゑ"),
    ("-", "ー"),
    (",", "、"),
    (".", "。"),
    ("[", "「"),
    ("]", "」"),
    ("/", "・"),
    ("~", "〜"),
];

/// Result of one key. 1 打鍵の結果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RomajiStep {
    /// Kana (or other text) that became final. 確定したかな（またはその他の文字）。
    pub kana: String,
    /// Letters still waiting for more input. 続きの入力を待っている文字。
    pub pending: String,
}

fn kana_for(spelling: &str) -> Option<&'static str> {
    if let Some(&(_, kana)) = EXTRA.iter().find(|(key, _)| *key == spelling) {
        return Some(kana);
    }

    let last = spelling.chars().next_back()?;
    let vowel = VOWELS.find(last)?;
    let prefix = &spelling[..spelling.len() - 1];
    let (_, kana) = ROWS.iter().find(|(key, _)| *key == prefix)?;

    Some(kana[vowel]).filter(|kana| !kana.is_empty())
}

// Whether more letters can still complete a spelling. 続きを打てば綴りになり得るか。
fn can_grow(letters: &str) -> bool {
    let in_rows = ROWS.iter().any(|(key, _)| key.starts_with(letters));
    let in_extra = EXTRA
        .iter()
        .any(|(key, _)| key.len() > letters.len() && key.starts_with(letters));

    in_rows || in_extra
}

// A doubled consonant, or t before ch ("matcha"), writes a small tsu.
// 子音の重なりと、ch の前の t は「っ」になる。
fn is_sokuon(first: char, second: char) -> bool {
    let is_consonant = first.is_ascii_lowercase() && !VOWELS.contains(first) && first != 'n';

    is_consonant && (first == second || (first == 't' && second == 'c'))
}

/// Feeds one typed character after the letters still pending.
/// 未確定の文字に続けて、打った 1 文字を処理する。
///
/// ```
/// use sc_ime::romaji_feed;
///
/// let step = romaji_feed("k", 'a');
/// assert_eq!((step.kana.as_str(), step.pending.as_str()), ("か", ""));
/// let step = romaji_feed("t", 't');
/// assert_eq!((step.kana.as_str(), step.pending.as_str()), ("っ", "t"));
/// ```
pub fn romaji_feed(pending: &str, typed: char) -> RomajiStep {
    let mut letters: Vec<char> = pending.chars().collect();
    letters.push(typed.to_ascii_lowercase());
    let mut kana = String::new();

    while !letters.is_empty() {
        let text: String = letters.iter().collect();
        if let Some(found) = kana_for(&text) {
            kana.push_str(found);
            letters.clear();
            break;
        }
        if can_grow(&text) {
            break;
        }

        // Dead end: settle the first letter and retry with the rest.
        // 行き止まり。先頭の 1 文字を確定し、残りでやり直す。
        let first = letters.remove(0);
        match letters.first() {
            Some(_) if first == 'n' => kana.push('ん'),
            Some(&second) if is_sokuon(first, second) => kana.push('っ'),
            _ => kana.push(first),
        }
    }

    RomajiStep {
        kana,
        pending: letters.into_iter().collect(),
    }
}

/// Settles pending letters when the user converts or commits: a lone `n`
/// becomes ん, other letters stay as typed.
/// 変換・確定のときに、未確定の文字を確定する。n だけなら「ん」、他はそのまま。
pub fn romaji_flush(pending: &str) -> String {
    match pending.strip_prefix('n') {
        Some(rest) => format!("ん{rest}"),
        None => pending.to_string(),
    }
}

/// Converts a whole romaji string. ローマ字の文字列を一度に変換する。
pub fn romaji_to_kana(text: &str) -> String {
    let mut kana = String::new();
    let mut pending = String::new();

    for typed in text.chars() {
        let step = romaji_feed(&pending, typed);
        kana.push_str(&step.kana);
        pending = step.pending;
    }
    kana.push_str(&romaji_flush(&pending));
    kana
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(pending: &str, typed: char) -> (String, String) {
        let step = romaji_feed(pending, typed);
        (step.kana, step.pending)
    }

    #[test]
    fn syllables() {
        for (romaji, kana) in [
            ("a", "あ"),
            ("ka", "か"),
            ("shi", "し"),
            ("si", "し"),
            ("chi", "ち"),
            ("ti", "ち"),
            ("tsu", "つ"),
            ("tu", "つ"),
            ("fu", "ふ"),
            ("hu", "ふ"),
            ("ji", "じ"),
            ("zi", "じ"),
            ("wo", "を"),
            ("kya", "きゃ"),
            ("sha", "しゃ"),
            ("sya", "しゃ"),
            ("cha", "ちゃ"),
            ("tya", "ちゃ"),
            ("ja", "じゃ"),
            ("jya", "じゃ"),
            ("zya", "じゃ"),
            ("ryo", "りょ"),
            ("fa", "ふぁ"),
            ("thi", "てぃ"),
            ("dhi", "でぃ"),
            ("di", "ぢ"),
            ("du", "づ"),
            ("va", "ゔぁ"),
            ("vu", "ゔ"),
            ("she", "しぇ"),
            ("che", "ちぇ"),
            ("je", "じぇ"),
            ("wi", "うぃ"),
            ("tsa", "つぁ"),
        ] {
            assert_eq!(romaji_to_kana(romaji), kana, "{romaji}");
        }
    }

    #[test]
    fn small_kana() {
        for (romaji, kana) in [
            ("xa", "ぁ"),
            ("la", "ぁ"),
            ("li", "ぃ"),
            ("xu", "ぅ"),
            ("xe", "ぇ"),
            ("lo", "ぉ"),
            ("xya", "ゃ"),
            ("lyu", "ゅ"),
            ("xyo", "ょ"),
            ("xtu", "っ"),
            ("ltu", "っ"),
            ("xtsu", "っ"),
            ("xwa", "ゎ"),
            ("xka", "ゕ"),
            ("xke", "ゖ"),
        ] {
            assert_eq!(romaji_to_kana(romaji), kana, "{romaji}");
        }
    }

    #[test]
    fn doubled_consonant_is_sokuon() {
        assert_eq!(feed("k", 'k'), ("っ".into(), "k".into()));
        assert_eq!(romaji_to_kana("kitte"), "きって");
        assert_eq!(romaji_to_kana("gakkou"), "がっこう");
        assert_eq!(romaji_to_kana("zasshi"), "ざっし");
        assert_eq!(romaji_to_kana("matcha"), "まっちゃ");
        assert_eq!(romaji_to_kana("maccha"), "まっちゃ");
        assert_eq!(romaji_to_kana("happyou"), "はっぴょう");
        assert_eq!(romaji_to_kana("hottodoggu"), "ほっとどっぐ");
    }

    #[test]
    fn n_rules() {
        assert_eq!(feed("", 'n'), ("".into(), "n".into()));
        assert_eq!(feed("n", 'n'), ("ん".into(), "".into()));
        assert_eq!(feed("n", 'k'), ("ん".into(), "k".into()));
        assert_eq!(feed("n", 'a'), ("な".into(), "".into()));
        assert_eq!(feed("n", 'y'), ("".into(), "ny".into()));
        assert_eq!(feed("n", '\''), ("ん".into(), "".into()));
        assert_eq!(romaji_to_kana("kanji"), "かんじ");
        assert_eq!(romaji_to_kana("sannin"), "さんいん");
        assert_eq!(romaji_to_kana("sannnin"), "さんにん");
        assert_eq!(romaji_to_kana("kon'ya"), "こんや");
        assert_eq!(romaji_to_kana("konnya"), "こんや");
        assert_eq!(romaji_to_kana("konya"), "こにゃ");
        assert_eq!(romaji_to_kana("shinbun"), "しんぶん");
        assert_eq!(romaji_to_kana("hon"), "ほん");
        assert_eq!(romaji_to_kana("kon1"), "こん1");
    }

    #[test]
    fn long_mark_and_punctuation() {
        assert_eq!(romaji_to_kana("ko-hi-"), "こーひー");
        assert_eq!(romaji_to_kana("ra-men,umai."), "らーめん、うまい。");
        assert_eq!(romaji_to_kana("n-"), "んー");
    }

    #[test]
    fn sentences() {
        assert_eq!(romaji_to_kana("konnnichiha"), "こんにちは");
        assert_eq!(
            romaji_to_kana("ashitanokenbashowokaetai"),
            "あしたのけんばしょをかえたい"
        );
        assert_eq!(romaji_to_kana("TOUKYOU"), "とうきょう");
    }

    #[test]
    fn stray_letters_pass_through() {
        assert_eq!(feed("", '1'), ("1".into(), "".into()));
        assert_eq!(feed("ky", 'k'), ("ky".into(), "k".into()));
        assert_eq!(feed("", '!'), ("!".into(), "".into()));
        assert_eq!(romaji_flush("ky"), "ky");
        assert_eq!(romaji_flush("n"), "ん");
        assert_eq!(romaji_flush("ny"), "んy");
        assert_eq!(romaji_flush(""), "");
    }

    #[test]
    fn no_spelling_starts_another() {
        // No spelling is the start of a longer one, so kana never waits.
        // 綴りが別の綴りの先頭になることはない。かなが待たされない。
        for (prefix, kana) in ROWS {
            for (vowel, kana) in VOWELS.chars().zip(kana) {
                let spelling = format!("{prefix}{vowel}");
                assert!(kana.is_empty() || !can_grow(&spelling), "{spelling}");
            }
        }
        for (spelling, _) in EXTRA {
            assert!(!can_grow(spelling), "{spelling}");
        }
    }
}
