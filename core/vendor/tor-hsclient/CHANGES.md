# Changes to tor-hsclient 0.48.0

This is the crate as published on crates.io (MIT OR Apache-2.0), with the
changes below. Keep the list complete: it is what must be carried over to
the next Arti version.

crates.io で公開されている版（MIT または Apache-2.0）に、下の変更を入れたもの。Arti の
次の版へ持ち越す内容なので、漏れなく書く。

| File | Change | Why |
|---|---|---|
| `src/connect.rs`, `descriptor_ensure` | A descriptor fetch that has not answered within 5 s (`DESC_FETCH_HEDGE`) no longer blocks the next: the next HsDir is asked beside it, up to 3 at once (`DESC_FETCH_PARALLEL`). The first descriptor wins | Upstream asks one HsDir at a time. When circuits to HsDirs stall, each failure cost 28 to 47 s before the next HsDir was tried (measured 2026-11-15, with C tor failing at the same stage) |
| `src/shelf.rs` (new), `src/lib.rs` (`pub mod shelf`) | A process-wide shelf keeps, per service, the text of the newest descriptor known. The application can read it (`shelf::kept`), hand in a stored one (`shelf::offer`) and empty the shelf (`shelf::clear`) | Upstream keeps a descriptor inside one connection record, and records are never shared when a discovery key is used (`HsClientSecretKeys` compares by pointer, and arti-client builds a new one per connection). Every connection fetched the descriptor again: 5 to 50 s on a slow day, against 2 to 4 s without the fetch (measured 2026-11-15/16) |
| `src/connect.rs`, `descriptor_ensure`, `kept_descriptor` | With no descriptor in the record, the kept text is tried before the network. It is parsed and checked by the same code as a fetched one (`descriptor_read`, split from `descriptor_fetch_attempt`); one that fails the checks leaves the shelf. A fetched descriptor that is stored in the record goes on the shelf | As above |
| `src/connect.rs`, `connect`, `intro_rend_connect` | With a kept descriptor, the attempts end once as many INTRODUCE NACKs came back as there are introduction points (upstream goes round them twice). After a failure with a kept descriptor, one fetch follows, rate-limited per service (`shelf::check_due`: 30 s after the first failure since a connection, then after 1 min, 2 min and so on up to 8 min); the connection is tried again only if the fetch brought a newer revision. The old text stays on the shelf otherwise | A kept descriptor can be out of date (the service changed its introduction points), or the service is down and will come back at the same points. Upstream fetches again only after an INTRODUCE NACK, and tries every introduction point first. A fetch takes 10 to 20 s on a slow day, and no attempt runs meanwhile: fetching after every failure left a peer that came back waiting, and so did fetching at the first failure: the peer was back 1 s after it, and the fetch held the next attempt for 15 s (measured on devices, 2026-11-16) |
| `src/connect.rs`, `rend_wait`, `complete_rendezvous` | The wait for the service at the rendezvous point is at most 10 s (`REND_WAIT`) | An introduction point acknowledges an introduction that never reaches the service while it still holds the circuit of a service that went away. Upstream then waits its full estimate (three circuit builds by the service: 16 to 32 s measured) before it tries again. A peer that had just come back waited that long for a connection that took 2 s at the next try (devices, 2026-11-16). Letting the wait grow with the failures (tried first) did the same. The 52 waits that ended well took 0.6 to 7.5 s. A service slower than 10 s is not reached: to be checked with bridges |
| `src/keys.rs`, `HsClientSecretKeys` (`PartialEq`, `Hash`) | Discovery keys are compared by value (the key types compare in constant time); nothing of them is hashed | Upstream compares pointers, and arti-client loads the key anew for every connection, so each connection had a record of its own: no attempt in progress was joined, no circuit shared, no experience with introduction points remembered. A caller that gave up after 60 s left an attempt behind that got its circuit 2.8 s later, unused (devices, 2026-11-16) |
| `src/shelf.rs` (`circuit_made`, `circuit_is_young`), `src/state.rs` | An open circuit is handed to another connection only for 20 s after it was made (`CIRCUIT_SHARE`), and not after the application reported a failed connection over it (`shelf::circuit_failed`, public); then a new one is made | With records shared, upstream would reuse an open circuit for as long as it looks open. A service that went away without closing it (a phone that lost its network) leaves such a circuit, and every new connection would wait on it |
| `src/shelf.rs` (`forget`, public) | Drops what the shelf keeps for one service: the kept text, the pauses and the age of its circuit | A service checks that a caller new to it gets through by dialing itself. With the kept text and a young circuit, that dial would prove neither the descriptor at the HsDirs nor the introduction points |
| `src/connect.rs`, `descriptor_fetch_attempt` loop | One debug line with every cause of a failed descriptor fetch | Upstream's line prints the first cause only ("circuit failed") |
| `src/connect.rs`, `exchange_introduce` | Obtaining the circuit to an introduction point is given up after 12 s (`INTRO_CIRC_WAIT`), and the next point is tried | Upstream waits for as long as the circuit manager takes. Measured 2026-11-16 on the Tor network: 40 s for one introduction point, then 1 s through the next. No test of its own: the mock in this crate answers at once |
| `src/connect.rs`, `connect`, `kept_descriptor` | Two log lines at info level: a kept descriptor is used; it led nowhere | To see on a test device which way a connection went. Builds for others carry no logger |
| `src/connect.rs`, `HsDescForTp`, `DescOrigin` | One field: whether the record fetched the descriptor or took it from the shelf. `descriptor_ensure` returns it with the descriptor | For the two rows above |

Known limits: the 20 s for sharing an open circuit are counted per service, not per connection record, so with two records for one service (two keys, or two isolation groups) a new circuit of one makes the old circuit of the other count as young; this application has one record per service, except at public mailboxes, where every lane of `sc-tor`'s `dial_apart` is an isolation group with a record of its own. The hold of a first upload in tor-hsservice looks at uploads that were started, not at ones that succeeded.

Trade-off of the shelf: the texts stay in memory until `shelf::clear`, and
the shelf is shared by every client in the process, across isolation
groups. This application has one identity per process and clears the shelf
when its Tor client stops.

Tests of this crate do not run with the workspace. From this folder:
`cargo test --lib` (the workspace excludes `vendor`).

Trade-off of the parallel fetch, noted upstream where the sequential fetch is kept: asking
several HsDirs at once tells more of them that someone looks for this
service, and makes the fetch a little easier to recognise in traffic.
