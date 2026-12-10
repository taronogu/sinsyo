#!/bin/sh
# Times what the user waits for, on two test devices that are set up and show
# the contact list: B pairs with a mailbox, the two register each other, and
# A writes at once. Prints the time from "send" on A to the arrival on B, for
# each message, by whichever way it came: B's onion is up while its app is
# open, so A links to it directly as soon as it can.
#   device-fast.sh <A> <B> <contact name on A> <pairing text> [messages]
# 初回設定が済み、連絡先の一覧を出している試験機 2 台で、利用者が待つ時間を測る。B が
# 預かり役と組になり、互いに登録し、A がすぐ送る。A の「送信」から B に届くまでの時間を、
# メッセージごとに出す（預かり役経由でも直接でも数える。B はアプリを開いている間オニオンを
# 公開しているので、A はつながり次第、直接送る）。
set -eu

A=$1
B=$2
NAME_ON_A=$3
QR=$4
ROUNDS=${5:-4}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
ACTIVITY=com.taronoguchi.sc/app.sc.term.MainActivity
# The spare deposit keys need a moment to reach the mailbox's descriptor.
# 予備の預け入れ用の鍵が、預かり役の記述子に入るまでの待ち時間。
SETTLE=60
ARRIVAL_MAX=300

now_ms() { python3 -c 'import time; print(int(time.time() * 1000))'; }
arrived() { "$ADB" -s "$B" logcat -d -s sc-core:V | grep -c "accepted: Ok(true)" || true; }

"$ADB" -s "$B" logcat -c
"$UI" "$B" tap "保管役"
sleep 1
"$ADB" -s "$B" shell am start -n "$ACTIVITY" --es test_qr "$QR" >/dev/null 2>&1
START=$(now_ms)
"$UI" "$B" wait '自分用 · 解除' 300
echo "paired after $(( ($(now_ms) - START) / 1000 )) s"
"$UI" "$B" tap "復帰"
sleep "$SETTLE"

"$ROOT/tools/device-kx.sh" "$A" "$B" g r | tail -1
"$UI" "$A" tap "$NAME_ON_A"

# A showed the code, so it first sends an empty message. Let that arrive.
# A は番号を表示した側なので、最初に空のメッセージを送る。それが届くのを待つ。
START=$(now_ms)
while [ "$(arrived)" -lt 1 ] && [ $(( $(now_ms) - START )) -lt 120000 ]; do
    sleep 1
done
round=1
while [ "$round" -le "$ROUNDS" ]; do
    "$UI" "$A" tap "entry"
    sleep 1
    "$UI" "$A" type "$round$round$round$round"
    sleep 1
    "$ADB" -s "$A" shell input keyevent KEYCODE_ENTER
    sleep 1
    EXPECTED=$(( $(arrived) + 1 ))
    "$UI" "$A" tap "送信"
    START=$(now_ms)
    while [ "$(arrived)" -lt "$EXPECTED" ]; do
        if [ $(( $(now_ms) - START )) -gt $(( ARRIVAL_MAX * 1000 )) ]; then
            echo "message $round did not arrive in $ARRIVAL_MAX s"
            exit 1
        fi
        sleep 0.3
    done
    echo "message $round arrived after $(( ($(now_ms) - START) / 100 )) tenths of a second"
    round=$(( round + 1 ))
    sleep 8
done
