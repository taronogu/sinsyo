//! How long registering at a public mailbox takes on this machine. A
//! measurement, so run on request, optimised:
//! `cargo test -p sc-mailbox --release --test measure -- --ignored --nocapture`
//! 公開の預かり役への登録に、この機械でかかる時間。測定なので、指定したときだけ、最適化して
//! 動かす。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sc_mailbox::{PUZZLE_NONCE_LEN, Puzzle, REG_EFFORT};

const ONION: &str = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.onion";
const RUNS: u32 = 12;
// As many threads as a phone uses to solve. 端末が解くときに使うスレッドの数。
const THREADS: u8 = 2;

/// Solves one puzzle the way the phone does: threads race from different
/// nonces, the first solution ends them all.
fn solve(challenge: &[u8]) -> Duration {
    let puzzle = Arc::new(Puzzle::new(ONION, challenge, REG_EFFORT));
    let found = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let racers: Vec<_> = (0..THREADS)
        .map(|thread| {
            let (puzzle, found) = (puzzle.clone(), found.clone());
            std::thread::spawn(move || {
                let first = [thread; PUZZLE_NONCE_LEN];
                let solution = puzzle.solve(first, || !found.load(Ordering::Relaxed));
                found.store(true, Ordering::Relaxed);
                solution.is_some_and(|solution| puzzle.verify(&solution))
            })
        })
        .collect();
    let verified: Vec<bool> = racers
        .into_iter()
        .map(|racer| racer.join().unwrap())
        .collect();
    assert!(verified.contains(&true));

    started.elapsed()
}

#[test]
#[ignore = "a measurement, not a check"]
fn time_to_register() {
    let mut times: Vec<Duration> = (0..RUNS).map(|run| solve(&run.to_be_bytes())).collect();
    times.sort();
    let mean = times.iter().sum::<Duration>() / RUNS;

    println!("effort {REG_EFFORT}, {THREADS} threads, {RUNS} runs");
    println!(
        "mean {mean:.1?}, median {:.1?}, shortest {:.1?}, longest {:.1?}",
        times[RUNS as usize / 2],
        times[0],
        times[RUNS as usize - 1]
    );
}
