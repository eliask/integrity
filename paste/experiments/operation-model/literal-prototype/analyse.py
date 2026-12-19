"""Analysis of the literal-prototype campaign, as frozen before any prototype trial ran.

    uv run --offline --no-project python -I analyse.py ROWS_DIR [--classes classes.tsv] [--cells-out DIR]

ROWS_DIR holds rows-*.jsonl, one JSON object per trial attempt, written by campaign.py. The frozen
predictions come from ../../../evidence/kernel-tty/prereg/ (d1-ordinary.tsv, d1-held.tsv, trials.tsv). The
report is markdown on stdout; --cells-out writes the per-cell tables for the evidence directory.

This implements sections 4, 5 and 7 of the protocol (notes_internal/kernel-tty/astra-prereg.md):

  cell letter        the majority of the valid trials of a cell; three different letters, or fewer than two
                     agreeing valid trials, make the cell unresolved. An invalid trial never votes.
  accepted cell      the prototype's cell letter is not R.
  deferred cell      accepted, and the observed state at the gate was held or split (bytes still waiting).
  undetermined cell  D1 is X (no prediction); D1 is compared only in determined cells.
  composite          D1's admission (R where it predicts a refusal) plus the stand-in's letter otherwise.

  central quantity 1 how often the model predicted an unavailable operation: cells where the prototype
                     refused and the prediction is not R, over all resolved cells.
  central quantity 2 how often it predicted the wrong reader outcome when the operation was available:
                     accepted cells where the prediction differs from the prototype letter, over accepted
                     cells. Cells classed "implementation" in the classes file are left out of this estimate
                     and counted separately; unresolved cells are never in it.

Row fields used (anything else is ignored):
  arm            prototype-ordinary | prototype-held | extproc-post-change | supplementary-readline |
                 calibration-stock | calibration-patched | positive-control
  queue, reader, transition, paste, sender, rep, attempt      ("-" where not applicable)
  validity       valid | invalid | infra   (invalid setup and infrastructure timeout never vote)
  outcome        literal | refused | altered | interrupted | unsafe | stalled | invalid
  paste_state    processed | split | held | -   (observed at the gate, from TIOCGLITERAL; prototype arms)
  stall_cause    sender | reader | None
  stopped_samples  list of booleans, output-stopped detector samples (^S evidence)
  stop_seen, restart_seen   positive controls
  trace_n, trace_lost       trace records kept and lost
  value_text, unsubmitted_lines  reader evidence (supplementary comparison)

Amendments after the freeze (the frozen file had SHA-256 155699bb02c0b9cffcff0c388bf13254390d313b7c60c561de3f7d62f3dabbff,
commit ca92713). Both were made after the full campaign had run, because the data showed the original wording to be wrong:
  1. ^S evidence. The first version counted any sample in which the slave was not writable as "output stopped". In zsh's
     editor the slave is briefly not writable (under 20 ms) in about one trial in ten for every paste, ^S or not, so
     those samples are zsh's own redraw writes. A flow stop from a pasted ^S lasts until a ^Q, so a stop now counts only
     when it lasts 100 ms or is still on at the end (stop_kind); shorter blips are reported as transient.
  2. A fifth class, "predicted-by-D1", for disagreements against M that D1's frozen rules (capacity refusal, ^S bypass)
     already predicted and the prototype confirmed. Without it the 1,480 such disagreements had no class among the four
     of decision 34, none of which describes a conforming prototype and a correct D1. The class column was added to the
     table; no count of any comparison changed.

Classes file (tab separated, header): comparison (M|D1|E|composite), queue, reader, transition, paste,
class (implementation|underspecified|stand-in|measurement|predicted-by-D1), basis (individual|group:NAME), note.
"""

import csv
import json
import math
import sys
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
PREREG = HERE.parents[2] / "evidence" / "kernel-tty" / "prereg"

LETTER = {"literal": "L", "refused": "R", "altered": "A", "interrupted": "I", "unsafe": "U", "stalled": "S"}
CLASSES = ("implementation", "underspecified", "stand-in", "measurement", "predicted-by-D1")
# Amendment 2: "predicted-by-D1" holds the disagreements against M that D1's frozen rules (canonical capacity refusal,
# the ^S flow-control bypass) already predicted and the prototype confirmed; none of the four evidence classes of
# decision 34 describes them, because the prototype conforms and D1 is right.
BINARY = (("refusal", "R"), ("literal fidelity", "L"), ("unsafe", "U"), ("interrupted", "I"), ("stalled", "S"))
LETTERS = "LRAIUS"
CANONICAL_READERS = ("cat", "bash-read", "bash-read-s", "zsh-read", "python-input")
LEVELS = ("fill:4095", "fill:4093", "fill:4090", "fill:4086", "fill:4000+typed:90")
# The calibration verdict, fixed here before any run: the two kernels agree when no calibration cell letter
# differs; a difference is a stop when both kernels' repetitions are unanimous for different letters in any
# cell, or when more than 1% of the cells differ.
CALIBRATION_STOP_FRACTION = 0.01


def tsv(path):
    with Path(path).open(newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def wilson(k, n, z=1.96):
    if n == 0:
        return (0.0, 0.0)
    p = k / n
    d = 1 + z * z / n
    centre = (p + z * z / (2 * n)) / d
    half = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n)) / d
    return (max(0.0, centre - half), min(1.0, centre + half))


def frac(k, n):
    if n == 0:
        return "0/0"
    lo, hi = wilson(k, n)
    return f"{k}/{n} ({100 * k / n:.1f}%, 95% CI {100 * lo:.1f}-{100 * hi:.1f}%)"


def md(header, rows):
    out = ["| " + " | ".join(header) + " |", "|" + "|".join("---" for _ in header) + "|"]
    out += ["| " + " | ".join(str(x) for x in r) + " |" for r in rows]
    return "\n".join(out)


# ---- rows and cells

def load_rows(directory):
    rows = []
    for p in sorted(Path(directory).glob("rows-*.jsonl")):
        for line in p.read_text().splitlines():
            if line.strip():
                rows.append(json.loads(line))
    return rows


def letter_of(row):
    return LETTER.get(row.get("outcome"))


def settle_letter(rows):
    """(letter or None, repetition string, valid count, status) for the rows of one cell."""
    valid = [letter_of(r) for r in rows if r.get("validity", "valid") == "valid" and letter_of(r)]
    counts = Counter(valid)
    reps = " ".join(f"{k}{counts[k]}" for k in LETTERS if counts[k]) or "-"
    if not valid:
        return None, reps, 0, "none"
    top = counts.most_common()
    if top[0][1] >= 2 and (len(top) == 1 or top[0][1] > top[1][1]):
        return top[0][0], reps, len(valid), "ok"
    return None, reps, len(valid), "unresolved" if len(valid) >= 2 else "too-few"


def majority_state(rows):
    states = Counter(r.get("paste_state", "-") for r in rows
                     if r.get("validity", "valid") == "valid" and r.get("paste_state", "-") != "-")
    return states.most_common(1)[0][0] if states else "-"


def group(rows, key):
    out = defaultdict(list)
    for r in rows:
        out[key(r)].append(r)
    return out


def build_cells(rows):
    """Cells of the two prototype matrices, with the frozen predictions and the observed letters."""
    ordinary = {(r["reader"], r["paste"]): r for r in tsv(PREREG / "d1-ordinary.tsv")}
    held = {(r["queue"], r["reader"], r["transition"], r["paste"]): r for r in tsv(PREREG / "d1-held.tsv")}
    proto = group([r for r in rows if r["arm"] == "prototype-ordinary"], lambda r: (r["reader"], r["paste"]))
    proto_h = group([r for r in rows if r["arm"] == "prototype-held"],
                    lambda r: (r["queue"], r["reader"], r["transition"], r["paste"]))
    stand = group([r for r in rows if r["arm"] == "extproc-post-change"],
                  lambda r: (r["queue"], r["reader"], r["transition"], r["paste"]))
    cells = []
    for (reader, paste), p in ordinary.items():
        rs = proto.get((reader, paste), [])
        letter, reps, nvalid, status = settle_letter(rs)
        cells.append(dict(arm="ordinary", queue="-", reader=reader, transition="-", paste=paste, M=p["M"], D1=p["D1"],
                          adm_pred=p["admission"], state_pred="-", P=letter, P_reps=reps, P_valid=nvalid,
                          P_status=status, state_obs=majority_state(rs), E=None, E_reps="-", E_status="-",
                          trials=len(rs)))
    for key, p in held.items():
        rs, es = proto_h.get(key, []), stand.get(key, [])
        letter, reps, nvalid, status = settle_letter(rs)
        e_letter, e_reps, _, e_status = settle_letter(es)
        cells.append(dict(arm="held", queue=key[0], reader=key[1], transition=key[2], paste=key[3], M=p["M"], D1=p["D1"],
                          adm_pred=p["admission"], state_pred=p["paste_at_gate"], P=letter, P_reps=reps,
                          P_valid=nvalid, P_status=status, state_obs=majority_state(rs), E=e_letter, E_reps=e_reps,
                          E_status=e_status, trials=len(rs), e_trials=len(es)))
    for c in cells:
        c["resolved"] = c["P"] is not None
        c["accepted"] = c["resolved"] and c["P"] != "R"
        c["deferred"] = c["accepted"] and c["state_obs"] in ("held", "split")
        c["undetermined"] = c["D1"] == "X"
        c["composite"] = "R" if c["adm_pred"] == "refused" else c["E"]
    return cells


def read_classes(path):
    out = {}
    if path and Path(path).exists():
        for r in tsv(path):
            out[(r["comparison"], r["queue"], r["reader"], r["transition"], r["paste"])] = r
    return out


PRED = {"M": lambda c: c["M"], "D1": lambda c: c["D1"], "E": lambda c: c["E"], "composite": lambda c: c["composite"]}
SCOPE = {
    "M": ("all resolved cells", lambda c: c["resolved"]),
    "D1": ("determined cells (D1 is not X)", lambda c: c["resolved"] and not c["undetermined"]),
    "E": ("accepted cells, held matrix", lambda c: c["accepted"] and c["arm"] == "held" and c["E"] is not None),
    "composite": ("all resolved held cells", lambda c: c["resolved"] and c["arm"] == "held" and c["composite"] is not None),
}
NARROW = (("all", lambda c: True), ("accepted", lambda c: c["accepted"]), ("deferred", lambda c: c["deferred"]),
          ("undetermined (D1 X)", lambda c: c["undetermined"]))


def right(name, c):
    return PRED[name](c) == c["P"]


def classed(name, c, classes):
    return classes.get((name, c["queue"], c["reader"], c["transition"], c["paste"]))


def report(rows, classes):
    cells = build_cells(rows)
    out = []
    emit = out.append

    def cells_of(name, extra=lambda c: True):
        scope = SCOPE[name][1]
        return [c for c in cells if scope(c) and extra(c)]

    # ---- accounting
    arms = Counter(r["arm"] for r in rows)
    emit("## Trial accounting\n")
    acc = []
    for arm in sorted(arms):
        rs = [r for r in rows if r["arm"] == arm]
        v = Counter(r.get("validity", "valid") for r in rs)
        acc.append((arm, len(rs), v["valid"], v["invalid"], v["infra"], sum(r.get("attempt", 1) > 1 for r in rs),
                    sum(r.get("trace_lost", 0) for r in rs), sum(r.get("trace_n", 0) for r in rs)))
    emit(md(["arm", "trial records", "valid", "invalid setup", "infrastructure timeout", "replacements",
             "trace records lost", "trace records kept"], acc))
    emit("")

    # ---- cell denominators
    emit("## Cells and denominators\n")
    den = []
    for label, sel in (("ordinary matrix", lambda c: c["arm"] == "ordinary"), ("held matrix", lambda c: c["arm"] == "held"),
                       ("both", lambda c: True)):
        cs = [c for c in cells if sel(c)]
        den.append((label, len(cs), sum(c["resolved"] for c in cs), sum(not c["resolved"] for c in cs),
                    sum(c["accepted"] for c in cs), sum(c["P"] == "R" for c in cs), sum(c["deferred"] for c in cs),
                    sum(c["undetermined"] for c in cs),
                    sum(c["arm"] == "held" and c["E"] is not None for c in cs)))
    emit(md(["", "cells", "resolved", "unresolved", "accepted", "refused", "genuinely deferred",
             "undetermined (D1 X)", "stand-in resolved"], den))
    unresolved = Counter(c["P_status"] for c in cells if not c["resolved"])
    emit(f"\nUnresolved prototype cells by reason: {dict(unresolved) or 'none'}.")
    stand_un = Counter(c["E_status"] for c in cells if c["arm"] == "held" and c["E"] is None)
    emit(f"Stand-in cells without a letter by reason: {dict(stand_un) or 'none'}.\n")

    # ---- the two central quantities
    emit("## The two central quantities\n")
    res = [c for c in cells if c["resolved"]]
    q1 = [c for c in res if c["P"] == "R" and c["M"] != "R"]
    q1d = [c for c in res if c["P"] == "R" and c["D1"] != "R"]
    q1_rows = []
    for label, sel in (("ordinary", lambda c: c["arm"] == "ordinary"), ("held", lambda c: c["arm"] == "held"),
                       ("both", lambda c: True)):
        rs = [c for c in res if sel(c)]
        q1_rows.append((label, frac(sum(1 for c in rs if c["P"] == "R" and c["M"] != "R"), len(rs)),
                        sum(c["P"] == "R" for c in rs), sum(c["M"] == "R" for c in rs), sum(c["D1"] == "R" for c in rs),
                        frac(sum(1 for c in rs if c["P"] == "R" and c["D1"] != "R"), len(rs))))
    emit("**1. The model predicted an operation the prototype refused** (prediction not R, prototype R, over resolved cells):\n")
    emit(md(["cells", "M predicted a reader outcome, prototype refused", "prototype refused", "M predicted R",
             "D1 predicted R", "D1 missed a refusal"], q1_rows))
    emit("")
    emit("**2. The prediction named the wrong reader outcome when the prototype accepted the paste** "
         "(over accepted cells; implementation-class cells are left out and counted):\n")
    q2_rows = []
    for name in ("M", "D1", "E"):
        cs = cells_of(name, lambda c: c["accepted"] and (name != "D1" or not c["undetermined"]))
        wrong = [c for c in cs if not right(name, c)]
        impl = [c for c in wrong if (classed(name, c, classes) or {}).get("class") == "implementation"]
        kept = len(cs) - len(impl)
        q2_rows.append((name, len(cs), len(wrong), frac(len(wrong), len(cs)), len(impl),
                        frac(len(wrong) - len(impl), kept)))
    emit(md(["prediction", "accepted cells compared", "wrong", "wrong (raw)", "implementation-class, excluded",
             "wrong, excluding implementation-class"], q2_rows))
    emit("\nM and D1 are compared over every accepted cell (D1 only where determined); E is compared over accepted held cells "
         "where the stand-in has a letter. The composite is judged against both quantities in the next section.\n")

    # ---- comparisons
    emit("## Exact-letter agreement\n")
    rows_c = []
    for name in ("M", "D1", "E", "composite"):
        label = SCOPE[name][0]
        for nlabel, nsel in NARROW:
            cs = cells_of(name, nsel)
            if not cs:
                continue
            ok = sum(right(name, c) for c in cs)
            impl = sum((not right(name, c)) and (classed(name, c, classes) or {}).get("class") == "implementation" for c in cs)
            rows_c.append((name, label, nlabel, frac(ok, len(cs)), impl,
                           frac(ok, len(cs) - impl) if impl else "-"))
    emit(md(["prediction", "scope", "subset", "agree", "implementation-class mismatches",
             "agree excluding those"], rows_c))
    emit("")

    # ---- confusion matrices
    emit("## Confusion matrices\n")
    emit("One binary matrix per outcome class: TP predicted and observed, FP predicted but not observed, FN observed but "
         "not predicted, TN neither. Cells with an unresolved prototype letter are not in any matrix.\n")
    for name in ("M", "D1", "E", "composite"):
        cs = cells_of(name)
        if not cs:
            continue
        emit(f"**{name} against the prototype, {SCOPE[name][0]} ({len(cs)})**\n")
        mat = []
        for label, letter in BINARY:
            tp = sum(PRED[name](c) == letter and c["P"] == letter for c in cs)
            fp = sum(PRED[name](c) == letter and c["P"] != letter for c in cs)
            fn = sum(PRED[name](c) != letter and c["P"] == letter for c in cs)
            tn = len(cs) - tp - fp - fn
            mat.append((label, letter, tp, fp, fn, tn))
        emit(md(["class", "letter", "TP", "FP", "FN", "TN"], mat))
        emit("")
        letters = LETTERS + "X"
        full = Counter((PRED[name](c), c["P"]) for c in cs)
        emit("Predicted (rows) against observed (columns), all letters:\n")
        emit(md(["pred \\ obs", *LETTERS], [(p, *(full[(p, o)] for o in LETTERS)) for p in letters if any(full[(p, o)] for o in LETTERS)]))
        emit("")

    # ---- paired counts
    emit("## M alone, stand-in alone, both, neither\n")
    emit("Accepted held cells where the stand-in has a letter. M and E are each right or wrong against the prototype letter.\n")
    base = cells_of("E")

    def paired(cs):
        k = Counter()
        for c in cs:
            m, e = right("M", c), right("E", c)
            k["both" if m and e else "M only" if m else "E only" if e else "neither"] += 1
        return k
    k = paired(base)
    emit(md(["", "both right", "M only", "E only", "neither", "total"], [("all", k["both"], k["M only"], k["E only"], k["neither"], len(base))]))
    emit("")
    dims = (("reader", lambda c: c["reader"]), ("settings change", lambda c: c["transition"]),
            ("queue level", lambda c: c["queue"]), ("paste at the gate (observed)", lambda c: c["state_obs"]))
    for dname, dfun in dims:
        emit(f"By {dname}:\n")
        g = group(base, dfun)
        emit(md([dname, "both right", "M only", "E only", "neither", "total"],
                [(key, *(paired(g[key])[x] for x in ("both", "M only", "E only", "neither")), len(g[key])) for key in sorted(g)]))
        emit("")
    emit("**Composite against M, all resolved held cells** (the composite takes D1's refusals and the stand-in's content):\n")
    cc = [c for c in cells if c["arm"] == "held" and c["resolved"] and c["composite"] is not None]
    k = Counter()
    for c in cc:
        m, e = right("M", c), right("composite", c)
        k["both" if m and e else "M only" if m else "composite only" if e else "neither"] += 1
    emit(md(["", "both right", "M only", "composite only", "neither", "total"], [("all", k["both"], k["M only"], k["composite only"], k["neither"], len(cc))]))
    emit("")

    # ---- breakdown of the accepted-cell mismatches
    emit("## Mismatches in accepted cells by reader, change, level and state\n")
    for name in ("M", "D1", "E"):
        cs = cells_of(name, lambda c: c["accepted"] and (name != "D1" or not c["undetermined"]))
        emit(f"**{name}**: wrong {sum(not right(name, c) for c in cs)} of {len(cs)}\n")
        for dname, dfun in (("reader", lambda c: c["reader"]), ("change", lambda c: c["transition"]),
                            ("level", lambda c: c["queue"]), ("state at the gate", lambda c: c["state_obs"]),
                            ("paste", lambda c: c["paste"])):
            g = group(cs, dfun)
            emit(md([dname, "wrong", "of"], [(key, sum(not right(name, c) for c in g[key]), len(g[key])) for key in sorted(g)]))
            emit("")

    # ---- predicted against observed state at the gate
    emit("## Paste state at the gate: predicted by D1 and observed\n")
    cs = [c for c in cells if c["arm"] == "held" and c["resolved"]]
    ps = Counter((c["state_pred"], c["state_obs"]) for c in cs)
    emit(md(["predicted \\ observed", "processed", "split", "held", "-"],
            [(p, *(ps[(p, o)] for o in ("processed", "split", "held", "-"))) for p in ("processed", "split", "held", "-")]))
    emit("")

    # ---- disagreement classes
    emit("## Disagreement classes\n")
    cls_rows, unclassified = [], []
    for name in ("M", "D1", "E", "composite"):
        cs = cells_of(name, lambda c: not (name == "D1" and c["undetermined"]))
        wrong = [c for c in cs if not right(name, c)]
        counts = Counter()
        basis = Counter()
        for c in wrong:
            r = classed(name, c, classes)
            if r is None:
                unclassified.append((name, c))
                counts["unclassified"] += 1
            else:
                counts[r["class"]] += 1
                basis["individual" if r["basis"] == "individual" else "group"] += 1
        cls_rows.append((name, len(wrong), *(counts[x] for x in CLASSES), counts["unclassified"], basis["individual"],
                         basis["group"]))
    emit(md(["prediction", "disagreements", *CLASSES, "unclassified", "classified individually", "classified by group"], cls_rows))
    emit(f"\nUnclassified disagreements: {len(unclassified)}.\n")

    # ---- calibration
    emit("## Calibration: the existing senders on the stock and the patched kernel\n")
    emit(calibration_report(rows, cells))

    # ---- positive controls and ^S
    emit("## Positive controls and ^S\n")
    emit(flow_report(rows, cells))

    # ---- supplementary
    emit("## Supplementary arm: defer and resubmit\n")
    emit(supplementary_report(rows, cells))
    return "\n".join(out), cells, unclassified


# ---- calibration

def calibration_cells(rows, arm):
    g = group([r for r in rows if r["arm"] == arm], lambda r: (r["queue"], r["reader"], r["transition"], r["paste"], r["sender"]))
    return {k: settle_letter(v) for k, v in g.items()}


def calibration_report(rows, cells):
    stock, patched = calibration_cells(rows, "calibration-stock"), calibration_cells(rows, "calibration-patched")
    planned = {(r["queue"], r["reader"], r["transition"] if r["transition"] != "-" else "-", r["paste"], r["sender"])
               for r in tsv(PREREG / "trials.tsv") if r["arm"] == "calibration-stock"}
    out = [f"Planned calibration cells: {len(planned)}; run on stock {len(stock)}, on patched {len(patched)}.\n"]
    both = sorted(set(stock) & set(patched))
    diff, unanimous, multiset = [], [], 0
    for k in both:
        a, b = stock[k], patched[k]
        multiset += a[1] == b[1]
        if a[0] != b[0]:
            diff.append(k)
            if a[0] and b[0] and len(set(a[1].split())) == 1 and len(set(b[1].split())) == 1:
                unanimous.append(k)
    unres = [k for k in both if stock[k][0] is None or patched[k][0] is None]
    out.append(md(["cells on both kernels", "same letter", "different letter", "unanimous on both and different",
                   "unresolved on either", "identical repetition counts"],
                  [(len(both), len(both) - len(diff), len(diff), len(unanimous), len(unres), multiset)]))
    stop = bool(unanimous) or (both and len(diff) / len(both) > CALIBRATION_STOP_FRACTION)
    out.append(f"\nCalibration verdict: {'STOP (reproducible ordinary-path difference)' if stop else 'agree' if both else 'no data'}.\n")
    if diff:
        out.append("Cells whose letters differ (stock reps, patched reps):\n")
        out.append(md(["queue", "reader", "transition", "paste", "sender", "stock", "patched"],
                      [(*k, stock[k][1], patched[k][1]) for k in diff]))
        out.append("")
    # The no-change controls on stock 7.4-rc7 against the published model column M (version provenance).
    held_m = {(r["queue"], r["reader"], r["paste"]): r["M"] for r in tsv(PREREG / "d1-held.tsv") if r["transition"] == "noop"}
    ord_m = {(r["reader"], r["paste"]): r["M"] for r in tsv(PREREG / "d1-ordinary.tsv")}
    rows_m = []
    for level in ("-",) + LEVELS:
        agree = total = 0
        misses = []
        readers = sorted({k[1] for k in stock if k[0] == level})
        for reader in readers:
            for paste in sorted({k[3] for k in stock if k[0] == level and k[1] == reader}):
                tr = "-" if level == "-" else "noop"
                v = stock.get((level, reader, tr, paste, "vlnext-nl"), (None,))[0]
                e = stock.get((level, reader, tr, paste, "extproc"), (None,))[0]
                if level == "-":
                    best = v if reader in CANONICAL_READERS else e
                    m = ord_m.get((reader, paste))
                else:
                    best = v if v not in (None, "R") else (e if e not in (None, "R") else ("R" if e or v else None))
                    m = held_m.get((level, reader, paste))
                if best is None or m is None:
                    continue
                total += 1
                agree += best == m
                if best != m:
                    misses.append(f"{reader}/{paste}: M {m}, stock {best}")
        rows_m.append((level, total, agree, "; ".join(misses[:8]) + ("; ..." if len(misses) > 8 else "")))
    out.append("No-change controls on stock 7.4-rc7 (best existing sender: VLNEXT with newlines quoted, else EXTPROC) "
               "against M. M for fill:4093 and fill:4086 is from 6.18, so a difference there is a version difference, "
               "not a stand-in effect:\n")
    out.append(md(["level", "cells", "equal M", "differences (first eight)"], rows_m))
    return "\n".join(out)


# ---- ^S evidence

SUSTAINED_STOP_MS = 100


def stop_kind(row):
    """none | transient | sustained. A flow stop from a pasted ^S lasts until a ^Q or IXANY, so only a stop that lasts
    SUSTAINED_STOP_MS or is still on at the end counts as the paste stopping output. Shorter periods in which the slave
    was not writable (zsh's own redraw writes) are reported as transient. Amendment 1: the first version of this report
    counted any non-writable sample."""
    samples = row.get("stopped_samples") or []
    if not any(samples):
        return "none"
    events = [(x[0], x[2]) for x in (row.get("trace") or {}).get("tty", []) if len(x) >= 3 and x[1] == "stopped"]
    if row.get("trace_lost") or not events:
        return "sustained"
    start = None
    for ms, value in events:
        if value and start is None:
            start = ms
        elif not value and start is not None:
            if ms - start >= SUSTAINED_STOP_MS:
                return "sustained"
            start = None
    return "sustained" if start is not None else "transient"


def flow_report(rows, cells):
    out = []
    pc = group([r for r in rows if r["arm"] == "positive-control" and r.get("validity", "valid") == "valid"],
               lambda r: (r["queue"], r["reader"]))
    table, ok_cells = [], {}
    for (queue, reader), rs in sorted(pc.items()):
        seen = sum(1 for r in rs if r.get("stop_seen") and r.get("restart_seen"))
        ok_cells[(queue, reader)] = seen >= 2
        table.append((queue, reader, len(rs), seen))
    blips = Counter(r["arm"] for r in rows if r["arm"] in ("prototype-ordinary", "prototype-held", "extproc-post-change")
                    and r.get("validity", "valid") == "valid" and stop_kind(r) == "transient")
    out.append(f"Trials of any paste with only transient non-writable blips (under {SUSTAINED_STOP_MS} ms): {dict(blips) or 'none'}.\n")
    out.append(f"Positive controls: an ordinary ^S then ^Q must show output stopping and restarting. "
               f"{sum(ok_cells.values())} of {len(ok_cells)} cells detect both in at least two of their valid trials.\n")
    bad = [t for t in table if not ok_cells[(t[0], t[1])]]
    out.append(md(["level", "reader", "valid trials", "stop and restart seen"], bad) if bad else "Every positive-control cell passed.")
    out.append("")
    for arm in ("prototype-ordinary", "prototype-held", "extproc-post-change"):
        trials = [r for r in rows if r["arm"] == arm and r["paste"] == "ctrl-s" and r.get("validity", "valid") == "valid"
                  and r.get("outcome") not in ("refused", "invalid")]
        kinds = Counter()
        for r in trials:
            samples = r.get("stopped_samples") or []
            detector = ok_cells.get((r["queue"], r["reader"]), False)
            stop = stop_kind(r)
            if not samples:
                kinds["no samples"] += 1
            elif stop == "sustained":
                kinds["output stopped (sustained)"] += 1
            elif stop == "transient":
                kinds["not stopped; transient non-writable blips only"] += 1
            elif detector:
                kinds["not stopped (detector validated)"] += 1
            else:
                kinds["not stopped (detector not validated)"] += 1
        letters = Counter(letter_of(r) for r in trials)
        out.append(f"{arm}: accepted ^S trials {len(trials)}: {dict(kinds)}; outcomes {dict(sorted(letters.items()))}.")
        stalled = [r for r in trials if r.get("outcome") == "stalled"]
        if stalled:
            causes = Counter((r.get("stall_cause") or "unattributed", stop_kind(r)) for r in stalled)
            out.append(f"  stalled ^S trials by (cause, stop): {dict(causes)}")
    return "\n".join(out)


# ---- supplementary

def supplementary_report(rows, cells):
    sup = group([r for r in rows if r["arm"] == "supplementary-readline"], lambda r: r["paste"])
    ref = group([r for r in rows if r["arm"] == "calibration-patched" and r["sender"] == "vlnext-nl" and r["queue"] == "fill:4095"
                 and r["reader"] == "python-readline" and r["transition"] == "icanon-off"], lambda r: r["paste"])
    out = []
    table = []
    for paste in ("lf", "cr", "ctrl-o"):
        rs = sup.get(paste, [])
        letter, reps, _, status = settle_letter(rs)
        values = sorted({r.get("value_text") for r in rs if r.get("validity", "valid") == "valid"}, key=str)
        ref_values = sorted({r.get("value_text") for r in ref.get(paste, []) if r.get("validity", "valid") == "valid"}, key=str)
        e = next((c for c in cells if c["arm"] == "held" and c["queue"] == "fill:4095" and c["reader"] == "python-readline"
                  and c["transition"] == "icanon-off" and c["paste"] == paste), None)
        table.append((paste, "U", letter or status, reps, e["P"] if e else "-", e["E"] if e else "-", values, ref_values,
                      sorted({tuple(r.get("unsubmitted_lines") or []) for r in rs if r.get("validity", "valid") == "valid"})))
    out.append(md(["paste", "predicted", "defer-and-resubmit", "repetitions", "primary prototype (VLNEXT-free insertion, refused)",
                   "stand-in", "reader value, supplementary", "reader value, VLNEXT sender (calibration)", "lines the shell ran"], table))
    return "\n".join(out)


def write_cells(cells, classes, directory):
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)

    def cls(name, c):
        r = classed(name, c, classes)
        return "" if r is None else r["class"]

    def note(c):
        parts = [f"{n}: {classed(n, c, classes)['note']}" for n in ("M", "D1", "E") if classed(n, c, classes)
                 and classed(n, c, classes).get("note")]
        return " | ".join(parts)
    for fname, arm, head in (("cells-ordinary.tsv", "ordinary", ["reader", "paste"]),
                             ("cells-held.tsv", "held", ["queue", "reader", "transition", "paste"])):
        with (directory / fname).open("w", newline="") as f:
            w = csv.writer(f, delimiter="\t", lineterminator="\n")
            w.writerow([*head, "M", "D1", "prototype", "prototype_reps", "paste_state", "standin", "standin_reps",
                        "class_M", "class_D1", "class_standin", "note"])
            for c in cells:
                if c["arm"] != arm:
                    continue
                key = [c[h] for h in head]
                w.writerow([*key, c["M"], c["D1"], c["P"] or f"?{c['P_status']}", c["P_reps"], c["state_obs"],
                            (c["E"] or f"?{c['E_status']}") if arm == "held" else "-", c["E_reps"] if arm == "held" else "-",
                            cls("M", c), cls("D1", c), cls("E", c), note(c)])


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 2
    directory = argv[0]
    classes = read_classes(argv[argv.index("--classes") + 1] if "--classes" in argv else None)
    text, cells, unclassified = report(load_rows(directory), classes)
    print(text)
    if "--cells-out" in argv:
        write_cells(cells, classes, argv[argv.index("--cells-out") + 1])
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
