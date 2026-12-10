#!/bin/sh
# Local mode with six devices in one room (spec 18): two Android test
# devices and four iOS devices. Each iOS device registers with one Android
# device by an invitation over Tor, the two Android devices by the in-person
# exchange. Then all six switch to local mode and every pair sends a text
# each way, at the same time. It prints how long each text took.
#   mesh-many.sh <Android A> <Android B> <iOS 1 of A> <iOS 2 of A> <iOS 1 of B> <iOS 2 of B> <folder for logs>
# A `-` in place of the last iOS device runs it with five devices.
# Before: the Android devices are set up (tools/device-setup.sh) and show the
# contact list; the iOS devices are unlocked, without the app's data; the UI
# tests are built for them (see tools/ios-kx.sh).
# 1 つの部屋に 6 台（Android の試験機 2 台と、iOS の端末 4 台）を置いたローカルモード。
# iOS の端末は、Tor の上の招待で Android の 1 台と登録する。Android の 2 台は、対面の鍵交換で
# 登録する。その後、6 台全てをローカルモードに切り替え、全ての組が同時に、文字を 1 通ずつ
# 送り合う。最後の iOS の端末を `-` にすると、5 台で行う。
set -eu

A=$1
B=$2
OUT=$7
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
# The contact names on the Android side; one letter each, typed on the app's keys.
# Android 側での連絡先名。アプリ内のキーで打つ 1 文字。
NAMES="p q m n"
if [ "$6" = - ]; then
    NAMES="p q m"
fi
COUNT=$(echo "$NAMES" | wc -w)
mkdir -p "$OUT"

# Runs one UI test on an iOS device in the background; its log is `<name>.log`.
# iOS の端末で UI テストを 1 つ、裏で走らせる。ログは `<名前>.log`。
run_test() {
    rm -rf "$OUT/$3-$2.xcresult"
    (cd "$ROOT/ios" && xcodebuild test-without-building -project ScTerm.xcodeproj -scheme ScTerm \
        -destination "id=$1" -derivedDataPath build -resultBundlePath "$OUT/$3-$2.xcresult" \
        "-only-testing:ScTermUITests/FlowTests/$2" >"$OUT/$3.log" 2>&1) &
}

# Waits for a line of the test `<name>`; `await <name> <text> <tries of 2 s>`.
await() {
    for _ in $(seq 1 "$3"); do
        if grep -q "sc-test: $2" "$OUT/$1.log" 2>/dev/null; then
            return 0
        fi
        sleep 2
    done
    grep -E " error:|XCTAssert|\*\* TEST" "$OUT/$1.log" | head -3
    echo "$1 did not reach: $2"
    return 1
}

# Taps a key until a text shows: a test device drops a tap now and then.
# `press <Android> <key> <text that follows>`
# 文字が出るまで、キーを押す。試験機は、ときどき押した操作を取りこぼす。
press() {
    for _ in 1 2 3; do
        "$UI" "$1" tap "$2" || true
        sleep 2
        if "$UI" "$1" text | grep -q "$3"; then
            return 0
        fi
    done
    echo "$1: no $3 after $2"
    return 1
}

# Registers an iOS device with an Android device by an invitation.
# `pair <Android> <iOS id> <name on Android>`
pair() {
    "$ADB" -s "$1" logcat -c
    press "$1" "追加" "招待作成"
    press "$1" "> 遠隔 · 招待作成" "待受"
    LINE=$("$ADB" -s "$1" logcat -d -s sc-test:I | sed -n 's/.* invite \(sc1:[a-z2-7]*\) \([0-9]*\).*/\1 \2/p' | tail -1)
    press "$1" "待受" "invite wait"
    TEST_RUNNER_SC_INVITE="${LINE% *}" TEST_RUNNER_SC_DIGITS="${LINE#* }" run_test "$2" testInviteRegister "$3"
    "$UI" "$1" wait '$ kx --verify' 400
    await "$3" verify 60
    press "$1" "一致" "\$ name"
    # The keys are up already; as in tools/ios-local.sh. キーは既に出ている。
    "$UI" "$1" type "$3"
    sleep 1
    "$UI" "$1" tap "kb close"
    press "$1" "保存" "contacts"
    await "$3" registered 30
    echo "registered: $1 and $3"
}

# The name as the contact list shows it: one test device's keys make letters
# full-width. `shown <Android> <letter>`
# 連絡先の一覧に出ている形の名前。試験機の 1 台は、英字を全角にする。
shown() {
    WIDE=$(python3 -c "import sys; print(chr(ord(sys.argv[1]) + 0xFEE0))" "$2")
    if "$UI" "$1" text | grep -qx "$WIDE"; then
        echo "$WIDE"
    else
        echo "$2"
    fi
}

# Sends a text to a contact from the contact list and returns to it.
# `say <Android> <contact> <text>`
say() {
    press "$1" "$(shown "$1" "$2")" "chat"
    "$UI" "$1" tap "entry"
    sleep 1
    "$UI" "$1" type "$3"
    sleep 1
    "$ADB" -s "$1" shell input keyevent KEYCODE_ENTER
    sleep 1
    "$UI" "$1" tap "送信"
    echo "$1 $2 $(date +%s)" >>"$OUT/sent-$ROUND.txt"
    sleep 1
    press "$1" "退室" "contacts"
}

# ---- registration, over Tor and in person ----

# One pair per Android device at a time. Android 1 台につき、1 組ずつ。
invite_all() {
    # Not joined by `&&`: a step that fails must end the pair.
    # `&&` でつながない。途中の失敗で、その組を止めるため。
    (pair "$A" "$3" p; wait) &
    FIRST=$!
    (pair "$B" "$5" m; wait) &
    SECOND=$!
    wait $FIRST
    wait $SECOND
    (pair "$A" "$4" q; wait) &
    FIRST=$!
    if [ "$6" != - ]; then
        (pair "$B" "$6" n; wait) &
        SECOND=$!
        wait $SECOND
    fi
    wait $FIRST
}

# A later round runs on devices that are registered and in local mode; its
# texts carry the round's number. `SC_ROUND=2 mesh-many.sh ...`
# 2 回目以降は、登録とローカルモードへの切り替えが済んだ端末で行う。文字に、回の番号を付ける。
ROUND=${SC_ROUND:-1}
if [ "$ROUND" = 1 ]; then
    invite_all "$@"
    "$ROOT/tools/device-kx.sh" "$A" "$B" b a | tail -1
fi

# ---- all six to local mode ----

# Digits: the test devices' keys drop a letter now and then, and the iOS
# test waits for the exact text.
# 数字にする。試験機のキーは、ときどき英字を取りこぼす。iOS の試験は、文字が完全に一致する
# のを待つ。
TO_IOS="55$ROUND"
A_TO_B="66$ROUND"
B_TO_A="77$ROUND"
export TEST_RUNNER_SC_INCOMING="$TO_IOS" TEST_RUNNER_SC_OUTGOING="from-ios-$ROUND"
run_test "$3" testLocalTalk p
run_test "$4" testLocalTalk q
run_test "$5" testLocalTalk m
if [ "$6" != - ]; then
    run_test "$6" testLocalTalk n
fi
if [ "$ROUND" = 1 ]; then
    "$ROOT/tools/device-local.sh" "$A" "$B"
fi
for name in $NAMES; do
    await "$name" "local ready" 90
done
"$ADB" -s "$A" logcat -c
"$ADB" -s "$B" logcat -c

# ---- every pair talks, at the same time ----

: >"$OUT/sent-$ROUND.txt"
(say "$A" p "$TO_IOS"; say "$A" q "$TO_IOS"; say "$A" b "$A_TO_B") &
(say "$B" m "$TO_IOS"; [ "$6" = - ] || say "$B" n "$TO_IOS"; say "$B" a "$B_TO_A") &
wait

# When a line of the test devices' logs first appeared, in seconds since 1970.
# 試験機のログの行が最初に出た時刻（1970 年からの秒）。`seen <Android> <text>`
seen() {
    "$ADB" -s "$1" logcat -d -v epoch -s sc-test:I | grep -m1 "$2" | awk '{print int($1)}'
}

# The time a text took, or nothing while it has not arrived.
# `took <sent line: device contact> <arrival in seconds>`
took() {
    SENT=$(grep "^$1 " "$OUT/sent-$ROUND.txt" | awk '{print $3}')
    if [ -n "$2" ] && [ -n "$SENT" ]; then
        echo "$(( $2 - SENT )) s"
    fi
}

# The iOS tests answer what they get and print when; the Android devices
# log when a contact's unread count grows.
# iOS の試験は、受け取ったら返事を送り、時刻を出す。Android は、連絡先の未読が増えた時刻を
# ログに出す。
for _ in $(seq 1 150); do
    DONE=0
    for name in $NAMES; do
        if grep -q "sc-test: local delivered" "$OUT/$name.log" || grep -q "\*\* TEST" "$OUT/$name.log"; then
            DONE=$((DONE + 1))
        fi
    done
    if [ "$DONE" -eq "$COUNT" ]; then
        break
    fi
    sleep 2
done
sleep 20

echo "round $ROUND"
for item in "$A:p" "$A:q" "$B:m" "$B:n"; do
    device=${item%%:*}
    name=${item##*:}
    case " $NAMES " in *" $name "*) ;; *) continue ;; esac
    GOT=$(sed -n 's/.*sc-test: local received at \([0-9]*\).*/\1/p' "$OUT/$name.log" | head -1)
    echo "  Android -> iOS $name: $(took "$device $name" "$GOT")"
    SAID=$GOT
    BACK=$(seen "$device" "unread $(shown "$device" "$name") \|unread $name ")
    if [ -n "$BACK" ] && [ -n "$SAID" ]; then
        echo "  iOS $name -> Android: about $(( BACK - SAID )) s after the iOS device had the first text"
    else
        echo "  iOS $name -> Android: not seen"
    fi
done
echo "  Android A -> B: $(took "$A b" "$(seen "$B" "unread a \|unread ａ ")")"
echo "  Android B -> A: $(took "$B a" "$(seen "$A" "unread b \|unread ｂ ")")"
wait
for name in $NAMES; do
    grep -E "Test Case.*testLocalTalk.*(passed|failed)" "$OUT/$name.log" | tail -1 | sed "s/^/  $name: /"
done
"$ADB" -s "$A" logcat -d -v time -s sc-test:I | grep " mesh " >"$OUT/mesh-a-$ROUND.log"
"$ADB" -s "$B" logcat -d -v time -s sc-test:I | grep " mesh " >"$OUT/mesh-b-$ROUND.log"
