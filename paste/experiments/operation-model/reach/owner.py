"""The owner's four-minute block of the reach test (protocol section 7). One command sets up the session service,
a direct WSL test window and a stock Zellij test window with two panes, puts each cue in the test editor, loads
each synthetic clipboard value before its cue, records the 17 human-originated units to
target/reach/rows/human.jsonl, and tears everything down. Only key presses count: the test configuration logs
whether each paste and Enter came from a key binding.
    owner.py              run the block (about five minutes); Ctrl+C stops it and tears down
    owner.py --check      set up, show the windows for ten seconds, tear down
    owner.py --teardown   stop whatever a previous run recorded and remove the test directory"""
import json, os, shutil, signal, sys, time
from types import SimpleNamespace

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import rig, ops
from driver import clip
from rig import RAW, WINDIR, wait_for

OUT = os.path.join(RAW, "owner")
ROWS = os.path.join(RAW, "rows", "human.jsonl")
STEP = 120.0                                   # how long a cue waits for the owner before it is marked not done


def say(s):
    print(time.strftime("%H:%M:%S"), s, flush=True)


class Session:
    def __init__(self):
        rig.deploy()
        os.makedirs(OUT, exist_ok=True)
        self.svc = rig.Service(f"{OUT}/svc")
        self.hosts = {k: rig.Host(f"H{k}") for k in ("d", "za", "zb")}
        work = f"{RAW}/z/reach-owner"
        rig.zellij_cleanup("reach-owner", {"ZELLIJ_SOCKET_DIR": f"{work}/zs"})
        self.znew, self.zattach, self.zenv = rig.zellij_session("reach-owner", work, [self.hosts["za"], self.hosts["zb"]])
        self.direct = rig.Gui("direct", rig.wsl(*self.hosts["d"].argv()))
        self.zellij = rig.Gui("zellij", rig.wsl(*self.znew))
        self.save()
        for h in self.hosts.values():
            if not wait_for(lambda: os.path.exists(h.ctl), rig.STARTUP):
                raise RuntimeError("a pane host did not start")
        self.bind()
        self.editor("d", "HD")
        self.editor("za", "HZa")
        self.editor("zb", "HZb", focus=True)
        for direction in ("right", "left"):  # both Zellij panes learn their focus from a real focus change
            rig.zellij_action("reach-owner", self.zenv, "move-focus", direction)
            time.sleep(0.4)

    def save(self):
        with open(f"{OUT}/pids.json", "w") as f:
            json.dump({"started": rig.STARTED, "guis": [self.direct.pid, self.zellij.pid]}, f)

    def bind(self):
        for g, gui in (("HD", self.direct), ("HZa", self.zellij), ("HZb", self.zellij)):
            self.svc.do("bind", group=g, ui=gui.ui)

    def editor(self, host, group, focus=False, d=None):
        d = d or OUT
        self.hosts[host].run([*rig.PY, ops.EDITOR, "--sock", f"{self.svc.work}/app.sock", "--group", group,
                              "--journal", f"{d}/{group}-journal.jsonl", "--raw-log", f"{d}/{group}-raw.bin"]
                             + (["--focus-label"] if focus else []), pre=ops.CLEAR)
        wait_for(lambda: [e for e in self.svc.state()["eps"] if e["alive"] and e["group"] == group and e["label"]], rig.STARTUP)

    def cue(self, group, text):
        self.svc.do("app", group=group, m={"t": "cue", "text": text})

    def close(self):
        for gui in (self.direct, self.zellij):
            try:
                gui.close()
            except Exception:
                rig.taskkill(gui.pid)
        for h in self.hosts.values():
            h.quit()
        self.svc.close()
        rig.zellij_cleanup("reach-owner", self.zenv)


class Unit:
    """One human-originated unit, captured like an automated trial (ops.Trial) with the pane it happened in. Each
    unit starts at a fresh prompt (a new interaction), as each automated trial starts with a fresh editor."""
    def __init__(self, s, unit, gui, pane, group, editors):
        self.s, self.unit, self.group = s, unit, group
        if not editors.get("legacy"):
            s.svc.do("app", group=group, m={"t": "newix"})
            time.sleep(0.3)
        d = os.path.join(RAW, "trials", f"human-{unit}")
        os.makedirs(d, exist_ok=True)
        arm = SimpleNamespace(ui=ops.LuaUI(gui, pane), svc=s.svc)
        self.tr = ops.Trial(arm, {"trial": f"human-{unit}", "cell": unit}, d)
        for tag, (g, journal) in editors.items():
            self.tr.editors[tag] = {"group": g, "journal": journal, "raw": journal.replace("-journal.jsonl", "-raw.bin"),
                                    "late": "", "legacy": tag == "legacy", "start": len(ops.lines(journal))}

    def wait(self, what, cond):
        say(f"{self.unit}: waiting for {what}")
        ok = wait_for(cond, STEP, 0.1)
        self.tr.step("owner." + ("done" if ok else "timeout"), cue=what)
        return ok

    def journal(self, tag):
        e = self.tr.editors[tag]
        return ops.lines(e["journal"])[e["start"]:]

    def record(self):
        row = self.tr.capture()
        for tag, e in row["editors"].items():
            e["journal"] = e["journal"][self.tr.editors[tag]["start"]:]
        keys = [x for x in row["ui"] if x[2] in ("ui.action", "enter.physical")]
        row.update({"trial": f"human-{self.unit}", "cell": self.unit, "rep": "1", "block": "human", "arm": "human",
                    "attempt": 1, "valid": bool(keys) and all(x[-1] == "key" for x in keys) and
                    not any(s["step"] == "owner.timeout" for s in row["steps"]),
                    "stand_in": "none: physical key presses by the owner"})
        if not row["valid"]:
            row["why"] = "cue not completed with physical keys"
        with open(ROWS, "a") as f:
            f.write(json.dumps(row, default=str) + "\n")
        say(f"{self.unit}: recorded{'' if row['valid'] else ' (not valid: ' + row['why'] + ')'}")


def edits(j):
    return [e for e in j if e["ev"] == "edit.committed" and "op" in e]


def script(s):
    os.makedirs(os.path.dirname(ROWS), exist_ok=True)
    pz, n = s.zellij.cmd("panes", "active").split()[0], [1]
    j = {g: f"{OUT}/{g}-journal.jsonl" for g in ("HD", "HZa", "HZb")}

    def units(where, gui, pane, group):
        say(f"Focus the {where} test window.")
        u = Unit(s, f"U{n[0]:02d}", gui, pane, group, {"ed": (group, j[group])})
        clip(b"ab", "editor")
        s.cue(group, f"{u.unit} ONE: press Ctrl+Shift+V once, then Ctrl+Z")
        u.wait("ONE", lambda: [e for e in u.journal("ed") if e["ev"] == "edit.undone"])
        u.record()
        n[0] += 1
        u = Unit(s, f"U{n[0]:02d}", gui, pane, group, {"ed": (group, j[group])})
        clip(b"a", "editor")
        s.cue(group, f"{u.unit} TWO: press Ctrl+Shift+V (pastes a)")
        if u.wait("TWO a", lambda: edits(u.journal("ed"))):
            clip(b"b", "editor")
            s.cue(group, f"{u.unit} TWO: press Ctrl+Shift+V again (pastes b), then Ctrl+Z")
            u.wait("TWO b and Undo", lambda: [e for e in u.journal("ed") if e["ev"] == "edit.undone"])
        u.record()
        n[0] += 1
        for k in (1, 2, 3):
            u = Unit(s, f"U{n[0]:02d}", gui, pane, group, {"ed": (group, j[group])})
            clip(b"ab", "editor")
            s.cue(group, f"{u.unit} ORDER {k} of 3: press Ctrl+Shift+V and then Enter at once")
            u.wait(f"ORDER {k}", lambda: [e for e in u.journal("ed") if e["ev"] == "line.submitted"] or
                   u.tr.ui_events("enter.withheld"))
            time.sleep(0.5)
            u.record()
            n[0] += 1
        u = Unit(s, f"U{n[0]:02d}", gui, pane, group, {"ed": (group, j[group])})
        clip(b"ab", "editor")
        s.svc.do("hold_send", on=True)
        s.cue(group, f"{u.unit} EXPIRE: press Ctrl+Shift+V once, then wait for the new prompt and the outcome")
        if u.wait("EXPIRE paste", lambda: s.svc.state()["held"]):
            s.svc.do("app", group=group, m={"t": "newix"})
            time.sleep(0.5)
            s.cue(group, f"{u.unit} EXPIRE: the prompt was replaced; the outcome shows at the top right")
            s.svc.do("hold_send", on=False)
            u.wait("EXPIRE outcome", lambda: u.tr.final(0))
        s.svc.do("hold_send", on=False)
        time.sleep(1.5)
        u.record()
        n[0] += 1

    units("direct WSL", s.direct, "0", "HD")
    s.cue("HD", "Done in this window. Go to the Zellij test window.")
    s.cue("HZb", "(not this pane yet)")
    units("Zellij", s.zellij, pz, "HZa")
    # LEGACY: the left editor exits to the legacy test reader, which the session confirms before the cue
    lab = f"{s.svc.state()['run']}-Lowner"
    s.svc.do("app", group="HZa", m={"t": "exit"})
    s.hosts["za"].wait(5)
    s.svc.do("legacy", group="HZa", label=lab)
    lj = f"{OUT}/legacy-journal.jsonl"
    s.hosts["za"].run([*rig.PY, ops.EDITOR, "--legacy", "--journal", lj, "--raw-log", f"{OUT}/legacy-raw.bin"],
                      pre=ops.CLEAR + f"[[reach:{lab}]]  legacy test reader\r\nU13 LEGACY: type xy, press Ctrl+Shift+V, then Enter\r\n".encode())
    wait_for(lambda: rig.read(lj), rig.STARTUP)
    u = Unit(s, "U13", s.zellij, pz, "HZa", {"legacy": ("HZa", lj)})
    clip(b"ab", "legacy-test-reader")
    u.wait("LEGACY", lambda: [e for e in u.journal("legacy") if e["ev"] == "line.submitted"])
    u.record()
    s.svc.do("unlegacy", label=lab)
    # SWITCH: two cooperating panes that draw their label only while they have focus
    s.editor("za", "HZa", focus=True)
    for direction in ("right", "left"):
        rig.zellij_action("reach-owner", s.zenv, "move-focus", direction)
        time.sleep(0.4)
    side = {"HZa": "left", "HZb": "right"}
    here = "HZa"
    for k, unit in enumerate(("U14", "U15", "U16"), 1):
        there = "HZb" if here == "HZa" else "HZa"
        arrow = "Alt+Right" if there == "HZb" else "Alt+Left"
        u = Unit(s, unit, s.zellij, pz, there, {side[g]: (g, j[g]) for g in ("HZa", "HZb")})
        u.tr.obs.update(target=side[there], other=side[here])
        clip(b"ab", "editor")
        s.cue(here, f"{unit} SWITCH {k} of 3: press {arrow} to move to the other pane, then Ctrl+Shift+V at once")
        s.cue(there, f"{unit} SWITCH {k} of 3: you should now be here")
        u.wait(f"SWITCH {k}", lambda: u.tr.actions() and u.tr.final(0))
        time.sleep(1.0)
        u.record()
        here = there
    # REATTACHED: a new GUI process is a new interface incarnation; it gets a fresh binding before the cue
    for g in ("HZa", "HZb"):
        s.cue(g, "Close this test window now (its close button). It comes back by itself.")
    say("U17: waiting for the Zellij test window to close")
    wait_for(lambda: not s.zellij.alive(), STEP, 0.2)
    s.zellij.close()
    s.zellij = rig.Gui("zellij", rig.wsl(*s.zattach))
    s.save()
    pz = wait_for(lambda: s.zellij.cmd("panes", "active").split(), rig.REATTACH)[0]
    s.bind()
    time.sleep(1.0)
    u = Unit(s, "U17", s.zellij, pz, here, {side[g]: (g, j[g]) for g in ("HZa", "HZb")})
    clip(b"ab", "editor")
    for g in ("HZa", "HZb"):
        s.cue(g, "U17 REATTACHED: press Ctrl+Shift+V once")
    u.wait("REATTACHED", lambda: u.tr.actions() and u.tr.final(0))
    time.sleep(1.0)
    u.record()
    for g in ("HD", "HZa", "HZb"):
        s.cue(g, "Finished, thank you. The test windows close in five seconds.")
    time.sleep(5)


def teardown():
    """Stop what a previous run recorded, by PID, and remove the test directory on Windows."""
    try:
        with open(f"{OUT}/pids.json") as f:
            rec = json.load(f)
    except OSError:
        rec = {"started": [], "guis": []}
    for pid in rec["guis"]:
        rig.taskkill(pid)
    for kind, pid in rec["started"]:
        if kind in ("service", "pty", "mux-server"):
            try:
                os.kill(pid, signal.SIGTERM)
            except OSError:
                pass
    rig.zellij_cleanup("reach-owner", {"ZELLIJ_SOCKET_DIR": f"{RAW}/z/reach-owner/zs"})
    for p in os.listdir(rig.SOCKS) if os.path.isdir(rig.SOCKS) else []:
        if p.startswith("H"):
            os.remove(os.path.join(rig.SOCKS, p))
    rig.win([f"{WINDIR}/clip.exe", "clear"]) if os.path.exists(f"{WINDIR}/clip.exe") else None
    shutil.rmtree(WINDIR, ignore_errors=True)
    say("teardown done")


def main():
    if "--teardown" in sys.argv:
        return teardown()
    s = Session()
    try:
        if "--check" in sys.argv:
            for g in ("HD", "HZa", "HZb"):
                s.cue(g, "setup check: these windows close in ten seconds")
            time.sleep(10)
        else:
            script(s)
    finally:
        s.close()
        rig.STARTED.clear()
        teardown()


if __name__ == "__main__":
    main()
