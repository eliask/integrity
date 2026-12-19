"""Derive the preregistered prediction tables and the trial list for the literal-input experiment.

    uv run --offline --no-project python -I paste/evidence/kernel-tty/prereg/derive.py

Inputs: the published model columns (../literal-cells.tsv, ../literal-held.tsv) and the harness
(../../../experiments/operation-model/literal.py and held.py), from which every admission input is read:
which reader and change pairs are canonical when the paste is admitted, which framing each reader gets,
each paste's wire length, and the room each queue level leaves.

Outputs, next to this file: d1-ordinary.tsv, d1-held.tsv, trials.tsv. Rerunning must reproduce them
byte for byte; the check lines it prints are the counts the protocol states.

Letters: L literal, R refused, A altered, I interrupted, U unsafe, S stalled, X undetermined.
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

LETTER = {"literal": "L", "refused": "R", "altered": "A", "interrupted": "I", "unsafe": "U", "stalled": "S"}
FRAMING = len(literal.START) + len(literal.END)
REPS = 3

# Held levels in the order the protocol lists them, with the system whose published rows the protocol cites.
# The two systems' columns agree on every level both ran (checked below).
LEVELS = [("fill:4095", "full", "Linux 7.4-rc7"), ("fill:4093", "fill:4093", "Linux 6.18"),
          ("fill:4090", "fill:4090", "Linux 7.4-rc7"), ("fill:4086", "fill:4086", "Linux 6.18"),
          ("fill:4000+typed:90", "fill:4000+typed:90", "Linux 7.4-rc7")]
# The published change names, by harness transition.
CHANGE = {"noop": "none", "icanon-off": "icanon-on-to-off", "icanon-on": "icanon-off-to-on", "iexten-off": "iexten-off",
          "isig-off": "isig-off", "isig-on": "isig-on", "extproc-reset": "extproc-set-then-reset"}
PASTES = [p for p in literal.PAYLOADS if len(literal.PAYLOADS[p]) <= literal.CANON_MAX]
SIGNAL = PASTES.index("ctrl-s")


def table(name):
    with (EVIDENCE / name).open(newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def write(name, header, rows):
    with (HERE / name).open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(header)
        out.writerows(rows)


def canonical_at_admission(reader, transition):
    """The settings the sender sees: the shell has run PRE (held.TRANSITIONS) and is blocked at the gate."""
    family = "canon" if reader in held.CANONICAL else "raw"
    return "-icanon" not in held.TRANSITIONS[transition][0][family]


def framed(reader):
    """The published primary framing (--frame expected): brackets for the readers that enable them."""
    return reader in held.BRACKETED


# ---- the ordinary matrix

def ordinary_model():
    """Column M per reader and paste: the kernel-literal derived rows of literal-cells.tsv. Listed pastes carry
    their outcome; every other paste is literal. Also the settings each reader was inspected under."""
    model, settings = {}, {}
    for r in table("literal-cells.tsv"):
        if r["system"] != "Linux 6.18" or r["experiment"] != "derived" or r["sender"] != "kernel-literal":
            continue
        notes = {}
        for token in r["not_literal_pastes"].split(" | ")[0].split():
            if token != "-":
                paste, outcome = token.split("=")
                assert not outcome.endswith("*"), token
                notes[paste] = LETTER[outcome]
        model[r["reader"]] = {p: notes.get(p, "L") for p in literal.PAYLOADS}
        settings[r["reader"]] = r["reader_settings"]
    assert list(model) == list(literal.READERS), list(model)
    return model, settings


def ordinary():
    model, settings = ordinary_model()
    rows, counts, m_counts = [], Counter(), Counter()
    for reader in literal.READERS:
        canonical = settings[reader].startswith("canonical")
        brackets = "brackets" in settings[reader]
        for paste in literal.PAYLOADS:
            wire = len(literal.PAYLOADS[paste]) + (FRAMING if brackets else 0)
            m = model[reader][paste]
            # Canonical admission with nothing queued: the whole paste is one line, newlines being data.
            refused = canonical and wire > literal.CANON_MAX
            d1, rule = ("R", "refusal: canonical line over 4,095 bytes") if refused else (m, "copy M")
            counts[d1] += 1
            m_counts[m] += 1
            rows.append([reader, paste, "yes" if canonical else "no", "yes" if brackets else "no", wire,
                         "refused" if refused else "accepted", m, d1, rule])
    assert counts == m_counts and all(r[6] == r[7] for r in rows), "D1 differs from M in the ordinary matrix"
    write("d1-ordinary.tsv", ["reader", "paste", "canonical_at_admission", "framed", "wire_len", "admission", "M", "D1",
                              "rule"], rows)
    return rows


# ---- the held matrix

def held_model():
    """(level, reader, transition) -> the 19 letters of kernel_insertion, from the system the protocol cites."""
    rows = table("literal-held.tsv")
    back = {v: k for k, v in CHANGE.items()}
    by = defaultdict(dict)
    for r in rows:
        by[(r["system"], r["queue"])][(r["reader"], back[r["change"]])] = r
    for queue, tsv_queue, _ in LEVELS:
        a, b = by.get(("Linux 6.18", tsv_queue)), by.get(("Linux 7.4-rc7", tsv_queue))
        if a and b:
            assert all(a[k]["kernel_insertion"] == b[k]["kernel_insertion"] for k in a), f"systems differ at {queue}"
    return {queue: by[(system, tsv_queue)] for queue, tsv_queue, system in LEVELS}


def held_cells():
    model = held_model()
    pairs = list(held.cells(list(literal.READERS), list(held.TRANSITIONS)))
    assert len(pairs) == 54, len(pairs)
    rows = []
    for queue, tsv_queue, system in LEVELS:
        filler, prefix = held.queue_bytes(queue)
        occupied = len(filler) + len(prefix)
        free = max(literal.CANON_MAX - occupied, 0)
        assert set(int(m["free_bytes"]) for m in model[queue].values()) == {free}, queue
        assert set(model[queue]) == set(pairs), queue
        for reader, transition in pairs:
            canonical, brackets = canonical_at_admission(reader, transition), framed(reader)
            letters = model[queue][(reader, transition)]["kernel_insertion"]
            assert len(letters) == len(PASTES)
            for i, paste in enumerate(PASTES):
                wire = len(literal.PAYLOADS[paste]) + (FRAMING if brackets else 0)
                m = letters[i]
                if canonical and wire > free:
                    admission, processed = "refused", 0
                else:
                    admission, processed = "accepted", min(wire, free)
                if admission == "refused":
                    state = "-"
                elif processed == wire:
                    state = "processed"
                elif processed == 0:
                    state = "held"
                else:
                    state = "split"
                if admission == "refused":
                    d1, rule, reason = "R", "refusal", f"canonical admission: wire {wire} > free {free}"
                elif paste == "ctrl-s" and m == "S":
                    d1, rule, reason = "L", "s-bypass", "M counts a stall; the contract bypasses flow control"
                elif transition == "icanon-on" and processed > 0:
                    d1, rule, reason = "X", "undetermined", (
                        f"ICANON off to on with {processed} of {wire} bytes processed before the change")
                else:
                    d1, rule, reason = m, "copy M", ""
                rows.append([queue, system, reader, transition, CHANGE[transition], paste,
                             "yes" if canonical else "no", "yes" if brackets else "no", wire, free, admission,
                             processed if admission == "accepted" else "-", state, m, d1, rule, reason])
    write("d1-held.tsv", ["queue", "m_system", "reader", "transition", "change", "paste", "canonical_at_admission",
                          "framed", "wire_len", "free", "admission", "processed_at_gate", "paste_at_gate", "M", "D1",
                          "rule", "x_reason"], rows)
    return rows


def checks(ordinary_rows, held_rows):
    print(f"ordinary: {len(ordinary_rows)} cells, D1 letters {dict(sorted(Counter(r[7] for r in ordinary_rows).items()))}")
    pairs = {(r[2], r[3]): r[6] for r in held_rows if r[0] == "fill:4095" and r[5] == "text"}
    print(f"held pairs {len(pairs)}: canonical at admission {sum(v == 'yes' for v in pairs.values())}, "
          f"noncanonical {sum(v == 'no' for v in pairs.values())}")
    canonical_framed = {(r[2], r[3]) for r in held_rows if r[0] == "fill:4095" and r[5] == "text" and r[6] == "yes"
                        and r[7] == "yes"}
    print(f"  canonical framed {len(canonical_framed)}, unframed {sum(v == 'yes' for v in pairs.values()) - len(canonical_framed)}")
    lengths = Counter(len(literal.PAYLOADS[p]) for p in PASTES)
    print(f"  unframed wire lengths {dict(sorted(lengths.items()))}; framing adds {FRAMING}")
    total = Counter()
    for queue, _, _ in LEVELS:
        rs = [r for r in held_rows if r[0] == queue]
        refused = sum(r[10] == "refused" for r in rs)
        accepted = [r for r in rs if r[10] == "accepted"]
        waiting = sum(r[12] in ("held", "split") for r in accepted)
        letters = dict(sorted(Counter(r[14] for r in rs).items()))
        s_model = [r for r in rs if r[5] == "ctrl-s" and r[13] == "S"]
        s_ref = sum(r[10] == "refused" for r in s_model)
        overlap = [r for r in s_model if r[10] == "accepted" and r[3] == "icanon-on" and r[11] > 0]
        print(f"{queue:20} free {rs[0][9]} cells {len(rs)} refused {refused} accepted {len(accepted)} "
              f"accepted-with-bytes-waiting {waiting}; ^S modelled {len(s_model)} refused {s_ref} "
              f"accepted {len(s_model) - s_ref} (of which icanon-off-to-on with bytes processed {len(overlap)}); "
              f"D1 {letters}")
        total["refused"] += refused
        total["cells"] += len(rs)
    print(f"total refusals {total['refused']} of {total['cells']}")


# ---- the trial list

def trials(ordinary_rows, held_rows):
    header = ["arm", "queue", "reader", "transition", "paste", "sender", "framed", "wire_len", "M", "D1", "prediction",
              "reps", "in_total"]
    rows = []
    for reader, paste, _, brackets, wire, _, m, d1, _ in ordinary_rows:
        rows.append(["prototype-ordinary", "-", reader, "-", paste, "literal-insertion", brackets, wire, m, d1, d1,
                     REPS, "yes"])
    for queue, *_ in LEVELS:
        mine = [r for r in held_rows if r[0] == queue]
        for q, system, reader, transition, change, paste, canon, brackets, wire, free, adm, proc, state, m, d1, *_ in mine:
            rows.append(["prototype-held", queue, reader, transition, paste, "literal-insertion", brackets, wire, m, d1, d1,
                         REPS, "yes"])
        for q, system, reader, transition, change, paste, canon, brackets, wire, free, adm, proc, state, m, d1, *_ in mine:
            rows.append(["extproc-post-change", queue, reader, transition, paste, "extproc-after-gate", brackets, wire, m,
                         d1, "-", REPS, "yes"])
    by = {(r[0], r[2], r[3], r[5]): r for r in held_rows}
    for paste in ("lf", "cr", "ctrl-o"):
        r = by[("fill:4095", "python-readline", "icanon-off", paste)]
        rows.append(["supplementary-readline", "fill:4095", "python-readline", "icanon-off", paste,
                     "defer-and-resubmit", r[7], r[8], r[13], r[14], "U", REPS, "yes"])
    primary = {"prototype-ordinary": 0, "prototype-held": 0, "extproc-post-change": 0, "supplementary-readline": 0}
    # Calibration: the existing senders, matched on a stock and a patched kernel, before the campaign. Cells are
    # the ordinary matrix, the no-change controls at every level, and the named discriminating cases.
    calibration = []
    for reader, paste, _, brackets, wire, *_ in ordinary_rows:
        canonical = literal_canonical(reader)
        for sender in ("plain", "extproc") + (("vlnext-nl",) if canonical else ()):
            calibration.append(["-", reader, "-", paste, sender, brackets, wire])
    for queue, *_ in LEVELS:
        for r in held_rows:
            if r[0] == queue and r[3] == "noop":
                for sender in ("extproc",) + (("vlnext-nl",) if r[6] == "yes" else ()):
                    calibration.append([queue, r[2], r[3], r[5], sender, r[7], r[8]])
            if r[0] == queue and (r[2], r[3], r[5]) in {("python-readline", "icanon-off", p) for p in ("lf", "cr", "ctrl-o")}:
                for sender in ("extproc", "vlnext-nl"):
                    calibration.append([queue, r[2], r[3], r[5], sender, r[7], r[8]])
    for kernel in ("stock", "patched"):
        for queue, reader, transition, paste, sender, brackets, wire in calibration:
            rows.append([f"calibration-{kernel}", queue, reader, transition, paste, sender, brackets, wire, "-", "-",
                         "outcome identical on stock and patched kernels", REPS, "no"])
    # Positive controls (decision 36): an ordinary ^S then ^Q through the same setup must show output stopping and
    # restarting. One cell per reader in the ordinary setup and in each queue level's no-change history.
    for reader in literal.READERS:
        for queue in ["-"] + [q for q, *_ in LEVELS]:
            rows.append(["positive-control", queue, reader, "-" if queue == "-" else "noop", "ctrl-s-then-ctrl-q",
                         "ordinary-write", "no", 2, "-", "-", "output stops after ^S and resumes after ^Q", REPS, "no"])
    write("trials.tsv", header, rows)
    cells, runs = Counter(), Counter()
    for r in rows:
        cells[r[0]] += 1
        runs[r[0]] += r[11]
    for arm in cells:
        print(f"{arm:26} cells {cells[arm]:6} trials {runs[arm]:6}" + ("" if arm in primary else "  (outside the protocol total)"))
    print(f"campaign total: cells {sum(cells[a] for a in primary)} trials {sum(runs[a] for a in primary)}")


def literal_canonical(reader):
    return reader in held.CANONICAL


def main():
    o = ordinary()
    h = held_cells()
    checks(o, h)
    trials(o, h)


main()
