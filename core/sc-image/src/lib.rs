//! Pictures (spec 8.3): redrawn before they leave, decoded here when they
//! arrive.
//! 画像（仕様 8.3）。送る前に描き直し、届いたものはここで復号する。
//!
//! ```text
//!  app: pixels of the chosen picture ──▶ redraw ──▶ JPEG without metadata
//!  JPEG from a contact ──▶ open ──▶ pixels for the app to draw
//! ```
//!
//! Redrawing from pixels leaves no room for metadata: place, time and
//! camera are not in the result.
//! 画素から描き直すので、メタデータの入る余地がない。場所、時刻、機種は結果に残らない。

use std::io::Cursor;

use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, Limits, RgbImage, RgbaImage};

/// Longest edge of a picture that is sent (spec 8.3, provisional).
/// 送る画像の長辺の上限（暫定）。
pub const EDGE_MAX: u32 = 1600;
const RGBA_BYTES: usize = 4;
// Qualities tried in turn until the picture fits (spec 8.3).
// 収まるまで順に試す画質。
const QUALITIES: [u8; 6] = [80, 70, 60, 50, 40, 30];
// A decoder is given no more memory than a picture of the largest size
// needs, with room for its working buffers.
// 復号には、最大の画像に要る分と作業用の余裕までしか、メモリーを使わせない。
const DECODE_ALLOC_MAX: u64 = 64 * 1024 * 1024;

/// Why a picture was refused. 画像を拒んだ理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    /// The pixels do not match the size given. 画素の数が、指定の大きさと合わない。
    #[error("pixels do not match the size")]
    Size,
    /// Even at the lowest quality it does not fit. 最低の画質でも収まらない。
    #[error("picture does not fit")]
    TooLarge,
    /// Not a JPEG this version made, or damaged. この版が作る JPEG ではない、または壊れている。
    #[error("not a picture")]
    Malformed,
}

/// Decoded pixels, four bytes each: red, green, blue, opacity.
/// 復号した画素。1 画素 4 バイト（赤、緑、青、不透明度）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Width in pixels. 幅。
    pub width: u32,
    /// Height in pixels. 高さ。
    pub height: u32,
    /// `width * height * 4` bytes, row by row. 行ごとに並べた画素。
    pub rgba: Vec<u8>,
}

/// Redraws RGBA pixels as a JPEG of at most `max_bytes`: scaled so the long
/// edge is at most [`EDGE_MAX`], then encoded at falling quality until it
/// fits.
/// RGBA の画素を、`max_bytes` 以下の JPEG に描き直す。長辺を `EDGE_MAX` 以下に縮め、収まるまで
/// 画質を下げる。
pub fn redraw(rgba: &[u8], width: u32, height: u32, max_bytes: usize) -> Result<Vec<u8>, Error> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .and_then(|count| count.checked_mul(RGBA_BYTES));
    if width == 0 || height == 0 || pixels != Some(rgba.len()) {
        return Err(Error::Size);
    }
    let picture = RgbaImage::from_raw(width, height, rgba.to_vec()).ok_or(Error::Size)?;
    let scaled = scale(DynamicImage::ImageRgba8(picture)).into_rgb8();

    for quality in QUALITIES {
        let jpeg = encode(&scaled, quality)?;
        if jpeg.len() <= max_bytes {
            return Ok(jpeg);
        }
    }

    Err(Error::TooLarge)
}

/// Decodes a received JPEG. One that is larger than anything [`redraw`]
/// makes is refused before its pixels are read.
/// 受け取った JPEG を復号する。`redraw` が作るものより大きい画像は、画素を読む前に拒む。
pub fn open(jpeg: &[u8]) -> Result<Picture, Error> {
    let mut decoder = JpegDecoder::new(Cursor::new(jpeg)).map_err(|_| Error::Malformed)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || width > EDGE_MAX || height > EDGE_MAX {
        return Err(Error::Malformed);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(EDGE_MAX);
    limits.max_image_height = Some(EDGE_MAX);
    limits.max_alloc = Some(DECODE_ALLOC_MAX);
    decoder.set_limits(limits).map_err(|_| Error::Malformed)?;

    let decoded = DynamicImage::from_decoder(decoder).map_err(|_| Error::Malformed)?;
    let rgba = decoded.into_rgba8();

    Ok(Picture {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

fn scale(picture: DynamicImage) -> DynamicImage {
    if picture.width() <= EDGE_MAX && picture.height() <= EDGE_MAX {
        return picture;
    }

    // Keeps the proportions; the long edge becomes `EDGE_MAX`.
    // 縦横の比を保つ。長辺が `EDGE_MAX` になる。
    picture.resize(EDGE_MAX, EDGE_MAX, FilterType::Triangle)
}

fn encode(picture: &RgbImage, quality: u8) -> Result<Vec<u8>, Error> {
    let mut jpeg = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut jpeg, quality);
    picture
        .write_with_encoder(encoder)
        .map_err(|_| Error::Malformed)?;
    debug_assert_eq!(image::guess_format(&jpeg).ok(), Some(ImageFormat::Jpeg));

    Ok(jpeg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture with detail, so that it does not compress to nothing.
    fn noisy(width: u32, height: u32) -> Vec<u8> {
        let mut state = 0x2545_f491_u32;
        let mut rgba = Vec::with_capacity((width * height) as usize * RGBA_BYTES);
        for _ in 0..width * height {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            rgba.extend_from_slice(&[state as u8, (state >> 8) as u8, (state >> 16) as u8, 255]);
        }

        rgba
    }

    fn flat(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
        color.repeat((width * height) as usize)
    }

    /// `cargo test -p sc-image --release -- --ignored --nocapture`
    #[test]
    #[ignore = "timing only"]
    fn redraw_timings() {
        const ROUNDS: u32 = 5;
        let (width, height) = (EDGE_MAX, 1200);
        let rgba = noisy(width, height);
        let scaled = RgbaImage::from_raw(width, height, rgba.clone()).unwrap();
        let scaled = DynamicImage::ImageRgba8(scaled).into_rgb8();

        for quality in QUALITIES {
            let start = std::time::Instant::now();
            let mut len = 0;
            for _ in 0..ROUNDS {
                len = encode(&scaled, quality).unwrap().len();
            }
            let each = start.elapsed() / ROUNDS;
            println!("encode q={quality} {each:?} {len} bytes");
        }

        for max_bytes in [10_000_000, 400_000] {
            let start = std::time::Instant::now();
            let len = redraw(&rgba, width, height, max_bytes).map(|jpeg| jpeg.len());
            println!("redraw max={max_bytes} {:?} {len:?}", start.elapsed());
        }
    }

    #[test]
    fn a_small_picture_keeps_its_size_and_its_colour() {
        let jpeg = redraw(&flat(40, 30, [200, 30, 30, 255]), 40, 30, 100_000).unwrap();
        let picture = open(&jpeg).unwrap();

        assert_eq!((picture.width, picture.height), (40, 30));
        let first = &picture.rgba[..4];
        assert!(first[0] > 180 && first[1] < 60 && first[2] < 60 && first[3] == 255);
    }

    #[test]
    fn a_large_picture_is_scaled_to_the_longest_edge() {
        let jpeg = redraw(&flat(3200, 1600, [10, 10, 10, 255]), 3200, 1600, 600_000).unwrap();
        let picture = open(&jpeg).unwrap();

        assert_eq!((picture.width, picture.height), (EDGE_MAX, EDGE_MAX / 2));
    }

    #[test]
    fn quality_falls_until_the_picture_fits() {
        let rgba = noisy(800, 600);
        let roomy = redraw(&rgba, 800, 600, 10_000_000).unwrap();
        let tight = redraw(&rgba, 800, 600, roomy.len() / 2).unwrap();

        assert!(tight.len() <= roomy.len() / 2);
        assert_eq!(redraw(&rgba, 800, 600, 1000).err(), Some(Error::TooLarge));
    }

    #[test]
    fn the_result_carries_no_metadata() {
        let jpeg = redraw(&flat(16, 16, [1, 2, 3, 255]), 16, 16, 100_000).unwrap();
        // No Exif (APP1) segment. Exif（APP1）の区画がない。
        let has_app1 = jpeg.windows(2).any(|pair| pair == [0xff, 0xe1]);

        assert!(jpeg.starts_with(&[0xff, 0xd8]));
        assert!(!has_app1);
    }

    #[test]
    fn pixels_that_do_not_match_the_size_are_refused() {
        assert_eq!(redraw(&[0; 10], 2, 2, 1000).err(), Some(Error::Size));
        assert_eq!(redraw(&[], 0, 0, 1000).err(), Some(Error::Size));
    }

    #[test]
    fn what_is_not_a_small_jpeg_is_refused() {
        assert_eq!(open(b"not a picture").err(), Some(Error::Malformed));
        assert_eq!(open(&[]).err(), Some(Error::Malformed));

        let jpeg = redraw(&flat(16, 16, [1, 2, 3, 255]), 16, 16, 100_000).unwrap();
        assert!(open(&jpeg[..jpeg.len() / 2]).is_err());

        // Larger than anything this version sends. この版が送るものより大きい。
        let wide = RgbImage::new(EDGE_MAX + 1, 8);
        let large = encode(&wide, 80).unwrap();
        assert_eq!(open(&large).err(), Some(Error::Malformed));
    }
}
