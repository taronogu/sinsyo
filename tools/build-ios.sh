#!/bin/sh
# Builds the Rust core for iOS, regenerates the Swift bindings and the Xcode
# project, and builds the app for a device.
#   build-ios.sh [device | simulator | store]
# `store` writes the signed IPA for App Store Connect to build/release/ios,
# without the test hooks. It signs with Xcode's account, or with an App Store
# Connect API key when SC_ASC_KEY (the .p8 file), SC_ASC_KEY_ID and
# SC_ASC_ISSUER are set.
# Rust の共通部品を iOS 向けにビルドし、Swift のバインディングと Xcode のプロジェクトを
# 作り直し、アプリをビルドする。`store` は、App Store Connect に出す署名済みの IPA を
# build/release/ios に書く（試験用の仕掛けなし）。署名は Xcode のアカウントか、
# SC_ASC_KEY（.p8）、SC_ASC_KEY_ID、SC_ASC_ISSUER で渡した API キーで行う。
set -eu

KIND=${1:-device}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$HOME/.cargo/bin:$PATH"
case "$KIND" in
    device) TARGET=aarch64-apple-ios; SDK=iphoneos ;;
    simulator) TARGET=aarch64-apple-ios-sim; SDK=iphonesimulator ;;
    store) TARGET=aarch64-apple-ios; SDK=iphoneos; SC_RELEASE=1 ;;
    *) echo "unknown kind: $KIND" >&2; exit 1 ;;
esac

# A device build is signed: ios/project.yml takes the team from SC_TEAM_ID.
# 実機向けは署名する。ios/project.yml が、チームを SC_TEAM_ID から読む。
if [ "$KIND" != simulator ] && [ -z "${SC_TEAM_ID:-}" ]; then
    echo "set SC_TEAM_ID to your Apple developer team ID" >&2
    exit 1
fi

# The C parts of the core are built for the app's oldest iOS (ios/project.yml).
# 共通部品の C の部分を、アプリが対応する最も古い iOS に合わせてビルドする。
export IPHONEOS_DEPLOYMENT_TARGET=17.0

cd "$ROOT/core"
# The app links the core statically; the crate itself asks for a dynamic one.
# アプリは共通部品を静的に組み込む。クレートの指定は動的ライブラリ。
. "$ROOT/tools/build-paths.sh"
RUSTFLAGS="$SC_RUSTFLAGS" CFLAGS="$SC_CFLAGS" CXXFLAGS="$SC_CFLAGS" \
    cargo rustc -q -p sc-ffi --release --target "$TARGET" --crate-type staticlib
# Kept apart from the dynamic library, which the linker would pick first.
# 動的ライブラリと別の場所に置く。同じ場所だと、リンカーが動的なほうを選ぶ。
mkdir -p "$ROOT/ios/build/rust/$TARGET"
cp "target/$TARGET/release/libsc_ffi.a" "$ROOT/ios/build/rust/$TARGET/"
cargo build -q -p sc-ffi
cargo run -q -p sc-ffi --features cli --bin uniffi-bindgen -- generate \
    --library target/debug/libsc_ffi.dylib --language swift --no-format \
    --out-dir "$ROOT/ios/Generated"

# The conversion dictionary for the in-app keyboard, built from pinned source.
# アプリ内キーボードの変換辞書。版を固定したソースから作る。
DICT="$ROOT/build/ime/sc-ime.dict"
if [ ! -f "$DICT" ]; then
    "$ROOT/tools/build-ime-dict.sh"
fi
mkdir -p "$ROOT/ios/Resources"
# Xcode takes a file named .dict for a property list. Xcode は、.dict という名前のファイルを設定ファイルとして扱う。
cp "$DICT" "$ROOT/ios/Resources/sc-ime.bin"
# The bridge library is built apart (tools/build-pt-ios.sh); `SC_PT_IOS` names
# its folder when it is not in this tree.
# ブリッジのライブラリは別にビルドする。このツリーにないときは、`SC_PT_IOS` で場所を渡す。
PT="${SC_PT_IOS:-$ROOT/build/pt-ios}/IPtProxy.xcframework"
if [ ! -d "$PT" ]; then
    echo "$PT is missing: run tools/build-pt-ios.sh" >&2
    exit 1
fi
mkdir -p "$ROOT/ios/build/pt"
rsync -a --delete "$PT" "$ROOT/ios/build/pt/"

cd "$ROOT/ios"
mkdir -p Generated/ffi
mv Generated/sc_ffiFFI.h Generated/ffi/
mv Generated/sc_ffiFFI.modulemap Generated/ffi/module.modulemap

# The hooks for automated tests (codes readable by a UI test, a text field
# on the scan screen, test buttons) are left out of a build for others.
# 自動試験用の仕掛け（UI 試験が読める QR、読取画面の入力欄、試験用のボタン）は、人に渡す
# ビルドには入れない。
HOOKS="SC_TEST_FLAG=SC_TEST"
if [ "${SC_RELEASE:-0}" = 1 ]; then
    HOOKS="SC_TEST_FLAG="
fi

# The licence texts the app shows (help, last page).
# アプリが表示するライセンス文（ヘルプの最後のページ）。
python3 "$ROOT/tools/collect-licenses.py" ios "$ROOT/ios/Generated/licenses"

xcodegen -q

if [ "$KIND" = store ]; then
    OUT="$ROOT/build/release"
    AUTH=""
    if [ -n "${SC_ASC_KEY:-}" ]; then
        AUTH="-authenticationKeyPath $SC_ASC_KEY -authenticationKeyID $SC_ASC_KEY_ID -authenticationKeyIssuerID $SC_ASC_ISSUER"
    fi
    rm -rf "$OUT/SINSYO.xcarchive" "$OUT/ios"
    mkdir -p "$OUT"
    # The team is the builder's own, so the export options are written here.
    # No symbol file: it names the builder's folders.
    # チームはビルドする人のものなので、書き出しの設定はここで作る。
    # シンボルのファイルは入れない（ビルドした人のフォルダーの名前が入る）。
    cat > "$OUT/export.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>method</key><string>app-store-connect</string>
<key>destination</key><string>export</string>
<key>teamID</key><string>$SC_TEAM_ID</string>
<key>signingStyle</key><string>automatic</string>
<key>uploadSymbols</key><false/>
</dict></plist>
PLIST

    # shellcheck disable=SC2086
    xcodebuild -quiet -project ScTerm.xcodeproj -scheme ScTerm -sdk "$SDK" \
        -configuration Release -derivedDataPath build -archivePath "$OUT/SINSYO.xcarchive" \
        -allowProvisioningUpdates $AUTH "$HOOKS" archive
    # shellcheck disable=SC2086
    xcodebuild -quiet -exportArchive -archivePath "$OUT/SINSYO.xcarchive" -exportPath "$OUT/ios" \
        -exportOptionsPlist "$OUT/export.plist" -allowProvisioningUpdates $AUTH
    "$ROOT/tools/check-release.sh" "$OUT"/ios/*.ipa
    ls -la "$OUT"/ios/*.ipa
    exit 0
fi

xcodebuild -quiet -project ScTerm.xcodeproj -scheme ScTerm -sdk "$SDK" \
    -configuration Debug -derivedDataPath build -allowProvisioningUpdates "$HOOKS" build
ls -d "build/Build/Products/Debug-$SDK/ScTerm.app"
