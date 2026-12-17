"""Summarize results/: run counts per cell, and per traced trial the terminal's writes
to the pty master and what zsh had read when the SIGINT was generated.

Usage: uv run --no-project python -I scripts/analyze.py [table | CELL ...]
"""

import re
import statistics
import sys
from pathlib import Path

RESULTS = Path(__file__).resolve().parent.parent / "results"
START = b"\x1b[200~"


def decode(text):
    """Decode strace -xx or bpftrace %r output: \\xNN escapes, other bytes literal."""
    return re.sub(rb"\\x([0-9a-f]{2})", lambda m: bytes([int(m[1], 16)]), text.encode("latin-1"))


def rle(sizes):
    runs = []
    for size in sizes:
        if runs and runs[-1][0] == size:
            runs[-1][1] += 1
        else:
            runs.append([size, 1])
    return ", ".join(f"{s}" if n == 1 else f"{s}x{n}" for s, n in runs)


def trials(cell):
    rows = (cell / "trials.tsv").read_text().splitlines()[1:]
    return [dict(zip(("trial", "ran", "read", "noflsh", "settle"), map(int, r.split("\t")))) for r in rows]


def strace_writes(path):
    writes = []
    for line in path.read_text(encoding="latin-1").splitlines():
        m = re.match(r'\d+\s+([\d.]+) write\((\d+), "(.*)", (\d+)\) = (-?\d+)', line)
        if m:
            data = decode(m[3])[: max(int(m[5]), 0)]
            writes.append((float(m[1]), int(m[5]), data))
    return writes


def bpf_events(path):
    writes, reads, sig, after = [], [], None, None
    for line in path.read_text(encoding="latin-1").splitlines():
        kind, _, rest = line.partition(" ")
        if kind == "W":
            t, _tid, _fd, ret, *data = rest.split(" ", 4)
            writes.append((int(t), int(ret)))
        elif kind == "R":
            t, _fd, n, data = rest.split(" ", 3)
            reads.append((int(t), int(n), None if data == "?" else decode(data)))
        elif kind == "S":
            sig = int(rest)
        elif kind == "A":
            after = int(rest)
    return writes, reads, sig, after


def describe_strace(trial_dir):
    writes = strace_writes(trial_dir / "strace.txt")
    if not writes:
        return "no writes traced"
    where = next(((i, w[2].index(b"\x03")) for i, w in enumerate(writes) if b"\x03" in w[2]), None)
    starts = sum(w[2].count(START) for w in writes)
    total = sum(w[1] for w in writes)
    text = f"{len(writes)} writes, {total} B: {rle([w[1] for w in writes])}; {starts} opening marker(s)"
    if where:
        text += f"; U+0003 in write {where[0] + 1} at byte {where[1]}"
    else:
        text += "; no U+0003 delivered"
    return text


def describe_bpf(trial_dir):
    writes, reads, sig, after = bpf_events(trial_dir / "bpf.txt")
    if not writes:
        return "no writes traced"
    t0 = writes[0][0]
    gaps = [(b[0] - a[0]) / 1000 for a, b in zip(writes, writes[1:])]
    text = f"{len(writes)} writes ({rle([w[1] for w in writes])})"
    if gaps:
        text += (f", first gap {gaps[0]:.0f} us, then median {statistics.median(gaps):.0f} us,"
                 f" max {max(gaps):.0f} us")
    if sig is None:
        return text + "; no SIGINT"
    before = [r for r in reads if r[0] < sig]
    stream = b"".join(r[2] if r[2] is not None else b"?" for r in before)
    marker = b"[200~" in stream
    text += (f"; SIGINT {(sig - t0) / 1000:.0f} us after first write; zsh had read "
             f"{sum(r[1] for r in before)} B ({'incl.' if marker else 'not'} opening marker), "
             f"{after} B after")
    return text


def main(names):
    cells = [RESULTS / n for n in names] if names else sorted(p for p in RESULTS.iterdir() if p.is_dir())
    for cell in cells:
        if not (cell / "trials.tsv").exists():
            print(f"{cell.name}: no trials.tsv")
            continue
        rows = trials(cell)
        reads = sorted({r["read"] for r in rows})
        print(f"{cell.name}: ran {sum(r['ran'] for r in rows)}/{len(rows)}, "
              f"noflsh at prompt {sum(r['noflsh'] for r in rows)}/{len(rows)}, "
              f"zsh read {reads if len(reads) <= 4 else f'{reads[0]}..{reads[-1]}'} B")
        for r in rows:
            trial_dir = cell / f"trial-{r['trial']}"
            if (trial_dir / "strace.txt").exists():
                print(f"  trial {r['trial']} ran={r['ran']}: {describe_strace(trial_dir)}")
            elif (trial_dir / "bpf.txt").exists():
                print(f"  trial {r['trial']} ran={r['ran']}: {describe_bpf(trial_dir)}")




def table():
    """Markdown table of the untraced cells: later line ran, stock and noflsh."""
    print("| Terminal | Payload | Stock ran | `stty noflsh` ran |")
    print("| --- | --- | --- | --- |")
    for terminal in ("wezterm", "stterm", "gnome-terminal", "kitty"):
        for payload in ("short", "large-start", "large-3k", "large-5k", "large-middle", "large-end"):
            counts = []
            for rc in ("stock", "noflsh"):
                cell = RESULTS / f"{terminal}-{payload}-{rc}"
                if (cell / "trials.tsv").exists():
                    rows = trials(cell)
                    counts.append(f"{sum(r['ran'] for r in rows)}/{len(rows)}")
                else:
                    counts.append("")
            if any(counts):
                print(f"| {terminal} | {payload} | {counts[0]} | {counts[1]} |")


if __name__ == "__main__":
    if sys.argv[1:] == ["table"]:
        table()
    else:
        main(sys.argv[1:])
