//! Readers for the Mozc open-source dictionary and its rule files.
//! Mozc のオープンソース辞書と規則ファイルを読む。

use std::fs;
use std::path::Path;

use sc_ime::builder::{SpecialIds, Word};

use crate::pattern::{Anchor, Pattern};

/// The dictionary is split into this many files. 辞書はこの数のファイルに分かれている。
const WORD_FILES: usize = 10;
/// A rule that matches every id. どの ID にも一致する規則。
const ANY: &str = "*";
/// Mozc joins nothing across the virtual words at either end.
/// Mozc は、両端の仮想の語をまたいで文節をつなげない。
const EDGE_ID: usize = 0;

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn number<T: std::str::FromStr>(text: &str, what: &str) -> Result<T, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("bad {what}: {text}"))
}

// Rule lines, without comments and blanks. 規則の行。注釈と空行を除く。
fn rules(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| line.split_whitespace().collect())
}

/// `id.def`: the feature string of each id, in id order.
/// 各 ID の品詞の文字列。ID 順。
pub(crate) fn read_ids(path: &Path) -> Result<Vec<String>, String> {
    let mut features = Vec::new();

    for line in read(path)?.lines() {
        let (id, feature) = line.split_once(' ').ok_or("bad id.def line")?;
        if number::<usize>(id, "id")? != features.len() {
            return Err(format!("id.def out of order at {id}"));
        }
        features.push(feature.to_string());
    }
    Ok(features)
}

/// `connection_single_column.txt`: the size, then one cost per line at
/// `rid * size + lid`.
/// 最初に大きさ、続いて 1 行に 1 コスト。位置は rid * size + lid。
pub(crate) fn read_connection(path: &Path, ids: usize) -> Result<Vec<u16>, String> {
    let text = read(path)?;
    let mut lines = text.lines();

    let size: usize = number(lines.next().unwrap_or(""), "matrix size")?;
    if size != ids {
        return Err(format!("matrix is {size} wide, id.def has {ids}"));
    }
    lines.map(|line| number(line, "cost")).collect()
}

/// `dictionary00.txt` ..: reading, lid, rid, cost, written form.
/// 読み、左 ID、右 ID、コスト、表記。
pub(crate) fn read_words(dir: &Path) -> Result<Vec<Word>, String> {
    let mut words = Vec::new();

    for file in 0..WORD_FILES {
        let text = read(&dir.join(format!("dictionary{file:02}.txt")))?;
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let [reading, lid, rid, cost, surface, ..] = fields[..] else {
                return Err(format!("bad dictionary line: {line}"));
            };
            words.push(Word {
                reading: reading.to_string(),
                lid: number(lid, "lid")?,
                rid: number(rid, "rid")?,
                cost: number(cost, "cost")?,
                surface: surface.to_string(),
            });
        }
    }
    Ok(words)
}

/// Ids for text outside the dictionary, found by feature string.
/// 辞書にない文字列に使う ID。品詞の文字列で探す。
pub(crate) fn special(features: &[String]) -> Result<SpecialIds, String> {
    let find = |feature: &str| {
        let id = features.iter().position(|f| f == feature);
        id.map(|id| id as u16)
            .ok_or(format!("id.def lacks {feature}"))
    };

    Ok(SpecialIds {
        unknown: find("名詞,サ変接続,*,*,*,*,*")?,
        number: find("名詞,数,アラビア数字,*,*,*,*")?,
        period: find("記号,句点,*,*,*,*,*")?,
        comma: find("記号,読点,*,*,*,*,、")?,
        open: find("記号,括弧開,*,*,*,*,*")?,
        close: find("記号,括弧閉,*,*,*,*,*")?,
    })
}

// For each id, the rules whose pattern matches it. 各 ID について、パターンが一致する規則。
fn matching(features: &[String], patterns: &[&str]) -> Result<Vec<Vec<bool>>, String> {
    let mut table = vec![Vec::with_capacity(patterns.len()); features.len()];

    for pattern in patterns {
        if *pattern == ANY {
            table.iter_mut().for_each(|row| row.push(true));
            continue;
        }
        let pattern = Pattern::parse(pattern)?;
        for (row, feature) in table.iter_mut().zip(features) {
            row.push(pattern.matches(feature, Anchor::Prefix));
        }
    }
    Ok(table)
}

/// `segmenter.def`: lines of `left right true|false`; the first line whose
/// two patterns match decides whether a segment ends between the words.
/// 各行は「左 右 true|false」。両方のパターンが一致した最初の行が、文節の切れ目を決める。
pub(crate) fn boundary(features: &[String], path: &Path) -> Result<Vec<bool>, String> {
    let text = read(path)?;
    let mut lefts = Vec::new();
    let mut rights = Vec::new();
    let mut results = Vec::new();

    for fields in rules(&text) {
        let [left, right, result] = fields[..] else {
            return Err(format!("bad segmenter rule: {fields:?}"));
        };
        lefts.push(left);
        rights.push(right);
        results.push(result.eq_ignore_ascii_case("true"));
    }

    let left_hits = matching(features, &lefts)?;
    let right_hits = matching(features, &rights)?;
    let mut cells = Vec::with_capacity(features.len() * features.len());

    for (rid, left) in left_hits.iter().enumerate() {
        for (lid, right) in right_hits.iter().enumerate() {
            let rule = (0..results.len()).find(|&rule| left[rule] && right[rule]);
            let at_edge = rid == EDGE_ID || lid == EDGE_ID;
            cells.push(at_edge || rule.is_none_or(|rule| results[rule]));
        }
    }
    Ok(cells)
}

/// `boundary.def`: lines of `PREFIX|SUFFIX pattern cost`; the first matching
/// line gives an id's cost at the start or end of the input.
/// 各行は「PREFIX|SUFFIX パターン コスト」。最初に一致した行が、入力の先頭・末尾での
/// コストになる。
pub(crate) fn penalties(features: &[String], path: &Path) -> Result<[Vec<u16>; 2], String> {
    let text = read(path)?;
    let mut prefix = Vec::new();
    let mut suffix = Vec::new();

    for fields in rules(&text) {
        let [label, pattern, cost] = fields[..] else {
            return Err(format!("bad boundary rule: {fields:?}"));
        };
        // A pattern ending in a comma matches any longer feature.
        // コンマで終わるパターンは、より長い品詞にも一致する。
        let anchor = if pattern.ends_with(',') {
            Anchor::Prefix
        } else {
            Anchor::Field
        };
        let rule = (
            Pattern::parse(pattern)?,
            anchor,
            number::<u16>(cost, "cost")?,
        );

        match label {
            "PREFIX" => prefix.push(rule),
            "SUFFIX" => suffix.push(rule),
            _ => return Err(format!("bad boundary label: {label}")),
        }
    }

    let cost = |rules: &[(Pattern, Anchor, u16)], feature: &str| {
        let hit = rules
            .iter()
            .find(|(p, anchor, _)| p.matches(feature, *anchor));
        hit.map_or(0, |&(_, _, cost)| cost)
    };
    Ok([
        features.iter().map(|f| cost(&prefix, f)).collect(),
        features.iter().map(|f| cost(&suffix, f)).collect(),
    ])
}
