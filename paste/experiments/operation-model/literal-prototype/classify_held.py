"""Sweeps and classification for the held-variant campaign. Written after the data, so not frozen.

    uv run --offline --no-project python -I classify_held.py ROWS_DIR OUT_CLASSES.tsv

Prints the evidence that analyse_held.py's report does not carry, checks every trial of the measured arms against the
contract's admission rule, and writes the classes file for analyse_held.py (--classes): one row per measured cell
whose letter differs from D2. When none differs the file holds only its header. The sweeps:

  admission      every deferred-held trial: ICANON without EXTPROC at admission, the whole wire accepted by the first call,
                 no refusal, begun line + wire <= 4,095, state at the gate (pending, flip, read queue) = (wire, wire,
                 filler + begun line).
  stability      cells whose valid trials do not all give one letter.
  release        the 328 cells noncanonical when room appears: the settings flag in the trace at the first sample where
                 nothing was pending, and the read-queue length then (a queue still holding more than the begun line means the
                 run was released while the reader was still draining).
  mechanisms     one member per mechanism, printed in full for the hand check: the six literal-to-unsafe Python readline
                 cells, a zsh `read` unsafe cell, a Python `input()` NUL stall, a pasted ^S cell.
"""

import csv
import json
import sys
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))
import analyse  # noqa: E402
import analyse_held as ah  # noqa: E402
import held  # noqa: E402

CANON = 4095


def valid(c):
    return [r for r in c["trials"] if r.get("validity", "valid") == "valid"]


def admission(cells):
    n = bad = canon = 0
    for c in cells:
        filler, prefix = held.queue_bytes(c["queue"])
        for r in valid(c):
            d, n = r["detail"], n + 1
            s, st = d["settings_at_admission"], d["state_before_admission"]
            wire = d["wire_len"]
            ok = (s["ICANON"] and not s["EXTPROC"] if c["canonical_at_admission"] == "yes" else True)
            ok &= d["calls"][0][2] == wire and d["accepted"] == wire and not d["refused"]
            ok &= len(prefix) + wire <= CANON
            ok &= tuple(r["state_at_gate"] if "state_at_gate" in r else d["state_at_gate"]) == (wire, wire, len(filler) + len(prefix))
            canon += bool(s["ICANON"] and not s["EXTPROC"])
            bad += not ok
            if not ok:
                print("  violates:", r["id"], d["calls"], d.get("state_at_gate"))
    return n, canon, bad


def release(cells):
    """The sampler reads the read-queue state first and the settings right after, in the same sample, so a flags record up
    to 2 ms after the sample's `lit` record belongs to that sample."""
    out = Counter()
    for c in cells:
        _, prefix = held.queue_bytes(c["queue"])
        for r in valid(c):
            tty = r["trace"]["tty"]
            seen = False
            at = None
            for rec in tty:
                if rec[1] == "lit":
                    seen = seen or rec[2] > 0
                    if seen and rec[2] == 0:
                        at = rec
                        break
            if at is None:
                out["no release sample"] += 1
                continue
            flags = [rec[2] for rec in tty if rec[1] == "flags" and rec[0] <= at[0] + 2][-1]
            out["released with ICANON off" if flags[0] == "-" else "released with ICANON on"] += 1
            out["queue still above the begun line (mid-drain)" if at[4] > len(prefix) else "queue at the begun line (drained)"] += 1
    return out


def show(title, c):
    print(f"--- {title}: {c['queue']} {c['reader']} {c['transition']} {c['paste']} D2 {c['D2']} measured {c['M_letter']} {c['M_reps']}")
    r = valid(c)[0]
    for k in ("outcome", "value_text", "unsubmitted_lines", "statuses_before_commit", "statuses_after_commit", "stall_cause",
              "settings_before_commit", "stopped_samples", "paste_state", "processed_at_gate"):
        print(f"   {k}: {r.get(k)}")
    print(f"   trace tty: {json.dumps(r['trace']['tty'])[:420]}")
    print(f"   output tail: {str(r.get('output_tail'))[-160:]}")


def main(argv):
    rows = analyse.load_rows(argv[0])
    cells = ah.build(rows)
    new = [c for c in cells if c["cell_class"] == "newly-admitted"]
    ctl = [c for c in cells if c["cell_class"] == "split-newline-control"]
    n, canon, bad = admission(new)
    print(f"admission sweep: {n} trials of the 1,403 cells, {canon} canonical at admission, {bad} break the rule")
    unstable = [c for c in new + ctl if len(set(r["outcome"] for r in valid(c))) != 1]
    print(f"cells whose valid trials do not all agree: {len(unstable)} of {len(new) + len(ctl)}")
    rel = release([c for c in new if c["canonical_at_release"] == "no"])
    print(f"release sweep, 328 cells ({sum(len(valid(c)) for c in new if c['canonical_at_release'] == 'no')} trials): {dict(rel)}")
    rel_yes = release([c for c in new if c["canonical_at_release"] == "yes" and c["reader"] != "cat"][:200])
    print(f"release sweep, first 200 canonical-at-release cells (non-cat): {dict(rel_yes)}")
    pick = lambda f: next(c for c in new if f(c))  # noqa: E731
    for c in [c for c in cells if c["existing_6_18"] == "L" and c["D2"] == "U"][:2]:
        show("literal-to-unsafe readline", c)
    show("zsh read unsafe", pick(lambda c: c["reader"] == "zsh-read" and c["D2"] == "U"))
    show("python input NUL stall", pick(lambda c: c["reader"] == "python-input" and c["D2"] == "S"))
    show("pasted ^S literal", pick(lambda c: c["paste"] == "ctrl-s" and c["D2"] == "L" and c["reader"] == "zsh-editor"))
    show("release schedule, mid-drain", pick(lambda c: c["canonical_at_release"] == "no" and c["reader"] == "bash-read-e" and c["D2"] == "L"))
    dis = [c for c in new + ctl if not c["agree"]]
    with open(argv[1], "w", newline="") as f:
        w = csv.writer(f, delimiter="\t", lineterminator="\n")
        w.writerow(["comparison", "queue", "reader", "transition", "paste", "class", "basis", "note"])
        for c in dis:
            w.writerow(["D2", *c["key"], "measurement", "individual", "unclassified by script: examine by hand"])
    print(f"disagreements: {len(dis)}")
    return 1 if dis or bad else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
