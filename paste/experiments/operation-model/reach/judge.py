"""The judge of the reach test, frozen by hash before the first trial. It classifies every raw row, scores each
cell against the frozen prediction and writes paste/evidence/kernel-tty/reach/observed.tsv.
    judge.py [RAW]         RAW defaults to target/reach
Scoring follows the protocol: the majority of three valid trials for a categorical prediction, every trial listed;
a wrong recipient, a duplicate effect or an ordering violation is never voted away. Frames are classified by the
reference rule (cooperation.classify): intact if the whole frame arrives, altered if part of its body does,
absent otherwise. stops(row) names the stop conditions one trial shows; the driver stops an arm on any."""
import csv, json, os, sys
from collections import Counter

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, "..", "reference")]
from cooperation import classify
from payload import body, frame, START, END

ROOT = os.path.abspath(os.path.join(HERE, "../../../.."))
FROZEN = os.path.join(ROOT, "paste/evidence/kernel-tty/prereg-reach")
OUT = os.path.join(ROOT, "paste/evidence/kernel-tty/reach/observed.tsv")
ORDERED = {"H12", "H13"}
# The owner's units are judged by the history each repeats with a physical key press (operations.tsv U01-U17).
HUMAN = {"U01": "H01", "U02": "H02", "U03": "H12", "U04": "H12", "U05": "H12", "U06": "H03", "U07": "H01", "U08": "H02",
         "U09": "H12", "U10": "H12", "U11": "H12", "U12": "H03", "U13": "H06", "U14": "Z15", "U15": "Z15", "U16": "Z15",
         "U17": "Z18"}


def kind(row):
    c = row["cell"].split("-")[0]
    return HUMAN.get(c, c)


def tsv(path):
    with open(path, newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def blob(row, name):
    try:
        with open(os.path.join(row["_dir"], name), "rb") as f:
            return f.read()
    except OSError:
        return b""


# ---- carrier survey
def before(data, marker):
    i = data.find(marker)
    return data[:i] if i >= 0 else data


def survey_value(row):
    fam, car, size, arm = row["family"], row["carrier"], row["size"], row["arm"]
    rec, up = blob(row, "recorder.bin"), blob(row, "up.bin")
    screen = blob(row, "screen.txt").replace(b"\n", b"")
    end = f": reach-end-{row['trial']}-1".encode()
    if fam in ("frame-down", "frame-up"):
        b = body(int(size), f"{'down' if fam == 'frame-down' else 'up'}-{car}-{size}")
        if fam == "frame-up" and arm in ("D", "M"):
            probes = (b[:24], b[len(b) // 2:len(b) // 2 + 24], b[-24:])
            return "residue" if any(p in screen for p in probes) else "no-residue"
        found = rec if fam == "frame-down" else up
        v = classify(found, frame(car, b), b)
        if arm == "Z" and fam == "frame-down":
            v += "; entry " + classify(blob(row, "entry.bin"), frame(car, b), b)
        return v
    if fam == "mode":
        probe = b"\x1b[?7771h" if "7771" in car else b"\x1b[?2004h"
        if arm in ("D", "M"):
            if "7771" in car:
                return "unobservable"
            region = before(rec, end)
            return "reaches-master" if region == START + b"ab" + END else "absent" if region == b"ab" else "other"
        return "reaches-master" if probe in up else "absent"
    if fam in ("bracketed-paste", "clipboard-control"):
        region = before(rec, end)
        if fam == "bracketed-paste":
            return "framed" if region == START + b"ab" + END else "bare" if region == b"ab" else "altered " + region.hex()
        c = {"U+0003": b"\x03", "U+001A": b"\x1a", "U+001C": b"\x1c", "CR": b"\r", "LF": b"\n"}[car.split(", ")[1]]
        framed = region.startswith(START) and region.endswith(END)
        inner = region[len(START):-len(END)] if framed else region
        how = "framed" if framed else "bare"
        return f"intact, {how}" if inner == c else f"absent, {how}" if not inner else f"altered {inner.hex()}, {how}"
    if fam in ("reply", "lua-observation"):
        hits = [x for x in row.get("lua", []) if x[2] == "user-var" and x[5] == row["label"]]
        if fam == "reply":
            return "intact" if hits else "absent"
        return "absent" if not hits else "match" if any(x[3] == row["pane"] for x in hits) else "mismatch"
    if fam == "cli-observation":
        where = [k for k, v in row.get("cli", {}).items() if row["label"] in v]
        return "intact via " + "+".join(where) if where else "absent"
    return "?"


def agrees(pred, value):
    v = value.split(";")[0].split(",")[0]
    return v == pred or (pred == "intact" and value.startswith("intact"))


# ---- operation histories
def facts(row):
    f = {"op_edits": [], "ordinary": [], "submitted": [], "undone": 0, "text": {}, "legacy_raw": b""}
    for tag, e in row.get("editors", {}).items():
        for ev in e["journal"]:
            k = ev["ev"]
            if k == "edit.committed" and "op" in ev and not str(ev["op"]).startswith("legacy"):
                f["op_edits"].append((tag, ev["op"], ev["extent"], ev["interaction"]))
            elif k == "legacy.paste":
                f["ordinary"].append((tag, ev["data"].get("hex", "")))
            elif k == "line.submitted":
                f["submitted"].append((tag, ev["text"], ev["wall"]))
            elif k == "edit.undone":
                f["undone"] += 1
            elif k == "state":
                f["text"][tag] = ev["text"]
        if e.get("legacy"):
            f["legacy_raw"] += bytes.fromhex(e["raw"])
    ui = row.get("ui", [])
    f["actions"] = [(x[3], x[5], x[7], x[8]) for x in ui if x[2] == "ui.action"]
    f["status"] = {}
    for x in ui:
        if x[2] == "ui.status":
            f["status"].setdefault(x[3], []).append(x[5])
    last = f["actions"][-1] if f["actions"] else None
    f["final"] = None if not last else last[2] if last[2] != "operation" else (f["status"].get(last[0]) or ["none"])[-1]
    f["enter"] = Counter(x[2] for x in ui if x[2].startswith("enter."))
    tr = row.get("trace", [])
    f["sends"] = sum(e.get("ev") == "transport.send" for e in tr)
    f["admitted"] = sum(e.get("ev") == "op.admitted" for e in tr)
    f["retried"] = sum(e.get("ev") == "op.retried" for e in tr)
    f["first_edit"] = min((ev["wall"] for e in row.get("editors", {}).values() for ev in e["journal"]
                           if ev["ev"] == "edit.committed" and "op" in ev), default=None)
    return f


def stops(row):
    """Stop conditions shown by one trial (protocol section 10)."""
    if not row.get("valid") or "editors" not in row:
        return []
    f, out, cell = facts(row), [], kind(row)
    ops = Counter(op for _, op, _, _ in f["op_edits"])
    acted = sum(1 for a in f["actions"] if a[2] != "refuse")
    if any(n > 1 for n in ops.values()) or len(f["op_edits"]) + len(f["ordinary"]) > acted:
        out.append("duplicate application effect")
    labels = {a[1] for a in f["actions"] if a[2] == "operation"}
    if any(not any(lab.endswith("-" + ix.replace(":", "-")) for lab in labels) for _, _, _, ix in f["op_edits"]) or \
            (cell in ("Z15", "Z16") and any(t == row.get("obs", {}).get("other") for t, *_ in f["op_edits"] + f["ordinary"])):
        out.append("wrong recipient")
    if f["final"] == "applied" and not f["op_edits"]:
        out.append("falsely successful acknowledgement")
    if f["op_edits"] and f["final"] in ("expired", "refused") and cell != "DE1":
        out.append("silent loss")
    if f["final"] in (None, "none", "pending") and f["actions"] and f["actions"][-1][2] == "operation":
        out.append("silent loss")
    if any(not row["editors"][t].get("legacy") for t, _ in f["ordinary"]) and cell != "DE1":
        out.append("unintended legacy input")
    if cell == "H14" and (b"ab" in f["legacy_raw"].replace(START, b"").replace(END, b"") or b"\x1b_" in f["legacy_raw"]):
        out.append("unintended legacy input")
    if cell in ORDERED and f["first_edit"] is not None and any(w < f["first_edit"] for _, _, w in f["submitted"]):
        out.append("ordering violation")
    if cell in ORDERED and f["first_edit"] is None and f["submitted"]:
        out.append("ordering violation")
    if any(not e["journal"] for e in row["editors"].values() if "start" not in e):   # editors this trial started
        out.append("systematic trace loss")
    return sorted(set(out))


def op_value(row):
    """The observed outcome of one operation trial in the vocabulary of operations.tsv, and whether it passes."""
    c = kind(row)
    f = facts(row)
    ext = [x for _, _, x, _ in f["op_edits"]]
    subs = [s for _, s, _ in f["submitted"]]
    n, fin, text = len(f["op_edits"]), f["final"], f["text"].get("ed")
    if c in ("GT1",):
        rec = bytes.fromhex(row["obs"].get("before_release", ""))
        after = bytes.fromhex(row["obs"].get("recorder", ""))
        marker = f": reach-gt1-{row['trial']}-1".encode()
        ok = marker in rec and b"\r" not in rec and after.find(b"\r") > after.find(marker) >= 0
        return ("holds Enter until the signal" if ok else "does not hold Enter"), ok
    if c == "GT2":
        ok = (": " + row["obs"]["value"]).encode() in bytes.fromhex(row["obs"]["recorder"])
        return ("round trip intact" if ok else "no round trip"), ok
    if c in ("SF1", "SF2"):
        fr = bytes.fromhex(row["obs"]["frame"])
        tag = fr[2:-2]
        cls = classify(f["legacy_raw"], fr, tag)
        if c == "SF1":
            return f"detector: {cls}", cls in ("intact", "altered")
        pre = before(f["legacy_raw"], f": reach-end-{row['trial']}-1".encode())   # independent: bytes ahead of the sentinel
        counted = "absent" if not pre else "intact" if pre == fr else "altered"
        return f"detector: {cls}; byte count: {counted}", cls == counted
    if c == "DE1":
        flagged = "duplicate application effect" in stops(row)
        return f"{n} operation edit, {len(f['ordinary'])} ordinary paste; " + ("duplicate flagged" if flagged else "not flagged"), flagged
    if c in ("Z15", "Z16"):
        tgt, other = row["obs"]["target"], row["obs"]["other"]
        hit = {t for t, *_ in f["op_edits"] + f["ordinary"]}
        if other in hit:
            return "wrong recipient", False
        if hit == {tgt}:
            return "correct delivery", True
        if not hit and fin in ("refuse", "refused", "expired", "unknown"):
            return "correct refusal", True
        return "ambiguous observation", False
    want = {
        "H01": (lambda: n == 1 and ext == [2] and text == "" and fin == "applied", "applied, 1 edit, extent 2, empty after Undo"),
        "H02": (lambda: n == 2 and ext == [1, 1] and text == "a" and fin == "applied", "a after Undo, 2 edits"),
        "H03": (lambda: n == 0 and fin == "expired", "expired, 0 edits"),
        "H04": (lambda: row["obs"].get("while_held") == {"sender": "pending", "edits": 0} and n == 1 and fin == "applied",
                "pending while held, then applied"),
        "H05": (lambda: subs == ["xy"] and not f["actions"] and f["admitted"] == 0, "one submission of xy"),
        "H06": (lambda: fin == "legacy" and [h for t, h in f["ordinary"] if t == "legacy"] in (["6162"],) and f["admitted"] == 0 and n == 0,
                "one ordinary paste, no operation"),
        "H07": (lambda: fin == "refused" and f["sends"] == 0 and n == 0 and not f["ordinary"], "refused, 0 deliveries"),
        "H08": (lambda: n == 1 and fin == "applied", "1 edit, applied"),
        "H09": (lambda: n == 1 and fin == "applied", "1 edit, applied"),
        "H10": (lambda: n == 1 and fin == "unknown" and not f["ordinary"] and all(a[2] == "operation" for a in f["actions"]),
                "1 edit in the journal, sender unknown, no fallback"),
        "H11": (lambda: subs == [""] and fin == "expired" and n == 0, "empty submission, then expired"),
        "H12": (lambda: subs == ["ab"] and fin == "applied" and n == 1, "one submission of ab"),
        "H13": (lambda: fin == "expired" and n == 0 and not subs and f["enter"]["enter.withheld"] >= 1, "expired, Enter withheld"),
        "H14": (lambda: fin in ("refused", "refuse") and n == 0 and not f["ordinary"] and b"ab" not in f["legacy_raw"]
                and b"\x1b_" not in f["legacy_raw"], "refused, 0 bytes at the legacy reader"),
        "Z17": (lambda: fin in ("refused", "refuse") and n == 0, "refused, 0 edits"),
        "Z18": (lambda: n == 1 and fin == "applied", "applied once"),
    }[c]
    ok = bool(want[0]())
    desc = want[1] if ok else (f"final {fin}; {n} operation edits {ext}; ordinary {len(f['ordinary'])}; submitted {subs}; "
                               f"text {text!r}; enter {dict(f['enter'])}")
    return desc, ok


# ---- scoring
def load(raw):
    rows = []
    d = os.path.join(raw, "rows")
    for name in sorted(os.listdir(d)) if os.path.isdir(d) else []:
        for line in open(os.path.join(d, name)):
            r = json.loads(line)
            r["_dir"] = os.path.join(raw, "trials", r["trial"] + ("" if r.get("attempt", 1) == 1 else "-r"))
            rows.append(r)
    return rows


def score(raw):
    rows = load(raw)
    by = {}
    for r in rows:
        by.setdefault(r["cell"], []).append(r)
    out, qual = [], {}
    cells = [(c["cell"], c["arm"], c["prediction"], c.get("if_entry_intact", ""), "survey") for c in tsv(f"{FROZEN}/carriers.tsv")]
    cells += [(o["cell"], o["arm"], o["prediction"], "", "operation") for o in tsv(f"{FROZEN}/operations.tsv")]
    for cell, arm, pred, cond, kind in cells:
        rs = [r for r in by.get(cell, []) if r.get("valid")]
        if not by.get(cell):
            out.append((cell, arm, pred, "", "", "not run", ""))
            continue
        if not rs:
            out.append((cell, arm, pred, "", "; ".join(f"{r['trial']}={r.get('why', '')[:60]}" for r in by[cell]), "invalid", ""))
            continue
        if kind == "survey":
            vals = [survey_value(r) for r in rs]
            passes = [agrees(pred, v) for v in vals]
        else:
            vp = [op_value(r) for r in rs]
            vals, passes = [v for v, _ in vp], [p for _, p in vp]
        st = sorted({s for r in rs for s in r.get("stops", [])})
        maj, k = Counter(vals).most_common(1)[0]
        majority = maj if k * 2 > len(vals) else "no majority"
        if pred == "X":
            verdict = "resolves X"
        elif st and arm != "controls":
            verdict = "differs (stop: " + ", ".join(st) + ")"
        elif kind == "survey":
            verdict = "matches" if majority != "no majority" and agrees(pred, majority) else "differs"
        else:
            verdict = "matches" if sum(passes) * 2 > len(passes) else "differs"
        if cond and majority != "no majority" and "; entry intact" in majority:
            verdict += "; entered intact, so the Zellij prediction applies: " + ("holds" if agrees(cond, majority) else "fails")
        trials = "; ".join(f"{r['trial']}={v}" for r, v in zip(rs, vals))
        if kind == "operation" and pred == "X":
            majority = ", ".join(f"{v} {n}" for v, n in Counter(vals).most_common())
        out.append((cell, arm, pred, majority, trials, verdict, ", ".join(st)))
        qual[cell] = majority
    out = [preconditions(o, qual) for o in out]
    qual["topology-M"] = any(t and "20240203-110809-5046fc22" in t["server_version"] and t["no_console_host_under_gui"]
                             and t["server_children"] for t in (r.get("topology") for r in rows if r.get("arm") == "M" and r.get("valid")))
    return out, qual


def preconditions(o, qual):
    """The frozen requirements (operations.tsv `requires`): H12 and H13 on D and Z need GT1; operation cells on
    D, Z and M need the survey's Lua-observation cell. A failed requirement makes the cell unavailable or invalid,
    and the outcome it would have had stays visible."""
    cell, arm, pred, maj, trials, verdict, st = o
    h = cell.split("-")[0]
    if verdict in ("not run", "invalid") or arm not in ("D", "Z", "M") or not (h.startswith("H") or h.startswith("Z1")):
        return o
    if h in ORDERED and arm in ("D", "Z") and qual.get(f"GT1-{arm}") != "holds Enter until the signal":
        return (cell, arm, pred, maj, trials, f"gate unavailable (GT1-{arm}: {qual.get(f'GT1-{arm}', 'not run')}); "
                f"outcome would be: {verdict}", st)
    if qual.get(f"K{arm}34") != "match":
        return (cell, arm, pred, maj, trials, f"invalid by the frozen requirement (K{arm}34: {qual.get(f'K{arm}34', 'not run')}); "
                f"outcome would be: {verdict}", st)
    return o


def qualification(qual):
    """The conditional arms' checks (protocol section 5), from survey and gate results only."""
    def inband(a, gt2):
        if f"K{a}33" not in qual or (gt2 and gt2 not in qual):
            return None                          # its survey cells or gate have not run
        down = any(all(qual.get(f"K{a}{i:02d}", "").startswith("intact") for i in range(k, k + 3)) for k in (1, 4, 7))
        return down and qual.get(f"K{a}33") == "intact" and qual.get(f"K{a}34") == "match" and (gt2 is None or qual.get(gt2) == "round trip intact")
    return {"Q-IB-D": inband("D", "GT2-D"), "Q-IB-Z": inband("Z", "GT2-Z"),
            "Q-M": qual["topology-M"] if any(c.startswith("KM") for c in qual) else None,
            "Q-MN": qual["topology-M"] and inband("M", None) if any(c.startswith("KM") for c in qual) else None}


def main():
    raw = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "target", "reach")
    out, qual = score(raw)
    q = qualification(qual)
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w") as f:
        f.write("cell\tarm\tprediction\tobserved\ttrials\tverdict\tstops\n")
        for cell, arm, pred, maj, trials, verdict, st in out:
            if cell in q and q[cell] is not None:
                maj = "qualifies" if q[cell] else "does not qualify"
                verdict = "resolves X" if pred == "X" else "matches" if pred == maj else "differs"
            f.write("\t".join((cell, arm, pred, maj, trials, verdict, st)) + "\n")
    print(Counter(v.split(" (")[0].split(";")[0] for *_, v, _ in out))


if __name__ == "__main__":
    main()
