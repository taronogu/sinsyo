#!/bin/sh
# Switches test devices that show the contact list to local mode and opens
# them again with the test passcode (spec 18.1). The permissions are granted
# beforehand, so no system question interrupts.
#   device-local.sh <serial>...
# 連絡先の一覧を表示している試験機を、ローカルモードに切り替え、試験用のパスコードで開き直す。
# 権限は前もって与えるので、OS の確認は出ない。
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
APP=com.taronoguchi.sc
UI="$ROOT/tools/adbui.py"

for SERIAL in "$@"; do
    for permission in BLUETOOTH_SCAN BLUETOOTH_ADVERTISE BLUETOOTH_CONNECT POST_NOTIFICATIONS; do
        # Android 12 has no permission for notices. Android 12 には、通知の権限がない。
        "$ADB" -s "$SERIAL" shell pm grant "$APP" "android.permission.$permission" 2>/dev/null || true
    done
    "$ADB" -s "$SERIAL" shell svc bluetooth enable >/dev/null
    "$UI" "$SERIAL" tap "モード"
    sleep 1
    "$UI" "$SERIAL" tap "切替"
    sleep 2
    "$UI" "$SERIAL" tap "key 1" "key 2" "key 3" "key 4" "key 5" "key 6" "key 7" "key 8" "key 確定"
    "$UI" "$SERIAL" wait '$ contacts' 30
    "$UI" "$SERIAL" text | head -2 | tr '\n' ' '
    echo
done
