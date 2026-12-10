#!/bin/sh
# Builds the shim and WORLD with AddressSanitizer and UBSan and runs fuzz.cpp.
# Takes about 15 minutes; prints "findings 0" when clean.
# 橋渡しと WORLD を AddressSanitizer・UBSan 付きでビルドし、fuzz.cpp を動かす。
# 15 分ほどかかる。問題がなければ "findings 0" と出る。
set -eu

HERE=$(cd "$(dirname "$0")" && pwd)
WORLD="$HERE/../vendor/World/src"
OUT="$HERE/../../../../build/voice/sanitize"
mkdir -p "$OUT"

clang++ -O1 -g -std=c++11 -fsanitize=address,undefined -fno-sanitize-recover=all \
    -fno-omit-frame-pointer -I"$WORLD" -o "$OUT/fuzz" \
    "$HERE/fuzz.cpp" "$HERE/../shim/shim.cpp" "$WORLD"/*.cpp

"$OUT/fuzz"
