#!/bin/sh
# Builds the kana-kanji dictionary of the in-app keyboard (core/sc-ime) from
# the Mozc open-source dictionary at a pinned commit, into build/ime/. The
# apps bundle the result as an asset; the licence notices that go with it are
# in core/sc-ime/licenses/.
# アプリ内キーボードのかな漢字変換辞書を、版を固定した Mozc のオープンソース辞書から
# build/ime/ に作る。アプリは出来たファイルを同梱する。一緒に表示するライセンスは
# core/sc-ime/licenses/ にある。
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$HOME/.cargo/bin:$PATH"
# Tag 3.35.6354 of github.com/google/mozc. タグ 3.35.6354。
COMMIT=0136c35782536cb43d710575c311cd4185982738
UPSTREAM=https://raw.githubusercontent.com/google/mozc/$COMMIT/src/data
OUT="$ROOT/build/ime"
SRC="$OUT/mozc-$COMMIT"
DICT="$OUT/sc-ime.dict"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# SHA-256 the file must have, path under src/data
# ファイルが持つべき SHA-256、src/data からのパス
fetch() {
    sum=$1
    file=$2

    if [ ! -f "$SRC/$file" ]; then
        mkdir -p "$(dirname "$SRC/$file")"
        curl -fsSL -o "$SRC/$file.part" "$UPSTREAM/$file"
        mv "$SRC/$file.part" "$SRC/$file"
    fi
    found=$(sha256 "$SRC/$file")
    if [ "$found" != "$sum" ]; then
        echo "$file: expected $sum, found $found" >&2
        exit 1
    fi
}

fetch 07a05a268c3783b7e02b36e4aa591555a2dd19a1f3c93891576740761c154f2d dictionary_oss/id.def
fetch 68823a1f6617372ccb89afdbcb334d7a0bcfa82c9c5dda03fc1f80f1cab5c48e dictionary_oss/connection_single_column.txt
fetch 9e07ce292932c4fff327ed8cb06274c09acca556bd8bdf7c7ef1f6173eae3b61 dictionary_oss/dictionary00.txt
fetch 836fd5fd8399510de0d8ef7b33be913cca6bbaee7b712cc8045fba03f4c75a89 dictionary_oss/dictionary01.txt
fetch 93943858d0cfd092b849a78def6901eaf228177e1ac5663544e865a3a1e45a9e dictionary_oss/dictionary02.txt
fetch cb9f1b0b4a7550d682d86244a021cd17e0b15366328819e69135b5f183a1a24b dictionary_oss/dictionary03.txt
fetch 9fdc4e3948d03463de13ab5782adffbc11dd06e934cb80138c5920029cd3d2f6 dictionary_oss/dictionary04.txt
fetch 199e3b0f050b691823ae7ba943090d437f51af6436b27c5f3dc69cafa12000e4 dictionary_oss/dictionary05.txt
fetch b95b14f7770ae2a824bc8e9fad8b03c1bc45c504f93a36554b8b56daa0368d2a dictionary_oss/dictionary06.txt
fetch 7f53649b529d4c8c495d3a8dd9c4d489dfe7696080f7423107ff01331174be48 dictionary_oss/dictionary07.txt
fetch 50a31bb5fc1646721b00be371a5695dffab1292bda143e1e59cc70cbbdd8643f dictionary_oss/dictionary08.txt
fetch 4e5fcd4cbfbf11395166a37b506f547fc54d20edc0884f5184ecd3fc705f0d9a dictionary_oss/dictionary09.txt
fetch faf14ec987a12e36c796b35b4f84e210c6a780f5ae52bddc7f80accc58861b21 rules/segmenter.def
fetch 006b8f2c18e112e00be6038110a44f490411ae29926810f40b27a57cfb1696a3 rules/boundary.def

# From core/, so the pinned Rust toolchain is used.
# 版を固定した Rust を使うため、core/ から実行する。
cd "$ROOT/core"
CARGO_TARGET_DIR="$OUT/target" cargo run --release --quiet \
    --manifest-path sc-ime/Cargo.toml --bin sc-ime-dict -- \
    "$SRC/dictionary_oss" "$SRC/rules" "$DICT"
echo "sha256 $(sha256 "$DICT")"
