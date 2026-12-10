#!/usr/bin/env python3
"""Cuts the key sounds out of the button-sounds recordings (MIT, Josh Comeau).

  tools/make-sounds.py <folder with the .wav files of package/audio>

Each recording holds one press every second, from 1.0 s: the press itself for
0.2 s, then the release. The cuts are written for both phone apps.
button-sounds の録音から、キーの音を切り出す。録音は 1.0 秒から 1 秒ごとに 1 打で、
先頭 0.2 秒が押す音、続きが離す音。両方のアプリ用に書き出す。
"""
import array
import math
import os
import subprocess
import sys
import wave
from typing import NamedTuple

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUTPUTS = [
    os.path.join(ROOT, "ios", "Resources", "Sounds"),
    os.path.join(ROOT, "android", "app", "src", "main", "res", "raw"),
]
RATE = 48_000
PER_MS = RATE // 1000
PRESS_MS = 200
STROKE_MS = 1000
# What follows the last audible sample, faded out. 最後に聞こえる標本の後に残す長さ。消え際は絞る。
TAIL_MS = 50
FADE_MS = 10
# A sample counts as audible above this share of the cut's peak. 切り出しの最大値に対する、聞こえるとみなす割合。
AUDIBLE = 0.03
# The room's noise stays below this, of 32,768. 部屋の雑音は、これ（32,768 に対して）より小さい。
NOISE = 200


class Sound(NamedTuple):
    source: str
    name: str
    strokes: int
    # Press and release in one file, for sounds that are not keys. キー以外の音は、押すと離すを 1 つにする。
    whole: bool
    gain_db: float


SOUNDS = [
    Sound("sd-standard", "key", 7, False, 0.0),
    Sound("uhk-soft", "type", 6, False, 0.0),
    # The locks are recorded far louder than the keys. 錠の録音は、キーよりずっと大きい。
    Sound("lock-closed", "lock", 3, True, -9.0),
    Sound("lock-open", "unlock", 3, True, -9.0),
]


def samples(path):
    """The recording as mono 16-bit samples. 録音を、モノラル 16 ビットの標本にする。"""
    command = ["ffmpeg", "-v", "error", "-i", path, "-ac", "1", "-ar", str(RATE), "-f", "s16le", "-"]
    return array.array("h", subprocess.run(command, capture_output=True, check=True).stdout)


def cut(recording, start_ms, length_ms, gain_db):
    """One sound, ended shortly after it falls silent. 音 1 つ。静かになった少し後で切る。"""
    piece = recording[start_ms * PER_MS:(start_ms + length_ms) * PER_MS]
    floor = max(max(abs(value) for value in piece) * AUDIBLE, NOISE)
    last = max(index for index, value in enumerate(piece) if abs(value) >= floor)
    piece = piece[:last + TAIL_MS * PER_MS]
    gain = math.pow(10, gain_db / 20)
    fade = FADE_MS * PER_MS

    for index in range(len(piece)):
        left = len(piece) - index
        piece[index] = int(piece[index] * gain * min(1.0, left / fade))

    return piece


def write(piece, name):
    for folder in OUTPUTS:
        os.makedirs(folder, exist_ok=True)
        with wave.open(os.path.join(folder, name + ".wav"), "wb") as out:
            out.setnchannels(1)
            out.setsampwidth(2)
            out.setframerate(RATE)
            out.writeframes(piece.tobytes())


def main():
    folder = sys.argv[1]

    for sound in SOUNDS:
        recording = samples(os.path.join(folder, sound.source + ".wav"))

        for stroke in range(1, sound.strokes + 1):
            start = stroke * STROKE_MS
            if sound.whole:
                write(cut(recording, start, STROKE_MS, sound.gain_db), f"se_{sound.name}_{stroke}")
                continue
            write(cut(recording, start, PRESS_MS, sound.gain_db), f"se_{sound.name}_down_{stroke}")
            write(cut(recording, start + PRESS_MS, STROKE_MS - PRESS_MS, sound.gain_db), f"se_{sound.name}_up_{stroke}")


if __name__ == "__main__":
    main()
