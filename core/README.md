# core

Rust workspace shared by the Android app, the iOS app and the PC mailbox app.
Spec: `../docs/protocol-spec-v0.1.md`.

```
 sc-ffi ─▶ sc-engine ─┬─▶ sc-kx ──────┐
 sc-mailboxd ─────────┤   sc-ratchet  │
 sc-e2e (tests) ──────┤   sc-mailbox ─┤
                      ├─▶ sc-store    ├─▶ sc-proto ─▶ sc-crypto
                      └─▶ sc-tor ─────┘
```

`sc-engine` is the only crate the apps call. `sc-crypto` is the foundation:
every crate may call it.

    cargo test --workspace
    cargo clippy --workspace -- -D warnings
