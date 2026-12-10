# Licences of the dictionary data

The compiled dictionary (`build/ime/sc-ime.dict`, made by
`tools/build-ime-dict.sh`) is derived from the Mozc open-source dictionary,
`src/data/dictionary_oss` and `src/data/rules` of
<https://github.com/google/mozc> at tag 3.35.6354
(commit `0136c35782536cb43d710575c311cd4185982738`).

Every app that bundles the dictionary must show both files below in its
licence screen, unchanged.

| File | Covers | Terms |
|---|---|---|
| `mozc-LICENSE.txt` | Mozc (Google): word costs, connection costs, rule files | BSD 3-Clause: keep the copyright notice, the conditions and the disclaimer in the documentation shipped with binaries |
| `mozc-LICENSE.txt`, `mozc-dictionary_oss-README.txt` | IPAdic (NAIST, entries from ICOT Free Software): most of the vocabulary | Free use and redistribution, modified or not; every copy carries the NAIST notice and the ICOT "NO WARRANTY" text |
| same | Okinawa dictionary: named entities | Public domain |

Both files are verbatim copies from the commit above (`LICENSE` and
`src/data/dictionary_oss/README.txt`).

---

# 辞書データのライセンス

コンパイル済みの辞書（`tools/build-ime-dict.sh` が作る `build/ime/sc-ime.dict`）は、
Mozc のオープンソース辞書（<https://github.com/google/mozc> のタグ 3.35.6354、
コミット `0136c35782536cb43d710575c311cd4185982738` の `src/data/dictionary_oss` と
`src/data/rules`）から作る。

辞書を同梱するアプリは、下の 2 つのファイルを、変更せずにライセンス画面に表示する。

| ファイル | 対象 | 条件 |
|---|---|---|
| `mozc-LICENSE.txt` | Mozc（Google）: 語のコスト、接続コスト、規則ファイル | 修正 BSD（3 条項）。バイナリに付ける文書に、著作権表示・条件・免責を載せる |
| `mozc-LICENSE.txt`、`mozc-dictionary_oss-README.txt` | IPAdic（NAIST。ICOT Free Software 由来の語を含む）: 語彙の大半 | 改変の有無を問わず、利用と再配布は自由。全ての複製に NAIST の表示と ICOT の「NO WARRANTY」を付ける |
| 同上 | 沖縄辞書: 固有名詞 | パブリックドメイン |

2 つのファイルは、上のコミットの `LICENSE` と
`src/data/dictionary_oss/README.txt` をそのまま写したもの。
