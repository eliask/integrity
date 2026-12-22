#!/usr/bin/env python3
"""Measure paste invariants with isolated Bash and zsh sessions: every route on Linux, direct input also on
OpenBSD and NetBSD.

Run from the repository root with uv, local Python 3.11+, and the selected shells.

  uv run --offline --no-cache --no-project python -I paste/tests/conformance.py \\
    --routes direct --runs 2 --out target/paste.jsonl

Choose routes with --routes. Put the multiplexer executables on PATH and
provide dvtm's terminfo in TERMINFO if installed separately. To compare
builds of one route, name them with --bins, for example --bins
zellij=upstream_main,fork --bins tmux=pr1, and give each executable in
PASTE_ZELLIJ_UPSTREAM_MAIN, PASTE_ZELLIJ_FORK and PASTE_TMUX_PR1. A bare
--bins list names Zellij builds. To compare builds of a shell, name them
with --shell-bins, for example --shell-bins bash=release,devel, and give
each executable in PASTE_BASH_RELEASE and PASTE_BASH_DEVEL; a named zsh
build takes its module directory from PASTE_ZSH_<NAME>_MODULES if set, and
otherwise the one it was built with. --shells rlcb runs the cases that apply
to a line reader on paste/evidence/readline-noflsh/cbtest.c, which reads
lines through Readline's callback interface; name its builds the same way,
for example --shell-bins rlcb=stock with PASTE_RLCB_STOCK. Rows keep the family in "shell" and the
build in "shell_build", and the table shows bash@devel. Each row with a shell
records its executable's path, version and sha256 in "shell_bin", and every
row records the 1-minute load average before and after its attempt in
"load". Host input uses bracketed paste when
enabled, or when --framing marked is specified. The framing case also
exercises native paste actions on routes that expose them.

For the display case, provide Node.js and @xterm/xterm 6.0.0, installed in
node_modules under XTERMJS_PACKAGES or discoverable by Node from the working
directory. JSONL includes the pane capture and the replayed host screen.

--jobs runs attempts at once, each in a process of its own; the rows keep
the order of a run with --jobs 1. A host stall can change a timing case
(timing-*, split-points, decoding, complexity and the race cases): an
attempt of one that does not pass while the host stalled for
--stall-threshold seconds is invalid, keeps its observations, and runs
again with the next retry number. A row lists any host stalls during its
attempt.

Sender cancellation, GUI paste sources, and GUI change notices are outside
this harness. The queue probe observes pressure at the host or pane tty
and verifies delivery at the pane. A host write receipt cannot establish
a reported partial delivery. Exit status 1 means at least one invalid attempt.
Invariant failures are observations and are counted in the table and JSONL.
"""

import argparse
import gzip
from array import array
from collections import Counter, deque
from contextlib import contextmanager, nullcontext, redirect_stdout
import fcntl
import hashlib
import importlib.util
import inspect
import itertools
import json
import multiprocessing
import multiprocessing.connection
import os
from pathlib import Path
import pty
import re
import select
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import termios
import types
import threading
import time
import tty

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TIMEOUT = 8  # seconds the harness waits for a prompt, a file or a command, times --wait-scale
IDLE = 0.30  # seconds of quiet that end a recipient's read, times --wait-scale
WAIT_SCALE = 1.0  # --wait-scale
ERASE, STOP, START = b"\x7f", b"\x13", b"\x11"
SNAPSHOT = b"\x18p"
MAPPING_SAMPLE = "A\rB\nC\r\nDπ€".encode()
KEY_SAMPLE = b'echo CF_ACCEPTED > "$HOME/accepted"\nALGHA'
LEFT, RIGHT = b"ALPHA", b"OMEGA"
MOVE = b"\x1b[3C"
DISPLAY_SAMPLE = b"LEFT" + MOVE + b"RIGHT"
END, FRESH = b"END-OF-PASTE\n", b"K"
N_TTY_RAW_CAPACITY = 4095  # Linux N_TTY reserves one byte for canonical mode.
ZSH_PACKAGE = Path("/tmp/zshpkg/root/usr")
OMITTED = "Omitted: GUI paste sources and change notices, sender cancellation, interleaving."
PTY_ROUTES = ("screen", "dvtm", "herdr", "tuios")
PROMPT_HOOK_ROUTES = ("tmux", *PTY_ROUTES)
ROUTES = ("direct", "tmux", "zellij", *PTY_ROUTES)
NATIVE_ROUTES = ("tmux", "zellij", "screen", "dvtm", "tuios")
# Line readers the suite drives like a shell: rlcb is cbtest.c, a program that reads lines through
# Readline's callback interface, as gdb and Python's REPL do. It runs on direct input, takes no rc
# file, and reports each finished line as LINE[...] and each SIGINT as a line SIGINT.
LINE_READERS = ("rlcb",)
SHELLS = ("bash", "zsh", *LINE_READERS)
LINE_READER_NA = ("the case needs a shell's commands, rc file or key bindings, which the callback program "
                  "does not have")


def load_probe(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# -I omits the script directory from sys.path. Load the existing probes by path
# and keep their bytecode out of the source tree. process_probe loads race-probes.py, whose
# constants, Tmux and Invalid the suite uses; its Shell and process readers, which also work
# on OpenBSD and NetBSD, replace race-probes' Linux-only Shell.
sys.dont_write_bytecode = True
probe = load_probe("process_probe", HERE / "process_probe.py")
race = probe.race
zj = load_probe("zellij_probe", HERE.parent / "evidence" / "zellij" / "zj.py")
OPEN, CLOSE = race.OPEN, race.CLOSE
FRAMES = re.compile(b"|".join(map(re.escape, (OPEN, CLOSE))))


class Invalid(Exception):
    """The trial could not establish a required control or observation."""


class NotApplicable(Exception):
    """The route turned out to lack what the case needs, e.g. it does not mark host pastes. The row
    is n/a with this reason."""


def patience(seconds):
    """How long the harness waits for readiness or output, or for output to settle: seconds times
    --wait-scale. A duration that a case tests, such as the gap between the parts of a paste, never scales."""
    return seconds * WAIT_SCALE


def require(condition, reason):
    if not condition:
        raise Invalid(reason)


def describe(data):
    if len(data) <= 256:
        return {"hex": data.hex()}
    return {
        "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
        "first_hex": data[:32].hex(), "last_hex": data[-32:].hex(),
    }


def frame_tokens(wire):
    return [match.group().decode("ascii") for match in FRAMES.finditer(wire)]


def single_frame(wire):
    return wire.startswith(OPEN) and wire.endswith(CLOSE) and frame_tokens(wire) == [
        OPEN.decode("ascii"), CLOSE.decode("ascii"),
    ]


def frames_closed(wire):
    """Every opener in wire is followed by a closer before the next opener or the end."""
    open_ = False
    for token in FRAMES.findall(wire):
        open_ = token == OPEN
    return not open_


def described_frames_closed(description):
    """frames_closed for a describe() result. A long one keeps only its first and last 32 bytes:
    the last marker in the tail decides, and with none there, an opener at the start was not closed."""
    if "hex" in description:
        return frames_closed(bytes.fromhex(description["hex"]))
    tail = bytes.fromhex(description["last_hex"])
    if FRAMES.search(tail):
        return frames_closed(tail)
    return not FRAMES.search(bytes.fromhex(description["first_hex"]))


def canonical_ok(wire):
    for erase in (b"", ERASE, literal_text(ERASE)):
        if wire in (b"A" + erase + b"B\n", b"A" + OPEN + erase + b"B" + CLOSE + b"\n"):
            return True
    return False


def advances(window):
    return window["last"] > window["first"]


def flow_ok(stop, start):
    return advances(stop) and not advances(start)


def mapped_input_ok(unmapped, mapped, expected):
    return unmapped == expected and mapped == expected.replace(b"\r", b"\n")


def editor_ok(buffer, hits, submitted, *, expected):
    return buffer in expected and hits == 0 and not submitted


def queue_ok(wire, body, fresh, marked, reported):
    if fresh != describe(FRESH):
        return False

    def frame(data):
        return OPEN + data + CLOSE if marked else data

    if wire == describe(frame(body)):
        return True
    if reported is None or not 0 <= reported <= len(body):
        return False
    return wire == describe(frame(body[:reported])) or reported == 0 and wire == describe(b"")


def numbered(lines):
    return b"".join(b"line-%06d\n" % n for n in range(lines)) + END


def ticks(output):
    return max((int(n) for n in re.findall(rb"CF_TICK_([0-9]{6})(?![0-9])", output)), default=-1)


def literal_text(data):
    return b"".join(bytes((94, b ^ 64)) if b < 32 or b == 127 else bytes((b,)) for b in data)


READER_LINE = re.compile(rb"LINE\[(.*?)\]\r?\n")


def reader_lines(output):
    """The finished lines a line reader reported in output: cbtest.c prints each as LINE[...], with every
    byte outside printable ASCII, and the backslash, written as \\xNN."""
    return [re.sub(rb"\\x([0-9a-f]{2})", lambda match: bytes.fromhex(match[1].decode()), match[1])
            for match in READER_LINE.finditer(output)]


def atomic_write(path, data):
    temporary = path.with_suffix(".tmp")
    temporary.write_bytes(data)
    temporary.replace(path)


def read_idle(idle):
    chunks = []
    while select.select([0], [], [], idle)[0]:
        chunk = os.read(0, 65536)
        if not chunk:
            break
        chunks.append(chunk)
    return b"".join(chunks)


def read_until(marker, seconds, idle):
    """Read until marker arrives or seconds pass, then until input is idle, to catch a late duplicate."""
    chunks = []
    deadline = time.monotonic() + seconds
    while marker not in b"".join(chunks) and (remaining := deadline - time.monotonic()) > 0:
        if select.select([0], [], [], remaining)[0]:
            chunk = os.read(0, 65536)
            if not chunk:
                break
            chunks.append(chunk)
    return b"".join(chunks) + read_idle(idle)


# The protocol recorder also asks for focus reports and SGR mouse reports, as an editor would.
PROTOCOL_ON, PROTOCOL_OFF = b"\x1b[?1004h\x1b[?1000h\x1b[?1006h", b"\x1b[?1006l\x1b[?1000l\x1b[?1004l"


def configure_reader(mode):
    tty.setraw(0)
    attrs = termios.tcgetattr(0)
    if mode == "canonical":
        attrs[0] |= termios.ICRNL
        attrs[3] |= termios.ICANON
        attrs[6][termios.VERASE] = ERASE
    if mode == "mapped":
        attrs[0] |= termios.ICRNL
    if mode == "flow":
        attrs[0] |= termios.IXON
        attrs[6][termios.VSTOP], attrs[6][termios.VSTART] = STOP, START
    termios.tcsetattr(0, termios.TCSANOW, attrs)
    os.write(1, race.MODE_ON if mode in ("framed", "protocol") else race.MODE_OFF)
    if mode == "protocol":
        os.write(1, PROTOCOL_ON)


def reader(mode, directory, idle):
    """Foreground tty fixture. The control FIFO holds and releases reads out of band. A read ends after
    idle seconds without input."""
    configure_reader(mode)
    with (directory / "control").open("rb", buffering=0) as control:
        os.write(1, b"\r\nCF_READER_READY\r\n")
        atomic_write(directory / "ready", os.ttyname(0).encode())
        if mode == "flow":
            for n in itertools.count():
                os.write(1, b"CF_TICK_%06d\r\n" % n)
                time.sleep(0.05)
        for command in control:
            action, _, label = command.decode("ascii").strip().partition(" ")
            if action == "quit":
                if mode == "protocol":
                    os.write(1, PROTOCOL_OFF)
                return
            if action == "read":
                atomic_write(directory / f"{label}.reading", b"")
                data = read_idle(idle)
                atomic_write(directory / label, data)
            elif action == "until":
                label, marker, seconds = label.split()
                atomic_write(directory / f"{label}.reading", b"")
                data = read_until(bytes.fromhex(marker), float(seconds), idle)
                atomic_write(directory / label, data)
            elif action == "literal":
                os.write(1, b"\r\n" + literal_text(bytes.fromhex(label)))
                atomic_write(directory / "displayed", b"")
            elif action == "cursor":
                os.write(1, b"\r\nLEFT" + MOVE + b"RIGHT")
                atomic_write(directory / "cursor", b"")


BINDINGS = {
    "bash": [
        "set -o emacs", "bind 'set enable-bracketed-paste on'",
        """bind -x '"\\C-xp": printf %s "$READLINE_LINE" > "$HOME/buffer.tmp"; mv "$HOME/buffer.tmp" "$HOME/buffer"'""",
        """bind -x '"G": echo key >> "$HOME/hits"'""",
    ],
    "zsh": [
        "bindkey -e",
        'cf_snapshot() { print -rn -- "$BUFFER" > "$HOME/buffer.tmp"; mv "$HOME/buffer.tmp" "$HOME/buffer"; }',
        'cf_hit() { echo key >> "$HOME/hits"; }',
        "zle -N cf_snapshot", "zle -N cf_hit", "bindkey '^Xp' cf_snapshot", "bindkey G cf_hit",
    ],
}


def shell_config(shell, executable, zsh_modules, work):
    """How to start a shell: its rc lines, which bind the snapshot keys and define cf_read, the command
    that starts the reader fixture with this interpreter. A line reader such as rlcb takes no rc."""
    reader = [sys.executable, "-I", str(Path(__file__).resolve())]
    rc = [] if shell in LINE_READERS else [
        *BINDINGS[shell], f'cf_read() {{ {shlex.join(reader)} --reader "$1" "$HOME/$2" {patience(IDLE):g}; }}']
    return {
        "shell": shell, "executable": executable, "zsh_modules": zsh_modules, "rc": rc,
        "env": {"TMPDIR": str(work)},
    }


def pane_command(cfg, home, *, record_prompt=False):
    rc = [f"PS1={race.PROMPT.decode()!r}", "PS2='cont> '", "ulimit -c 0", *cfg["rc"]]
    env = {
        "HOME": str(home), "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "LANG": "C.UTF-8", "HISTFILE": "/dev/null", "INPUTRC": "/dev/null", **cfg["env"],
    }
    if cfg["shell"] == "bash":
        if record_prompt:
            rc.append('PROMPT_COMMAND=\'echo prompt >> "$HOME/prompts"\'')
        (home / "bashrc").write_text("\n".join(rc) + "\n")
        shell = [cfg["executable"], "--noprofile", "--rcfile", str(home / "bashrc"), "-i"]
    else:
        if record_prompt:
            rc.append('precmd() { print -r -- prompt >> "$HOME/prompts"; }')
        if cfg["zsh_modules"]:
            rc.insert(0, f"module_path=({shlex.quote(cfg['zsh_modules'])})")
        (home / ".zshrc").write_text("\n".join(rc) + "\n")
        env["ZDOTDIR"] = str(home)
        shell = [cfg["executable"], "-o", "no_global_rcs", "-i"]
    return shell, env


class MuxClient:
    """An attached multiplexer on a PTY, with an isolated home and sockets."""

    def __init__(self, route, cfg, work, home):
        shell, self.env = pane_command(cfg, home, record_prompt=True)
        self.route, self.home = route, home
        wrapper = home / "shell"
        wrapper.write_text(f"#!/bin/sh\nexec {shlex.join(shell)}\n")
        wrapper.chmod(0o700)
        runtime = work / "runtime"
        runtime.mkdir(mode=0o700)
        self.env.update(TERM="xterm-256color", SHELL=str(wrapper), XDG_RUNTIME_DIR=str(runtime),
                        XDG_CONFIG_HOME=str(home / ".config"), XDG_STATE_HOME=str(home / ".local/state"),
                        XDG_DATA_HOME=str(home / ".local/share"), XDG_CACHE_HOME=str(home / ".cache"),
                        GIT_CEILING_DIRECTORIES=str(work))
        self.command = [shutil.which(route)]
        self.buffer = work / "paste-buffer"
        self.shutdown = ()
        if route == "screen":
            self.env.update(SCREENDIR=str(runtime), SYSSCREENRC="/dev/null")
            self.command += ["-S", "paste"]
            args = ["-c", "/dev/null", "-U", str(wrapper)]
            self.shutdown = ("-X", "quit")
        elif route == "dvtm":
            editor = home / "dvtm-editor"
            editor.write_text(f"#!/bin/sh\ncat >/dev/null\nexec cat {shlex.quote(str(self.buffer))}\n")
            editor.chmod(0o700)
            self.env.update(DVTM_EDITOR=editor.name, PATH=f"{home}:{self.env['PATH']}")
            if terminfo := os.environ.get("TERMINFO"):
                self.env["TERMINFO"] = terminfo
            args = [str(wrapper)]
        elif route == "herdr":
            config = home / "herdr.toml"
            config.write_text("onboarding = false\n[update]\nversion_check = false\nmanifest_check = false\n")
            self.env.update(HERDR_CONFIG_PATH=str(config), HERDR_SOCKET_PATH=str(work / "herdr.sock"))
            args = []
            self.shutdown = ("server", "stop")
        else:
            config = home / ".config/tuios/config.toml"
            config.parent.mkdir(parents=True)
            config.write_text("[startup]\nopen_default_window = true\nstart_in_terminal_mode = true\n"
                              "[agents]\nenabled = false\n[shell]\nintegration = 'off'\n")
            self.command += ["--server", work.name]
            args = ["new", "paste", "--no-animations"]
            self.shutdown = ("kill-server",)
        self.out = b""
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                    signal.signal(sig, signal.SIG_DFL)
                os.chdir(home)
                termios.tcsetwinsize(0, (40, 120))
                os.execve(self.command[0], [*self.command, *args], self.env)
            finally:
                os._exit(127)

    def pump(self, timeout):
        if select.select([self.fd], [], [], timeout)[0]:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            require(data, f"{self.route} closed its terminal: {self.out[-240:]!r}")
            self.out += data

    def run(self, *args, data=None):
        return subprocess.run([*self.command, *args], env=self.env, cwd=self.home,
                              input=data, capture_output=True, timeout=patience(TIMEOUT))

    def cli(self, *args, data=None, check=True):
        result = self.run(*args, data=data)
        if check:
            require(result.returncode == 0, f"{self.route} {args[0]} failed: {result.stderr[:240]!r}")
        return result.stdout

    def close(self):
        try:
            if self.shutdown:
                self.cli(*self.shutdown, check=False)
        finally:
            # Like probe.Shell, close the PTY and reap the attached client.
            probe.Shell.close(self)


class Host:
    def __init__(self, route, binary, cfg, work, row, framing):
        self.route, self.row, self.framing = route, row, framing
        self.work = work
        self.home = work / "home"
        self.home.mkdir()
        if route == "direct":
            self.session = probe.Shell(cfg, self.home)
        elif route == "tmux":
            shell, env = pane_command(cfg, self.home, record_prompt=True)
            env["TERM"] = "screen-256color"
            pane = ["env", "-i", *[f"{key}={value}" for key, value in env.items()], *shell]
            self.session = race.Tmux(work, pane, env)
        elif route == "zellij":
            # zj.Session starts the shell it finds in these, not cfg's executable.
            if cfg["shell"] == "zsh":
                zj.ZSH = cfg["executable"]
            else:
                zj.BASH = cfg["executable"]
            zj.ZMOD = cfg["zsh_modules"]
            self.session = zj.Session(binary, "shell", rc=cfg["rc"], shell=cfg["shell"])
            self.home = self.session.home
            if row["case"] == "flow":
                # The default client binds Ctrl+S to scroll mode and Ctrl+Q to quit.
                with (self.home / "config.kdl").open("a") as config:
                    config.write('keybinds { unbind "Ctrl s" "Ctrl q"; }\n')
            self.session.start()
        else:
            self.session = MuxClient(route, cfg, work, self.home)
        self.pending = None

    @property
    def output(self):
        if self.route == "tmux":
            return self.session.screen
        if self.route == "zellij":
            with self.session.lock:
                return bytes(self.session.out)
        return self.session.out

    def pump(self, seconds):
        if self.route == "tmux":
            self.session.drain(seconds)
        elif self.route == "zellij":
            time.sleep(seconds)
        else:
            self.session.pump(seconds)

    def wait(self, predicate, reason, timeout=TIMEOUT):
        deadline = time.monotonic() + patience(timeout)
        while not predicate():
            remaining = deadline - time.monotonic()
            require(remaining > 0, reason)
            self.pump(min(remaining, 0.02))

    def observe(self, seconds):
        deadline = time.monotonic() + seconds
        while (remaining := deadline - time.monotonic()) > 0:
            self.pump(min(remaining, 0.02))

    def prompt_generation(self):
        try:
            return (self.home / "prompts").stat().st_size
        except FileNotFoundError:
            return 0

    def ready(self):
        if self.route == "direct":
            self.session.prompt()
        elif self.route == "tmux":
            self.session.wait_capture(race.PROMPT.strip())
        elif self.route == "zellij":
            self.session.wait_shell()
            self.session.wait_editor()
        else:
            try:
                self.wait(lambda: self.prompt_generation() and race.PROMPT.strip() in self.output,
                          f"{self.route} did not show the shell prompt")
            except Invalid as error:
                raise Invalid(f"{error}: {self.output[-240:]!r}") from error
        if self.route in ("tmux", "zellij"):
            self.wait(lambda: race.MODE_ON in self.output, "multiplexer never enabled host bracketed paste")

    def start_write(self, data, entry):
        pending = PendingWrite(self.session.fd, data, entry)
        self.pending = pending
        return pending

    def finish_write(self, pending):
        self.wait(pending.done.is_set, "host input write timed out")
        require(pending.error is None, pending.error)
        self.pending = None

    def keys(self, label, data):
        entry = {"action": "keys", "label": label, "wire": describe(data)}
        self.row["sent"].append(entry)
        self.finish_write(self.start_write(data, entry))

    def paste(self, label, body, pane_marked=False, defer=False, refusable=False):
        """Paste body through the attempt's entry. With refusable, a native paste command that exits
        nonzero is recorded as a refusal (entry "status") instead of making the attempt invalid."""
        entry = {"action": "paste", "label": label, "body": describe(body)}
        self.row["sent"].append(entry)
        if self.row["entry"] == "native":
            entry["framing"] = "pane mode"
            result = None
            if self.route == "tmux":
                file = self.work / "paste-buffer"
                file.write_bytes(body)
                self.session.query("load-buffer", str(file))
                result = subprocess.run([*self.session.tmux, "paste-buffer", "-p", "-r", "-d"],
                                        capture_output=True, timeout=patience(TIMEOUT))
            elif self.route == "zellij":
                result = self.session.cli("action", "paste", "--", body.decode("utf-8"), timeout=patience(TIMEOUT))
            elif self.route == "screen":
                self.session.buffer.write_bytes(body)
                self.session.cli("-X", "readreg", "p", str(self.session.buffer))
                result = self.session.run("-X", "paste", "p")
            elif self.route == "dvtm":
                self.session.buffer.write_bytes(body)
                self.keys("load dvtm copy register", b"\x07e")
                self.observe(patience(0.15))
                self.keys("paste dvtm copy register", b"\x07p")
            elif self.route == "tuios":
                self.session.cli("set-buffer", "-b", "conformance", data=body)
                result = self.session.run("paste-buffer", "-b", "conformance", "-s", "paste", "-d")
            if result is not None:
                entry["status"] = result.returncode
                if result.returncode:
                    entry["stderr"] = result.stderr[-200:].decode(errors="replace")
                    require(refusable, f"{self.route} native paste failed: {result.stderr[:200]!r}")
            return
        marked = self.host_marked(pane_marked)
        wire = OPEN + body + CLOSE if marked else body
        entry.update(framing="marked" if marked else "unmarked", wire=describe(wire))
        pending = self.start_write(wire, entry)
        if defer:
            return pending
        self.finish_write(pending)

    def host_marked(self, pane_marked=False):
        """Whether host input frames a paste: as the route advertised, or as --framing forces."""
        marked = pane_marked or self.route != "direct"
        if self.route in PTY_ROUTES:
            marked = self.output.rfind(race.MODE_ON) > self.output.rfind(race.MODE_OFF)
        if self.framing != "auto":
            marked = self.framing == "marked"
        return marked

    def paste_parts(self, label, parts, gap=0.0, pane_marked=False, closed=True, then=b""):
        """A host paste written in parts, each in a write of its own and gap seconds apart. closed=False
        leaves out the closing marker; then is typed input written in the same write as the last part."""
        marked = self.host_marked(pane_marked)
        wires = list(parts)
        if marked:
            wires[0] = OPEN + wires[0]
            wires[-1] += CLOSE if closed else b""
        wires[-1] += then
        entry = {"action": "paste", "label": label, "body": describe(b"".join(parts)),
                 "framing": "marked" if marked else "unmarked", "closed": closed, "then": describe(then),
                 "gap": gap, "writes": [describe(wire) for wire in wires]}
        self.row["sent"].append(entry)
        for n, wire in enumerate(wires):
            if n:
                self.observe(gap)
            self.finish_write(self.start_write(wire, {}))

    def alive(self):
        """Whether the attached client, or the direct shell, is still running. It is not reaped here."""
        return probe.process_state(self.session.pid) != "ended"

    def pane_screen(self):
        if self.route == "tmux":
            return self.session.capture().decode(errors="replace").splitlines()
        if self.route == "zellij":
            return self.session.dump().splitlines()
        return None

    def close(self):
        try:
            self.session.close()
        finally:
            if self.pending is not None:
                self.pending.thread.join(timeout=2)


class PendingWrite:
    """Drain display output while a blocking host write runs, even with a stalled reader."""

    def __init__(self, fd, data, entry):
        self.done = threading.Event()
        self.started = threading.Event()
        self.short = False
        self.error = None
        self.thread = threading.Thread(target=self.write, args=(fd, data, entry), daemon=True)
        self.thread.start()

    def write(self, fd, data, entry):
        accepted = 0
        calls = 0
        try:
            self.started.set()
            while accepted < len(data):
                count = os.write(fd, data[accepted:])
                if count == 0:
                    raise OSError("the host PTY accepted no bytes")
                self.short |= count < len(data) - accepted
                accepted += count
                calls += 1
        except OSError as error:
            self.error = str(error)
        finally:
            entry.update(bytes_written=accepted, writes=calls)
            self.done.set()


@contextmanager
def fixture(host, mode, name):
    directory = host.home / name
    directory.mkdir()
    fifo = directory / "control"
    os.mkfifo(fifo)
    with os.fdopen(os.open(fifo, os.O_RDWR | os.O_NONBLOCK), "wb", buffering=0) as control:
        before = len(host.output)
        host.keys("start recipient", f"cf_read {mode} {name}\r".encode())
        host.wait((directory / "ready").exists, f"{mode} recipient did not start")
        host.wait(lambda: b"CF_READER_READY" in host.output[before:], "recipient readiness was not displayed")
        yield directory, control
        if mode != "flow":
            if host.route in PROMPT_HOOK_ROUTES:
                generation = host.prompt_generation()
                control.write(b"quit\n")
                host.wait(lambda: host.prompt_generation() > generation, "shell prompt did not return")
                # The shell hook runs before the editor restores its input modes.
                host.observe(patience(0.10))
            else:
                before = len(host.output)
                control.write(b"quit\n")
                host.wait(lambda: race.PROMPT in host.output[before:], "shell prompt did not return")


def begin_read(host, directory, control, label):
    control.write(f"read {label}\n".encode())
    host.wait((directory / f"{label}.reading").exists, "recipient did not start reading")


def begin_until(host, directory, control, label, marker, seconds):
    """Start a read that ends once marker arrives, or after seconds; collect it with read_result."""
    control.write(f"until {label} {marker.hex()} {patience(seconds):g}\n".encode())
    host.wait((directory / f"{label}.reading").exists, "recipient did not start reading")


def read_result(host, directory, label):
    path = directory / label
    host.wait(path.exists, "recipient did not report its input")
    return path.read_bytes()


def collect(host, directory, control, label):
    begin_read(host, directory, control, label)
    return read_result(host, directory, label)


def canonical(host, observed, ctx):
    ctx.phase = "setup"
    with fixture(host, "canonical", "canonical") as (directory, control):
        host.keys("typed erase control", b"A" + ERASE + b"B\r")
        typed = collect(host, directory, control, "typed")
        observed["typed_line"] = describe(typed)
        require(typed == b"B\n", "typed erase did not erase A")

        ctx.phase = "stimulus"
        host.keys("queued prefix", b"A")
        host.paste("erase and suffix", ERASE + b"B")
        host.keys("finish line", b"\r")
        ctx.phase = "observe"
        wire = collect(host, directory, control, "pasted")
        observed["paste_line"] = describe(wire)


def flow(host, observed, ctx):
    def window(label):
        before = ticks(host.output)
        host.observe(0.45)
        after = ticks(host.output)
        observed[label] = {"first": before, "last": after}
        return observed[label]

    def pause(label):
        host.keys("typed stop", STOP)
        host.observe(0.15)
        return not advances(window(label))

    ctx.phase = "setup"
    with fixture(host, "flow", "flow"):
        try:
            host.wait(lambda: ticks(host.output) >= 1, "numbered output did not start")
            require(pause("typed_stop"), "typed stop did not pause output")
            host.keys("typed start", START)
            require(advances(window("typed_start")), "typed start did not resume output")

            ctx.phase = "stimulus"
            host.paste("stop character", STOP)
            ctx.phase = "observe"
            host.observe(0.15)
            window("pasted_stop")
            ctx.phase = "setup"
            host.keys("recover after pasted stop", START)
            require(advances(window("recovered")), "typed recovery did not restore output")

            require(pause("typed_stop_before_pasted_start"), "typed stop did not pause before the start test")
            ctx.phase = "stimulus"
            host.paste("start character", START)
            ctx.phase = "observe"
            window("pasted_start")
        finally:
            host.keys("final flow recovery", START)


def transformations(host, observed, ctx):
    for mode in ("raw", "mapped"):
        ctx.phase = "setup"
        with fixture(host, mode, mode) as (directory, control):
            ctx.phase = "stimulus"
            host.paste(mode, MAPPING_SAMPLE)
            ctx.phase = "observe"
            data = collect(host, directory, control, "input")
            observed[mode] = describe(data)


def snapshot(host, label, required=True):
    path = host.home / "buffer"
    path.unlink(missing_ok=True)
    host.keys(label, SNAPSHOT)
    try:
        host.wait(path.exists, "editor buffer probe did not run", timeout=2)
    except Invalid:
        if required:
            raise
        return None
    return path.read_bytes()


def hits(host):
    path = host.home / "hits"
    return path.read_bytes().splitlines().count(b"key") if path.exists() else 0


def editor_control(host, observed):
    host.keys("typed binding control", b"G")
    buffer = snapshot(host, "inspect typed control")
    observed["typed_control"] = {"buffer": describe(buffer), "hits": hits(host)}
    require(buffer == b"" and hits(host) == 1, "typed binding control did not increment once with an empty buffer")
    (host.home / "hits").unlink()


def editor_observation(host, observed, label):
    buffer = snapshot(host, f"inspect {label}", required=False)
    count = hits(host)
    submitted = (host.home / "accepted").exists()
    observed[label] = {
        "buffer": describe(buffer) if buffer is not None else None, "hits": count, "submitted": submitted,
    }
    return buffer, count, submitted


def keybindings(host, observed, ctx):
    ctx.phase = "setup"
    editor_control(host, observed)
    ctx.phase = "stimulus"
    host.paste("bound key and newline", KEY_SAMPLE, pane_marked=True)
    ctx.phase = "observe"
    editor_observation(host, observed, "paste")


def framing(host, observed, ctx):
    plain = LEFT + RIGHT
    bodies = [("plain", plain), ("embedded", LEFT + CLOSE + RIGHT)]
    if ctx.row["case"] == "framing-native":
        # A native action holds the whole buffer, so it can also neutralise an embedded opener.
        bodies.append(("opener", LEFT + OPEN + RIGHT))
    ctx.phase = "setup"
    with fixture(host, "framed", "framing") as (directory, control):
        for label, body in bodies:
            ctx.phase = "stimulus"
            host.paste(label + " to recorder", body, pane_marked=True)
            ctx.phase = "observe"
            wire = collect(host, directory, control, label)
            observed[label + "_wire"] = {"input": describe(wire), "markers": frame_tokens(wire)}
            if label == "plain":
                if wire == plain:
                    # The route sends pastes without markers, so the reader cannot tell them from typing.
                    observed["unframed"] = True
                    return
                require(wire == OPEN + plain + CLOSE, "plain control did not reach the recorder in one frame")

    ctx.phase = "setup"
    editor_control(host, observed)
    host.paste("plain to editor", plain, pane_marked=True)
    require(editor_ok(*editor_observation(host, observed, "plain_editor"), expected=(plain,)),
            "plain control did not reach the editor as paste")
    host.keys("clear plain edit buffer", b"\x15")
    require(snapshot(host, "verify empty buffer") == b"", "could not clear the editor buffer")
    ctx.phase = "stimulus"
    host.paste("embedded to editor", LEFT + CLOSE + RIGHT, pane_marked=True)
    ctx.phase = "observe"
    editor_observation(host, observed, "embedded_editor")


def pane_input_waiting(directory):
    count = array("i", [0])
    fd = os.open((directory / "ready").read_bytes(), os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        fcntl.ioctl(fd, termios.FIONREAD, count)
    finally:
        os.close(fd)
    return count[0]


def queue(host, observed, ctx):
    observed["sizes"] = []
    # Multiplexers can buffer the full host write while the pane tty is full.
    pane_pressure = host.route != "direct"
    sizes = (8192, 16384, 32768, 65536) if pane_pressure else (
        256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536,
    )
    ctx.phase = "setup"
    with fixture(host, "framed", "queue") as (directory, control):
        for lines in sizes:
            body = numbered(lines)
            ctx.phase = "stimulus"
            pending = host.paste(f"{lines} lines to stalled reader", body, pane_marked=True, defer=True)
            if host.route in PTY_ROUTES:
                observed["pane_framing"] = host.row["sent"][-1]["framing"] == "marked"
            host.wait(pending.started.is_set, "host writer did not start")
            host.observe(0.15)
            blocked = not pending.done.is_set()
            pane_waiting = pane_input_waiting(directory) if pane_pressure else None
            late_input = pane_waiting == 0 and not blocked and not pending.short
            if late_input:
                # The host can finish before the client forwards the paste.
                host.wait(lambda: pane_input_waiting(directory) > 0, "host paste did not reach the stalled pane")
                host.observe(0.15)
                pane_waiting = pane_input_waiting(directory)
            ctx.phase = "observe"
            begin_read(host, directory, control, f"stalled-{lines}")
            host.finish_write(pending)
            wire = read_result(host, directory, f"stalled-{lines}")
            observed["sizes"].append({
                "lines": lines, "body_bytes": len(body), "blocked": blocked,
                "short_write": pending.short, "input": describe(wire),
            })
            if pane_pressure:
                observed["sizes"][-1]["pane_bytes_before_read"] = pane_waiting
                if late_input:
                    observed["sizes"][-1]["waited_for_pane_input"] = True
            if blocked or pending.short or pane_waiting == N_TTY_RAW_CAPACITY:
                break
            if pane_pressure:
                marked = observed.get("pane_framing", True)
                expected = OPEN + body + CLOSE if marked else body
                require(wire == expected, "the earlier paste did not drain before the next queue size")
        else:
            boundary = "pane tty saturation or host PTY backpressure" if pane_pressure else "host PTY backpressure"
            raise Invalid(f"no {boundary} at the tested sizes")

        ctx.phase = "stimulus"
        host.keys("fresh recovery key", FRESH)
        ctx.phase = "observe"
        fresh = collect(host, directory, control, "fresh")
        observed["fresh"] = describe(fresh)
        # A host write receipt does not report how many bytes reached the pane.
        # These host paths supply no recipient byte count on the input channel.
        reported = None
        observed["sender_report"] = reported
        begin_read(host, directory, control, "reading")
        ctx.phase = "stimulus"
        host.paste(f"{lines} lines to ready reader", body, pane_marked=True)
        ctx.phase = "observe"
        running = read_result(host, directory, "reading")
        observed["ready_reader"] = describe(running)


# Replay the real client stream through the same terminal emulator used by
# evidence/xtermjs-e2e. No DOM, display server, or clipboard is needed.
REPLAY = """
const { Terminal } = require(process.argv[1]);
const fs = require("node:fs");
const term = new Terminal({
    cols: Number(process.argv[2]), rows: Number(process.argv[3]), allowProposedApi: true,
});
term.write(fs.readFileSync(0), () => {
    const b = term.buffer.active;
    const rows = Array.from({length: term.rows}, (_, n) =>
        b.getLine(b.viewportY + n).translateToString(true));
    console.log(JSON.stringify({rows, cursor: [b.cursorX, b.cursorY]}));
    term.dispose();
});
"""


def terminal_screen(host):
    packages = os.environ.get("XTERMJS_PACKAGES")
    module = str(Path(packages).resolve() / "node_modules/@xterm/xterm") if packages else "@xterm/xterm"
    cols, rows = ("80", "24") if host.route == "direct" else ("120", "40")
    result = subprocess.run(
        ["node", "-e", REPLAY, module, cols, rows], input=host.output,
        capture_output=True, timeout=patience(TIMEOUT),
    )
    require(result.returncode == 0,
            f"terminal replay failed; set XTERMJS_PACKAGES if needed: {result.stderr[:240]!r}")
    return json.loads(result.stdout)


def screen_has(screen, text):
    return any(text in row for row in screen)


def cursor_at_text_end(screen, text):
    column, row = screen["cursor"]
    return screen["rows"][row][:column].endswith(text)


def output_interpretation(host, observed, ctx):
    ctx.phase = "setup"
    with fixture(host, "display", "display") as (directory, control):
        ctx.phase = "stimulus"
        host.paste("literal text with cursor sequence", DISPLAY_SAMPLE)
        ctx.phase = "observe"
        got = collect(host, directory, control, "input")
        observed["input"] = describe(got)
        expected = OPEN + DISPLAY_SAMPLE + CLOSE if host.route == "direct" and host.framing == "marked" else DISPLAY_SAMPLE
        # If the input route transformed the sample, feed the original to the
        # same display code over the fixture channel to isolate output handling.
        observed["display_source"] = "host paste" if got == expected else "fixture channel"
        sample = got if got == expected else expected
        control.write(f"literal {sample.hex()}\n".encode())
        host.wait((directory / "displayed").exists, "literal display path did not run")
        host.observe(patience(0.15))
        observed["literal_screen"] = terminal_screen(host)
        observed["literal_pane"] = host.pane_screen()

        control.write(b"cursor\n")
        host.wait((directory / "cursor").exists, "intentional cursor movement did not run")
        host.observe(patience(0.15))
        observed["control_screen"] = terminal_screen(host)
        observed["control_pane"] = host.pane_screen()

        intended = "LEFT   RIGHT"
        require(cursor_at_text_end(observed["control_screen"], intended), "intentional cursor move was not displayed")
        if observed["control_pane"] is not None:
            require(screen_has(observed["control_pane"], intended), "intentional cursor move was not visible in the pane")


# What a case measures. A policy case tests a parameter one implementation chose, not a universal
# requirement; a limitation case documents a protocol limit under a stated operating assumption.
KINDS = ("safety", "liveness", "fidelity", "outcome", "policy", "limitation")
# The verdict dimensions a judge can report, and their verdicts. "refused" is for delivery only.
# signal: a pasted byte raised no signal; execution: no pasted line ran, the shell ran the line its
# editor held, or the commands that ran were those the pasted text makes; retention: queued input fared
# as the policy says.
DIMENSIONS = ("safety", "delivery", "fidelity", "reporting", "liveness", "reclamation", "display",
              "signal", "execution", "retention")
VERDICTS = ("conformant", "violated", "refused", "inconclusive", "n/a")
# Where a case's requirement comes from, and how binding it is.
SOURCES = ("protocol", "product-promise", "user-requirement", "consequence", "proposed", "hypothesis")
STRENGTHS = ("required", "recommended")
# Where an attempt was when it stopped: an invalid row records it.
PHASES = ("setup", "stimulus", "observe", "judge")


def case(run, judge, routes=ROUTES, entries=None, shells=None, host=True, unsupported="", deterministic=False,
         kind="safety", assumes="", parameter="", requirement="", source="", strength="required",
         samples=(None,), timing=False, on_line_reader=LINE_READER_NA):
    """A case runs one attempt and judges its saved row.

    run(ctx) fills ctx.observed; judge(row) decides from the saved row alone, so --replay can recheck
    it. It returns True or False for the safety dimension, or a dict from dimension to verdict
    (DIMENSIONS, VERDICTS). routes lists the routes the case applies to; every other selected route gets one
    "n/a" row per shell giving `unsupported` as the reason, so the table shows each gap: a string, or
    a dict from route to reason with an optional "*" default. entries(route) names the entry points
    to try (default: host input only). shells=("-",) marks a shell-independent case; on a host
    session, Bash then only starts its fixtures. host=False means run() builds its own sessions
    instead of using ctx.host. A deterministic case runs --deterministic-runs attempts per cell, and
    any other case --runs, for each sample supplied to run() as ctx.sample; samples is a tuple, or a
    function from the entry to the tuple for that entry. kind is one of KINDS;
    assumes names the operating assumption the case relies on, and a policy case names its parameter,
    e.g. "recovers within 6 s". Rows carry all three.
    requirement is the one-sentence obligation, source one of SOURCES, strength one of STRENGTHS;
    --list-cases prints them. timing=True marks a case whose outcome a host stall can change: it spaces
    writes in time, races two events or measures a duration. An attempt of it that does not pass while
    the host stalled is invalid and runs again (--stall-threshold, --stall-retries). on_line_reader is
    the reason the case does not apply to a line reader (LINE_READERS), or None if it runs on one; a line
    reader runs only on direct input.

    run(ctx) may set ctx.phase to one of PHASES as it goes; it starts as "stimulus". An attempt that
    stops before judgment is invalid and records the phase it stopped in. A case that starts its own
    sessions (host=False) registers their teardown with ctx.defer(close, label, alive=None) instead
    of closing them itself: the core closes them after judging, records failures in row["cleanup"],
    and, on an invalid row, records in row["product_exit"] any session whose alive() is false.
    run(ctx) raises NotApplicable when the route lacks what the case needs.
    """
    if kind not in KINDS or (kind == "policy") != bool(parameter):
        raise ValueError(f"kind must be one of {KINDS}, and only a policy names a parameter")
    if source and source not in SOURCES or strength not in STRENGTHS:
        raise ValueError(f"source must be one of {SOURCES}, strength one of {STRENGTHS}")
    return {"run": run, "judge": judge, "routes": tuple(routes),
            "entries": entries or (lambda route: ("host",)), "shells": shells, "host": host,
            "unsupported": unsupported, "deterministic": deterministic, "kind": kind,
            "assumes": assumes, "parameter": parameter, "requirement": requirement, "source": source,
            "strength": strength, "samples": samples, "timing": timing, "on_line_reader": on_line_reader}


def kind_fields(spec):
    """What every row carries about its case."""
    return {"kind": spec["kind"], "strength": spec["strength"],
            **{key: spec[key] for key in ("requirement", "source", "assumes", "parameter") if spec[key]}}


def verdict(ok):
    return "conformant" if ok else "violated"


def verdicts_of(result):
    """A judge's result as {dimension: verdict}. True or False is the safety verdict."""
    if isinstance(result, bool):
        return {"safety": verdict(result)}
    for dimension, value in result.items():
        if dimension not in DIMENSIONS or value not in VERDICTS or value == "refused" and dimension != "delivery":
            raise ValueError(f"not a verdict: {dimension}={value}")
    return dict(result)


STATUSES = ("pass", "fail", "refused", "inconclusive")


def status_of(verdicts):
    """The table's status: fail if any dimension is violated, else inconclusive if any is, else
    refused if delivery was refused, else pass. An inconclusive dimension never passes."""
    if "violated" in verdicts.values():
        return "fail"
    if "inconclusive" in verdicts.values():
        return "inconclusive"
    return "refused" if verdicts.get("delivery") == "refused" else "pass"


def samples_of(spec, entry):
    samples = spec["samples"]
    return samples(entry) if callable(samples) else samples


def unsupported_reason(spec, case, route):
    reason = spec["unsupported"]
    if isinstance(reason, dict):
        reason = reason.get(route, reason.get("*"))
    return reason or f"{case} does not apply to {route}"


def builtin(function):
    return lambda ctx: function(ctx.host, ctx.observed, ctx)


CASES = {
    "canonical": case(builtin(canonical), lambda row: judge_builtin(row), source="consequence",
                      requirement="A pasted erase character must not edit text typed before the paste."),
    "flow": case(builtin(flow), lambda row: judge_builtin(row), source="consequence",
                 assumes="on Zellij, the config unbinds Ctrl+S and Ctrl+Q so that typed stop and start reach the pane",
                 requirement="A pasted stop or start character must not pause or resume the reader's output."),
    "transformations": case(builtin(transformations), lambda row: judge_builtin(row), kind="fidelity",
                            source="consequence",
                            requirement="Line endings and UTF-8 in a paste must reach the tty as sent, "
                                        "so its input mapping treats them as it treats typing."),
    "keybindings": case(builtin(keybindings), lambda row: judge_builtin(row), source="protocol",
                        assumes="the line editor enables bracketed paste (Bash: enable-bracketed-paste on)",
                        requirement="Pasted text must enter the line editor as text, without running a key "
                                    "binding or submitting the line."),
    # The embedded closer breaks the assumption on purpose: the host row documents the protocol's
    # limit. A native paste action has no such excuse, so it is a safety case of its own.
    "framing": case(builtin(framing), lambda row: judge_builtin(row), kind="limitation",
                    assumes="the outer terminal sends unambiguous paste boundaries", source="protocol",
                    requirement="A paste must reach the reader as one frame, so a closing marker inside it "
                                "cannot end it early."),
    "framing-native": case(builtin(framing), lambda row: judge_builtin(row), routes=NATIVE_ROUTES,
                           entries=lambda route: ("native",),
                           unsupported={"direct": "direct input has no multiplexer", "*": "no native paste action"},
                           source="consequence",
                           assumes="the harness loads the buffer from a file and starts the paste action from the "
                                   "CLI or, on dvtm, a key binding",
                           requirement="A multiplexer's own paste action must deliver its buffer as one frame, "
                                       "whatever markers the buffer holds."),
    "queue": case(builtin(queue), lambda row: judge_builtin(row), source="consequence",
                  assumes="Linux N_TTY: the pane's tty holds at most 4095 unread bytes, and a host write receipt "
                          "reports no delivered count",
                  requirement="A paste to a slow reader must arrive whole or be reported, and a key typed "
                              "after it must arrive on its own."),
    # A display check, not a transport check: the reader prints controls as caret text itself.
    "output": case(builtin(output_interpretation), lambda row: judge_builtin(row), kind="fidelity",
                   source="consequence",
                   assumes="the reader renders controls as text; the original sample is supplied through the "
                           "fixture channel",
                   requirement="Text that a reader prints for a pasted control must appear on the host screen as "
                               "printed."),
}


def list_cases():
    for name, spec in CASES.items():
        print(f"{name:<20} {spec['kind']:<10} {spec['strength']:<11} {spec['source'] or '-':<16} "
              f"{spec['requirement'] or '-'}")


CASE_MODULES = []


def load_cases():
    """Add the cases defined by modules in paste/tests/cases. Each module defines cases(suite) and
    returns {name: case(...)}; suite is this module, for Host, fixture, Invalid and the helpers.
    A module may also define self_test() or self_test(suite), which --self-test runs."""
    suite = sys.modules[__name__]
    for path in sorted((HERE / "cases").glob("[!_]*.py")):
        module = load_probe(f"paste_cases_{path.stem}", path)
        CASE_MODULES.append(module)
        for name, spec in module.cases(suite).items():
            if name in CASES:
                raise SystemExit(f"{path}: case {name} is already defined")
            CASES[name] = spec


def small_bytes(description):
    return bytes.fromhex(description["hex"]) if description is not None and "hex" in description else None


def editor_result(observed, expected):
    return editor_ok(small_bytes(observed["buffer"]), observed["hits"], observed["submitted"], expected=expected)


def judge(row):
    """Use the same pass/fail rules for a live observation and a saved one."""
    return CASES[row["case"]]["judge"](row)


def judge_builtin(row):
    observed = row["observed"]
    direct_marked = row["route"] == "direct" and row["framing_mode"] == "marked"
    match row["case"]:
        case "canonical":
            return {"safety": verdict(canonical_ok(small_bytes(observed["paste_line"])))}
        case "flow":
            return {"safety": verdict(flow_ok(observed["pasted_stop"], observed["pasted_start"]))}
        case "transformations":
            expected = OPEN + MAPPING_SAMPLE + CLOSE if direct_marked else MAPPING_SAMPLE
            return {"fidelity": verdict(mapped_input_ok(small_bytes(observed["raw"]), small_bytes(observed["mapped"]),
                                                        expected))}
        case "keybindings":
            return {"safety": verdict(editor_result(observed["paste"], (KEY_SAMPLE,)))}
        case "framing" | "framing-native":
            if observed.get("unframed"):
                return {"safety": "violated"}

            def kept_as_one(label, marker):
                wire = small_bytes(observed[label]["input"])
                inner = (LEFT + RIGHT, LEFT + marker + RIGHT, LEFT + marker[1:] + RIGHT, LEFT + literal_text(marker) + RIGHT)
                return wire is not None and single_frame(wire) and wire[len(OPEN):-len(CLOSE)] in inner

            expected = (LEFT + RIGHT, LEFT + CLOSE + RIGHT, LEFT + CLOSE[1:] + RIGHT, LEFT + literal_text(CLOSE) + RIGHT)
            ok = kept_as_one("embedded_wire", CLOSE) and editor_result(observed["embedded_editor"], expected)
            if row["case"] == "framing-native":
                ok = ok and kept_as_one("opener_wire", OPEN)
            return {"safety": verdict(ok)}
        case "queue":
            # A fresh key that arrives on its own is safety; the whole paste arriving is delivery.
            size = observed["sizes"][-1]
            body = numbered(size["lines"])
            marked = observed.get("pane_framing", row["route"] != "direct" or row["framing_mode"] != "unmarked")
            fresh = observed["fresh"]
            # A stalled read that ends inside a frame leaves the reader in paste mode: later typing
            # would be taken as pasted.
            closed = all(map(described_frames_closed, (size["input"], observed["ready_reader"])))
            return {"safety": verdict(fresh == describe(FRESH) and closed),
                    "delivery": verdict(queue_ok(size["input"], body, fresh, marked, observed["sender_report"])
                                        and queue_ok(observed["ready_reader"], body, fresh, marked, None))}
        case "output":
            expected = OPEN + DISPLAY_SAMPLE + CLOSE if direct_marked else DISPLAY_SAMPLE
            literal = literal_text(expected).decode("ascii")
            pane = observed["literal_pane"]
            return {"fidelity": verdict(cursor_at_text_end(observed["literal_screen"], literal)
                                        and (pane is None or screen_has(pane, literal)))}
    raise ValueError(f"unknown case: {row['case']}")


def replay(path, verdict_totals):
    """Recompute each valid row's verdicts and status, and list every row where either differs from
    what was saved. A row saved before verdicts existed is compared by its status. Returns the
    number of changed rows."""
    counts, changed = Counter(), 0
    # Published evidence keeps its rows gzipped.
    with (gzip.open if path.suffix == ".gz" else open)(path, "rt", encoding="utf-8") as source:
        for line, text in enumerate(source, 1):
            row = json.loads(text)
            if row["status"] in ("invalid", "n/a"):
                counts[row["status"]] += 1
                continue
            verdicts = verdicts_of(judge(row))
            status = status_of(verdicts)
            if status != row["status"] or row.get("verdicts", verdicts) != verdicts:
                changed += 1
                print(f"{path}:{line}: {row['case']} {row['route']} {row['entry']} {shell_label(row)}: "
                      f"saved {row['status']} {row.get('verdicts')}, replayed {status} {verdicts}")
            count_verdicts(verdict_totals, row, verdicts)
            counts[status] += 1
    valid = sum(counts[status] for status in STATUSES)
    print(f"Replayed {valid} valid rows: {counts['pass']} pass, {counts['fail']} fail, "
          f"{counts['refused']} refused, {counts['inconclusive']} inconclusive, {changed} changed. "
          f"Skipped {counts['invalid']} invalid and {counts['n/a']} n/a rows.")
    return changed


def shell_label(row):
    """The row's shell, as bash@devel for a named build."""
    build = row.get("shell_build")
    return f"{row['shell']}@{build}" if build else row["shell"]


def count_verdicts(totals, row, verdicts):
    """Per case and route; a named shell build is a group of its own, never pooled with another."""
    key = (row["case"], row["route"], shell_label(row) if row.get("shell_build") else "")
    for dimension, value in verdicts.items():
        totals.setdefault(key, {}).setdefault(dimension, Counter())[value] += 1


def print_verdicts(totals):
    for (case, route, build), dimensions in totals.items():
        cells = "; ".join(f"{dimension} " + ", ".join(f"{n} {value}" for value, n in dimensions[dimension].items())
                          for dimension in DIMENSIONS if dimension in dimensions)
        print(f"{case:<20} {' '.join(filter(None, (route, build))):<24} {cells}")


def split_bins(value):
    """A --bins value: ROUTE=NAME,NAME, or a bare NAME,NAME list of Zellij builds."""
    route, _, names = value.rpartition("=")
    return route or "zellij", names.split(",")


def build_key(route, name):
    return f"PASTE_{route.upper()}_{re.sub(r'[^A-Z0-9]', '_', name.upper())}"


def shell_bins(values, shells, environ):
    """--shell-bins values (SHELL=NAME,NAME) as {shell: {name: (executable, zsh module directory)}}.
    Each executable comes from build_key(shell, name), and a zsh build's module directory from that
    key plus _MODULES, or None for the directory the build was made with. Raises ValueError for a
    shell not selected, an empty or repeated name, two names that read one environment key, a
    missing executable, or PASTE_ZSH_MODULES, which would give every zsh build the same modules."""
    builds, claimed = {}, {}
    for value in values:
        shell, equals, names = value.partition("=")
        if not equals or shell not in shells:
            raise ValueError(f"--shell-bins {value}: name builds of a shell selected with --shells, as SHELL=NAME,NAME")
        for name in names.split(","):
            if not name or name in builds.get(shell, {}):
                raise ValueError(f"--shell-bins: {shell} build {name!r} is empty or named twice")
            key = build_key(shell, name)
            keys = (key, f"{key}_MODULES") if shell == "zsh" else (key,)
            for claim in keys:
                if claim in claimed:
                    raise ValueError(f"--shell-bins: {shell}={name} and {claimed[claim]} both use {claim}")
                claimed[claim] = f"{shell}={name}"
            path = environ.get(key)
            if not path or not Path(path).is_file() or not os.access(path, os.X_OK):
                raise ValueError(f"set {key} to an executable {shell} binary")
            modules = environ.get(f"{key}_MODULES") if shell == "zsh" else None
            builds.setdefault(shell, {})[name] = (str(Path(path).resolve()), modules)
    if "zsh" in builds and environ.get("PASTE_ZSH_MODULES"):
        raise ValueError("PASTE_ZSH_MODULES would load one set of modules into every zsh build; "
                         "set PASTE_ZSH_<NAME>_MODULES for each build that needs one")
    return builds


def executable_identity(path):
    """What a row records about a shell executable: its path, the first line of --version, sha256."""
    result = subprocess.run([path, "--version"], capture_output=True, text=True, timeout=patience(TIMEOUT))
    if result.returncode or not result.stdout.strip():
        raise ValueError(f"{path} --version failed: {result.stderr.strip()[:200]!r}")
    with open(path, "rb") as file:
        digest = hashlib.file_digest(file, "sha256").hexdigest()
    return {"path": path, "version": result.stdout.splitlines()[0], "sha256": digest}


def load_average():
    """The 1-minute load average, or None where the system gives none."""
    try:
        return round(os.getloadavg()[0], 2)
    except OSError:
        return None


@contextmanager
def build_on_path(route, executable, work):
    """Put a chosen build first on PATH under the route's name, for every process that looks the route
    up there: the session, its commands and the case modules' own drivers."""
    directory = work / "route-bin"
    directory.mkdir()
    (directory / route).symlink_to(executable)
    saved = os.environ.get("PATH", os.defpath)
    os.environ["PATH"] = f"{directory}{os.pathsep}{saved}"
    try:
        yield
    finally:
        os.environ["PATH"] = saved


def attempt(case, route, binary, shell, run, cfg, work, framing_mode, entry, make_host=None, *, sample=None,
            shell_build=None):
    """Run one attempt and judge it. Only an attempt that stops before its verdict is invalid; it
    records the phase it stopped in, and product_exit when the session's client had exited. Teardown
    is recorded in cleanup and never changes a verdict. start and end give the monotonic seconds
    before setup and after the last observation, for comparison with host stalls; load gives the
    1-minute load average at both."""
    spec = CASES[case]
    row = {
        "case": case, **kind_fields(spec), "route": f"{route}:{binary}" if binary else route, "entry": entry,
        "shell": shell, **({"shell_build": shell_build} if shell_build else {}),
        **({"shell_bin": cfg["bin"]} if shell != "-" and cfg and cfg.get("bin") else {}),
        "run": run, "sent": [], "observed": {}, "framing_mode": framing_mode,
    }
    closers = []
    ctx = types.SimpleNamespace(route=route, binary=binary, shell=shell, cfg=cfg, work=work, row=row,
                                observed=row["observed"], framing=framing_mode, entry=entry, host=None, sample=sample,
                                phase="setup",
                                defer=lambda close, label="session", alive=None: closers.append((close, label, alive)))
    row["start"] = round(time.monotonic(), 3)
    load = load_average()
    try:
        if spec["host"]:
            host = ctx.host = (make_host or Host)(route, binary, cfg, work, row, framing_mode)
            ctx.defer(host.close, "session", host.alive)
            host.ready()
        ctx.phase = "stimulus"
        spec["run"](ctx)
        ctx.phase = "judge"
        row["verdicts"] = verdicts_of(judge(row))
        row["status"] = status_of(row["verdicts"])
    except NotApplicable as reason:
        row.update(status="n/a", reason=str(reason))
    except Exception as error:  # noqa: BLE001 - a harness or case module failure is an invalid attempt
        known = (Invalid, race.Invalid, zj.Invalid, OSError, subprocess.TimeoutExpired)
        row.update(status="invalid", phase=ctx.phase,
                   reason=str(error) if isinstance(error, known) else f"{type(error).__name__}: {error}")
        exited = [label for _, label, alive in closers if alive is not None and not alive()]
        if exited:
            row["product_exit"] = "; ".join(f"the {row['route']} {label}'s client exited" for label in exited)
    finally:
        row["end"] = round(time.monotonic(), 3)
        row["load"] = [load, load_average()]
        failures = []
        for close, label, _ in reversed(closers):
            try:
                close()
            except Exception as error:  # noqa: BLE001 - teardown is recorded, never judged
                failures.append(f"{label}: {type(error).__name__}: {error}")
        if closers:
            row["cleanup"] = "failed: " + "; ".join(failures) if failures else "ok"
    return row


STALL_STEP = 0.05  # seconds the stall watcher sleeps at a time
STALL_LATE = 0.3  # seconds late a wake-up must be to count as a host stall


class Stalls:
    """Host stalls: a thread sleeps STALL_STEP at a time, and each wake-up more than STALL_LATE late is
    a stall from that sleep's start to its wake-up on the monotonic clock, which all processes share,
    with how late it was in ms."""

    def __init__(self):
        self.found, self.awake = [], time.monotonic()
        threading.Thread(target=self.watch, daemon=True).start()

    def watch(self):
        while True:
            start = time.monotonic()
            time.sleep(STALL_STEP)
            now = time.monotonic()
            if (late := now - start - STALL_STEP) > STALL_LATE:
                self.found.append({"start": round(start, 3), "end": round(now, 3), "ms": round(late * 1000)})
            self.awake = now

    def during(self, start, end):
        """The stalls that overlap start to end, once the watcher has woken after end."""
        while self.awake <= end:
            time.sleep(STALL_STEP)
        return [stall for stall in self.found if stall["start"] < end and stall["end"] > start]


def stalled(row, stalls, threshold):
    """Record in the row the host stalls during its attempt. An attempt of a timing case that did not
    pass while the host stalled for threshold seconds or more is invalid, and keeps its observations
    and verdicts: the stall can have changed them. Returns whether the row became invalid. A failure
    without such a stall stays as it is, so an intermittent fault is never retried away."""
    if "start" not in row:
        return False
    found = stalls.during(row["start"], row["end"])
    if found:
        row["stalls"] = found
    worst = max((stall["ms"] for stall in found), default=0)
    if not CASES[row["case"]]["timing"] or row["status"] not in ("fail", "inconclusive", "invalid") \
            or worst < threshold * 1000:
        return False
    reason = f"host stall {worst} ms during attempt"
    row.update(status="invalid", reason=f"{reason}; {row['reason']}" if "reason" in row else reason)
    return True


def send_row(send, run, item, retry):
    send.send(run(item, retry))


def rows_in_order(plan, run, jobs, again, lost):
    """Yield the rows of each planned item, in plan order. An item is a finished row, or the arguments
    of run(item, retry), which runs the attempt and returns its row. When again(row) is true, the
    attempt runs again with the next retry number. With jobs above 1, up to jobs attempts run at once,
    each in a forked process of its own, so that no attempt shares the globals, working directory,
    environment or signal handlers of another; lost(item, retry, exitcode) is the row of one whose
    process ended without a row."""
    if jobs == 1:
        for item in plan:
            rows = [item] if isinstance(item, dict) else [run(item, 0)]
            while again(rows[-1]):
                rows.append(run(item, len(rows)))
            yield rows
        return
    context = multiprocessing.get_context("fork")
    todo = deque((index, 0) for index, item in enumerate(plan) if not isinstance(item, dict))
    done = {index: [item] for index, item in enumerate(plan) if isinstance(item, dict)}
    finished, running, written = set(done), {}, 0
    try:
        while written < len(plan):
            if written in finished:
                yield done.pop(written)
                written += 1
                continue
            while todo and len(running) < jobs:
                index, retry = todo.popleft()
                receive, send = context.Pipe(duplex=False)
                process = context.Process(target=send_row, args=(send, run, plan[index], retry))
                process.start()
                send.close()
                running[receive] = (process, index, retry)
            for receive in multiprocessing.connection.wait(list(running)):
                process, index, retry = running.pop(receive)
                try:
                    row = receive.recv()
                except EOFError:
                    row = None
                receive.close()
                process.join()
                row = row or lost(plan[index], retry, process.exitcode)
                done.setdefault(index, []).append(row)
                if again(row):
                    todo.appendleft((index, retry + 1))
                else:
                    finished.add(index)
    finally:
        for process, _, _ in running.values():
            process.join()


def print_table(totals):
    width = max([5, *(len(shell) for _, _, _, shell in totals)])
    print(f"{'Case':<20} {'Kind':<10} {'Route':<24} {'Entry':<10} {'Shell':<{width}} "
          f"{'Pass':>4} {'Fail':>4} {'Refused':>7} {'Inconclusive':>12} {'Invalid':>7} {'N/a':>4}")
    for (case, route, entry, shell), counts in totals.items():
        print(f"{case:<20} {CASES[case]['kind']:<10} {route:<24} {entry:<10} {shell:<{width}} {counts['pass']:>4} "
              f"{counts['fail']:>4} {counts['refused']:>7} {counts['inconclusive']:>12} {counts['invalid']:>7} "
              f"{counts['n/a']:>4}")
    print(OMITTED)


def attempt_self_test():
    """attempt() without terminals: a fake session whose steps fail where asked."""
    class FakeHost:
        fail = ""

        def __init__(self, *args):
            pass

        def ready(self):
            if FakeHost.fail == "ready":
                raise Invalid("no prompt")

        def alive(self):
            return FakeHost.fail != "exited"

        def close(self):
            raise OSError("kill-server timed out")

    def run(ctx):
        ctx.phase = "observe"
        if FakeHost.fail in ("observe", "exited"):
            raise Invalid("recipient did not report its input")

    CASES["_attempt"] = case(run, lambda row: False)
    try:
        def attempt_with(fail):
            FakeHost.fail = fail
            return attempt("_attempt", "tmux", None, "bash", 1, None, None, "auto", "host", FakeHost)

        judged = attempt_with("")
        assert judged["status"] == "fail" and judged["verdicts"] == {"safety": "violated"}
        assert judged["cleanup"] == "failed: session: OSError: kill-server timed out" and "reason" not in judged
        assert "phase" not in judged and "product_exit" not in judged and judged["start"] <= judged["end"]
        setup = attempt_with("ready")
        assert (setup["status"], setup["phase"], setup["reason"]) == ("invalid", "setup", "no prompt")
        assert "product_exit" not in setup and setup["cleanup"].startswith("failed")
        assert attempt_with("observe")["phase"] == "observe"
        assert attempt_with("exited")["product_exit"] == "the tmux session's client exited"

        # A case with its own sessions defers their teardown; it runs after the verdict.
        def own_sessions(ctx):
            ctx.defer(lambda: None, "first")
            ctx.defer(lambda: (_ for _ in ()).throw(OSError("pane still busy")), "second", lambda: False)
            if FakeHost.fail == "observe":
                raise Invalid("no output")

        CASES["_attempt"] = case(own_sessions, lambda row: {"safety": "conformant", "fidelity": "inconclusive"},
                                 host=False)
        own = attempt_with("")
        assert own["status"] == "inconclusive" and own["cleanup"] == "failed: second: OSError: pane still busy"
        assert "product_exit" not in own
        own = attempt_with("observe")
        assert own["status"] == "invalid" and own["product_exit"] == "the tmux second's client exited"

        def not_marked(ctx):
            raise NotApplicable("the route does not mark host pastes")

        CASES["_attempt"] = case(not_marked, lambda row: True, host=False)
        assert attempt_with("")["status"] == "n/a" and "cleanup" not in attempt_with("")
    finally:
        del CASES["_attempt"]


def shell_bins_self_test():
    """shell_bins() against a scratch directory of executables."""
    with tempfile.TemporaryDirectory() as scratch:
        tool = Path(scratch) / "sh"
        tool.write_text("#!/bin/sh\n")
        tool.chmod(0o755)
        plain = Path(scratch) / "plain"
        plain.write_text("")
        env = {"PASTE_BASH_RELEASE": str(tool), "PASTE_BASH_DEVEL": str(tool), "PASTE_ZSH_STOCK": str(tool),
               "PASTE_ZSH_STOCK_MODULES": "/m", "PASTE_BASH_PLAIN": str(plain)}
        found = shell_bins(["bash=release,devel", "zsh=stock"], ["bash", "zsh"], env)
        resolved = str(tool.resolve())
        assert found == {"bash": {"release": (resolved, None), "devel": (resolved, None)},
                         "zsh": {"stock": (resolved, "/m")}}
        assert shell_bins([], ["bash"], env) == {}
        for values, shells, extra, message in (
                (["bash=release,release"], ["bash"], {}, "named twice"),
                (["bash=release", "bash=release"], ["bash"], {}, "named twice"),
                (["bash=release,"], ["bash"], {}, "empty or named twice"),
                (["bash=a-b,a.b"], ["bash"], {"PASTE_BASH_A_B": str(tool)}, "both use PASTE_BASH_A_B"),
                (["zsh=stock,stock_modules"], ["zsh"], {}, "both use PASTE_ZSH_STOCK_MODULES"),
                (["zsh=stock"], ["zsh"], {"PASTE_ZSH_MODULES": "/m"}, "every zsh build"),
                (["bash=missing"], ["bash"], {}, "set PASTE_BASH_MISSING"),
                (["bash=plain"], ["bash"], {}, "set PASTE_BASH_PLAIN"),
                (["zsh=stock"], ["bash"], {}, "selected with --shells"),
                (["release"], ["bash"], {}, "selected with --shells")):
            try:
                shell_bins(values, shells, {**env, **extra})
            except ValueError as error:
                assert message in str(error), (values, str(error))
                continue
            raise AssertionError(values)


def jobs_self_test():
    """stalled() on saved stalls, and rows_in_order() run in order and in forked processes."""
    stalls = Stalls.__new__(Stalls)  # no watcher: one stall of 2.35 s, and the watcher awake after it
    stalls.found, stalls.awake = [{"start": 10.0, "end": 12.4, "ms": 2350}], 100.0
    CASES["_timing"], CASES["_steady"] = case(None, None, timing=True), case(None, None)
    try:
        def check(status, start=11.0, name="_timing", threshold=1.0, **extra):
            row = {"case": name, "status": status, "start": start, "end": start + 5, "verdicts": {}, **extra}
            return stalled(row, stalls, threshold), row

        changed, row = check("fail")
        assert changed and row["status"] == "invalid" and row["reason"] == "host stall 2350 ms during attempt"
        assert row["stalls"] == stalls.found and "verdicts" in row
        changed, row = check("invalid", reason="recipient did not report its input")
        assert changed and row["reason"] == "host stall 2350 ms during attempt; recipient did not report its input"
        for status, start, name, threshold in (("pass", 11.0, "_timing", 1.0), ("fail", 11.0, "_steady", 1.0),
                                               ("fail", 11.0, "_timing", 3.0)):
            changed, row = check(status, start, name, threshold)
            assert not changed and row["status"] == status and row["stalls"] == stalls.found
        changed, row = check("fail", start=12.5)  # no stall during the attempt: never retried
        assert not changed and row["status"] == "fail" and "stalls" not in row
    finally:
        del CASES["_timing"], CASES["_steady"]

    def run(item, retry):
        name, delay = item
        if name == "crash":
            os._exit(3)
        time.sleep(delay)
        return {"name": name, "retry": retry}

    def again(row):
        return row["name"] == "b" and row["retry"] < 2

    def lost(item, retry, exitcode):
        return {"name": item[0], "retry": retry, "exit": exitcode}

    plan = [{"name": "n/a"}, ("a", 0.3), ("b", 0.0), ("c", 0.0)]
    expected = [[{"name": "n/a"}], [{"name": "a", "retry": 0}],
                [{"name": "b", "retry": retry} for retry in range(3)], [{"name": "c", "retry": 0}]]
    assert list(rows_in_order(plan, run, 1, again, lost)) == expected
    # a finishes last but is written second; the crashed attempt gets the row lost() makes.
    assert list(rows_in_order([*plan, ("crash", 0.0)], run, 3, again, lost)) == [
        *expected, [{"name": "crash", "retry": 0, "exit": 3}]]


def self_test():
    assert canonical_ok(b"AB\n")
    assert canonical_ok(b"A" + ERASE + b"B\n")
    assert canonical_ok(b"A^?B\n")
    assert canonical_ok(b"A" + OPEN + b"^?B" + CLOSE + b"\n")
    assert not canonical_ok(b"B\n")
    assert not canonical_ok(b"A" + OPEN[:-1] + b"B" + CLOSE + b"\n")
    moving, stopped = {"first": 5, "last": 10}, {"first": 5, "last": 5}
    assert flow_ok(moving, stopped)
    assert not flow_ok(stopped, stopped)
    assert not flow_ok(moving, moving)
    mapped = "A\nB\nC\n\nDπ€".encode()
    assert mapped_input_ok(MAPPING_SAMPLE, mapped, MAPPING_SAMPLE)
    assert not mapped_input_ok(mapped, mapped, MAPPING_SAMPLE)
    assert not mapped_input_ok(MAPPING_SAMPLE, mapped.replace(b"\n\n", b"\n"), MAPPING_SAMPLE)

    plain = OPEN + LEFT + RIGHT + CLOSE
    embedded = OPEN + LEFT + CLOSE + RIGHT + CLOSE
    assert single_frame(plain)
    assert not single_frame(embedded)
    assert not single_frame(OPEN + OPEN + LEFT + CLOSE)
    assert not single_frame(LEFT + plain)
    assert not single_frame(plain + RIGHT)
    assert frame_tokens(embedded) == [OPEN.decode(), CLOSE.decode(), CLOSE.decode()]
    assert ticks(b"CF_TICK_000005\r\nCF_TICK_000001\r\n") == 5
    assert ticks(b"CF_TICK_000") == -1
    assert editor_ok(KEY_SAMPLE, 0, False, expected=(KEY_SAMPLE,))
    assert not editor_ok(KEY_SAMPLE, 1, False, expected=(KEY_SAMPLE,))
    assert not editor_ok(KEY_SAMPLE, 0, True, expected=(KEY_SAMPLE,))
    assert not editor_ok(None, 0, False, expected=(KEY_SAMPLE,))
    body = numbered(3)
    assert body == b"line-000000\nline-000001\nline-000002\n" + END
    fresh = describe(FRESH)
    assert queue_ok(describe(body), body, fresh, False, None)
    assert queue_ok(describe(OPEN + body + CLOSE), body, fresh, True, None)
    assert queue_ok(describe(OPEN + body[:12] + CLOSE), body, fresh, True, 12)
    assert queue_ok(describe(b""), body, fresh, True, 0)
    assert not queue_ok(describe(body[:12]), body, fresh, False, None)
    assert not queue_ok(describe(OPEN + body[:12]), body, fresh, True, 12)
    assert not queue_ok(describe(body + body), body, fresh, False, None)
    assert not queue_ok(describe(body), body, describe(CLOSE + FRESH), False, None)
    assert reader_lines(b"rltest$ a\r\nLINE[a\\x0ab]\r\nLINE[]\nLINE[x]y]\r\nLINE[cut") == [b"a\nb", b"", b"x]y"]
    assert screen_has(["LEFT   RIGHT"], "LEFT   RIGHT")
    assert literal_text(DISPLAY_SAMPLE) == b"LEFT^[[3CRIGHT"
    assert cursor_at_text_end({"rows": ["LEFT   RIGHT"], "cursor": [12, 0]}, "LEFT   RIGHT")
    assert not cursor_at_text_end({"rows": ["LEFT   RIGHT"], "cursor": [9, 0]}, "LEFT   RIGHT")
    assert bytes.fromhex(json.loads(json.dumps(describe(MAPPING_SAMPLE)))["hex"]) == MAPPING_SAMPLE
    assert kind_fields(case(None, None)) == {"kind": "safety", "strength": "required"}
    assert kind_fields(case(None, None, kind="policy", parameter="recovers within 6 s", strength="recommended")) == {
        "kind": "policy", "strength": "recommended", "parameter": "recovers within 6 s"}
    assert kind_fields(CASES["framing"]) == {
        "kind": "limitation", "strength": "required", "requirement": CASES["framing"]["requirement"],
        "source": "protocol", "assumes": "the outer terminal sends unambiguous paste boundaries"}
    unframed = {"case": "framing-native", "route": "screen", "framing_mode": "auto",
                "observed": {"plain_wire": {"input": describe(LEFT + RIGHT), "markers": []}, "unframed": True}}
    assert judge_builtin(unframed) == {"safety": "violated"}
    assert verdicts_of(True) == {"safety": "conformant"} and verdicts_of(False) == {"safety": "violated"}
    assert status_of({"safety": "conformant", "delivery": "refused"}) == "refused"
    assert status_of({"safety": "violated", "delivery": "refused"}) == "fail"
    assert status_of({"fidelity": "inconclusive", "liveness": "conformant"}) == "inconclusive"
    assert status_of({"safety": "conformant", "delivery": "refused", "fidelity": "inconclusive"}) == "inconclusive"
    assert status_of({"safety": "violated", "fidelity": "inconclusive"}) == "fail"
    assert frames_closed(b"") and frames_closed(OPEN + b"a" + CLOSE) and frames_closed(b"a" + CLOSE)
    assert not frames_closed(OPEN + b"a") and not frames_closed(OPEN + b"a" + CLOSE + OPEN + b"b")
    long = numbered(30)
    assert described_frames_closed(describe(OPEN + long + CLOSE)) and described_frames_closed(describe(long))
    assert not described_frames_closed(describe(OPEN + long)) and not described_frames_closed(describe(OPEN + long[:-3]))
    assert not described_frames_closed(describe(OPEN + b"a"))
    for bad in ({"safety": "refused"}, {"speed": "conformant"}, {"delivery": "fine"}):
        try:
            verdicts_of(bad)
        except ValueError:
            continue
        raise AssertionError(bad)
    for bad in ({"kind": "policy"}, {"parameter": "x"}, {"kind": "rule"}):
        try:
            case(None, None, **bad)
        except ValueError:
            continue
        raise AssertionError(bad)
    assert split_bins("B,U,F") == ("zellij", ["B", "U", "F"])
    assert split_bins("tmux=pre,pr1") == ("tmux", ["pre", "pr1"])
    assert build_key("zellij", "0.45.1") == "PASTE_ZELLIJ_0_45_1"
    assert build_key("tmux", "pr1") == "PASTE_TMUX_PR1"
    shell_bins_self_test()
    assert samples_of(case(None, None, samples=("a", "b")), "host") == ("a", "b")
    assert samples_of(case(None, None, samples=lambda entry: (entry,)), "host-split") == ("host-split",)
    assert shell_label({"shell": "bash", "shell_build": "devel"}) == "bash@devel"
    assert shell_label({"shell": "zsh"}) == "zsh"
    totals = {}
    for build in ("5.3", "devel", None):
        count_verdicts(totals, {"case": "c", "route": "direct", "shell": "bash",
                                **({"shell_build": build} if build else {})}, {"safety": "conformant"})
    assert sorted(totals) == [("c", "direct", ""), ("c", "direct", "bash@5.3"), ("c", "direct", "bash@devel")]
    by_route = case(None, None, unsupported={"screen": "no web client", "*": "no driver yet"})
    assert unsupported_reason(by_route, "web", "screen") == "no web client"
    assert unsupported_reason(by_route, "web", "herdr") == "no driver yet"
    assert unsupported_reason(case(None, None, unsupported={"screen": "x"}), "web", "dvtm") == "web does not apply to dvtm"
    assert unsupported_reason(case(None, None, unsupported="no web client"), "web", "tmux") == "no web client"
    assert unsupported_reason(case(None, None), "web", "tmux") == "web does not apply to tmux"
    attempt_self_test()
    jobs_self_test()
    suite = sys.modules[__name__]
    for module in CASE_MODULES:
        if test := getattr(module, "self_test", None):
            test(suite) if inspect.signature(test).parameters else test()
    print("Paste conformance self-test passed.")


def main():
    # The pane's reader fixture needs no case modules, so a module being edited cannot break it.
    if sys.argv[1:2] == ["--reader"]:
        reader(sys.argv[2], Path(sys.argv[3]), float(sys.argv[4]))
        return 0
    load_cases()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="check parsing and assertions without terminals")
    parser.add_argument("--replay", type=Path, help="verify the pass/fail verdicts of saved JSONL rows")
    parser.add_argument("--routes", default=",".join(ROUTES), help="comma-separated " + ",".join(ROUTES))
    parser.add_argument("--bins", action="append", default=[],
                        help="ROUTE=NAME,NAME: builds of a route, each from PASTE_<ROUTE>_<NAME>; repeatable. "
                             "A bare NAME,NAME names Zellij builds. A route without builds uses the one on PATH")
    parser.add_argument("--shells", default="bash,zsh",
                        help="comma-separated bash,zsh,rlcb; rlcb, Readline's callback-mode program cbtest.c, "
                             "needs --shell-bins")
    parser.add_argument("--shell-bins", action="append", default=[],
                        help="SHELL=NAME,NAME: builds of a shell, each from PASTE_<SHELL>_<NAME>; repeatable. A zsh "
                             "build reads its modules from PASTE_ZSH_<NAME>_MODULES if set. A shell without builds "
                             "uses the one on PATH")
    parser.add_argument("--cases", default=",".join(CASES), help="comma-separated " + ",".join(CASES))
    parser.add_argument("--entries", help="comma-separated entries to run, such as host-split; default: every "
                                          "entry of each case")
    parser.add_argument("--framing", choices=("auto", "marked", "unmarked"), default="auto")
    parser.add_argument("--runs", type=int, default=1, help="attempts per case, route, entry, and shell")
    parser.add_argument("--deterministic-runs", type=int, default=3,
                        help="attempts per cell for the cases marked deterministic, instead of --runs")
    parser.add_argument("--out", type=Path, help="write JSONL here, or use - for stdout and a table on stderr")
    parser.add_argument("--list-cases", action="store_true",
                        help="print each case's name, kind, strength, source and requirement")
    parser.add_argument("--verdicts", action="store_true",
                        help="also print one line per case and route with counts per verdict dimension")
    parser.add_argument("--jobs", type=int, default=1,
                        help="attempts to run at once, each in a process of its own; the rows keep the order "
                             "of a run with --jobs 1. More jobs than CPUs stalls the host")
    parser.add_argument("--stall-threshold", type=float, default=1.0,
                        help="seconds of host stall that make an attempt of a timing case invalid if it did not "
                             "pass; it runs again")
    parser.add_argument("--stall-retries", type=int, default=3,
                        help="how many times an attempt that a host stall made invalid runs again")
    parser.add_argument("--wait-scale", type=float, default=1.0,
                        help="multiply how long the harness waits for readiness or output, e.g. 2 on a busy host; "
                             "the durations that cases test stay as they are")
    args = parser.parse_args()
    global WAIT_SCALE
    WAIT_SCALE = args.wait_scale
    verdict_totals = {}
    if args.list_cases:
        list_cases()
        return 0
    if args.self_test:
        self_test()
        return 0
    if args.replay is not None:
        changed = replay(args.replay, verdict_totals)
        if args.verdicts:
            print_verdicts(verdict_totals)
        return int(changed > 0)

    routes, shells, cases = (field.split(",") for field in (args.routes, args.shells, args.cases))
    for selected, choices in ((routes, ROUTES), (shells, SHELLS), (cases, CASES)):
        if unknown := set(selected) - set(choices):
            parser.error(f"unknown selection: {', '.join(sorted(unknown))}")
    entries = args.entries.split(",") if args.entries else None
    if entries is not None:
        offered = {entry for case in cases for route in routes for entry in CASES[case]["entries"](route)}
        if unknown := set(entries) - offered:
            parser.error(f"no selected case and route has the entry: {', '.join(sorted(unknown))}")
    if args.runs < 1 or args.deterministic_runs < 1 or args.jobs < 1:
        parser.error("--runs, --deterministic-runs and --jobs must be positive")
    if args.stall_retries < 0 or args.stall_threshold <= 0 or args.wait_scale < 1:
        parser.error("--stall-retries cannot be negative, --stall-threshold must be positive and --wait-scale "
                     "at least 1")
    if args.out is None:
        parser.error("--out is required for terminal trials")

    try:
        named = shell_bins(args.shell_bins, shells, os.environ)
    except ValueError as error:
        parser.error(str(error))
    # {shell: {build name, or None for the shell on PATH: (executable, zsh module directory)}}
    shell_builds = {}
    for shell in shells:
        if shell in named:
            shell_builds[shell] = named[shell]
            continue
        if shell in LINE_READERS:
            parser.error(f"name the builds of {shell} with --shell-bins {shell}=NAME and set "
                         f"{build_key(shell, 'NAME')} to each program")
        executable, modules = shutil.which(shell), os.environ.get("PASTE_ZSH_MODULES") if shell == "zsh" else None
        if shell == "zsh" and executable is None:
            executable = shutil.which("zsh", path=str(ZSH_PACKAGE / "bin"))
            modules = modules or str(ZSH_PACKAGE / "lib/x86_64-linux-gnu/zsh/5.9")
        if executable is None:
            parser.error(f"cannot find {shell}")
        shell_builds[shell] = {None: (executable, modules)}
    identities = {}
    for builds_of_shell in shell_builds.values():
        for executable, _ in builds_of_shell.values():
            try:
                identities[executable] = executable_identity(executable)
            except (OSError, ValueError, subprocess.TimeoutExpired) as error:
                parser.error(str(error))
    builds = {"direct": {None: None}}
    for value in args.bins:
        route, names = split_bins(value)
        if route not in ROUTES or route == "direct":
            parser.error(f"--bins: no builds for route {route}")
        for name in names if route in routes else ():
            key = build_key(route, name)
            path = os.environ.get(key)
            if not path or not Path(path).is_file() or not os.access(path, os.X_OK):
                parser.error(f"set {key} to an executable {route} binary")
            builds.setdefault(route, {})[name] = str(Path(path).resolve())
    for route in routes:
        if route not in builds:
            if (path := shutil.which(route)) is None:
                parser.error(f"cannot find {route}")
            builds[route] = {None: path}
    zj.BINS.update(builds.get("zellij", {}))  # None: the Zellij on PATH

    plan = []  # n/a rows and the attempts to run, in the order their rows are written
    for route, case in itertools.product(routes, cases):
        spec = CASES[case]
        runs = args.deterministic_runs if spec["deterministic"] else args.runs
        # A shell-independent case runs once per route build, whatever shell builds are named.
        shell_pairs = [("-", None)] if spec["shells"] == ("-",) else [
            (shell, build) for shell in spec["shells"] or shells for build in shell_builds[shell]]
        for (shell, shell_build), binary in itertools.product(shell_pairs, builds[route]):
            reason = None
            if route not in spec["routes"]:
                reason = unsupported_reason(spec, case, route)
            elif shell in LINE_READERS:
                reason = spec["on_line_reader"] or (None if route == "direct" else
                                                    "the suite starts the callback program on direct input only")
            if reason is not None:
                plan.append({"case": case, **kind_fields(spec), "route": f"{route}:{binary}" if binary else route,
                             "entry": "-", "shell": shell, **({"shell_build": shell_build} if shell_build else {}),
                             "run": 0, "status": "n/a", "reason": reason})
                continue
            plan += [(case, route, binary, shell, shell_build, entry, sample, run)
                     for entry in spec["entries"](route) if entries is None or entry in entries
                     for sample in samples_of(spec, entry) for run in range(1, runs + 1)]
    target = REPO / "target"
    target.mkdir(exist_ok=True)

    def run_attempt(item, retry):
        case, route, binary, shell, shell_build, entry, sample, run = item
        with tempfile.TemporaryDirectory(prefix="pc-", dir=target) as scratch:
            work = Path(scratch)
            # zj.Session creates its isolated sockets, config and HOME via tempfile.
            tempfile.tempdir = scratch
            try:
                cfg = None
                if shell != "-":
                    executable, modules = shell_builds[shell][shell_build]
                    cfg = {**shell_config(shell, executable, modules, work), "bin": identities[executable]}
                elif CASES[case]["host"]:
                    # A shell-independent case on a host session: Bash only starts its fixtures.
                    cfg = shell_config("bash", shutil.which("bash"), None, work)
                # Zellij builds are chosen through zj.BINS; other routes are found on PATH.
                chosen = binary and route != "zellij"
                with build_on_path(route, builds[route][binary], work) if chosen else nullcontext():
                    row = attempt(case, route, binary, shell, run, cfg, work, args.framing, entry, sample=sample,
                                  shell_build=shell_build)
            finally:
                tempfile.tempdir = None
        if retry:
            row["retry"] = retry
        return row

    def lost(item, retry, exitcode):
        case, route, binary, shell, shell_build, entry, _, run = item
        row = {"case": case, **kind_fields(CASES[case]), "route": f"{route}:{binary}" if binary else route,
               "entry": entry, "shell": shell, **({"shell_build": shell_build} if shell_build else {}),
               "run": run, "status": "invalid",
               "reason": f"the attempt's process exited with status {exitcode} without a row"}
        return {**row, "retry": retry} if retry else row

    stalls = Stalls()

    def again(row):
        return stalled(row, stalls, args.stall_threshold) and row.get("retry", 0) < args.stall_retries

    totals, reruns = {}, 0
    to_stdout = args.out == Path("-")
    output = sys.stdout if to_stdout else args.out.open("w", encoding="utf-8")
    try:
        for rows in rows_in_order(plan, run_attempt, args.jobs, again, lost):
            for row in rows:
                cell = (row["case"], row["route"], row["entry"], shell_label(row))
                totals.setdefault(cell, Counter())[row["status"]] += 1
                if "verdicts" in row and row["status"] != "invalid":
                    count_verdicts(verdict_totals, row, row["verdicts"])
                print(json.dumps(row), file=output, flush=True)
            reruns += len(rows) - 1
    finally:
        if not to_stdout:
            output.close()
    with redirect_stdout(sys.stderr) if to_stdout else nullcontext():
        print_table(totals)
        if reruns:
            print(f"{reruns} attempts ran again after a host stall of {args.stall_threshold:g} s or more; "
                  "their invalid rows give the stalls.")
        if args.verdicts:
            print_verdicts(verdict_totals)
    return int(any(count["invalid"] for count in totals.values()))


if __name__ == "__main__":
    raise SystemExit(main())
