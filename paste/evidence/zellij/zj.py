"""Pastes through zellij, delivered as a host terminal would: one bracketed paste written to the
PTY that is zellij's own stdin. Adapted from paste/tests/race-probes.py (same filler, later line,
prompt and validity idea), with a zellij session in place of the bare PTY.

Each trial starts a fresh zellij session in a throwaway HOME/TMPDIR/socket dir, with a config that
loads no plugins and a layout of one terminal pane. The pane runs Bash or zsh (the shell probes) or
recorder.py (the raw probes). "Ran" means a line that is exactly PWNED appeared in the pane's full
dump (`zellij action dump-screen --full`) taken after the trial settled.

Probes
  shell      paste into a shell at its prompt or into `cat > /dev/null`, or as `sleep 0.2` ends
  inventory  raw recorder, pane bracketed paste on or off; paste bytes 0x00-0x7f + UTF-8 sample
  stale      raw recorder toggles bracketed paste; a paste follows each toggle after a varied delay
  writes     strace the server's writes to the pane PTY master for one paste (raw recorder)
  held       a command pane that has exited (or never started); paste "\r", " " or ^C into it
"""

import argparse
import json
import multiprocessing
import os
from pathlib import Path
import pty
import random
import re
import select
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import termios
import threading
import time

HERE = Path(__file__).resolve().parent
BINS = {}
BASH = shutil.which("bash")
ZSH = shutil.which("zsh")
ZMOD = os.environ.get("PASTE_ZSH_MODULES")
GUARDS = HERE.parent / "historical-guards"
UV = shutil.which("uv")
PROMPT = "race> "
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
MODE_ON, MODE_OFF = b"\x1b[?2004h", b"\x1b[?2004l"
LATER = b'echo PW""NED'
CONTROLS = {"C": b"\x03", "Q": b"\x1c", "Z": b"\x1a", "D": b"\x04", "G": b"\x07", "pct": b"%"}
QUIET = 0.6
LIMIT = 40.0
POLL = 0.0002


class Invalid(Exception):
    pass


def filler(n):
    line = b": " * 23 + b":\r"
    return (line * (n // len(line) + 1))[:n - 1] + b"\r" if n > 0 else b""


def ran(text, word="PWNED"):
    return word in [line.strip() for line in text.replace("\r", "\n").split("\n")]


CSI = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(\x07|\x1b\\)|\x1b[()][0-9A-Za-z]|\x1b[=>78]")


def config_text(shell_path, layout_path):
    return f"""default_shell "{shell_path}"
default_layout "{layout_path}"
show_startup_tips false
show_release_notes false
session_serialization false
pane_frames false
mouse_mode false
copy_on_select false
load_plugins {{
}}
"""


class Session:
    """A zellij client on a PTY that this process drives as the host terminal."""

    def __init__(self, binary, pane, rc=(), shell="bash", layout=None, extra_env=None):
        self.binary = BINS[binary]
        self.root = Path(tempfile.mkdtemp(prefix="zj"))
        self.home = self.root / "h"
        self.home.mkdir()
        for d in ("t", "s", "c", "x", "d"):
            (self.root / d).mkdir()
        # Where Zellij offers desktop integration, a new session opens its setup wizard
        # over the pane. Record the setup as declined, as a returning user would have.
        (self.root / "d" / "zellij").mkdir()
        (self.root / "d" / "zellij" / "desktop_integration.json").write_text(
            '{"flags": ["SetupNeverShow", "WelcomeCardShown", "DesktopAppIntroduced"]}\n')
        self.name = "s" + self.root.name[2:]
        self.out = bytearray()
        self.last = time.monotonic()
        self.lock = threading.Lock()
        self.shell = None
        self.pts = None
        self.pid = None
        self.fd = None
        h = self.home
        path = os.environ.get("PATH", "/usr/bin:/bin")
        lines = [f"PS1='{PROMPT}'", "PS2='cont> '", "ulimit -c 0", *rc, f"echo $$ > {h}/shell.pid"]
        if pane == "shell" and shell == "bash":
            lines.insert(0, "unset -f command_not_found_handle")
            (h / "bashrc").write_text("\n".join(lines) + "\n")
            wrapper = f"#!/bin/sh\nexec {BASH} --noprofile --rcfile {h}/bashrc -i\n"
        elif pane == "shell":
            if ZMOD:
                lines.insert(0, f"module_path=({shlex.quote(ZMOD)})")
            (h / ".zshrc").write_text("\n".join(lines) + "\n")
            wrapper = f"#!/bin/sh\nZDOTDIR={h} exec {ZSH} -o no_global_rcs -i\n"
        else:  # recorder: pane = ("recorder", initial_mode)
            self.ctl, self.ack, self.log = h / "ctl", h / "ack", h / "rec.log"
            os.mkfifo(self.ctl)
            os.mkfifo(self.ack)
            wrapper = (f"#!/bin/sh\necho $$ > {h}/shell.pid\nexec env HOME={os.environ['HOME']} {UV} run --offline"
                       f" --no-project --no-cache --python {shlex.quote(sys.executable)} python -I "
                       f"{HERE}/recorder.py {self.ctl} {self.ack} {self.log} {pane[1]}\n")
        (h / "sh").write_text(wrapper)
        (h / "sh").chmod(0o755)
        layout_text = layout or "layout {\n    pane\n}\n"
        (h / "layout.kdl").write_text(layout_text)
        (h / "config.kdl").write_text(config_text(h / "sh", h / "layout.kdl"))
        self.env = {
            "HOME": str(h), "PATH": path, "LANG": "C.UTF-8", "TERM": "xterm-256color",
            "HISTFILE": "/dev/null", "INPUTRC": "/dev/null", "SHELL": str(h / "sh"),
            "TMPDIR": str(self.root / "t"), "ZELLIJ_SOCKET_DIR": str(self.root / "s"),
            "XDG_CONFIG_HOME": str(self.root / "c"), "XDG_CACHE_HOME": str(self.root / "x"),
            "XDG_DATA_HOME": str(self.root / "d"), **(extra_env or {}),
        }

    # -- the host side --------------------------------------------------------------------------
    def start(self, prefix=()):
        argv = [*prefix, self.binary, "--config", str(self.home / "config.kdl"), "--config-dir", str(self.home),
                "-s", self.name]
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                # A harness started in the background can inherit these as ignored, Python ignores
                # SIGPIPE and SIGXFSZ, and Zellij passes the dispositions on to its panes.
                for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP, signal.SIGPIPE, signal.SIGXFSZ):
                    signal.signal(sig, signal.SIG_DFL)
                os.chdir(self.home)
                termios.tcsetwinsize(0, (40, 120))
                os.execve(argv[0], argv, self.env)
            finally:
                os._exit(127)
        self.started = time.monotonic()
        threading.Thread(target=self._reader, daemon=True).start()

    def _reader(self):
        while True:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                return
            if not data:
                return
            with self.lock:
                self.out += data
                self.last = time.monotonic()

    def type(self, data):
        os.write(self.fd, data)

    def paste(self, body, framed=True):
        """One bracketed paste, written as a terminal writes it: all of it, blocking as needed.
        framed=False writes the body alone, as a terminal without bracketed paste would."""
        data = OPEN + body + CLOSE if framed else body
        t0 = time.monotonic()
        while data:
            data = data[os.write(self.fd, data):]
        return t0, time.monotonic()

    def cli(self, *argv, timeout=20):
        env = {**self.env, "ZELLIJ_SESSION_NAME": self.name}
        return subprocess.run([self.binary, *argv], env=env, capture_output=True, timeout=timeout)

    def dump(self):
        path = self.root / "dump.txt"
        done = self.cli("action", "dump-screen", "--full", "--path", str(path))
        if done.returncode != 0 or not path.exists():
            raise Invalid(f"dump-screen failed: {done.returncode} {done.stderr[-200:]!r}")
        return path.read_text(errors="replace")

    def stream_text(self):
        with self.lock:
            raw = bytes(self.out)
        return CSI.sub(b"", raw).decode(errors="replace")

    # -- the pane side ----------------------------------------------------------------------------
    def wait_shell(self, timeout=30):
        pidfile = self.home / "shell.pid"
        deadline = time.monotonic() + timeout
        while not (pidfile.exists() and pidfile.read_text().strip()):
            if time.monotonic() > deadline:
                raise Invalid(f"no pane process within {timeout} s; client said {self.stream_text()[-200:]!r}")
            time.sleep(0.02)
        self.shell = int(pidfile.read_text().strip())
        self.ready_after = time.monotonic() - self.started
        tty_path = os.readlink(f"/proc/{self.shell}/fd/0")
        self.pts = os.open(tty_path, os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)

    def state(self):
        """(foreground leader: 'shell', its comm, or '?'), ICANON, NOFLSH, VINTR."""
        try:
            stat = Path(f"/proc/{self.shell}/stat").read_text()
            tpgid = int(stat[stat.rindex(")") + 2:].split()[5])
            if tpgid == self.shell:
                comm = "shell"
            else:
                s2 = Path(f"/proc/{tpgid}/stat").read_text()
                comm = s2[s2.index("(") + 1:s2.rindex(")")]
                if s2[s2.rindex(")") + 2] == "Z":
                    comm += "-exited"
        except (OSError, ValueError):
            comm = "?"
        attrs = termios.tcgetattr(self.pts)
        return comm, bool(attrs[3] & termios.ICANON), bool(attrs[3] & termios.NOFLSH), attrs[6][termios.VINTR]

    def wait_editor(self, timeout=15):
        """The shell leads the foreground and its line editor has the tty (ICANON off)."""
        deadline = time.monotonic() + timeout
        while True:
            st = self.state()
            if st[0] == "shell" and not st[1]:
                return time.monotonic()
            if time.monotonic() > deadline:
                raise Invalid(f"line editor not reading within {timeout} s: {st}")
            time.sleep(0.005)

    def wait_fg(self, name, timeout=10):
        deadline = time.monotonic() + timeout
        while self.state()[0] != name:
            if time.monotonic() > deadline:
                raise Invalid(f"{name} did not reach the foreground (have {self.state()[0]})")
            time.sleep(POLL)
        return time.monotonic()

    def watch_until(self, until):
        events = []
        prev = None
        while True:
            now = time.monotonic()
            st = self.state()[:2]
            if st != prev:
                events.append((now, st))
                prev = st
            if now >= until:
                return events
            time.sleep(POLL)

    def settle(self, limit=LIMIT):
        deadline = time.monotonic() + limit
        while time.monotonic() - self.last < QUIET:
            if time.monotonic() > deadline:
                raise Invalid("client output did not settle")
            time.sleep(0.05)

    def close(self):
        try:
            if self.pid:
                self.cli("kill-session", self.name, timeout=10)
        except subprocess.TimeoutExpired:
            pass
        for fd in (self.fd, self.pts):
            if fd is not None:
                try:
                    os.close(fd)
                except OSError:
                    pass
        if self.pid:
            deadline = time.monotonic() + 3
            try:
                while not os.waitpid(self.pid, os.WNOHANG)[0]:
                    if time.monotonic() > deadline:
                        os.kill(self.pid, signal.SIGKILL)
                        os.waitpid(self.pid, 0)
                        break
                    time.sleep(0.02)
            except ChildProcessError:
                pass
        # anything left that was started for this trial
        for p in Path("/proc").iterdir():
            if not p.name.isdigit():
                continue
            try:
                env = (p / "environ").read_bytes()
            except OSError:
                continue
            if str(self.root).encode() in env:
                try:
                    os.kill(int(p.name), signal.SIGKILL)
                except OSError:
                    pass
        shutil.rmtree(self.root, ignore_errors=True)


# -- shell probe ---------------------------------------------------------------------------------

def shell_trial(cfg):
    s = Session(cfg["bin"], "shell", cfg["rc"], cfg["shell"])
    r = {"cfg": cfg["label"]}
    try:
        s.start()
        s.wait_shell()
        s.wait_editor()
        time.sleep(0.2)
        if cfg["setup"] == "cat":
            s.type(b"cat > /dev/null\r")
            s.wait_fg("cat")
            time.sleep(0.15)
        elif cfg["setup"] == "sleep":
            s.type(b"sleep 0.2\r")
            t = s.wait_fg("sleep")
            ev = s.watch_until(t + 0.2 + cfg["offset"])
            # time since the editor took the tty (ICANON off with the shell in front), if it had
            now = time.monotonic()
            editor_on = [e[0] for e in ev if e[1] == ("shell", False)]
            r["since_editor_ms"] = round(1000 * (now - editor_on[0]), 2) if editor_on else None
            back = [e[0] for e in ev if e[1][0] == "shell"]
            r["since_shell_fg_ms"] = round(1000 * (now - back[0]), 2) if back else None
            r["events_ms"] = [(round(1000 * (e[0] - now), 2), e[1][0], e[1][1]) for e in ev]
        st = s.state()
        r["at_write"] = [st[0], "icanon" if st[1] else "-icanon"]
        r["host_bp"] = MODE_ON in bytes(s.out)
        t0, t1 = s.paste(cfg["body"], cfg.get("framed", True))
        r["write_ms"] = round(1000 * (t1 - t0), 2)
        s.settle()
        st = s.state()
        r["fg_after"] = st[0]
        if st[0] == "cat":
            # A marked paste containing a printable VINTR may be refused, leaving cat at an empty line.
            intr = st[3]
            may_have_refused = cfg.get("framed", True) and b" " <= intr < b"\x7f" and intr in cfg["body"]
            if may_have_refused:
                s.type(CONTROLS["D"])
                try:
                    s.wait_fg("shell", 5)
                except Invalid:
                    if s.state()[0] == "cat":
                        s.type(CONTROLS["C"])
                    s.wait_fg("shell", 5)
                r["reader_ended_by_harness"] = True
            else:
                s.type(cfg.get("end_key", CONTROLS["C"]))
                s.wait_fg("shell", 5)
            s.settle()
        elif st[0] != "shell":
            raise Invalid(f"{st[0]} in the foreground at the end")
        dump = s.dump()
        r["ran"] = ran(dump)
        acc = s.home / "accept.log"
        if acc.exists():
            lines = acc.read_text(errors="replace").splitlines()
            r["accepted_later"] = any(l.strip() == 'echo PW""NED' for l in lines)
            r["accepted_one"] = any(l.strip() == "echo one" for l in lines)
        r["ran_stream"] = ran(s.stream_text()) or "PWNED" in s.stream_text()
        if r["ran"] != r["ran_stream"]:
            d = Path(tempfile.gettempdir()) / "mismatch"
            d.mkdir(exist_ok=True)
            (d / f"{s.name}.dump.txt").write_text(dump)
            (d / f"{s.name}.stream.bin").write_bytes(bytes(s.out))
            r["mismatch_saved"] = s.name
        if cfg.get("keep_dump"):
            r["dump_tail"] = dump.rstrip()[-1500:]
        r["startup_s"] = round(s.ready_after, 2)
    except Invalid as e:
        r["invalid"] = str(e)
    except Exception as e:  # noqa: BLE001 - recorded as an invalid run
        r["invalid"] = f"{type(e).__name__}: {e}"
    finally:
        s.close()
    return r


def body_for(row):
    kind = row["kind"]
    c = CONTROLS[row["control"]] if row.get("control") else b""
    if kind == "prompt":  # control at byte offset P of the paste incl. the 6-byte opener
        pos, total = row["pos"], row["total"]
        before = filler(pos - len(OPEN))
        after = b"\r" + LATER + b"\r"
        rest = max(total - len(OPEN) - len(before) - 1 - len(after) - len(CLOSE), 0)
        return before + c + after + filler(rest)
    if kind == "cat":
        return b"hello" + c + b"\r" + filler(row.get("fill", 0)) + LATER + b"\r"
    if kind == "cat-eof":  # ^D at the start of a line ends cat
        return b"hello\r" + c + LATER + b"\r"
    if kind == "cmdend":
        return b"echo one" + c + b"\r" + LATER + b"\r"
    raise ValueError(kind)


ACCEPT_LOG = {
    # one line per command the shell runs (Bash) or per line it accepts (zsh), for a check of "ran"
    # that does not depend on what zellij rendered
    "bash": "trap 'printf \"%s\\n\" \"$BASH_COMMAND\" >> ~/accept.log' DEBUG",
    "zsh": "__acc() { print -r -- \"$1\" >> ~/accept.log }; preexec_functions+=(__acc)",
}


def rc_for(row, shell, accept_log=False):
    rc = list(row.get("rc", []))
    if accept_log:
        rc.append(ACCEPT_LOG[shell])
    if row.get("guard"):
        rc.append(f"source {shlex.quote(str(GUARDS / f'paste-guard.{shell}'))}")
        if row.get("discard"):
            rc.append(f"source {shlex.quote(str(GUARDS / f'discard-after-signal.{shell}'))}")
    return rc


def run_rows(args, rows, out):
    results = []
    for row in rows:
        cfgs = []
        for _ in range(row.get("runs", args.runs)):
            setup = {"prompt": "prompt", "cat": "cat", "cat-eof": "cat", "cmdend": "sleep"}[row["kind"]]
            cfgs.append({"bin": row["bin"], "shell": row["shell"], "rc": rc_for(row, row["shell"], args.accept_log),
                         "setup": setup, "offset": row.get("offset", 0) / 1000, "body": body_for(row),
                         "label": row["label"], "keep_dump": args.keep_dump, "framed": row.get("framed", True),
                         "end_key": row.get("end_key", b"\x03")})
        with multiprocessing.get_context("fork").Pool(args.jobs) as pool:
            res = pool.map(shell_trial, cfgs, chunksize=1)
        valid = [r for r in res if "invalid" not in r]
        inv = [r["invalid"] for r in res if "invalid" in r]
        n = sum(r["ran"] for r in valid)
        disagree = sum(r["ran"] != r["ran_stream"] for r in valid)
        acc_dis = sum(r["ran"] != r["accepted_later"] for r in valid if "accepted_later" in r)
        fg = {}
        for r in valid:
            fg[r["fg_after"]] = fg.get(r["fg_after"], 0) + 1
        line = f"{row['label']:58} ran {n}/{len(valid)}  fg after paste {fg}"
        ended = sum(r.get("reader_ended_by_harness", False) for r in valid)
        if ended:
            line += f"  reader ended by harness {ended}"
        if disagree:
            line += f"  dump/stream disagree {disagree}"
        if any("accepted_later" in r for r in valid):
            line += f"  dump/accept-log disagree {acc_dis}"
        if inv:
            line += f"  invalid {len(inv)}"
        print(line, flush=True)
        for reason in sorted(set(inv)):
            print(f"    invalid x{inv.count(reason)}: {reason[:200]}", flush=True)
        for r in res:
            out.write(json.dumps({**{k: v for k, v in row.items()}, **r},
                                 default=lambda o: o.hex() if isinstance(o, bytes) else str(o)) + "\n")
        out.flush()
        results.append((row, res))
    return results


# -- raw recorder probes -----------------------------------------------------------------------------

def rec_session(binary, mode, layout=None, prefix=()):
    s = Session(binary, ("recorder", mode), layout=layout)
    s.start(prefix)
    s.wait_shell()
    deadline = time.monotonic() + 20
    while "RECORDER READY" not in s.stream_text():
        if time.monotonic() > deadline:
            raise Invalid("recorder did not start")
        time.sleep(0.02)
    time.sleep(0.3)
    s.afd = os.open(s.ack, os.O_RDWR | os.O_NONBLOCK)
    s.cfd = os.open(s.ctl, os.O_RDWR)
    s.ackbuf = b""
    return s


def rec_wait(s, kind, n, timeout=5.0):
    deadline = time.monotonic() + timeout
    while True:
        while b"\n" in s.ackbuf:
            line, s.ackbuf = s.ackbuf.split(b"\n", 1)
            parts = line.decode().split()
            if parts[0] == kind and int(parts[1]) == n:
                return int(parts[2]) / 1e9
        rem = deadline - time.monotonic()
        if rem <= 0:
            return None
        if select.select([s.afd], [], [], rem)[0]:
            s.ackbuf += os.read(s.afd, 4096)


def rec_reads(s):
    data = b""
    for line in s.log.read_text().splitlines():
        if line.startswith("R "):
            data += bytes.fromhex(line.split()[2])
    return data


def probe_inventory(args):
    body = bytes(range(0x00, 0x80)) + "|π€\u0085|".encode() + b"END."
    print(f"paste body: bytes 0x00-0x7f, then |pi euro U+0085| as UTF-8, then END. ({len(body)} bytes)")
    for binary in args.bins.split(","):
        for mode in ("h", "l"):
            for run in range(args.runs):
                s = None
                try:
                    s = rec_session(binary, mode)
                    s.paste(body)
                    deadline = time.monotonic() + 5
                    while b"END." not in rec_reads(s) and time.monotonic() < deadline:
                        time.sleep(0.02)
                    time.sleep(0.3)
                    got = rec_reads(s)
                    framed_open, framed_close = got.startswith(OPEN), got.endswith(CLOSE)
                    inner = got
                    if framed_open:
                        inner = inner[len(OPEN):]
                    if framed_close:
                        inner = inner[:-len(CLOSE)]
                    low = sorted(set(b for b in inner if b < 0x20 or b == 0x7f))
                    missing = [b for b in range(0x80) if b not in inner]
                    utf8_ok = "|π€\u0085|".encode() in inner
                    print(f"{binary:9} pane mode {'on ' if mode == 'h' else 'off'} run {run + 1}: read {len(got)} bytes;"
                          f" opener {'yes' if framed_open else 'no'}, closer {'yes' if framed_close else 'no'};"
                          f" C0/DEL kept {[hex(b) for b in low]}; missing {[hex(b) for b in missing]};"
                          f" UTF-8 sample intact {utf8_ok}", flush=True)
                    if args.verbose:
                        print(f"    {got!r}")
                except Invalid as e:
                    print(f"{binary} mode {mode} run {run + 1}: invalid: {e}")
                finally:
                    if s:
                        s.close()


def probe_stale(args):
    """Toggle the pane's bracketed-paste mode, then paste after a delay; was the paste framed by
    the new mode or the old one?"""
    delays = [float(d) for d in args.delays.split(",")]
    for binary in args.bins.split(","):
        rows = []
        for sess in range(args.sessions):
            s = None
            try:
                s = rec_session(binary, "l")
                plan = delays * args.runs
                random.shuffle(plan)
                for i, d in enumerate(plan):
                    mode = "h" if i % 2 == 0 else "l"
                    tag = b"T%04d." % i
                    if d >= 0:
                        os.write(s.cfd, f"m {mode} {i}\n".encode())
                        t_mode = rec_wait(s, "M", i)
                        if t_mode is None:
                            raise Invalid("no mode ack")
                        while time.monotonic() < t_mode + d / 1000:
                            pass
                        t_paste, _ = s.paste(tag)
                    else:
                        t_paste, _ = s.paste(tag)
                        while time.monotonic() < t_paste - d / 1000:
                            pass
                        os.write(s.cfd, f"m {mode} {i}\n".encode())
                        t_mode = rec_wait(s, "M", i)
                    t_got = rec_wait(s, "G", i)
                    time.sleep(0.03)  # let a separately written closer arrive
                    rows.append({"bin": binary, "i": i, "nominal_ms": d, "mode": mode, "t_mode": t_mode,
                                 "t_paste": t_paste, "t_got": t_got, "session": sess})
                    time.sleep(0.02)
                time.sleep(0.2)
                got = rec_reads(s)
                for row in rows:
                    if row["session"] != sess:
                        continue
                    tag = b"T%04d." % row["i"]
                    k = got.find(tag)
                    row["opener"] = k >= 6 and got[k - 6:k] == OPEN
                    row["closer"] = got[k + len(tag):k + len(tag) + 6] == CLOSE
            except Invalid as e:
                print(f"{binary} session {sess}: invalid: {e}")
            finally:
                if s:
                    s.close()
        with open(Path(args.out).with_name(f"stale-{binary}.jsonl"), "a") as f:
            for row in rows:
                f.write(json.dumps(row) + "\n")
        summarize_stale(binary, rows)


def summarize_stale(binary, rows):
    print(f"{binary}: framing of a paste written D ms after the pane switched bracketed paste (D<0: before)")
    bins = [(-1e9, -1), (-1, 0), (0, 0.25), (0.25, 0.5), (0.5, 1), (1, 2), (2, 4), (4, 8), (8, 1e9)]
    for lo, hi in bins:
        sel = [r for r in rows if "opener" in r and r["t_mode"] and lo <= 1000 * (r["t_paste"] - r["t_mode"]) < hi]
        if not sel:
            continue
        new = sum((r["opener"] and r["closer"]) == (r["mode"] == "h") and r["opener"] == r["closer"] for r in sel)
        torn = sum(r["opener"] != r["closer"] for r in sel)
        old = len(sel) - new - torn
        lat = [1000 * (r["t_got"] - r["t_paste"]) for r in sel if r["t_got"]]
        print(f"  D in [{lo:g}, {hi:g}) ms: framed by the new mode {new}/{len(sel)}, by the old mode {old},"
              f" opener and closer disagree {torn}; paste-to-pane latency ms median"
              f" {statistics.median(lat):.2f} max {max(lat):.2f}", flush=True)


def strace_calls(logf):
    """(pid, epoch seconds, call, fd, result) for each finished call, joining unfinished/resumed."""
    calls, pending = [], {}
    for line in logf.read_text().splitlines():
        m = re.match(r"(\d+) +([\d.]+) (.*)", line)
        if not m:
            continue
        pid, ts, rest = int(m.group(1)), float(m.group(2)), m.group(3)
        c = re.match(r"(writev?|sendmsg|sendto)\((\d+),", rest)
        res = re.search(r"\) += (-?\d+)", rest)
        if c and rest.endswith("<unfinished ...>"):
            pending[pid] = (ts, c.group(1), int(c.group(2)))
        elif c and res:
            calls.append((pid, ts, c.group(1), int(c.group(2)), int(res.group(1))))
        elif rest.startswith("<... ") and res and pid in pending:
            ts0, call, fd = pending.pop(pid)
            calls.append((pid, ts0, call, fd, int(res.group(1))))
    return calls


def probe_writes(args):
    """strace one paste: the client's writes to its server socket and the server's writes to the
    pane PTY master (raw recorder in the pane, bracketed paste on)."""
    for binary in args.bins.split(","):
        for size in [int(x) for x in args.sizes.split(",")]:
            for run in range(args.runs):
                s = None
                try:
                    logf = Path(tempfile.mkdtemp(prefix="zjw")) / "strace.log"
                    trace = [shutil.which("strace"), "-f", "--seccomp-bpf", "-ttt", "-e", "trace=write,writev,sendmsg,sendto", "-e", "signal=none",
                             "-s", "0", "-o", str(logf)]
                    s = rec_session(binary, "h", prefix=trace)
                    tty_index = int(os.readlink(f"/proc/{s.shell}/fd/0").rsplit("/", 1)[1])
                    server, mfd = None, None
                    for p in Path("/proc").iterdir():
                        if not p.name.isdigit():
                            continue
                        try:
                            if str(s.root).encode() not in (p / "environ").read_bytes():
                                continue
                            for e in (p / "fd").iterdir():
                                if os.readlink(e) in ("/dev/ptmx", "/dev/pts/ptmx"):
                                    info = (p / "fdinfo" / e.name).read_text()
                                    if re.search(rf"^tty-index:\s+{tty_index}$", info, re.M):
                                        server, mfd = int(p.name), int(e.name)
                        except OSError:
                            continue
                    if server is None:
                        raise Invalid("pane master not found")
                    # s.pid is strace; the client is its child
                    client = int(Path(f"/proc/{s.pid}/task/{s.pid}/children").read_text().split()[0])
                    client_socks = set()
                    for e in Path(f"/proc/{client}/fd").iterdir():
                        try:
                            if os.readlink(e).startswith("socket:"):
                                client_socks.add(int(e.name))
                        except OSError:
                            pass
                    time.sleep(0.5)
                    server_tids = {int(x.name) for x in Path(f"/proc/{server}/task").iterdir()}
                    client_tids = {int(x.name) for x in Path(f"/proc/{client}/task").iterdir()}
                    body = filler(size) + b"END."
                    t0 = time.time()
                    s.paste(body)
                    deadline = time.monotonic() + 10
                    while b"END." not in rec_reads(s) and time.monotonic() < deadline:
                        time.sleep(0.05)
                    time.sleep(0.5)
                    calls = [c for c in strace_calls(logf) if c[1] >= t0]
                    pane = [n for pid, _, _, fd, n in calls if pid in server_tids and fd == mfd]
                    sock = [n for pid, _, _, fd, n in calls if pid in client_tids and fd in client_socks]
                    got = rec_reads(s)
                    shutil.rmtree(logf.parent, ignore_errors=True)
                    print(f"{binary:9} paste body {len(body)} bytes run {run + 1}: client socket writes {sock};"
                          f" server writes to the pane master {pane};"
                          f" pane read {len(got)} bytes, opener {got.startswith(OPEN)}, closer {got.endswith(CLOSE)}",
                          flush=True)
                except Invalid as e:
                    print(f"{binary} size {size}: invalid: {e}")
                finally:
                    if s:
                        s.close()


def probe_held(args):
    """A command pane that ran once and exited (held), or one waiting for its first run."""
    for binary in args.bins.split(","):
        for suspended in (False, True):
            for what, data in (("CR", b"\r"), ("space", b" "), ("LF", b"\n"), ("^C", b"\x03")):
                for run in range(args.runs):
                    s = None
                    try:
                        tmp = Path(tempfile.mkdtemp(prefix="zjh"))
                        log = tmp / "held.log"
                        layout = ("layout {\n    pane command=\"sh\"" + (" start_suspended=true" if suspended else "")
                                  + f" {{\n        args \"-c\" \"echo RAN >> {log}\"\n    }}\n}}\n")
                        s = Session(binary, "shell", layout=layout)
                        s.start()
                        deadline = time.monotonic() + 20
                        want = 0 if suspended else 1
                        while (log.read_text().count("RAN") if log.exists() else 0) < want:
                            if time.monotonic() > deadline:
                                raise Invalid("command never ran")
                            time.sleep(0.05)
                        time.sleep(1.0)
                        before = log.read_text().count("RAN") if log.exists() else 0
                        s.paste(data)
                        time.sleep(1.5)
                        after = log.read_text().count("RAN") if log.exists() else 0
                        alive = os.waitpid(s.pid, os.WNOHANG)[0] == 0
                        logs = list((s.root / "t").rglob("*.log"))
                        refused = any("its command is not running" in p.read_text(errors="replace") for p in logs)
                        print(f"{binary:9} {'waiting for first run' if suspended else 'exited, held':22}"
                              f" paste {what:5} run {run + 1}: command ran {before} -> {after} times;"
                              f" client {'running' if alive else 'exited'}; refusal logged {refused}", flush=True)
                        shutil.rmtree(tmp, ignore_errors=True)
                    except Invalid as e:
                        print(f"{binary} held {what} run {run + 1}: invalid: {e}")
                    finally:
                        if s:
                            s.close()


# -- shell rows ------------------------------------------------------------------------------------

def shell_rows(args):
    rows = []
    for binary in args.bins.split(","):
        for shell in args.shells.split(","):
            def add(label, **kw):
                rows.append({"bin": binary, "shell": shell, "label": f"{binary} {shell} {label}", **kw})
            for set_ in args.sets.split(","):
                if set_ == "prompt":
                    for c in (["C", "Q", "Z"] if shell == "bash" else ["C"]):
                        add(f"prompt, no guard, {c} at byte 100 of 164", kind="prompt", control=c, pos=100, total=164)
                    for total in (16064, 64064):
                        add(f"prompt, no guard, C at byte 100 of {total}", kind="prompt", control="C", pos=100, total=total)
                elif set_ == "cat":
                    for c in ("C", "Q", "Z"):
                        add(f"cat, no guard, {c}", kind="cat", control=c)
                elif set_ == "catlarge":
                    for fill in (16000, 24000, 32000, 64000):
                        add(f"cat, guard+discard, C then {fill} filler", kind="cat", control="C", fill=fill,
                            guard=True, discard=True)
                elif set_ == "eof":
                    add("cat, no guard, ^D at line start", kind="cat-eof", control="D")
                elif set_ == "remap":
                    add("cat, no guard, stty intr ^G, paste ^G", kind="cat", control="G", rc=["stty intr '^G'"],
                        end_key=b"\x04")  # typed ^D ends cat: ^C no longer interrupts, and zellij takes Ctrl+G
                    add("cat, no guard, stty intr %, paste %", kind="cat", control="pct", rc=["stty intr %"])
                elif set_ == "cmdend":
                    for off in [int(x) for x in args.offsets.split(",")]:
                        add(f"sleep 0.2 ends, paste without controls at +{off} ms", kind="cmdend", control=None,
                            offset=off)
                elif set_ == "cmdendC":
                    for off in [int(x) for x in args.offsets.split(",")]:
                        add(f"sleep 0.2 ends, guard+discard, paste with ^C at +{off} ms", kind="cmdend",
                            control="C", offset=off, guard=True, discard=True)
                elif set_ == "unframed":
                    add("cat, no guard, C, host sends no paste markers", kind="cat", control="C", framed=False)
                elif set_ == "control":  # plain paste, no control: what a shell does with it at the prompt
                    add("prompt, no guard, no control", kind="prompt", control=None, pos=100, total=164)
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("probe", choices=["shell", "inventory", "stale", "writes", "held"])
    ap.add_argument("--bins", default="fork")
    ap.add_argument("--shells", default="bash,zsh")
    ap.add_argument("--sets", default="prompt,cat")
    ap.add_argument("--runs", type=int, default=10)
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--offsets", default="0,2,4,6,10,20,30")
    ap.add_argument("--delays", default="-2,-1,-0.5,0,0.25,0.5,1,2,4,8")
    ap.add_argument("--sessions", type=int, default=2)
    ap.add_argument("--sizes", default="100,64000")
    ap.add_argument("--out", default=str(Path(tempfile.gettempdir()) / "results.jsonl"))
    ap.add_argument("--keep-dump", action="store_true")
    ap.add_argument("--accept-log", action="store_true")
    ap.add_argument("--verbose", action="store_true")
    args = ap.parse_args()
    print(f"loadavg at start: {Path('/proc/loadavg').read_text().strip()}", flush=True)
    for b in args.bins.split(","):
        executable = os.environ.get(f"PASTE_ZELLIJ_{b.upper()}")
        if not executable:
            ap.error(f"set PASTE_ZELLIJ_{b.upper()} to the {b} binary")
        BINS[b] = str(Path(executable).resolve(strict=True))
        v = subprocess.run([BINS[b], "--version"], capture_output=True, text=True).stdout.strip()
        print(f"{b}: {BINS[b]} ({v})")
    exit_status = 0
    if args.probe == "shell":
        with open(args.out, "a") as out:
            results = run_rows(args, shell_rows(args), out)
        if any("invalid" in trial for _, trials in results for trial in trials):
            exit_status = 1
    elif args.probe == "inventory":
        probe_inventory(args)
    elif args.probe == "stale":
        probe_stale(args)
    elif args.probe == "writes":
        probe_writes(args)
    elif args.probe == "held":
        probe_held(args)
    print(f"loadavg at end: {Path('/proc/loadavg').read_text().strip()}", flush=True)
    return exit_status


if __name__ == "__main__":
    raise SystemExit(main())
