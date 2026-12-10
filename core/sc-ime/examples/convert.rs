//! Converts readings from the command line, to try the engine by hand.
//! コマンドラインの読みを変換する。エンジンを手で試すためのもの。
//!
//! `cargo run --release --example convert -- build/ime/sc-ime.dict あしたはあめ`

use std::time::Instant;

use sc_ime::Engine;

/// Candidates shown per segment. 文節ごとに表示する候補の数。
const SHOWN: usize = 8;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: convert <dictionary file> <reading>...");
        return;
    };

    let started = Instant::now();
    let engine = match Engine::open(&path) {
        Ok(engine) => engine,
        Err(error) => {
            eprintln!("{error}");
            return;
        }
    };
    println!("loaded in {:?}", started.elapsed());

    for reading in args {
        let started = Instant::now();
        let segments = engine.convert(&reading, &[]);
        let elapsed = started.elapsed();

        let best: Vec<&str> = segments.iter().map(|s| s.candidates[0].as_str()).collect();
        println!("{reading} -> {} ({elapsed:?})", best.join("|"));
        for segment in &segments {
            let shown = segment.candidates.len().min(SHOWN);
            println!(
                "  {}: {} ({} in all)",
                segment.reading,
                segment.candidates[..shown].join(" "),
                segment.candidates.len()
            );
        }
    }
}
