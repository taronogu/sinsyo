//! The pairing QR as a grid of modules, for the window and for a console.
//! 組み合わせの QR を、升目の並びにする。画面用と、端末（コンソール）用。

use qrcode::render::unicode::Dense1x2;
use qrcode::{Color, QrCode};

/// Light modules around the code that readers need (ISO/IEC 18004).
/// 読み取りに必要な、周囲の明るい升目の幅。
const QUIET_MODULES: usize = 4;
/// Grey level of a dark module. 暗い升目の明るさ。
pub const DARK: u8 = 0;
/// Grey level of a light module. 明るい升目の明るさ。
pub const LIGHT: u8 = 255;

/// A QR code with its quiet zone, one grey value per module, row by row.
/// 余白つきの QR。升目 1 つを明るさ 1 つで表し、行ごとに並べる。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grid {
    /// Modules per side, quiet zone included. 1 辺の升目の数（余白を含む）。
    pub side: usize,
    /// `side * side` grey values. `side * side` 個の明るさ。
    pub grey: Vec<u8>,
}

/// The grid for `text`; `None` when it is too long for a QR code.
/// `text` の升目。QR に収まらない長さなら `None`。
pub fn grid(text: &str) -> Option<Grid> {
    let code = QrCode::new(text).ok()?;
    let width = code.width();
    let side = width + 2 * QUIET_MODULES;
    let mut grey = vec![LIGHT; side * side];

    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color == Color::Dark {
            let (x, y) = (index % width, index / width);
            grey[(y + QUIET_MODULES) * side + x + QUIET_MODULES] = DARK;
        }
    }

    Some(Grid { side, grey })
}

/// The code drawn with block characters, for a console.
/// ブロック文字で描いた QR。端末（コンソール）用。
pub fn blocks(text: &str) -> Option<String> {
    let code = QrCode::new(text).ok()?;

    Some(code.render::<Dense1x2>().quiet_zone(true).build())
}

#[cfg(test)]
mod tests {
    use super::*;

    // As long as a pairing QR: prefix and 250 hex digits.
    // 組み合わせの QR と同じ長さ。接頭辞と 16 進 250 桁。
    fn sample() -> String {
        format!("SCMB1:{}", "A40101026F".repeat(25))
    }

    /// Scales the grid up as the window does and reads it back.
    /// 画面と同じように升目を拡大し、読み取る。
    fn read_back(grid: &Grid, scale: usize) -> String {
        let size = grid.side * scale;
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(size, size, |x, y| {
            grid.grey[(y / scale) * grid.side + x / scale]
        });
        let found = image.detect_grids();
        assert_eq!(found.len(), 1);

        found[0].decode().unwrap().1
    }

    #[test]
    fn drawn_code_reads_back() {
        let text = sample();
        let grid = grid(&text).unwrap();

        assert_eq!(read_back(&grid, 3), text);
        assert_eq!(read_back(&grid, 8), text);
    }

    #[test]
    fn quiet_zone_surrounds_the_code() {
        let grid = grid(&sample()).unwrap();
        let on_edge = |x: usize, y: usize| {
            let near = |at: usize| at < QUIET_MODULES || at >= grid.side - QUIET_MODULES;
            near(x) || near(y)
        };

        for y in 0..grid.side {
            for x in 0..grid.side {
                if on_edge(x, y) {
                    assert_eq!(grid.grey[y * grid.side + x], LIGHT);
                }
            }
        }
    }

    #[test]
    fn too_long_text_gives_nothing() {
        assert!(grid(&"A".repeat(8000)).is_none());
    }
}
