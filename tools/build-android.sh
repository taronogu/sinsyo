#!/bin/sh
# Builds the Rust core for Android, regenerates the Kotlin bindings, and
# assembles the debug APK. `SC_RELEASE=1` leaves the diagnostics and the test
# hooks out, as a build for others must.
#   build-android.sh [debug | store]
# `store` writes the signed bundle for Google Play and the matching APK under
# android/app/build/outputs. The upload key comes from the file SC_UPLOAD_KEYS
# names (android/app/build.gradle.kts).
# Rust の共通部品を Android 向けにビルドし、Kotlin のバインディングを作り直し、試験版の APK を作る。
# `SC_RELEASE=1` を付けると、診断の機能と試験用の仕掛けを外す。人に渡すビルドでは必ず外す。
# `store` は、Google Play に出す署名済みの AAB と、同じ中身の APK を作る。
# アップロード鍵は、SC_UPLOAD_KEYS が指すファイルから読む。
set -eu

KIND=${1:-debug}
case "$KIND" in
    debug) ;;
    store) SC_RELEASE=1 ;;
    *) echo "unknown kind: $KIND" >&2; exit 1 ;;
esac
if [ "$KIND" = store ] && [ -z "${SC_UPLOAD_KEYS:-}" ]; then
    echo "set SC_UPLOAD_KEYS to the properties file of your upload key" >&2
    exit 1
fi

ROOT=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$HOME/.cargo/bin:$PATH"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$HOME/Library/Android/sdk/ndk/28.2.13676358}"
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}"
JNI="$ROOT/android/app/src/main/jniLibs"

cd "$ROOT/core"
# The diagnostics write relay ids and the last letters of onion addresses to
# the device log.
# 診断は、中継の ID と .onion アドレスの末尾を端末のログに書く。
DIAGNOSTICS="--features android_logger"
# The hooks for automated tests: codes handed over by intent and written to
# the log, screenshots allowed.
# 自動試験用の仕掛け。QR などをインテントで渡し、ログに書く。画面の撮影を許す。
HOOKS="-PscTestHooks=true"
if [ "${SC_RELEASE:-0}" = 1 ]; then
    DIAGNOSTICS=""
    HOOKS=""
fi
. "$ROOT/tools/build-paths.sh"
# cargo-ndk leaves a newer copy in place: after the other kind of build, the
# library would stay that kind's.
# cargo-ndk は、新しい写しを上書きしない。別の種類のビルドの後だと、その種類のまま残る。
rm -f "$JNI/arm64-v8a/libsc_ffi.so"
# shellcheck disable=SC2086
RUSTFLAGS="$SC_RUSTFLAGS" CFLAGS_aarch64_linux_android="$SC_CFLAGS" CXXFLAGS_aarch64_linux_android="$SC_CFLAGS" \
    cargo ndk -t arm64-v8a --platform 31 -o "$JNI" build -q -p sc-ffi --release $DIAGNOSTICS
cargo build -q -p sc-ffi
cargo run -q -p sc-ffi --features cli --bin uniffi-bindgen -- generate \
    --library target/debug/libsc_ffi.dylib --language kotlin --no-format \
    --out-dir "$ROOT/android/app/src/main/java"

# The conversion dictionary for the in-app keyboard, built from pinned source.
# アプリ内キーボードの変換辞書。版を固定したソースから作る。
DICT="$ROOT/build/ime/sc-ime.dict"
if [ ! -f "$DICT" ]; then
    "$ROOT/tools/build-ime-dict.sh"
fi
mkdir -p "$ROOT/android/app/src/main/assets"
cp "$DICT" "$ROOT/android/app/src/main/assets/sc-ime.dict"

# The licence texts the app shows (help, last page).
# アプリが表示するライセンス文（ヘルプの最後のページ）。
python3 "$ROOT/tools/collect-licenses.py" android "$ROOT/android/app/src/main/assets/licenses"

cd "$ROOT/android"
if [ "$KIND" = store ]; then
    ./gradlew -q bundleRelease assembleRelease
    BUNDLE=app/build/outputs/bundle/release/app-release.aab
    APK=app/build/outputs/apk/release/app-release.apk
    "$ROOT/tools/check-release.sh" "$BUNDLE" "$APK"
    ls -la "$BUNDLE" "$APK"
    exit 0
fi
# shellcheck disable=SC2086
./gradlew -q assembleDebug $HOOKS
ls -la app/build/outputs/apk/debug/app-debug.apk
