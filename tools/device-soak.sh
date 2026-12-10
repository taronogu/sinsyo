#!/bin/sh
# Sends a message from A to B at a fixed interval for a long time and prints
# how long each took, or that it did not arrive. Before: both devices are set
# up and registered, and A has the chat open (as tools/device-fast.sh leaves
# them).
#   device-soak.sh <A> <B> <messages> <seconds between two messages>
# A から B へ、決まった間隔でメッセージを送り続け、届くまでの時間（または届かなかったこと）を
# 出す。前提: 2 台とも設定と登録が済み、A はトークを開いている（tools/device-fast.sh の後の
# 状態）。
set -eu

A=$1
B=$2
MESSAGES=$3
INTERVAL=$4
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
ARRIVAL_MAX=240

arrived() { "$ADB" -s "$B" logcat -d -s sc-core:V | grep -c "accepted: Ok(true)" || true; }

# The screen dump fails now and then; a message that could not be typed is
# skipped, not counted as lost.
# 画面の読み取りはときどき失敗する。打てなかった回は飛ばし、届かなかった数には入れない。
send() {
    "$UI" "$A" tap "entry" && sleep 1 \
        && "$UI" "$A" type "$1" && sleep 1 \
        && "$ADB" -s "$A" shell input keyevent KEYCODE_ENTER && sleep 1 \
        && "$ADB" -s "$B" logcat -c \
        && "$UI" "$A" tap "送信"
}

number=1
while [ "$number" -le "$MESSAGES" ]; do
    if ! send "$(printf '%04d' "$number")"; then
        echo "$(date +%H:%M:%S) message $number: not sent"
        number=$(( number + 1 ))
        sleep "$INTERVAL"
        continue
    fi
    START=$(date +%s)
    while [ "$(arrived)" -lt 1 ] && [ $(( $(date +%s) - START )) -lt "$ARRIVAL_MAX" ]; do
        sleep 1
    done
    took=$(( $(date +%s) - START ))
    if [ "$took" -ge "$ARRIVAL_MAX" ]; then
        echo "$(date +%H:%M:%S) message $number: not arrived in $ARRIVAL_MAX s"
    else
        echo "$(date +%H:%M:%S) message $number: arrived after $took s"
    fi
    number=$(( number + 1 ))
    sleep "$INTERVAL"
done
