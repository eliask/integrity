"""Campaign driver for the reach test. Runs blocks of the frozen trials.tsv in their order and writes one raw row
per trial to target/reach/rows/BLOCK.jsonl, with the trial's captures under target/reach/trials/TRIAL/.
It records what happened; judge.py classifies it.
    driver.py BLOCK [BLOCK ...]        e.g. survey-L survey-C survey-D survey-Z survey-M
    driver.py --dev OUT BLOCK CELL...  the same procedure for named cells into OUT, for harness checks only
    driver.py --rerun BLOCK TRIAL...   attempt 3 of trials whose two attempts failed on a since-fixed harness fault
    driver.py --isolate                where arm C's frame loss happens (supplementary, target/reach/isolate)
Stand-ins, recorded in every row: a Lua command file polled from update-status in place of a key press (it
calls the function the key binding calls); the driver writing bytes in place of a terminal (arms L and C);
the Zellij command line in place of a pane-switch key."""
import base64, csv, json, os, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import rig, ops
from payload import body, frame, checked, label_value, START, END
from rig import PY, RAW, SOCKS, WINDIR, read, wait_for

FROZEN = os.path.join(rig.ROOT, "paste/evidence/kernel-tty/prereg-reach")
CLEAR = b"\x1b[H\x1b[2J"
LIMIT = 8.0


def tsv(name):
    with open(os.path.join(FROZEN, name), newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


CELLS = {r["cell"]: r for r in tsv("carriers.tsv")}
TRIALS = tsv("trials.tsv")


def emit(ctl, data):
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(10)
    s.connect(ctl)
    s.sendall(data.hex().encode() + b"\n")
    s.recv(16)
    s.close()


def unique_label(trial):
    """A label unique to the trial whose SetUserVar value is plain base64 letters and digits."""
    for x in ("", "a", "bc", "def"):
        lab = f"reach-{trial}{x}"
        if len(lab) % 3 == 0:
            try:
                label_value(lab)
                return lab
            except AssertionError:
                pass
    raise RuntimeError(trial)


class Arm:
    """One arm's pane host and its injection and observation points."""
    stand_in = ""
    screen_only = False

    def __init__(self, name):
        self.name, self.host = name, rig.Host(name)

    def mark(self):
        self.up0 = len(self.up_bytes())

    def up_since(self):
        return self.up_bytes()[self.up0:]

    def seen(self, marker):
        return marker in (self.screen().encode() if self.screen_only else self.up_since())

    def entry(self):
        return b""

    def paste(self, content, bp):
        self.down(START + content + END if bp else content)


class L(Arm):
    stand_in = "driver writes the bytes a terminal would send, to the pty master"

    def start(self):
        self.pty = rig.Pty(self.host.argv())

    def down(self, data):
        self.pty.write(data)

    def up_bytes(self):
        self.pty.pump(0.02)
        return bytes(self.pty.log)

    def stop(self):
        self.host.quit()
        self.pty.close()


class C(Arm):
    stand_in = "instrument writes the bytes WezTerm would send, to the pseudoconsole input pipe"

    def start(self):
        self.inst = rig.Instrument(f"{WINDIR}/c-{self.name}", rig.wsl(*self.host.argv()))

    def down(self, data):
        self.inst.write(data)

    def up_bytes(self):
        return read(self.inst.out)

    def stop(self):
        self.host.quit()
        time.sleep(0.5)
        self.inst.close()


class D(Arm):
    """Real WezTerm: Lua send_text for injection, the clipboard helper and PasteFrom for pastes."""
    stand_in = "Lua command file in place of a key press"
    screen_only = True

    def start(self):
        self.gui = rig.Gui(self.name, rig.wsl(*self.host.argv()))
        self.pane = "0"

    def down(self, data):
        self.gui.cmd("text", self.pane, data.hex())

    def paste(self, content, bp):
        clip(content, "recorder")
        self.gui.cmd("native", self.pane)

    def screen(self):
        return self.gui.cmd("screen", self.pane)

    def up_bytes(self):
        return self.screen().encode()

    def stop(self):
        self.host.quit()
        time.sleep(0.5)
        self.gui.close()


class Z(D):
    """Stock Zellij in the WezTerm pane. Tab 1: wsl.exe, the tap, Zellij's client; tab 2: the same without the tap."""
    def start(self):
        self.sessions, self.hosts = [], {"tap": self.host, "plain": rig.Host(self.name + "p")}
        self.tapdir = f"{RAW}/tap-{self.name}"
        os.makedirs(self.tapdir, exist_ok=True)
        for f in ("in.bin", "out.bin"):
            open(f"{self.tapdir}/{f}", "wb").close()
        new = self.session(f"reach-{self.name.lower()}-tap", self.hosts["tap"])
        self.gui = rig.Gui(self.name, rig.wsl(*PY, os.path.join(HERE, "tap.py"), self.tapdir, "--", *new))
        new2 = self.session(f"reach-{self.name.lower()}-plain", self.hosts["plain"])
        self.panes = {"tap": "0", "plain": self.gui.cmd("spawn", "active", *rig.wsl(*new2)).strip()}
        for h in self.hosts.values():
            if not wait_for(lambda: os.path.exists(h.ctl), rig.STARTUP):
                raise RuntimeError("Zellij pane host did not start")
        self.use("tap")

    def session(self, name, host):
        work = f"{RAW}/z/{name}"
        rig.zellij_cleanup(name, {"ZELLIJ_SOCKET_DIR": f"{work}/zs"})
        new, _, env = rig.zellij_session(name, work, [host])
        self.sessions.append((name, env))
        return new

    def use(self, which):
        self.which, self.host = which, self.hosts[which]
        self.screen_only = which == "plain"
        try:
            self.gui.cmd("activate", self.panes[which])
        except RuntimeError as e:               # a trial ended this tab's Zellij session: start a fresh one
            if "not found" not in str(e):
                raise
            self.restarted = f"{which} tab gone; fresh session {self.fresh(which)}"
        self.pane = self.panes[which]

    def fresh(self, which):
        self.hosts[which] = self.host = rig.Host(self.name + ("" if which == "tap" else "p"))
        self.generation = getattr(self, "generation", 0) + 1
        new = self.session(f"reach-{self.name.lower()}-{which}{self.generation}", self.host)
        argv = rig.wsl(*PY, os.path.join(HERE, "tap.py"), self.tapdir, "--", *new) if which == "tap" else rig.wsl(*new)
        self.panes[which] = self.gui.cmd("spawn", "active", *argv).strip()
        if not wait_for(lambda: os.path.exists(self.host.ctl), rig.STARTUP):
            raise RuntimeError("Zellij pane host did not start")
        self.gui.cmd("activate", self.panes[which])
        return self.sessions[-1][0]

    def up_bytes(self):
        return read(f"{self.tapdir}/out.bin") if self.which == "tap" else self.screen().encode()

    def mark(self):
        super().mark()
        self.in0 = len(read(f"{self.tapdir}/in.bin"))

    def entry(self):
        return read(f"{self.tapdir}/in.bin")[self.in0:] if self.which == "tap" else b""

    def stop(self):
        for h in self.hosts.values():
            h.quit()
        time.sleep(1)
        self.gui.close()
        for name, env in self.sessions:
            rig.zellij_cleanup(name, env)


class M(D):
    """WezTerm 20240203's own Linux mux server in WSL, reached through the unix domain; no pseudoconsole."""
    def start(self):
        self.mux = rig.Mux(self.name, self.host)
        self.gui = rig.Gui(self.name, [], env={"REACH_MUX": "1"}, connect="reach-mux")
        if not wait_for(lambda: os.path.exists(self.host.ctl), rig.STARTUP):
            raise RuntimeError("mux pane host did not start")
        self.mux.check()
        self.pane = wait_for(lambda: self.gui.cmd("panes", "active", "reach-mux").split(), rig.STARTUP)[0]
        self.topology = self.mux.topology(self.gui)

    def stop(self):
        super().stop()
        self.mux.close()


def clip(content, reader):
    checked(content, reader)
    p = f"{WINDIR}/clip-value.bin"
    with open(p, "wb") as f:
        f.write(content)
    for _ in range(5):                          # another program can hold the clipboard for a moment
        r = rig.win([f"{WINDIR}/clip.exe", "set", rig.winpath(p)])
        if not r.returncode:
            break
        time.sleep(0.5)
    os.remove(p)
    if r.returncode:
        raise RuntimeError("clipboard set failed")


def cli(gui, pane):
    env = {**os.environ, "WEZTERM_UNIX_SOCKET": rig.PROFILE + r"\.local\share\wezterm\gui-sock-%d" % gui.pid,
           "WSLENV": "WEZTERM_UNIX_SOCKET"}
    out = {}
    for what, args in (("list", ["list", "--format", "json"]), ("get-text", ["get-text", "--pane-id", pane])):
        r = subprocess.run([f"{rig.WEZDIR}/wezterm.exe", "cli", "--no-auto-start", *args], cwd=WINDIR, env=env,
                           capture_output=True, timeout=30)
        out[what] = r.stdout.decode(errors="replace")
    return out


def survey_trial(arm, t, d):
    cell = CELLS[t["cell"]]
    fam, carrier, size, trial = cell["family"], cell["carrier"], cell["size"], t["trial"]
    if isinstance(arm, Z):
        arm.restarted = None
        arm.use("plain" if fam in ("reply", "lua-observation", "cli-observation") else "tap")
    rec, rctl = f"{d}/recorder.bin", os.path.join(SOCKS, f"r-{trial}.sock")
    for p in (rec, rctl):
        if os.path.exists(p):
            os.remove(p)
    bp = "on" if "mode on" in carrier else "off" if fam in ("bracketed-paste", "clipboard-control", "mode") else None
    arm.host.run([*PY, os.path.join(HERE, "recorder.py"), rec, rctl] + (["--bp", bp] if bp else []), pre=CLEAR)
    row = {"trial": trial, "block": t["block"], "cell": t["cell"], "rep": t["rep"], "arm": cell["arm"], "family": fam,
           "carrier": carrier, "size": size, "mechanism": cell["mechanism"], "stand_in": arm.stand_in, "t0": time.time()}
    if not wait_for(lambda: os.path.exists(rctl), rig.STARTUP):
        return {**row, "valid": False, "why": "recorder did not start"}
    ready = checked(f": reach-ready-{trial}-1".encode(), "shell", up=True)
    arm.mark()
    emit(rctl, ready + b"\r\n")
    if not wait_for(lambda: arm.seen(ready), LIMIT):
        return {**row, "valid": False, "why": "recorder output never reached the observation point"}
    arm.mark()
    end = checked(f": reach-end-{trial}-1".encode(), "shell")
    shown = checked(f": reach-shown-{trial}-1".encode(), "shell", up=True)
    got_end = lambda: end in read(rec)
    if fam == "frame-down":
        data = checked(frame(carrier, body(int(size), f"down-{carrier}-{size}")), "recorder")
        arm.down(data)
        arm.down(end)
        row["sentinel"] = bool(wait_for(got_end, LIMIT))
    elif fam in ("frame-up", "mode", "reply", "lua-observation", "cli-observation"):
        if fam == "frame-up":
            data = frame(carrier, body(int(size), f"up-{carrier}-{size}"))
        elif fam == "mode":
            data = b"\x1b[?7771h" if "7771" in carrier else b"\x1b[?2004h"
        else:
            row["label"] = unique_label(trial)
            data = b"\x1b]1337;SetUserVar=reach=" + label_value(row["label"]) + b"\x1b\\"
            if fam == "cli-observation":
                data += b"\x1b]2;: " + row["label"].encode() + b"-1\x1b\\"
            row["lua0"] = len(arm.gui.log())
        emit(rctl, checked(data + b"\r\n" + shown + b"\r\n", "recorder", up=True))
        row["sentinel"] = bool(wait_for(lambda: arm.seen(shown), LIMIT))
        if fam == "mode" and "2004" in carrier and arm.screen_only:
            arm.paste(b"ab", None)        # the framing of a later paste is the only trace in WezTerm
            arm.down(end)
            row["paste_sentinel"] = bool(wait_for(got_end, LIMIT))
        if fam in ("reply", "lua-observation", "cli-observation"):
            time.sleep(0.3)
            row["lua"] = arm.gui.log()[row["lua0"]:]
            row["pane"] = arm.pane
            if fam == "cli-observation":
                row["cli"] = cli(arm.gui, arm.pane)
    else:                                   # bracketed paste and clipboard controls
        content = b"ab" if fam == "bracketed-paste" else {"U+0003": b"\x03", "U+001A": b"\x1a", "U+001C": b"\x1c",
                                                          "CR": b"\r", "LF": b"\n"}[carrier.split(", ")[1]]
        checked(START + content + END, "recorder")
        arm.paste(content, bp == "on")
        arm.down(end)
        row["sentinel"] = bool(wait_for(got_end, LIMIT))
    time.sleep(0.2)
    with open(f"{d}/up.bin", "wb") as f:
        f.write(arm.up_since())
    with open(f"{d}/entry.bin", "wb") as f:
        f.write(arm.entry())
    if arm.screen_only:
        with open(f"{d}/screen.txt", "w") as f:
            f.write(arm.screen())
    arm.host.kill(9)
    arm.host.wait(3)
    return {**row, "valid": True, "t1": time.time(), "topology": getattr(arm, "topology", None),
            "setup_restarted": getattr(arm, "restarted", None)}


ARMS = {"L": L, "C": C, "D": D, "Z": Z, "M": M}


def run_block(block, out, only=None, rerun=None):
    trials = [t for t in TRIALS if t["block"] == block and (not only or t["cell"] in only)]
    if only:                                    # harness checks: at most two trials per cell
        trials = [t for i, t in enumerate(trials) if [x["cell"] for x in trials[:i]].count(t["cell"]) < 2]
    attempts = (1, 2)
    if rerun:                                   # both attempts failed on a harness fault since fixed: attempt 3
        trials, attempts = [t for t in TRIALS if t["trial"] in rerun], (3,)
        for t in trials:                        # the judge reads any later attempt from TRIAL-r; keep attempt 2 apart
            d = os.path.join(out, "trials", t["trial"])
            if os.path.isdir(d + "-r"):
                os.rename(d + "-r", d + "-r2")
    if not block.startswith("survey-"):
        return ops.run_block(block, trials, out, attempts)
    a = block.split("-")[1]
    arm = ARMS[a](f"{a}s")
    runner = survey_trial
    arm.start()
    rows = os.path.join(out, "rows", f"{block}.jsonl")
    os.makedirs(os.path.dirname(rows), exist_ok=True)
    try:
        for t in trials:
            for attempt in attempts:            # an invalid setup is replaced once; both records are kept
                d = os.path.join(out, "trials", t["trial"] + ("" if attempt == 1 else "-r"))
                os.makedirs(d, exist_ok=True)
                try:
                    row = runner(arm, t, d)
                except Exception as e:          # a broken setup is recorded, not hidden
                    row = {"trial": t["trial"], "cell": t["cell"], "block": block, "valid": False, "why": repr(e)}
                row["attempt"] = attempt
                with open(rows, "a") as f:
                    f.write(json.dumps(row, default=str) + "\n")
                print(t["trial"], t["cell"], "valid" if row.get("valid") else row.get("why"), flush=True)
                if row.get("valid"):
                    break
    finally:
        arm.stop()


def isolate(out):
    """Supplementary to arm C, outside the frozen cells: the same downstream frames, at sizes around the loss
    seen in C, into a Windows console recorder (winrec.exe) in place of wsl.exe, under WezTerm's bundled console
    host and under the inbox one. If the Windows recorder shows C's loss, wsl.exe is not where it happens."""
    subprocess.run(["x86_64-w64-mingw32-gcc", "-O2", "-Wall", "-o", f"{WINDIR}/winrec.exe", os.path.join(HERE, "winrec.c")],
                   check=True)
    os.makedirs(out, exist_ok=True)
    rows = []
    for host, dll in (("bundled", rig.CONPTY_DLL), ("inbox", "kernel32")):
        log = f"{WINDIR}/iso-{host}.bin"
        inst = rig.Instrument(f"{WINDIR}/iso-{host}", [rig.winpath(f"{WINDIR}/winrec.exe"), rig.winpath(log), "120"], dll)
        try:
            wait_for(lambda: os.path.exists(log), rig.STARTUP)
            for kind in ("apc", "osc", "dcs"):
                for size in (64, 248, 252, 253, 256, 300, 4096):
                    f = checked(frame(kind, body(size, f"down-{kind}-{size}")), "recorder")
                    end = checked(f": reach-end-iso-{host}-{kind}-{size}".encode(), "shell")
                    start = len(read(log))
                    inst.write(f)
                    inst.write(end)
                    ok = wait_for(lambda: end in read(log)[start:], LIMIT)
                    got = read(log)[start:]
                    got = got[:got.find(end)] if ok else got
                    lost = len(f) - len(got) if f.endswith(got) else None
                    rows.append({"host": host, "kind": kind, "frame_bytes": len(f), "received": len(got),
                                 "head_lost": lost, "sentinel": bool(ok)})
                    print(host, kind, len(f), "sentinel" if ok else "no sentinel",
                          "intact" if lost == 0 else f"first {lost} bytes lost" if lost else "other", flush=True)
        finally:
            inst.close()
        with open(log, "rb") as src, open(os.path.join(out, f"{host}.bin"), "wb") as dst:
            dst.write(src.read())
    with open(os.path.join(out, "isolate.jsonl"), "w") as f:
        f.writelines(json.dumps(r) + "\n" for r in rows)


if __name__ == "__main__":
    rig.deploy()
    if sys.argv[1] == "--isolate":
        isolate(os.path.join(RAW, "isolate"))
    elif sys.argv[1] == "--dev":
        run_block(sys.argv[3], os.path.abspath(sys.argv[2]), set(sys.argv[4:]))
    elif sys.argv[1] == "--rerun":
        run_block(sys.argv[2], RAW, rerun=set(sys.argv[3:]))
    else:
        for b in sys.argv[1:]:
            run_block(b, RAW)
