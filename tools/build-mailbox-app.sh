#!/bin/sh
# Builds the PC mailbox app (core/sc-mailbox-app) with the bridge helper
# (lyrebird, from the same pinned source as tools/build-pt.sh) beside it:
#   mac      build/mailbox-app/mac/SINSYO Keeper.app (universal, ad-hoc signed)
#   windows  build/mailbox-app/windows/                  (x86_64, cross-compiled)
#   linux    build/mailbox-app/linux-x86_64/, linux-aarch64/
# Needs: the Rust toolchain of core/rust-toolchain.toml, Go; for windows and
# linux also zig and cargo-zigbuild.
# PC の預かり専用アプリを、偽装ブリッジ用のプログラム（lyrebird。tools/build-pt.sh と同じ、
# 版を固定したソース）と一緒にビルドする。macOS は両 CPU 用の .app（署名はアドホック）、
# Windows と Linux はクロスコンパイル。
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# The Rust sources; another checkout can be named while this one is mid-edit.
# Rust のソース。この作業ツリーが編集の途中のときは、別の場所を指定できる。
CORE="${SC_CORE:-$ROOT/core}"
CRATE="$CORE/sc-mailbox-app"
OUT="$ROOT/build/mailbox-app"
SRC="$ROOT/build/pt-src"
UPSTREAM=https://gitlab.torproject.org/tpo/anti-censorship/pluggable-transports
LYREBIRD_TAG=lyrebird-0.8.1
LYREBIRD_COMMIT=0b10edbb61e0ca6fb70c7d57aeaabf315f1fade1
APP_NAME="SINSYO Keeper"
BUNDLE_ID=app.sc.term.mailbox
BIN=sc-mailbox-app
ICON_FILE=icon.icns
# glibc of the oldest systems served: the test servers, and the Raspberry Pi.
# 対象のうち最も古い glibc。試験用サーバーと Raspberry Pi。
GLIBC_X86_64=2.34
GLIBC_AARCH64=2.36

. "$ROOT/tools/build-paths.sh"
export CARGO_TARGET_DIR="$OUT/target"
# Symbols are of no use to users and triple the size.
# シンボルは利用者に不要で、大きさが 3 倍になる。
export CARGO_PROFILE_RELEASE_STRIP=symbols

fetch_lyrebird() {
    if [ ! -d "$SRC/lyrebird" ]; then
        mkdir -p "$SRC"
        git clone -q --depth 1 --branch "$LYREBIRD_TAG" "$UPSTREAM/lyrebird.git" "$SRC/lyrebird"
    fi
    found=$(git -C "$SRC/lyrebird" rev-parse HEAD)
    if [ "$found" != "$LYREBIRD_COMMIT" ]; then
        echo "lyrebird: expected $LYREBIRD_COMMIT, found $found" >&2
        exit 1
    fi
}

# GOOS, GOARCH, output file, extra linker flags. Pure Go, so it cross-compiles
# without a C toolchain.
# GOOS、GOARCH、出力先、追加のリンカーの指定。Go だけで書かれているので、C のツールなしで
# クロスコンパイルできる。
helper() {
    (cd "$SRC/lyrebird" && GOOS=$1 GOARCH=$2 CGO_ENABLED=0 \
        go build -trimpath -ldflags "-s -w ${4:-}" -o "$3" ./cmd/lyrebird)
}

# cargo subcommand, then its arguments. Run from the sources so that their
# rust-toolchain.toml picks the compiler.
# cargo のサブコマンドと引数。ソースの場所で実行し、rust-toolchain.toml でコンパイラを選ぶ。
build() {
    (cd "$CORE" && RUSTFLAGS="$SC_RUSTFLAGS" CFLAGS="$SC_CFLAGS" CXXFLAGS="$SC_CFLAGS" \
        cargo "$@" --release --manifest-path "$CRATE/Cargo.toml" --bin "$BIN")
}

# Folder, then the product's name in tools/collect-licenses.py. What must
# travel with the binaries: this app's licence, the font's, lyrebird's, and
# those of every linked Rust crate and Go module.
# フォルダー、tools/collect-licenses.py での配布物の名前。実行ファイルと一緒に配るもの。
# このアプリ、フォント、lyrebird、リンクする全ての Rust と Go の部品のライセンス。
licenses() {
    mkdir -p "$1/lyrebird"
    cp "$ROOT/LICENSE" "$1/LICENSE"
    cp "$CRATE"/licenses/* "$1/"
    cp "$SRC/lyrebird/LICENSE" "$SRC/lyrebird/LICENSE-GPL3.txt" "$1/lyrebird/"
    python3 "$ROOT/tools/collect-licenses.py" "$2" "$1/THIRD-PARTY-LICENSES.txt"
}

# Output file. The sizes macOS asks for, from the drawing of tools/make-icon.py.
# 出力先。macOS が求める各サイズを、tools/make-icon.py の絵から作る。
mac_icon() {
    set="$OUT/icon.iconset"

    rm -rf "$set"
    mkdir -p "$set"
    for size in 16 32 128 256 512; do
        sips -z "$size" "$size" "$CRATE/assets/icon-mac.png" --out "$set/icon_${size}x${size}.png" > /dev/null
        sips -z $((size * 2)) $((size * 2)) "$CRATE/assets/icon-mac.png" --out "$set/icon_${size}x${size}@2x.png" > /dev/null
    done
    iconutil -c icns "$set" -o "$1"
}

build_mac() {
    app="$OUT/mac/$APP_NAME.app"
    # The crate takes its version from the workspace.
    # クレートの版は、ワークスペースから引き継ぐ。
    version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)".*/\1/p' "$CORE/Cargo.toml")
    if [ -z "$version" ]; then
        echo "version: none in $CORE/Cargo.toml" >&2
        exit 1
    fi

    # Both CPUs in one file, so that one download serves every Mac.
    # 両 CPU を 1 つのファイルに入れる。どの Mac でも同じ配布物で動く。
    (cd "$CORE" && rustup target add aarch64-apple-darwin x86_64-apple-darwin)
    # A library found on this Mac would be linked by its path here, and the
    # app would not start on another Mac.
    # この Mac にあるライブラリーを使うと、その場所ごとリンクされ、他の Mac で起動しない。
    export LZMA_API_STATIC=1
    build build --target aarch64-apple-darwin
    build build --target x86_64-apple-darwin
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    lipo -create -output "$app/Contents/MacOS/$BIN" \
        "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/$BIN" \
        "$CARGO_TARGET_DIR/x86_64-apple-darwin/release/$BIN"
    foreign=$(otool -arch all -L "$app/Contents/MacOS/$BIN" | awk -F'\t' 'NF > 1 && $2 !~ "^(/System/|/usr/lib/)" { print $2 }')
    if [ -n "$foreign" ]; then
        echo "libraries that are not part of macOS: $foreign" >&2
        exit 1
    fi
    helper darwin arm64 "$OUT/lyrebird-arm64"
    helper darwin amd64 "$OUT/lyrebird-amd64"
    lipo -create -output "$app/Contents/MacOS/lyrebird" "$OUT/lyrebird-arm64" "$OUT/lyrebird-amd64"
    rm "$OUT/lyrebird-arm64" "$OUT/lyrebird-amd64"
    licenses "$app/Contents/Resources/licenses" mac
    mac_icon "$app/Contents/Resources/$ICON_FILE"
    cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>$APP_NAME</string>
    <key>CFBundleDisplayName</key>
    <string>$APP_NAME</string>
    <key>CFBundleIdentifier</key>
    <string>$BUNDLE_ID</string>
    <key>CFBundleIconFile</key>
    <string>$ICON_FILE</string>
    <key>CFBundleExecutable</key>
    <string>$BIN</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSMinimumSystemVersion</key>
    <string>11.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF

    # Ad-hoc only: which Apple account signs a release is not decided yet.
    # アドホック署名だけ。配布用にどの Apple アカウントで署名するかは未定。
    codesign --force --sign - "$app/Contents/MacOS/lyrebird"
    codesign --force --sign - "$app"
    ls -la "$app/Contents/MacOS"
}

build_windows() {
    dest="$OUT/windows"

    rustup target add x86_64-pc-windows-gnu
    build zigbuild --target x86_64-pc-windows-gnu
    mkdir -p "$dest"
    cp "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/release/$BIN.exe" "$dest/"
    # As a console program, Windows would open a console window for it
    # beside the app, which has none of its own.
    # コンソール用のプログラムのままだと、コンソールを持たないアプリの横に、Windows が
    # コンソールのウィンドウを開く。
    helper windows amd64 "$dest/lyrebird.exe" -H=windowsgui
    licenses "$dest/licenses" windows
    ls -la "$dest"
}

# Rust architecture, Go architecture, glibc version.
# Rust でのアーキテクチャ名、Go での名前、glibc の版。
build_linux_for() {
    dest="$OUT/linux-$1"

    rustup target add "$1-unknown-linux-gnu"
    build zigbuild --target "$1-unknown-linux-gnu.$3"
    mkdir -p "$dest"
    cp "$CARGO_TARGET_DIR/$1-unknown-linux-gnu/release/$BIN" "$dest/"
    helper linux "$2" "$dest/lyrebird"
    licenses "$dest/licenses" "linux-$1"
    ls -la "$dest"
}

build_linux() {
    build_linux_for x86_64 amd64 "$GLIBC_X86_64"
    build_linux_for aarch64 arm64 "$GLIBC_AARCH64"
}

fetch_lyrebird
case "${1:-mac}" in
    mac) build_mac ;;
    windows) build_windows ;;
    linux) build_linux ;;
    *)
        echo "usage: $0 [mac|windows|linux]" >&2
        exit 1
        ;;
esac
