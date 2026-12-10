//! Timings of what a picture costs after it is drawn. Run with:
//! `cargo test -p sc-e2e --release --test timing -- --ignored --nocapture`
//! 描き直した後の画像にかかる時間。上のコマンドで測る。

use std::time::{Duration, Instant};

use sc_e2e::{Device, MemNet, register, wait_for};
use sc_proto::{MediaKind, Message};

const ROUNDS: u32 = 50;

fn mean(mut run: impl FnMut()) -> Duration {
    let start = Instant::now();
    for _ in 0..ROUNDS {
        run();
    }

    start.elapsed() / ROUNDS
}

#[tokio::test]
#[ignore = "timing only"]
async fn picture_message_timings() {
    let jpeg = vec![0x5a; MediaKind::Image.data_max()];
    let id = [1; 16];

    let build = mean(|| drop(Message::media(id, MediaKind::Image, &jpeg, None).unwrap()));
    let message = Message::media(id, MediaKind::Image, &jpeg, None).unwrap();
    let encode = mean(|| drop(message.to_bytes()));
    println!("build={build:?} encode={encode:?} ({} bytes)", jpeg.len());

    let net = MemNet::new();
    let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let a = Device::create(&net, dirs[0].path());
    let b = Device::create(&net, dirs[1].path());
    let (bob, _) = register(&a, &b);
    a.engine.open_chat(bob).unwrap();
    wait_for("B may send", || b.engine.contacts().unwrap()[0].can_send).await;

    let start = Instant::now();
    a.engine.send_image(bob, &jpeg).unwrap();
    println!("send_image={:?}", start.elapsed());
}
