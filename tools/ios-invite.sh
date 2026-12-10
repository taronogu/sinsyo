#!/bin/sh
# Registers an iPhone (or a simulator) and an Android test device from afar:
# the Android device makes an invitation, the iPhone answers it with the six
# digits (spec 14.3). Then one picture and one voice message each way. Both apps are installed; the
# Android one shows the contact list. Build the UI tests first.
#   ios-invite.sh <iPhone or simulator id> <Android serial>
# iPhone（またはシミュレーター）と Android の試験機を、遠隔で登録する。Android が招待を作り、
# iPhone が 6 桁で応じる。その後、画像と音声を 1 件ずつ送り合う。
set -eu

IPHONE=$1
ANDROID=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
APP=com.taronoguchi.sc
LOG=$(mktemp)
NAME=iphone

"$ADB" -s "$ANDROID" logcat -c
"$UI" "$ANDROID" tap "追加"
sleep 1
"$UI" "$ANDROID" tap "> 遠隔 · 招待作成"
sleep 2
LINE=$("$ADB" -s "$ANDROID" logcat -d -s sc-test:I | sed -n 's/.* invite \(sc1:[a-z2-7]*\) \([0-9]*\).*/\1 \2/p' | tail -1)
"$UI" "$ANDROID" tap "待受"

cd "$ROOT/ios"
TEST_RUNNER_SC_INVITE=${LINE% *} TEST_RUNNER_SC_DIGITS=${LINE#* } \
    xcodebuild test-without-building -project ScTerm.xcodeproj -scheme ScTerm \
    -destination "id=$IPHONE" -derivedDataPath build \
    -only-testing:ScTermUITests/FlowTests/testInviteAnswer >"$LOG" 2>&1 &
TEST=$!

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
    grep -E " error:|\*\* TEST" "$LOG" | head -5
    echo "iPhone did not reach: $1 (log: $LOG)"
    exit 1
}

START=$(date +%s)
"$UI" "$ANDROID" wait '$ kx --verify' 400
await verify 60
EMOJI_ANDROID=$("$UI" "$ANDROID" text | sed -n 's/^sas //p')
EMOJI_IPHONE=$(grep "sc-test: verify" "$LOG" | head -1 | awk -F'|' '{print $3}')
echo "emoji after $(( $(date +%s) - START )) s. iPhone: $EMOJI_IPHONE  Android: $EMOJI_ANDROID"
[ "$EMOJI_IPHONE" = "$EMOJI_ANDROID" ] || { echo "emoji differ"; exit 1; }

"$UI" "$ANDROID" tap "続行"
"$UI" "$ANDROID" wait '$ name' 5
"$UI" "$ANDROID" type "$NAME"
sleep 1
"$UI" "$ANDROID" tap "kb close"
"$UI" "$ANDROID" tap "保存"
"$UI" "$ANDROID" wait '$ contacts' 15
await registered 30
echo "registered on both"

START=$(date +%s)
"$UI" "$ANDROID" tap "$NAME"
"$UI" "$ANDROID" wait "\$ chat $NAME" 10
"$ADB" -s "$ANDROID" shell am start -n "$APP/app.sc.term.MainActivity" --es test_picture 1 >/dev/null 2>&1
await "picture shown" 200
echo "iPhone showed Android's picture after $(( $(date +%s) - START )) s"
await "picture delivered" 200
"$ADB" -s "$ANDROID" shell am start -n "$APP/app.sc.term.MainActivity" --es test_voice 1 >/dev/null 2>&1
await "voice played" 200
await "voice sent" 100
wait "$TEST" && echo "iPhone test passed"
"$UI" "$ANDROID" wait "[音声" 120
"$UI" "$ANDROID" text | grep -c '\[画像' | sed 's/^/pictures in the Android chat: /'
"$UI" "$ANDROID" text | grep -c '\[音声' | sed 's/^/voice messages in the Android chat: /'
rm -f "$LOG"
