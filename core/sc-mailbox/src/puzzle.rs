//! What registering at a public mailbox costs (spec 6.5.3): an Equi-X puzzle
//! with an effort test, built like the one Tor's onion services use against
//! floods of connections. Slow to solve, quick to check.
//! 公開の預かり役への登録に課す計算の問題。Equi-X と effort の判定を組み合わせる。Tor の
//! オニオンサービスが接続の洪水に使う方式と同じ作り。解くのは重く、確かめるのは軽い。
//!
//! ```text
//!  input    = "SC1 public reg v1\0" | SHA-256(onion) | SHA-256(challenge) | nonce(16) | effort(4)
//!  proof    = an Equi-X solution for input (16 bytes)
//!  passes   when  SHA-256(input | proof)[0..4] * effort  fits in 32 bits
//!  solution = nonce | proof
//! ```
//!
//! The solver walks through nonces; about one proof in `effort` passes. The
//! onion address in the input is the one the client dialled, so a mailbox
//! cannot pass on another mailbox's challenge.
//! 解く側はノンスを順に試す。通るのは、証明およそ `effort` 個に 1 個。入力に入れる .onion は
//! 端末が接続した宛先なので、預かり役は、ほかの預かり役の問題を横流しできない。

use equix::{EquiXBuilder, RuntimeOption, SolverMemory};
use sc_crypto::SHA256_LEN;

const PERSONAL: &[u8; 18] = b"SC1 public reg v1\0";
/// Size of the nonce the solver picks. 解く側が選ぶノンスの長さ。
pub const PUZZLE_NONCE_LEN: usize = 16;
const PROOF_LEN: usize = equix::Solution::NUM_BYTES;
/// Size of a solution on the wire. 通信に載せる解の長さ。
pub const PUZZLE_SOLUTION_LEN: usize = PUZZLE_NONCE_LEN + PROOF_LEN;

const NONCE_AT: usize = PERSONAL.len() + 2 * SHA256_LEN;
const EFFORT_AT: usize = NONCE_AT + PUZZLE_NONCE_LEN;
const EFFORT_LEN: usize = 4;
const INPUT_LEN: usize = EFFORT_AT + EFFORT_LEN;
// Measured: 10,000 nonces gave 20,059 proofs (`cargo test -p sc-mailbox
// --release --lib -- --ignored measure`).
// 実測: ノンス 10,000 個で証明 20,059 個。
const PROOFS_PER_NONCE: u64 = 2;

/// One puzzle: a mailbox, its challenge and how hard it is.
/// 問題 1 つ。預かり役、その預かり役が出した問題、重さ。
pub struct Puzzle {
    input: [u8; INPUT_LEN],
    effort: u32,
}

impl Puzzle {
    /// `onion` is the address dialled, `challenge` and `effort` what the
    /// mailbox answered.
    /// `onion` は接続した宛先。`challenge` と `effort` は、預かり役の応答。
    pub fn new(onion: &str, challenge: &[u8], effort: u32) -> Self {
        // An effort of 0 would let every proof pass.
        // effort が 0 だと、どの証明も通ってしまう。
        let effort = effort.max(1);
        let mut input = [0u8; INPUT_LEN];
        let (personal, rest) = input.split_at_mut(PERSONAL.len());
        personal.copy_from_slice(PERSONAL);
        rest[..SHA256_LEN].copy_from_slice(&sc_crypto::sha256(&[onion.as_bytes()]));
        rest[SHA256_LEN..2 * SHA256_LEN].copy_from_slice(&sc_crypto::sha256(&[challenge]));
        input[EFFORT_AT..].copy_from_slice(&effort.to_be_bytes());

        Self { input, effort }
    }

    /// How many nonces a solver tries on average. 解く側が試すノンスの数の平均。
    pub fn expected_tries(&self) -> u64 {
        (u64::from(self.effort) / PROOFS_PER_NONCE).max(1)
    }

    /// Tries nonces from `first` on until a proof passes. `go_on` is asked
    /// before every nonce (each takes milliseconds); `None` once it says no.
    /// `first` から順にノンスを試し、通る証明が出るまで続ける。ノンスごと（1 個に数ミリ秒）に
    /// `go_on` を呼び、偽が返ったら `None` で終わる。
    pub fn solve(
        &self,
        first: [u8; PUZZLE_NONCE_LEN],
        mut go_on: impl FnMut() -> bool,
    ) -> Option<[u8; PUZZLE_SOLUTION_LEN]> {
        let mut input = self.input;
        input[NONCE_AT..EFFORT_AT].copy_from_slice(&first);
        let mut memory = SolverMemory::new();

        while go_on() {
            if let Some(proof) = self.passing_proof(&input, &mut memory) {
                let mut solution = [0u8; PUZZLE_SOLUTION_LEN];
                solution[..PUZZLE_NONCE_LEN].copy_from_slice(&input[NONCE_AT..EFFORT_AT]);
                solution[PUZZLE_NONCE_LEN..].copy_from_slice(&proof);
                return Some(solution);
            }
            next_nonce(&mut input[NONCE_AT..EFFORT_AT]);
        }

        None
    }

    /// True when `solution` solves this puzzle. `solution` がこの問題の解なら真。
    pub fn verify(&self, solution: &[u8]) -> bool {
        let Some((nonce, proof)) = solution.split_first_chunk::<PUZZLE_NONCE_LEN>() else {
            return false;
        };
        let Ok(proof) = <[u8; PROOF_LEN]>::try_from(proof) else {
            return false;
        };
        let mut input = self.input;
        input[NONCE_AT..EFFORT_AT].copy_from_slice(nonce);

        // The hash first: it throws out a made-up proof before Equi-X runs.
        // 先にハッシュで判定する。でたらめな証明を、Equi-X を動かす前に落とす。
        self.passes(&input, &proof) && equix().verify_bytes(&input, &proof).is_ok()
    }

    fn passing_proof(
        &self,
        input: &[u8; INPUT_LEN],
        memory: &mut SolverMemory,
    ) -> Option<[u8; PROOF_LEN]> {
        // Some inputs make no usable hash program: Equi-X says to skip them.
        // 入力によっては、使えるハッシュのプログラムができない。Equi-X の規定どおり飛ばす。
        let instance = equix().build(input).ok()?;
        let proofs = instance.solve_with_memory(memory);

        proofs
            .iter()
            .map(equix::Solution::to_bytes)
            .find(|proof| self.passes(input, proof))
    }

    fn passes(&self, input: &[u8; INPUT_LEN], proof: &[u8; PROOF_LEN]) -> bool {
        let hash = sc_crypto::sha256(&[input, proof]);
        let value = u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]);

        value.checked_mul(self.effort).is_some()
    }
}

// Interpreted even if another crate switches Equi-X's compiler on.
// ほかの部品が Equi-X のコンパイラーを有効にしても、解釈実行にする。
fn equix() -> EquiXBuilder {
    let mut builder = EquiXBuilder::new();
    builder.runtime(RuntimeOption::InterpretOnly);

    builder
}

/// Adds one to a little-endian number of any width. 任意の幅のリトルエンディアンの数に 1 を足す。
fn next_nonce(nonce: &mut [u8]) {
    for byte in nonce {
        let (value, carried) = byte.overflowing_add(1);
        *byte = value;
        if !carried {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONION: &str = "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.onion";
    const EASY: u32 = 4;

    fn solved(puzzle: &Puzzle) -> [u8; PUZZLE_SOLUTION_LEN] {
        puzzle.solve([0; PUZZLE_NONCE_LEN], || true).unwrap()
    }

    #[test]
    fn a_solution_is_accepted_for_its_puzzle_only() {
        let puzzle = Puzzle::new(ONION, b"challenge", EASY);
        let solution = solved(&puzzle);

        assert!(puzzle.verify(&solution));
        assert!(!Puzzle::new(ONION, b"another", EASY).verify(&solution));
        assert!(!Puzzle::new("other.onion", b"challenge", EASY).verify(&solution));
        assert!(!Puzzle::new(ONION, b"challenge", EASY + 1).verify(&solution));
    }

    #[test]
    fn a_changed_or_cut_solution_is_refused() {
        let puzzle = Puzzle::new(ONION, b"challenge", EASY);
        let solution = solved(&puzzle);

        for at in 0..solution.len() {
            let mut changed = solution;
            changed[at] ^= 1;
            assert!(!puzzle.verify(&changed), "byte {at}");
        }
        assert!(!puzzle.verify(&solution[1..]));
        assert!(!puzzle.verify(&[]));
        assert!(!puzzle.verify(&[0; PUZZLE_SOLUTION_LEN]));
    }

    #[test]
    fn a_proof_below_the_effort_is_refused() {
        // Solved at effort 1, where every proof passes; at a high effort the
        // same proof must fail the hash test.
        let challenge = b"challenge";
        let easy = solved(&Puzzle::new(ONION, challenge, 1));

        assert!(!Puzzle::new(ONION, challenge, u32::MAX).verify(&easy));
    }

    #[test]
    fn solving_stops_when_told() {
        let puzzle = Puzzle::new(ONION, b"challenge", u32::MAX);
        let mut left = 3;
        let solution = puzzle.solve([0; PUZZLE_NONCE_LEN], || {
            left -= 1;
            left > 0
        });

        assert!(solution.is_none());
    }

    #[test]
    fn nonce_carries_into_the_next_byte() {
        let mut nonce = [0xff, 0xff, 0x01];
        next_nonce(&mut nonce);

        assert_eq!(nonce, [0x00, 0x00, 0x02]);
    }

    /// Prints what one core does: nonces per second, proofs per nonce, and
    /// the time to check a solution.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure() {
        const NONCES: u64 = 10_000;
        let puzzle = Puzzle::new(ONION, b"challenge", u32::MAX);
        let mut input = puzzle.input;
        let mut memory = SolverMemory::new();
        let mut proofs = 0;
        let started = std::time::Instant::now();
        for _ in 0..NONCES {
            if let Ok(instance) = equix().build(&input) {
                proofs += instance.solve_with_memory(&mut memory).len();
            }
            next_nonce(&mut input[NONCE_AT..EFFORT_AT]);
        }
        let per_second = NONCES as f64 / started.elapsed().as_secs_f64();
        println!("{per_second:.0} nonces/s, {proofs} proofs from {NONCES} nonces");

        let easy = Puzzle::new(ONION, b"challenge", EASY);
        let solution = solved(&easy);
        let started = std::time::Instant::now();
        for _ in 0..1000 {
            assert!(easy.verify(&solution));
        }
        println!("verify: {:?} each", started.elapsed() / 1000);
    }
}
