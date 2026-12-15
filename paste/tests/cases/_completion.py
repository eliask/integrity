"""Drivers for the completion case: one multiplexer, its panes, and its paste command.

Each pane runs a small sh recorder: raw tty, bracketed paste on, then `cat` (or `dd` for a fixed
byte count) into NAME.bin in the session directory. A stalled recorder waits for NAME.go before it
reads, so input queues in the multiplexer. Paste bodies are printable ASCII,
<NAME> NAME. NAME. ... </NAME>, so every received byte can be traced to its paste.
"""

from array import array
import fcntl
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import termios
import time

LIMIT = 10 * 1024 * 1024   # Zellij's pending input per pane; the fork admits the same per pane
FILL = LIMIT - 64 * 1024   # input queued ahead of the measured paste
SIZE = 120 * 1024          # one CLI paste, under Linux's 128 KiB limit for one argument
READ = 32 * 1024           # what the exiting reader takes before it exits
KEYS_SIZE = 12000          # tmux refuses a command over 16 KiB with "command too long"
KEYS_READ = 4096
CLI_TIMEOUT = 15
LOSS_QUIET = 10.0          # seconds a short stream must stay unchanged to count as final
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"


class Invalid(Exception):
    pass


def default_signals():
    """A harness started in the background ignores SIGINT and SIGQUIT; panes would inherit that."""
    for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
        signal.signal(sig, signal.SIG_DFL)


def body(name, size):
    head, tail, unit = f"<{name}>".encode(), f"</{name}>".encode(), f"{name}.".encode()
    n = size - len(head) - len(tail)
    return head + (unit * (n // len(unit) + 1))[:n] + tail


TOKEN = re.compile(rb"\x1b\[20[01]~|</(\w{4})>|<(\w{4})>|(\w{4})\.")


def received(stream, sent):
    """For each paste in sent ({name: body}): `copies`, how often its exact bytes occur in stream;
    `complete`, whether they occur exactly once; and `received`, how many bytes its tags account
    for, which shows how much of a cut paste arrived (a cut unit counts for the paste it is in)."""
    got = {name: {"bytes": 0} for name in sent}
    current, pos = None, 0
    for match in TOKEN.finditer(stream):
        if current is not None:
            got[current]["bytes"] += match.start() - pos
        pos = match.end()
        if match.group().startswith(b"\x1b"):
            current = None
            continue
        name = (match.group(1) or match.group(2) or match.group(3)).decode()
        if name not in got:
            current = None
            continue
        current = name
        got[name]["bytes"] += len(match.group())
        if match.group(1) is not None:
            current = None
    if current is not None:
        got[current]["bytes"] += len(stream) - pos
    return {name: {"expected": len(data), "received": got[name]["bytes"], "copies": stream.count(data),
                   "complete": stream.count(data) == 1}
            for name, data in sent.items()}


def recorder(directory, name, stall=False, read=0):
    """Write NAME.sh: a raw-mode recorder that logs its tty name, optionally waits for NAME.go,
    then records all input (cat) or exactly `read` bytes (dd) and exits."""
    lines = ["#!/bin/sh", f"D={shlex.quote(str(directory))}", f'tty > "$D/{name}.tty"', "stty raw -echo",
             r"printf '\033[?2004h'", f': > "$D/{name}.ready"']
    if stall:
        lines.append(f'while [ ! -e "$D/{name}.go" ]; do sleep 0.01; done')
    if read:
        lines.append(f'dd of="$D/{name}.bin" bs={read} count=1 iflag=fullblock 2>/dev/null; : > "$D/{name}.done"')
    else:
        lines.append(f'exec cat > "$D/{name}.bin"')
    return script(directory, name, lines)


def exiting(directory, name):
    """NAME.sh: counts its runs, waits for NAME.go, then exits, so the pane ends up dead or held."""
    lines = ["#!/bin/sh", f"D={shlex.quote(str(directory))}", f'echo ran >> "$D/{name}.runs"',
             f'while [ ! -e "$D/{name}.go" ]; do sleep 0.01; done']
    return script(directory, name, lines)


def script(directory, name, lines):
    path = directory / f"{name}.sh"
    path.write_text("\n".join(lines) + "\n")
    path.chmod(0o755)
    return path


def wait_for(predicate, reason, timeout=20.0):
    deadline = time.monotonic() + timeout
    while not (value := predicate()):
        if time.monotonic() > deadline:
            raise Invalid(reason)
        time.sleep(0.02)
    return value


def settled(path, quiet=1.5, limit=90.0, expect=0):
    """The file's content once it has stopped growing for `quiet` seconds. Content shorter than
    `expect` bytes must stay unchanged for LOSS_QUIET seconds instead: on a loaded host a reader can
    pause for longer than `quiet`, and a pause is not a loss."""
    deadline = time.monotonic() + limit
    last, since = -1, time.monotonic()
    while True:
        size = path.stat().st_size if path.exists() else 0
        if size != last:
            last, since = size, time.monotonic()
        elif time.monotonic() - since >= (quiet if size >= expect else max(quiet, LOSS_QUIET)):
            return path.read_bytes() if path.exists() else b""
        if time.monotonic() > deadline:
            raise Invalid(f"{path.name} still growing after {limit} s")
        time.sleep(0.05)


def pending_input(directory, name):
    """Bytes waiting in the pane tty's input buffer (at most one N_TTY buffer, 4095 bytes)."""
    count = array("i", [0])
    fd = os.open((directory / f"{name}.tty").read_text().strip(), os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        fcntl.ioctl(fd, termios.FIONREAD, count)
    finally:
        os.close(fd)
    return count[0]


def queued(directory, name):
    """Wait until a stalled pane's tty is full, so the rest of a large paste is queued upstream."""
    wait_for(lambda: pending_input(directory, name) >= 4000, f"{name} received no queued input")
    time.sleep(0.5)


def outcome(result):
    if isinstance(result, subprocess.TimeoutExpired):
        return {"status": "timeout", "stderr": ""}
    text = (result.stderr or b"").decode(errors="replace").strip()
    return {"status": result.returncode, "stderr": text[-300:]}


def isolated(directory):
    """An environment whose HOME, XDG directories and TMPDIR all lie under directory."""
    env = {"HOME": str(directory), "PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8",
           "TERM": "xterm-256color", "SHELL": "/bin/sh", "TMPDIR": str(directory)}
    for name in ("CONFIG", "DATA", "CACHE", "STATE", "RUNTIME"):
        path = directory / f"xdg-{name.lower()}"
        path.mkdir(mode=0o700, exist_ok=True)
        env[f"XDG_{name}_HOME" if name != "RUNTIME" else "XDG_RUNTIME_DIR"] = str(path)
    return env


def pane_script(directory, name, kind, read):
    """The script for one pane: a reader, a stalled reader, a partial reader that takes `read`
    bytes and exits, or a pane whose command exits (dead)."""
    if kind == "dead":
        return exiting(directory, name)
    return recorder(directory, name, stall=kind == "stalled", read=read if kind == "partial" else 0)


def started(directory, panes):
    for name, kind in panes:
        sign = directory / f"{name}.runs" if kind == "dead" else directory / f"{name}.ready"
        wait_for(sign.exists, f"pane {name} did not start")


class Zellij:
    """A zj.Session whose panes run the scripts above, side by side. A stalled pane has the focus,
    so a host paste fills it; a partial reader is the default shell pane, so its pane closes when
    it exits; the others are command panes, which Zellij holds when their command exits."""

    missing = "terminal_99"

    def __init__(self, zj, binary):
        self.session = zj.Session(binary, "shell")
        self.dir = self.session.home

    def open(self, panes, read=READ):
        declared = []
        for name, kind in panes:
            path = pane_script(self.dir, name, kind, read)
            if kind == "partial":
                (self.dir / "sh").write_text(path.read_text())
                declared.append(f'pane name="{name}"')
            else:
                declared.append(f'pane name="{name}" command="{path}"' + (" focus=true" if kind == "stalled" else ""))
        (self.dir / "layout.kdl").write_text(
            'layout {\n pane split_direction="vertical" {\n' + "".join(f"  {d}\n" for d in declared) + " }\n}\n")
        self.session.start()
        started(self.dir, panes)
        for name, kind in panes:
            if kind == "dead":
                (self.dir / f"{name}.go").touch()
                wait_for(lambda: self.panes().get(name, {}).get("EXITED") == "true", f"pane {name} was not held")
        ids = self.panes()
        return {name: ids[name]["PANE_ID"] for name, _ in panes}

    def cli(self, *argv):
        try:
            return self.session.cli(*argv, timeout=CLI_TIMEOUT)
        except subprocess.TimeoutExpired as error:
            return error

    def paste(self, entry, target, data):
        return self.cli("action", "paste", *(("--pane-id", target) if target else ()), data.decode())

    def fill(self, target, data):
        """Queue data for the focused stalled pane as one host paste; a host paste has no status."""
        self.session.paste(data)

    def require(self, *argv):
        result = self.cli(*argv)
        if isinstance(result, subprocess.TimeoutExpired) or result.returncode != 0:
            raise Invalid(f"zellij {' '.join(argv[:2])} failed: {outcome(result)}")
        return result.stdout.decode(errors="replace")

    def panes(self):
        rows = [line.split() for line in self.require("action", "list-panes", "-s").splitlines() if line.strip()]
        head = rows[0]
        return {row[2]: dict(zip(head, row)) for row in rows[1:] if len(row) == len(head)}

    def alive(self):
        """Whether the attached client is still running (or has not started)."""
        try:
            return self.session.pid is None or os.waitpid(self.session.pid, os.WNOHANG)[0] == 0
        except ChildProcessError:
            return False

    def close(self):
        self.session.close()


class Mux:
    """tmux or screen, isolated; each pane is a window of its own."""

    def open(self, panes, read=READ):
        targets = {}
        for name, kind in panes:
            targets[name] = self.window(pane_script(self.dir, name, kind, read), dead=kind == "dead")
        started(self.dir, panes)
        for name, kind in panes:
            if kind == "dead":
                (self.dir / f"{name}.go").touch()
                wait_for(lambda: self.dead(targets[name]), f"pane {name} did not die")
        return targets

    def fill(self, target, data):
        return self.paste("native", target, data)

    def run(self, *argv):
        try:
            return subprocess.run([*self.base, *argv], env=self.env, cwd=self.dir, capture_output=True,
                                  timeout=CLI_TIMEOUT, preexec_fn=default_signals)
        except subprocess.TimeoutExpired as error:
            return error

    def require(self, *argv):
        result = self.run(*argv)
        if isinstance(result, subprocess.TimeoutExpired) or result.returncode != 0:
            raise Invalid(f"{Path(self.base[0]).name} {' '.join(argv[:2])} failed: {outcome(result)}")
        return result.stdout.decode().strip()


class Tmux(Mux):
    missing = "%99"

    def __init__(self, work):
        self.dir = work / "tmux"
        self.dir.mkdir()
        self.base = [shutil.which("tmux"), "-S", str(self.dir / "socket"), "-f", "/dev/null"]
        self.env = {**isolated(self.dir), "TMUX_TMPDIR": str(self.dir)}
        self.started = False

    def window(self, path, dead):
        if not self.started:
            self.started = True
            self.require("new-session", "-d", "-x", "120", "-y", "40", "-s", "c", str(path))
            pane = self.require("display", "-p", "-t", "c", "#{pane_id}")
        else:
            pane = self.require("new-window", "-d", "-P", "-F", "#{pane_id}", "-t", "c", str(path))
        if dead:
            self.require("set-option", "-p", "-t", pane, "remain-on-exit", "on")
        return pane

    def dead(self, pane):
        return self.require("display", "-p", "-t", pane, "#{pane_dead}") == "1"

    def paste(self, entry, target, data):
        if entry == "send-keys":
            return self.run("send-keys", "-t", target, "-l", data.decode())
        file = self.dir / "buffer"
        file.write_bytes(data)
        self.require("load-buffer", "-b", "p", str(file))
        return self.run("paste-buffer", "-p", "-d", "-b", "p", "-t", target)

    def close(self):
        if self.started:
            self.run("kill-server")


class Screen(Mux):
    """screen addresses a window by number; `zombie kr` keeps a window whose command exited."""

    missing = "9"

    def __init__(self, work):
        self.dir = work / "screen"
        self.dir.mkdir()
        (self.dir / "sockets").mkdir(mode=0o700)
        self.base = [shutil.which("screen"), "-S", "c"]
        self.env = {**isolated(self.dir), "SCREENDIR": str(self.dir / "sockets"), "SYSSCREENRC": "/dev/null"}
        self.windows = 0

    def window(self, path, dead):
        number = str(self.windows)
        if self.windows == 0:
            self.require("-c", "/dev/null", "-d", "-m", str(path))
            wait_for(lambda: self.run("-Q", "select", "0").returncode == 0, "screen did not start")
        else:
            if dead:
                self.require("-X", "zombie", "kr")
            self.require("-X", "screen", "-t", path.stem, number, str(path))
        self.windows += 1
        return number

    def dead(self, window):
        # Screen 5 answers a bare -Q windows with nothing; a format string works in 4.09 and 5.
        return f"{window}Z" in self.require("-Q", "windows", "%n%f ").split()

    def paste(self, entry, target, data):
        file = self.dir / "buffer"
        file.write_bytes(data)
        self.require("-X", "readreg", "p", str(file))
        return self.run("-p", target, "-X", "paste", "p")

    def close(self):
        if self.windows:
            self.run("-X", "quit")
