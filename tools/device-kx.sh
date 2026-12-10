#!/bin/sh
# Runs the in-person key exchange between two test devices that are set up
# and showing the contact list.
#   device-kx.sh <shows the code> <types the code> <name stored on A> <name stored on B>
# 初回設定が済み、連絡先の一覧を出している試験機 2 台の間で、対面の鍵交換を行う。
set -eu

A=$1
B=$2
NAME_ON_A=$3
NAME_ON_B=$4
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
APP=com.taronoguchi.sc

for serial in "$A" "$B"; do
    for permission in BLUETOOTH_SCAN BLUETOOTH_ADVERTISE BLUETOOTH_CONNECT; do
        "$ADB" -s "$serial" shell pm grant "$APP" "android.permission.$permission"
    done
done

# B opens its list first: the number holds for 60 s, and these taps are slow.
# B が先に一覧を開く。番号の有効期限は 60 秒で、ここの操作は遅い。
"$UI" "$B" tap "追加"
"$UI" "$B" tap "> 対面 · 番号"
"$UI" "$B" tap "> 番号入力"

"$UI" "$A" tap "追加"
"$UI" "$A" tap "> 対面 · 番号"
"$UI" "$A" tap "> 番号表示"
"$UI" "$A" wait '$ kx --show' 10
PSEUDO=$("$UI" "$A" text | sed -n 's/^id //p')
CODE=$("$UI" "$A" text | sed -n 's/^code //p')

"$UI" "$B" wait "$PSEUDO" 20
"$UI" "$B" tap "$PSEUDO"
"$UI" "$B" wait '$ kx --join' 15
for digit in $(echo "$CODE" | fold -w1); do
    "$UI" "$B" tap "key $digit"
done
"$UI" "$B" tap "key 確定"
"$UI" "$B" wait '$ kx --verify' 40
"$UI" "$A" wait '$ kx --verify' 10

EMOJI_A=$("$UI" "$A" text | sed -n 's/^sas //p')
EMOJI_B=$("$UI" "$B" text | sed -n 's/^sas //p')
echo "pseudo id $PSEUDO, emoji A: $EMOJI_A  B: $EMOJI_B"
[ "$EMOJI_A" = "$EMOJI_B" ] || { echo "emoji differ"; exit 1; }

name() {
    "$UI" "$1" tap "一致"
    "$UI" "$1" wait '$ name' 5
    "$UI" "$1" tap "entry"
    sleep 1
    "$UI" "$1" type "$2"
    sleep 1
    "$UI" "$1" tap "保存"
    "$UI" "$1" wait '$ contacts' 15
}
name "$A" "$NAME_ON_A"
name "$B" "$NAME_ON_B"
echo "registered on both"
