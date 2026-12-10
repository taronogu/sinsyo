#!/bin/sh
# Builds the bridge helper program (lyrebird, which speaks both obfs4 and
# Snowflake) from a pinned upstream source: for Android into the app's native
# library folder, and for this machine into build/pt-host for the tests.
# 偽装ブリッジ用のプログラム（lyrebird。obfs4 と Snowflake の両方を話す）を、版を固定した
# 上流のソースからビルドする。Android 用はアプリのネイティブライブラリのフォルダーへ、
# この PC 用は試験のために build/pt-host へ置く。
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
UPSTREAM=https://gitlab.torproject.org/tpo/anti-censorship/pluggable-transports
NDK="${ANDROID_NDK_HOME:-$HOME/Library/Android/sdk/ndk/28.2.13676358}"
# Android runs a helper only from the native library folder, and only files
# named lib*.so are unpacked there.
# Android がプログラムを実行できるのはネイティブライブラリのフォルダーだけで、
# そこに展開されるのは lib*.so という名前のファイルだけ。
JNI="$ROOT/android/app/src/main/jniLibs/arm64-v8a"
HOST="$ROOT/build/pt-host"
SRC="$ROOT/build/pt-src"

# name, tag, commit the tag must point at, package to build
# 名前、タグ、タグが指すはずのコミット、ビルドするパッケージ
fetch() {
    name=$1
    tag=$2
    commit=$3

    if [ ! -d "$SRC/$name" ]; then
        git clone -q --depth 1 --branch "$tag" "$UPSTREAM/$name.git" "$SRC/$name"
    fi
    found=$(git -C "$SRC/$name" rev-parse HEAD)
    if [ "$found" != "$commit" ]; then
        echo "$name: expected $commit, found $found" >&2
        exit 1
    fi
}

build() {
    name=$1
    package=$2
    out=$3

    cd "$SRC/$name"
    go build -trimpath -ldflags "-s -w" -o "$HOST/$out" "$package"
    # cgo, so that names are resolved by Android's own resolver.
    # cgo を使う。名前の解決を Android の仕組みに任せるため。
    # checklinkname=0: a dependency (anet) reaches into Go's net package to
    # list network interfaces, which Android 11+ forbids the usual way.
    # checklinkname=0: 依存先（anet）が、Go の net の内部を参照する。Android 11 以降では
    # 通常の方法でネットワークの一覧を取れないため。
    GOOS=android GOARCH=arm64 CGO_ENABLED=1 \
        CC="$NDK/toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android31-clang" \
        go build -trimpath -buildmode=pie -ldflags "-s -w -checklinkname=0" \
        -o "$JNI/lib$out.so" "$package"
}

mkdir -p "$SRC" "$HOST" "$JNI"
fetch lyrebird lyrebird-0.8.1 0b10edbb61e0ca6fb70c7d57aeaabf315f1fade1
build lyrebird ./cmd/lyrebird lyrebird
ls -la "$HOST" "$JNI"
