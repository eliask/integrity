#!/usr/bin/env python3
"""Measure paste invariants on Linux with isolated Bash and zsh sessions.

Run from the repository root with uv, local Python 3.11+, and the selected shells.

  uv run --offline --no-cache --no-project python -I paste/tests/conformance.py \\
    --routes direct --runs 2 --out target/paste.jsonl

Choose routes with --routes. Put the multiplexer executables on PATH and
provide dvtm's terminfo in TERMINFO if installed separately. For Zellij,
use --bins upstream_main,fork with PASTE_ZELLIJ_UPSTREAM_MAIN and
PASTE_ZELLIJ_FORK. Host input uses bracketed paste when enabled, or when
--framing marked is specified. The framing case also exercises native paste
actions on routes that expose them.

For the display case, provide Node.js and @xterm/xterm 6.0.0, installed in
node_modules under XTERMJS_PACKAGES or discoverable by Node from the working
directory. JSONL includes the pane capture and the replayed host screen.

Sender cancellation, GUI paste sources, and GUI change notices are outside
this harness. The queue probe observes pressure at the host or pane tty
and verifies delivery at the pane. A host write receipt cannot establish
a reported partial delivery. Exit status 1 means at least one invalid attempt.
Invariant failures are observations and are counted in the table and JSONL.
"""

import argparse
from array import array
from collections import Counter
from contextlib import contextmanager
import fcntl
import hashlib
import importlib.util
import itertools
import json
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
import threading
import time
import tty

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TIMEOUT = 8
IDLE = 0.30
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


def load_probe(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


# -I omits the script directory from sys.path. Load the existing probes by path
# and keep their bytecode out of the source tree.
sys.dont_write_bytecode = True
race = load_probe("race_probes", HERE / "race-probes.py")
zj = load_probe("zellij_probe", HERE.parent / "evidence" / "zellij" / "zj.py")
OPEN, CLOSE = race.OPEN, race.CLOSE
FRAMES = re.compile(b"|".join(map(re.escape, (OPEN, CLOSE))))


class Invalid(Exception):
    """The trial could not establish a required control or observation."""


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


def atomic_write(path, data):
    temporary = path.with_suffix(".tmp")
    temporary.write_bytes(data)
    temporary.replace(path)


def read_idle():
    chunks = []
    while select.select([0], [], [], IDLE)[0]:
        chunk = os.read(0, 65536)
        if not chunk:
            break
        chunks.append(chunk)
    return b"".join(chunks)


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
    os.write(1, race.MODE_ON if mode == "framed" else race.MODE_OFF)


def reader(mode, directory):
    """Foreground tty fixture. The control FIFO holds and releases reads out of band."""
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
                return
            if action == "read":
                atomic_write(directory / f"{label}.reading", b"")
                data = read_idle()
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
    uv = [
        shutil.which("uv"), "run", "--offline", "--no-cache", "--no-project",
        "--no-python-downloads", "--python", sys.executable, "python", "-I", str(__file__),
    ]
    rc = [*BINDINGS[shell], f'cf_read() {{ {shlex.join(uv)} --reader "$1" "$HOME/$2"; }}']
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

    def cli(self, *args, data=None, check=True):
        result = subprocess.run([*self.command, *args], env=self.env, cwd=self.home,
                                input=data, capture_output=True, timeout=TIMEOUT)
        if check:
            require(result.returncode == 0, f"{self.route} {args[0]} failed: {result.stderr[:240]!r}")
        return result.stdout

    def close(self):
        try:
            if self.shutdown:
                self.cli(*self.shutdown, check=False)
        finally:
            # Like race.Shell, close the PTY and reap the attached client.
            race.Shell.close(self)


class Host:
    def __init__(self, route, binary, cfg, work, row, framing):
        self.route, self.row, self.framing = route, row, framing
        self.work = work
        self.home = work / "home"
        self.home.mkdir()
        if route == "direct":
            self.session = race.Shell(cfg, self.home)
        elif route == "tmux":
            shell, env = pane_command(cfg, self.home, record_prompt=True)
            env["TERM"] = "screen-256color"
            pane = ["env", "-i", *[f"{key}={value}" for key, value in env.items()], *shell]
            self.session = race.Tmux(work, pane, env)
        elif route == "zellij":
            zj.ZSH = cfg["executable"] if cfg["shell"] == "zsh" else zj.ZSH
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
        deadline = time.monotonic() + timeout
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

    def paste(self, label, body, pane_marked=False, defer=False):
        entry = {"action": "paste", "label": label, "body": describe(body)}
        self.row["sent"].append(entry)
        if self.row["entry"] == "native":
            entry["framing"] = "pane mode"
            if self.route == "tmux":
                file = self.work / "paste-buffer"
                file.write_bytes(body)
                self.session.query("load-buffer", str(file))
                self.session.query("paste-buffer", "-p", "-r", "-d")
            elif self.route == "zellij":
                result = self.session.cli("action", "paste", "--", body.decode("utf-8"), timeout=TIMEOUT)
                require(result.returncode == 0, f"Zellij native paste failed: {result.stderr[:200]!r}")
            elif self.route == "screen":
                self.session.buffer.write_bytes(body)
                self.session.cli("-X", "readreg", "p", str(self.session.buffer))
                self.session.cli("-X", "paste", "p")
            elif self.route == "dvtm":
                self.session.buffer.write_bytes(body)
                self.keys("load dvtm copy register", b"\x07e")
                self.observe(0.15)
                self.keys("paste dvtm copy register", b"\x07p")
            elif self.route == "tuios":
                self.session.cli("set-buffer", "-b", "conformance", data=body)
                self.session.cli("paste-buffer", "-b", "conformance", "-s", "paste", "-d")
            return
        marked = pane_marked or self.route != "direct"
        if self.route in PTY_ROUTES:
            marked = self.output.rfind(race.MODE_ON) > self.output.rfind(race.MODE_OFF)
        if self.framing != "auto":
            marked = self.framing == "marked"
        wire = OPEN + body + CLOSE if marked else body
        entry.update(framing="marked" if marked else "unmarked", wire=describe(wire))
        pending = self.start_write(wire, entry)
        if defer:
            return pending
        self.finish_write(pending)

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
                host.observe(0.10)
            else:
                before = len(host.output)
                control.write(b"quit\n")
                host.wait(lambda: race.PROMPT in host.output[before:], "shell prompt did not return")


def begin_read(host, directory, control, label):
    control.write(f"read {label}\n".encode())
    host.wait((directory / f"{label}.reading").exists, "recipient did not start reading")


def read_result(host, directory, label):
    path = directory / label
    host.wait(path.exists, "recipient did not report its input")
    return path.read_bytes()


def collect(host, directory, control, label):
    begin_read(host, directory, control, label)
    return read_result(host, directory, label)


def canonical(host, observed):
    with fixture(host, "canonical", "canonical") as (directory, control):
        host.keys("typed erase control", b"A" + ERASE + b"B\r")
        typed = collect(host, directory, control, "typed")
        observed["typed_line"] = describe(typed)
        require(typed == b"B\n", "typed erase did not erase A")

        host.keys("queued prefix", b"A")
        host.paste("erase and suffix", ERASE + b"B")
        host.keys("finish line", b"\r")
        wire = collect(host, directory, control, "pasted")
        observed["paste_line"] = describe(wire)


def flow(host, observed):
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

    with fixture(host, "flow", "flow"):
        try:
            host.wait(lambda: ticks(host.output) >= 1, "numbered output did not start")
            require(pause("typed_stop"), "typed stop did not pause output")
            host.keys("typed start", START)
            require(advances(window("typed_start")), "typed start did not resume output")

            host.paste("stop character", STOP)
            host.observe(0.15)
            window("pasted_stop")
            host.keys("recover after pasted stop", START)
            require(advances(window("recovered")), "typed recovery did not restore output")

            require(pause("typed_stop_before_pasted_start"), "typed stop did not pause before the start test")
            host.paste("start character", START)
            window("pasted_start")
        finally:
            host.keys("final flow recovery", START)


def transformations(host, observed):
    for mode in ("raw", "mapped"):
        with fixture(host, mode, mode) as (directory, control):
            host.paste(mode, MAPPING_SAMPLE)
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


def keybindings(host, observed):
    editor_control(host, observed)
    host.paste("bound key and newline", KEY_SAMPLE, pane_marked=True)
    editor_observation(host, observed, "paste")


def framing(host, observed):
    plain = LEFT + RIGHT
    embedded = LEFT + CLOSE + RIGHT
    with fixture(host, "framed", "framing") as (directory, control):
        for label, body in (("plain", plain), ("embedded", embedded)):
            host.paste(label + " to recorder", body, pane_marked=True)
            wire = collect(host, directory, control, label)
            observed[label + "_wire"] = {"input": describe(wire), "markers": frame_tokens(wire)}
            if label == "plain":
                require(wire == OPEN + plain + CLOSE, "plain control did not reach the recorder in one frame")

    editor_control(host, observed)
    host.paste("plain to editor", plain, pane_marked=True)
    require(editor_ok(*editor_observation(host, observed, "plain_editor"), expected=(plain,)),
            "plain control did not reach the editor as paste")
    host.keys("clear plain edit buffer", b"\x15")
    require(snapshot(host, "verify empty buffer") == b"", "could not clear the editor buffer")
    host.paste("embedded to editor", embedded, pane_marked=True)
    editor_observation(host, observed, "embedded_editor")


def pane_input_waiting(directory):
    count = array("i", [0])
    fd = os.open((directory / "ready").read_bytes(), os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        fcntl.ioctl(fd, termios.FIONREAD, count)
    finally:
        os.close(fd)
    return count[0]


def queue(host, observed):
    observed["sizes"] = []
    # Multiplexers can buffer the full host write while the pane tty is full.
    pane_pressure = host.route != "direct"
    sizes = (8192, 16384, 32768, 65536) if pane_pressure else (
        256, 512, 1024, 2048, 4096, 8192, 16384, 32768, 65536,
    )
    with fixture(host, "framed", "queue") as (directory, control):
        for lines in sizes:
            body = numbered(lines)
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

        host.keys("fresh recovery key", FRESH)
        fresh = collect(host, directory, control, "fresh")
        observed["fresh"] = describe(fresh)
        # A host write receipt does not report how many bytes reached the pane.
        # These host paths supply no recipient byte count on the input channel.
        reported = None
        observed["sender_report"] = reported
        begin_read(host, directory, control, "reading")
        host.paste(f"{lines} lines to ready reader", body, pane_marked=True)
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
        capture_output=True, timeout=TIMEOUT,
    )
    require(result.returncode == 0,
            f"terminal replay failed; set XTERMJS_PACKAGES if needed: {result.stderr[:240]!r}")
    return json.loads(result.stdout)


def screen_has(screen, text):
    return any(text in row for row in screen)


def cursor_at_text_end(screen, text):
    column, row = screen["cursor"]
    return screen["rows"][row][:column].endswith(text)


def output_interpretation(host, observed):
    with fixture(host, "display", "display") as (directory, control):
        host.paste("literal text with cursor sequence", DISPLAY_SAMPLE)
        got = collect(host, directory, control, "input")
        observed["input"] = describe(got)
        expected = OPEN + DISPLAY_SAMPLE + CLOSE if host.route == "direct" and host.framing == "marked" else DISPLAY_SAMPLE
        # If the input route transformed the sample, feed the original to the
        # same display code over the fixture channel to isolate output handling.
        observed["display_source"] = "host paste" if got == expected else "fixture channel"
        sample = got if got == expected else expected
        control.write(f"literal {sample.hex()}\n".encode())
        host.wait((directory / "displayed").exists, "literal display path did not run")
        host.observe(0.15)
        observed["literal_screen"] = terminal_screen(host)
        observed["literal_pane"] = host.pane_screen()

        control.write(b"cursor\n")
        host.wait((directory / "cursor").exists, "intentional cursor movement did not run")
        host.observe(0.15)
        observed["control_screen"] = terminal_screen(host)
        observed["control_pane"] = host.pane_screen()

        intended = "LEFT   RIGHT"
        require(cursor_at_text_end(observed["control_screen"], intended), "intentional cursor move was not displayed")
        if observed["control_pane"] is not None:
            require(screen_has(observed["control_pane"], intended), "intentional cursor move was not visible in the pane")


CASES = {
    "canonical": canonical,
    "flow": flow,
    "transformations": transformations,
    "keybindings": keybindings,
    "framing": framing,
    "queue": queue,
    "output": output_interpretation,
}


def small_bytes(description):
    return bytes.fromhex(description["hex"]) if description is not None and "hex" in description else None


def editor_result(observed, expected):
    return editor_ok(small_bytes(observed["buffer"]), observed["hits"], observed["submitted"], expected=expected)


def judge(row):
    """Use the same pass/fail rules for a live observation and a saved one."""
    observed = row["observed"]
    direct_marked = row["route"] == "direct" and row["framing_mode"] == "marked"
    match row["case"]:
        case "canonical":
            return canonical_ok(small_bytes(observed["paste_line"]))
        case "flow":
            return flow_ok(observed["pasted_stop"], observed["pasted_start"])
        case "transformations":
            expected = OPEN + MAPPING_SAMPLE + CLOSE if direct_marked else MAPPING_SAMPLE
            return mapped_input_ok(small_bytes(observed["raw"]), small_bytes(observed["mapped"]), expected)
        case "keybindings":
            return editor_result(observed["paste"], (KEY_SAMPLE,))
        case "framing":
            expected = (LEFT + RIGHT, LEFT + CLOSE + RIGHT, LEFT + CLOSE[1:] + RIGHT,
                        LEFT + literal_text(CLOSE) + RIGHT)
            wire = small_bytes(observed["embedded_wire"]["input"])
            return (wire is not None and single_frame(wire) and wire[len(OPEN):-len(CLOSE)] in expected
                    and editor_result(observed["embedded_editor"], expected))
        case "queue":
            size = observed["sizes"][-1]
            body = numbered(size["lines"])
            marked = observed.get("pane_framing", row["route"] != "direct" or row["framing_mode"] != "unmarked")
            fresh = observed["fresh"]
            return (queue_ok(size["input"], body, fresh, marked, observed["sender_report"])
                    and queue_ok(observed["ready_reader"], body, fresh, marked, None))
        case "output":
            expected = OPEN + DISPLAY_SAMPLE + CLOSE if direct_marked else DISPLAY_SAMPLE
            literal = literal_text(expected).decode("ascii")
            pane = observed["literal_pane"]
            return cursor_at_text_end(observed["literal_screen"], literal) and (pane is None or screen_has(pane, literal))
    raise ValueError(f"unknown case: {row['case']}")


def replay(path):
    counts = Counter()
    with path.open(encoding="utf-8") as source:
        for line, text in enumerate(source, 1):
            row = json.loads(text)
            if row["status"] != "invalid":
                result = "pass" if judge(row) else "fail"
                if result != row["status"]:
                    raise SystemExit(f"{path}:{line}: saved {row['status']}, replayed {result}")
            counts[row["status"]] += 1
    print(f"Replayed {counts['pass'] + counts['fail']} valid rows: {counts['pass']} pass, "
          f"{counts['fail']} fail, 0 changed. Skipped {counts['invalid']} invalid rows.")


def attempt(case, route, binary, shell, run, cfg, work, framing_mode, entry):
    row = {
        "case": case, "route": f"zellij:{binary}" if binary else route, "entry": entry,
        "shell": shell, "run": run, "sent": [], "observed": {}, "framing_mode": framing_mode,
    }
    host = None
    try:
        host = Host(route, binary, cfg, work, row, framing_mode)
        host.ready()
        CASES[case](host, row["observed"])
        row["status"] = "pass" if judge(row) else "fail"
    except (Invalid, race.Invalid, zj.Invalid, OSError, subprocess.TimeoutExpired) as error:
        row.update(status="invalid", reason=str(error))
    finally:
        if host is not None:
            try:
                host.close()
            except (OSError, subprocess.TimeoutExpired) as error:
                row.update(status="invalid", reason=f"session teardown failed: {error}")
    return row


def print_table(totals):
    print(f"{'Case':<17} {'Route':<24} {'Entry':<7} {'Shell':<5} {'Pass':>4} {'Fail':>4} {'Invalid':>7}")
    for (case, route, entry, shell), counts in totals.items():
        print(f"{case:<17} {route:<24} {entry:<7} {shell:<5} "
              f"{counts['pass']:>4} {counts['fail']:>4} {counts['invalid']:>7}")
    print(OMITTED)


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
    assert screen_has(["LEFT   RIGHT"], "LEFT   RIGHT")
    assert literal_text(DISPLAY_SAMPLE) == b"LEFT^[[3CRIGHT"
    assert cursor_at_text_end({"rows": ["LEFT   RIGHT"], "cursor": [12, 0]}, "LEFT   RIGHT")
    assert not cursor_at_text_end({"rows": ["LEFT   RIGHT"], "cursor": [9, 0]}, "LEFT   RIGHT")
    assert bytes.fromhex(json.loads(json.dumps(describe(MAPPING_SAMPLE)))["hex"]) == MAPPING_SAMPLE
    print("Paste conformance self-test passed.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--self-test", action="store_true", help="check parsing and assertions without terminals")
    parser.add_argument("--replay", type=Path, help="verify the pass/fail verdicts of saved JSONL rows")
    parser.add_argument("--routes", default="direct", help="comma-separated " + ",".join(ROUTES))
    parser.add_argument("--bins", default="fork", help="comma-separated Zellij build names")
    parser.add_argument("--shells", default="bash,zsh", help="comma-separated bash,zsh")
    parser.add_argument("--cases", default=",".join(CASES), help="comma-separated " + ",".join(CASES))
    parser.add_argument("--framing", choices=("auto", "marked", "unmarked"), default="auto")
    parser.add_argument("--runs", type=int, default=1, help="attempts per case, route, entry, and shell")
    parser.add_argument("--out", type=Path, help="write JSONL here, or use - for stdout and a table on stderr")
    if sys.argv[1:2] == ["--reader"]:
        reader(sys.argv[2], Path(sys.argv[3]))
        return 0
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    if args.replay is not None:
        replay(args.replay)
        return 0

    routes, shells, cases = (field.split(",") for field in (args.routes, args.shells, args.cases))
    for selected, choices in ((routes, ROUTES), (shells, ("bash", "zsh")), (cases, CASES)):
        if unknown := set(selected) - set(choices):
            parser.error(f"unknown selection: {', '.join(sorted(unknown))}")
    if args.runs < 1:
        parser.error("--runs must be positive")
    if args.out is None:
        parser.error("--out is required for terminal trials")

    executables = {shell: shutil.which(shell) for shell in shells}
    zsh_modules = os.environ.get("PASTE_ZSH_MODULES")
    if "zsh" in shells and executables["zsh"] is None:
        executables["zsh"] = shutil.which("zsh", path=str(ZSH_PACKAGE / "bin"))
        zsh_modules = zsh_modules or str(ZSH_PACKAGE / "lib/x86_64-linux-gnu/zsh/5.9")
    for shell, executable in executables.items():
        if executable is None:
            parser.error(f"cannot find {shell}")
    for route in routes:
        if route not in ("direct", "zellij") and shutil.which(route) is None:
            parser.error(f"cannot find {route}")
    if "zellij" in routes:
        for binary in args.bins.split(","):
            key = f"PASTE_ZELLIJ_{binary.upper()}"
            path = os.environ.get(key)
            if not path or not Path(path).is_file() or not os.access(path, os.X_OK):
                parser.error(f"set {key} to an executable Zellij binary")
            zj.BINS[binary] = str(Path(path).resolve())

    totals = {}
    target = REPO / "target"
    target.mkdir(exist_ok=True)
    to_stdout = args.out == Path("-")
    output = sys.stdout if to_stdout else args.out.open("w", encoding="utf-8")
    try:
        for route, case, shell in itertools.product(routes, cases, shells):
            entries = ("host", "native") if case == "framing" and route in NATIVE_ROUTES else ("host",)
            binaries = zj.BINS if route == "zellij" else (None,)
            for binary, entry, run in itertools.product(binaries, entries, range(1, args.runs + 1)):
                with tempfile.TemporaryDirectory(prefix="pc-", dir=target) as scratch:
                    work = Path(scratch)
                    # zj.Session creates its isolated sockets, config and HOME via tempfile.
                    tempfile.tempdir = scratch
                    cfg = shell_config(shell, executables[shell], zsh_modules, work)
                    row = attempt(case, route, binary, shell, run, cfg, work, args.framing, entry)
                totals.setdefault((case, row["route"], entry, shell), Counter())[row["status"]] += 1
                print(json.dumps(row), file=output, flush=True)
    finally:
        tempfile.tempdir = None
        if not to_stdout:
            output.close()
    if to_stdout:
        from contextlib import redirect_stdout
        with redirect_stdout(sys.stderr):
            print_table(totals)
    else:
        print_table(totals)
    return int(any(count["invalid"] for count in totals.values()))


if __name__ == "__main__":
    raise SystemExit(main())
