"""Derive the tables of amendment 1 to the operation-reach test: bindings.tsv, probe.tsv, cells.tsv, trials.tsv.

    uv run --offline --no-project python -I paste/evidence/kernel-tty/prereg-reach/amendment-1/derive.py

Inputs are the frozen tables one directory up (carriers.tsv, operations.tsv, trials.tsv). Reruns that repeat a
frozen cell take its prediction unchanged and keep the frozen trial order; new cells carry the prediction written
here. Rerunning reproduces the four tables byte for byte and prints the counts the README states.
"""

import csv
import itertools
import random
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
FROZEN = HERE.parent
SEED = 202612211   # one random.Random(SEED) per new block shuffles that block's (cell, repetition) pairs
MODS = ["SHIFT", "CTRL", "ALT", "SUPER"]
# A payload is acceptable for the recorder if every fragment between control bytes and escape markers is empty:
# the frozen validator's rule (reach/payload.py) restricted to what the key probe sends.
MARK = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]|\x1b[_\]P\\]|[\x00-\x1f\x7f]")


def tsv(path):
    with path.open(newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def write(name, header, rows):
    with (HERE / name).open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(header)
        out.writerows(rows)


def modsets(required=()):
    """Every set of the four modifiers that contains `required`, as WezTerm writes it ('NONE' when empty)."""
    out = []
    for n in range(len(MODS) + 1):
        for combo in itertools.combinations(MODS, n):
            if set(required) <= set(combo):
                out.append("|".join(combo) or "NONE")
    return out


def has(mods, m):
    return m in mods.split("|")


# ---------------------------------------------------------------- the fix
def bindings():
    """Every key event whose bytes contain CR or LF, bound to the gate; the release sends the same key and modifiers.
    show-keys normalises a mapped letter held with SHIFT to the upper-case letter without SHIFT."""
    rows = []
    for key, shown, why in (("phys:Return", "Return (Physical)", "the main Enter key, matched by position before any mapped binding"),
                            ("phys:KeypadEnter", "KeypadEnter (Physical)", "the keypad Enter key, matched by position"),
                            ("mapped:Enter", "Enter", "any key that the layout maps to Enter (CR)")):
        for m in modsets():
            rows.append([key, m, "Enter", shown, m, why])
    for letter, byte in (("m", "CR"), ("j", "LF")):
        for m in modsets(["CTRL"]):
            up = has(m, "SHIFT")
            shown_mods = "|".join(x for x in m.split("|") if x != "SHIFT")
            rows.append([f"mapped:{letter}", m, letter, letter.upper() if up else letter, shown_mods,
                         f"Ctrl+{letter.upper()} sends {byte}"])
    return rows


def predicted(key, mods):
    """WezTerm's legacy key encoding (no CSI u, no modifyOtherKeys, newline mode off): ESC first when ALT is held;
    Enter is CR whatever else is held; a letter held with CTRL is its C0 control byte; SUPER adds nothing."""
    esc = b"\x1b" if has(mods, "ALT") else b""
    if key == "Enter":
        return esc + b"\r"
    return esc + bytes([ord(key) & 0x1F])


def probe():
    rows = []
    for key in ["Enter"] + [chr(c) for c in range(ord("a"), ord("z") + 1)]:
        for m in modsets() if key == "Enter" else modsets(["CTRL"]):
            b = predicted(key, m)
            assert all(not seg for seg in MARK.split(b)), (key, m)       # only control bytes reach the recorder
            crlf = b"\r" in b or b"\n" in b
            bound = ("phys:Return, mapped:Enter" if key == "Enter" else f"mapped:{key}") if crlf else "-"
            rows.append([key, m, b.hex(), "yes" if crlf else "no", bound])
    return rows


# ---------------------------------------------------------------- cells
NEW = {
    "KB-D": ("keys-D", "D", "show-keys lists exactly the 64 gate bindings of bindings.tsv, each mapped to its own gate event, "
             "and the Ctrl+V paste binding in the default key table", "wezterm show-keys for the test configuration"),
    "KE-D": ("keys-D", "D", "of the 224 key events in probe.tsv, exactly the 32 marked yes produce CR or LF at the recorder, "
             "and each is bound to the gate", "SendKey of each event into a raw recorder, one Lua command per event"),
    "DCS-P": ("dcs-Z", "Z", "the pane-group plugin (multiple-select) appears in Zellij's redraw and the pane's program "
              "does not receive ESC P", "64-byte DCS string written to stock Zellij's terminal side through a pty"),
    "DCS-0": ("dcs-Z", "Z", "no pane-group plugin; the program receives the text intact",
              "the same 64-byte text without the DCS introducer and terminator"),
}
OWNER = [("MH", "held paste: press Ctrl+Shift+V, then Enter; the operation is held at least 2 s",
          "the Enter reaches the gate, waits while the operation is held and is released after the edit; exactly one submission of ab"),
         ("MM", "modifiers held: press Ctrl+Shift+V and, still holding Ctrl+Shift, press Enter; the operation is held as in MH",
          "the Enter reaches the gate with CTRL or SHIFT logged, waits and is released after the edit with the same modifiers; exactly one submission of ab"),
         ("MP", "plain: press Ctrl+Shift+V, release, then Enter; no hold",
          "the Enter reaches the gate; exactly one submission of ab")]


def cells():
    carriers = {r["cell"]: r for r in tsv(FROZEN / "carriers.tsv")}
    ops = {r["cell"]: r for r in tsv(FROZEN / "operations.tsv")}
    rows = []
    for c in ("KB-D", "KE-D"):
        rows.append([c, *NEW[c][:2], "-", "new", NEW[c][2], "", NEW[c][3]])
    for c, r in carriers.items():
        if r["arm"] == "Z":
            rows.append([c, "survey-Z", "Z", c, "frozen", r["prediction"], r["if_entry_intact"], "as frozen; stock Zellij"])
    for c in ("GT1-D", "GT1-Z", "GT2-Z"):
        rows.append([c, f"gate-{c[-1]}", c[-1], c, "frozen", ops[c]["prediction"], "", "as frozen; the amended configuration"
                     + ("; stock Zellij" if c.endswith("Z") else "")])
    for c in ("H12-D", "H13-D"):
        rows.append([c, "regression-D", "D", c, "frozen", ops[c]["prediction"], "",
                     "as frozen, with the stand-in calling the handler of the Ctrl+Shift+Enter binding"])
    for c, r in ops.items():
        if r["arm"] == "Z":
            rows.append([c, "operations-Z", "Z", c, "frozen", r["prediction"], "", "as frozen; stock Zellij"])
    for c in ("SF1", "SF2", "DE1"):
        rows.append([f"{c}-Z", "controls-Z", "Z", c, "frozen", ops[c]["prediction"], "",
                     "the frozen control, with the frame or legacy copy sent by Lua send_text through stock Zellij"])
    for c in ("DCS-P", "DCS-0"):
        rows.append([c, *NEW[c][:2], "-", "new", NEW[c][2], "", NEW[c][3]])
    for arm in "DZ":
        for c, how, pred in OWNER:
            rows.append([f"{c}-{arm}", "human-a1", arm, "H12", "new", pred, "", how])
    return rows


def trials(cell_rows):
    frozen = tsv(FROZEN / "trials.tsv")
    out = []

    def add(block, items):
        for pos, (cell, rep, src, judged) in enumerate(items, 1):
            arm = next(r[2] for r in cell_rows if r[0] == cell)
            out.append([f"A{len(out) + 1:03d}", block, pos, arm, cell, rep, src, judged])

    def shuffled(pairs):
        items = sorted(pairs)
        random.Random(SEED).shuffle(items)
        return [(c, r, "-", "-" if c in NEW else c) for c, r in items]

    def rerun(block, pick=lambda t: True, rename=lambda c: c):
        return [(rename(t["cell"]), int(t["rep"]), t["trial"], t["cell"]) for t in frozen if t["block"] == block and pick(t)]

    add("keys-D", shuffled([(c, k) for c in ("KB-D", "KE-D") for k in (1, 2, 3)]))
    add("survey-Z", rerun("survey-Z"))
    add("gate-D", rerun("gate-D", lambda t: t["cell"] == "GT1-D"))
    add("gate-Z", rerun("gate-Z"))
    add("regression-D", shuffled([(c, k) for c in ("H12-D", "H13-D") for k in (1, 2, 3)]))
    add("operations-Z", rerun("operations-Z"))
    add("controls-Z", rerun("controls", rename=lambda c: c + "-Z"))
    add("dcs-Z", shuffled([(c, k) for c in ("DCS-P", "DCS-0") for k in range(1, 6)]))
    add("human-a1", [(f"{c}-{arm}", k, "-", "H12") for arm in "DZ" for c, _, _ in OWNER for k in (1, 2, 3)])
    return out


def main():
    b, p = bindings(), probe()
    write("bindings.tsv", ["binding", "mods", "release_key", "shown_key", "shown_mods", "reason"], b)
    write("probe.tsv", ["key", "mods", "predicted_hex", "cr_or_lf", "bound_by"], p)
    c = cells()
    write("cells.tsv", ["cell", "block", "arm", "judged_as", "source", "prediction", "if_entry_intact", "procedure"], c)
    t = trials(c)
    write("trials.tsv", ["trial", "block", "position", "arm", "cell", "rep", "reruns", "judged_as"], t)
    print(f"bindings: {len(b)}; probed key events: {len(p)}, of which CR or LF: {sum(r[3] == 'yes' for r in p)}")
    print(f"cells: {len(c)} ({sum(r[4] == 'frozen' for r in c)} with frozen predictions, {sum(r[4] == 'new' for r in c)} new)")
    blocks = {}
    for r in t:
        blocks[r[1]] = blocks.get(r[1], 0) + 1
    print("trials: " + ", ".join(f"{k} {v}" for k, v in blocks.items()) + f"; total {len(t)}")


if __name__ == "__main__":
    main()
