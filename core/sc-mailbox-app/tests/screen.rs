//! Checks a screenshot of the running app: the QR on it reads back as a
//! pairing code. Run on request, with the picture in `SC_TEST_QR_PNG`:
//! `cargo test --test screen -- --ignored --nocapture`
//! 動作中のアプリのスクリーンショットを確かめる。写っている QR が、組み合わせのコードとして
//! 読めること。画像を `SC_TEST_QR_PNG` に渡して、指定したときだけ動かす。

use sc_mailbox::PairQr;

const SCREENSHOT_VAR: &str = "SC_TEST_QR_PNG";
const ONION_SUFFIX: &str = ".onion";

#[test]
#[ignore = "needs a screenshot of the running app"]
fn qr_on_the_screenshot_is_a_pairing_code() {
    let path = std::env::var(SCREENSHOT_VAR).expect("SC_TEST_QR_PNG");
    let shot = image::open(path).expect("screenshot").to_luma8();
    let (width, height) = (shot.width() as usize, shot.height() as usize);

    let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| {
        shot.get_pixel(x as u32, y as u32).0[0]
    });
    let found = image.detect_grids();
    assert_eq!(found.len(), 1, "one QR code on the screen");
    let (_, text) = found[0].decode().expect("readable QR");

    let qr = PairQr::from_text(&text).expect("a pairing code");
    assert!(qr.onion.ends_with(ONION_SUFFIX));
    // Round trip: the screen showed exactly what `PairQr::to_text` gives.
    // 往復で確かめる。画面に出ていたのは、`PairQr::to_text` の結果そのもの。
    assert_eq!(qr.to_text(), text);
    println!("QR read from the screenshot: {} characters", text.len());
}
