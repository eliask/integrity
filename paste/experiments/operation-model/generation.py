"""What a kernel foreground generation would have done in a measured pty history (WP6).

    uv run --offline --no-project python -I generation.py ROWS.jsonl...    one TSV line per paste

No kernel patch: this replays the contract of astra-design-3.md section 2.B over a saved trace. The
generation advances at every foreground handoff (recipient.changed with foreground true) and when a
session leader exits (session teardown); exec and a child in the same process group do not move it.
A paste is written with the generation read at authorization (FG_GET, then WRITE_IF_FG). Each check
compares that generation with the current one at its point:

    admission       the write of the paste (path.offer)
    interpretation  when the line discipline processes the bytes: at the write, or, if the write
                    waited behind unread filler, at the first read after it
    release         the first read that returns the paste's opening marker

A failing check refuses or invalidates the whole paste and reports it; unrelated typing is written
without a generation and is never touched. Bytes released before the change cannot be recalled.

Each paste is classified against what was measured on the same trace:

    prevents         a check fails and the measured paste took effect at the wrong recipient or
                     interaction
    needless         a check fails and the measured paste took effect where it was authorized
    reports          a check fails and the measured paste was lost; the generation reports it
    misses           no check fails and the measured paste took effect at the wrong place
    none             no check fails and the measured paste was right or lost anyway

The model is a deduction under the contract's assumptions; the order of events is measured.
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from observe import applied_total, length, operations  # noqa: E402

START_HEX = b"\x1b[200~".hex()
CHECKS = ("admission", "interpretation", "release")


def advances(events):
    """Times at which the foreground generation moves."""
    leaders = {e["recipient"] for e in events if e["ev"] == "ready" and e.get("leader")}
    return sorted(e["t"] for e in events
                  if (e["ev"] == "recipient.changed" and e.get("foreground"))
                  or (e["ev"] == "recipient.exited" and e.get("recipient") in leaders))


def generation_at(times, t):
    return sum(1 for x in times if x <= t)


def points(events, op):
    """The admission, interpretation and release times of op's first piece, or None where the
    bytes never got there (flushed or never written)."""
    writes = [e for e in events if e["ev"] == "path.offer" and e.get("op") == op and not e.get("filler")]
    if not writes:
        return None
    t_w = writes[0]["t"]
    filler_offered = sum(length(e["data"]) for e in events
                         if e["ev"] == "path.offer" and e.get("filler") and e["t"] <= t_w)
    filler_read = sum(e.get("filler") or 0 for e in events if e["ev"] == "path.read" and e["t"] <= t_w)
    flushes = [e["t"] for e in events if e["ev"] == "queue.discard" and e.get("cause") == "flush"
               and e.get("by") != "session"]
    flushed_before_write = any(t <= t_w for t in flushes) and filler_offered
    behind = filler_offered - filler_read > 0 and not flushed_before_write
    t_i = t_w
    if behind:
        later = [e["t"] for e in events if e["ev"] == "path.read" and e["t"] > t_w]
        t_i = later[0] if later else None
        if t_i is not None and any(t_w < t < t_i for t in flushes):
            t_i = None
    reads = [e["t"] for e in events if e["ev"] == "path.read" and e.get("op") == op and e["t"] >= t_w
             and START_HEX in e["data"].get("hex", "")]
    t_r = reads[0] if reads else None
    return {"admission": t_w, "interpretation": t_i, "release": t_r}


def evaluate(events):
    """Per paste: the first failing check under each cumulative check set, and the classification."""
    times = advances(events)
    out = {}
    for op, view in operations(events).items():
        auth = view["auth"]
        at = points(events, op)
        g_auth = generation_at(times, auth["t"])
        right, wrong = applied_total(view)
        wrong_effect = wrong > 0 or any(line.get("op") == op for line in view["submitted_lines"])
        delivered = right >= auth["extent"] and not wrong_effect
        result = {"g_auth": g_auth, "points": at}
        for n in range(1, len(CHECKS) + 1):
            enabled = CHECKS[:n]
            failed = None
            if at:
                for check in enabled:
                    t = at[check]
                    if t is not None and generation_at(times, t) != g_auth:
                        failed = check
                        break
            if failed and wrong_effect:
                verdict = "prevents"
            elif failed and delivered:
                verdict = "needless"
            elif failed:
                verdict = "reports"
            elif wrong_effect:
                verdict = "misses"
            else:
                verdict = "none"
            result["+".join(c[0].upper() for c in enabled)] = {"failed": failed, "verdict": verdict}
        out[op] = result
    return out


def main(paths):
    print("history\tvariant\tpath\top\tmeasured\tA\tA+I\tA+I+R\tfirst_failing_check")
    for path in paths:
        for line in Path(path).read_text().splitlines():
            row = json.loads(line)
            if row.get("status") in ("n/a", "invalid") or row["entry"] not in ("plain-pty", "broker"):
                continue
            events = row["observed"]["events"]
            views = operations(events)
            for op, r in evaluate(events).items():
                view = views[op]
                right, wrong = applied_total(view)
                measured = "wrong-effect" if wrong else ("delivered" if right >= view["auth"]["extent"] else "lost")
                print("\t".join([row["case"][3:], row["observed"]["variant"], row["entry"], op, measured,
                                 r["A"]["verdict"], r["A+I"]["verdict"], r["A+I+R"]["verdict"],
                                 r["A+I+R"]["failed"] or "-"]))


if __name__ == "__main__":
    main(sys.argv[1:])
