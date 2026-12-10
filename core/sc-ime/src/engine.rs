//! The conversion engine the apps call. アプリが呼ぶ変換エンジン。

use std::ops::Range;

use crate::dict::{Dict, DictError};
use crate::lattice::{EDGE_ID, Lattice, Span};
use crate::nbest::{self, Context, Origin};

/// One segment (bunsetsu) of a conversion. 変換結果の 1 文節。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// The part of the input this segment covers. この文節が覆う入力の部分。
    pub reading: String,
    /// Written forms, best first. Never empty; always holds the reading in
    /// hiragana and in katakana.
    /// 表記の候補。良い順。空にならず、読みのひらがなとカタカナを必ず含む。
    pub candidates: Vec<String>,
}

/// Which way to move the end of a segment. 文節の末尾を動かす向き。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resize {
    /// One character shorter. 1 文字短く。
    Shrink,
    /// One character longer. 1 文字長く。
    Grow,
}

/// Kana-kanji converter over one loaded dictionary. It keeps no state between
/// calls: the same input always gives the same output.
/// 読み込んだ辞書 1 つを使う、かな漢字変換器。呼び出しの間に状態を持たず、同じ入力には
/// 常に同じ結果を返す。
pub struct Engine {
    dict: Dict,
}

impl Engine {
    /// Uses a dictionary file already in memory. メモリ上の辞書ファイルを使う。
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Engine, DictError> {
        let dict = Dict::parse(bytes)?;
        Ok(Engine { dict })
    }

    /// Reads a dictionary file. 辞書ファイルを読み込む。
    pub fn open(path: &str) -> Result<Engine, DictError> {
        let bytes = std::fs::read(path).map_err(|error| DictError::Io(error.to_string()))?;
        Engine::from_bytes(bytes)
    }

    /// Converts a reading into segments. `fixed` gives the lengths, in
    /// characters, of leading segments the user has set; the rest is split
    /// automatically. Pass an empty slice for a fully automatic conversion.
    /// 読みを文節に分けて変換する。fixed は、利用者が決めた先頭側の文節の長さ（文字数）。
    /// 残りは自動で分ける。全て自動なら空を渡す。
    pub fn convert(&self, reading: &str, fixed: &[u32]) -> Vec<Segment> {
        let chars: Vec<char> = reading.chars().collect();
        if chars.is_empty() {
            return Vec::new();
        }

        // Positions no word may cross. 語がまたげない位置。
        let end = chars.len();
        let mut cuts = vec![false; end + 1];
        let mut fixed_end = 0;
        for &len in fixed {
            fixed_end = (fixed_end + len as usize).min(end);
            cuts[fixed_end] = true;
        }
        (cuts[0], cuts[end]) = (true, true);

        let lattice = Lattice::build(&self.dict, chars, cuts);
        let path = lattice.best_path();
        let mut segments = Vec::new();
        let mut first = 0;

        for last in 0..path.len() {
            if ends_segment(&lattice, &path, last, fixed_end) {
                segments.push(segment(&lattice, &path, first..last + 1, fixed_end));
                first = last + 1;
            }
        }
        segments
    }

    /// Converts again after moving the end of segment `index` by one
    /// character. `lens` are the current segment lengths in characters.
    /// Segments before `index` keep their lengths; those after are split anew.
    /// 文節 index の末尾を 1 文字動かして変換し直す。lens は今の各文節の文字数。index より
    /// 前の文節は長さを保ち、後ろは分け直す。
    pub fn resize(&self, reading: &str, lens: &[u32], index: u32, change: Resize) -> Vec<Segment> {
        let index = (index as usize).min(lens.len());
        let mut fixed = lens[..index].to_vec();
        let current = lens.get(index).copied().unwrap_or(0);

        fixed.push(match change {
            Resize::Shrink => current.saturating_sub(1).max(1),
            Resize::Grow => current.saturating_add(1),
        });
        self.convert(reading, &fixed)
    }

    /// Candidates for a reading taken as one segment, without context.
    /// 読み全体を 1 文節とみなした候補。前後の文脈なし。
    pub fn candidates(&self, reading: &str) -> Vec<String> {
        let len = reading.chars().count() as u32;
        let mut segments = self.convert(reading, &[len]);

        segments.pop().map_or(Vec::new(), |last| last.candidates)
    }
}

// Whether a segment ends after `path[at]`. path[at] の後ろで文節が切れるか。
fn ends_segment(lattice: &Lattice<'_>, path: &[u32], at: usize, fixed_end: usize) -> bool {
    let node = lattice.node(path[at]);

    if lattice.is_cut(node.end) {
        return true;
    }
    // Inside a segment the user set, grammar does not split.
    // 利用者が決めた文節の中は、文法では切らない。
    if node.end < fixed_end {
        return false;
    }
    let next = lattice.node(path[at + 1]);
    lattice.dict().is_boundary(node.rid, next.lid)
}

// The segment made of `path[nodes]`, with its candidates. path[nodes] から成る文節と候補。
fn segment(lattice: &Lattice<'_>, path: &[u32], nodes: Range<usize>, fixed_end: usize) -> Segment {
    let span = Span {
        begin: lattice.node(path[nodes.start]).begin,
        end: lattice.node(path[nodes.end - 1]).end,
    };
    let before = nodes.start.checked_sub(1).map(|at| path[at]);
    let after = path.get(nodes.end);
    let context = Context {
        left_rid: before.map_or(EDGE_ID, |id| lattice.node(id).rid),
        right_lid: after.map_or(EDGE_ID, |&id| lattice.node(id).lid),
    };
    let origin = if span.end <= fixed_end {
        Origin::Fixed
    } else {
        Origin::Natural
    };
    let best = path[nodes].iter().map(|&id| lattice.surface(id)).collect();

    Segment {
        reading: lattice.text(span),
        candidates: nbest::candidates(lattice, span, context, origin, best),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::{Source, SpecialIds, Word, build};

    const NOUN: u16 = 1;
    const PARTICLE: u16 = 2;
    const VERB: u16 = 3;
    const UNKNOWN: u16 = 4;
    const IDS: usize = 10;

    fn word(reading: &str, surface: &str, id: u16, cost: u16) -> Word {
        Word {
            reading: reading.to_string(),
            lid: id,
            rid: id,
            cost,
            surface: surface.to_string(),
        }
    }

    // A toy grammar: particles follow nouns cheaply and never start a segment.
    // 小さな文法。助詞は名詞に安くつながり、文節の先頭にならない。
    fn engine() -> Engine {
        let mut connection = vec![1_000u16; IDS * IDS];
        let mut link = |rid: u16, lid: u16, cost: u16| {
            connection[usize::from(rid) * IDS + usize::from(lid)] = cost;
        };
        link(EDGE_ID, NOUN, 100);
        link(NOUN, PARTICLE, 100);
        link(PARTICLE, NOUN, 200);
        link(PARTICLE, VERB, 200);
        link(VERB, EDGE_ID, 100);
        link(NOUN, EDGE_ID, 500);

        let source = Source {
            pos_count: IDS,
            words: vec![
                word("きょう", "今日", NOUN, 500),
                word("きょう", "京", NOUN, 900),
                word("きょうは", "教派", NOUN, 3_000),
                word("は", "は", PARTICLE, 0),
                word("が", "が", PARTICLE, 0),
                word("あめ", "雨", NOUN, 500),
                word("あめ", "飴", NOUN, 700),
                word("ふる", "降る", VERB, 500),
                word("ふる", "振る", VERB, 800),
            ],
            connection,
            boundary: (0..IDS * IDS)
                .map(|cell| (cell % IDS) as u16 != PARTICLE)
                .collect(),
            prefix_penalty: vec![0; IDS],
            suffix_penalty: vec![0; IDS],
            special: SpecialIds {
                unknown: UNKNOWN,
                number: 5,
                period: 6,
                comma: 7,
                open: 8,
                close: 9,
            },
        };
        Engine::from_bytes(build(&source).unwrap().bytes).unwrap()
    }

    fn readings(segments: &[Segment]) -> Vec<&str> {
        segments.iter().map(|s| s.reading.as_str()).collect()
    }

    fn best(segments: &[Segment]) -> Vec<&str> {
        segments.iter().map(|s| s.candidates[0].as_str()).collect()
    }

    #[test]
    fn splits_and_converts() {
        let segments = engine().convert("きょうはあめがふる", &[]);

        assert_eq!(readings(&segments), ["きょうは", "あめが", "ふる"]);
        assert_eq!(best(&segments), ["今日は", "雨が", "降る"]);
        assert_eq!(
            segments[0].candidates,
            ["今日は", "京は", "教派", "きょうは", "キョウハ"]
        );
        assert_eq!(segments[1].candidates, ["雨が", "飴が", "あめが", "アメガ"]);
        assert_eq!(segments[2].candidates, ["降る", "振る", "ふる", "フル"]);
    }

    #[test]
    fn fixed_lengths_are_kept() {
        let engine = engine();

        let segments = engine.convert("きょうはあめがふる", &[3]);
        assert_eq!(readings(&segments), ["きょう", "は", "あめが", "ふる"]);
        assert_eq!(segments[0].candidates, ["今日", "京", "きょう", "キョウ"]);

        let segments = engine.convert("きょうはあめがふる", &[4, 2]);
        assert_eq!(readings(&segments), ["きょうは", "あめ", "が", "ふる"]);

        // Lengths past the end are cut; a fixed segment may span several words.
        // 末尾を越える長さは切り詰める。固定した文節は複数の語にまたがってよい。
        let segments = engine.convert("きょうはあめ", &[99]);
        assert_eq!(readings(&segments), ["きょうはあめ"]);
        assert_eq!(segments[0].candidates[0], "今日は雨");
        assert!(segments[0].candidates.contains(&"今日は飴".to_string()));
    }

    #[test]
    fn resize_moves_one_boundary() {
        let engine = engine();
        let reading = "きょうはあめがふる";

        let shrunk = engine.resize(reading, &[4, 3, 2], 0, Resize::Shrink);
        assert_eq!(readings(&shrunk)[0], "きょう");

        let grown = engine.resize(reading, &[4, 3, 2], 1, Resize::Grow);
        assert_eq!(readings(&grown), ["きょうは", "あめがふ", "る"]);

        let floor = engine.resize(reading, &[1, 8], 0, Resize::Shrink);
        assert_eq!(readings(&floor)[0], "き");

        let ceiling = engine.resize(reading, &[4, 3, 2], 2, Resize::Grow);
        assert_eq!(readings(&ceiling), ["きょうは", "あめが", "ふる"]);
    }

    #[test]
    fn candidates_for_one_reading() {
        let engine = engine();

        assert_eq!(engine.candidates("あめ"), ["雨", "飴", "あめ", "アメ"]);
        assert_eq!(engine.candidates("ぬ"), ["ぬ", "ヌ"]);
        assert!(engine.candidates("").is_empty());
        assert!(engine.convert("", &[]).is_empty());
    }

    #[test]
    fn other_characters_stay() {
        let segments = engine().convert("あめ、12ふる。x", &[]);

        assert_eq!(readings(&segments), ["あめ", "、", "12", "ふる", "。", "x"]);
        assert_eq!(best(&segments), ["雨", "、", "12", "降る", "。", "x"]);
        assert_eq!(segments[2].candidates, ["12"]);
    }

    #[test]
    fn engine_is_send_and_sync() {
        fn shareable<T: Send + Sync>() {}
        shareable::<Engine>();
    }

    #[test]
    fn open_reports_a_missing_file() {
        let error = Engine::open("/nonexistent/sc-ime.dict").err();
        assert!(matches!(error, Some(DictError::Io(_))));
    }
}
