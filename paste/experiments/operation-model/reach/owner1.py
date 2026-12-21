"""The owner's two-minute run for amendment 1 of the reach test (prereg-reach/amendment-1, "The owner run").
One command opens a direct WSL test window and a stock Zellij 0.46.0 test window with one pane, cues each try in
the test editor, holds the paste where the cell says so, records each try to target/reach-a1/rows/human-a1.jsonl,
keeps the test configuration's Lua log and WezTerm's key-event log, and tears everything down.
    owner1.py              run it (about two minutes); Ctrl+C stops it and tears down
    owner1.py --check      set up, show both windows for ten seconds without any paste, tear down
    owner1.py --teardown   stop whatever a previous run recorded and remove the test directory"""
import json, os, shutil, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import amend1           # the amendment's raw directory, stock Zellij and configuration, before the frozen modules
import rig, ops, owner
from driver import clip
from rig import RAW, read, wait_for

owner.ROWS = os.path.join(RAW, "rows", "human-a1.jsonl")
HOLD, HOLD_MAX = 2.0, 5.0       # the sender reports unknown after 8 s
LOG = {"WEZTERM_LOG": "info"}   # the level of WezTerm's log file, where debug_key_events writes
CUES = {"MH": ("HELD {k} of 3: press Ctrl+Shift+V, then Enter once. Enter waits about 2 s.", True),
        "MM": ("MODS {k} of 3: press Ctrl+Shift+V and, still holding Ctrl+Shift, press Enter once", True),
        "MP": ("PLAIN {k} of 3: press Ctrl+Shift+V, release both keys, then press Enter", False)}
say = owner.say


class Session(owner.Session):
    """The direct window (editor group HD) and a one-pane stock Zellij window (editor group HZ)."""
    def __init__(self):
        rig.deploy()
        os.makedirs(owner.OUT, exist_ok=True)
        self.svc = rig.Service(f"{owner.OUT}/svc")
        self.hosts = {k: rig.Host(f"H{k}") for k in ("d", "z")}
        work = f"{RAW}/z/reach-owner"
        rig.zellij_cleanup("reach-owner", {"ZELLIJ_SOCKET_DIR": f"{work}/zs"})
        self.znew, self.zattach, self.zenv = rig.zellij_session("reach-owner", work, [self.hosts["z"]])
        self.direct = rig.Gui("direct", rig.wsl(*self.hosts["d"].argv()), env=LOG)
        self.zellij = rig.Gui("zellij", rig.wsl(*self.znew), env=LOG)
        self.save()
        for h in self.hosts.values():
            if not wait_for(lambda: os.path.exists(h.ctl), rig.STARTUP):
                raise RuntimeError("a pane host did not start")
        self.bind()
        self.editor("d", "HD")
        self.editor("z", "HZ")

    def bind(self):
        for g, gui in (("HD", self.direct), ("HZ", self.zellij)):
            self.svc.do("bind", group=g, ui=gui.ui)

    def close(self):
        """Keep each window's Lua log and WezTerm log (with debug_key_events, every key event), then close."""
        logs = os.path.join(owner.OUT, "logs", time.strftime("%Y%m%d-%H%M%S"))
        os.makedirs(logs, exist_ok=True)
        for gui in (self.direct, self.zellij):
            for src in (f"{rig.WINDIR}/lua-{gui.name}.log", f"{rig.WEZRUN}/wezterm-gui.exe-log-{gui.pid}.txt"):
                if os.path.exists(src):
                    shutil.copy(src, os.path.join(logs, f"{gui.name}-{os.path.basename(src)}"))
        say(f"logs kept in {logs}")
        super().close()


class Try(owner.Unit):
    """One try, captured like an automated trial, with the editor's raw tty bytes of this try only."""
    def __init__(self, s, t, gui, pane, group):
        j = f"{owner.OUT}/{group}-journal.jsonl"
        super().__init__(s, t["trial"], gui, pane, group, {"ed": (group, j)})
        self.t, raw0 = t, len(read(self.tr.editors["ed"]["raw"]))
        capture = self.tr.capture

        def sliced():
            row = capture()
            row["editors"]["ed"]["raw"] = row["editors"]["ed"]["raw"][2 * raw0:]
            row["editors"]["ed"]["journal"] = row["editors"]["ed"]["journal"][self.tr.editors["ed"]["start"]:]
            return row
        self.tr.capture = sliced

    def record(self):
        row, t = self.tr.capture(), self.t
        keys = [x for x in row["ui"] if x[2] in ("ui.action", "enter.physical")]
        row.update(trial=t["trial"], cell=t["cell"], a1_cell=t["cell"], rep=t["rep"], block="human-a1", arm=t["arm"], attempt=1,
                   valid=bool(keys) and all(x[-1] == "key" for x in keys) and not any(s["step"] == "owner.timeout" for s in row["steps"]),
                   stand_in="none: physical key presses by the owner")
        if not row["valid"]:
            row["why"] = "cue not completed with physical keys"
        os.makedirs(os.path.dirname(owner.ROWS), exist_ok=True)
        with open(owner.ROWS, "a") as f:
            f.write(json.dumps(row, default=str) + "\n")
        say(f"{t['cell']} {t['rep']}: recorded{'' if row['valid'] else ' (not valid: ' + row['why'] + ')'}")


def script(s):
    trials = [t for t in amend1.TRIALS if t["block"] == "human-a1"]
    pz = s.zellij.cmd("panes", "active").split()[0]
    s.cue("HZ", "(not this window yet)")
    for arm, where, gui, pane, group in (("D", "direct WSL", s.direct, "0", "HD"), ("Z", "Zellij", s.zellij, pz, "HZ")):
        say(f"Focus the {where} test window.")
        for t in (t for t in trials if t["arm"] == arm):
            text, hold = CUES[t["cell"].split("-")[0]]
            u = Try(s, t, gui, pane, group)
            clip(b"ab", "editor")
            if hold:
                s.svc.do("hold_send", on=True)
            s.cue(group, text.format(k=t["rep"]))
            if hold:
                if u.wait("the paste", lambda: s.svc.state()["held"]):
                    t0 = time.monotonic()
                    wait_for(lambda: time.monotonic() - t0 >= HOLD and u.tr.ui_events("enter.queued"), HOLD_MAX, 0.05)
                    u.tr.step("hold released", after=round(time.monotonic() - t0, 2), enter_waited=bool(u.tr.ui_events("enter.queued")))
                s.svc.do("hold_send", on=False)
            u.wait("Enter", lambda: [e for e in u.journal("ed") if e["ev"] == "line.submitted"] or u.tr.ui_events("enter.withheld"))
            time.sleep(0.5)
            u.record()
        s.cue(group, "Done in this window." + (" Go to the Zellij test window." if arm == "D" else ""))
    for g in ("HD", "HZ"):
        s.cue(g, "Finished, thank you. The test windows close in five seconds.")
    time.sleep(5)


def main():
    if "--teardown" in sys.argv:
        return owner.teardown()
    s = Session()
    try:
        if "--check" in sys.argv:
            for g in ("HD", "HZ"):
                s.cue(g, "setup check: no paste needed; these windows close in ten seconds")
            time.sleep(10)
        else:
            script(s)
    finally:
        s.close()
        rig.STARTED.clear()
        owner.teardown()


if __name__ == "__main__":
    main()
