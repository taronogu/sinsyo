#!/bin/sh
# Looks inside a build that is about to go to others for what must not ship:
# the builder's home folder, the core's diagnostics, the hooks for automated
# tests. An APK, AAB or IPA is unpacked first.
#   check-release.sh <file or folder>...
# 人に渡すビルドの中を調べる。ビルドした人のホームの場所、共通部品の診断、自動試験用の
# 仕掛けが残っていれば止まる。APK、AAB、IPA は展開してから調べる。
set -eu

# A home folder; the diagnostics crate; strings only the iPhone test hooks hold.
# ホームの場所、診断の部品の名前、iPhone の試験用の仕掛けだけが持つ文字列。
LEFT="$HOME/|/Users/[A-Za-z0-9._-]+/|android_logger|test-(scan|codes|keeper-code|picture|voice)|mesh-trace|sc-test:"
# The Android hooks are a constant in the app's code, not a string.
# Android の仕掛けは、文字列ではなくアプリのコードの定数。
HOOKS_FIELD="name          : 'TEST_HOOKS'"
HOOKS_ON="value         : true"
SHOWN=3

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
fail=0

# Folder to look into for one argument. 引数 1 つについて、調べるフォルダー。
opened() {
    case "$1" in
        *.apk | *.aab | *.ipa | *.zip)
            mkdir -p "$WORK/$2"
            unzip -q -o "$1" -d "$WORK/$2"
            echo "$WORK/$2"
            ;;
        *) echo "$1" ;;
    esac
}

strings_left() {
    LC_ALL=C grep -rlaE "$LEFT" "$1" | while read -r file; do
        echo "left in $file:"
        strings -a "$file" | LC_ALL=C grep -E "$LEFT" | cut -c1-120 | sort -u | head -n "$SHOWN"
    done
}

android_hooks() {
    dexdump=$(ls "${ANDROID_HOME:-$HOME/Library/Android/sdk}"/build-tools/*/dexdump 2>/dev/null | tail -1)

    find "$1" -name 'classes*.dex' | while read -r dex; do
        if [ -z "$dexdump" ]; then
            echo "cannot read the test-hook flag of $dex: no dexdump"
            continue
        fi
        if "$dexdump" "$dex" 2>/dev/null | LC_ALL=C grep -A3 "$HOOKS_FIELD" | grep -q "$HOOKS_ON"; then
            echo "test hooks are on in $dex"
        fi
    done
}

number=0
for given in "$@"; do
    number=$((number + 1))
    where=$(opened "$given" "$number")
    found=$(strings_left "$where"; android_hooks "$where")

    if [ -n "$found" ]; then
        echo "$given:"
        echo "$found" | sed "s|$WORK/$number/||"
        fail=1
    fi
done

if [ "$fail" != 0 ]; then
    echo "NOT fit to hand on" >&2
    exit 1
fi
echo "nothing left in $# item(s)"
