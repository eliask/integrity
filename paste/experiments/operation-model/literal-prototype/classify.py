"""Classification of the disagreements, and the admission check, for the literal-prototype campaign.

    uv run --offline --no-project python -I classify.py ROWS_DIR REPLAY_ROWS OUT_CLASSES.tsv

Written after the data came in, so it is not frozen. It encodes what was found, group by group, and each rule checks
the trace of every trial in its group before it assigns the class; a trial that breaks a rule stops the script.
analyse.py joins the result (--classes) to count the disagreements per class.

Groups (decision 34 classes, plus the one analyse.py amendment 2 adds):
  capacity-refusal   M predicted a reader outcome, D1 predicted R, the prototype refused: predicted-by-D1. Rule checked on
                     every trial of the cell: the first call returned ENOSPC, nothing was accepted, and wire length exceeds
                     4095 minus the read queue (decision 8).
  s-bypass           M predicted S for an accepted pasted ^S, D1 predicted L, the prototype gave L: predicted-by-D1. Rule
                     checked: no sustained output stop in any trial, detector validated for the reader and level.
  icanon-push        ICANON off to on with part of the paste processed first (D1 X) and the letter differs from M, E and
                     the composite: underspecified for M; stand-in for E and the composite. Classified individually, with
                     the matched replay (prototype insertion after the change) as evidence.
"""

import csv
import json
import sys
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import analyse  # noqa: E402

CANON = 4095


def admission_sweep(rows):
    """Decision 8 and 9 on every prototype trial: canonical (ICANON without EXTPROC) accepts exactly when the wire length
    fits in 4095 minus the read queue, all or nothing; otherwise the whole run is accepted."""
    bad, n, canonical_n, refused_n = [], 0, 0, 0
    for r in rows:
        if r["arm"] not in ("prototype-ordinary", "prototype-held") or r.get("validity") != "valid":
            continue
        d = r["detail"]
        s, st = d["settings_at_admission"], d["state_before_admission"]
        wire = d["wire_len"]
        first = d["calls"][0][2]
        canonical = s["ICANON"] and not s["EXTPROC"]
        n += 1
        canonical_n += canonical
        fits = wire <= max(0, CANON - st[2])
        if canonical:
            ok = (first == wire) if fits else (first == -28 and d["accepted"] == 0)
        else:
            ok = first > 0 and d["accepted"] == wire
        refused_n += first == -28
        if not ok:
            bad.append((r["id"], wire, st, first, d["accepted"]))
    return n, canonical_n, refused_n, bad


def recheck_report(rows, cells):
    """One more repetition of the stand-in arm, run after the main arm because the first run lost the per-trial record of
    reader changes and clears (a capture bug in campaign.py). Compare its letters with the cell letters of the main arm."""
    re_rows = [r for r in rows if r["arm"] == "extproc-recheck"]
    if not re_rows:
        return
    letters = {(c["queue"], c["reader"], c["transition"], c["paste"]): c["E"] for c in cells if c["arm"] == "held"}
    same = sum(analyse.LETTER.get(r["outcome"]) == letters[(r["queue"], r["reader"], r["transition"], r["paste"])] for r in re_rows
               if r["validity"] == "valid")
    valid = sum(r["validity"] == "valid" for r in re_rows)
    changed = Counter(r["detail"].get("reader_changed_settings") for r in re_rows)
    cleared = Counter(r["detail"].get("extproc_cleared_by_reader") for r in re_rows)
    final = Counter(bool(r["settings_final"]["EXTPROC"]) for r in re_rows if r.get("settings_final"))
    print(f"stand-in recheck: {len(re_rows)} trials, {valid} valid, {same} with the main arm's cell letter; "
          f"reader changed settings during the wait {dict(changed)}; reader cleared EXTPROC itself {dict(cleared)}; "
          f"EXTPROC still set at the end {dict(final)}")


def main(argv):
    rows = analyse.load_rows(argv[0])
    replay = [json.loads(line) for line in Path(argv[1]).read_text().splitlines() if line.strip()]
    cells = analyse.build_cells(rows)
    trials = defaultdict(list)
    for r in rows:
        if r["arm"] == "prototype-held":
            trials[(r["queue"], r["reader"], r["transition"], r["paste"])].append(r)
    n, canonical_n, refused_n, bad = admission_sweep(rows)
    print(f"admission sweep: {n} prototype trials, {canonical_n} canonical at admission, {refused_n} refused, "
          f"{len(bad)} violate decision 8/9")
    for b in bad[:10]:
        print("  ", b)
    assert not bad, "the prototype breaks the admission rule: stop (decision 44)"

    recheck_report(rows, cells)
    out = []

    def add(comparison, c, cls, basis, note):
        out.append([comparison, c["queue"], c["reader"], c["transition"], c["paste"], cls, basis, note])

    replay_by = defaultdict(list)
    for r in replay:
        if r.get("validity") == "valid":
            replay_by[(r["queue"], r["reader"], r["transition"], r["paste"])].append(analyse.LETTER[r["outcome"]])
    for c in cells:
        key = (c["queue"], c["reader"], c["transition"], c["paste"])
        ts = trials.get(key, [])
        if c["P"] == "R" and c["M"] != "R":
            assert c["D1"] == "R"
            for t in ts:
                d = t["detail"]
                assert d["calls"][0][2] == -28 and d["accepted"] == 0 and d["wire_len"] > CANON - d["state_before_admission"][2], t["id"]
            add("M", c, "predicted-by-D1", "group:capacity-refusal",
                f"wire {ts[0]['detail']['wire_len']} > free {CANON - ts[0]['detail']['state_before_admission'][2]}")
        if c["accepted"] and c["paste"] == "ctrl-s" and c["M"] == "S" and c["P"] == "L":
            assert c["D1"] == "L"
            for t in ts:
                assert analyse.stop_kind(t) != "sustained", t["id"]
            add("M", c, "predicted-by-D1", "group:s-bypass", f"no output stop; paste {c['state_obs']} at the gate")
        if c["undetermined"] and c["accepted"] and c["P"] != c["M"]:
            rp = Counter(replay_by.get(key, []))
            note = (f"paste {c['state_obs']} at the gate ({ts[0]['processed_at_gate']} of {ts[0]['detail']['wire_len']} bytes processed "
                    f"before the change); prototype {c['P_reps']}, M {c['M']}, stand-in {c['E_reps']}; prototype insertion after the "
                    f"change (matched replay) {dict(rp)}")
            assert rp and set(rp) == {c["E"]}, (key, rp)
            add("M", c, "underspecified", "individual",
                "ICANON off to on pushes the processed prefix as a committed piece (decision 18, kept); whether a pushed prefix "
                "holding a literal LF commits is the missing rule, D1 made no choice (X). " + note)
            add("E", c, "stand-in", "individual",
                "the stand-in writes after the change, so no prefix is processed before it and no push boundary exists; " + note)
            add("composite", c, "stand-in", "individual", "as for the stand-in; " + note)
    for comparison in ("D1",):
        assert not [c for c in cells if c["accepted"] and not c["undetermined"] and c["D1"] != c["P"]]
    # Every disagreement must be classified.
    classes = {(r[0], r[1], r[2], r[3], r[4]) for r in out}
    left = []
    for name in ("M", "D1", "E", "composite"):
        for c in cells:
            if not analyse.SCOPE[name][1](c) or (name == "D1" and c["undetermined"]):
                continue
            if not analyse.right(name, c) and (name, c["queue"], c["reader"], c["transition"], c["paste"]) not in classes:
                left.append((name, c["queue"], c["reader"], c["transition"], c["paste"]))
    print(f"classified {len(out)} (comparison, cell) rows; unclassified disagreements: {len(left)}")
    for x in left[:10]:
        print("  ", x)
    with open(argv[2], "w", newline="") as f:
        w = csv.writer(f, delimiter="\t", lineterminator="\n")
        w.writerow(["comparison", "queue", "reader", "transition", "paste", "class", "basis", "note"])
        w.writerows(out)
    return 1 if left else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
