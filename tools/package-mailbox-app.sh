#!/bin/sh
# Packs what tools/build-mailbox-app.sh built into the files people download,
# under build/mailbox-app/dist/:
#   windows  SINSYO-Keeper-<version>-windows-x64.zip
#   linux    SINSYO-Keeper-<version>-linux-x86_64.tar.gz, -linux-aarch64.tar.gz
#   mac      SINSYO-Keeper-<version>-mac.dmg, signed and notarised. Needs
#            SC_MAC_IDENTITY (a "Developer ID Application: ..." identity) and
#            SC_NOTARY_KEY, SC_NOTARY_KEY_ID, SC_NOTARY_ISSUER (an App Store
#            Connect API key file, its ID and its issuer).
# tools/build-mailbox-app.sh の出力を、配布するファイルにまとめる。macOS は Developer ID
# で署名し、公証を受ける（署名の名義と、App Store Connect の API キーを環境変数で渡す）。
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
BUILT="$ROOT/build/mailbox-app"
DIST="$BUILT/dist"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
APP_NAME="SINSYO Keeper"
VERSION=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)".*/\1/p' "$ROOT/core/Cargo.toml")
if [ -z "$VERSION" ]; then
    echo "version: none in core/Cargo.toml" >&2
    exit 1
fi
# Major.minor only, as the app shows it. アプリの表示と同じく、上 2 桁だけ。
VERSION=${VERSION%.*}
BASE="SINSYO-Keeper-$VERSION"
# macOS would add its own attribute files to an archive.
# macOS が、属性のファイルを書庫に足さないようにする。
export COPYFILE_DISABLE=1

mkdir -p "$DIST"

pack_windows() {
    mkdir "$WORK/$APP_NAME"
    cp -R "$BUILT/windows/." "$WORK/$APP_NAME/"
    rm -f "$DIST/$BASE-windows-x64.zip"
    (cd "$WORK" && zip -q -r -X "$DIST/$BASE-windows-x64.zip" "$APP_NAME")
}

# Architecture, as in the folder's name. フォルダー名にあるアーキテクチャ。
pack_linux_for() {
    folder="sinsyo-keeper-$VERSION-linux-$1"

    mkdir "$WORK/$folder"
    cp -R "$BUILT/linux-$1/." "$WORK/$folder/"
    tar -C "$WORK" -czf "$DIST/$BASE-linux-$1.tar.gz" "$folder"
}

pack_mac() {
    app="$BUILT/mac/$APP_NAME.app"
    dmg="$DIST/$BASE-mac.dmg"

    # The hardened runtime and a timestamp are what notarisation asks for.
    # 公証には、強化ランタイムとタイムスタンプが要る。
    codesign --force --options runtime --timestamp --sign "$SC_MAC_IDENTITY" "$app/Contents/MacOS/lyrebird"
    codesign --force --options runtime --timestamp --sign "$SC_MAC_IDENTITY" "$app"
    mkdir "$WORK/dmg"
    cp -R "$app" "$WORK/dmg/"
    ln -s /Applications "$WORK/dmg/Applications"
    rm -f "$dmg"
    hdiutil create -quiet -volname "$APP_NAME" -srcfolder "$WORK/dmg" -format UDZO "$dmg"
    codesign --force --timestamp --sign "$SC_MAC_IDENTITY" "$dmg"
    xcrun notarytool submit "$dmg" --wait \
        --key "$SC_NOTARY_KEY" --key-id "$SC_NOTARY_KEY_ID" --issuer "$SC_NOTARY_ISSUER"
    xcrun stapler staple "$dmg"
}

case "${1:-}" in
    windows) pack_windows ;;
    linux)
        pack_linux_for x86_64
        pack_linux_for aarch64
        ;;
    mac) pack_mac ;;
    *)
        echo "usage: $0 windows|linux|mac" >&2
        exit 1
        ;;
esac
ls -la "$DIST"
