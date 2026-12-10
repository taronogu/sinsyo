#!/usr/bin/env python3
"""Splits the time to a direct link into its parts, from the logs of both
test devices that tools/device-link.sh saved, and counts the circuits of the
host by entry relay. Totals vary with the entry relays an install drew; the
parts tell which side waited.
tools/device-link.sh が保存した 2 台のログから、直接の接続までの時間を区間に分け、待つ側の
回線を入口の中継ごとに数える。合計は、インストールが引いた入口の中継で変わる。区間を見れば、
どちらの側が待ったかが分かる。

  link-segments.py <folder> <first round> <last round>

  ready -> ack   host's introduction points are up -> the dialer's
                 introduction is acknowledged
  ack -> made    -> the connection exists
  made -> up     -> the handshake is done
"""
import collections
import datetime
import re
import sys

STAMP = slice(6, 18)
PARTS = ("ready -> ack", "ack -> made", "made -> up")
SLOW_SECONDS = 10
CIRCUIT = re.compile(r"Circuit (built|timed out) (?:n_built=\d+ )?path=\[\"?([^\",\]]{10})")


def stamp(line):
    return datetime.datetime.strptime(line[STAMP], "%H:%M:%S.%f")


def first(lines, pattern, after=None):
    """Time of the first line matching `pattern`, later than `after`."""
    for line in lines:
        if not re.search(pattern, line):
            continue
        when = stamp(line)
        if after is None or when > after:
            return when
    return None


def seconds(start, end):
    if start is None or end is None:
        return None
    return (end - start).total_seconds()


def parts_of(host, dialer):
    ready = first(host, r"[23] good IPTs")
    ack = first(dialer, "awaiting rendezvous completion", ready) if ready else None
    made = first(host, "link: connection made")
    up = first(host, "link: up")
    return (seconds(ready, ack), seconds(ack, made), seconds(made, up))


def count_circuits(host, built, stalled):
    for line in host:
        found = CIRCUIT.search(line)
        if not found:
            continue
        counter = built if found.group(1) == "built" else stalled
        counter[found.group(2)] += 1


def show(value):
    return "    ?" if value is None else f"{value:5.1f}"


def summary(name, values):
    known = sorted(value for value in values if value is not None)
    if not known:
        return f"{name}: no data"
    median = known[len(known) // 2]
    slow = sum(value > SLOW_SECONDS for value in known)
    return f"{name}: median {median:.1f} s, longest {known[-1]:.1f} s, over {SLOW_SECONDS} s: {slow} of {len(known)}"


def main():
    folder, start, end = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    columns = [[], [], []]
    built, stalled = collections.Counter(), collections.Counter()

    for number in range(start, end + 1):
        host = open(f"{folder}/host-round-{number}.log", errors="replace").readlines()
        dialer = open(f"{folder}/dialer-round-{number}.log", errors="replace").readlines()
        parts = parts_of(host, dialer)
        for column, value in zip(columns, parts):
            column.append(value)
        count_circuits(host, built, stalled)
        text = "".join(host)
        print(
            f"round {number:2}: " + "  ".join(f"{name} {show(value)}" for name, value in zip(PARTS, parts)),
            f"| host: meetings failed {text.count('Could not connect rendezvous')},",
            f"uploads failed {text.count('failed to upload')},",
            f"first upload held: {text.count('first upload can wait: true')}",
        )

    for name, values in zip(PARTS, columns):
        print(summary(name, values))
    for relay in sorted(set(built) | set(stalled)):
        print(f"host entry relay {relay}: built {built[relay]}, timed out {stalled[relay]}")


if __name__ == "__main__":
    main()
