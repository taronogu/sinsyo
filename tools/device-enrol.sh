#!/bin/sh
# Registers two test devices with each other without BLE: by QR codes alone,
# or by an invitation and its six digits (spec 14.2 b, 14.3). Both devices
# must show the contact list. The debug build writes the codes it shows to
# the device log and takes read codes from an intent, because a test cannot
# point one device's camera at the other.
#   device-enrol.sh <A> <B> qr | invite
# 試験機 2 台を、BLE を使わずに互いに登録する。QR のみ、または招待と 6 桁。2 台とも連絡先の
# 一覧を表示していること。試験版は、表示した QR を端末のログに書き、読んだ QR をインテントで
# 受け取る（試験では、片方のカメラをもう片方の画面に向けられないため）。
set -eu

A=$1
B=$2
WAY=$3
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
APP=com.taronoguchi.sc
UI="$ROOT/tools/adbui.py"

# The QR texts a device has shown since its log was cleared.
# ログを消してから、端末が表示した QR の文字列。
shown() {
    "$ADB" -s "$1" logcat -d -s sc-test:I | sed -n 's/.* qr \(SC1Q[A-Z2-7]*\).*/\1/p'
}

# Hands what $1 shows to $2, one code at a time. $1 が表示した QR を、1 枚ずつ $2 に渡す。
carry() {
    codes=$(shown "$1")
    # Cleared before, not after: the receiver logs its own codes at once.
    # 渡す前に消す。受け取った側は、自分の QR をすぐにログへ書く。
    "$ADB" -s "$2" logcat -c
    for code in $codes; do
        "$ADB" -s "$2" shell am start -n "$APP/app.sc.term.MainActivity" --es test_qr "$code" >/dev/null 2>&1
        sleep 1
    done
}

by_qr() {
    "$UI" "$A" tap "追加"
    sleep 1
    "$UI" "$A" tap "> 対面 · QR"
    sleep 1
    "$UI" "$A" tap "> QR 単独表示"
    sleep 2
    carry "$A" "$B"
    sleep 2
    carry "$B" "$A"
    sleep 2
    carry "$A" "$B"
    "$UI" "$A" tap "続行"
}

by_invite() {
    "$UI" "$A" tap "追加"
    sleep 1
    "$UI" "$A" tap "> 遠隔 · 招待作成"
    sleep 2
    line=$("$ADB" -s "$A" logcat -d -s sc-test:I | sed -n 's/.* invite \(sc1:[a-z2-7]*\) \([0-9]*\).*/\1 \2/p' | tail -1)
    text=${line% *}
    digits=${line#* }
    "$UI" "$A" tap "待受"
    "$ADB" -s "$B" shell am start -n "$APP/app.sc.term.MainActivity" --es test_invite "$text" >/dev/null 2>&1
    "$UI" "$B" tap "追加"
    sleep 1
    "$UI" "$B" tap "> 遠隔 · 招待読込"
    sleep 1
    "$UI" "$B" tap "続行"
    sleep 1
    for digit in $(echo "$digits" | fold -w1); do
        "$UI" "$B" tap "key $digit"
    done
    "$UI" "$B" tap "key 確定"
}

"$ADB" -s "$A" logcat -c
"$ADB" -s "$B" logcat -c
case "$WAY" in
    qr) by_qr ;;
    invite) by_invite ;;
    *) echo "usage: device-enrol.sh <A> <B> qr | invite" >&2; exit 1 ;;
esac

START=$(date +%s)
"$UI" "$A" wait '$ kx --verify' 240
"$UI" "$B" wait '$ kx --verify' 240
echo "emoji on both after $(( $(date +%s) - START )) s"
"$UI" "$A" text | sed -n 's/^sas //p'
"$UI" "$B" text | sed -n 's/^sas //p'
