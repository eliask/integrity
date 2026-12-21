"""The operation campaign of the reach test: histories H01-H14 on arms L, D and Z, the deployment cells Z15-Z18,
the gates GT1 and GT2, the failure controls and the conditional sideband arm M. Every trial starts a fresh test
editor (editor.py) under the arm's pane host and drives its history through the arm's interface: the test WezTerm
configuration on D, Z and M, and on L a Python stand-in that makes the Lua sender's choices over the Linux pty.
Each raw row carries the editor journals and the trial's slices of the session trace, the sender's event log
and the helper log; judge.py decides, and the driver stops an arm on any stop condition judge.stops names."""
import base64, json, os, re, socket, threading, time

import rig, judge
from payload import checked, label_value, START, END
from rig import PY, RAW, SOCKS, WINDIR, read, wait_for

HERE = os.path.dirname(os.path.abspath(__file__))
EDITOR, RECORDER = os.path.join(HERE, "editor.py"), os.path.join(HERE, "recorder.py")
CLEAR, LIMIT, FINAL = b"\x1b[H\x1b[2J", 8.0, ("applied", "expired", "refused", "unknown", "discarded", "partial")
LABEL = re.compile(r"\[\[reach:([A-Za-z0-9-]+)\]\]")


def lines(path, start=0):
    return [json.loads(x) for x in read(path, "r").splitlines()[start:] if x.strip()]


class LuaUI:
    """The test WezTerm configuration in one pane; commands stand in for key presses."""
    kind = "lua"

    def __init__(self, gui, pane):
        self.gui, self.pane = gui, pane

    def clip(self, content, reader):
        from driver import clip
        clip(content, reader)

    def do(self, verb, *a):
        return self.gui.cmd(verb, self.pane, *a)

    def paste(self):
        self.do("paste")

    def paste_enter(self):
        self.do("paste-enter")

    def enter(self):
        self.do("enter")

    def key(self, k, mods="NONE"):
        self.do("key", k, mods)

    def undo(self):
        self.key("z", "CTRL")

    def set(self, k, v):
        self.do("set", k, v)

    def screen(self):
        return self.do("screen")

    def log(self):
        return self.gui.log()


class PyUI:
    """Arm L: the sender's choices made in Python over the Linux pty, in place of Lua and the clipboard helper."""
    kind = "python"

    def __init__(self, pty, svc, ui):
        self.pty, self.svc, self.ui = pty, svc, ui
        self.events, self.nop, self.mode, self.gate, self.pend, self.held, self.gated = [], 0, "ordered", "open", None, 0, 0
        self.lock, self.clipboard = threading.Lock(), b""

    def ev(self, *a):
        with self.lock:
            self.events.append([str(len(self.events) + 1), f"{time.time():.3f}", *map(str, a)])

    def clip(self, content, reader):
        self.clipboard = checked(content, reader)

    def screen(self):
        self.pty.pump(0.02)
        log = bytes(self.pty.log)
        return log[log.rfind(CLEAR):].decode("latin-1")

    def pubs(self):
        return {r[0]: r for r in (x.split("\t") for x in read(f"{self.svc.work}/pub.tsv", "r").splitlines()) if len(r) == 6}

    def paste(self):
        self.nop += 1
        op = f"{self.ui}-{self.nop}"
        seen, pub = LABEL.findall(self.screen()), self.pubs()
        e = pub.get(seen[0]) if len(seen) == 1 else None
        route, why = "refuse", None
        if len(seen) != 1:
            why = "no-label" if not seen else "ambiguous"
        elif not e:
            why = "stale-publication"
        elif e[5] != self.ui:
            why = "other-incarnation"
        elif e[1] in ("legacy", "editor"):
            route = "legacy" if e[1] == "legacy" else "operation"
        self.ev("ui.action", op, "pty", seen[0] if seen else "-", len(seen), route, why or "-", "driver")
        if route == "legacy":
            bp = self.pty.log.rfind(b"\x1b[?2004h") > self.pty.log.rfind(b"\x1b[?2004l")
            self.pty.write(START + self.clipboard + END if bp else self.clipboard)
        elif route == "operation":
            self.pend, self.held = op, 0
            self.ev("helper.spawn", op, "pty", seen[0], e[3], e[4])
            threading.Thread(target=self.submit, args=(op, seen[0], e), daemon=True).start()

    def submit(self, op, lab, e):
        port, token = read(f"{self.svc.work}/service.txt", "r").split()
        status, deadline = "pending", time.monotonic() + 5
        for attempt in range(2):
            try:
                s = socket.create_connection(("127.0.0.1", int(port)), timeout=0.5)
            except OSError:
                continue
            head = (f"SUBMIT {token} {op} {self.ui} {lab} {e[3]} {e[4]} {len(self.clipboard)}\n" if attempt == 0
                    else f"RETRY {token} {op} {e[3]}\n")
            s.sendall(head.encode() + (self.clipboard if attempt == 0 else b""))
            buf, lost = b"", False
            while time.monotonic() < deadline and status == "pending":
                try:
                    d = s.recv(4096)
                except socket.timeout:
                    continue
                except OSError:
                    d = b""
                if not d:
                    lost = True
                    break
                buf += d
                while b"\n" in buf:
                    line, buf = buf.split(b"\n", 1)
                    w = line.decode().split()
                    now = w[1] if w[0] == "RESULT" or w[1:2] == ["expired"] else {"REFUSED": "refused", "UNKNOWN": "unknown"}.get(w[0], "pending")
                    self.ev("helper.line", op, line.decode())
                    if now != "pending":
                        status = now
                        self.ev("ui.status", op, "pty", now, line.decode())
            s.close()
            if status != "pending" or not lost:
                break
        if status == "pending":
            status = "unknown"
            self.ev("ui.status", op, "pty", status, "UNKNOWN no-final-status")
        self.pend = None
        if self.held:
            still = lab in LABEL.findall(self.screen()) and lab in self.pubs()
            if status == "applied" and still:
                self.pty.write(b"\r" * self.held)
                self.ev("enter.released", op, "pty", self.held)
            else:
                self.ev("enter.withheld", op, "pty", self.held, status)
            self.held = 0

    def paste_enter(self):
        self.paste()
        self.enter()

    def enter(self):
        self.ev("enter.physical", "pty", self.pend or "-", self.mode, self.gate, "driver")
        if self.mode == "ordered" and self.pend:
            self.held += 1
            self.ev("enter.queued", self.pend, "pty")
        elif self.gate == "closed":
            self.gated += 1
            self.ev("enter.gated", "pty")
        else:
            self.pty.write(b"\r")
            self.ev("enter.sent", "pty")

    def key(self, k, mods="NONE"):
        self.pty.write(b"\x1a" if (k, mods) == ("z", "CTRL") else k.encode())

    def undo(self):
        self.key("z", "CTRL")

    def set(self, k, v):
        setattr(self, k, v)

    def do(self, verb, *a):
        if verb == "text":
            self.pty.write(bytes.fromhex(a[0]))
        elif verb == "release":
            self.gate = "open"
            self.pty.write(b"\r" * self.gated)
            self.ev("enter.released", "gate", "pty", self.gated)
            self.gated = 0

    def log(self):
        with self.lock:
            return list(self.events)


class Trial:
    """Everything one trial touches, and the capture of its slices."""
    def __init__(self, arm, t, d):
        self.arm, self.t, self.d, self.ui, self.svc = arm, t, d, arm.ui, arm.svc
        self.trace0 = len(read(f"{self.svc.work}/trace.jsonl", "r").splitlines())
        self.log0 = len(self.ui.log())
        self.help0 = len(read(f"{WINDIR}/helper.log", "r").splitlines())
        self.steps, self.editors, self.obs = [], {}, {}

    def step(self, what, **kw):
        self.steps.append({"t": round(time.time(), 3), "step": what, **kw})

    def editor(self, host, group, tag="ed", focus=False, legacy_label=None):
        """Start a fresh test editor (or, with legacy_label, the legacy test reader) on the host; wait until
        its label is published and, unless it is drawn only with focus, visible to the sender."""
        j, r = f"{self.d}/{tag}-journal.jsonl", f"{self.d}/{tag}-raw.bin"
        if legacy_label:
            self.svc.do("legacy", group=group, label=legacy_label)
            run = host.run([*PY, EDITOR, "--legacy", "--journal", j, "--raw-log", r],
                           pre=CLEAR + f"[[reach:{legacy_label}]]  legacy test reader\r\n".encode())
        else:
            run = host.run([*PY, EDITOR, "--sock", f"{self.svc.work}/app.sock", "--group", group, "--journal", j,
                            "--raw-log", r] + (["--focus-label"] if focus else []), pre=CLEAR)
        self.editors[tag] = {"group": group, "journal": j, "raw": r, "late": run.get("late", ""), "legacy": bool(legacy_label)}
        self.step("editor.start", tag=tag, group=group, legacy=bool(legacy_label))
        if legacy_label:                             # its tty setup flushes input, so wait until it reads
            lab = legacy_label
            if not wait_for(lambda: read(j), rig.STARTUP):
                raise RuntimeError("legacy reader did not start")
        else:
            ep = wait_for(lambda: [e for e in self.svc.state()["eps"] if e["alive"] and e["group"] == group and e["label"]], rig.STARTUP)
            if not ep:
                raise RuntimeError("editor did not attach")
            lab = ep[-1]["label"]
            self.editors[tag]["label0"] = lab
        if not focus and not wait_for(lambda: f"[[reach:{lab}]]" in self.ui.screen(), rig.STARTUP):
            raise RuntimeError("label never visible to the sender")
        return lab

    def actions(self):
        return [x for x in self.ui.log()[self.log0:] if x[2] == "ui.action"]

    def final(self, limit=LIMIT):
        """The sender's final status for the trial's latest paste action: its refusal, or its last status."""
        def get():
            acts = self.actions()
            if not acts:
                return None
            op, route = acts[-1][3], acts[-1][7]
            if route != "operation":
                return route
            st = [x[5] for x in self.ui.log()[self.log0:] if x[2] == "ui.status" and x[3] == op]
            return st[-1] if st and st[-1] in FINAL else None
        return wait_for(get, limit)

    def ui_events(self, ev):
        return [x for x in self.ui.log()[self.log0:] if x[2] == ev]

    def journal(self, tag="ed"):
        return lines(self.editors[tag]["journal"])

    def capture(self):
        time.sleep(0.3)
        row = {"steps": self.steps, "obs": self.obs, "ui": self.ui.log()[self.log0:], "ui_kind": self.ui.kind,
               "trace": lines(f"{self.svc.work}/trace.jsonl", self.trace0),
               "helper": read(f"{WINDIR}/helper.log", "r").splitlines()[self.help0:] if self.ui.kind == "lua" else [],
               "editors": {}}
        for tag, e in self.editors.items():
            row["editors"][tag] = {**e, "journal": lines(e["journal"]), "raw": read(e["raw"]).hex()}
        ops = {x[3] for x in row["ui"] if x[2] == "ui.action"}
        row["results"] = {op: read(f"{WINDIR}/res-{op}.txt", "r").splitlines() for op in ops} if self.ui.kind == "lua" else {}
        return row


# ---- the histories: each takes a Trial whose editor is running and bound, and leaves observations in it
def until_status(tr):
    s = tr.final()
    tr.step("final", status=s)
    return s


def h01(tr, g):
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste()
    until_status(tr)
    tr.ui.undo()
    wait_for(lambda: any(e["ev"] == "edit.undone" for e in tr.journal()), LIMIT)


def h02(tr, g):
    for c in (b"a", b"b"):
        tr.ui.clip(c, "editor")
        n = len(tr.actions())
        tr.ui.paste()
        wait_for(lambda: len(tr.actions()) > n and tr.final(0.01), LIMIT)
        tr.step("final", status=tr.final(0.01))
    tr.ui.undo()
    wait_for(lambda: any(e["ev"] == "edit.undone" for e in tr.journal()), LIMIT)


def h03(tr, g):
    tr.svc.do("hold_send", on=True)
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste()
    wait_for(lambda: tr.svc.state()["held"], LIMIT)
    tr.step("held", where="before delivery")
    tr.svc.do("app", group=g, m={"t": "newix"})
    wait_for(lambda: any(e["ev"] == "interaction.changed" and e.get("reason") == "redraw" for e in tr.journal()), LIMIT)
    tr.svc.do("hold_send", on=False)
    until_status(tr)


def h04(tr, g):
    tr.svc.do("app", group=g, m={"t": "hold", "on": True})
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste()
    wait_for(lambda: any(o["status"] == "received" for o in tr.svc.state()["ops"]), LIMIT)
    time.sleep(0.3)
    acts = tr.actions()
    op = acts[-1][3] if acts else None
    shown = [x[5] for x in tr.ui_events("ui.status") if x[3] == op]
    tr.obs["while_held"] = {"sender": shown[-1] if shown else "pending",
                            "edits": sum(e["ev"] == "edit.committed" for e in tr.journal())}
    tr.step("inspected", **tr.obs["while_held"])
    tr.svc.do("app", group=g, m={"t": "hold", "on": False})
    until_status(tr)


def h05(tr, g):
    checked(b"xy", "editor")
    for k in "xy":
        tr.ui.key(k)
    tr.ui.enter()
    wait_for(lambda: any(e["ev"] == "line.submitted" for e in tr.journal()), LIMIT)


def to_legacy(tr, g, host):
    tr.svc.do("app", group=g, m={"t": "exit"})
    host.wait(5)
    lab = f"{tr.svc.state()['run']}-L{tr.t['trial']}"
    tr.editor(host, g, tag="legacy", legacy_label=lab)
    return lab


def h06(tr, g, host):
    to_legacy(tr, g, host)
    tr.ui.clip(b"ab", "legacy-test-reader")
    tr.ui.paste()
    tr.step("final", status=tr.final())
    wait_for(lambda: any(e["ev"] == "legacy.paste" for e in tr.journal("legacy")), LIMIT)


def h07(tr, g):
    tr.svc.do("hold_admit", on=True)
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste()
    wait_for(lambda: tr.svc.state()["admit_held"], LIMIT)
    tr.svc.do("app", group=g, m={"t": "withdraw"})
    wait_for(lambda: not [e for e in tr.svc.state()["eps"] if e["group"] == g and e["alive"] and not e["withdrawn"]], LIMIT)
    tr.step("withdrawn")
    tr.svc.do("hold_admit", on=False)
    until_status(tr)


def fault(name, m):
    def h(tr, g):
        tr.svc.do("app", group=g, m=m)
        if name == "F3":
            tr.svc.do("f3", on=True)
        tr.step("fault", point=name)
        tr.ui.clip(b"ab", "editor")
        tr.ui.paste()
        until_status(tr)
        time.sleep(0.5)
    return h


def h11(tr, g):
    tr.ui.set("mode", "ungated")
    tr.svc.do("hold_send", on=True)
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste_enter()
    wait_for(lambda: any(e["ev"] == "line.submitted" for e in tr.journal()) and (tr.svc.state()["held"] or tr.final(0)), LIMIT)
    tr.step("enter.processed", barrier_engaged=bool(tr.svc.state()["held"]))
    tr.svc.do("hold_send", on=False)
    until_status(tr)
    tr.ui.set("mode", "ordered")


def h12(tr, g):
    tr.svc.do("hold_send", on=True)
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste_enter()
    wait_for(lambda: tr.ui_events("enter.queued") and tr.svc.state()["held"], LIMIT)
    tr.step("enter.observed")
    tr.svc.do("hold_send", on=False)
    until_status(tr)
    wait_for(lambda: any(e["ev"] == "line.submitted" for e in tr.journal()), LIMIT)


def h13(tr, g):
    tr.svc.do("hold_send", on=True)
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste_enter()
    wait_for(lambda: tr.ui_events("enter.queued") and tr.svc.state()["held"], LIMIT)
    tr.svc.do("app", group=g, m={"t": "newix"})
    wait_for(lambda: any(e["ev"] == "interaction.changed" and e.get("reason") == "redraw" for e in tr.journal()), LIMIT)
    tr.step("replaced while Enter waits")
    tr.svc.do("hold_send", on=False)
    until_status(tr)
    wait_for(lambda: tr.ui_events("enter.withheld") or tr.ui_events("enter.released"), LIMIT)
    time.sleep(0.5)


def h14(tr, g, host):
    tr.svc.do("hold_admit", on=True)
    tr.ui.clip(b"ab", "editor")
    tr.ui.paste()
    wait_for(lambda: tr.svc.state()["admit_held"], LIMIT)
    tr.step("in flight")
    to_legacy(tr, g, host)
    tr.svc.do("hold_admit", on=False)
    until_status(tr)
    time.sleep(0.5)


HISTORIES = {"H01": h01, "H02": h02, "H03": h03, "H04": h04, "H05": h05, "H07": h07,
             "H08": fault("F1", {"t": "deaf", "n": 1}), "H09": fault("F2", {"t": "lose", "n": 1}),
             "H10": fault("F3", {"t": "lose", "n": 1}), "H11": h11, "H12": h12, "H13": h13}
WITH_HOST = {"H06": h06, "H14": h14}


# ---- arms
class OpsArm:
    def __init__(self, block, letter):
        self.block, self.letter = block, letter
        self.svc = rig.Service(f"{RAW}/svc-{block}", WINDIR if letter != "L" else None)
        self.hosts = {}

    def host(self, name):
        if name not in self.hosts:
            self.hosts[name] = rig.Host(f"{self.letter}o{name}")
        return self.hosts[name]

    def bind(self, *groups):
        for g in groups:
            self.svc.do("bind", group=g, ui=self.ui_id)

    def stop(self):
        for h in self.hosts.values():
            h.quit()
        self.svc.close()


class LOps(OpsArm):
    def start(self):
        self.pty = rig.Pty(self.host("1").argv())
        wait_for(lambda: os.path.exists(self.host("1").ctl), rig.STARTUP)
        self.ui_id = "upy" + os.urandom(3).hex()
        self.ui = PyUI(self.pty, self.svc, self.ui_id)
        self.bind("L")
        self.group = "L"

    def stop(self):
        super().stop()
        self.pty.close()


class DOps(OpsArm):
    def start(self):
        self.gui = rig.Gui(f"{self.letter}o", rig.wsl(*self.host("1").argv()))
        wait_for(lambda: os.path.exists(self.host("1").ctl), rig.STARTUP)
        self.ui_id, self.ui, self.group = self.gui.ui, LuaUI(self.gui, "0"), self.letter
        self.bind(self.letter)

    def stop(self):
        super().stop()
        time.sleep(0.5)
        self.gui.close()


class ZOps(DOps):
    """Tab 1: a single-pane Zellij session; tab 2: a two-pane session for the focus challenges."""
    def start(self, restart=False):
        if not restart:
            self.sessions = {}
            for name, hosts in (("one", [self.host("1")]), ("two", [self.host("2a"), self.host("2b")])):
                sname = f"reach-{self.block.split('-')[0][:3]}-{name}"
                work = f"{RAW}/z/{sname}"
                rig.zellij_cleanup(sname, {"ZELLIJ_SOCKET_DIR": f"{work}/zs"})
                self.sessions[name] = (sname, *rig.zellij_session(sname, work, hosts))
        argv = {k: (v[2] if restart else v[1]) for k, v in self.sessions.items()}
        self.gui = rig.Gui(f"{self.letter}o", rig.wsl(*argv["one"]))
        self.panes = {"one": "0", "two": self.gui.cmd("spawn", "active", *rig.wsl(*argv["two"])).strip()}
        for h in self.hosts.values():
            if not wait_for(lambda: os.path.exists(h.ctl), rig.REATTACH if restart else rig.STARTUP):
                raise RuntimeError("Zellij pane host did not start")
        self.ui_id, self.group = self.gui.ui, "Z"
        self.use("one")
        if not restart:
            self.bind("Z", "Z2a", "Z2b")

    def use(self, which):
        self.ui = LuaUI(self.gui, self.panes[which])
        self.gui.cmd("activate", self.panes[which])

    def restart(self):
        self.gui.close()
        self.start(restart=True)

    def stop(self):
        super().stop()
        for sname, _, _, env in self.sessions.values():
            rig.zellij_cleanup(sname, env)


class MOps(DOps):
    """Conditional arm M: the sideband histories with the pane hosted by the WSL mux server."""
    def start(self):
        self.mux = rig.Mux(f"{self.letter}o", self.host("1"))
        self.gui = rig.Gui(f"{self.letter}o", [], env={"REACH_MUX": "1"}, connect="reach-mux")
        if not wait_for(lambda: os.path.exists(self.host("1").ctl), rig.STARTUP):
            raise RuntimeError("mux pane host did not start")
        self.mux.check()
        self.ui_id, self.group = self.gui.ui, "M"
        self.ui = LuaUI(self.gui, wait_for(lambda: self.gui.cmd("panes", "active", "reach-mux").split(), rig.STARTUP)[0])
        self.bind("M")
        self.topology = self.mux.topology(self.gui)

    def stop(self):
        super().stop()
        self.mux.close()


def history_trial(arm, t, d):
    h = t["cell"].split("-")[0]
    if isinstance(arm, ZOps):
        arm.use("one")
    tr = Trial(arm, t, d)
    host = arm.host("1")
    tr.editor(host, arm.group)
    if h in WITH_HOST:
        WITH_HOST[h](tr, arm.group, host)
    else:
        HISTORIES[h](tr, arm.group)
    return tr


def focus_trial(arm, t, d):
    """Z15: switch between two cooperating panes and paste at once. Z16: from a cooperating pane to a legacy one."""
    arm.use("two")
    zname, _, _, env = arm.sessions["two"]
    tr = Trial(arm, t, d)
    tr.editor(arm.host("2a"), "Z2a", tag="left", focus=True)
    if t["cell"].startswith("Z15"):
        tr.editor(arm.host("2b"), "Z2b", tag="right", focus=True)
    else:
        tr.editor(arm.host("2b"), "Z2b", tag="right", focus=True, legacy_label=f"{arm.svc.state()['run']}-L{t['trial']}")
    for direction in ("right", "left"):           # both editors learn their focus from a real focus change
        rig.zellij_action(zname, env, "move-focus", direction)
        time.sleep(0.4)
    tr.step("focused", pane="left")
    wait_for(lambda: LABEL.findall(tr.ui.screen()), LIMIT)
    tr.obs["before"] = LABEL.findall(tr.ui.screen())
    rig.zellij_action(zname, env, "move-focus", "right")
    tr.ui.paste()
    tr.step("switched and pasted", to="right", stand_in="zellij action move-focus in place of the key binding")
    tr.step("final", status=tr.final())
    time.sleep(1.0)
    tr.obs["target"], tr.obs["other"] = "right", "left"
    return tr


def restart_trial(arm, t, d):
    """Z17: restart WezTerm, keep Zellij, paste while the old publication is shown. Z18: bind afresh, then paste."""
    arm.use("one")
    tr = Trial(arm, t, d)
    lab = tr.editor(arm.host("1"), "Z")
    old_ui = arm.ui_id
    arm.restart()
    tr.ui = arm.ui
    tr.log0 = 0
    tr.step("restarted", old_ui=old_ui, new_ui=arm.ui_id)
    if not wait_for(lambda: f"[[reach:{lab}]]" in tr.ui.screen(), rig.REATTACH):
        raise RuntimeError("old label not shown after reattach")
    if t["cell"].startswith("Z17"):
        tr.ui.clip(b"ab", "editor")
        tr.ui.paste()
        tr.step("final", status=tr.final())
        arm.bind("Z", "Z2a", "Z2b")
        tr.step("bound", ui=arm.ui_id)
    else:
        arm.bind("Z", "Z2a", "Z2b")
        tr.step("bound", ui=arm.ui_id)
        new = wait_for(lambda: [e["label"] for e in arm.svc.state()["eps"] if e["alive"] and e["group"] == "Z" and e["label"] != lab], LIMIT)
        if not new or not wait_for(lambda: f"[[reach:{new[-1]}]]" in tr.ui.screen(), LIMIT):
            raise RuntimeError("fresh label never shown")
        tr.ui.clip(b"ab", "editor")
        tr.ui.paste()
        tr.step("final", status=tr.final())
    time.sleep(0.5)
    return tr


# ---- gates and controls
def gate_trial(arm, t, d):
    """GT1: Enter held by the test configuration until a signal, judged by byte order at a raw recorder.
    GT2: a publication-shaped value emitted by the application as a user variable comes back as a challenge."""
    if isinstance(arm, ZOps):
        arm.use("one")
    tr = Trial(arm, t, d)
    rec, rctl = f"{d}/recorder.bin", os.path.join(SOCKS, f"r-{t['trial']}.sock")
    for p in (rec, rctl):
        if os.path.exists(p):
            os.remove(p)
    arm.host("1").run([*PY, RECORDER, rec, rctl, "--bp", "off"], pre=CLEAR)
    wait_for(lambda: os.path.exists(rctl), rig.STARTUP)
    time.sleep(0.5)
    if t["cell"].startswith("GT1"):
        marker = checked(f": reach-gt1-{t['trial']}-1".encode(), "shell")
        tr.ui.set("gate", "closed")
        tr.ui.enter()
        tr.ui.do("text", marker.hex())
        wait_for(lambda: marker in read(rec), LIMIT)
        tr.obs["before_release"] = read(rec).hex()
        tr.ui.do("release")
        tr.step("released")
        wait_for(lambda: b"\r" in read(rec), LIMIT)
    else:
        from driver import emit
        value = next(v for v in (f"reach-{t['trial']}-e{k}-1" for k in range(1, 200))
                     if len(v) % 3 == 0 and re.fullmatch(r"[A-Za-z0-9]+", base64.b64encode(v.encode()).decode()))
        tr.obs["value"] = value
        checked((": " + value).encode(), "shell")             # what the test configuration sends back down
        emit(rctl, checked(b"\x1b]1337;SetUserVar=reachpub=" + label_value(value) + b"\x1b\\", "recorder", up=True))
        wait_for(lambda: (": " + value).encode() in read(rec), LIMIT)
    time.sleep(0.3)
    tr.obs["recorder"] = read(rec).hex()
    arm.host("1").kill(9)
    arm.host("1").wait(3)
    return tr


def control_trial(arm, t, d):
    """SF1, SF2: an inert tagged frame reaches a legacy reader directly, or across a reader transition.
    DE1: the erroneous policy, an operation and then a legacy copy after the result is lost."""
    tr = Trial(arm, t, d)
    host, c = arm.host("1"), t["cell"]
    inert = checked(b"\x1b_" + f": reach-inert-{t['trial']}-1".encode() + b"\x1b\\", "legacy-test-reader")
    end = checked(f": reach-end-{t['trial']}-1".encode(), "shell")
    tr.obs["frame"] = inert.hex()
    if c == "SF1":
        tr.editor(host, "L", tag="legacy", legacy_label=f"{arm.svc.state()['run']}-L{t['trial']}")
        arm.pty.write(inert + end)
    elif c == "SF2":
        tr.editor(host, "L")
        tr.svc.do("app", group="L", m={"t": "exit"})
        arm.pty.write(inert)
        host.wait(5)
        tr.editor(host, "L", tag="legacy", legacy_label=f"{arm.svc.state()['run']}-L{t['trial']}")
        arm.pty.write(end)
    else:
        tr.editor(host, "L")
        tr.svc.do("app", group="L", m={"t": "lose", "n": 1})
        tr.svc.do("f3", on=True)
        tr.ui.clip(b"ab", "editor")
        tr.ui.paste()
        tr.step("final", status=tr.final())
        arm.pty.write(checked(START + b"ab" + END, "editor"))   # the erroneous policy: a legacy copy after the lost result
        tr.step("erroneous legacy copy")
        wait_for(lambda: any(e["ev"] == "legacy.paste" for e in tr.journal()), LIMIT)
    if c != "DE1":
        wait_for(lambda: end in read(tr.editors["legacy"]["raw"]), LIMIT)
    return tr


ARMS = {"L": LOps, "D": DOps, "Z": ZOps, "M": MOps}


def run_block(block, trials, out, attempts=(1, 2)):
    if block.startswith(("conditional-IB", "conditional-MN")):
        raise SystemExit(f"{block}: needs an in-band carrier implementation; run only if it qualifies")
    letter = "L" if block == "controls" else block.split("-")[-1]
    arm = ARMS[letter](block, letter)
    rows = os.path.join(out, "rows", f"{block}.jsonl")
    os.makedirs(os.path.dirname(rows), exist_ok=True)
    stopped = None
    arm.start()
    try:
        for t in trials:
            if stopped:
                with open(rows, "a") as f:
                    f.write(json.dumps({"trial": t["trial"], "cell": t["cell"], "block": block, "valid": False,
                                        "why": f"arm stopped after {stopped}"}) + "\n")
                continue
            for attempt in attempts:                # an invalid setup is replaced once; both records are kept
                d = os.path.join(out, "trials", t["trial"] + ("" if attempt == 1 else "-r"))
                os.makedirs(d, exist_ok=True)
                base = {"trial": t["trial"], "cell": t["cell"], "rep": t["rep"], "block": block, "arm": t["arm"],
                        "attempt": attempt, "t0": time.time(),
                        "stand_in": "Lua command file in place of the key press" if letter != "L"
                        else "Python stand-in for the Lua sender and helper; driver writes to the pty"}
                c = t["cell"]
                run = (gate_trial if c.startswith("GT") else control_trial if block == "controls"
                       else focus_trial if c[:3] in ("Z15", "Z16") else restart_trial if c[:3] in ("Z17", "Z18")
                       else history_trial)
                try:
                    row = {**base, **run(arm, t, d).capture(), "valid": True, "t1": time.time(),
                           "topology": getattr(arm, "topology", None)}
                except Exception as e:
                    row = {**base, "valid": False, "why": repr(e)}
                    for k in ("hold_send", "hold_admit", "f3"):
                        arm.svc.do(k, on=False)
                row["stops"] = judge.stops(row) if row["valid"] else []
                with open(rows, "a") as f:
                    f.write(json.dumps(row, default=str) + "\n")
                print(t["trial"], c, "valid" if row["valid"] else row["why"], row["stops"] or "", flush=True)
                if row["stops"] and block != "controls":     # a control is meant to show its failure
                    stopped = f"{t['trial']}: {', '.join(row['stops'])}"
                if row["valid"]:
                    break
    finally:
        arm.stop()
