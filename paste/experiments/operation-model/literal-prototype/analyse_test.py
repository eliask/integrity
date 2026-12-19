"""Synthetic test of analyse.py: rows built from the frozen tables with known perturbations, so every count the
report prints can be checked against a number fixed here. No kernel, no VM.

    uv run --offline --no-project python -I analyse_test.py
"""

import json
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import analyse  # noqa: E402

WORD = {v: k for k, v in analyse.LETTER.items()}


def trial(arm, queue, reader, transition, paste, letter, rep, **kw):
    row = {"arm": arm, "queue": queue, "reader": reader, "transition": transition, "paste": paste, "sender": "x", "rep": rep,
           "attempt": 1, "validity": "valid", "outcome": WORD[letter], "trace_n": 3, "trace_lost": 0}
    row.update(kw)
    return row


def main():
    ordinary = analyse.tsv(analyse.PREREG / "d1-ordinary.tsv")
    held = analyse.tsv(analyse.PREREG / "d1-held.tsv")
    rows, expect = [], {}
    # Prototype equals D1 where D1 is determined, M where it is X; then the perturbations below.
    flip = {"literal": "A", "A": "L", "L": "A", "R": "L", "U": "L", "S": "L"}
    for i, r in enumerate(ordinary):
        letter = r["D1"]
        if i == 0:
            letter = "A"  # one accepted ordinary cell where M and D1 are wrong
        for rep in (1, 2, 3):
            rows.append(trial("prototype-ordinary", "-", r["reader"], "-", r["paste"], letter, rep))
    held_p, held_e = {}, {}
    for i, r in enumerate(held):
        letter = r["M"] if r["D1"] == "X" else r["D1"]
        if i == 7 and letter != "R":
            letter = flip[WORD[letter]]  # a prototype cell that disagrees with both M and D1
        if i == 11:
            letter = "R"  # refused where M and D1 predicted a reader outcome
        e = r["M"]
        held_p[i], held_e[i] = letter, e
        state = "-" if letter == "R" else r["paste_at_gate"]
        for rep in (1, 2, 3):
            rows.append(trial("prototype-held", r["queue"], r["reader"], r["transition"], r["paste"], letter, rep, paste_state=state,
                              stopped_samples=[False, False]))
            rows.append(trial("extproc-post-change", r["queue"], r["reader"], r["transition"], r["paste"], e, rep))
    # Replacement handling: one invalid attempt then a valid one; an unresolved cell; a two-one cell.
    r0 = held[0]
    rows.append(trial("prototype-held", r0["queue"], r0["reader"], r0["transition"], r0["paste"], "L", 1, validity="invalid",
                      outcome="invalid", attempt=1))
    with tempfile.TemporaryDirectory() as d:
        (Path(d) / "rows-a.jsonl").write_text("\n".join(json.dumps(r) for r in rows) + "\n")
        text, cells, unclassified = analyse.report(analyse.load_rows(d), {})
    held_cells = [c for c in cells if c["arm"] == "held"]
    assert len(held_cells) == 5130 and len([c for c in cells if c["arm"] == "ordinary"]) == 180
    assert all(c["P_valid"] == 3 for c in cells), "the invalid attempt must not vote"
    refused = sum(c["P"] == "R" for c in held_cells)
    predicted_r = sum(r["D1"] == "R" for r in held)
    assert refused == predicted_r + (0 if held[11]["D1"] == "R" else 1), (refused, predicted_r)
    # Q1: held cell 11 plus the ordinary refusals that M already predicted (not counted).
    q1 = [c for c in cells if c["resolved"] and c["P"] == "R" and c["M"] != "R"]
    expected_q1 = sum(1 for r in held if r["D1"] == "R") + (0 if held[11]["D1"] == "R" else 1)
    assert len(q1) == expected_q1, (len(q1), expected_q1)
    # Accepted cells where M is wrong: every cell whose D1 is a refusal is refused (not accepted); ordinary cell 0; held cell 7.
    m_wrong = [c for c in cells if c["accepted"] and c["P"] != c["M"]]
    d1_wrong = [c for c in cells if c["accepted"] and not c["undetermined"] and c["P"] != c["D1"]]
    assert len(d1_wrong) == 1 + (1 if held[7]["D1"] not in ("R", "X") else 0) + (0), (len(d1_wrong))
    assert len(m_wrong) >= len(d1_wrong)
    # Undetermined cells are never in the D1 comparison.
    assert all(not c["undetermined"] for c in cells if analyse.SCOPE["D1"][1](c))
    assert sum(c["undetermined"] for c in held_cells) == 379
    # The composite equals D1's refusals plus E (= M) elsewhere.
    assert all(c["composite"] == ("R" if c["adm_pred"] == "refused" else c["E"]) for c in held_cells)
    # Cell letter rules.
    letters = lambda *ls: [{"validity": "valid", "outcome": WORD[x]} for x in ls]  # noqa: E731
    assert analyse.settle_letter(letters("L", "L", "A"))[0] == "L"
    assert analyse.settle_letter(letters("L", "A", "U"))[0] is None
    assert analyse.settle_letter(letters("L", "A"))[0] is None
    assert analyse.settle_letter(letters("L"))[0] is None
    assert analyse.settle_letter(letters("L", "L"))[0] == "L"
    assert analyse.settle_letter([{"validity": "invalid", "outcome": "invalid"}])[3] == "none"
    # A classes file removes an implementation-class mismatch from the estimate and counts it.
    victim = next(c for c in cells if c["accepted"] and c["arm"] == "held" and c["P"] != c["M"])
    classes = {("M", victim["queue"], victim["reader"], victim["transition"], victim["paste"]):
               {"class": "implementation", "basis": "individual", "note": "synthetic"}}
    text2, *_ = analyse.report(rows, classes)
    assert "implementation-class, excluded" in text2
    n_impl = next(line for line in text2.splitlines() if line.startswith("| M | "))
    assert n_impl.split("|")[5].strip() == "1", n_impl
    for heading in ("Trial accounting", "Cells and denominators", "The two central quantities", "Exact-letter agreement",
                    "Confusion matrices", "M alone, stand-in alone, both, neither", "Disagreement classes", "Calibration",
                    "Positive controls and ^S", "Supplementary arm"):
        assert heading in text, heading
    print(f"ok: {len(rows)} synthetic rows, {len(cells)} cells, report {len(text.splitlines())} lines")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
