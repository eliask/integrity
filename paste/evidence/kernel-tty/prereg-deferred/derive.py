"""Derive the preregistered predictions (D2) and the trial list for the deferred-admission experiment.

    uv run --offline --no-project python -I paste/evidence/kernel-tty/prereg-deferred/derive.py

D2 is the prediction for a kernel that admits a canonical-mode literal insertion when the begun line plus
the paste's wire length fits in 4,095 bytes, holds the whole run until the queue has room for it, and
leaves the noncanonical path as it was. Inputs are tables and harness code, not prose:
  ../prereg/d1-held.tsv           the first experiment's admission inputs per held cell
  ../prototype/cells-held.tsv     what the first prototype and the stand-in did in each held cell
  ../prototype/cells-ordinary.tsv the first prototype's ordinary outcomes
  ../literal-held.tsv             the existing senders' outcomes (Linux 6.18 and 7.4-rc7)
  ../../../experiments/operation-model/held.py and literal.py   the queue fills, framing and settings
Outputs, next to this file: d2-held.tsv, trials.tsv. Rerunning reproduces them byte for byte; the lines it
prints are the counts the note states.

Rule per cell:
  - the first prototype refused it for lack of room, and begun line + wire length <= 4,095: D2 is the
    stand-in's outcome (the whole run is inserted after the reader has made room, nothing before)
  - every other cell: D2 is the first prototype's outcome, push behaviour included
  - the six cells where the stand-in and the first prototype differ are the split-newline controls; D2 is
    the first prototype's outcome (U), not the stand-in's (A)
Letters: L literal, R refused, A altered, I interrupted, U unsafe, S stalled.
"""

import csv
import sys
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
EVIDENCE = HERE.parent
HARNESS = HERE.parents[2] / "experiments" / "operation-model"
sys.dont_write_bytecode = True
sys.path.insert(0, str(HARNESS))
import held  # noqa: E402
import literal  # noqa: E402

SEED = 20261221  # block order: a block is one arm at one queue level; random.Random(SEED) shuffles its (cell, repetition) pairs
REPS = 3
FRAMING = len(literal.START) + len(literal.END)
PASTES = [p for p in literal.PAYLOADS if len(literal.PAYLOADS[p]) <= literal.CANON_MAX]
# First-experiment queue name, published (literal-held.tsv) queue name, the system the first experiment cited.
LEVELS = [("fill:4095", "full"), ("fill:4093", "fill:4093"), ("fill:4090", "fill:4090"), ("fill:4086", "fill:4086"),
          ("fill:4000+typed:90", "fill:4000+typed:90")]
CHANGE = {"noop": "none", "icanon-off": "icanon-on-to-off", "icanon-on": "icanon-off-to-on", "iexten-off": "iexten-off",
          "isig-off": "isig-off", "isig-on": "isig-on", "extproc-reset": "extproc-set-then-reset"}
BACK = {v: k for k, v in CHANGE.items()}


def table(name):
    with (EVIDENCE / name).open(newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def write(name, header, rows):
    with (HERE / name).open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(header)
        out.writerows(rows)


def canonical_at_admission(reader, transition):
    family = "canon" if reader in held.CANONICAL else "raw"
    return "-icanon" not in held.TRANSITIONS[transition][0][family]


def canonical_at_release(reader, transition):
    """The mode in force once the reader has applied its change and reads: only icanon-off and icanon-on change it."""
    before = canonical_at_admission(reader, transition)
    return {"icanon-off": False, "icanon-on": True}.get(transition, before)


def existing(system):
    """(published queue, reader, harness transition) -> the 19 best-existing-sender letters."""
    return {(r["queue"], r["reader"], BACK[r["change"]]): r["best_existing"]
            for r in table("literal-held.tsv") if r["system"] == system}


def main():
    d1 = {(r["queue"], r["reader"], r["transition"], r["paste"]): r for r in table("prereg/d1-held.tsv")}
    proto = {(r["queue"], r["reader"], r["transition"], r["paste"]): r for r in table("prototype/cells-held.tsv")}
    assert d1.keys() == proto.keys() and len(d1) == 5130
    old, new = existing("Linux 6.18"), existing("Linux 7.4-rc7")
    rows = []
    for queue, published in LEVELS:
        filler, prefix = held.queue_bytes(queue)
        begun, completed = len(prefix), len(filler)
        for reader, transition in held.cells(list(literal.READERS), list(held.TRANSITIONS)):
            canonical = canonical_at_admission(reader, transition)
            letters_old = old[(published, reader, transition)]
            letters_new = new.get((published, reader, transition))
            for i, paste in enumerate(PASTES):
                key = (queue, reader, transition, paste)
                a, p = d1[key], proto[key]
                wire = len(literal.PAYLOADS[paste]) + (FRAMING if reader in held.BRACKETED else 0)
                assert (a["canonical_at_admission"], int(a["wire_len"])) == ("yes" if canonical else "no", wire), key
                assert (a["admission"] == "refused") == (p["prototype"] == "R"), key
                assert int(a["free"]) == max(literal.CANON_MAX - begun - completed, 0), key
                fits = begun + wire <= literal.CANON_MAX  # the rule that replaces "wire <= free"
                refused_before = p["prototype"] == "R"
                admitted = not canonical or fits
                assert admitted or refused_before, key
                if refused_before and admitted:
                    cls, d2, source, at_gate = "newly-admitted", p["standin"], "standin", 0
                elif p["standin"] != p["prototype"] and not refused_before:
                    cls, d2, source, at_gate = "split-newline-control", p["prototype"], "prototype", a["processed_at_gate"]
                else:
                    cls, d2, source, at_gate = "carried", p["prototype"], "prototype", a["processed_at_gate"]
                rows.append([queue, reader, transition, CHANGE[transition], paste, wire, begun, int(a["free"]),
                             "yes" if canonical else "no", "yes" if canonical_at_release(reader, transition) else "no",
                             a["admission"], p["prototype"], p["standin"], d2, source, cls, at_gate,
                             "yes" if a["D1"] == "X" else "no", letters_old[i], letters_new[i] if letters_new else "-"])
    write("d2-held.tsv", ["queue", "reader", "transition", "change", "paste", "wire_len", "begun", "free",
                          "canonical_at_admission", "canonical_at_release", "first_prototype_admission", "first_prototype",
                          "standin", "D2", "d2_source", "cell_class", "processed_at_gate", "timing_sensitive",
                          "existing_6_18", "existing_7_4"], rows)
    checks(rows)
    trials(rows)


def checks(rows):
    col = {n: i for i, n in enumerate(["queue", "reader", "transition", "change", "paste", "wire", "begun", "free",
                                       "canon_adm", "canon_rel", "adm", "proto", "standin", "d2", "source", "cls", "gate",
                                       "timing", "old", "new"])}
    g = lambda r, n: r[col[n]]
    new = [r for r in rows if g(r, "cls") == "newly-admitted"]
    ctl = [r for r in rows if g(r, "cls") == "split-newline-control"]
    letters = lambda rs, n="d2": dict(sorted(Counter(g(r, n) for r in rs).items()))
    print(f"newly admitted {len(new)}: D2 {letters(new)}  (Astra 3.2: 1206 L, 159 A, 28 U, 10 S)")
    for q, _ in LEVELS:
        rs = [r for r in new if g(r, "queue") == q]
        print(f"  {q:20} {len(rs):4} {letters(rs)}")
    unsafe = Counter((g(r, "reader")) for r in new if g(r, "d2") == "U")
    print(f"  unsafe by reader {dict(unsafe)}; stalls by reader "
          f"{dict(Counter(g(r, 'reader') for r in new if g(r, 'd2') == 'S'))}")
    m = {(r["queue"], r["reader"], r["transition"], r["paste"]): r["M"] for r in table("prereg/d1-held.tsv")}
    diff = Counter((m[(g(r, 'queue'), g(r, 'reader'), g(r, 'transition'), g(r, 'paste'))], g(r, "d2")) for r in new)
    print(f"  M against D2 over the newly admitted: differ {dict((k, v) for k, v in diff.items() if k[0] != k[1])}")
    print(f"  mode when room appears: canonical {sum(g(r, 'canon_rel') == 'yes' for r in new)}, "
          f"noncanonical {sum(g(r, 'canon_rel') == 'no' for r in new)} "
          f"(transitions {dict(Counter(g(r, 'transition') for r in new if g(r, 'canon_rel') == 'no'))})")
    print(f"split-newline controls {len(ctl)}: prototype {letters(ctl, 'proto')} stand-in {letters(ctl, 'standin')} D2 "
          f"{letters(ctl)}; {sorted({(g(r, 'queue'), g(r, 'reader')) for r in ctl})}")
    whole = letters(rows)
    print(f"whole grid {len(rows)}: D2 {whole}  prototype {letters(rows, 'proto')}  existing 6.18 {letters(rows, 'old')} "
          f"(Astra 3.3: L 4140, R 0, A 834, S 30, U 126; prototype 2934/1403/675/20/98; existing 3689/0/1103/162/150 + I 26)")
    pair = Counter((g(r, "old"), g(r, "d2")) for r in rows)
    for o in "LAISU":
        print(f"  existing {o}: " + " ".join(f"{d} {pair[(o, d)]}" for d in "LAISU"))
    gains = sum(v for (o, d), v in pair.items() if d == "L" and o != "L")
    losses = sum(v for (o, d), v in pair.items() if o == "L" and d != "L")
    print(f"  gains {gains}, losses {losses}, net {gains - losses}; previously literal refused by the prototype and "
          f"literal again: {sum(g(r, 'old') == 'L' and g(r, 'proto') == 'R' and g(r, 'd2') == 'L' for r in rows)} of "
          f"{sum(g(r, 'old') == 'L' and g(r, 'proto') == 'R' for r in rows)}")
    six = [r for r in rows if g(r, "old") == "L" and g(r, "d2") == "U"]
    print(f"  literal to unsafe {len(six)}: {sorted({(g(r, 'reader'), g(r, 'transition'), g(r, 'paste'), g(r, 'queue')) for r in six})}")
    print(f"  previously unsafe now literal {pair[('U', 'L')]}")
    ts = [r for r in rows if g(r, "timing") == "yes"]
    print(f"timing-sensitive {len(ts)}: D2 {letters(ts)}; inside the newly admitted {sum(g(r, 'cls') == 'newly-admitted' for r in ts)}; "
          f"controls among them {sum(g(r, 'cls') == 'split-newline-control' for r in ts)}")
    rest = [r for r in rows if g(r, "timing") == "no"]
    print(f"conservative (excluding timing-sensitive) {len(rest)}: D2 {letters(rest)}  (Astra 3.4: 3789 L, 820 A, 116 U, 26 S over 4751)")
    # the same-version subset: the three levels with a 7.4-rc7 existing-sender column
    sv = [r for r in rows if g(r, "new") != "-"]
    p2 = Counter((g(r, "new"), g(r, "d2")) for r in sv)
    print(f"same-version subset {len(sv)}: gains {sum(v for (o, d), v in p2.items() if d == 'L' and o != 'L')}, "
          f"losses {sum(v for (o, d), v in p2.items() if o == 'L' and d != 'L')}; versions differ in "
          f"{sum(g(r, 'old') != g(r, 'new') for r in sv)} cells")
    # the ordinary matrix is unchanged: every ordinary request starts on an empty queue
    ordin = table("prototype/cells-ordinary.tsv")
    print(f"ordinary {len(ordin)}: prototype {dict(sorted(Counter(r['prototype'] for r in ordin).items()))}")
    s = sum(1 for r in new if g(r, "paste") == "ctrl-s" and g(r, "d2") == "L" and
            m[(g(r, 'queue'), g(r, 'reader'), g(r, 'transition'), g(r, 'paste'))] == "S")
    print(f"pasted ^S: M predicts S, D2 predicts L in {s} newly admitted cells (Astra: 25)")


def trials(rows):
    header = ["arm", "queue", "reader", "transition", "paste", "sender", "framed", "wire_len", "first_prototype", "D2",
              "reps", "in_total", "note"]
    out = []
    framed = lambda r: "yes" if r[1] in held.BRACKETED else "no"
    for cls, arm in (("newly-admitted", "deferred-held"), ("split-newline-control", "split-newline-control")):
        for r in rows:
            if r[15] == cls:
                out.append([arm, r[0], r[1], r[2], r[4], "literal-insertion", framed(r), r[5], r[11], r[13], REPS, "yes",
                            "" if cls == "newly-admitted" else "unchanged noncanonical path; D2 is the first prototype's measured U"])
    # Targeted probes: reader cat, stated predictions, run outside the application-trial total.
    five = next(p for p in PASTES if len(literal.PAYLOADS[p]) == 5)
    boundary = [("fill:5+typed:4090", "admitted", "begun 4,090 + wire 5 = 4,095: admitted whole, nothing processed before the completed line is read, then inserted in one pass"),
                ("fill:4+typed:4091", "refused", "begun 4,091 + wire 5 = 4,096: refused at once, no byte published (no spill storage)")]
    for queue, d2, expect in boundary:
        f, b = held.queue_bytes(queue)
        assert len(f) + len(b) == literal.CANON_MAX, queue
        out.append(["probe-boundary", queue, "cat", "noop", five, "literal-insertion", "no", 5, "-", d2, REPS, "no", expect])
    probes = [
        ("probe-ordering", "fill:4090", "lf", "ordinary line written before the insertion is read before it; an ordinary line written after the gate opens and the run has been read arrives after it; the run is contiguous",
         "in-order"),
        ("probe-flush", "fill:4095", "text", "input flush while the run is held discards all of it: the reader sees none of its bytes, later ordinary input is delivered, no kernel warning",
         "discarded"),
        ("probe-hangup", "fill:4095", "text", "hangup while the run is held cancels it: the reader sees none of its bytes, no kernel warning, storage reclaimed",
         "cancelled"),
        ("probe-no-progress", "fill:4095", "text", "reader never reads for the observation window: the request is accepted whole without blocking, no prefix is processed, a second request while the first is held would block, no kernel worker accumulates CPU beyond a stock kernel's idle",
         "held"),
        ("probe-concurrent-typing", "fill:4095", "text", "ordinary input written while the run is held: observed and reported, no prediction (genuinely undetermined)",
         "X"),
        ("probe-release-race", "fill:4095", "text", "flush or hangup racing the release of a held run: observed and reported, no prediction (genuinely undetermined)",
         "X"),
    ]
    for arm, queue, paste, note, d2 in probes:
        out.append([arm, queue, "cat", "noop", paste, "literal-insertion", "no", len(literal.PAYLOADS[paste]), "-", d2,
                    REPS, "no", note])
    write("trials.tsv", header, out)
    cells, runs = Counter(), Counter()
    for r in out:
        cells[r[0]] += 1
        runs[r[0]] += r[10]
    for arm in cells:
        print(f"{arm:26} cells {cells[arm]:5} trials {runs[arm]:5}")
    primary = ("deferred-held", "split-newline-control")
    print(f"application trials: cells {sum(cells[a] for a in primary)} trials {sum(runs[a] for a in primary)}  (Astra: 4,227)")
    print(f"blocks (arm, queue) {len({(r[0], r[1]) for r in out if r[11] == 'yes'})}; seed {SEED}")


main()
