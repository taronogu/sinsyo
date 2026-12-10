# Third-party material shipped with the mailbox app

`tools/build-mailbox-app.sh` copies this folder, the repository `LICENSE` (GPL-3.0-or-later) and
lyrebird's licence files next to the binaries, and writes `THIRD-PARTY-LICENSES.txt` there: the
texts of every linked Rust crate and of lyrebird's Go modules (`tools/collect-licenses.py`).

預かり専用アプリと一緒に配る、第三者の素材。ビルドのスクリプトが、このフォルダー、リポジトリの
`LICENSE`、lyrebird のライセンスを、実行ファイルの隣に置く。リンクする全ての Rust の部品と
lyrebird の Go の部品の文面は、同じ場所の `THIRD-PARTY-LICENSES.txt` に書く。

| Material | Where | Licence | Source |
|---|---|---|---|
| M PLUS 1 Code Regular (font) | `assets/MPLUS1Code-Regular.ttf`, compiled into the program, unmodified | SIL OFL 1.1, `MPLUS1Code-OFL.txt`. No Reserved Font Name | `github.com/coz-m/MPLUS_FONTS`, commit `df557b48f39b5ea15fb4ac958a65b1d56273982e`, `fonts/MPLUS1Code/ttf/MPLUS1Code-Regular.ttf`, SHA-256 `c5b8c7a2dc8fe8430afa741e3525032b4878c77bc1220be5ab22bf6f21ddb405` |
| lyrebird 0.8.1 (bridge helper, separate program) | built by the script from the pinned tag | its own `LICENSE` (BSD-style) and `LICENSE-GPL3.txt`; both are copied at build time | `gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird`, tag `lyrebird-0.8.1`, commit `0b10edbb61e0ca6fb70c7d57aeaabf315f1fade1` |

Rust crates added for this app (all compatible with GPL-3.0-or-later):
`eframe`/`egui` (MIT OR Apache-2.0), `qrcode` (MIT OR Apache-2.0), `winreg` (MIT, Windows only);
for tests only: `rqrr`, `image` (MIT OR Apache-2.0).

Open before a public release: where the source code is offered.

公開の前に残っていること: ソースコードの入手先の表示。
