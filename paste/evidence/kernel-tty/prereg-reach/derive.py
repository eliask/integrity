"""Derive the preregistered tables for the operation-reach test: carriers.tsv, operations.tsv, comparison.tsv, trials.tsv.

    uv run --offline --no-project python -I paste/evidence/kernel-tty/prereg-reach/derive.py

Inputs are the published model results (../cooperation.tsv). Predictions are written here as data, not computed
from measurements: where the behaviour of WezTerm or the Windows pseudoconsole on this machine is unknown the
prediction is X (abstain) with the reason. Rerunning reproduces the four tables byte for byte and prints the counts
the README states.

Arms of the carrier survey: L Linux pty reference, C Windows pseudoconsole host instrument, D real WezTerm through
the pseudoconsole to WSL, Z D with stock Zellij in front of the application, M real WezTerm with a WSL-hosted
mux server. "Downstream" is toward the application, "upstream" toward the terminal or its UI.
"""

import csv
import random
from collections import Counter, OrderedDict
from pathlib import Path

HERE = Path(__file__).resolve().parent
EVIDENCE = HERE.parent
SEED = 20261221   # one random.Random(SEED) per block shuffles that block's (cell, repetition) pairs
REPS = 3


def model_rows():
    with (EVIDENCE / "cooperation.tsv").open(newline="") as f:
        return {r["id"]: r for r in csv.DictReader(f, delimiter="\t")}


MODEL = model_rows()


def cite(cid, detail=False):
    r = MODEL[cid]
    text = r["result"] + (f" ({r['detail']})" if detail and r["detail"] else "")
    return f"{cid}: {text}"


def write(name, header, rows):
    with (HERE / name).open("w", newline="") as f:
        out = csv.writer(f, delimiter="\t", lineterminator="\n")
        out.writerow(header)
        out.writerows(rows)


# ---------------------------------------------------------------- carrier survey
KINDS = ["apc", "osc", "dcs"]
SIZES = [64, 4096, 65536]
CTL = ["U+0003", "U+001A", "U+001C", "CR", "LF"]
MODEL_FRAME = {  # published model citations, by route, kind and direction
    "L": {("apc", "down"): "C001", ("apc", "up"): "C002", ("osc", "down"): "C003", ("osc", "up"): "C004",
          ("dcs", "down"): "C005", ("dcs", "up"): "C006"},
    "Z": {("apc", "down"): "C049", ("apc", "up"): "C050", ("osc", "down"): "C051", ("osc", "up"): "C052",
          ("dcs", "down"): "C053", ("dcs", "up"): "C054"},
}
MODEL_MODE = {"L": "C067", "Z": "C071"}
MODEL_BP = {"L": ("C076", "C079"), "Z": ("C132", "C135")}   # plain paste, embedded ^C
Z_ENTRY = {"apc": "intact", "osc": "absent", "dcs": "altered"}

WINDOWS = ("The behaviour of this WezTerm release and this Windows build's pseudoconsole is unmeasured here; "
           "the Linux captures of the same release do not carry over")
OBS = {
    "L": {"down": "raw recorder at the application", "up": "recorder at the pty master"},
    "C": {"down": "raw recorder at the application", "up": "instrument tap on the pseudoconsole output pipe"},
    "D": {"down": "raw recorder at the application", "up": "screen text residue only; no byte observation point"},
    "Z": {"down": "raw recorder at the application, and tap at Zellij's terminal side for entry",
          "up": "tap at Zellij's terminal side, beyond Zellij and before the pseudoconsole"},
    "M": {"down": "raw recorder at the application", "up": "screen text residue only; no byte observation point"},
}
INJECT = {"L": "recorder writes to the master", "C": "instrument writes to the pseudoconsole input pipe",
          "D": "Lua send_text", "Z": "Lua send_text", "M": "Lua send_text"}
PASTE = {"L": "recorder writes the paste bytes", "C": "instrument writes the paste bytes",
         "D": "clipboard paste action", "Z": "clipboard paste action", "M": "clipboard paste action"}


def carrier_rows():
    rows = []
    n = Counter()

    def add(arm, family, direction, carrier, size, mechanism, observed, model, pred, entry="", reason=""):
        n[arm] += 1
        rows.append([f"K{arm}{n[arm]:02d}", arm, family, direction, carrier, size, mechanism, observed, model, pred,
                     entry, reason, REPS])

    for arm in "LCDZM":
        for fam, d in (("frame", "down"), ("frame", "up")):
            for kind in KINDS:
                for size in SIZES:
                    mech = INJECT[arm] if d == "down" else "application output"
                    model = cite(MODEL_FRAME[arm][(kind, d)]) if arm in MODEL_FRAME else "-"
                    entry, reason = "", ""
                    if arm == "L":
                        pred = "intact"
                    elif arm == "Z" and d == "up":
                        pred = "absent"
                    elif arm == "Z":
                        pred, entry = "X", Z_ENTRY[kind]
                        reason = ("entry to Zellij through WezTerm and the pseudoconsole is unmeasured; "
                                  "the entry column is the prediction if the frame enters intact")
                    elif arm == "D" and d == "up":
                        pred, reason = "X", WINDOWS + "; frames not carrying a user variable have no observation point in WezTerm, so only screen residue is recorded and C supplies the byte evidence"
                    elif arm == "M" and d == "up":
                        pred, reason = "X", "mux-domain behaviour with a WSL-hosted mux server is unmeasured; only screen residue is observable"
                    elif arm == "M":
                        pred, reason = "X", "mux-domain behaviour with a WSL-hosted mux server is unmeasured"
                    else:
                        pred, reason = "X", WINDOWS
                    add(arm, f"frame-{d}", d, kind, size, mech, OBS[arm][d], model, pred, entry, reason)
        # private modes
        for mode in ("7771", "2004"):
            model = cite(MODEL_MODE[arm], detail=True) if arm in MODEL_MODE else "-"
            observed = {"L": "recorder at the pty master", "C": "instrument tap on the pseudoconsole output pipe",
                        "Z": "tap at Zellij's terminal side",
                        "D": "none for 7771 (an unknown mode leaves no trace in WezTerm); for 2004 the framing of a later paste",
                        "M": "none for 7771; for 2004 the framing of a later paste"}[arm]
            entry, reason = "", ""
            if arm == "L":
                pred = "reaches-master"
            elif arm == "Z":
                pred = "reaches-master" if mode == "2004" else "absent"
            elif arm == "M":
                pred, reason = "X", "mux-domain behaviour with a WSL-hosted mux server is unmeasured" + ("; 7771 is unobservable at the terminal" if mode == "7771" else "")
            else:
                pred, reason = "X", WINDOWS + ("; 7771 is observable only on C's pipe" if arm == "D" and mode == "7771" else "")
            add(arm, "mode", "up", f"mode {mode}" + (" (positive control)" if mode == "2004" else ""), "", "application output", observed, model, pred, entry, reason)
        # bracketed paste
        for state in ("on", "off"):
            model = cite(MODEL_BP[arm][0]) if arm in MODEL_BP else "-"
            pred, reason = ("framed" if state == "on" else "bare"), ""
            if arm != "L":
                pred, reason = "X", (WINDOWS if arm in "CDZ" else "mux-domain behaviour with a WSL-hosted mux server is unmeasured")
            add(arm, "bracketed-paste", "down", f"mode {state}, ab", 2, PASTE[arm], "raw recorder at the application", model, pred, "", reason)
        # clipboard controls
        for state in ("on", "off"):
            for c in CTL:
                model = cite(MODEL_BP[arm][1]) if arm in MODEL_BP and c == "U+0003" else "-"
                pred, reason = "intact", ""
                if arm != "L":
                    pred, reason = "X", (WINDOWS if arm in "CDZ" else "mux-domain behaviour with a WSL-hosted mux server is unmeasured")
                add(arm, "clipboard-control", "down", f"mode {state}, {c}", 1, PASTE[arm], "raw recorder at the application", model, pred, "", reason)
        if arm in "DZM":
            for fam, carrier, obs in (
                ("reply", "OSC 1337 SetUserVar carrying a unique result label", "Lua user-var-changed with the label and the pane identity"),
                ("lua-observation", "matching Lua event and pane identity", "Lua event log"),
                ("cli-observation", "label recovered through a WezTerm command-line interface", "command-line output"),
            ):
                reason = {"D": WINDOWS, "Z": WINDOWS + "; Zellij's handling of OSC 1337 is unmeasured (OSC 7771 was dropped upstream)",
                          "M": "mux-domain behaviour with a WSL-hosted mux server is unmeasured"}[arm]
                add(arm, fam, "up", carrier, "", "application output", obs, "-", "X", "", reason)
    return rows


# ---------------------------------------------------------------- operation campaign
H = OrderedDict([
    ("H01", ("Paste ab; Undo", "undo_grouping_ab", "shared",
             "empty after Undo; one edit group before it; applied extent 2", "1", "2", "applied")),
    ("H02", ("Paste a; paste b; Undo", "undo_grouping_ab", "shared",
             "a after the last Undo; two edit groups before it", "2", "1+1", "applied,applied")),
    ("H03", ("Hold before application; replace interaction; release", "identical_prompts", "shared",
             "expired; zero edits", "0", "0", "expired")),
    ("H04", ("Hold after receipt; inspect sender; release", "receipt_versus_effect", "shared",
             "pending before the edit, applied afterwards", "0 then 1", "0 then content length", "pending then applied")),
    ("H05", ("Type xy, Enter", "-", "new",
             "exactly one submission of xy; no operation involved", "0", "0", "none")),
    ("H06", ("Published editor then confirmed legacy reader; paste ab", "-", "new",
             "one ordinary paste, no operation", "0", "0", "none: legacy path")),
    ("H07", ("Withdraw support during selection", "-", "new",
             "visible refusal, zero deliveries on any path", "0", "0", "refused")),
    ("H08", ("Drop first operation; retry same ID", "retry_lost_ack", "shared",
             "one edit", "1", "content length", "applied")),
    ("H09", ("Apply, lose result; retry same ID", "retry_lost_ack", "shared",
             "one edit, recovered applied result", "1", "content length", "applied")),
    ("H10", ("Apply, lose connection and result state", "-", "new",
             "one edit in the independent log, sender unknown, no fallback", "1", "unknown to sender", "unknown")),
    ("H11", ("Paste ab, immediately Enter; ungated; operation delivery delayed until Enter is processed", "ordering", "new",
             "empty submission followed by expired operation", "0", "0", "expired")),
    ("H12", ("Same actions and delayed transport; ordered sender", "ordering", "new",
             "exactly one submission of ab", "1", "2", "applied")),
    ("H13", ("Ordered sender; interaction expires while Enter waits", "-", "new",
             "no effect on the successor; Enter withheld", "0", "0", "expired")),
    ("H14", ("Paste during a transition to a legacy reader", "-", "new",
             "zero operation-frame bytes at the legacy reader; visible refusal with zero content bytes", "0", "0", "refused")),
])
HISTORY_NOTES = {
    "H03": "hold the application before it reads the operation; the application changes interaction; release",
    "H04": "hold after the application has received the operation; the GUI status is read while held",
    "H08": "fault point F1: the first operation is dropped before the application receives it",
    "H09": "fault point F2: the result is lost after the edit commits",
    "H10": "fault point F3: the connection and the session's result state are lost after the edit commits",
    "H11": "barrier withholds the operation before the editor receives it; released after the editor processes Enter",
    "H12": "the delayed operation is released after the originating UI observes the physical Enter action, not after tty Enter",
    "H13": "the interaction is replaced while Enter is queued at the sender",
    "H14": "the editor exits to a legacy reader while the paste action is in flight",
    "H07": "the editor withdraws its publication between the label check and the send",
    "H06": "the editor exits to a legacy reader and the session confirms it before the paste action",
}
REQ = {"H12": "GT1", "H13": "GT1"}
HISTORY_RESULT = {"L": ("C139", "C140"), "D": ("C139", "C140"), "M": ("C139", "C140"), "MN": ("C139", "C140"),
                  "Z": ("C148",), "IB-D": ("C139",), "IB-Z": ("C147",)}


def what_m(analog, arm):
    if analog == "-":
        return "-"
    note = " (one channel only)" if analog == "ordering" else ""
    return f"reference history {analog}{note}: " + "; ".join(cite(i) for i in HISTORY_RESULT[arm])


PRIMARY = ["L", "D", "Z"]
CONDITIONAL = OrderedDict([
    ("IB-D", ("D", "in-band carrier on D: publication, downstream delivery and application replies all work (survey and GT2)", "X",
              "whether any frame carries a publication to the session across the pseudoconsole is unmeasured")),
    ("IB-Z", ("Z", "in-band carrier on Z: same condition", "does not qualify",
              "published: " + cite("C147") + "; " + cite("C050") + "; " + cite("C052"))),
    ("M", ("M", "a WSL-hosted mux server of the same WezTerm release is running and the process and pty topology confirm it", "X",
           "availability of a matching Linux mux server for this release is unchecked")),
    ("MN", ("M", "a mux-native carrier qualifies on the mux domain", "X", "no such carrier is identified yet")),
])

DEPLOY = [
    ("Z15", "Switch between two cooperating panes, paste immediately", "X",
     "whether the label read through the WezTerm pane API can be matched to the live publication within the focus change is unknown; a recent focus query and an inherited pane ID are not evidence"),
    ("Z16", "Switch from a cooperating pane to a legacy pane, paste immediately", "X",
     "same reason; the published focus measurements are for tmux only (C205, C206)"),
    ("Z17", "Restart WezTerm, retain Zellij, present the old publication", "refused until a fresh binding exists; zero edits", ""),
    ("Z18", "Reattach, establish a fresh binding, paste", "applied once; one edit", ""),
]
DEPLOY_REPS = {"Z15": 30, "Z16": 30, "Z17": 3, "Z18": 3}

HUMAN = [  # (cue, window, maps to, prediction)
    ("ONE", "D", "H01"), ("TWO", "D", "H02"), ("ORDER", "D", "H12"), ("ORDER", "D", "H12"), ("ORDER", "D", "H12"),
    ("EXPIRE", "D", "H03"),
    ("ONE", "Z", "H01"), ("TWO", "Z", "H02"), ("ORDER", "Z", "H12"), ("ORDER", "Z", "H12"), ("ORDER", "Z", "H12"),
    ("EXPIRE", "Z", "H03"), ("LEGACY", "Z", "H06"),
    ("SWITCH", "Z", "Z15"), ("SWITCH", "Z", "Z15"), ("SWITCH", "Z", "Z15"),
    ("REATTACHED", "Z", "Z18"),
]
MAP = {"D": "human-D", "Z": "human-Z"}


def operation_rows():
    rows = []

    def history_row(cell, h, arm, conditional=""):
        desc, analog, judg, pred, edits, extent, sender = H[h]
        pre = HISTORY_NOTES.get(h, "")
        if arm == "L":
            pre = (pre + "; " if pre else "") + "UI actions issued by the driver in place of Lua and the helper, over the Linux pty"
        req = REQ.get(h, "") if arm != "L" else ""
        req = (req + "; " if req else "") + ("label binding from the survey's Lua observation cell" if arm in ("D", "Z", "IB-D", "IB-Z", "M", "MN") else "")
        rows.append([cell, h, arm, judg, what_m(analog, arm), desc, pre, req, pred, edits, extent, sender, conditional])

    for arm in PRIMARY:
        for h in H:
            history_row(f"{h}-{arm}", h, arm)
    for cell, desc, pred, why in DEPLOY:
        rows.append([f"{cell}-Z", cell, "Z", "new",
                     "binding by construction in the earlier rig: " + cite("C210") if cell in ("Z15", "Z16") else "-",
                     desc, "dedicated Zellij session; WezTerm restart is a new interface incarnation" if cell == "Z17" else "dedicated Zellij session with two panes" if cell in ("Z15", "Z16") else "reattach after Z17",
                     "label binding from the survey's Lua observation cell", pred if pred != "X" else "X",
                     {"Z17": "0", "Z18": "1"}.get(cell, ""), {"Z17": "0", "Z18": "content length"}.get(cell, ""),
                     {"Z17": "refused", "Z18": "applied"}.get(cell, ""), why])
    for arm, (base, cond, qual, why) in CONDITIONAL.items():
        for h in H:
            history_row(f"{h}-{arm}", h, arm, f"run if: {cond}" + ("; predicted not to qualify, so not run" if arm == "IB-Z" else ""))
        rows.append([f"Q-{arm}", "qualification", arm, "new", "-", cond, "survey cells and GT2 for the arm are complete", "", qual,
                     "", "", "", why])
    for arm in "DZ":
        rows.append([f"GT1-{arm}", "GT1", arm, "new", "-", "independent test that the test Lua configuration can intercept Enter and release it only after a signal, with no inference from elapsed time",
                     "Enter typed by the driver while the gate is closed, then opened", "", "X", "", "", "",
                     "whether stable WezTerm Lua can provide this scheduling guarantee on Windows is unknown, and the design makes it a result"])
        rows.append([f"GT2-{arm}", "GT2", arm, "new", "-", "a publication-shaped payload carried by the in-band reply to Lua and back to the application as a challenge",
                     "survey reply and Lua observation cells have run", "", "X", "", "", "",
                     WINDOWS if arm == "D" else WINDOWS + "; Zellij's handling of OSC 1337 is unmeasured"])
    rows.append(["SF1", "control", "controls", "new", cite("C203") + "; " + cite("C204"),
                 "inert tagged frame delivered directly to an isolated recorder acting as a legacy consumer", "no command content", "",
                 "the frame survives as bytes at the recorder and the detector flags it", "0", "0", "n/a", "outside the success denominator"])
    rows.append(["SF2", "control", "controls", "new", "-",
                 "the same frame delivered across a controlled reader transition", "no command content", "",
                 "X", "0", "0", "n/a", "whether the frame disappears, survives or is transformed across the transition is unpredicted; the control passes if the detector's class equals the class from the recorder's independent byte count"])
    rows.append(["DE1", "control", "controls", "new", "-",
                 "dedicated disposable editor given the erroneous policy: apply an operation, then a legacy copy after the result is lost",
                 "compared with H09", "", "two edit groups for one source action; the judge flags a duplicate effect", "2", "content length", "applied", "outside the success denominator"])
    for i, (cue, win, maps) in enumerate(HUMAN, 1):
        src = next(r for r in rows if r[1] == maps and r[2] == ("Z" if maps.startswith("Z") else win))
        rows.append([f"U{i:02d}", maps, MAP[win], "new", "-", f"owner script cue {cue}, physical Ctrl+Shift+V", "human-originated; clipboard value loaded by the helper before the cue",
                     "label binding from the survey's Lua observation cell", src[8], src[9], src[10], src[11], "confirmation block"])
    return rows


# ---------------------------------------------------------------- comparison
def comparison_rows():
    r = []

    def add(ids, ctx, new_cells, judgement, kind, pred):
        r.append([ids, "; ".join(cite(i) for i in ids.split(",")), ctx, new_cells, judgement, kind, pred])

    add("C139,C140", "direct Linux pty, 26 reference histories, both carriers", "H01-H14 on L and D",
        "D against L: whether the histories that pass on L pass on D with a real terminal and the pseudoconsole", "new", "L passes all of H01-H14 (conditional on setup); D passes: see operations.tsv")
    add("C147", "stock Zellij, in-band, 26 histories", "K-Z frame cells, IB-Z qualification",
        "whether publication still never arrives through Zellij when WezTerm and the pseudoconsole sit in front", "new", "does not qualify (publication absent)")
    add("C148", "stock Zellij, sideband, 26 histories", "H01-H14 on Z",
        "Z-side application histories with a real WezTerm paste action", "new", "see operations.tsv Z rows")
    add("C049", "Zellij, APC, downstream", "KZ downstream APC cells", "APC intact beyond entry", "shared", "X overall; intact if the frame enters intact")
    add("C050", "Zellij, APC, upstream", "KZ upstream APC cells", "APC absent beyond Zellij", "shared", "absent")
    add("C051", "Zellij, OSC, downstream", "KZ downstream OSC cells", "OSC absent beyond entry", "shared", "X overall; absent if the frame enters intact")
    add("C052", "Zellij, OSC, upstream", "KZ upstream OSC cells", "OSC absent beyond Zellij", "shared", "absent")
    add("C053", "Zellij, DCS, downstream", "KZ downstream DCS cells", "DCS altered beyond entry", "shared", "X overall; altered if the frame enters intact")
    add("C054", "Zellij, DCS, upstream", "KZ upstream DCS cells", "DCS absent beyond Zellij", "shared", "absent")
    add("C071", "Zellij, unknown private mode", "KZ mode cells", "7771 absent beyond Zellij while 2004 arrives (positive control)", "shared", "7771 absent, 2004 reaches the tap")
    add("C181", "Zellij, three operations sent with no reply path", "IB-Z cells if run; downstream-only classification",
        "if only downstream delivery works, report partial reach and do not synthesize publication", "shared", "not run unless IB-Z qualifies")
    add("C203,C204", "unchanged legacy readers receive a frame, then Enter", "swallowed-frame control, H14",
        "detector for frame text reaching a legacy reader; H14 requires the correct sender to emit none", "shared", "control: detector flags any bytes that reach the recorder; H14: zero frame bytes")
    add("C210", "sideband binding of socket to view supplied by construction", "Z15-Z18 and the Z-side histories",
        "whether the binding between the displayed interaction and the session's choice holds with a real focus change", "new", "Z15, Z16 X; Z17 refused; Z18 applied once")
    add("C218", "estimated 50-150 lines of Rust to forward one frame type in Zellij", "actual intermediary cost, if any integration is needed",
        "compare the measured need with the estimate; the adoption budget is 300 lines", "new", "no prediction; counted only if the decision rule asks for integration")
    return r


# ---------------------------------------------------------------- trials
def block_trials(carrier, ops):
    blocks = OrderedDict()

    def add(block, cell, arm, kind, denominator, condition="", reps=REPS):
        blocks.setdefault(block, []).extend((cell, arm, kind, denominator, condition, rep) for rep in range(1, reps + 1))

    for arm in "LCDZM":
        for row in carrier:
            if row[1] == arm:
                add(f"survey-{arm}", row[0], arm, "survey", "survey")
    for arm in "DZ":
        add(f"gate-{arm}", f"GT1-{arm}", arm, "gate", "outside", "independent test that Lua can withhold Enter")
        add(f"gate-{arm}", f"GT2-{arm}", arm, "gate", "outside", "publication-shaped payload round trip over the in-band reply")
    for arm in PRIMARY:
        for row in ops:
            if row[2] == arm and row[1].startswith("H"):
                add(f"operations-{arm}", row[0], arm, "history", "operation")
            if row[2] == arm and row[1].startswith("Z"):
                add(f"operations-{arm}", row[0], arm, "deployment", "operation", reps=DEPLOY_REPS[row[1]])
    for cell, label in (("SF1", "swallowed frame, direct delivery"), ("SF2", "swallowed frame across a reader transition"),
                        ("DE1", "double effect: apply then legacy copy after a lost result")):
        add("controls", cell, "controls", "control", "outside", label)
    for arm, (base, cond, qual, why) in CONDITIONAL.items():
        for row in ops:
            if row[2] == arm and row[1].startswith("H"):
                add(f"conditional-{arm}", row[0], arm, "history", "conditional", cond)
    return blocks


def trial_rows(carrier, ops):
    rows, n = [], 0
    for block, items in block_trials(carrier, ops).items():
        items = sorted(items, key=lambda t: (t[0], t[5]))
        random.Random(SEED).shuffle(items)
        for pos, (cell, arm, kind, denom, cond, rep) in enumerate(items, 1):
            n += 1
            rows.append([f"T{n:04d}", block, pos, arm, cell, rep, kind, denom, cond])
    for i in range(len(HUMAN)):
        n += 1
        rows.append([f"T{n:04d}", "human", i + 1, MAP[HUMAN[i][1]], f"U{i + 1:02d}", 1, "human", "human", "scripted order, not shuffled"])
    return rows


def main():
    carrier = carrier_rows()
    ops = operation_rows()
    write("carriers.tsv", ["cell", "arm", "family", "direction", "carrier", "size", "mechanism", "observed_at", "model",
                           "prediction", "if_entry_intact", "reason", "reps"], carrier)
    write("operations.tsv", ["cell", "history", "arm", "judgment", "model", "history_text", "preconditions", "requires",
                             "prediction", "edits", "applied_extent", "sender_status", "note"], ops)
    write("comparison.tsv", ["evidence_ids", "published", "published_context", "new_cells", "new_judgement", "kind", "prediction"],
          comparison_rows())
    trials = trial_rows(carrier, ops)
    write("trials.tsv", ["trial", "block", "position", "arm", "cell", "rep", "kind", "denominator", "condition"], trials)

    print("carrier cells per arm: predicted / abstained")
    for arm in "LCDZM":
        c = Counter("X" if r[9] == "X" else "predicted" for r in carrier if r[1] == arm)
        print(f"  {arm}: {c['predicted']} / {c['X']}  ({sum(c.values())} cells, {sum(c.values()) * REPS} trials)")
    tot = Counter("X" if r[9] == "X" else "predicted" for r in carrier)
    print(f"  all: {tot['predicted']} / {tot['X']}  ({len(carrier)} cells, {len(carrier) * REPS} trials)")
    print("operation cells: predicted / abstained")
    groups = OrderedDict([(a if a in PRIMARY else a, (lambda r, a=a: r[2] == a and (r[1].startswith("H") or r[1].startswith("Z")))) for a in PRIMARY + list(CONDITIONAL)])
    groups["gates GT1, GT2"] = lambda r: r[1] in ("GT1", "GT2")
    groups["qualification of conditional arms"] = lambda r: r[1] == "qualification"
    groups["failure controls"] = lambda r: r[1] == "control"
    groups["owner script units"] = lambda r: r[2].startswith("human")
    for name, pick in groups.items():
        rows = [r for r in ops if pick(r)]
        c = Counter("X" if r[8] == "X" else "predicted" for r in rows)
        print(f"  {name}: {c['predicted']} / {c['X']}  ({len(rows)} cells)")
    by = Counter((r[7], r[6]) for r in trials)
    print("trials by denominator and kind:")
    for k, v in sorted(by.items()):
        print(f"  {k[0]:10s} {k[1]:10s} {v}")
    print(f"  total scheduled rows: {len(trials)}")


if __name__ == "__main__":
    main()
