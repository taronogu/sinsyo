#!/usr/bin/env python3
"""Make the icons and the dot map of both apps from the approved mock.

Icons: Lucide (ISC), drawn with square ends as the mock does. The dot map is
the one behind the mock's lock screen.
アイコンと点描の地図を、承認済みのモックから両方のアプリ用に作る。
"""
import json, math, os, re

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOURCE = f"{ROOT}/mock-app/tools/icons"
IOS = f"{ROOT}/ios/Resources/Icons.xcassets"
ANDROID = f"{ROOT}/android/app/src/main/res/drawable"
ICONS = ["check", "clock", "corner-down-left", "delete", "eye", "flame", "forward", "globe", "hourglass",
         "image", "mailbox", "message-square", "mic", "radio", "send", "skull", "users"]
STROKE = "stroke-width='2' stroke-linecap='square' stroke-linejoin='miter'"


def attrs(tag):
    return dict(re.findall(r'([\w-]+)="([^"]*)"', tag))


def circle(cx, cy, r):
    return f"M{cx - r},{cy}a{r},{r} 0 1,0 {2 * r},0a{r},{r} 0 1,0 {-2 * r},0z"


def path_of(kind, a):
    """One SVG shape as path data. SVG の図形 1 つを、パスのデータにする。"""
    if kind == "path":
        return a["d"]
    if kind == "circle":
        return circle(float(a["cx"]), float(a["cy"]), float(a["r"]))
    if kind == "line":
        return f"M{a['x1']},{a['y1']}L{a['x2']},{a['y2']}"
    if kind == "polyline":
        points = re.findall(r"[-\d.]+", a["points"])
        pairs = [f"{points[i]},{points[i + 1]}" for i in range(0, len(points), 2)]
        return "M" + "L".join(pairs)
    if kind == "rect":
        x, y, w, h, r = (float(a.get(k, 0)) for k in ("x", "y", "width", "height", "rx"))
        return (f"M{x + r},{y}h{w - 2 * r}a{r},{r} 0 0,1 {r},{r}v{h - 2 * r}a{r},{r} 0 0,1 {-r},{r}"
                f"h{-(w - 2 * r)}a{r},{r} 0 0,1 {-r},{-r}v{-(h - 2 * r)}a{r},{r} 0 0,1 {r},{-r}z")
    raise ValueError(kind)


def shapes(name):
    text = open(f"{SOURCE}/lucide-{name}.svg").read().split(">", 2)[2]
    found = re.findall(r"<(path|circle|line|polyline|rect)\b([^>]*)/>", text, re.S)
    return [path_of(kind, attrs(rest)) for kind, rest in found]


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    open(path, "w").write(text)


def icons():
    write(f"{IOS}/Contents.json", json.dumps({"info": {"author": "xcode", "version": 1}}, indent=2) + "\n")
    for name in ICONS:
        paths = shapes(name)
        key = name.replace("-", "_")
        body = "".join(f"<path d='{d}'/>" for d in paths)
        svg = (f"<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' "
               f"fill='none' stroke='#000' {STROKE}>{body}</svg>\n")
        write(f"{IOS}/{key}.imageset/{key}.svg", svg)
        contents = {
            "images": [{"filename": f"{key}.svg", "idiom": "universal"}],
            "info": {"author": "xcode", "version": 1},
            "properties": {"preserves-vector-representation": True, "template-rendering-intent": "template"},
        }
        write(f"{IOS}/{key}.imageset/Contents.json", json.dumps(contents, indent=2) + "\n")
        rows = "".join(
            f'    <path android:pathData="{d}" android:strokeColor="#FFFFFFFF" android:strokeWidth="2"\n'
            f'        android:strokeLineCap="square" android:strokeLineJoin="miter" />\n' for d in paths)
        write(f"{ANDROID}/ic_{key}.xml",
              '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
              '    android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">\n'
              f"{rows}</vector>\n")


def dot_rows():
    """The map's dots as rows of '#' and '.'. 地図の点を、'#' と '.' の行にする。"""
    page = open(f"{ROOT}/mock-app/tools/screens/D-Lock.dc.html").read()
    dots = [(float(x), float(y)) for x, y in re.findall(r'<circle cx="([\d.]+)" cy="([\d.]+)" r="1.2"', page)]
    xs, ys = sorted({x for x, _ in dots}), sorted({y for _, y in dots})
    step_x = (xs[-1] - xs[0]) / round((xs[-1] - xs[0]) / 4.22)
    step_y = (ys[-1] - ys[0]) / (len(ys) - 1)
    width = round((xs[-1] - xs[0]) / step_x) + 1
    rows = [["."] * width for _ in ys]
    for x, y in dots:
        rows[round((y - ys[0]) / step_y)][round((x - xs[0]) / step_x)] = "#"
    return ["".join(row) for row in rows]


def dot_map():
    rows = dot_rows()
    head = "// Made by tools/gen-ui-assets.py. tools/gen-ui-assets.py が作る。\n"
    swift = head + "let dotMapRows: [String] = [\n" + "".join(f'    "{row}",\n' for row in rows) + "]\n"
    write(f"{ROOT}/ios/ScTerm/DotMap.swift", swift)
    kotlin = head + "package app.sc.term\n\nval dotMapRows = listOf(\n" + "".join(f'    "{row}",\n' for row in rows) + ")\n"
    write(f"{ROOT}/android/app/src/main/java/app/sc/term/DotMap.kt", kotlin)


icons()
dot_map()
