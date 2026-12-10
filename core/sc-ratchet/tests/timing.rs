//! Timings of the receive path. Run with:
//! `cargo test -p sc-ratchet --release --test timing -- --ignored --nocapture`
//! 受信の所要時間。上のコマンドで測る。

use std::time::{Duration, Instant};

use sc_crypto::{DhSecret, Secret};
use sc_ratchet::{MAX_SKIP, Ratchet};

const NOW: u64 = 1_000_000;
const ROUNDS: u32 = 200;

/// B holds `skipped` keys; `late` is a message one of them opens, `next`
/// the following message in order.
/// B は `skipped` 個の鍵を持つ。`late` はその 1 つで開くメッセージ、`next` は順番どおりの次。
struct Case {
    b: Ratchet,
    late: Vec<u8>,
    next: Vec<u8>,
}

fn case(skipped: usize) -> Case {
    let crs = Secret::new([7; 32]);
    let b_key = DhSecret::random().unwrap();
    let mut a = Ratchet::new_a(&crs, &b_key.public()).unwrap();
    let mut b = Ratchet::new_b(&crs, b_key);

    b.decrypt(NOW, &a.encrypt(b"first").unwrap()).unwrap();
    let lost: Vec<_> = (0..skipped).map(|_| a.encrypt(b"lost").unwrap()).collect();
    b.decrypt(NOW, &a.encrypt(b"arrives").unwrap()).unwrap();

    Case {
        b,
        // The last one set aside: a scan from the oldest tries every key.
        // 最後に取っておいた鍵。古い順に探すと、全ての鍵を試す。
        late: lost.last().cloned().unwrap_or_default(),
        next: a.encrypt(b"next").unwrap(),
    }
}

fn mean(mut run: impl FnMut()) -> Duration {
    let start = Instant::now();
    for _ in 0..ROUNDS {
        run();
    }

    start.elapsed() / ROUNDS
}

#[test]
#[ignore = "timing only"]
fn receive_timings() {
    for skipped in [0, 10, 100, MAX_SKIP] {
        let case = case(skipped);
        let forged = vec![0u8; case.next.len()];

        let copy = mean(|| drop(case.b.clone()));
        let stored = case.b.to_bytes();
        let load = mean(|| drop(Ratchet::from_bytes(&stored)));
        let in_order = mean(|| {
            case.b.clone().decrypt(NOW, &case.next).unwrap();
        });
        let refused = mean(|| {
            case.b.clone().decrypt(NOW, &forged).unwrap_err();
        });
        println!(
            "skipped={skipped:4} copy={copy:?} load={load:?} in_order={in_order:?} \
             forged={refused:?}"
        );

        if skipped > 0 {
            let late = mean(|| {
                case.b.clone().decrypt(NOW, &case.late).unwrap();
            });
            println!("skipped={skipped:4} late={late:?}");
        }
    }
}
