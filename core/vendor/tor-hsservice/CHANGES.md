# Changes to tor-hsservice 0.48.0

This is the crate as published on crates.io (MIT OR Apache-2.0), with the
changes below. Keep the list complete: it is what must be carried over to
the next Arti version.

crates.io で公開されている版（MIT または Apache-2.0）に、下の変更を入れたもの。Arti の
次の版へ持ち越す内容なので、漏れなく書く。

| File | Change | Why |
|---|---|---|
| `src/publish/backoff.rs` | The debug line for a failed attempt prints the causes of the error, not only its first line | "could not build circuit to HsDir" did not say why |
| `src/ipt_set.rs` (`all_published_before`), `src/publish/reactor.rs` (`FIRST_UPLOAD_HOLD`, `first_upload_can_wait`, one debug line) | The first descriptor upload after a start waits 20 s when a descriptor published earlier and not expired lists every introduction point of the set | A service that restarts with its introduction points kept is reachable through the descriptor already at the HsDirs. Upstream uploads at once, to 16 HsDirs at the same time, while a client that knows the service tries to meet it. On a test phone, starts with many failed uploads were the ones where the meeting and the first exchange took 10 to 60 s (2026-11-16, 40 starts). A new service, or one with a new introduction point, uploads at once as before |
| `src/ipt_set.rs`, `IptInSet::published_until`; `src/ipt_mgr.rs`, `publish_set` | The manager hands the publisher, with each introduction point, the time until which an earlier descriptor lists it | For the row above. The publisher's own record (`last_descriptor_expiry_including_slop`) is emptied by the manager after it has taken the times over, so the publisher found nothing there after a restart |
| `src/ipt_mgr.rs`, `expire_old_expiry_times` | The record of publications keeps the entries that have not expired and drops the expired ones | Upstream does the opposite of what its comment says (`retain(expiry <= now)`). Measured with `timing_after_a_restart` (2026-11-16): without this change the first restart of a service found no record and uploaded at once, the next one found it; with it both found it |
| `src/publish/reactor.rs` (`OTHER_PERIOD_DELAY`, `period_upload_delay`, `upload_all`) | The uploads for a time period other than the current one start 20 s later; the task that waits ends when the reactor shuts down | Clients look at the HsDirs of the current period. Upstream uploads both periods at once: 16 circuits in the seconds in which the first client of a new service arrives. On the test devices the first introduction to a newly published service was lost in 2 of 7 first contacts, while those uploads ran |
