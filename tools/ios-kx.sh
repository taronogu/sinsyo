#!/bin/sh
# Runs the in-person key exchange between an iPhone (shows the code) and an
# Android test device (types it), then sends one message each way. Both apps
# are installed; the Android one shows the contact list. Build the UI tests
# first, with the test hooks: xcodebuild build-for-testing SC_TEST_FLAG=SC_TEST
#   ios-kx.sh <iPhone UDID> <Android serial>
# iPhone（番号を表示）と Android の試験機（入力）の間で対面の鍵交換を行い、1 通ずつ送り合う。
set -eu

IPHONE=$1
ANDROID=$2
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
APP=com.taronoguchi.sc
LOG=$(mktemp)
NAME=iphone

for permission in BLUETOOTH_SCAN BLUETOOTH_ADVERTISE BLUETOOTH_CONNECT; do
    "$ADB" -s "$ANDROID" shell pm grant "$APP" "android.permission.$permission"
done

cd "$ROOT/ios"
xcodebuild test-without-building -project ScTerm.xcodeproj -scheme ScTerm \
    -destination "id=$IPHONE" -derivedDataPath build \
    -only-testing:ScTermUITests/FlowTests/testKxShowsCode >"$LOG" 2>&1 &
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

await show 120
SHOWN=$(grep "sc-test: show" "$LOG" | head -1)
# By the label before each: the screen's lines have moved before.
# それぞれ、前にある見出しで探す。画面の行の並びは、変わったことがある。
after() {
    echo "$SHOWN" | awk -F'|' -v label="$1" '{ for (i = 1; i < NF; i++) if ($i == label) print $(i + 1) }'
}
# The id by its form: the lines around it are laid out per screen width.
# ID は形で探す。前後の行の並びは、画面の幅で変わる。
PSEUDO=$(echo "$SHOWN" | tr '|' '\n' | grep -E -m1 '^[A-Z0-9]{4}$')
CODE=$(after "相手入力用番号" | tr -d ' ')

"$UI" "$ANDROID" tap "追加"
"$UI" "$ANDROID" tap "> 対面 · 番号"
"$UI" "$ANDROID" tap "> 番号入力"
"$UI" "$ANDROID" wait "$PSEUDO" 25
"$UI" "$ANDROID" tap "$PSEUDO"
"$UI" "$ANDROID" wait '$ kx --join' 20
for digit in $(echo "$CODE" | fold -w1); do
    "$UI" "$ANDROID" tap "key $digit"
done
"$UI" "$ANDROID" tap "key 確定"
"$UI" "$ANDROID" wait '$ kx --verify' 40

await verify 20
EMOJI_ANDROID=$("$UI" "$ANDROID" text | sed -n 's/^sas //p')
# The symbols follow the prompt line, mixed with their numbers [1] to [4]
# in an order that depends on the screen width.
# 絵記号は、プロンプトの行の後にある。[1]〜[4] の番号との並びは、画面の幅で変わる。
EMOJI_IPHONE=$(grep "sc-test: verify" "$LOG" | head -1 | sed 's/.*|\$ ▮|//' \
    | tr '|' '\n' | grep -v '^\[' | tr '\n' ' ' | sed 's/ *$//')
echo "pseudo id $PSEUDO, emoji iPhone: $EMOJI_IPHONE  Android: $EMOJI_ANDROID"
# Without the blanks: the two screens space the symbols differently.
# 空白を除いて比べる。2 つの画面で、絵記号の間の空白が違う。
plain() { printf '%s' "$1" | tr -d ' \r\n'; }
[ "$(plain "$EMOJI_IPHONE")" = "$(plain "$EMOJI_ANDROID")" ] || { echo "emoji differ"; exit 1; }

"$UI" "$ANDROID" tap "一致"
"$UI" "$ANDROID" wait '$ name' 5
"$UI" "$ANDROID" tap "entry"
sleep 1
"$UI" "$ANDROID" type "$NAME"
sleep 1
"$UI" "$ANDROID" tap "保存"
"$UI" "$ANDROID" wait '$ contacts' 15
await registered 30
echo "registered on both"

START=$(date +%s)
"$UI" "$ANDROID" tap "$NAME"
"$UI" "$ANDROID" wait "\$ chat $NAME" 10
"$UI" "$ANDROID" tap "entry"
sleep 1
"$UI" "$ANDROID" type "from-android"
sleep 1
"$UI" "$ANDROID" tap "送信"
"$UI" "$ANDROID" wait "from-ios" 400
echo "Android got the iPhone's message after $(( $(date +%s) - START )) s"
await delivered 200
wait "$TEST" && echo "iPhone test passed"
rm -f "$LOG"
