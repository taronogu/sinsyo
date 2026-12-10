# Changes to sysinfo 0.38.4

This is the crate as published on crates.io (MIT), with the change below.
Arti's tor-memquota asks it for the amount of memory. Drop this copy once
tor-memquota uses a sysinfo version that builds for iOS.

crates.io で公開されている版（MIT）に、下の変更を入れたもの。Arti の tor-memquota が
メモリーの量を調べるのに使う。tor-memquota が iOS でビルドできる版の sysinfo を使う
ようになったら、この写しをやめる。

| File | Change | Why |
|---|---|---|
| `src/unix/apple/process.rs`, `open_files` | On iOS it returns `None` | It calls `proc_pidinfo`, which libc 0.2.191 declares for macOS only, so the crate did not compile for `aarch64-apple-ios` with the `system` feature |
