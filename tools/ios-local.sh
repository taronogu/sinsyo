#!/bin/sh
# Local mode between an iPhone and an Android test device, over real
# Bluetooth (spec 18): registers them by an invitation over Tor, switches
# both to local mode, and sends a text each way. Both apps are installed
# (tools/build-ios.sh device and the UI tests; tools/device-setup.sh for
# Android, which shows the contact list). A simulator has no Bluetooth.
#   ios-local.sh <iPhone id> <Android serial>
# iPhone と Android の試験機の間で、実際の Bluetooth を使ってローカルモードを試す。Tor の上の
# 招待で登録し、両方をローカルモードに切り替え、文字を 1 通ずつ送り合う。
set -eu

IPHONE=$1
ANDROID=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
LOG=$(mktemp)
NAME=iphone

# Runs one UI test on the iPhone in the background; `$TEST` is its process.
# iPhone の UI テストを 1 つ、裏で走らせる。`$TEST` がそのプロセス。
run_test() {
    cd "$ROOT/ios"
    xcodebuild test-without-building -project ScTerm.xcodeproj -scheme ScTerm \
        -destination "id=$IPHONE" -derivedDataPath build \
        "-only-testing:ScTermUITests/FlowTests/$1" >"$LOG" 2>&1 &
    TEST=$!
    cd "$ROOT"
}

# Waits until the iPhone's test prints a line starting with `sc-test: $1`.
# iPhone のテストが `sc-test: $1` で始まる行を出すまで待つ。
await() {
    for _ in $(seq 1 "$2"); do
        if grep -q "sc-test: $1" "$LOG"; then
            return 0
        fi
        if ! kill -0 "$TEST" 2>/dev/null; then
            break
        fi
        sleep 2
    done
    grep -E " error:|XCTAssert|\*\* TEST" "$LOG" | head -5
    echo "iPhone did not reach: $1 (log: $LOG)"
    exit 1
}

"$ADB" -s "$ANDROID" logcat -c
"$UI" "$ANDROID" tap "追加"
sleep 1
"$UI" "$ANDROID" tap "> 遠隔 · 招待作成"
sleep 2
LINE=$("$ADB" -s "$ANDROID" logcat -d -s sc-test:I | sed -n 's/.* invite \(sc1:[a-z2-7]*\) \([0-9]*\).*/\1 \2/p' | tail -1)
"$UI" "$ANDROID" tap "待受"
export TEST_RUNNER_SC_INVITE="${LINE% *}" TEST_RUNNER_SC_DIGITS="${LINE#* }"
run_test testInviteRegister

"$UI" "$ANDROID" wait '$ kx --verify' 400
await verify 60
"$UI" "$ANDROID" tap "続行"
"$UI" "$ANDROID" wait '$ name' 5
"$UI" "$ANDROID" type "$NAME"
sleep 1
"$UI" "$ANDROID" tap "kb close"
"$UI" "$ANDROID" tap "保存"
"$UI" "$ANDROID" wait '$ contacts' 15
await registered 30
wait "$TEST" || true
echo "registered on both"

"$ROOT/tools/device-local.sh" "$ANDROID"
run_test testLocalTalk
await "local ready" 60
"$UI" "$ANDROID" tap "$NAME"
sleep 2
"$UI" "$ANDROID" type "from-android"
"$UI" "$ANDROID" tap "送信"
START=$(date +%s)
await "local received" 130
echo "iPhone has Android's text after $(( $(date +%s) - START )) s"
START=$(date +%s)
"$UI" "$ANDROID" wait "from-ios" 240
echo "Android has the iPhone's text after $(( $(date +%s) - START )) s"
await "local delivered" 130
wait "$TEST" && echo "iPhone test passed"
rm -f "$LOG"
