#!/usr/bin/env python3
"""Collects the licence texts that must travel with one deliverable: this
app's, the bundled material's, and those of every linked Rust crate, Go
module and Android library.
配布物 1 つに付けるライセンス文を集める。このアプリ、同梱物、リンクする全ての Rust の
部品、Go の部品、Android の部品のもの。

  collect-licenses.py <ios|android> <folder>
      index.tsv (group, title, licence, text files) and one file per text
  collect-licenses.py <mac|windows|linux-x86_64|linux-aarch64> <file>
      one text file: the components, then each distinct text once

Stops when a component has no licence text and no standard text fits.
文のない部品に、標準の文面も当てはまらないときは、止まる。
"""
import enum
import hashlib
import json
import os
import re
import subprocess
import sys
from typing import NamedTuple

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# The same override as tools/build-mailbox-app.sh. tools/build-mailbox-app.sh と同じ指定。
CORE = os.environ.get("SC_CORE", os.path.join(ROOT, "core"))
STANDARD_DIR = os.path.join(ROOT, "tools", "licenses")
LYREBIRD = os.path.join(ROOT, "build", "pt-src", "lyrebird")
# SC_PT_IOS names the bridge library's folder when it is in another tree (tools/build-ios.sh).
# ブリッジのライブラリーが別のツリーにあるときは、SC_PT_IOS がその場所。
IOS_BRIDGES = os.path.join(os.environ.get("SC_PT_IOS") or os.path.join(ROOT, "build", "pt-ios"), "licenses")
ANDROID = os.path.join(ROOT, "android")
JAVA_HOME = "/opt/homebrew/opt/openjdk@17"

GROUP_APP = "本アプリ"
GROUP_BUNDLED = "同梱物"
GROUP_RUST = "Rust 部品"
GROUP_GO = "Go 部品"
GROUP_ANDROID = "Android 部品"

# Files that carry licence terms, at the top of a component's folder.
# 部品のフォルダー直下にある、ライセンスの条件を書いたファイル。
LICENCE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICEN[CS]E|PATENTS|L?GPL)", re.I)
# Texts for crates that ship none (many are published without the file that
# sits at the top of their repository).
# 文を同梱しない部品のための文面（リポジトリの最上位にだけ置く部品が多い）。
STANDARD = {
    "Apache-2.0": "Apache-2.0.txt",
    "BSL-1.0": "BSL-1.0.txt",
    "MIT": "MIT.txt",
    "MPL-2.0": "MPL-2.0.txt",
}
EXPRESSION_WORDS = {"OR", "AND", "WITH"}
# Licences of the Android libraries, by the start of the group name.
# Android の部品のライセンス。グループ名の先頭で決める。
MAVEN_LICENCES = [
    ("androidx.", "Apache-2.0"),
    ("org.jetbrains", "Apache-2.0"),
    ("com.google.zxing", "Apache-2.0"),
    ("com.google.guava", "Apache-2.0"),
    ("com.journeyapps", "Apache-2.0"),
    ("net.java.dev.jna", "Apache-2.0 OR LGPL-2.1-or-later"),
]
MAVEN_COORDINATE = re.compile(r"([\w.-]+):([\w.-]+)(?::([\w.-]+))?(?: -> ([\w.-]+))?")
TEXT_ID_LEN = 16
TEXT_FILE = re.compile(r"^[0-9a-f]{16}\.txt$")
INDEX = "index.tsv"


class Form(enum.Enum):
    """What is written. 書き出す形。"""

    BUNDLE = 1  # a folder the apps read / アプリが読むフォルダー
    TEXT = 2  # one file for people / 人が読む 1 つのファイル


class Product(NamedTuple):
    crate: str  # the Rust crate the binary is built from
    triple: str
    go: tuple  # (GOOS, GOARCH, CGO_ENABLED) of the bridge helper, or ()
    form: Form


class Part(NamedTuple):
    group: str
    title: str
    licence: str
    texts: list  # the full texts, in order


PRODUCTS = {
    "ios": Product("sc-ffi", "aarch64-apple-ios", (), Form.BUNDLE),
    "android": Product("sc-ffi", "aarch64-linux-android", ("android", "arm64", "1"), Form.BUNDLE),
    "mac": Product("sc-mailbox-app", "aarch64-apple-darwin", ("darwin", "arm64", "0"), Form.TEXT),
    "windows": Product("sc-mailbox-app", "x86_64-pc-windows-gnu", ("windows", "amd64", "0"), Form.TEXT),
    "linux-x86_64": Product("sc-mailbox-app", "x86_64-unknown-linux-gnu", ("linux", "amd64", "0"), Form.TEXT),
    "linux-aarch64": Product("sc-mailbox-app", "aarch64-unknown-linux-gnu", ("linux", "arm64", "0"), Form.TEXT),
}


def read(path):
    with open(path, "rb") as file:
        return file.read().decode("utf-8", errors="replace").replace("\r\n", "\n")


def output(command, cwd, env=None):
    merged = dict(os.environ, **(env or {}))
    return subprocess.run(command, cwd=cwd, env=merged, capture_output=True, text=True, check=True).stdout


def texts_in(folder):
    """The licence files at the top of `folder`. `folder` 直下のライセンスのファイル。"""
    names = sorted(name for name in os.listdir(folder) if LICENCE_FILE.match(name))
    paths = [os.path.join(folder, name) for name in names]

    return [read(path) for path in paths if os.path.isfile(path)]


def standard_texts(package):
    """The standard texts for a crate without a licence file.
    ライセンスのファイルがない部品に当てる、標準の文面。"""
    expression = package["license"] or ""
    ids = [word for word in re.findall(r"[A-Za-z0-9.+-]+", expression) if word not in EXPRESSION_WORDS]
    known = [name for name in ids if name in STANDARD]
    # Every licence joined by AND binds; of those joined by OR, one is enough.
    # AND でつないだものは全てが要る。OR でつないだものは 1 つあれば足りる。
    needs_all = " AND " in expression
    if not known or (needs_all and len(known) != len(ids)):
        sys.exit(f"{package['name']} {package['version']}: no licence text for '{expression}'")

    holders = ", ".join(package["authors"]) or f"The {package['name']} Authors"

    return [read(os.path.join(STANDARD_DIR, STANDARD[name])).replace("{holders}", holders) for name in known]


def is_macro(package):
    """Macros run in the compiler and are not in the binary.
    マクロはコンパイラの中で動き、実行ファイルには入らない。"""
    return all("proc-macro" in target["kind"] for target in package["targets"])


def linked_packages(product):
    """The packages linked into the product: the normal dependencies of its crate.
    配布物にリンクされる部品。元の crate の、通常の依存をたどる。"""
    manifest = os.path.join(CORE, product.crate, "Cargo.toml")
    command = ["cargo", "metadata", "--format-version", "1", "--offline",
               "--filter-platform", product.triple, "--manifest-path", manifest]
    metadata = json.loads(output(command, CORE))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}

    seen = set()
    waiting = [next(key for key, package in packages.items() if package["name"] == product.crate)]
    while waiting:
        key = waiting.pop()
        if key in seen:
            continue
        seen.add(key)
        for dependency in nodes[key]["deps"]:
            linked = any(kind["kind"] is None for kind in dependency["dep_kinds"])
            if linked and not is_macro(packages[dependency["pkg"]]):
                waiting.append(dependency["pkg"])

    return [packages[key] for key in seen]


def is_ours(package):
    """This workspace's own crates; the code taken into core/vendor is not ours.
    このワークスペース自身の crate。core/vendor に取り込んだものは含めない。"""
    return package["source"] is None and "/vendor/" not in package["manifest_path"]


def rust_parts(packages):
    parts = []
    for package in sorted(packages, key=lambda item: (item["name"], item["version"])):
        if is_ours(package):
            continue
        texts = texts_in(os.path.dirname(package["manifest_path"])) or standard_texts(package)
        title = f"{package['name']} {package['version']}"
        parts.append(Part(GROUP_RUST, title, package["license"] or "", texts))

    return parts


def go_parts(go):
    """The bridge helper and the Go modules built into it.
    偽装ブリッジ用のプログラムと、それに入る Go の部品。"""
    goos, goarch, cgo = go
    env = {"GOOS": goos, "GOARCH": goarch, "CGO_ENABLED": cgo, "GOFLAGS": "-mod=mod"}
    template = "{{with .Module}}{{.Path}}\t{{.Version}}\t{{.Dir}}{{end}}"
    listed = output(["go", "list", "-deps", "-f", template, "./cmd/lyrebird"], LYREBIRD, env)
    goroot = output(["go", "env", "GOROOT"], LYREBIRD).strip()
    # Homebrew keeps Go's licence one folder above GOROOT.
    # Homebrew は、Go のライセンスを GOROOT の 1 つ上に置く。
    runtime = texts_in(goroot) or texts_in(os.path.dirname(goroot))

    parts = [
        Part(GROUP_BUNDLED, "lyrebird", "BSD-2-Clause, GPL-3.0-or-later", texts_in(LYREBIRD)),
        Part(GROUP_BUNDLED, "Go", "BSD-3-Clause", runtime),
    ]
    for line in sorted(set(listed.splitlines())):
        path, version, folder = line.split("\t")
        if version:
            parts.append(Part(GROUP_GO, f"{path} {version}", "", texts_in(folder)))

    return parts


def ios_bridge_parts():
    """What tools/build-pt-ios.sh collected for the bridge library.
    tools/build-pt-ios.sh が、ブリッジのライブラリーについて集めたもの。"""
    if not os.path.isdir(IOS_BRIDGES):
        sys.exit(f"{IOS_BRIDGES}: run tools/build-pt-ios.sh first")

    return [Part(GROUP_GO, name.replace("@", " "), "", texts_in(os.path.join(IOS_BRIDGES, name)))
            for name in sorted(os.listdir(IOS_BRIDGES))]


def maven_licence(group):
    for start, licence in MAVEN_LICENCES:
        if group.startswith(start):
            return licence

    sys.exit(f"{group}: licence not listed in MAVEN_LICENCES")


def android_parts():
    """The libraries Gradle packs into the release APK.
    Gradle が、配布用の APK に入れる部品。"""
    command = ["./gradlew", "-q", ":app:dependencies", "--configuration", "releaseRuntimeClasspath"]
    listed = output(command, ANDROID, {"JAVA_HOME": os.environ.get("JAVA_HOME", JAVA_HOME)})
    apache = read(os.path.join(STANDARD_DIR, STANDARD["Apache-2.0"]))

    found = set()
    for group, name, version, resolved in MAVEN_COORDINATE.findall(listed):
        # A BOM only pins versions; nothing of it is packed.
        # BOM は版を決めるだけで、中身は入らない。
        if not name.endswith("-bom"):
            found.add((group, name, resolved or version))

    return [Part(GROUP_ANDROID, f"{group}:{name} {version}", maven_licence(group), [apache])
            for group, name, version in sorted(found)]


def bundled_parts(product, crates):
    """Material that is not a package of any of the three ecosystems.
    3 つの仕組みのどれの部品でもない、同梱物。"""
    def folder_texts(folder, *names):
        return [read(os.path.join(CORE, folder, "licenses", name)) for name in names]

    parts = [Part(GROUP_BUNDLED, "M PLUS 1 Code", "OFL-1.1", folder_texts("sc-mailbox-app", "MPLUS1Code-OFL.txt"))]
    if product.form is Form.BUNDLE:
        icons = read(os.path.join(ROOT, "mock-app", "tools", "icons", "LICENSE-lucide"))
        parts.append(Part(GROUP_BUNDLED, "Lucide", "ISC", [icons]))
        sounds = read(os.path.join(STANDARD_DIR, "button-sounds-LICENSE.txt"))
        parts.append(Part(GROUP_BUNDLED, "button-sounds", "MIT", [sounds]))
    if "sc-ime" in crates:
        texts = folder_texts("sc-ime", "mozc-LICENSE.txt", "mozc-dictionary_oss-README.txt")
        parts.append(Part(GROUP_BUNDLED, "Mozc / IPAdic", "BSD-3-Clause, NAIST, ICOT", texts))
    if "sc-voice" in crates:
        world = folder_texts("sc-voice", "world-LICENSE.txt", "ooura-fft-NOTICE.txt", "world-macrodefinitions-MIT.txt")
        parts.append(Part(GROUP_BUNDLED, "libopus", "BSD-3-Clause", folder_texts("sc-voice", "libopus-COPYING.txt")))
        parts.append(Part(GROUP_BUNDLED, "WORLD", "BSD-3-Clause, MIT", world))

    return parts


def collect(name, product):
    packages = linked_packages(product)
    crates = {package["name"] for package in packages if is_ours(package)}

    parts = [Part(GROUP_APP, "SINSYO", "GPL-3.0-or-later", [read(os.path.join(ROOT, "LICENSE"))])]
    parts += bundled_parts(product, crates)
    parts += go_parts(product.go) if product.go else ios_bridge_parts()
    parts += rust_parts(packages)
    if name == "android":
        parts += android_parts()

    for part in parts:
        if not part.texts:
            sys.exit(f"{part.title}: no licence text found")

    # The groups in the order above, the bundled material together.
    # グループは上の順。同梱物はまとめる。
    order = [GROUP_APP, GROUP_BUNDLED, GROUP_RUST, GROUP_GO, GROUP_ANDROID]

    return sorted(parts, key=lambda part: order.index(part.group))


def text_id(text):
    return hashlib.sha256(text.encode()).hexdigest()[:TEXT_ID_LEN]


def write_bundle(parts, folder):
    """index.tsv and one file per distinct text, named by its hash.
    index.tsv と、文面ごとに 1 つのファイル（名前はハッシュ）。"""
    os.makedirs(folder, exist_ok=True)
    # Only what an earlier run wrote is removed.
    # 消すのは、前回の実行が書いたものだけ。
    for name in os.listdir(folder):
        if name == INDEX or TEXT_FILE.match(name):
            os.remove(os.path.join(folder, name))

    lines = []
    for part in parts:
        names = [f"{text_id(text)}.txt" for text in part.texts]
        for name, text in zip(names, part.texts):
            with open(os.path.join(folder, name), "w", encoding="utf-8") as file:
                file.write(text)
        lines.append("\t".join([part.group, part.title, part.licence, ",".join(names)]))

    with open(os.path.join(folder, INDEX), "w", encoding="utf-8") as file:
        file.write("\n".join(lines) + "\n")


def write_text(parts, path):
    """The components with the numbers of their texts, then each text once.
    部品と、その文面の番号。続けて、文面を 1 回ずつ。"""
    numbers = {}
    for part in parts:
        for text in part.texts:
            numbers.setdefault(text, len(numbers) + 1)

    lines = ["Third-party licences", "第三者のライセンス", ""]
    group = None
    for part in parts:
        if part.group != group:
            group = part.group
            lines += ["", f"== {group} =="]
        refs = ", ".join(f"[{numbers[text]}]" for text in part.texts)
        lines.append(f"{part.title} | {part.licence or '-'} | {refs}")
    for text, number in numbers.items():
        lines += ["", "", f"======== [{number}] ========", "", text.rstrip("\n")]

    with open(path, "w", encoding="utf-8") as file:
        file.write("\n".join(lines) + "\n")


def main():
    if len(sys.argv) != 3 or sys.argv[1] not in PRODUCTS:
        sys.exit(__doc__)

    name, out = sys.argv[1], sys.argv[2]
    product = PRODUCTS[name]
    parts = collect(name, product)
    if product.form is Form.BUNDLE:
        write_bundle(parts, out)
    else:
        write_text(parts, out)

    texts = {text for part in parts for text in part.texts}
    print(f"{name}: {len(parts)} components, {len(texts)} texts -> {out}")


if __name__ == "__main__":
    main()
