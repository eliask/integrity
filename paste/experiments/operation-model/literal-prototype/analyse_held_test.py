"""Synthetic test of analyse_held.py: rows built from the frozen tables with known perturbations, so every count the
report prints can be checked against a number fixed here. No kernel, no VM.

    uv run --offline --no-project python -I analyse_held_test.py
"""

import json
import re
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import analyse  # noqa: E402
import analyse_held as ah  # noqa: E402

WORD = {v: k for k, v in analyse.LETTER.items()}


def trial(arm, key, letter, rep, wire=0, **kw):
    queue, reader, transition, paste = key
    row = {"arm": arm, "queue": queue, "reader": reader, "transition": transition, "paste": paste, "sender": "x", "rep": rep,
           "attempt": 1, "validity": "valid", "outcome": WORD[letter], "trace_n": 3, "trace_lost": 0,
           "accepted_bytes": wire, "paste_state": "held", "pending_at_gate": wire, "processed_at_gate": 0, "value_text": "v",
           "detail": {"accepted": wire, "wire_len": wire, "calls": [[1, wire, wire, wire, 1]], "refused": False}}
    row.update(kw)
    return row


def main():
    d2 = ah.tsv(ah.DEFERRED / "d2-held.tsv")
    assert len(d2) == 5130
    rows, victims = [], {}
    new = [r for r in d2 if r["cell_class"] == "newly-admitted"]
    ctl = [r for r in d2 if r["cell_class"] == "split-newline-control"]
    assert (len(new), len(ctl), sum(r["canonical_at_release"] == "no" for r in new)) == (1403, 6, 328)
    flip = {"L": "A", "A": "L", "U": "L", "S": "L"}
    for i, r in enumerate(new + ctl):
        key = ah.key_of(r)
        letter = r["D2"]
        if i in (0, 5):
            letter = flip[letter]          # two disagreeing cells (one L to A, one more)
            victims[key] = letter
        wire = int(r["wire_len"])
        arm = "deferred-held" if r["cell_class"] == "newly-admitted" else "split-newline-control"
        for rep in (1, 2, 3):
            rows.append(trial(arm, key, letter, rep, wire))
    # One invalid attempt that must not vote, and one cell with 2-1 votes.
    k0 = ah.key_of(new[1])
    rows.append(trial("deferred-held", k0, "L", 1, 4, validity="invalid", outcome="invalid", attempt=1))
    k2 = ah.key_of(new[2])
    rows = [r for r in rows if not (ah.key_of(r) == k2 and r["rep"] == 3 and r["arm"] == "deferred-held")]
    rows.append(trial("deferred-held", k2, "A", 3, int(new[2]["wire_len"])))   # 2 D2 letters and one A: still D2's letter
    # Probes and calibration.
    for t in ah.tsv(ah.DEFERRED / "trials.tsv"):
        if t["arm"] in ah.PROBE_ARMS:
            for rep in (1, 2, 3):
                rows.append({"arm": t["arm"], "queue": t["queue"], "reader": "cat", "transition": "noop", "paste": t["paste"],
                             "sender": "x", "rep": rep, "attempt": 1, "validity": "valid", "outcome": "literal",
                             "observed": t["D2"] if t["D2"] != "X" else "something", "observation": {"n": rep}})
    for r in ah.tsv(HERE / "calibration-held.tsv"):
        if r["arm"] == "calibration-stock":
            for rep in (1, 2, 3):
                for arm in ("calibration-stock", "calibration-held"):
                    rows.append({"arm": arm, "queue": r["queue"], "reader": r["reader"], "transition": r["transition"],
                                 "paste": r["paste"], "sender": r["sender"], "rep": rep, "attempt": 1, "validity": "valid",
                                 "outcome": "literal"})
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "rows-a.jsonl").write_text("\n".join(json.dumps(r) for r in rows) + "\n")
        loaded = analyse.load_rows(d)
        text, cells, unclassified = ah.report(loaded, {})
        classes = {k: {"class": "measurement", "basis": "individual", "note": "synthetic"} for k in victims}
        text2, cells2, un2 = ah.report(loaded, classes)
        ah.write_cells(cells2, classes, Path(d) / "out")
        written = (Path(d) / "out" / "cells-held.tsv").read_text().splitlines()
    assert len(written) == 5131
    byk = {c["key"]: c for c in cells}
    assert len(cells) == 5130 and sum(c["measured_cell"] for c in cells) == 1409
    assert all(byk[k]["M_letter"] == v and not byk[k]["agree"] for k, v in victims.items())
    assert byk[k0]["M_reps"] == new[1]["D2"] + "3", byk[k0]["M_reps"]
    assert sum(r["validity"] == "invalid" for r in loaded if ah.key_of(r) == k0 and r["arm"] == "deferred-held") == 1
    assert byk[k2]["M_letter"] == byk[k2]["D2"], "two of three agree with D2"
    assert sum(c["agree"] for c in cells if c["cell_class"] == "newly-admitted") == 1403 - 2   # indices 0 and 5 were perturbed
    assert sum(c["agree"] for c in cells if c["cell_class"] == "split-newline-control") == 6
    # Carried cells equal the first prototype and D2.
    assert all(c["composite"] == c["first_prototype"] == c["D2"] for c in cells if c["cell_class"] == "carried")
    assert len(unclassified) == 2 and len(un2) == 0
    for heading in ("Trial accounting", "Cells and denominators", "D2 against the measured outcome", "Admission and the gate",
                    "release-schedule cells", "split-newline controls", "whole-grid composite", "Literal gains and losses",
                    "six predicted literal-to-unsafe", "Disagreements and their classes", "Calibration", "^S evidence",
                    "Targeted probe rows"):
        assert heading in text, heading
    assert "Calibration verdict: agree" in text
    # Predicted whole-grid counts and gains/losses from D2 are the numbers the README froze.
    m = re.search(r"D2 predicted (\d+) gains and (\d+) losses", text)
    assert m and (m.group(1), m.group(2)) == ("471", "20"), m.groups()
    assert len([c for c in cells if c["existing_6_18"] == "L" and c["D2"] == "U"]) == 6
    assert "match" in text and "reported (no prediction)" in text
    if "--show" in sys.argv:
        print(text)
    print(f"ok: {len(rows)} synthetic rows, {len(cells)} cells, report {len(text.splitlines())} lines")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
