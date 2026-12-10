//! Dictionary compiler. Used by the build tool (`sc-ime-dict`) and by tests;
//! the apps only read the file it makes.
//! 辞書のコンパイラ。ビルド用ツールと試験が使う。アプリは出来たファイルを読むだけ。

use std::collections::HashMap;
use std::fmt;

pub use crate::format::SpecialIds;
use crate::format::{
    CONN_STEP, HEAD_ESCAPE, KEYS_PER_BLOCK, MAGIC, MAX_TAIL, NIBBLE_ESCAPE, SECTION_COUNT,
    SECTIONS_END, SurfaceKind, VERSION, put_varint,
};
use crate::kana;

/// Longest reading the layout can hold, in kana. 配置が持てる読みの最大長（かなの数）。
const MAX_READING: usize = 255;

/// One dictionary word. 辞書の 1 語。
#[derive(Clone, Debug)]
pub struct Word {
    /// Reading in hiragana (ー allowed). ひらがなの読み（ー を含んでよい）。
    pub reading: String,
    /// Part-of-speech id seen from the left. 左から見た品詞 ID。
    pub lid: u16,
    /// Part-of-speech id seen from the right. 右から見た品詞 ID。
    pub rid: u16,
    /// Word cost; lower is more likely. 語のコスト。低いほど出やすい。
    pub cost: u16,
    /// Written form. 表記。
    pub surface: String,
}

/// Everything that goes into a dictionary file. 辞書ファイルの材料。
#[derive(Clone, Debug, Default)]
pub struct Source {
    /// Number of part-of-speech ids. 品詞 ID の数。
    pub pos_count: usize,
    /// The words. 語の一覧。
    pub words: Vec<Word>,
    /// Connection cost at `rid * pos_count + lid`. 接続コスト。添字は rid * pos_count + lid。
    pub connection: Vec<u16>,
    /// Whether a segment ends between `rid` and `lid`; same indexing.
    /// rid と lid の間で文節が切れるか。添字は同じ。
    pub boundary: Vec<bool>,
    /// Extra cost per `lid` for the first word of the input. 入力の先頭の語への加算。
    pub prefix_penalty: Vec<u16>,
    /// Extra cost per `rid` for the last word of the input. 入力の末尾の語への加算。
    pub suffix_penalty: Vec<u16>,
    /// Ids for text outside the dictionary. 辞書にない文字列の ID。
    pub special: SpecialIds,
}

/// A compiled dictionary. コンパイル結果。
#[derive(Debug)]
pub struct Built {
    /// The file contents. ファイルの中身。
    pub bytes: Vec<u8>,
    /// Words left out because the reading is not all kana. 読みがかな以外を含むため除いた語の数。
    pub skipped: usize,
}

/// The source is inconsistent. 材料に矛盾がある。
#[derive(Debug, PartialEq, Eq)]
pub struct BuildError(String);

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for BuildError {}

struct Entry<'a> {
    key: Vec<u8>,
    word: &'a Word,
    kind: SurfaceKind,
    tail: usize,
    head: Vec<char>,
}

/// Compiles a dictionary file. The same source always gives the same bytes.
/// 辞書ファイルを作る。同じ材料からは常に同じバイト列ができる。
pub fn build(source: &Source) -> Result<Built, BuildError> {
    check(source)?;

    let mut entries: Vec<Entry<'_>> = source.words.iter().filter_map(entry).collect();
    let skipped = source.words.len() - entries.len();
    // Cheapest first within a reading, so costs can be stored as differences.
    // 同じ読みの中はコストの低い順。コストを差分で持てる。
    entries.sort_by(|a, b| {
        (&a.key, a.word.cost, &a.word.surface, a.word.lid, a.word.rid).cmp(&(
            &b.key,
            b.word.cost,
            &b.word.surface,
            b.word.lid,
            b.word.rid,
        ))
    });

    let pairs = ranked(entries.iter().map(|e| (e.word.lid, e.word.rid)));
    let chars = ranked(entries.iter().flat_map(|e| e.head.iter().copied()));
    let (key_index, keys) = key_sections(&entries, &pairs, &chars);
    let conn = connection_sections(source);
    let seg = boundary_sections(source);

    let sections: [Vec<u8>; SECTION_COUNT] = [
        key_index,
        keys,
        pairs
            .order
            .iter()
            .flat_map(|&(lid, rid)| [lid.to_le_bytes(), rid.to_le_bytes()])
            .flatten()
            .collect(),
        chars
            .order
            .iter()
            .flat_map(|&ch| u32::from(ch).to_le_bytes())
            .collect(),
        conn.defaults,
        conn.bits,
        conn.ranks,
        conn.values,
        seg.rows,
        seg.cols,
        seg.bits,
        (0..source.pos_count)
            .flat_map(|id| {
                [
                    source.prefix_penalty[id].to_le_bytes(),
                    source.suffix_penalty[id].to_le_bytes(),
                ]
            })
            .flatten()
            .collect(),
    ];

    let bytes = assemble(source, seg.col_classes, &sections)?;
    Ok(Built { bytes, skipped })
}

fn check(source: &Source) -> Result<(), BuildError> {
    let ids = source.pos_count;
    let cells = ids * ids;
    let fits = |id: u16| usize::from(id) < ids;

    if ids == 0 || ids > usize::from(u16::MAX) {
        return Err(BuildError("pos_count out of range".into()));
    }
    if source.connection.len() != cells || source.boundary.len() != cells {
        return Err(BuildError("matrix size differs from pos_count".into()));
    }
    if source.prefix_penalty.len() != ids || source.suffix_penalty.len() != ids {
        return Err(BuildError("penalty size differs from pos_count".into()));
    }
    if !source.special.to_array().into_iter().all(fits) {
        return Err(BuildError("special id out of range".into()));
    }
    if !source.words.iter().all(|w| fits(w.lid) && fits(w.rid)) {
        return Err(BuildError("word id out of range".into()));
    }
    Ok(())
}

// None when the reading cannot be a key. 読みがキーにできなければ None。
fn entry(word: &Word) -> Option<Entry<'_>> {
    let key: Vec<u8> = word.reading.chars().map(kana::code).collect();
    let usable = !key.is_empty() && key.len() <= MAX_READING && !key.contains(&kana::RAW);
    if !usable || word.surface.is_empty() {
        return None;
    }

    let mut entry = Entry {
        key,
        word,
        kind: SurfaceKind::Explicit,
        tail: 0,
        head: Vec::new(),
    };
    if word.surface == word.reading {
        entry.kind = SurfaceKind::Hiragana;
        return Some(entry);
    }
    if word.surface == kana::to_katakana(&word.reading) {
        entry.kind = SurfaceKind::Katakana;
        return Some(entry);
    }

    // Okurigana: kana shared with the end of the reading are not stored.
    // 送り仮名。読みの末尾と共通のかなは保存しない。
    let surface: Vec<char> = word.surface.chars().collect();
    let shared = surface
        .iter()
        .rev()
        .zip(word.reading.chars().rev())
        .take_while(|(a, b)| *a == b)
        .count();
    entry.tail = shared.min(MAX_TAIL);
    entry.head = surface[..surface.len() - entry.tail].to_vec();
    Some(entry)
}

/// Items numbered by how often they occur; frequent ones get short numbers.
/// 出現回数の順に番号を振ったもの。よく出るものほど番号が短い。
struct Ranked<T> {
    order: Vec<T>,
    index: HashMap<T, u32>,
}

fn ranked<T>(items: impl Iterator<Item = T>) -> Ranked<T>
where
    T: Copy + Ord + std::hash::Hash,
{
    let mut counts: HashMap<T, u32> = HashMap::new();
    for item in items {
        *counts.entry(item).or_default() += 1;
    }

    let mut order: Vec<(T, u32)> = counts.into_iter().collect();
    order.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

    let order: Vec<T> = order.into_iter().map(|(item, _)| item).collect();
    let index = order
        .iter()
        .zip(0..)
        .map(|(&item, at)| (item, at))
        .collect();
    Ranked { order, index }
}

fn key_sections(
    entries: &[Entry<'_>],
    pairs: &Ranked<(u16, u16)>,
    chars: &Ranked<char>,
) -> (Vec<u8>, Vec<u8>) {
    let mut index = Vec::new();
    let mut keys = Vec::new();
    let mut previous: &[u8] = &[];

    for (count, group) in entries.chunk_by(|a, b| a.key == b.key).enumerate() {
        let key = &group[0].key;

        // A block starts with a whole reading, so it can be searched alone.
        // ブロックの先頭は読み全体。ブロック単独で探せる。
        if count % KEYS_PER_BLOCK == 0 {
            index.extend_from_slice(&(keys.len() as u32).to_le_bytes());
            previous = &[];
        }

        let shared = key.iter().zip(previous).take_while(|(a, b)| a == b).count();
        put_key(&mut keys, shared, &key[shared..]);
        previous = key;

        let mut tokens = Vec::new();
        let mut cost = 0;
        for entry in group {
            put_token(&mut tokens, entry, cost, pairs, chars);
            cost = entry.word.cost;
        }
        put_varint(&mut keys, tokens.len() as u32);
        keys.extend_from_slice(&tokens);
    }
    (index, keys)
}

fn put_key(out: &mut Vec<u8>, shared: usize, suffix: &[u8]) {
    let nibble = |len: usize| (len as u8).min(NIBBLE_ESCAPE);

    out.push(nibble(shared) << 4 | nibble(suffix.len()));
    for len in [shared, suffix.len()] {
        if len >= usize::from(NIBBLE_ESCAPE) {
            out.push(len as u8);
        }
    }
    out.extend_from_slice(suffix);
}

fn put_token(
    out: &mut Vec<u8>,
    entry: &Entry<'_>,
    previous_cost: u16,
    pairs: &Ranked<(u16, u16)>,
    chars: &Ranked<char>,
) {
    let pair = pairs.index[&(entry.word.lid, entry.word.rid)];
    put_varint(out, pair << 2 | entry.kind.bits());
    put_varint(out, u32::from(entry.word.cost - previous_cost));

    if entry.kind != SurfaceKind::Explicit {
        return;
    }
    let head = entry.head.len();
    let tail = (entry.tail as u8) << 5;
    if head < usize::from(HEAD_ESCAPE) {
        out.push(tail | head as u8);
    } else {
        out.push(tail | HEAD_ESCAPE);
        put_varint(out, head as u32);
    }
    for ch in &entry.head {
        put_varint(out, chars.index[ch]);
    }
}

struct ConnSections {
    defaults: Vec<u8>,
    bits: Vec<u8>,
    ranks: Vec<u8>,
    values: Vec<u8>,
}

// Most cells of a row hold the same cost, so a row keeps that cost once and
// lists only the cells that differ.
// 行の大半のセルは同じコストなので、その値を 1 つ持ち、違うセルだけを並べる。
fn connection_sections(source: &Source) -> ConnSections {
    let ids = source.pos_count;
    let quantise = |cost: u16| ((u32::from(cost) + CONN_STEP / 2) / CONN_STEP).min(255) as u8;
    let mut words = vec![0u64; (ids * ids).div_ceil(64)];
    let mut sections = ConnSections {
        defaults: Vec::with_capacity(ids),
        bits: Vec::new(),
        ranks: Vec::new(),
        values: Vec::new(),
    };

    for rid in 0..ids {
        let row: Vec<u8> = source.connection[rid * ids..(rid + 1) * ids]
            .iter()
            .map(|&cost| quantise(cost))
            .collect();
        let default = most_common(&row);
        sections.defaults.push(default);

        for (lid, &value) in row.iter().enumerate() {
            if value == default {
                continue;
            }
            let cell = rid * ids + lid;
            words[cell / 64] |= 1 << (cell % 64);
            sections.values.push(value);
        }
    }

    let mut rank = 0u32;
    for word in words {
        sections.bits.extend_from_slice(&word.to_le_bytes());
        sections.ranks.extend_from_slice(&rank.to_le_bytes());
        rank += word.count_ones();
    }
    sections
}

// Ties go to the smaller value, to keep the output reproducible.
// 同数なら小さい値。出力を再現可能にするため。
fn most_common(row: &[u8]) -> u8 {
    let mut counts = [0u32; 256];
    for &value in row {
        counts[usize::from(value)] += 1;
    }

    let mut best = 0;
    for value in 1..counts.len() {
        if counts[value] > counts[best] {
            best = value;
        }
    }
    best as u8
}

struct SegSections {
    rows: Vec<u8>,
    cols: Vec<u8>,
    bits: Vec<u8>,
    col_classes: usize,
}

// Ids whose rows (or columns) are identical share one class.
// 行（列）が同じ ID は、1 つのクラスにまとめる。
fn boundary_sections(source: &Source) -> SegSections {
    let ids = source.pos_count;
    let cell = |rid: usize, lid: usize| source.boundary[rid * ids + lid];

    let (row_class, row_samples) = classes(ids, |rid| (0..ids).map(|lid| cell(rid, lid)).collect());
    let (col_class, col_samples) = classes(ids, |lid| {
        row_samples.iter().map(|&rid| cell(rid, lid)).collect()
    });

    let mut bits = vec![0u8; (row_samples.len() * col_samples.len()).div_ceil(8)];
    for (row, &rid) in row_samples.iter().enumerate() {
        for (col, &lid) in col_samples.iter().enumerate() {
            if cell(rid, lid) {
                let at = row * col_samples.len() + col;
                bits[at / 8] |= 1 << (at % 8);
            }
        }
    }

    let le = |class: &[u16]| class.iter().flat_map(|c| c.to_le_bytes()).collect();
    SegSections {
        rows: le(&row_class),
        cols: le(&col_class),
        bits,
        col_classes: col_samples.len(),
    }
}

// Class of each id, and one sample id per class. 各 ID のクラスと、クラスごとの代表 ID。
fn classes(ids: usize, line: impl Fn(usize) -> Vec<bool>) -> (Vec<u16>, Vec<usize>) {
    let mut seen: HashMap<Vec<bool>, u16> = HashMap::new();
    let mut samples = Vec::new();
    let mut class = Vec::with_capacity(ids);

    for id in 0..ids {
        let next = samples.len() as u16;
        let found = *seen.entry(line(id)).or_insert(next);
        if found == next {
            samples.push(id);
        }
        class.push(found);
    }
    (class, samples)
}

fn assemble(
    source: &Source,
    seg_cols: usize,
    sections: &[Vec<u8>; SECTION_COUNT],
) -> Result<Vec<u8>, BuildError> {
    let total: usize = SECTIONS_END + sections.iter().map(Vec::len).sum::<usize>();
    if u32::try_from(total).is_err() {
        return Err(BuildError("dictionary exceeds 4 GiB".into()));
    }

    let mut bytes = Vec::with_capacity(total);
    bytes.extend_from_slice(MAGIC);
    for field in [VERSION, source.pos_count as u32, seg_cols as u32] {
        bytes.extend_from_slice(&field.to_le_bytes());
    }
    for id in source.special.to_array() {
        bytes.extend_from_slice(&id.to_le_bytes());
    }

    let mut offset = SECTIONS_END;
    for section in sections {
        bytes.extend_from_slice(&(offset as u32).to_le_bytes());
        bytes.extend_from_slice(&(section.len() as u32).to_le_bytes());
        offset += section.len();
    }
    for section in sections {
        bytes.extend_from_slice(section);
    }
    Ok(bytes)
}
