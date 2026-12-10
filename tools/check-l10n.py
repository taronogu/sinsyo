#!/usr/bin/env python3
"""Check the English table against the wording in the code.

Every `t("…")` in the phone apps needs a line in l10n/en.tsv, every line needs
a user, and both sides of a line must take the same values.

画面の文言と英語の表を突き合わせる。コードの `t("…")` には表の行が要り、表の行には
使う場所が要り、値の入る場所は両側で同じでなければならない。
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TABLE = ROOT / "l10n" / "en.tsv"
SOURCES = ("ios/ScTerm/*.swift", "android/app/src/main/java/app/sc/term/*.kt")

# A call of t(), not a name that ends in t (Text, Int).
# t() の呼び出し。t で終わる名前（Text、Int）は除く。
CALL = re.compile(r'(?<![A-Za-z0-9_])t\("((?:[^"\\]|\\.)*)"')
# The groups of the licence list reach t() as data.
# ライセンス一覧のまとまりの名前は、データとして t() に渡る。
GROUPS_FILE = ROOT / "tools" / "collect-licenses.py"
GROUP = re.compile(r'^GROUP_\w+ = "([^"]+)"', re.MULTILINE)
SLOT = re.compile(r"\{\d\}")
JAPANESE = re.compile(r"[぀-ヿ一-鿿]")
COMMENT = "#"
SEPARATOR = "\t"


def used_keys():
    keys = set()
    for pattern in SOURCES:
        for path in ROOT.glob(pattern):
            keys.update(CALL.findall(path.read_text(encoding="utf-8")))
    keys.update(GROUP.findall(GROUPS_FILE.read_text(encoding="utf-8")))

    return keys


def table_pairs():
    pairs = {}
    for line in TABLE.read_text(encoding="utf-8").split("\n"):
        if not line or line.startswith(COMMENT):
            continue
        source, _, english = line.partition(SEPARATOR)
        pairs[source] = english
    return pairs


def slots_differ(source, english):
    return sorted(SLOT.findall(source)) != sorted(SLOT.findall(english))


def problems():
    used = used_keys()
    pairs = table_pairs()
    found = [f"no English: {key!r}" for key in sorted(used - pairs.keys())]
    found += [f"not used: {key!r}" for key in sorted(pairs.keys() - used)]
    for source, english in pairs.items():
        if not english:
            found.append(f"empty: {source!r}")
        if slots_differ(source, english):
            found.append(f"values differ: {source!r}")
        if JAPANESE.search(english):
            found.append(f"Japanese left: {source!r}")
    return found


def main():
    found = problems()
    for line in found:
        print(line)
    print(f"{len(table_pairs())} lines, {len(found)} problems")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
