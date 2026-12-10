#!/bin/sh
# The operator's public mailboxes with five devices (spec 6.5.6): two Android
# test devices and three iOS devices, each iOS device at another mailbox.
# Every text is left at a mailbox while its reader's app is closed, and
# collected after the reader comes back.
#   public-many.sh <Android A> <Android B> <iOS 1 of A> <iOS 2 of A> <iOS of B> \
#       <onion 1> <onion 2> <onion 3> <folder for logs>
# Before: the Android devices are set up (tools/device-setup.sh) and show the
# contact list; the iOS devices are unlocked, without the app's data; the UI
# tests are built for them (see tools/ios-kx.sh).
# 運営者の公開の預かり役を、5 台（Android の試験機 2 台と iOS の端末 3 台）で通す。iOS の
# 端末は、それぞれ別の預かり役に登録する。どの文字も、読む側のアプリを閉じている間に預け、
# 読む側が戻ってから受け取る。
#
#   A (onion 1) --- p (onion 1), q (onion 2)        B (onion 3) --- m (onion 3)
#   A --- B
#
#   1  everyone registers; each pair keeps a talk open so both learn the mailbox
#   2  iOS apps close.  A -> p, q   B -> m   then B closes, A -> B, A closes
#   3  B opens, collects, B -> A, B closes
#   4  iOS apps open, collect, answer (A and B are closed)
#   5  A and B open and collect
set -eu

A=$1
B=$2
OUT=$9
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
APP=com.taronoguchi.sc
ACTIVITY=$APP/app.sc.term.MainActivity
# How long the iOS apps stay closed: phases 2 and 3 must fit.
# iOS のアプリを閉じておく時間。2 と 3 の段階が収まる長さ。
AWAY=600
LEARN=300
TO_IOS=551
A_TO_B=661
B_TO_A=771
mkdir -p "$OUT"

# Runs one UI test on an iOS device in the background; its log is `<name>.log`.
# iOS の端末で UI テストを 1 つ、裏で走らせる。ログは `<名前>.log`。
run_test() {
    rm -rf "$OUT/$3-$2.xcresult"
    (cd "$ROOT/ios" && xcodebuild test-without-building -project ScTerm.xcodeproj -scheme ScTerm \
        -destination "id=$1" -derivedDataPath build -resultBundlePath "$OUT/$3-$2.xcresult" \
        "-only-testing:ScTermUITests/FlowTests/$2" >"$OUT/$3-$2.log" 2>&1) &
}

# Waits for a line of a test; `await <name> <test> <text> <tries of 2 s>`.
await() {
    for _ in $(seq 1 "$4"); do
        if grep -q "sc-test: $3" "$OUT/$1-$2.log" 2>/dev/null; then
            return 0
        fi
        sleep 2
    done
    grep -E " error:|XCTAssert|\*\* TEST" "$OUT/$1-$2.log" | head -3
    echo "$1 did not reach: $3"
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
    await "$3" testInviteRegister verify 60
    # A remote exchange has no "same" key. 遠隔の登録には「一致」のキーがない。
    press "$1" "続行" "\$ name"
    "$UI" "$1" tap "entry"
    sleep 1
    "$UI" "$1" type "$3"
    sleep 1
    press "$1" "保存" "contacts"
    await "$3" testInviteRegister registered 30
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

# Registers an Android device at a listed public mailbox.
# `join <Android> <onion>`
join() {
    SHORT="$(echo "$2" | cut -c1-16)…"
    press "$1" "保管役" "mailbox"
    press "$1" "公開追加" "add --public"
    "$UI" "$1" wait "$SHORT" 300
    "$UI" "$1" tap "$SHORT"
    sleep 1
    START=$(date +%s)
    "$UI" "$1" tap "登録"
    "$UI" "$1" wait '公開 · 解除' 400
    echo "$1 registered at $SHORT after $(( $(date +%s) - START )) s"
    press "$1" "復帰" "contacts"
}

# Keeps the talk with a contact open, for the direct link to carry the
# mailboxes both ways. `keep_open <Android> <contact> <seconds>`
# 連絡先とのトークを開いておく。直接の接続で、互いの預かり役を伝えるため。
keep_open() {
    press "$1" "$(shown "$1" "$2")" "chat"
    sleep "$3"
    press "$1" "退室" "contacts"
}

# Sends a text to a contact whose app is closed, and waits until a mailbox
# has it. `leave <Android> <contact> <text>`
# アプリを閉じている連絡先へ文字を送り、預かり役に渡るまで待つ。
leave() {
    press "$1" "$(shown "$1" "$2")" "chat"
    "$UI" "$1" tap "entry"
    sleep 1
    "$UI" "$1" type "$3"
    sleep 1
    "$ADB" -s "$1" shell input keyevent KEYCODE_ENTER
    sleep 1
    START=$(date +%s)
    "$UI" "$1" tap "送信"
    if "$UI" "$1" wait "送出済" 300; then
        echo "$1 -> $2: at a mailbox after $(( $(date +%s) - START )) s"
    else
        echo "$1 -> $2: NOT at a mailbox"
    fi
    press "$1" "退室" "contacts"
}

close_app() {
    "$ADB" -s "$1" shell am force-stop "$APP"
}

open_app() {
    "$ADB" -s "$1" shell input keyevent KEYCODE_WAKEUP
    "$ADB" -s "$1" shell wm dismiss-keyguard
    "$ADB" -s "$1" logcat -c
    "$ADB" -s "$1" shell am start -n "$ACTIVITY" >/dev/null 2>&1
    sleep 3
    "$UI" "$1" tap "key 1" "key 2" "key 3" "key 4" "key 5" "key 6" "key 7" "key 8" "key 確定"
    "$UI" "$1" wait '$ contacts' 200
}

# Waits until a contact's unread count grows; the test build logs it.
# `collected <Android> <contact> <seconds>`
# 連絡先の未読が増えるのを待つ。試験版がログに出す。
collected() {
    START=$(date +%s)
    # Read before the pipe: adb would take the log from grep's input.
    # パイプの前に読む。adb は、grep の入力から記録を取ってしまう。
    NAME=$(shown "$1" "$2")
    for _ in $(seq 1 "$(( $3 / 3 ))"); do
        if "$ADB" -s "$1" logcat -d -s sc-test:I | grep -q "unread $NAME \|unread $2 "; then
            echo "$1 <- $2: collected $(( $(date +%s) - START )) s after unlocking"
            return 0
        fi
        sleep 3
    done
    echo "$1 <- $2: NOT collected"
}

# ---- 1: registration, with each other and at the mailboxes ----

# `SC_FROM=mailboxes` skips what an earlier run has done already.
# `SC_FROM=mailboxes` で、前の回が済ませた分を飛ばす。
if [ "${SC_FROM:-}" != mailboxes ]; then
    (pair "$A" "$3" p; wait) &
    FIRST=$!
    (pair "$B" "$5" m; wait) &
    SECOND=$!
    wait $FIRST
    wait $SECOND
    pair "$A" "$4" q
    wait
    "$ROOT/tools/device-kx.sh" "$A" "$B" b a | tail -1

    join "$A" "$6" &
    join "$B" "$8" &
    wait
fi

export TEST_RUNNER_SC_INCOMING="$TO_IOS" TEST_RUNNER_SC_OUTGOING="from-ios"
export TEST_RUNNER_SC_AWAY_SECS="$AWAY" TEST_RUNNER_SC_LEARN_SECS="$LEARN"
TEST_RUNNER_SC_ONION="$6" run_test "$3" testPublicCollect p
TEST_RUNNER_SC_ONION="$7" run_test "$4" testPublicCollect q
TEST_RUNNER_SC_ONION="$8" run_test "$5" testPublicCollect m
for name in p q m; do
    await "$name" testPublicCollect "public registered" 240
    grep -o "sc-test: public registered.*" "$OUT/$name-testPublicCollect.log" | sed "s/^/  $name: /"
done

# A contact learns a mailbox over the direct link, and a link comes up when
# a talk is opened: the iOS talks stay open for LEARN seconds from here, and
# the Android side opens each in turn. A bare `wait` would wait for the iOS
# tests too.
# 連絡先は、直接の接続で預かり役を知る。接続は、トークを開いた時につながる。iOS のトークは
# ここから LEARN 秒開いていて、Android 側が順に開く。引数なしの `wait` は、iOS のテストの
# 終了まで待ってしまう。
(keep_open "$A" p 60; keep_open "$A" q 60; keep_open "$A" b 60) &
FIRST=$!
(keep_open "$B" m 90; keep_open "$B" a 90) &
SECOND=$!
wait $FIRST
wait $SECOND

# ---- 2: the iOS apps are closed ----

for name in p q m; do
    await "$name" testPublicCollect "public ready" 150
done
CLOSED=$(date +%s)
(leave "$A" p "$TO_IOS"; leave "$A" q "$TO_IOS") &
FIRST=$!
leave "$B" m "$TO_IOS" &
SECOND=$!
wait $FIRST
wait $SECOND
close_app "$B"
sleep 5
leave "$A" b "$A_TO_B"
close_app "$A"

# ---- 3: B alone ----

open_app "$B"
collected "$B" a 240
leave "$B" a "$B_TO_A"
close_app "$B"
echo "phases 2 and 3 took $(( $(date +%s) - CLOSED )) s of $AWAY"

# ---- 4: the iOS apps come back, A and B are closed ----

for name in p q m; do
    await "$name" testPublicCollect "public answered\|\*\* TEST" 600 || true
    grep -o "sc-test: public collected.*\|sc-test: public answered" "$OUT/$name-testPublicCollect.log" | sed "s/^/  $name: /"
done

# ---- 5: A and B come back ----

open_app "$A" &
FIRST=$!
open_app "$B" &
SECOND=$!
wait $FIRST
wait $SECOND
collected "$A" b 240
collected "$A" p 240
collected "$A" q 240
collected "$B" m 240
for name in p q m; do
    grep -E "Test Case.*testPublicCollect.*(passed|failed)" "$OUT/$name-testPublicCollect.log" | tail -1 | sed "s/^/  $name: /"
done
