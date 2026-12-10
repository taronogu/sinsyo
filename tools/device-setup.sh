#!/bin/sh
# Installs the debug build on one test device and runs first-run setup with
# the test passcode 12345678.
#   device-setup.sh <serial> [direct | snowflake | obfs4 <file of bridge lines>]
# 試験機 1 台に試験版を入れ、試験用のパスコード 12345678 で初回設定を行う。
set -eu

SERIAL=$1
ROUTE=${2:-direct}
LINES=${3:-}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
APP=com.taronoguchi.sc
UI="$ROOT/tools/adbui.py"

"$ADB" -s "$SERIAL" uninstall "$APP" >/dev/null 2>&1 || true
"$ADB" -s "$SERIAL" install "$ROOT/android/app/build/outputs/apk/debug/app-debug.apk" | tail -1
"$ADB" -s "$SERIAL" shell dumpsys package "$APP" | grep -m1 versionCode
# The scripts find the screens by their Japanese wording; SC_LANG=en shows the
# English ones. Android 12 has no such setting and follows the device.
# スクリプトは日本語の文言で画面を探す。SC_LANG=en で英語の画面になる。Android 12 には
# この設定がなく、端末の言語に従う。
"$ADB" -s "$SERIAL" shell cmd locale set-app-locales "$APP" --locales "${SC_LANG:-ja}" >/dev/null 2>&1 || true
"$ADB" -s "$SERIAL" shell input keyevent KEYCODE_WAKEUP
"$ADB" -s "$SERIAL" shell wm dismiss-keyguard
"$ADB" -s "$SERIAL" shell svc power stayon usb
"$ADB" -s "$SERIAL" shell am start -n "$APP/app.sc.term.MainActivity" >/dev/null
sleep 4

case "$ROUTE" in
    direct) "$UI" "$SERIAL" tap "> 直接接続" ;;
    snowflake) "$UI" "$SERIAL" tap "> Snowflake 経由" ;;
    obfs4)
        "$UI" "$SERIAL" tap "> obfs4 ブリッジ経由"
        sleep 1
        # Bridge lines hold no single quotes, so they pass through the device shell whole.
        # ブリッジの行に単一引用符はないので、端末のシェルをそのまま通る。
        "$ADB" -s "$SERIAL" shell "am start -n $APP/app.sc.term.MainActivity --es test_bridges '$(cat "$LINES")'" >/dev/null
        sleep 2
        "$UI" "$SERIAL" tap "次頁"
        ;;
esac
sleep 1

# The passcode, typed twice, and no panic PIN. パスコードを 2 回入力し、パニック削除 PIN は付けない。
for _ in 1 2; do
    "$UI" "$SERIAL" tap "key 1" "key 2" "key 3" "key 4" "key 5" "key 6" "key 7" "key 8" "key 確定"
    sleep 1
done
"$UI" "$SERIAL" tap "key 確定"
START=$(date +%s)
"$UI" "$SERIAL" wait '$ contacts' 320
echo "set up in $(( $(date +%s) - START )) s"
