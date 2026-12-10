# Changes to tor-circmgr 0.48.0

This is the crate as published on crates.io (MIT OR Apache-2.0), with the
changes below. Keep the list complete: it is what must be carried over to
the next Arti version.

crates.io で公開されている版（MIT または Apache-2.0）に、下の変更を入れたもの。Arti の
次の版へ持ち越す内容なので、漏れなく書く。

| File | Change | Why |
|---|---|---|
| `src/timeouts/pareto.rs`, `update_params` | The fallback timeouts, used while the estimator has too few observations, follow `cbtinitialtimeout` from the network parameters, unless a run of timeouts already raised them | Upstream sets them once from the built-in 60 s and never again, so the parameter has no effect: a circuit that stalls is waited for 60 s after an install and after every reset of the estimator. On a test device the service's half of a rendezvous failed after exactly 60 s (2026-11-16) |
| `src/build.rs`, `build_owned` | Two trace lines with the relays of the path: when a circuit is built, and when it times out (with the number of hops done) | To find which relay stalled circuits wait for. Upstream logs neither. The lines appear only when trace logging of `tor_circmgr::build` is asked for |
| `src/hspool.rs`, `take_or_launch_stem_circuit` | A circuit stem launched for a request that is not built within 3 s (`STEM_HEDGE`) gets a second one launched beside it; the first to be built is used | A client uses two entry relays. When one of them often fails to extend circuits (on the server: 37 of 70 circuits through one of them stalled, none of 66 through the other), every request that drew it waited for the circuit timeout, and a service missed rendezvous. Upstream keeps such an entry relay on purpose (path-bias caution, arti#2752), so the entry relays are left as they are and the stalled build is raced instead |

Tests of this crate do not run with the workspace. From this folder:
`cargo test --lib timeouts` (the workspace excludes `vendor`).
| `src/build.rs`, `build_notimeout` | A circuit that is built sets its pending guard status to success itself | Upstream leaves "indeterminate" pending after the first hop, and only the caller reports success. A caller that raced two circuits and dropped the slower one (the stem race above, or the parallel descriptor fetch in tor-hsclient) never reports for it, so a working guard was counted as one that stalls, which the vendored tor-guardmgr now acts on |
