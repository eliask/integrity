"""Analysis of the held-variant campaign, frozen by hash before any trial of that campaign ran.

    uv run --offline --no-project python -I analyse_held.py ROWS_DIR [--classes classes.tsv] [--cells-out DIR]

ROWS_DIR holds rows-*.jsonl, one JSON object per trial attempt, written by campaign_held.py (the fields of analyse.py's
header; probe rows add `observed`, a label, and `observation`, a dict). The frozen predictions are
../../../evidence/kernel-tty/prereg-deferred/ (d2-held.tsv, trials.tsv, README.md); the first experiment's cells are
../../../evidence/kernel-tty/prototype/cells-held.tsv. Cell letters, validity and the ^S detector are analyse.py's,
imported unchanged; so are the sender policy, judge and deadlines (campaign.py, held.py, literal.py).

Rules, fixed here:
  measured cell    the 1,403 newly admitted cells and the 6 split-newline controls, each the majority of its valid trials
                   (analyse.settle_letter: two agreeing of three; an invalid trial never votes; no majority is unresolved).
  D2 against measured, by queue level, reader, settings change, paste and outcome, over the 1,403. D2 there is the stand-in's
                   measured letter, so the same table tests the stand-in.
  release schedule the 328 of the 1,403 that are noncanonical when room appears (canonical_at_release = no) are reported apart
                   from the other 1,075, in every table that splits the 1,403.
  composite        the measured letter for the 1,409 cells and the first prototype's letter (cells-held.tsv) for the other
                   3,721, which are carried, not rerun. It assumes the unchanged paths stayed unchanged; the six controls are
                   the only rerun that tests it. A cell with no measured letter is "?" and is counted as such.
  gains, losses    composite against the existing sender (Linux 6.18 column of d2-held.tsv), and, as a separate subset, against
                   the Linux 7.4-rc7 column over the cells that have one. A gain is literal where the existing sender was not;
                   a loss is not literal where it was. D2's predicted counts are printed beside the measured ones.
  six readline     the cells where the existing sender was literal and D2 predicts unsafe, listed with their measured letters.
  disagreement     a measured cell whose letter differs from D2 (or has none). Each is put in a class by the classes file
                   (comparison D2): implementation | underspecified | stand-in | measurement. Unclassified ones are counted
                   and listed. The classes file is written after the data, by hand and by group, and is not frozen.
  calibration      the frozen subset (calibration-held.tsv) of the first campaign's calibration cells, run with the existing
                   senders on stock and on the held variant: a stop when any cell is unanimous on both kernels with different
                   letters, or more than 1% of the cells differ (as in the first campaign).
  probes           the eight targeted probe rows: observed label against the prediction in trials.tsv; rows predicted X
                   (no prediction) are reported with their observations.
  stop evidence    anomalies, trace loss and invalid or infrastructure trials are counted per arm; the driver stops on them.
  no intervals     the cells are a constructed grid, so every count is exact for it.

Classes file (tab separated, header): comparison (D2), queue, reader, transition, paste, class, basis (individual|group:NAME), note.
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

EVIDENCE = HERE.parents[2] / "evidence" / "kernel-tty"
DEFERRED = EVIDENCE / "prereg-deferred"
PROTOTYPE = EVIDENCE / "prototype"
tsv, group, md, settle_letter, letter_of = analyse.tsv, analyse.group, analyse.md, analyse.settle_letter, analyse.letter_of
LETTERS = analyse.LETTERS
CLASSES = ("implementation", "underspecified", "stand-in", "measurement")
MEASURED_ARMS = ("deferred-held", "split-newline-control")
PROBE_ARMS = ("probe-boundary", "probe-ordering", "probe-flush", "probe-hangup", "probe-no-progress",
              "probe-concurrent-typing", "probe-release-race")
CAL_FRACTION = analyse.CALIBRATION_STOP_FRACTION
KEY = ("queue", "reader", "transition", "paste")


def key_of(r):
    return tuple(r[k] for k in KEY)


def frac(k, n):
    return f"{k}/{n} ({100 * k / n:.1f}%)" if n else "0/0"


def build(rows):
    """One dict per held cell: the frozen D2 row, the first prototype's letter, the measured letter and the composite."""
    proto = {key_of(r): r for r in tsv(PROTOTYPE / "cells-held.tsv")}
    by_key = group([r for r in rows if r["arm"] in MEASURED_ARMS], key_of)
    cells = []
    for d in tsv(DEFERRED / "d2-held.tsv"):
        k = key_of(d)
        c = dict(d)
        c["key"] = k
        c["proto_letter"] = d["first_prototype"]
        assert proto[k]["prototype"] == d["first_prototype"], k
        c["measured_cell"] = d["cell_class"] in ("newly-admitted", "split-newline-control")
        rs = by_key.get(k, []) if c["measured_cell"] else []
        c["trials"] = rs
        letter, reps, nvalid, status = settle_letter(rs) if c["measured_cell"] else (None, "-", 0, "carried")
        c["M_letter"], c["M_reps"], c["M_status"] = letter, reps, status
        c["composite"] = (letter or "?") if c["measured_cell"] else d["first_prototype"]
        c["agree"] = c["measured_cell"] and letter == d["D2"]
        c["wire"] = int(d["wire_len"])
        states = Counter(r.get("paste_state", "-") for r in rs if r.get("validity", "valid") == "valid")
        c["state"] = states.most_common(1)[0][0] if states else "-"
        c["gate"] = sorted({r.get("processed_at_gate") for r in rs if r.get("validity", "valid") == "valid"}, key=str)
        cells.append(c)
    return cells


def read_classes(path):
    out = {}
    if path and Path(path).exists():
        for r in tsv(path):
            out[(r["queue"], r["reader"], r["transition"], r["paste"])] = r
    return out


def confusion(cs, pred="D2", obs="M_letter"):
    full = Counter((c[pred], c[obs] or "?") for c in cs)
    cols = [x for x in LETTERS + "?" if any(full[(p, x)] for p in LETTERS)]
    return md(["D2 \\ measured", *cols, "cells"],
              [(p, *(full[(p, x)] for x in cols), sum(full[(p, x)] for x in cols)) for p in LETTERS if any(full[(p, x)] for x in cols)])


def split_table(cs, name, fun):
    g = group(cs, fun)
    out = []
    for k in sorted(g, key=str):
        n = len(g[k])
        out.append((k, n, sum(c["agree"] for c in g[k]), n - sum(c["agree"] for c in g[k]),
                    " ".join(f"{x}{v}" for x, v in sorted(Counter(c["D2"] for c in g[k]).items())),
                    " ".join(f"{x}{v}" for x, v in sorted(Counter(c["M_letter"] or "?" for c in g[k]).items()))))
    return md([name, "cells", "agree", "disagree", "D2 letters", "measured letters"], out)


def report(rows, classes):
    cells = build(rows)
    new = [c for c in cells if c["cell_class"] == "newly-admitted"]
    ctl = [c for c in cells if c["cell_class"] == "split-newline-control"]
    carried = [c for c in cells if c["cell_class"] == "carried"]
    rel_no = [c for c in new if c["canonical_at_release"] == "no"]
    rel_yes = [c for c in new if c["canonical_at_release"] == "yes"]
    out = []
    emit = out.append

    emit("## Trial accounting\n")
    acc = []
    for arm in sorted({r["arm"] for r in rows}):
        rs = [r for r in rows if r["arm"] == arm]
        v = Counter(r.get("validity", "valid") for r in rs)
        acc.append((arm, len(rs), v["valid"], v["invalid"], v["infra"], sum(r.get("attempt", 1) > 1 for r in rs),
                    sum("anomaly" in r for r in rs), sum(r.get("trace_lost", 0) for r in rs), sum(r.get("trace_n", 0) for r in rs)))
    emit(md(["arm", "trial records", "valid", "invalid setup", "infrastructure", "replacements", "anomalies",
             "trace records lost", "trace records kept"], acc))
    emit("")

    emit("## Cells and denominators\n")
    den = []
    for label, cs in (("newly admitted (cells the first prototype refused)", new),
                      ("  noncanonical when room appears (release schedule)", rel_no),
                      ("  canonical when room appears", rel_yes),
                      ("split-newline controls", ctl), ("carried from the first prototype, not rerun", carried),
                      ("whole held grid", cells)):
        meas = [c for c in cs if c["measured_cell"]]
        den.append((label, len(cs), sum(c["M_letter"] is not None for c in meas) if meas else "-",
                    sum(c["M_letter"] is None for c in meas) if meas else "-"))
    emit(md(["", "cells", "resolved", "unresolved"], den))
    emit("")

    emit("## D2 against the measured outcome, the 1,403 newly admitted cells\n")
    ok = sum(c["agree"] for c in new)
    emit(f"Exact-letter agreement: {frac(ok, len(new))}. D2 for these cells is the stand-in's measured letter, so this is also "
         f"the test of the stand-in as a predictor of what holding a paste does.\n")
    emit(confusion(new))
    emit("")
    emit(f"Over the cells with a measured letter: D2 literal {sum(c['D2'] == 'L' for c in new)}, measured literal "
         f"{sum(c['M_letter'] == 'L' for c in new)}; unresolved {sum(c['M_letter'] is None for c in new)}.\n")
    for label, fun in (("queue level", lambda c: c["queue"]), ("reader", lambda c: c["reader"]),
                       ("settings change", lambda c: c["transition"]), ("paste", lambda c: c["paste"]),
                       ("D2 outcome", lambda c: c["D2"])):
        emit(f"By {label}:\n")
        emit(split_table(new, label, fun))
        emit("")

    emit("## Admission and the gate, the 1,403 newly admitted cells\n")
    adm = Counter()
    for c in new:
        for r in c["trials"]:
            if r.get("validity", "valid") != "valid":
                continue
            d = r.get("detail") or {}
            adm["trials"] += 1
            calls = d.get("calls") or []
            adm["first call returned the whole wire"] += bool(calls) and calls[0][2] == c["wire"]
            adm["accepted the whole wire"] += d.get("accepted") == c["wire"]
            adm["refused (ENOSPC)"] += bool(d.get("refused"))
            adm["processed at the gate = 0 (predicted)"] += r.get("processed_at_gate") == 0
            adm["pending at the gate = wire"] += r.get("pending_at_gate") == c["wire"]
            adm["paste state held at the gate"] += r.get("paste_state") == "held"
            adm["sender still blocked at the gate"] += bool(d.get("sender_blocked_at_gate"))
            adm["sender stalled"] += bool(d.get("sender_stalled"))
            adm["EAGAIN returned"] += any(x[2] == -11 for x in calls)
            adm["incomplete delivery"] += bool(d.get("incomplete"))
    emit(md(["observation over valid trials", "trials"], list(adm.items())))
    emit("")

    emit("## The 328 release-schedule cells (noncanonical when room appears)\n")
    emit("D2 takes these from the stand-in, which writes after the reader has drained the queue; the held kernel releases the run "
         "as soon as room appears, possibly mid-drain.\n")
    for label, cs in (("canonical_at_release = no", rel_no), ("canonical_at_release = yes", rel_yes)):
        emit(f"{label}: agreement {frac(sum(c['agree'] for c in cs), len(cs))}.\n")
    emit(confusion(rel_no))
    emit("")
    emit("The 328 by reader and paste:\n")
    emit(split_table(rel_no, "reader", lambda c: c["reader"]))
    emit("")
    emit(split_table(rel_no, "queue level", lambda c: c["queue"]))
    emit("")

    emit("## The six split-newline controls (noncanonical path, unchanged)\n")
    emit(md(["queue", "reader", "transition", "first prototype", "stand-in", "D2", "measured", "repetitions", "agree"],
            [(c["queue"], c["reader"], c["transition"], c["first_prototype"], c["standin"], c["D2"], c["M_letter"] or "?",
              c["M_reps"], "yes" if c["agree"] else "no") for c in ctl]))
    emit(f"\nControls agreeing with D2 (and the first prototype): {frac(sum(c['agree'] for c in ctl), len(ctl))}.\n")

    emit("## The whole-grid composite\n")
    emit("New measurements for the 1,409 cells, the first prototype's letters for the other 3,721 (carried, not rerun). The "
         "composite assumes the unchanged paths stayed unchanged; the six controls are the only rerun that tests that.\n")
    lets = LETTERS + "?"
    rowsw = []
    for label, fun in (("existing sender (Linux 6.18)", lambda c: c["existing_6_18"]), ("first prototype", lambda c: c["first_prototype"]),
                       ("D2 (predicted)", lambda c: c["D2"]), ("composite (measured)", lambda c: c["composite"])):
        k = Counter(fun(c) for c in cells)
        rowsw.append((label, *(k[x] for x in lets)))
    emit(md(["held grid, 5,130 cells", *(f"{x}" for x in lets)], rowsw))
    emit("\nLetters: L literal, R refused, A altered, I interrupted, U unsafe, S stalled, ? unresolved.\n")
    for label, cs in (("all 5,130 cells", cells),
                      ("timing-sensitive cells (379, D1 made no prediction)", [c for c in cells if c["timing_sensitive"] == "yes"]),
                      ("the other cells", [c for c in cells if c["timing_sensitive"] != "yes"])):
        k, p = Counter(c["composite"] for c in cs), Counter(c["D2"] for c in cs)
        emit(f"{label} ({len(cs)}): composite {' '.join(f'{x}{k[x]}' for x in lets if k[x])}; D2 {' '.join(f'{x}{p[x]}' for x in lets if p[x])}.")
    emit("")
    emit("Composite cells that differ from D2: " + str(sum(c["composite"] != c["D2"] for c in cells)) +
         " (all of them are in the 1,409 measured cells, because carried cells are D2 by construction).\n")

    emit("## Literal gains and losses against the existing sender\n")
    for title, sel, col in (("All 5,130 cells, against the Linux 6.18 column", lambda c: True, "existing_6_18"),
                            ("Same-version subset: the cells with a Linux 7.4-rc7 column, against that column",
                             lambda c: c["existing_7_4"] != "-", "existing_7_4")):
        cs = [c for c in cells if sel(c)]
        emit(f"**{title}** ({len(cs)} cells)\n")
        pair = Counter((c[col], c["composite"]) for c in cs)
        dp = Counter((c[col], c["D2"]) for c in cs)
        emit(md(["existing sender was \\ composite", *lets, "cells"],
                [(o, *(pair[(o, x)] for x in lets), sum(pair[(o, x)] for x in lets)) for o in LETTERS if any(pair[(o, x)] for x in lets)]))
        gain = sum(v for (o, x), v in pair.items() if x == "L" and o != "L")
        loss = sum(v for (o, x), v in pair.items() if o == "L" and x != "L")
        dgain = sum(v for (o, x), v in dp.items() if x == "L" and o != "L")
        dloss = sum(v for (o, x), v in dp.items() if o == "L" and x != "L")
        emit(f"\nMeasured composite: {gain} literal gains, {loss} literal losses "
             f"({', '.join(f'literal to {x}: {pair[(chr(76), x)]}' for x in lets if x != 'L' and pair[('L', x)])}). "
             f"D2 predicted {dgain} gains and {dloss} losses.")
        refused_before = sum(c["first_prototype"] == "R" for c in cs)
        recovered = sum(c["first_prototype"] == "R" and c[col] == "L" and c["composite"] == "L" for c in cs)
        was_l = sum(c["first_prototype"] == "R" and c[col] == "L" for c in cs)
        emit(f"The first prototype refused {refused_before} of these cells, {was_l} of them literal under the existing sender; "
             f"the held variant delivers {recovered} of those {was_l} literally.\n")
        unsafe_before = sum(c[col] == "U" for c in cs)
        unsafe_after = sum(c["composite"] == "U" for c in cs)
        emit(f"Unsafe: existing sender {unsafe_before}, composite {unsafe_after}; first prototype {sum(c['first_prototype'] == 'U' for c in cs)}.\n")

    emit("## The six predicted literal-to-unsafe Python readline cells\n")
    six = [c for c in cells if c["existing_6_18"] == "L" and c["D2"] == "U"]
    emit(f"Cells where the existing sender was literal and D2 predicts unsafe: {len(six)}.\n")
    emit(md(["queue", "reader", "transition", "paste", "existing", "first prototype", "D2", "measured", "repetitions", "reader value (first valid trial)"],
            [(c["queue"], c["reader"], c["transition"], c["paste"], c["existing_6_18"], c["first_prototype"], c["D2"],
              c["M_letter"] or "?", c["M_reps"],
              next((r.get("value_text") for r in c["trials"] if r.get("validity", "valid") == "valid"), "-")) for c in six]))
    emit("")

    emit("## Disagreements and their classes\n")
    dis = [c for c in cells if c["measured_cell"] and not c["agree"]]
    emit(f"Measured cells whose letter differs from D2 or is unresolved: {len(dis)} of {len(new) + len(ctl)} "
         f"({sum(c['cell_class'] == 'newly-admitted' for c in dis)} of the 1,403, {sum(c['cell_class'] != 'newly-admitted' for c in dis)} of the 6 controls).\n")
    counts, basis, unclassified = Counter(), Counter(), []
    for c in dis:
        r = classes.get(c["key"])
        if r is None:
            unclassified.append(c)
            counts["unclassified"] += 1
        else:
            counts[r["class"]] += 1
            basis["individual" if r["basis"] == "individual" else "group"] += 1
    emit(md(["disagreements", *CLASSES, "unclassified", "classified individually", "classified by group"],
            [(len(dis), *(counts[x] for x in CLASSES), counts["unclassified"], basis["individual"], basis["group"])]))
    emit("")
    if dis:
        g = group(dis, lambda c: (c["reader"], c["transition"], c["paste"], c["D2"], c["M_letter"] or "?", c["M_reps"]))
        emit(md(["reader", "change", "paste", "D2", "measured", "repetitions", "cells", "queue levels", "class"],
                [(*k, len(v), " ".join(sorted({c["queue"] for c in v})),
                  ", ".join(sorted({(classes.get(c["key"]) or {}).get("class", "unclassified") for c in v})))
                 for k, v in sorted(g.items(), key=lambda kv: -len(kv[1]))]))
        emit("")
    emit(f"Unclassified disagreements: {len(unclassified)}.\n")

    emit("## Calibration: the existing senders on stock and on the held variant\n")
    emit(calibration_report(rows))
    emit("")
    emit("## ^S evidence in the newly admitted cells\n")
    emit(flow_report(new))
    emit("")
    emit("## Targeted probe rows\n")
    emit(probe_report(rows))
    return "\n".join(out), cells, unclassified


def calibration_report(rows):
    planned = {tuple(r[k] for k in ("queue", "reader", "transition", "paste", "sender"))
               for r in tsv(HERE / "calibration-held.tsv") if r["arm"] == "calibration-stock"}

    def cal(arm):
        g = group([r for r in rows if r["arm"] == arm],
                  lambda r: tuple(r[k] for k in ("queue", "reader", "transition", "paste", "sender")))
        return {k: settle_letter(v) for k, v in g.items()}
    stock, held = cal("calibration-stock"), cal("calibration-held")
    out = [f"Frozen subset: {len(planned)} cells; run on stock {len(stock)}, on the held variant {len(held)}.\n"]
    both = sorted(set(stock) & set(held))
    diff, unanimous, same_reps = [], [], 0
    for k in both:
        a, b = stock[k], held[k]
        same_reps += a[1] == b[1]
        if a[0] != b[0]:
            diff.append(k)
            if a[0] and b[0] and len(set(a[1].split())) == 1 and len(set(b[1].split())) == 1:
                unanimous.append(k)
    unres = [k for k in both if stock[k][0] is None or held[k][0] is None]
    out.append(md(["cells on both kernels", "same letter", "different letter", "unanimous on both and different",
                   "unresolved on either", "identical repetition counts"],
                  [(len(both), len(both) - len(diff), len(diff), len(unanimous), len(unres), same_reps)]))
    stop = bool(unanimous) or (both and len(diff) / len(both) > CAL_FRACTION)
    out.append(f"\nCalibration verdict: {'STOP (reproducible ordinary-path difference)' if stop else 'agree' if both else 'no data'}.\n")
    if diff:
        out.append(md(["queue", "reader", "transition", "paste", "sender", "stock", "held"], [(*k, stock[k][1], held[k][1]) for k in diff]))
    return "\n".join(out)


def flow_report(new):
    kinds, outcomes = Counter(), Counter()
    for c in new:
        if c["paste"] != "ctrl-s":
            continue
        for r in c["trials"]:
            if r.get("validity", "valid") != "valid" or r.get("outcome") == "refused":
                continue
            samples = r.get("stopped_samples") or []
            kinds["no samples" if not samples else analyse.stop_kind(r)] += 1
            outcomes[letter_of(r)] += 1
    return (f"Accepted pasted ^S trials in the newly admitted cells: {sum(kinds.values())}; output stop by "
            f"{dict(kinds)}; outcomes {dict(sorted(outcomes.items()))}. A stop counts only if it lasts 100 ms or is on at the end "
            f"(analyse.stop_kind). The detector's positive controls were run in the first campaign (same detector, same code); "
            f"this campaign does not rerun them.")


def probe_report(rows):
    pred = {(r["arm"], r["queue"]): r for r in tsv(DEFERRED / "trials.tsv") if r["arm"] in PROBE_ARMS}
    out = []
    table = []
    for (arm, queue), t in sorted(pred.items()):
        rs = [r for r in rows if r["arm"] == arm and r["queue"] == queue]
        valid = [r for r in rs if r.get("validity", "valid") == "valid"]
        labels = Counter(r.get("observed", "-") for r in valid)
        want = t["D2"]
        verdict = "reported (no prediction)" if want == "X" else ("match" if valid and set(labels) == {want} else "differs" if valid else "no data")
        table.append((arm, queue, t["paste"], want, len(rs), len(valid), " ".join(f"{k}:{v}" for k, v in sorted(labels.items())), verdict))
    out.append(md(["probe", "queue", "paste", "predicted", "trials", "valid", "observed", "verdict"], table))
    out.append("")
    for (arm, queue), t in sorted(pred.items()):
        rs = [r for r in rows if r["arm"] == arm and r["queue"] == queue and r.get("validity", "valid") == "valid"]
        if rs:
            out.append(f"{arm} {queue}: first valid trial observation: {json.dumps(rs[0].get('observation'), sort_keys=True)[:1500]}")
    return "\n".join(out)


def write_cells(cells, classes, directory):
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    with (directory / "cells-held.tsv").open("w", newline="") as f:
        w = csv.writer(f, delimiter="\t", lineterminator="\n")
        w.writerow(["queue", "reader", "transition", "paste", "cell_class", "canonical_at_release", "timing_sensitive",
                    "existing_6_18", "existing_7_4", "first_prototype", "D2", "measured", "measured_reps", "processed_at_gate",
                    "paste_state", "composite", "class_D2", "note"])
        for c in cells:
            r = classes.get(c["key"]) if c["measured_cell"] and not c["agree"] else None
            w.writerow([*c["key"], c["cell_class"], c["canonical_at_release"], c["timing_sensitive"], c["existing_6_18"],
                        c["existing_7_4"], c["first_prototype"], c["D2"],
                        (c["M_letter"] or f"?{c['M_status']}") if c["measured_cell"] else "-", c["M_reps"] if c["measured_cell"] else "-",
                        ",".join(str(x) for x in c["gate"]) if c["measured_cell"] else "-", c["state"] if c["measured_cell"] else "-",
                        c["composite"], r["class"] if r else "", r["note"] if r else ""])


def main(argv):
    if not argv or argv[0] in ("-h", "--help"):
        print(__doc__)
        return 2
    classes = read_classes(argv[argv.index("--classes") + 1] if "--classes" in argv else None)
    text, cells, unclassified = report(analyse.load_rows(argv[0]), classes)
    print(text)
    if "--cells-out" in argv:
        write_cells(cells, classes, argv[argv.index("--cells-out") + 1])
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
