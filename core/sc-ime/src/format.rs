//! Layout of the compiled dictionary file, shared by the reader and the
//! compiler. All integers are little-endian.
//! コンパイル済み辞書の配置。読む側と作る側で共有する。整数は全てリトルエンディアン。
//!
//! ```text
//!  0   magic "SCIMEDIC"
//!  8   version, pos_count, seg_cols          (u32 each)
//!  20  special ids                           (u16 x 6)
//!  32  section table: offset, length         (u32 x 2 per section)
//!  128 sections
//!
//!  Keys      blocks of 16 readings, front-coded, each followed by its words
//!  KeyIndex  byte offset of each block
//!  Conn*     per left id: a default cost, and the cells that differ from it
//!  Seg*      segment boundary bits over classes of ids
//! ```

/// First bytes of the file. ファイルの先頭。
pub(crate) const MAGIC: &[u8; 8] = b"SCIMEDIC";
/// Layout version. 配置の版。
pub(crate) const VERSION: u32 = 1;
/// Readings per front-coded block. ブロックあたりの読みの数。
pub(crate) const KEYS_PER_BLOCK: usize = 16;
/// Connection costs are stored divided by this (Mozc's 1-byte resolution).
/// 接続コストはこの値で割って保存する（Mozc の 1 バイト版と同じ刻み）。
pub(crate) const CONN_STEP: u32 = 64;
/// A nibble with this value says the real length is in the next byte.
/// この値のニブルは、本当の長さが次のバイトにあることを示す。
pub(crate) const NIBBLE_ESCAPE: u8 = 15;
/// Most trailing kana a word can share with its reading. 読みと共有できる送り仮名の上限。
pub(crate) const MAX_TAIL: usize = 7;
/// Head counts from this value up are written as a varint after the byte.
/// この値以上の文字数は、続く可変長整数に書く。
pub(crate) const HEAD_ESCAPE: u8 = 31;

pub(crate) const HEADER_LEN: usize = 32;
pub(crate) const SECTION_COUNT: usize = 12;
pub(crate) const SECTIONS_END: usize = HEADER_LEN + SECTION_COUNT * 8;

/// Parts of the file, in table order. ファイルの各部。表の順。
#[derive(Clone, Copy)]
pub(crate) enum Section {
    KeyIndex,
    Keys,
    PosPairs,
    Chars,
    ConnDefault,
    ConnBits,
    ConnRank,
    ConnValues,
    SegRows,
    SegCols,
    SegBits,
    Penalties,
}

/// How a word's written form is stored. 表記の持ち方。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceKind {
    /// Same as the reading. 読みと同じ。
    Hiragana,
    /// The reading in katakana. 読みのカタカナ。
    Katakana,
    /// Listed characters, then kana shared with the end of the reading.
    /// 文字を並べ、読みの末尾と共通のかなを続ける。
    Explicit,
}

impl SurfaceKind {
    pub(crate) fn from_bits(bits: u32) -> SurfaceKind {
        match bits {
            0 => SurfaceKind::Hiragana,
            1 => SurfaceKind::Katakana,
            _ => SurfaceKind::Explicit,
        }
    }

    pub(crate) fn bits(self) -> u32 {
        match self {
            SurfaceKind::Hiragana => 0,
            SurfaceKind::Katakana => 1,
            SurfaceKind::Explicit => 2,
        }
    }
}

/// Part-of-speech ids the engine gives to text that is not in the dictionary.
/// 辞書にない文字列に付ける品詞 ID。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpecialIds {
    /// Unknown word. 未知語。
    pub unknown: u16,
    /// Digits. 数字。
    pub number: u16,
    /// Sentence end mark. 句点。
    pub period: u16,
    /// Comma. 読点。
    pub comma: u16,
    /// Opening bracket. 開き括弧。
    pub open: u16,
    /// Closing bracket. 閉じ括弧。
    pub close: u16,
}

impl SpecialIds {
    pub(crate) fn to_array(self) -> [u16; 6] {
        [
            self.unknown,
            self.number,
            self.period,
            self.comma,
            self.open,
            self.close,
        ]
    }

    pub(crate) fn from_array(ids: [u16; 6]) -> SpecialIds {
        let [unknown, number, period, comma, open, close] = ids;
        SpecialIds {
            unknown,
            number,
            period,
            comma,
            open,
            close,
        }
    }
}

// Out-of-range reads give 0, so a damaged file cannot cause a panic.
// 範囲外は 0 を返す。壊れたファイルでパニックしないため。

pub(crate) fn le16(buf: &[u8], at: usize) -> u16 {
    match buf.get(at..at + 2) {
        Some(b) => u16::from_le_bytes([b[0], b[1]]),
        None => 0,
    }
}

pub(crate) fn le32(buf: &[u8], at: usize) -> u32 {
    match buf.get(at..at + 4) {
        Some(b) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        None => 0,
    }
}

pub(crate) fn le64(buf: &[u8], at: usize) -> u64 {
    u64::from(le32(buf, at)) | (u64::from(le32(buf, at + 4)) << 32)
}

/// Sequential reader. Past the end it yields zeros and empty slices.
/// 順に読む。末尾を越えたら 0 と空の列を返す。
pub(crate) struct Cursor<'a> {
    buf: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(buf: &'a [u8], pos: usize) -> Cursor<'a> {
        Cursor { buf, pos }
    }

    pub(crate) fn byte(&mut self) -> u8 {
        let value = self.buf.get(self.pos).copied().unwrap_or(0);
        self.pos = self.pos.saturating_add(1);
        value
    }

    /// LEB128, at most 5 bytes. 最大 5 バイト。
    pub(crate) fn varint(&mut self) -> u32 {
        let mut value = 0u32;

        for shift in [0, 7, 14, 21, 28] {
            let byte = self.byte();
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        value
    }

    pub(crate) fn take(&mut self, len: usize) -> &'a [u8] {
        let end = self.pos.saturating_add(len);
        let slice = self.buf.get(self.pos..end).unwrap_or(&[]);
        self.pos = end;
        slice
    }

    pub(crate) fn done(&self) -> bool {
        self.pos >= self.buf.len()
    }

    /// A length nibble, or the next byte when the nibble is the escape.
    /// 長さのニブル。エスケープなら次のバイト。
    pub(crate) fn nibble_len(&mut self, nibble: u8) -> usize {
        if nibble == NIBBLE_ESCAPE {
            return usize::from(self.byte());
        }
        usize::from(nibble)
    }
}

pub(crate) fn put_varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push((value & 0x7f) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_round_trip() {
        for value in [0, 1, 127, 128, 16_383, 16_384, u32::MAX] {
            let mut bytes = Vec::new();
            put_varint(&mut bytes, value);
            let mut cursor = Cursor::new(&bytes, 0);

            assert_eq!(cursor.varint(), value);
            assert_eq!(cursor.pos, bytes.len());
        }
    }

    #[test]
    fn reads_past_end_are_zero() {
        let mut cursor = Cursor::new(&[1], 0);

        assert_eq!(cursor.byte(), 1);
        assert_eq!(cursor.byte(), 0);
        assert!(cursor.take(4).is_empty());
        assert_eq!(le32(&[1, 2], 0), 0);
    }
}
