#!/usr/bin/env python3
"""Draws the app icons: a 2x2 grid, one cell lit, a keyhole in it. The PC
mailbox app (SINSYO Keeper) has an arrow into a tray instead.
アプリのアイコンを描く。2×2 の枠、1 マスが点灯し、そこに鍵穴。PC の預かり専用アプリ
（SINSYO Keeper）は、鍵穴の代わりに、受け皿へ下りる矢印。

  tools/make-icon.py      (needs Pillow)

Writes the iOS icon (PNG), the Android adaptive icon (vectors), and the
Keeper's icons (PNG for the macOS bundle, raw RGBA for the window).
iOS 用の PNG、Android 用のベクター、Keeper 用（macOS の .app 用の PNG と、ウィンドウ用の
RGBA）を書き出す。
"""
import enum
import os

from PIL import Image, ImageDraw

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
IOS_SET = f"{ROOT}/ios/Resources/App.xcassets/AppIcon.appiconset"
ANDROID_RES = f"{ROOT}/android/app/src/main/res"
KEEPER_ASSETS = f"{ROOT}/core/sc-mailbox-app/assets"

BACK = "#000000"
FRAME = "#D6E2DA"
LIT = "#4AF2A1"

# The drawing, on a 100x100 canvas. 図形。100×100 の面の上。
CELLS = [(19, 19), (54, 19), (19, 54)]
CELL = 27
STROKE = 5
LIT_BOX = (51.5, 51.5, 83.5, 83.5)
HOLE = (67.5, 63, 5.5)
SLOT = [(65, 65), (62.5, 78), (72.5, 78), (70, 65)]
# The Keeper's mark in the lit cell: an arrow down into a tray.
# Keeper の印。点灯するマスの中の、受け皿へ下りる矢印。
SHAFT = [(67.5, 57), (67.5, 70)]
HEAD = [(61.5, 65), (67.5, 71), (73.5, 65)]
TRAY = (58.5, 74.5, 76.5, 79)
MARK_STROKE = 4.5

IOS_SIZE = 1024
OVERSAMPLE = 4

# Android masks the icon down to the middle; keep the drawing inside it.
# Android は中央だけを残して切り抜く。図形をその内側に収める。
ANDROID_CANVAS = 108
ANDROID_SCALE = 0.62


class Mark(enum.Enum):
    KEYHOLE = "keyhole"
    TRAY = "tray"


def drawing(side, mark):
    """The icon, square to the edges. 端まで四角のアイコン。"""
    full = side * OVERSAMPLE
    unit = full / 100
    image = Image.new("RGB", (full, full), BACK)
    draw = ImageDraw.Draw(image)

    def box(left, top, right, bottom):
        return [left * unit, top * unit, right * unit, bottom * unit]

    half = STROKE / 2
    for x, y in CELLS:
        draw.rectangle(box(x - half, y - half, x + CELL + half, y + CELL + half), fill=FRAME)
        draw.rectangle(box(x + half, y + half, x + CELL - half, y + CELL - half), fill=BACK)

    draw.rectangle(box(*LIT_BOX), fill=LIT)
    if mark is Mark.TRAY:
        for line in (SHAFT, HEAD):
            draw.line([(x * unit, y * unit) for x, y in line], fill=BACK, width=round(MARK_STROKE * unit))
        draw.rectangle(box(*TRAY), fill=BACK)
        return image.resize((side, side), Image.LANCZOS)

    cx, cy, r = HOLE
    draw.ellipse(box(cx - r, cy - r, cx + r, cy + r), fill=BACK)
    draw.polygon([(x * unit, y * unit) for x, y in SLOT], fill=BACK)

    return image.resize((side, side), Image.LANCZOS)


def ios_png():
    os.makedirs(IOS_SET, exist_ok=True)
    drawing(IOS_SIZE, Mark.KEYHOLE).save(f"{IOS_SET}/icon.png")
    write(f"{IOS_SET}/Contents.json", IOS_CONTENTS)
    write(f"{os.path.dirname(IOS_SET)}/Contents.json", CATALOG_CONTENTS)


# macOS draws no mask: the rounded plate and its margin are part of the image.
# macOS は切り抜かない。角丸の板と余白も、画像の内に描く。
MAC_SIZE = 1024
MAC_PLATE = 824
MAC_RADIUS = 185
WINDOW_SIZE = 256


def keeper_icons():
    plate = drawing(MAC_PLATE, Mark.TRAY)
    mask = Image.new("L", (MAC_PLATE * OVERSAMPLE,) * 2, 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        [0, 0, MAC_PLATE * OVERSAMPLE, MAC_PLATE * OVERSAMPLE], MAC_RADIUS * OVERSAMPLE, fill=255
    )
    mac = Image.new("RGBA", (MAC_SIZE, MAC_SIZE), (0, 0, 0, 0))
    margin = (MAC_SIZE - MAC_PLATE) // 2
    mac.paste(plate, (margin, margin), mask.resize((MAC_PLATE, MAC_PLATE), Image.LANCZOS))

    os.makedirs(KEEPER_ASSETS, exist_ok=True)
    mac.save(f"{KEEPER_ASSETS}/icon-mac.png")
    # Raw pixels: the app needs no image decoder. 画素そのまま。アプリに画像の解読が要らない。
    with open(f"{KEEPER_ASSETS}/icon-{WINDOW_SIZE}.rgba", "wb") as out:
        out.write(drawing(WINDOW_SIZE, Mark.TRAY).convert("RGBA").tobytes())


IOS_CONTENTS = """{
  "images" : [ { "filename" : "icon.png", "idiom" : "universal", "platform" : "ios", "size" : "1024x1024" } ],
  "info" : { "author" : "xcode", "version" : 1 }
}
"""
CATALOG_CONTENTS = """{
  "info" : { "author" : "xcode", "version" : 1 }
}
"""


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as out:
        out.write(text)


def rect_path(left, top, right, bottom):
    return f"M{left},{top}H{right}V{bottom}H{left}Z"


def keyhole_path():
    cx, cy, r = HOLE
    circle = f"M{cx - r},{cy}a{r},{r} 0 1,0 {2 * r},0a{r},{r} 0 1,0 {-2 * r},0Z"
    slot = "M" + "L".join(f"{x},{y}" for x, y in SLOT) + "Z"
    return circle + slot


def vector(paths):
    shift = (ANDROID_CANVAS - 100 * ANDROID_SCALE) / 2
    body = "\n".join(f"        {p}" for p in paths)
    return f"""<?xml version="1.0" encoding="utf-8"?>
<!-- Made by tools/make-icon.py. tools/make-icon.py が作る。 -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="{ANDROID_CANVAS}dp" android:height="{ANDROID_CANVAS}dp"
    android:viewportWidth="{ANDROID_CANVAS}" android:viewportHeight="{ANDROID_CANVAS}">
    <group android:scaleX="{ANDROID_SCALE}" android:scaleY="{ANDROID_SCALE}"
        android:translateX="{shift}" android:translateY="{shift}">
{body}
    </group>
</vector>
"""


def android_vectors():
    frames = [
        f'<path android:pathData="{rect_path(x, y, x + CELL, y + CELL)}" '
        f'android:strokeColor="{FRAME}" android:strokeWidth="{STROKE}"/>'
        for x, y in CELLS
    ]
    lit = f'<path android:pathData="{rect_path(*LIT_BOX)}" android:fillColor="{LIT}"/>'
    hole = f'<path android:pathData="{keyhole_path()}" android:fillColor="{BACK}"/>'
    write(f"{ANDROID_RES}/drawable/ic_launcher_fg.xml", vector(frames + [lit, hole]))

    # One colour only: the keyhole has to be a real hole. 単色なので、鍵穴は実際に抜く。
    cut = (
        f'<path android:pathData="{rect_path(*LIT_BOX)}{keyhole_path()}" '
        f'android:fillType="evenOdd" android:fillColor="{FRAME}"/>'
    )
    write(f"{ANDROID_RES}/drawable/ic_launcher_mono.xml", vector(frames + [cut]))

    write(f"{ANDROID_RES}/drawable/ic_launcher_bg.xml", ANDROID_BACK)
    write(f"{ANDROID_RES}/mipmap-anydpi/ic_launcher.xml", ANDROID_ICON)


ANDROID_BACK = f"""<?xml version="1.0" encoding="utf-8"?>
<shape xmlns:android="http://schemas.android.com/apk/res/android">
    <solid android:color="{BACK}"/>
</shape>
"""
ANDROID_ICON = """<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@drawable/ic_launcher_bg"/>
    <foreground android:drawable="@drawable/ic_launcher_fg"/>
    <monochrome android:drawable="@drawable/ic_launcher_mono"/>
</adaptive-icon>
"""

if __name__ == "__main__":
    ios_png()
    android_vectors()
    keeper_icons()
