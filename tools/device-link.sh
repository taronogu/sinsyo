#!/bin/sh
# Times the direct link after the hosting device's app was killed and started
# again. Before: both devices are set up and registered, the dialing device
# has the chat open. Prints the seconds from opening the chat on the host to
# "直接" on its screen, for each round.
#   device-link.sh <host> <contact name on the host> [rounds [dialer <folder>]]
# With a dialer and a folder, the logs of both devices are saved per round
# (host-round-N.log, dialer-round-N.log) for tools/link-segments.py.
# 待つ側の端末のアプリを終了させて起動し直した後、直接の接続ができるまでの時間を測る。
# 前提: 2 台とも設定と登録が済み、掛ける側はトークを開いている。待つ側でトークを開いてから
# 画面に「直接」が出るまでの秒数を、回ごとに出す。
# 掛ける側の端末とフォルダーを渡すと、回ごとに 2 台のログを保存する
# （tools/link-segments.py 用）。
set -eu

HOST=$1
NAME=$2
ROUNDS=${3:-2}
DIALER=${4:-}
LOGS=${5:-}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ADB="$HOME/Library/Android/sdk/platform-tools/adb"
UI="$ROOT/tools/adbui.py"
APP=com.taronoguchi.sc
LINK_MAX=900

round=0
while [ "$round" -le "$ROUNDS" ]; do
    # Round 0 is the first publication; the later ones follow a restart.
    # 0 回目は初めての公開。それ以降は、起動し直した後。
    if [ "$round" -gt 0 ]; then
        "$ADB" -s "$HOST" shell am force-stop "$APP"
        sleep 20
        "$ADB" -s "$HOST" logcat -c
        if [ -n "$DIALER" ]; then
            "$ADB" -s "$DIALER" logcat -c
        fi
        "$ADB" -s "$HOST" shell am start -n "$APP/app.sc.term.MainActivity" >/dev/null 2>&1
        sleep 3
        "$UI" "$HOST" tap "key 1" "key 2" "key 3" "key 4" "key 5" "key 6" "key 7" "key 8" "key 確定"
        "$UI" "$HOST" wait '$ contacts' 120
    fi
    "$UI" "$HOST" tap "$NAME"
    START=$(date +%s)
    # The whole label: other lines on the screen contain the word too.
    # ラベル全体で待つ。画面のほかの行にも、この語が入っているため。
    "$UI" "$HOST" wait-label "直接" "$LINK_MAX"
    echo "round $round: linked after $(( $(date +%s) - START )) s"
    remade=$("$ADB" -s "$HOST" logcat -d -s sc-core:V | grep -c "missing previous key" || true)
    echo "round $round: keys made again: $remade"
    if [ -n "$LOGS" ]; then
        "$ADB" -s "$HOST" logcat -d -s sc-core:V > "$LOGS/host-round-$round.log"
        "$ADB" -s "$DIALER" logcat -d -s sc-core:V > "$LOGS/dialer-round-$round.log"
    fi
    # Long enough for the keys to be stored. 鍵が保存されるまで待つ。
    sleep 15
    round=$(( round + 1 ))
done
