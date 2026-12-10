//! Read-only view of a compiled dictionary. Nothing is unpacked: every lookup
//! reads the file bytes in place.
//! コンパイル済み辞書の読み取り。展開せず、ファイルのバイト列をそのまま読む。

use std::cmp::Ordering;
use std::fmt;

use crate::format::{
    CONN_STEP, Cursor, HEAD_ESCAPE, HEADER_LEN, MAGIC, SECTION_COUNT, SECTIONS_END, Section,
    SpecialIds, SurfaceKind, VERSION, le16, le32, le64,
};
use crate::kana;

/// Why a dictionary could not be loaded. 辞書を読み込めなかった理由。
#[derive(Debug, PartialEq, Eq)]
pub enum DictError {
    /// The file could not be read. ファイルを読めない。
    Io(String),
    /// Not a dictionary file. 辞書ファイルではない。
    Magic,
    /// Made for another version of this crate. 版が違う。
    Version(u32),
    /// A section lies outside the file or has the wrong size. 配置が壊れている。
    Layout,
}

impl fmt::Display for DictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DictError::Io(reason) => write!(f, "cannot read dictionary: {reason}"),
            DictError::Magic => write!(f, "not a dictionary file"),
            DictError::Version(found) => write!(f, "dictionary version {found} not supported"),
            DictError::Layout => write!(f, "dictionary layout is damaged"),
        }
    }
}

impl std::error::Error for DictError {}

/// Where a reading's words are, inside the key section. 読みに属する語の位置。
#[derive(Clone, Copy)]
pub(crate) struct TokenSpan {
    start: usize,
    end: usize,
}

/// Result of looking up one reading. 読み 1 つを引いた結果。
pub(crate) struct Probe {
    /// Words with exactly this reading. この読みの語。
    pub(crate) tokens: Option<TokenSpan>,
    /// Some longer reading starts with this one. この読みで始まる、より長い読みがある。
    pub(crate) extends: bool,
}

/// Written form of a word, decoded on demand. 語の表記。必要になってから復元する。
#[derive(Clone, Copy)]
pub(crate) enum Surface {
    Hiragana,
    Katakana,
    /// Offset of the explicit form in the key section. 表記の位置。
    Explicit(u32),
}

/// One dictionary word. 辞書の 1 語。
pub(crate) struct Token {
    pub(crate) lid: u16,
    pub(crate) rid: u16,
    pub(crate) cost: i32,
    pub(crate) surface: Surface,
}

#[derive(Debug)]
pub(crate) struct Dict {
    data: Vec<u8>,
    sections: [(usize, usize); SECTION_COUNT],
    pos_count: usize,
    seg_cols: usize,
    pub(crate) special: SpecialIds,
}

impl Dict {
    pub(crate) fn parse(data: Vec<u8>) -> Result<Dict, DictError> {
        if data.len() < SECTIONS_END || &data[..MAGIC.len()] != MAGIC {
            return Err(DictError::Magic);
        }
        let version = le32(&data, 8);
        if version != VERSION {
            return Err(DictError::Version(version));
        }

        let mut sections = [(0, 0); SECTION_COUNT];
        for (index, section) in sections.iter_mut().enumerate() {
            let offset = le32(&data, HEADER_LEN + index * 8) as usize;
            let len = le32(&data, HEADER_LEN + index * 8 + 4) as usize;
            if offset.checked_add(len).is_none_or(|end| end > data.len()) {
                return Err(DictError::Layout);
            }
            *section = (offset, len);
        }

        let mut special = [0u16; 6];
        for (index, id) in special.iter_mut().enumerate() {
            *id = le16(&data, 20 + index * 2);
        }

        let dict = Dict {
            pos_count: le32(&data, 12) as usize,
            seg_cols: le32(&data, 16) as usize,
            special: SpecialIds::from_array(special),
            sections,
            data,
        };
        if !dict.sizes_agree() {
            return Err(DictError::Layout);
        }
        Ok(dict)
    }

    // The per-id tables must cover every id, or lookups would read zeros.
    // ID ごとの表が全 ID を覆っていること。足りないと 0 を読んでしまう。
    fn sizes_agree(&self) -> bool {
        let ids = self.pos_count;
        let words = (ids * ids).div_ceil(64);

        self.sec(Section::ConnDefault).len() == ids
            && self.sec(Section::ConnBits).len() == words * 8
            && self.sec(Section::ConnRank).len() == words * 4
            && self.sec(Section::SegRows).len() == ids * 2
            && self.sec(Section::SegCols).len() == ids * 2
            && self.sec(Section::Penalties).len() == ids * 4
            && self
                .special
                .to_array()
                .iter()
                .all(|&id| usize::from(id) < ids)
    }

    fn sec(&self, section: Section) -> &[u8] {
        let (offset, len) = self.sections[section as usize];
        &self.data[offset..offset + len]
    }

    /// Looks up one reading, given as kana codes. 読み（かなの符号列）を 1 つ引く。
    pub(crate) fn probe(&self, key: &[u8]) -> Probe {
        let keys = self.sec(Section::Keys);
        let blocks = self.sec(Section::KeyIndex).len() / 4;

        // First block whose head is greater than the key. 先頭が key より大きい最初のブロック。
        let (mut low, mut high) = (0, blocks);
        while low < high {
            let middle = (low + high) / 2;
            if self.head_key(middle) <= key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if low == 0 {
            let extends = blocks > 0 && self.head_key(0).starts_with(key);
            return Probe {
                tokens: None,
                extends,
            };
        }

        // Walk the one block that can hold the key. key が入り得るブロックを順に読む。
        let block = low - 1;
        let end = self.block_end(block);
        let mut cursor = Cursor::new(keys, self.block_start(block));
        let mut current = Vec::new();
        let mut tokens = None;

        while cursor.pos < end {
            let span = next_entry(&mut cursor, &mut current);
            match current.as_slice().cmp(key) {
                Ordering::Less => {}
                Ordering::Equal => tokens = Some(span),
                Ordering::Greater => {
                    let extends = current.starts_with(key);
                    return Probe { tokens, extends };
                }
            }
        }

        let extends = block + 1 < blocks && self.head_key(block + 1).starts_with(key);
        Probe { tokens, extends }
    }

    fn block_start(&self, block: usize) -> usize {
        le32(self.sec(Section::KeyIndex), block * 4) as usize
    }

    fn block_end(&self, block: usize) -> usize {
        let index = self.sec(Section::KeyIndex);
        if (block + 1) * 4 >= index.len() {
            return self.sec(Section::Keys).len();
        }
        le32(index, (block + 1) * 4) as usize
    }

    // A block's first reading is stored whole. ブロックの先頭の読みは全体が入っている。
    fn head_key(&self, block: usize) -> &[u8] {
        let mut cursor = Cursor::new(self.sec(Section::Keys), self.block_start(block));
        let lens = cursor.byte();
        let _shared = cursor.nibble_len(lens >> 4);
        let len = cursor.nibble_len(lens & 0x0f);
        cursor.take(len)
    }

    /// Appends the words of one reading, cheapest first. 読みの語を、コストの低い順に追加する。
    pub(crate) fn tokens(&self, span: TokenSpan, out: &mut Vec<Token>) {
        let pairs = self.sec(Section::PosPairs);
        let mut cursor = Cursor::new(self.sec(Section::Keys), span.start);
        let mut cost = 0u32;

        while cursor.pos < span.end {
            let head = cursor.varint();
            let pair = (head >> 2) as usize * 4;
            cost = cost.saturating_add(cursor.varint());

            let surface = match SurfaceKind::from_bits(head & 3) {
                SurfaceKind::Hiragana => Surface::Hiragana,
                SurfaceKind::Katakana => Surface::Katakana,
                SurfaceKind::Explicit => {
                    let at = cursor.pos as u32;
                    skip_explicit(&mut cursor);
                    Surface::Explicit(at)
                }
            };
            out.push(Token {
                lid: le16(pairs, pair),
                rid: le16(pairs, pair + 2),
                cost: cost.min(i32::MAX as u32) as i32,
                surface,
            });
        }
    }

    /// Written form of a word whose reading is `key`. 読みが key の語の表記。
    pub(crate) fn surface(&self, surface: Surface, key: &[u8]) -> String {
        let reading = key.iter().map(|&code| kana::kana(code));

        let at = match surface {
            Surface::Hiragana => return reading.collect(),
            Surface::Katakana => return kana::to_katakana(&reading.collect::<String>()),
            Surface::Explicit(at) => at as usize,
        };

        let chars = self.sec(Section::Chars);
        let mut cursor = Cursor::new(self.sec(Section::Keys), at);
        let (tail, head) = explicit_lens(&mut cursor);
        let mut text = String::new();

        for _ in 0..head {
            if cursor.done() {
                break;
            }
            let point = le32(chars, cursor.varint() as usize * 4);
            text.push(char::from_u32(point).unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        text.extend(reading.skip(key.len().saturating_sub(tail)));
        text
    }

    /// Cost of putting a word with left id `lid` after one with right id `rid`.
    /// 右 ID が rid の語の後ろに、左 ID が lid の語を置くコスト。
    pub(crate) fn connection(&self, rid: u16, lid: u16) -> i32 {
        let cell = usize::from(rid) * self.pos_count + usize::from(lid);
        let (word_at, bit) = (cell / 64, cell % 64);
        let word = le64(self.sec(Section::ConnBits), word_at * 8);

        // A clear bit means the row's default. ビットが 0 なら、その行の既定値。
        let stored = if word >> bit & 1 == 0 {
            self.sec(Section::ConnDefault)
                .get(usize::from(rid))
                .copied()
        } else {
            let before = (word & ((1u64 << bit) - 1)).count_ones();
            let rank = le32(self.sec(Section::ConnRank), word_at * 4) + before;
            self.sec(Section::ConnValues).get(rank as usize).copied()
        };
        (u32::from(stored.unwrap_or(u8::MAX)) * CONN_STEP) as i32
    }

    /// Whether a segment (bunsetsu) ends between these two words.
    /// この 2 語の間で文節が切れるか。
    pub(crate) fn is_boundary(&self, rid: u16, lid: u16) -> bool {
        let row = usize::from(le16(self.sec(Section::SegRows), usize::from(rid) * 2));
        let col = usize::from(le16(self.sec(Section::SegCols), usize::from(lid) * 2));
        let cell = row * self.seg_cols + col;
        let byte = self.sec(Section::SegBits).get(cell / 8).copied();

        byte.unwrap_or(u8::MAX) >> (cell % 8) & 1 == 1
    }

    /// Extra cost for a word that starts the input. 入力の先頭に来る語への加算。
    pub(crate) fn prefix_penalty(&self, lid: u16) -> i32 {
        i32::from(le16(self.sec(Section::Penalties), usize::from(lid) * 4))
    }

    /// Extra cost for a word that ends the input. 入力の末尾に来る語への加算。
    pub(crate) fn suffix_penalty(&self, rid: u16) -> i32 {
        i32::from(le16(self.sec(Section::Penalties), usize::from(rid) * 4 + 2))
    }
}

// Entry: shared and suffix lengths, suffix bytes, byte length of the words.
// 項目: 共有長と差分長、差分、語の並びのバイト長。
fn next_entry(cursor: &mut Cursor<'_>, current: &mut Vec<u8>) -> TokenSpan {
    let lens = cursor.byte();
    let shared = cursor.nibble_len(lens >> 4);
    let suffix = cursor.nibble_len(lens & 0x0f);

    current.truncate(shared);
    current.extend_from_slice(cursor.take(suffix));

    let len = cursor.varint() as usize;
    let start = cursor.pos;
    cursor.pos = start.saturating_add(len);
    TokenSpan {
        start,
        end: cursor.pos,
    }
}

// One byte: shared tail (3 bits), listed characters (5 bits).
// 1 バイト: 共有する末尾（3 ビット）、並べる文字数（5 ビット）。
fn explicit_lens(cursor: &mut Cursor<'_>) -> (usize, usize) {
    let lens = cursor.byte();
    let head = lens & HEAD_ESCAPE;

    if head == HEAD_ESCAPE {
        return (usize::from(lens >> 5), cursor.varint() as usize);
    }
    (usize::from(lens >> 5), usize::from(head))
}

fn skip_explicit(cursor: &mut Cursor<'_>) {
    let (_tail, head) = explicit_lens(cursor);
    for _ in 0..head {
        if cursor.done() {
            break;
        }
        cursor.varint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::{Source, Word, build};

    const IDS: usize = 40;

    // Small repeatable pseudo-random numbers. 再現できる小さな疑似乱数。
    fn noise(seed: usize) -> usize {
        (seed.wrapping_mul(2_654_435_761) >> 7) % 1_000
    }

    fn codes(reading: &str) -> Vec<u8> {
        reading.chars().map(kana::code).collect()
    }

    fn word(reading: &str, surface: &str, id: u16, cost: u16) -> Word {
        Word {
            reading: reading.to_string(),
            lid: id,
            rid: id + 1,
            cost,
            surface: surface.to_string(),
        }
    }

    fn source() -> Source {
        // Most cells share a value, some differ: both paths of the lookup run.
        // 大半のセルは同じ値で、一部が違う。検索の両方の経路を通る。
        let connection = (0..IDS * IDS)
            .map(|cell| match noise(cell) {
                n if n < 700 => 3_000,
                n => (n * 15) as u16,
            })
            .collect();
        let mut words = vec![
            word("たべる", "食べる", 3, 500),
            word("たべる", "たべる", 4, 900),
            word("たべる", "タベル", 5, 700),
            word("おちゃ", "お茶", 6, 300),
            word("あ", "亜", 7, 4_000),
            word(
                "ながいながいながいよみのことば",
                "長い長い長い読みの言葉",
                8,
                100,
            ),
            word("abc", "ABC", 9, 100),
        ];
        // Enough readings to fill several blocks. 複数のブロックになるだけの読み。
        for n in 0..100 {
            let reading = format!("か{}", kana::kana((n % 80 + 1) as u8)).repeat(n % 3 + 1);
            words.push(word(&reading, &format!("語{n}"), (n % 30) as u16, n as u16));
        }

        Source {
            pos_count: IDS,
            words,
            connection,
            boundary: (0..IDS * IDS).map(|cell| noise(cell + 7) < 400).collect(),
            prefix_penalty: (0..IDS).map(|id| (id * 10) as u16).collect(),
            suffix_penalty: (0..IDS).map(|id| (id * 3) as u16).collect(),
            special: SpecialIds {
                unknown: 1,
                number: 2,
                period: 3,
                comma: 4,
                open: 5,
                close: 6,
            },
        }
    }

    fn surfaces(dict: &Dict, reading: &str) -> Vec<(String, i32, u16, u16)> {
        let key = codes(reading);
        let mut tokens = Vec::new();
        if let Some(span) = dict.probe(&key).tokens {
            dict.tokens(span, &mut tokens);
        }
        tokens
            .iter()
            .map(|t| (dict.surface(t.surface, &key), t.cost, t.lid, t.rid))
            .collect()
    }

    #[test]
    fn words_round_trip() {
        let source = source();
        let built = build(&source).unwrap();
        let dict = Dict::parse(built.bytes).unwrap();

        assert_eq!(built.skipped, 1);
        assert_eq!(
            surfaces(&dict, "たべる"),
            [
                ("食べる".to_string(), 500, 3, 4),
                ("タベル".to_string(), 700, 5, 6),
                ("たべる".to_string(), 900, 4, 5),
            ]
        );
        assert_eq!(surfaces(&dict, "おちゃ"), [("お茶".to_string(), 300, 6, 7)]);
        assert_eq!(
            surfaces(&dict, "ながいながいながいよみのことば")[0].0,
            "長い長い長い読みの言葉"
        );

        for (n, word) in source.words.iter().enumerate().skip(7) {
            let found = surfaces(&dict, &word.reading);
            assert!(found.iter().any(|f| f.0 == word.surface), "word {n}");
        }
    }

    #[test]
    fn probe_reports_longer_readings() {
        let dict = Dict::parse(build(&source()).unwrap().bytes).unwrap();
        let probe = |reading: &str| {
            let probe = dict.probe(&codes(reading));
            (probe.tokens.is_some(), probe.extends)
        };

        assert_eq!(probe("た"), (false, true));
        assert_eq!(probe("たべ"), (false, true));
        assert_eq!(probe("たべる"), (true, false));
        assert_eq!(probe("たべるな"), (false, false));
        assert_eq!(probe("あ"), (true, false));
        assert_eq!(probe("ぁ"), (false, false));
        assert_eq!(probe("ん"), (false, false));
        assert_eq!(probe("ながい"), (false, true));
    }

    #[test]
    fn matrices_round_trip() {
        let source = source();
        let dict = Dict::parse(build(&source).unwrap().bytes).unwrap();
        let step = CONN_STEP as i32;

        for rid in 0..IDS {
            for lid in 0..IDS {
                let cell = rid * IDS + lid;
                let (rid, lid) = (rid as u16, lid as u16);
                let exact = i32::from(source.connection[cell]);

                assert!((dict.connection(rid, lid) - exact).abs() <= step / 2);
                assert_eq!(dict.is_boundary(rid, lid), source.boundary[cell]);
            }
        }
        assert_eq!(dict.prefix_penalty(7), 70);
        assert_eq!(dict.suffix_penalty(7), 21);
        assert_eq!(dict.special, source.special);
    }

    #[test]
    fn same_source_same_bytes() {
        assert_eq!(
            build(&source()).unwrap().bytes,
            build(&source()).unwrap().bytes
        );
    }

    #[test]
    fn damaged_files_do_no_harm() {
        let bytes = build(&source()).unwrap().bytes;

        assert_eq!(Dict::parse(Vec::new()).err(), Some(DictError::Magic));
        assert_eq!(
            Dict::parse(b"not a dictionary".repeat(20)).err(),
            Some(DictError::Magic)
        );

        let mut other_version = bytes.clone();
        other_version[8] = 9;
        assert_eq!(
            Dict::parse(other_version).err(),
            Some(DictError::Version(9))
        );

        let truncated = bytes[..bytes.len() - 1].to_vec();
        assert_eq!(Dict::parse(truncated).err(), Some(DictError::Layout));

        // Garbage inside the sections must not panic or hang.
        // セクションの中身が壊れていても、パニックも停止もしない。
        for seed in 0..200 {
            let mut damaged = bytes.clone();
            for n in 0..50 {
                let at = SECTIONS_END + noise(seed * 50 + n) * 7 % (bytes.len() - SECTIONS_END);
                damaged[at] = noise(at + seed) as u8;
            }
            let Ok(dict) = Dict::parse(damaged) else {
                continue;
            };
            surfaces(&dict, "たべる");
            surfaces(&dict, "かあ");
            dict.connection(39, 39);
            dict.is_boundary(39, 39);
        }
    }
}
