#!/bin/sh
# The mailbox path on two test devices that are registered with each other:
# B pairs with a mailbox, goes away, A writes, B comes back and collects.
#   device-mailbox.sh <A> <B> <contact name on A> <contact name on B> <pairing text>
# 互いに登録済みの試験機 2 台で、預かり役の経路を試す。B が預かり役と組になり、閉じる。
# A が送る。B が開いて受け取る。
set -eu

A=$1
B=$2
NAME_ON_A=$3
NAME_ON_B=$4
QR=$5
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
ACTIVITY=com.taronoguchi.sc/app.sc.term.MainActivity
TEXT=4242

"$UI" "$B" tap "保管役"
sleep 1
"$ADB" -s "$B" shell am start -n "$ACTIVITY" --es test_qr "$QR" >/dev/null 2>&1
"$UI" "$B" wait '自分用 · 解除' 300
"$UI" "$B" tap "復帰"
echo "B paired with the mailbox"

# A learns B's mailbox over the direct link.
"$UI" "$B" tap "$NAME_ON_B"
"$UI" "$A" tap "$NAME_ON_A"
"$UI" "$A" wait-label "直接" 600
sleep 45

"$ADB" -s "$B" shell input keyevent KEYCODE_HOME
sleep 5
"$UI" "$A" tap "entry"
sleep 1
"$UI" "$A" type "$TEXT"
sleep 1
"$ADB" -s "$A" shell input keyevent KEYCODE_ENTER
sleep 1
"$UI" "$A" tap "送信"
START=$(date +%s)
"$UI" "$A" wait "送出" 400
echo "A deposited after $(( $(date +%s) - START )) s"

"$ADB" -s "$B" shell am start -n "$ACTIVITY" >/dev/null 2>&1
sleep 3
"$UI" "$B" tap "key 1" "key 2" "key 3" "key 4" "key 5" "key 6" "key 7" "key 8" "key 確定"
"$UI" "$B" wait '$ contacts' 120
START=$(date +%s)
"$UI" "$B" wait "未読" 240
echo "B collected after $(( $(date +%s) - START )) s"
