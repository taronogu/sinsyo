# SINSYO

A messenger without accounts: no phone number, no e-mail address, and no
central server that knows who talks to whom. The name is the Japanese word
信書 (sinsyo), a sealed letter.

- Messages go from device to device over Tor onion services, end-to-end
  encrypted. Each contact gets an onion address of its own.
- Contacts are added in person over Bluetooth, by an invitation and a
  passphrase sent apart, or by introduction from a shared contact.
- A mailbox keeps messages for a device that is away and cannot read them: a
  spare phone, the PC app SINSYO Keeper, or a public mailbox.
- LOCAL mode carries messages over Bluetooth alone.

Product page, privacy policy and support:
<https://taronogu.com/apps/sinsyo/>.

The protocol is written down in
[docs/protocol-spec-v0.1.md](docs/protocol-spec-v0.1.md) (Japanese).

| Path | What it holds |
|---|---|
| `core/` | Rust workspace shared by every app ([core/README.md](core/README.md)) |
| `android/` | Android app (Kotlin, Compose) |
| `ios/` | iPhone app (Swift, SwiftUI), its UI tests, a mock app with made-up data |
| `l10n/en.tsv` | English wording of the phone apps. The Japanese is in the code |
| `tools/` | Build scripts, generators, test drivers |
| `mock-app/tools/` | Icons and the lock-screen drawing that `tools/gen-ui-assets.py` reads |

## Building

The scripts run on macOS (Apple silicon). Versions they were last run with:

| Tool | Version |
|---|---|
| Rust (rustup) | 1.100.0, set by `core/rust-toolchain.toml` |
| Go | 1.26.0 |
| JDK | 17 (`JAVA_HOME`) |
| Android SDK, NDK | platform 36, NDK 28.2.13676358 (`ANDROID_NDK_HOME`) |
| cargo-ndk | 4.1.2 |
| Xcode, xcodegen | 27.2, 2.44.1 |
| zig, cargo-zigbuild | 0.17.1, 0.24.1 (SINSYO Keeper for Windows and Linux) |
| Python | 3.14 |

Third-party sources are fetched at build time at pinned versions
([NOTICE.md](NOTICE.md)).

### Android

    tools/build-pt.sh          # bridge helper (lyrebird)
    tools/build-android.sh     # core, bindings, dictionary, licence list, APK

The SDK is found through `ANDROID_HOME` or `android/local.properties`. The
APK is `android/app/build/outputs/apk/debug/app-debug.apk`.

### iPhone

    rustup target add aarch64-apple-ios aarch64-apple-ios-sim
    tools/build-pt-ios.sh                          # bridge library (IPtProxy)
    SC_TEAM_ID=<Apple team ID> tools/build-ios.sh  # device
    tools/build-ios.sh simulator

The bundle identifiers in `ios/project.yml` belong to the published app. Put
your own there to sign with your own account.

### SINSYO Keeper (PC mailbox)

    tools/build-mailbox-app.sh mac        # or: windows, linux

The output is under `build/mailbox-app/`; the macOS app holds both CPU
types. The same mailbox without a window:
`cargo build --release -p sc-mailboxd` in `core/`.

`tools/package-mailbox-app.sh windows|linux|mac` packs a build into the file
offered for download (`build/mailbox-app/dist/`). The macOS one is signed
with a Developer ID and notarised; the script names the variables it reads.

### Builds for others

`SC_RELEASE=1` before either phone script leaves out the diagnostics and the
hooks for automated tests. `tools/check-release.sh <apk, ipa, app or folder>`
then looks inside the result for what must not ship: the builder's home
folder, the diagnostics, the hooks.

The packages for the stores, built that way, checked and signed:

    SC_TEAM_ID=<team> tools/build-ios.sh store        # build/release/ios/*.ipa
    SC_UPLOAD_KEYS=<file> tools/build-android.sh store  # android/app/build/outputs/bundle/release

The iPhone one signs with Xcode's account, or with an App Store Connect API
key given as `SC_ASC_KEY` (the `.p8` file), `SC_ASC_KEY_ID` and
`SC_ASC_ISSUER`. `SC_UPLOAD_KEYS` names a properties file holding `storeFile`,
`storePassword`, `keyAlias` and `keyPassword` of your upload key.

### Tests

    cd core && cargo test --workspace && cargo clippy --workspace -- -D warnings
    python3 tools/check-l10n.py

## Licence

Copyright (C) 2026 TARONOGU LAB.

This program is free software: you can redistribute it and/or modify it under
the terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version.

This program is distributed in the hope that it will be useful, but WITHOUT
ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
FOR A PARTICULAR PURPOSE. See [LICENSE](LICENSE).

Third-party material in this tree keeps its own terms: [NOTICE.md](NOTICE.md).
The apps show the licence texts of everything they link (help, last page).

---

## 日本語

アカウントのないメッセンジャー。電話番号もメールアドレスも要らず、誰と誰が話しているかを
知る中央のサーバーがない。名前の由来は「信書」。

- 仕様: [docs/protocol-spec-v0.1.md](docs/protocol-spec-v0.1.md)
- ビルド: 上の「Building」のとおり。macOS（Apple シリコン）で動かす
- ライセンス: GPL-3.0-or-later（[LICENSE](LICENSE)）。同梱する第三者の素材は
  [NOTICE.md](NOTICE.md)
