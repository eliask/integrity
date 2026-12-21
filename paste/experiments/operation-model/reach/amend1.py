"""Amendment 1 to the reach test (paste/evidence/kernel-tty/prereg-reach/amendment-1): the amended test
configuration reach-a1.lua, stock Zellij 0.46.0 by absolute path, and the amendment's automated blocks.
    amend1.py BLOCK [BLOCK ...]          run blocks of amendment-1/trials.tsv into target/reach-a1
    amend1.py --dev OUT BLOCK CELL...    the same for named cells into OUT, at most two trials each (harness checks)
    amend1.py judge                      score into paste/evidence/kernel-tty/reach/observed-amendment-1.tsv
The frozen harness is imported unchanged (rig, driver, ops, judge, payload). Three things are replaced for the
amendment only: the raw directory, the Zellij binary (the frozen rig looks `zellij` up on PATH, which finds the
owner's fork) and the configuration deployed as reach.lua."""
import csv, hashlib, json, os, re, shutil, signal, subprocess, sys, tempfile, time
from collections import Counter
from types import SimpleNamespace

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import rig

ROOT = rig.ROOT
AMEND = os.path.join(ROOT, "paste/evidence/kernel-tty/prereg-reach/amendment-1")
REACH = os.path.join(ROOT, "paste/evidence/kernel-tty/reach")
OUT_TSV = os.path.join(REACH, "observed-amendment-1.tsv")
ZELLIJ = os.path.join(ROOT, "target/zellij-0.46.0/bin/zellij")
ZELLIJ_SHA256 = "cda8a75c6bedfaacc4861c1fe0aa616ab8285ddd1cdec5e567854591ed89edf6"
DEV = sys.argv[1] == "--dev" if len(sys.argv) > 1 else False
A1 = os.path.abspath(sys.argv[2]) if DEV else os.path.join(ROOT, "target", "reach-a1")
rig.RAW, rig.SOCKS = A1, os.path.join(A1, "s")       # before driver and ops import them
import driver, ops, judge                             # noqa: E402
from payload import body, frame, checked, START, END  # noqa: E402
from rig import PY, WINDIR, read, wait_for            # noqa: E402

LIMIT, CLEAR = ops.LIMIT, ops.CLEAR


def tsv(path):
    with open(path, newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


TRIALS = tsv(os.path.join(AMEND, "trials.tsv"))
CELLS = {c["cell"]: c for c in tsv(os.path.join(AMEND, "cells.tsv"))}


# ---- stock Zellij by absolute path, and the amended configuration
def stock():
    with open(ZELLIJ, "rb") as f:
        if hashlib.sha256(f.read()).hexdigest() != ZELLIJ_SHA256:
            raise SystemExit(f"{ZELLIJ} is not the frozen stock build")
    return ZELLIJ


_session, _deploy = rig.zellij_session, rig.deploy


def zellij_session(name, work, panes, focus_label=False):
    new, attach, env = _session(name, work, panes, focus_label)
    found = shutil.which("zellij") or os.path.expanduser("~/.cargo/bin/zellij")
    if new.count(found) != 1:
        raise RuntimeError("cannot place the stock Zellij in the frozen command line")
    return [stock() if a == found else a for a in new], [stock() if a == found else a for a in attach], env


def zellij_cleanup(name, env):
    e = {**os.environ, **env}
    subprocess.run([stock(), "kill-session", name], capture_output=True, env=e)
    subprocess.run([stock(), "delete-session", "--force", name], capture_output=True, env=e)


def zellij_action(name, env, *action):
    return subprocess.run([stock(), "--session", name, "action", *action], capture_output=True, env={**os.environ, **env})


def deploy():
    _deploy()
    shutil.copy(os.path.join(HERE, "reach-a1.lua"), os.path.join(WINDIR, "reach.lua"))


rig.zellij_session, rig.zellij_cleanup, rig.zellij_action, rig.deploy = zellij_session, zellij_cleanup, zellij_action, deploy


# ---- the key check (KB-D, KE-D)
def keys_trial(arm, t, d):
    if t["cell"] == "KB-D":
        r = rig.win([f"{rig.WEZDIR}/wezterm.exe", "--config-file", rig.winpath(f"{WINDIR}/reach.lua"), "show-keys"], timeout=60)
        text = r.stdout.decode(errors="replace")
        with open(f"{d}/show-keys.txt", "w") as f:
            f.write(text)
        return {"show_keys": text} if "Default key table" in text else {"valid": False, "why": "show-keys printed no key table"}
    rec, rctl = f"{d}/recorder.bin", os.path.join(rig.SOCKS, f"r-{t['trial']}.sock")
    for p in (rec, rctl):
        if os.path.exists(p):
            os.remove(p)
    arm.host.run([*PY, os.path.join(HERE, "recorder.py"), rec, rctl], pre=CLEAR)
    if not wait_for(lambda: os.path.exists(rctl), rig.STARTUP):
        return {"valid": False, "why": "recorder did not start"}
    time.sleep(0.5)
    events = []
    for e in tsv(os.path.join(AMEND, "probe.tsv")):
        checked(bytes.fromhex(e["predicted_hex"]), "recorder")
        n = len(read(rec))
        arm.gui.cmd("key", arm.pane, e["key"], e["mods"])
        wait_for(lambda: len(read(rec)) > n, 1.0)
        time.sleep(0.15)                          # the rest of this key's bytes
        events.append({"key": e["key"], "mods": e["mods"], "bytes": read(rec)[n:].hex(), "predicted": e["predicted_hex"]})
    arm.host.kill(9)
    arm.host.wait(3)
    return {"events": events}


SHOWN = re.compile(r"^((?:SHIFT|CTRL|ALT|SUPER)(?:\s*\|\s*(?:SHIFT|CTRL|ALT|SUPER))*)?\s*(.+?)$")


def show_keys_table(text):
    """The default key table of `wezterm show-keys`: {(key, frozenset(mods)): action}."""
    body = text.split("Default key table", 1)[1].split("Key Table:", 1)[0]
    out = {}
    for line in body.splitlines():
        if "->" not in line:
            continue
        left, action = (x.strip() for x in line.split("->", 1))
        m = SHOWN.match(left)
        mods = frozenset(x.strip() for x in (m.group(1) or "").split("|") if x.strip())
        out[(m.group(2), mods)] = action
    return out


def mods_set(s):
    return frozenset() if s == "NONE" else frozenset(s.split("|"))


def kb_value(row):
    table = show_keys_table(row["show_keys"])
    want = {(b["shown_key"], mods_set(b["shown_mods"])): f'EmitEvent("reach-gate {b["release_key"]} {b["mods"]} {b["binding"]}")'
            for b in tsv(os.path.join(AMEND, "bindings.tsv"))}
    missing = [k for k, a in want.items() if table.get(k) != a]
    extra = [k for k in table if k not in want and k != ("V", frozenset({"CTRL"}))]
    paste = ("V", frozenset({"CTRL"})) in table
    ok = not missing and not extra and paste
    if ok:
        return f"exactly the {len(want)} gate bindings and the paste binding", True
    return (f"{len(missing)} gate bindings missing or wrong, {len(extra)} other bindings"
            + ("" if paste else ", no paste binding") + "; " + ", ".join(f"{'|'.join(sorted(m)) or 'NONE'} {k}" for k, m in (missing + extra)[:6])), False


def ke_value(row):
    want = {(e["key"], e["mods"]) for e in tsv(os.path.join(AMEND, "probe.tsv")) if e["cr_or_lf"] == "yes"}
    got = {(e["key"], e["mods"]) for e in row["events"] if set(bytes.fromhex(e["bytes"])) & {0x0D, 0x0A}}
    other = sum(e["bytes"] != e["predicted"] for e in row["events"])
    tail = f"; {other} of {len(row['events'])} events' bytes differ from the prediction" if other else "; every event's bytes as predicted"
    if got == want:
        return f"the {len(want)} predicted events produce CR or LF{tail}", True
    return (f"CR or LF from {len(got)} events: {len(got - want)} unpredicted, {len(want - got)} predicted missing; "
            + ", ".join(f"{k} {m}" for k, m in sorted(got ^ want)[:6]) + tail), False


# ---- stock Zellij arms
class RegressionD(ops.DOps):
    """H12-D and H13-D with the stand-in calling the handler of the Ctrl+Shift+Enter binding."""
    def start(self):
        super().start()
        self.ui = ModifiedEnter(self.gui, "0")


class ModifiedEnter(ops.LuaUI):
    def paste_enter(self):
        self.do("paste-enter", "Enter", "CTRL|SHIFT")


def control_trial_z(arm, t, d):
    """SF1, SF2, DE1 as frozen (ops.control_trial), with the frame and the legacy copy sent by Lua send_text through
    the pseudoconsole and stock Zellij instead of written to a Linux pty."""
    arm.use("one")
    tr = ops.Trial(arm, t, d)
    host, c = arm.host("1"), t["cell"]
    send = lambda data: tr.ui.do("text", data.hex())
    inert = checked(b"\x1b_" + f": reach-inert-{t['trial']}-1".encode() + b"\x1b\\", "legacy-test-reader")
    end = checked(f": reach-end-{t['trial']}-1".encode(), "shell")
    legacy = f"{arm.svc.state()['run']}-L{t['trial']}"
    tr.obs["frame"] = inert.hex()
    if c == "SF1":
        tr.editor(host, "Z", tag="legacy", legacy_label=legacy)
        send(inert + end)
    elif c == "SF2":
        tr.editor(host, "Z")
        tr.svc.do("app", group="Z", m={"t": "exit"})
        send(inert)
        host.wait(5)
        tr.editor(host, "Z", tag="legacy", legacy_label=legacy)
        send(end)
    else:
        tr.editor(host, "Z")
        tr.svc.do("app", group="Z", m={"t": "lose", "n": 1})
        tr.svc.do("f3", on=True)
        tr.ui.clip(b"ab", "editor")
        tr.ui.paste()
        tr.step("final", status=tr.final())
        send(checked(START + b"ab" + END, "editor"))   # the erroneous policy: a legacy copy after the lost result
        tr.step("erroneous legacy copy")
        wait_for(lambda: any(e["ev"] == "legacy.paste" for e in tr.journal()), LIMIT)
    if c != "DE1":
        wait_for(lambda: end in read(tr.editors["legacy"]["raw"]), LIMIT)
    return tr


def ops_trial(arm, t, d):
    c = t["cell"]
    run = (ops.gate_trial if c.startswith("GT") else ops.focus_trial if c[:3] in ("Z15", "Z16")
           else ops.restart_trial if c[:3] in ("Z17", "Z18") else ops.history_trial)
    return run(arm, t, d)


# ---- the ESC P reproduction (DCS-P, DCS-0): the bug draft's method on stock Zellij, a raw recorder in the pane
def dcs_trial(arm, t, d):
    name, work = f"reach-dcs-{t['trial'].lower()}", os.path.join(A1, "dcs", t["trial"])
    rec, rctl = f"{d}/recorder.bin", os.path.join(rig.SOCKS, f"r-{t['trial']}.sock")
    env = {"ZELLIJ_SOCKET_DIR": f"{work}/zs", "XDG_CACHE_HOME": f"{work}/xc", "XDG_DATA_HOME": f"{work}/xd",
           "XDG_CONFIG_HOME": f"{work}/xg", "XDG_STATE_HOME": f"{work}/xt"}
    for p in (*env.values(), work):
        os.makedirs(p, exist_ok=True)
    for p in (rec, rctl):
        if os.path.exists(p):
            os.remove(p)
    with open(f"{work}/recorder-sh", "w") as f:       # the pane's program: the raw recorder, never a shell
        f.write("#!/bin/sh\nexec /usr/bin/env -u XDG_DATA_HOME -u XDG_CACHE_HOME -u XDG_CONFIG_HOME -u XDG_STATE_HOME "
                + " ".join(json.dumps(x) for x in (*PY, os.path.join(HERE, "recorder.py"), rec, rctl)) + "\n")
    os.chmod(f"{work}/recorder-sh", 0o755)
    with open(f"{work}/config.kdl", "w") as f:
        f.write(f'default_shell "{work}/recorder-sh"\nshow_startup_tips false\nshow_release_notes false\n'
                'session_serialization false\n')
    text = body(64, "down-dcs-64")
    data = checked(frame("dcs", text) if t["cell"] == "DCS-P" else text, "recorder")
    pid, fd = rig.spawn_pty(["/usr/bin/env", *(f"{k}={v}" for k, v in env.items()), stock(), "--config", f"{work}/config.kdl",
                             "--config-dir", work, "-s", name])

    def drain(sec, until=None):
        end, out = time.monotonic() + sec, b""
        while time.monotonic() < end and not (until and until()):
            try:
                out += os.read(fd, 1 << 16)
            except BlockingIOError:
                time.sleep(0.02)
            except OSError:
                break
        return out

    try:
        before = drain(rig.STARTUP, lambda: os.path.exists(rctl))
        before += drain(3.0)
        started = os.path.exists(rctl)
        if started:
            os.write(fd, data)
        after = drain(2.0)
        exited = os.waitpid(pid, os.WNOHANG)[0] != 0
    finally:
        zellij_cleanup(name, env)
        try:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
        except OSError:
            pass
        os.close(fd)
    for n, b in (("before.bin", before), ("after.bin", after)):
        with open(f"{d}/{n}", "wb") as f:
            f.write(b)
    if not started:
        return {"valid": False, "why": "the pane's recorder did not start"}
    return {"sent": data.hex(), "plugin": b"multiple-select" in after, "recorder": read(rec).hex(), "client_exited": exited}


def dcs_value(row):
    got = bytes.fromhex(row["recorder"])
    intro = b"\x1bP" in got
    text = body(64, "down-dcs-64")
    v = (("plugin shown" if row["plugin"] else "no plugin") + ("; ESC P at the program" if intro else "; no ESC P at the program")
         + ("; text intact" if text in got else "; text not intact") + ("; client exited" if row["client_exited"] else ""))
    ok = (row["plugin"] and not intro) if row["cell"] == "DCS-P" else (not row["plugin"] and text in got)
    return v, ok


# ---- blocks
BLOCKS = {
    "keys-D": (lambda: driver.D("Dk"), keys_trial, "Lua command file calling SendKey; wezterm show-keys"),
    "survey-Z": (lambda: driver.Z("Zs"), driver.survey_trial, "Lua command file in place of a key press; stock Zellij"),
    "gate-D": (lambda: ops.DOps("gate-D", "D"), ops_trial, "Lua command file in place of the key press"),
    "gate-Z": (lambda: ops.ZOps("gate-Z", "Z"), ops_trial, "Lua command file in place of the key press; stock Zellij"),
    "regression-D": (lambda: RegressionD("regression-D", "D"), ops_trial,
                     "Lua command file calling the handler of the Ctrl+Shift+Enter binding"),
    "operations-Z": (lambda: ops.ZOps("operations-Z", "Z"), ops_trial, "Lua command file in place of the key press; stock Zellij"),
    "controls-Z": (lambda: ops.ZOps("controls-Z", "Z"), control_trial_z, "Lua send_text through stock Zellij"),
    "dcs-Z": (lambda: None, dcs_trial, "stock Zellij on a pty, as an outer terminal; raw recorder in the pane"),
}


def run_block(block, out, only=None):
    trials = [t for t in TRIALS if t["block"] == block and (not only or t["cell"] in only)]
    if only:                                    # harness checks: at most two trials per cell
        trials = [t for i, t in enumerate(trials) if [x["cell"] for x in trials[:i]].count(t["cell"]) < 2]
    make, fn, stand_in = BLOCKS[block]
    rows = os.path.join(out, "rows", f"{block}.jsonl")
    os.makedirs(os.path.dirname(rows), exist_ok=True)
    arm, stopped = make(), None
    if arm:
        arm.start()
    try:
        for t in trials:
            judged = t["cell"] if t["judged_as"] == "-" else t["judged_as"]
            base = {"trial": t["trial"], "cell": judged, "a1_cell": t["cell"], "rep": t["rep"], "block": block, "arm": t["arm"],
                    "reruns": t["reruns"], "stand_in": stand_in}
            if stopped:
                with open(rows, "a") as f:
                    f.write(json.dumps({**base, "valid": False, "why": f"arm stopped after {stopped}"}) + "\n")
                continue
            for attempt in (1, 2):                # an invalid setup is replaced once; both records are kept
                d = os.path.join(out, "trials", t["trial"] + ("" if attempt == 1 else "-r"))
                os.makedirs(d, exist_ok=True)
                tt = {**t, "cell": judged}
                row = {**base, "attempt": attempt, "t0": time.time()}
                try:
                    res = fn(arm, tt, d)
                    res = {**res.capture(), "valid": True} if hasattr(res, "capture") else {"valid": True, **res}
                    row.update(res, t1=time.time(), topology=getattr(arm, "topology", None))
                    row["cell"], row["a1_cell"] = judged, t["cell"]
                except Exception as e:
                    row.update(valid=False, why=repr(e))
                    if hasattr(arm, "svc"):
                        for k in ("hold_send", "hold_admit", "f3"):
                            arm.svc.do(k, on=False)
                row["stops"] = judge.stops(row) if row["valid"] and "editors" in row else []
                with open(rows, "a") as f:
                    f.write(json.dumps(row, default=str) + "\n")
                print(t["trial"], t["cell"], "valid" if row["valid"] else row["why"], row["stops"] or "", flush=True)
                if row["stops"] and block != "controls-Z":    # a control is meant to show its failure
                    stopped = f"{t['trial']}: {', '.join(row['stops'])}"
                if row["valid"]:
                    break
    finally:
        if arm:
            arm.stop()


# ---- scoring
OWN = {"KB-D": lambda r: kb_value(r), "KE-D": lambda r: ke_value(r), "DCS-P": dcs_value, "DCS-0": dcs_value}


def rows_in(d):
    out = []
    for name in sorted(os.listdir(os.path.join(d, "rows"))) if os.path.isdir(os.path.join(d, "rows")) else []:
        out += [json.loads(x) for x in open(os.path.join(d, "rows", name))]
    return out


def frozen_scores(a1_rows):
    """The frozen judge on the frozen campaign's rows, with every rerun cell's rows replaced by the amendment's."""
    replaced = {r["cell"] for r in a1_rows}
    frozen_raw = os.path.join(ROOT, "target", "reach")
    with tempfile.TemporaryDirectory() as tmp:
        os.makedirs(os.path.join(tmp, "rows"))
        os.makedirs(os.path.join(tmp, "trials"))
        for name in os.listdir(os.path.join(frozen_raw, "rows")):
            if name == "human.jsonl":                 # the owner block is not part of the amendment's cells
                continue
            keep = [x for x in open(os.path.join(frozen_raw, "rows", name)) if json.loads(x)["cell"] not in replaced]
            with open(os.path.join(tmp, "rows", name), "w") as f:
                f.writelines(keep)
        with open(os.path.join(tmp, "rows", "amendment-1.jsonl"), "w") as f:
            f.writelines(json.dumps(r) + "\n" for r in a1_rows)
        for raw in (frozen_raw, A1):
            for t in os.listdir(os.path.join(raw, "trials")):
                if not os.path.exists(os.path.join(tmp, "trials", t)):
                    os.symlink(os.path.join(raw, "trials", t), os.path.join(tmp, "trials", t))
        judge.OUT = os.path.join(tmp, "observed.tsv")
        argv, sys.argv = sys.argv, ["judge.py", tmp]
        try:
            judge.main()
        finally:
            sys.argv = argv
        return {r["cell"]: r for r in tsv(judge.OUT)}


def own_score(cell, rows):
    rs = [r for r in rows if r["a1_cell"] == cell and r.get("valid")]
    if not rows:
        return "", "", "not run"
    if not rs:
        return "", "; ".join(f"{r['trial']}={r.get('why', '')[:60]}" for r in rows), "invalid"
    vp = [OWN[cell](r) for r in rs]
    maj, k = Counter(v for v, _ in vp).most_common(1)[0]
    return (maj if k * 2 > len(vp) else "no majority", "; ".join(f"{r['trial']}={v}" for r, (v, _) in zip(rs, vp)),
            "matches" if sum(p for _, p in vp) * 2 > len(vp) else "differs")


def human_value(row):
    """One owner try: the frozen judge's H12 criterion and stop conditions, plus the amendment's checks: every CR or
    LF byte at the editor was sent by the handler; in MH and MM the Enter was queued and sent after the edit."""
    cell, ui = row["a1_cell"].split("-")[0], row.get("ui", [])
    gated = [x for x in ui if x[2] == "enter.physical"]
    if not row.get("valid"):
        return "invalid: " + row.get("why", ""), None, []
    if cell == "MM" and not any({"CTRL", "SHIFT"} & set(x[8].split("|")) for x in gated):
        return "invalid: no Enter with Ctrl or Shift held reached the handler", None, []
    as_h12 = {**row, "cell": "H12"}
    desc, ok = judge.op_value(as_h12)
    stops = judge.stops(as_h12)
    raw = bytes.fromhex(row["editors"]["ed"]["raw"])
    sent = sum(x[2] == "enter.sent" for x in ui) + sum(int(x[5]) for x in ui if x[2] == "enter.released" and x[3] != "gate")
    crlf = raw.count(b"\r") + raw.count(b"\n")
    if crlf > sent:
        stops = sorted(set(stops) | {"key around the handler"})
    waited = any(x[2] == "enter.queued" for x in ui) and any(x[2] == "enter.released" for x in ui)
    paste = next((float(x[1]) for x in ui if x[2] == "ui.action"), None)
    order = "; ".join(f"Enter {x[8]} {1000 * (float(x[1]) - paste):+.0f} ms after the paste key" for x in gated if paste)
    passed = ok and not stops and (cell == "MP" or waited)
    v = (desc if ok else "fails H12: " + desc) + ("; queued and sent after the edit" if waited else "; sent at once") + \
        (f"; {', '.join(stops)}" if stops else "") + (f"; {order}" if order else "")
    return v, passed, stops


def human_scores(rows):
    out = []
    for c in (c for c in CELLS.values() if c["block"] == "human-a1"):
        rs = [r for r in rows if r.get("a1_cell") == c["cell"]]
        if not rs:
            out.append([c["cell"], c["arm"], c["prediction"], "", "", "not run", "", "", ""])
            continue
        vs = [(r, *human_value(r)) for r in rs]
        valid = [(v, p, st) for _, v, p, st in vs if p is not None]
        stops = sorted({s for _, _, st in valid for s in st})
        trials = "; ".join(f"{r['trial']}={v}" for r, v, _, _ in vs)
        if not valid:
            verdict = "invalid"
        elif {"key around the handler", "ordering violation"} & set(stops):
            verdict = "differs (" + ", ".join(stops) + ")"
        else:
            verdict = "matches" if sum(p for _, p, _ in valid) * 2 > len(valid) else "differs"
        out.append([c["cell"], c["arm"], c["prediction"], f"{sum(p for _, p, _ in valid)} of {len(valid)} valid tries pass",
                    trials, verdict, ", ".join(stops), "", ""])
    return out


def score():
    rows = [r for r in rows_in(A1) if r.get("block") != "human-a1"]
    a1_frozen = [r for r in rows if r["cell"] not in OWN]
    judged, ran = frozen_scores(a1_frozen), {r["cell"] for r in a1_frozen}
    fork = {r["cell"]: r for r in tsv(os.path.join(REACH, "observed.tsv"))}
    out = []
    for c in CELLS.values():
        if c["block"] == "human-a1":
            continue
        if c["judged_as"] != "-":
            j = judged[c["judged_as"]] if c["judged_as"] in ran else {"verdict": "not run"}
            f = fork.get(c["judged_as"], {})
            out.append([c["cell"], c["arm"], c["prediction"], j.get("observed", ""), j.get("trials", ""), j["verdict"],
                        j.get("stops", ""), f.get("observed", ""), f.get("verdict", "")])
        else:
            maj, trials, verdict = own_score(c["cell"], [r for r in rows if r["a1_cell"] == c["cell"]])
            out.append([c["cell"], c["arm"], c["prediction"], maj, trials, verdict, "", "", ""])
    q = judged.get("Q-IB-Z", {})
    out.append(["Q-IB-Z", "IB-Z", q.get("prediction", ""), q.get("observed", ""), "", q.get("verdict", ""), "",
                fork.get("Q-IB-Z", {}).get("observed", ""), fork.get("Q-IB-Z", {}).get("verdict", "")])
    out += human_scores([r for r in rows_in(A1) if r.get("block") == "human-a1"])
    with open(OUT_TSV, "w") as f:
        f.write("cell\tarm\tprediction\tobserved\ttrials\tverdict\tstops\tfork_observed\tfork_verdict\n")
        for r in out:
            f.write("\t".join(str(x).replace("\t", " ").replace("\n", " ") for x in r) + "\n")
    print(Counter(r[5].split(" (")[0].split(";")[0] for r in out))


if __name__ == "__main__":
    if sys.argv[1] == "judge":
        score()
    elif DEV:
        deploy()
        run_block(sys.argv[3], A1, set(sys.argv[4:]))
    else:
        deploy()
        for b in sys.argv[1:]:
            run_block(b, A1)
