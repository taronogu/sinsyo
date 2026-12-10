# Licences of the code built into sc-voice

Every app that links `sc-voice` must show the files below in its licence
screen, unchanged. All of them are compatible with GPL-3.0-or-later.

| File | Covers | Where it comes from | Terms |
|---|---|---|---|
| `libopus-COPYING.txt` | libopus 1.6.1 (the Opus codec, C) and the `opusic-sys` crate 0.7.7 that bundles and builds it | `opus/COPYING` in the `opusic-sys` crate; the crate's own `LICENSE` is the same text | BSD 3-Clause, plus the royalty-free patent licences listed in the file |
| `opus-rs-LICENSE-MIT.txt` | `opus` crate 0.4.0 (safe Rust API over libopus) | `LICENSE-MIT` in the crate (dual MIT / Apache-2.0; MIT chosen) | MIT |
| `world-LICENSE.txt` | WORLD vocoder (C++), built from `world-sys/vendor/World` | `LICENSE.txt` of <https://github.com/mmorise/World> at commit `c794856b537758a3d300757db2e5e31685a822c2` | Modified BSD (3-Clause) |
| `ooura-fft-NOTICE.txt` | Ooura's FFT routines inside WORLD's `fft.cpp` | <https://www.kurims.kyoto-u.ac.jp/~ooura/fft.html> | Free use, copying, modification and distribution |
| `world-macrodefinitions-MIT.txt` | WORLD's `macrodefinitions.h` | Header of that file | MIT |

`thiserror` and `zeroize` (MIT OR Apache-2.0) are also linked; other crates
of the workspace already use them. `cc` and `cmake` (MIT OR Apache-2.0) only
run at build time and are not part of the binary.

---

# sc-voice に組み込まれるコードのライセンス

`sc-voice` をリンクするアプリは、下のファイルを、変更せずにライセンス画面に表示する。
どれも GPL-3.0-or-later と両立する。

| ファイル | 対象 | 出どころ | 条件 |
|---|---|---|---|
| `libopus-COPYING.txt` | libopus 1.6.1（Opus コーデック、C）と、それを同梱してビルドする `opusic-sys` クレート 0.7.7 | `opusic-sys` クレートの `opus/COPYING`。クレート自身の `LICENSE` も同じ文面 | 修正 BSD（3 条項）と、ファイルに挙げられた無償の特許ライセンス |
| `opus-rs-LICENSE-MIT.txt` | `opus` クレート 0.4.0（libopus の安全な Rust API） | クレートの `LICENSE-MIT`（MIT / Apache-2.0 の選択式。MIT を選んだ） | MIT |
| `world-LICENSE.txt` | WORLD ボコーダ（C++）。`world-sys/vendor/World` からビルドする | <https://github.com/mmorise/World> のコミット `c794856b537758a3d300757db2e5e31685a822c2` の `LICENSE.txt` | 修正 BSD（3 条項） |
| `ooura-fft-NOTICE.txt` | WORLD の `fft.cpp` に含まれる大浦氏の FFT | <https://www.kurims.kyoto-u.ac.jp/~ooura/fft.html> | 利用・複製・改変・配布は自由 |
| `world-macrodefinitions-MIT.txt` | WORLD の `macrodefinitions.h` | そのファイルの冒頭 | MIT |

`thiserror` と `zeroize`（MIT OR Apache-2.0）もリンクされる。ワークスペースの他の
クレートが既に使っている。`cc` と `cmake`（MIT OR Apache-2.0）はビルド時にだけ動き、
バイナリには入らない。
