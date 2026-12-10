//! How far the start of Tor has come, for a screen to show while it waits.
//! Tor の起動の進み具合。待っている間、画面に出すためのもの。
//!
//! ```text
//!  Tor::start ─▶ begin()          0 %, nothing answered
//!             ─▶ directory(frac)  Arti's own estimate, as a percentage
//!             ─▶ answered()       a relay (or bridge) finished a handshake
//!             ─▶ detour()         the planned way was given up
//!             ─▶ ready()          100 %: the client can carry traffic
//!  screen     ─▶ progress()       read at any time, from any thread
//! ```
//!
//! One client starts at a time in a process, so the state is the process's.
//! 1 つのプロセスで同時に起動するクライアントは 1 つなので、状態はプロセスに 1 つ。

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

const FULL: u8 = 100;

static PERCENT: AtomicU8 = AtomicU8::new(0);
static ANSWERED: AtomicBool = AtomicBool::new(false);
static DETOUR: AtomicBool = AtomicBool::new(false);

/// How far the start of Tor has come. Tor の起動の進み具合。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Arti's estimate of its bootstrap, 0 to 100; 100 once the start is
    /// over. Arti is ready for traffic well before its own estimate is full,
    /// and with a recent directory on disk the estimate is high at once,
    /// before any relay has answered.
    /// Arti による起動の見積もり（0〜100）。起動が終わると 100。Arti は見積もりが満ちる前に
    /// 通信できるようになる。新しいディレクトリが手元にあると、中継の応答より前に高い値になる。
    pub percent: u8,
    /// A relay or bridge has finished a handshake. 中継かブリッジとの接続の手順が成功した。
    pub answered: bool,
    /// The planned way was given up for the detour. 予定のつなぎ方をやめ、切り替え先を使っている。
    pub detour: bool,
}

/// The progress of the start under way, or of the last one. 進行中、または直前の起動の進み具合。
pub fn progress() -> Progress {
    Progress {
        percent: PERCENT.load(Ordering::Relaxed),
        answered: ANSWERED.load(Ordering::Relaxed),
        detour: DETOUR.load(Ordering::Relaxed),
    }
}

pub(crate) fn begin() {
    PERCENT.store(0, Ordering::Relaxed);
    ANSWERED.store(false, Ordering::Relaxed);
    DETOUR.store(false, Ordering::Relaxed);
}

/// Records Arti's estimate, a fraction from 0 to 1. Arti の見積もり（0〜1）を記録する。
pub(crate) fn directory(fraction: f32) {
    PERCENT.store(percent_of(fraction), Ordering::Relaxed);
}

pub(crate) fn answered() {
    ANSWERED.store(true, Ordering::Relaxed);
}

/// The start is over: the client can carry traffic. 起動が終わり、通信できる。
pub(crate) fn ready() {
    PERCENT.store(FULL, Ordering::Relaxed);
}

/// The detour starts from no answer. 切り替え先は、応答なしから始まる。
pub(crate) fn detour() {
    DETOUR.store(true, Ordering::Relaxed);
    ANSWERED.store(false, Ordering::Relaxed);
}

fn percent_of(fraction: f32) -> u8 {
    if fraction.is_nan() {
        return 0;
    }

    // In range after the clamp, so the cast cannot truncate. 範囲内に収めた後なので、切り捨ては起きない。
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let percent = (fraction.clamp(0.0, 1.0) * f32::from(FULL)).round() as u8;

    percent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fraction_becomes_a_percentage_within_range() {
        assert_eq!(percent_of(0.0), 0);
        assert_eq!(percent_of(0.424), 42);
        assert_eq!(percent_of(1.0), 100);
        assert_eq!(percent_of(-0.5), 0);
        assert_eq!(percent_of(7.0), 100);
        assert_eq!(percent_of(f32::NAN), 0);
    }

    #[test]
    fn a_start_goes_from_nothing_to_answered_and_a_detour_starts_over() {
        begin();
        assert_eq!(progress(), Progress::default());

        directory(0.5);
        answered();
        assert_eq!(
            progress(),
            Progress {
                percent: 50,
                answered: true,
                detour: false
            }
        );

        detour();
        assert_eq!(
            progress(),
            Progress {
                percent: 50,
                answered: false,
                detour: true
            }
        );

        ready();
        assert_eq!(progress().percent, 100);

        begin();
        assert_eq!(progress(), Progress::default());
    }
}
