# Changes to tor-guardmgr 0.48.0

This is the crate as published on crates.io (MIT OR Apache-2.0), with the
changes below. Keep the list complete: it is what must be carried over to
the next Arti version.

crates.io で公開されている版（MIT または Apache-2.0）に、下の変更を入れたもの。Arti の
次の版へ持ち越す内容なので、漏れなく書く。

| File | Change | Why |
|---|---|---|
| `src/guard.rs`, `RecentCircs`, `Guard::stalls_often` | Each guard remembers how its latest 16 circuits of more than one hop ended: built (`record_circuit_built`, called from `lib.rs` `handle_msg` for data usage), or stopped at a later hop after the guard had answered. One-hop directory circuits are left out: they cannot stop behind the guard, and a few of them would hide a guard that stalls. The record is stored with the guard state (`recent_circs`) | Upstream counts these over the whole run (`CircHistory`) and never acts on the count (its threshold is set out of reach, arti#2752). Measured 2026-11-16: with one of the two primary guards, 78 of 97 circuits stopped at the second hop, each with another second relay; with the other, 3 of 215. Every operation of an onion service then waits for timeouts half of the time |
| `src/sample.rs`, `pick_guard_id` | Among the primary guards that would be used, one behind which more than half of the latest circuits stalled (at least 8 seen) is passed over while another one works; it is still taken for one pick in 8 (`STALLING_RECHECK_ONE_IN`), so it is used again once it has recovered | As above. No guard is added to the sample or dropped from it, and when all stall nothing changes |

Trade-off: someone who can make the circuits through the user's honest
guard stall (by overloading that relay) moves most of the user's circuits to
the other primary guard. Upstream already moves half of the retries there;
the set of guards that ever see the user is the same.

Tests of this crate do not run with the workspace. From this folder:
`cargo test --lib` (the workspace excludes `vendor`).
