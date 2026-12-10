# Notices

SINSYO and SINSYO Keeper<br>
Copyright (C) 2026 TARONOGU LAB.<br>
GPL-3.0-or-later ([LICENSE](LICENSE))

This covers everything in the tree that is not listed below.
下の表にないものは、全てこの表示とライセンスに従う。

## Third-party material in this tree

このツリーに入っている第三者の素材。

| Material | Where | Licence (text) | Origin |
|---|---|---|---|
| M PLUS 1 Code, variable font | `ios/Resources/MPLUS1Code.ttf`, `android/app/src/main/res/font/mplus1code.ttf` | SIL OFL 1.1 (`core/sc-mailbox-app/licenses/MPLUS1Code-OFL.txt`) | `github.com/coz-m/MPLUS_FONTS`, commit `df557b48f39b5ea15fb4ac958a65b1d56273982e`, `fonts/MPLUS1Code/variable/MPLUS1Code[wght].ttf`. Unmodified |
| M PLUS 1 Code Regular | `core/sc-mailbox-app/assets/MPLUS1Code-Regular.ttf` | same | same commit, `fonts/MPLUS1Code/ttf/MPLUS1Code-Regular.ttf`. Unmodified |
| Lucide icons (17) | `mock-app/tools/icons/lucide-*.svg`; redrawn by `tools/gen-ui-assets.py` into `ios/Resources/Icons.xcassets/` and `android/app/src/main/res/drawable/` (all but the three `ic_launcher_*`) | ISC (`mock-app/tools/icons/LICENSE-lucide`) | lucide-static 0.460.0 |
| Key sounds | `ios/Resources/Sounds/*.wav`, `android/app/src/main/res/raw/se_*.wav` | MIT (`tools/licenses/button-sounds-LICENSE.txt`) | `github.com/joshwcomeau/button-sounds`, commit `d503eade86159aae5ed34c2cd8e6d15998129570`, four recordings of `package/audio/`, cut by `tools/make-sounds.py` |
| WORLD vocoder | `core/sc-voice/world-sys/vendor/World/` | Modified BSD, with MIT and Ooura FFT parts (`core/sc-voice/licenses/`) | `github.com/mmorise/World`, commit `c794856b537758a3d300757db2e5e31685a822c2`. Unmodified (`VENDORED.md`) |
| tor-hsservice, tor-hsclient, tor-circmgr, tor-guardmgr 0.48.0 | `core/vendor/` | MIT OR Apache-2.0 (`LICENSE-MIT`, `LICENSE-APACHE` in each) | crates.io; Arti commit `7c038125baef924a4bf287429c192c5af606f79c`. Changed: `CHANGES.md` in each |
| sysinfo 0.38.4 | `core/vendor/sysinfo/` | MIT (`LICENSE`) | crates.io. Changed: `CHANGES.md` |
| Gradle wrapper | `android/gradlew`, `android/gradle/wrapper/` | Apache-2.0 (`tools/licenses/Apache-2.0.txt`) | Gradle 8.9 |
| UniFFI output | `ios/Generated/`, `android/app/src/main/java/uniffi/` | templates under MPL-2.0 (`tools/licenses/MPL-2.0.txt`) | written by uniffi 0.32.2 from `core/sc-ffi` on every build |

## Fetched at build time

ビルドのときに取得するもの。どれも版を固定している。

| What | From | Pinned in |
|---|---|---|
| Rust crates | crates.io | `core/Cargo.lock` |
| lyrebird 0.8.1 (bridge helper) | `gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird` | `tools/build-pt.sh`, `tools/build-mailbox-app.sh` |
| IPtProxy 5.1.0 (bridge library, iPhone) | `github.com/tladesignz/IPtProxy` | `tools/build-pt-ios.sh` |
| Mozc dictionary (in-app keyboard) | `github.com/google/mozc` | `tools/build-ime-dict.sh`; notices in `core/sc-ime/licenses/` |
| Android libraries, Gradle | Google Maven, Maven Central, gradle.org | `android/build.gradle.kts`, `android/app/build.gradle.kts`, `android/gradle/wrapper/gradle-wrapper.properties` |

`tools/collect-licenses.py` gathers the licence texts of everything a build
links. The phone apps show them on the last page of the help; SINSYO Keeper
ships them as `THIRD-PARTY-LICENSES.txt`.

`tools/collect-licenses.py` が、リンクする全ての部品のライセンス文をビルドのときに集める。
スマホのアプリはヘルプの最後のページに表示し、SINSYO Keeper は
`THIRD-PARTY-LICENSES.txt` として添える。
