#!/bin/sh
# Takes the pictures for the stores from the mock app in a simulator: the
# app's own screens with made-up data, no label, a fixed clock.
#   store-shots.sh <simulator id> <mock app> <folder> [ja | en]
# ストア用の写しを、シミュレーターのモックのアプリから撮る。アプリの画面そのものに、作った
# データを入れたもの。項目名は出さず、時計は固定。
set -eu

SIM=$1
MOCK=$2
OUT=$3
LANGUAGE=${4:-ja}
APP=com.taronoguchi.sc.mock

# File name, a tab, then the mock entry (ios/Mock/MockItems.swift) by name.
# ファイルの名前、タブ、モックの項目の名前。
shots() {
    cat <<'EOF'
contacts	連絡先 / 一覧 · 受信完了
talk	トーク / 全種類の行 · 保管役経由
verify	登録 · 番号 / 絵記号の照合
code	登録 · 番号 / 番号表示
qr	登録 · QR / QR 表示 · Bluetooth 併用
mailboxes	保管役 / 一覧
public	保管役 / 公開の保管役を追加
local	LOCAL / トーク
local-list	LOCAL / 連絡先
lock	解錠 / パスコード入力
group	グループ / トーク
setup	初回設定 / 接続方法の選択
settings	設定 / 初期値
keeper	保管専用 / 保管中 · 接続確認済み
help	設定 / ヘルプ 1
add	登録 / 登録方法の一覧
role	登録 · 番号 / 役割の選択
code-entry	登録 · 番号 / 番号入力
name	登録 · 番号 / 名前の入力
mode	モード / 切替 · INTERNET で使用中
invite	登録 · 招待 / 招待の表示
EOF
}

xcrun simctl bootstatus "$SIM" -b >/dev/null
xcrun simctl install "$SIM" "$MOCK"
xcrun simctl status_bar "$SIM" override --time "9:41" --batteryState charged --batteryLevel 100 \
    --cellularBars 4 --wifiBars 3 --dataNetwork wifi
mkdir -p "$OUT"
# The first launch after an install draws late: one run before the pictures.
# インストール直後の起動は描画が遅い。撮る前に 1 回起動しておく。
xcrun simctl launch --terminate-running-process "$SIM" "$APP" >/dev/null
sleep 5

shots | while IFS='	' read -r file item; do
    SIMCTL_CHILD_SC_MOCK_BARE=1 SIMCTL_CHILD_SC_MOCK_ITEM="$item" \
        xcrun simctl launch --terminate-running-process "$SIM" "$APP" -AppleLanguages "($LANGUAGE)" >/dev/null
    sleep 3
    xcrun simctl io "$SIM" screenshot "$OUT/$file.png" 2>/dev/null
done
xcrun simctl terminate "$SIM" "$APP"
echo "$(ls "$OUT" | wc -l | tr -d ' ') pictures in $OUT"
