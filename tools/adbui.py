#!/usr/bin/env python3
"""Drives the app on a test device through adb: tap by label, read the screen.
adb で試験機のアプリを操作する。ラベルを指定してタップし、画面の文字を読む。

  adbui.py <serial> tap <label> [<label> ...]
  adbui.py <serial> text            # all visible text
  adbui.py <serial> wait <text> [seconds]        # some label contains the text
  adbui.py <serial> wait-label <text> [seconds]  # some label is the text
  adbui.py <serial> type <string>   # on the app's own keyboard: a-z, 0-9, - . ,
"""
import html
import os
import re
import subprocess
import sys
import time

ADB = os.environ.get("ADB") or os.path.expanduser("~/Library/Android/sdk/platform-tools/adb")
# A value holding a double quote comes in single quotes (Android 17).
# 二重引用符を含む値は、単一引用符で囲まれて出る（Android 17）。
VALUE = r"""(?:"([^"]*)"|'([^']*)')"""
NODE = re.compile(r'<node [^>]*?text=' + VALUE + r'[^>]*?content-desc=' + VALUE + r'[^>]*?bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"')


def adb(serial, *args):
    return subprocess.run([ADB, "-s", serial, *args], capture_output=True, text=True).stdout


def nodes(serial):
    adb(serial, "shell", "uiautomator", "dump", "/sdcard/ui.xml")
    xml = adb(serial, "shell", "cat", "/sdcard/ui.xml")
    unescape = html.unescape
    return [(unescape(m.group(1) or m.group(2) or ""), unescape(m.group(3) or m.group(4) or ""), [int(m.group(i)) for i in range(5, 9)]) for m in NODE.finditer(xml)]


def tap(serial, label):
    for text, desc, (x1, y1, x2, y2) in nodes(serial):
        if label in (text, desc):
            adb(serial, "shell", "input", "tap", str((x1 + x2) // 2), str((y1 + y2) // 2))
            return True
    return False


def screen_text(serial):
    return [text or desc for text, desc, _ in nodes(serial) if text or desc]


def wait(serial, rest, matches):
    deadline = time.time() + float(rest[1] if len(rest) > 1 else 60)
    while time.time() < deadline:
        if any(matches(line) for line in screen_text(serial)):
            return
        time.sleep(1)
    sys.exit(f"timed out waiting for: {rest[0]}")


REREAD_EVERY = 8


def centers(serial):
    return {desc: ((x1 + x2) // 2, (y1 + y2) // 2) for _, desc, (x1, y1, x2, y2) in nodes(serial) if desc}


def switch(serial, keys, wanted):
    """Taps the first key of `wanted` that is on show, then reads the keys again.
    `wanted` のうち表示中の最初のキーを押し、キーを読み直す。"""
    for name in wanted:
        if name in keys:
            adb(serial, "shell", "input", "tap", *map(str, keys[name]))
            time.sleep(0.5)
            return centers(serial)
    sys.exit(f"no key to switch with: {wanted}")


def type_text(serial, text):
    """Types on the app's own keyboard. Letters go in on the Latin keys, the
    rest on the sign keys.
    アプリ内のキーボードで入力する。英字は英字のキー、それ以外は記号のキーで入れる。"""
    keys = centers(serial)
    if not any(name.startswith("kb ") for name in keys):
        keys = switch(serial, keys, ["entry"])
    for count, char in enumerate(text):
        # A field that wraps to another line moves the keys below it.
        # 入力欄が次の行に折り返すと、下のキーの位置が動く。
        if count % REREAD_EVERY == REREAD_EVERY - 1:
            keys = centers(serial)
        # The space key is on every layout. 空白のキーは、どの配列にもある。
        if char == " " and "kb space" in keys:
            adb(serial, "shell", "input", "tap", *map(str, keys["kb space"]))
            time.sleep(0.15)
            continue
        letter = char.isalpha()
        ready = f"kb {char}" in keys and not (letter and "kb to-latin" in keys)
        if not ready:
            ways = ["kb to-letters", "kb to-latin"] if letter else ["kb to-signs"]
            keys = switch(serial, keys, ways)
        if f"kb {char}" not in keys:
            sys.exit(f"no key for: {char}")
        adb(serial, "shell", "input", "tap", *map(str, keys[f"kb {char}"]))
        time.sleep(0.15)


def main():
    serial, command, *rest = sys.argv[1:]
    if command == "tap":
        for label in rest:
            if not tap(serial, label):
                sys.exit(f"not on screen: {label}")
    elif command == "text":
        print("\n".join(screen_text(serial)))
    elif command == "wait":
        wait(serial, rest, lambda line: rest[0] in line)
    elif command == "wait-label":
        wait(serial, rest, lambda line: rest[0] == line)
    elif command == "type":
        type_text(serial, rest[0])


if __name__ == "__main__":
    main()
