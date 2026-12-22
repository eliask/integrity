#!/usr/bin/env python3
"""Timing probes for the shell paste guards: pastes that arrive in parts, large pastes, pastes
into `cat` that arrive in parts, and pastes that arrive as a command ends.

Each trial starts a fresh interactive Bash or zsh on a PTY in a throwaway HOME, set up as in
test-paste-guard.py, and writes a paste whose later line is `echo PW""NED`. A trial counts as
"ran" if PWNED appeared as a line. It is invalid, and left out of the counts, if the shell
showed no prompt with bracketed paste on, the setup command did not reach the foreground, the
output was not quiet for 0.4 s within 6 s after the last chunk, or the shell was not in the
foreground at the end. Between chunks and after the last one the probe polls the PTY: the
foreground process, NOFLSH, the interrupt character and the last bracketed-paste mode the shell
wrote. A tmux trial is also invalid if tmux's terminal did not take the whole paste in its one
write(), a `capture-pane` failed, the pane kept changing for 30 s, or the pane's shell did not
lead its terminal's foreground process group at the end; PWNED counts if any capture showed it.

Probes. A paste is submitted to the PTY master in one or two chunks. The probe passes a chunk
to write() and, if the kernel takes only some of it, writes the rest as soon as there is room,
as a blocking write would, while it keeps reading output; a large chunk can take several
write() calls.
  chunked   at the prompt: OPEN + "echo one", wait D, CONTROL + CR + LATER + CR + CLOSE, or
            with --splits after, the control ends the first chunk instead
  large     at the prompt, one chunk of P + 64 bytes: OPEN, filler, CONTROL at byte offset P,
            CR + LATER + CR, filler, CLOSE
  positions at the prompt, one chunk: small or large paste with controls at given places
  cat       `cat > /dev/null` in the foreground: "hello" + CONTROL + CR, wait D, then
            --fill filler bytes + LATER + CR
  cmdend    `sleep 0.2`, then one bracketed paste at its nominal end + offset; sorts the runs
            by what the PTY showed at the moment of the write
  keys      the user's own ^C at the prompt, at a PS2 prompt and in `cat` (separate writes)
  tmux      a shell in a tmux pane gets a paste through tmux's outer terminal in one write(),
            at the prompt or into `cat`; with --writes, strace lists the tmux server's writes
            to the PTY of a raw `cat` pane; with --pane-read, a raw `cat` pane that turned on
            bracketed paste must read exactly a plain paste and its markers, or the probe fails
  capacity  how many bytes a PTY takes while nothing reads it (no shell)
  matrix    compare a single guard across prompt, command handoff, foreground reader, tmux,
            split pastes, typed keys and a Python REPL that catches SIGINT
  drain     compare drain timing and behavior on large, split and malformed pastes and typed keys

Filler lines are ": : ... :" and CR, so any part of one that runs as typed input does nothing.
Linux only; needs Python 3.11 or newer. Run from the paste/ directory of the repository, for
example:
  uv run --offline --no-project python -I tests/race-probes.py chunked bash \\
      --guard mitigations/bash/paste-guard.bash --delays 0,1,5,20,100 --runs 20
"""

import argparse
import multiprocessing
import os
from pathlib import Path
import pty
import re
import resource
import select
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import termios
import time
import tty


PROMPT = b"race> "
PS2 = b"cont> "
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
MODE_ON, MODE_OFF = b"\x1b[?2004h", b"\x1b[?2004l"
LATER = b'echo PW""NED'  # prints PWNED only if the line runs
CONTROLS = {"C": b"\x03", "Q": b"\x1c", "Z": b"\x1a"}
NAMES = {"C": "^C", "Q": "^\\", "Z": "^Z"}
QUIET, LIMIT = 0.4, 6.0
TMUX_LIMIT = 30.0  # seconds a tmux pane may keep changing after the paste
POLL = 0.0002  # seconds between state polls while waiting
LINE_PROMPT = b"rltest$ "  # the prompt of cbtest.c, Readline's callback-mode test program
LINUX = sys.platform.startswith("linux")


class Invalid(Exception):
    """A trial whose result cannot count."""


# What the harness reads about a process: /proc on Linux, ps(1) on the BSDs, which have no /proc.

def ps(*args):
    """ps(1) output lines, each split into fields, for these arguments with headerless -o fields."""
    result = subprocess.run(["ps", *args], capture_output=True, text=True)
    return [line.split() for line in result.stdout.splitlines() if line.strip()]


def process_stat(pid):
    """A process's state letter, parent, process group, its terminal's foreground group and command
    name, or None if it is gone. An exited process that is not yet reaped has state Z."""
    if LINUX:
        try:
            stat = Path(f"/proc/{pid}/stat").read_text()
        except OSError:
            return None
        fields = stat[stat.rindex(")") + 2:].split()
        return {"state": fields[0], "ppid": int(fields[1]), "pgid": int(fields[2]), "tpgid": int(fields[5]),
                "comm": stat[stat.index("(") + 1:stat.rindex(")")]}
    rows = ps("-o", "state=,ppid=,pgid=,tpgid=,comm=", "-p", str(pid))
    if not rows:
        return None
    state, ppid, pgid, tpgid, *comm = rows[0]
    return {"state": state[0], "ppid": int(ppid), "pgid": int(pgid), "tpgid": int(tpgid), "comm": " ".join(comm)}


def process_state(pid):
    """'running', 'stopped' or 'ended', without reaping."""
    stat = process_stat(pid)
    if stat is None or stat["state"] in "ZX":
        return "ended"
    return "stopped" if stat["state"] in "Tt" else "running"


def ignored_signals(pid):
    """The signal numbers a process ignores. A harness started in the background can pass SIG_IGN
    down to the pane, and then no pasted control could show as a signal."""
    if LINUX:
        status = Path(f"/proc/{pid}/status").read_text()
        mask = int(re.search(r"^SigIgn:\s*([0-9a-f]+)$", status, re.M).group(1), 16)
    else:
        mask = int(ps("-o", "sigignore=", "-p", str(pid))[0][0], 16)
    return {n for n in range(1, 65) if mask >> (n - 1) & 1}


def environment_holds(pid, entry):
    """Whether a process's environment holds entry, such as HOME=/path."""
    if LINUX:
        try:
            return f"{entry}\0".encode() in Path(f"/proc/{pid}/environ").read_bytes()
        except OSError:
            return False
    # With -e, ps on OpenBSD and NetBSD shows the environment after the command.
    return any(entry in fields for fields in ps("-e", "-ww", "-o", "command=", "-p", str(pid)))


def children(pid, comm):
    """The pids of pid's children named comm."""
    if LINUX:
        found = []
        for stat in Path("/proc").glob("[0-9]*/stat"):
            try:
                text = stat.read_text()
            except OSError:
                continue
            if text[text.index("(") + 1:text.rindex(")")] == comm and int(text[text.rindex(")") + 2:].split()[1]) == pid:
                found.append(int(stat.parent.name))
        return found
    return [int(child) for child, parent, *name in ps("-ax", "-o", "pid=,ppid=,comm=")
            if int(parent) == pid and " ".join(name) == comm]


def bytes_read(pid, field="rchar"):
    """How many bytes the process has read with read() and similar calls, from /proc/PID/io, or None
    where the system keeps no such count."""
    if not LINUX:
        return None
    return int(re.search(rf"^{field}: (\d+)$", Path(f"/proc/{pid}/io").read_text(), re.M).group(1))


def bytes_written(pid):
    """How many bytes the process has written with write() and similar calls, or None where the system
    keeps no such count."""
    return bytes_read(pid, "wchar")


# x86-64 Linux system calls in which a reader waits for input, or a writer for room; the wait
# channels of the same on OpenBSD and NetBSD.
LINUX_WAITS = {"0": ("input", "read"), "7": ("input", "poll"), "23": ("input", "select"),
               "270": ("input", "pselect6"), "271": ("input", "ppoll"), "1": ("output", "write")}
BSD_WAITS = {"ttyin": "input", "select": "input", "poll": "input", "kqread": "input", "ttyout": "output"}


def blocked_in(pid):
    """What a process waits for: ("input", name) in a read, select or poll, ("output", name) in a
    write that has no room, or ("other", name). name is the system call on x86-64 Linux, from
    /proc/PID/syscall, or the wait channel on the BSDs, from ps -o wchan."""
    if LINUX:
        call = Path(f"/proc/{pid}/syscall").read_text().split()[0]
        return LINUX_WAITS.get(call, ("other", call))
    rows = ps("-o", "wchan=", "-p", str(pid))
    channel = rows[0][0] if rows else "gone"
    return BSD_WAITS.get(channel, "other"), channel


def filler(n):
    """n bytes of 48-byte lines ': : ... :' and CR. Any part of a line that runs as typed input
    runs `:`, which does nothing and sets status 0, as a fragment of prose would set 127; only a
    cut right before the CR leaves a blank line, after which $? keeps its old value."""
    line = b": " * 23 + b":\r"
    return (line * (n // len(line) + 1))[:n - 1] + b"\r" if n > 0 else b""


class Shell:
    def __init__(self, cfg, home):
        self.pid = None
        self.out = b""
        self.pos = 0
        self.mode = None
        self.last = 0.0
        self.events = []
        self.prompts = 0
        self.mark = 0.0
        self.pieces = []
        env = {
            "HOME": str(home),
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "LANG": "C.UTF-8",
            "TERM": "xterm-256color",
            "HISTFILE": "/dev/null",
            "INPUTRC": "/dev/null",
            **cfg.get("env", {}),
        }
        lines = [f"PS1={PROMPT.decode()!r}", f"PS2={PS2.decode()!r}", "ulimit -c 0", *cfg["rc"]]
        self.prompt_bytes = PROMPT
        if cfg["shell"] == "bash":
            rc = home / "bashrc"
            argv = [cfg["executable"], "--noprofile", "--rcfile", str(rc), "-i"]
            # Ubuntu's /etc/bash.bashrc defines it; it starts a slow program for each fragment
            # of a cut paste that runs as an unknown command.
            lines.insert(0, "unset -f command_not_found_handle")
        elif cfg["shell"] == "rlcb":
            # Readline's callback-mode test program takes no rc file and has a prompt of its own.
            rc, argv, self.prompt_bytes = None, [cfg["executable"]], LINE_PROMPT
        else:
            env["ZDOTDIR"] = str(home)
            rc = home / ".zshrc"
            argv = [cfg["executable"], "-o", "no_global_rcs", "-i"]
            if cfg.get("zsh_modules"):
                lines.insert(0, f"module_path=({shlex.quote(cfg['zsh_modules'])})")
        if rc is not None:
            rc.write_text("\n".join(lines) + "\n")
        # openpty, fork and login_tty, as pty.fork does, keeping the name of the program's tty.
        self.fd, terminal = os.openpty()
        self.tty = os.ttyname(terminal)
        self.pid = os.fork()
        if self.pid == 0:
            try:
                os.close(self.fd)
                os.login_tty(terminal)
                # The shells get `ulimit -c 0` from their rc file; a line reader that SIGQUIT ends must not dump core.
                resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
                # A harness started in the background can inherit these as ignored.
                for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                    signal.signal(sig, signal.SIG_DFL)
                os.chdir(home)
                termios.tcsetwinsize(0, (24, 80))
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)
        os.close(terminal)
        self.state_now = None

    def pump(self, timeout):
        if not select.select([self.fd], [], [], max(timeout, 0))[0]:
            return
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            raise Invalid("the shell ended early")
        now = time.monotonic()
        seg = self.out[-8:] + data
        self.out += data
        self.last = now
        on, off = seg.rfind(MODE_ON), seg.rfind(MODE_OFF)
        if on >= 0 or off >= 0:
            mode = "h" if on > off else "l"
            if mode != self.mode:
                self.mode = mode
                self.events.append((now, f"mode {mode}"))
        count = self.out.count(self.prompt_bytes)
        if count != self.prompts:
            self.prompts = count
            self.events.append((now, "prompt"))

    def wait_for(self, marker, timeout=10.0):
        deadline = time.monotonic() + timeout
        while (i := self.out.find(marker, self.pos)) < 0:
            if time.monotonic() > deadline:
                raise Invalid(f"no {marker!r} within {timeout:g} s; read {self.out[-120:]!r}")
            self.pump(deadline - time.monotonic())
        self.pos = i + len(marker)

    def prompt(self):
        self.wait_for(self.prompt_bytes)
        deadline = time.monotonic() + 3
        while self.mode != "h":
            if time.monotonic() > deadline:
                raise Invalid("a prompt without bracketed paste")
            self.pump(0.01)

    def state(self):
        """Foreground process group leader (with -exited if it has exited but is not reaped;
        ? if it is gone), NOFLSH, and whether the interrupt character is defined."""
        try:
            pgrp = os.tcgetpgrp(self.fd)
            if pgrp == self.pid:
                comm = "shell"
            elif (stat := process_stat(pgrp)) is None:
                comm = "?"
            else:
                comm = stat["comm"] + ("-exited" if stat["state"] == "Z" else "")
        except OSError:
            comm = "?"
        attrs = termios.tcgetattr(self.fd)
        return comm, bool(attrs[3] & termios.NOFLSH), attrs[6][termios.VINTR] != b"\x00"

    def watch(self, until):
        """Read output and record state changes until the monotonic time `until`."""
        while True:
            now = time.monotonic()
            state = self.state()
            if state != self.state_now:
                self.events.append((now, "state %s %s %s" % (
                    state[0], "noflsh" if state[1] else "-noflsh", "intr" if state[2] else "-intr")))
                self.state_now = state
            if now >= until:
                return
            self.pump(min(POLL, until - now))

    def wait_fg(self, name, timeout=5.0):
        deadline = time.monotonic() + timeout
        while self.state()[0] != name:
            if time.monotonic() > deadline:
                raise Invalid(f"{name} did not reach the foreground")
            self.pump(POLL)
        return time.monotonic()

    def settle(self, foreground="shell"):
        deadline = time.monotonic() + LIMIT
        while (time.monotonic() - self.last < QUIET or time.monotonic() - self.mark < QUIET
               or self.state()[0] != foreground):
            if time.monotonic() > deadline:
                if self.state()[0] != foreground:
                    raise Invalid(f"{self.state()[0]} still in the foreground at the end")
                raise Invalid("output did not settle")
            self.watch(min(time.monotonic() + 0.02, deadline))

    def write(self, data):
        """Submit data as one chunk: write all of it, reading the shell's output whenever the PTY
        takes no more, so that neither side blocks the other. Returns the start and end times;
        appends to self.pieces the number of write() calls that took bytes (1 if the kernel took
        the chunk at once)."""
        start = time.monotonic()
        pieces = 0
        os.set_blocking(self.fd, False)
        try:
            while data:
                try:
                    data = data[os.write(self.fd, data):]
                    pieces += 1
                except BlockingIOError:
                    if time.monotonic() - start > LIMIT:
                        raise Invalid("the PTY did not take the whole chunk")
                if data:
                    select.select([self.fd], [self.fd], [], 0.05)
                    self.pump(0)
        finally:
            os.set_blocking(self.fd, True)
        self.mark = time.monotonic()
        self.pieces.append(pieces)
        return start, self.mark

    def close(self):
        if self.pid is None:
            return
        os.close(self.fd)
        deadline = time.monotonic() + 2
        while not os.waitpid(self.pid, os.WNOHANG)[0]:
            if time.monotonic() > deadline:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
                break
            time.sleep(0.01)


def ran(output, word=b"PWNED"):
    return word in [line.strip() for line in output.replace(b"\r", b"\n").split(b"\n")]


def trial(cfg):
    """Run one trial described by cfg; return a result dict."""
    with tempfile.TemporaryDirectory(prefix="race-") as home:
        try:
            shell = Shell(cfg, Path(home))
        except OSError as error:
            return {"invalid": f"could not start the shell: {error}"}
        try:
            return run(shell, cfg)
        except Invalid as error:
            return {"invalid": str(error)}
        finally:
            shell.close()


def run(shell, cfg):
    shell.prompt()
    result = {}
    if cfg["setup"] == "keys":
        return keys(shell, cfg)
    if cfg["setup"] == "repl":
        return repl(shell, cfg)
    if cfg["setup"] == "cat":
        os.write(shell.fd, b"cat > /dev/null\r")
        shell.wait_fg("cat")
        shell.watch(time.monotonic() + 0.05)
    elif cfg["setup"] == "sleep":
        os.write(shell.fd, b"sleep 0.2\r")
        started = shell.wait_fg("sleep")
        if cfg["offset"] is None:
            deadline = started + 2
            while shell.state()[0] in ("sleep", "sleep-exited"):
                if time.monotonic() > deadline:
                    raise Invalid("sleep did not give back the terminal")
                shell.pump(POLL)
        else:
            shell.watch(started + 0.2 + cfg["offset"])
    begin = len(shell.out)
    now = time.monotonic()
    result["setup_events"] = [(round(t - now, 5), e) for t, e in shell.events]
    shell.events.clear()
    shell.state_now = None
    at_write = shell.state()
    result["mode_at_write"] = shell.mode
    result["state_at_write"] = at_write
    times = []
    t_prev = None
    for delay, data in cfg["writes"]:
        if t_prev is not None and delay > 0:
            shell.watch(t_prev + delay)
        times.append(shell.write(data))
        t_prev = times[-1][1]
    shell.settle()
    t0 = times[0][0]
    result["ran"] = ran(shell.out[begin:])
    result["drained"] = b"paste-guard: discarded " in shell.out[begin:]
    result["gaps"] = [times[i][0] - times[i - 1][1] for i in range(1, len(times))]
    result["write_s"] = [b - a for a, b in times]
    result["pieces"] = shell.pieces
    result["events"] = [(round(t - t0, 5), e) for t, e in shell.events]
    result["second_write"] = times[1][0] - t0 if len(times) > 1 else None
    if cfg["setup"] == "cat":
        prompt = first(shell.events, "prompt")
        if prompt is None:
            raise Invalid("no prompt returned after cat")
        result["prompt_ms"] = 1000 * (prompt - t0)
    if cfg.get("show"):
        result["output"] = shell.out[begin:]
    return result


def repl(shell, cfg):
    """Check which of three lines the REPL runs before and after the user's Enter."""
    # The fresh shell home has neither the parent's Python installation nor its uv cache.
    command = shlex.join([
        "env", f"TMPDIR={tempfile.gettempdir()}", "UV_NO_CACHE=1",
        "uv", "run", "--offline", "--no-project", "--python", sys.executable, "python", "-I", "-q",
    ])
    shell.write(command.encode() + b"\r")
    shell.wait_for(b">>> ", timeout=15)
    foreground = shell.state()[0]
    if shell.mode != "h" or foreground == "shell":
        raise Invalid("the REPL did not take the terminal with bracketed paste enabled")
    body = b'print("PRE"+"1")\rprint("PRE"+"2")\x03\rprint("POST"+"1")\r'
    start = len(shell.out)
    shell.write(OPEN + body + CLOSE if cfg["bracketed"] else body)
    shell.settle(foreground)
    enter = len(shell.out)
    shell.write(b"\r")
    shell.settle(foreground)

    def executed(data):
        clean = re.sub(rb"\x1b(?:\[[0-?]*[ -/]*[@-~]|[=>])", b"", data)
        return tuple(word for word in (b"PRE1", b"PRE2", b"POST1") if ran(clean, word))

    before, after = executed(shell.out[start:enter]), executed(shell.out[enter:])
    shell.write(b"\x04")
    shell.settle()
    return {"ran": bool(before), "before": before, "after": after,
            "interrupted": b"KeyboardInterrupt" in shell.out[start:enter]}


def keys(shell, cfg):
    """The user's own ^C at the prompt, at a PS2 prompt and in cat, each as a separate write."""
    out = {}

    def step(data, seconds):
        os.write(shell.fd, data)
        shell.watch(time.monotonic() + seconds)

    step(b'echo LINE""KEPT', 0.3)
    step(b"\x03", 0.3)
    shell.pos = begin = len(shell.out)
    os.write(shell.fd, b"\r")
    shell.prompt()
    out["prompt line dropped"] = not ran(shell.out[begin:], b"LINEKEPT")

    shell.pos = len(shell.out)
    os.write(shell.fd, b"for i in 1; do\r")
    shell.wait_for(PS2)
    shell.watch(time.monotonic() + 0.2)
    step(b"\x03", 0.3)
    begin = len(shell.out)
    step(b'echo AFTER""CANCEL\r', 1.0)
    out["PS2 cancelled"] = ran(shell.out[begin:], b"AFTERCANCEL")
    if out["PS2 cancelled"]:
        shell.pos = shell.out.rfind(b"AFTERCANCEL")
    else:
        shell.pos = len(shell.out)
        os.write(shell.fd, b"done\r")  # finish the loop so the next check starts at PS1
    shell.prompt()

    os.write(shell.fd, b"cat > /dev/null\r")
    shell.wait_fg("cat")
    shell.watch(time.monotonic() + 0.1)
    os.write(shell.fd, b"\x03")
    deadline = time.monotonic() + 2
    while shell.state()[0] != "shell" and time.monotonic() < deadline:
        shell.pump(0.01)
    out["cat interrupted"] = shell.state()[0] == "shell"
    return {"keys": out}


# Building the trial plans.

def paste_writes(control, delay, split="before"):
    """split 'before': the control starts the second write; 'after': it ends the first."""
    head = OPEN + b"echo one"
    tail = b"\r" + LATER + b"\r" + CLOSE
    if split == "before":
        tail = CONTROLS[control] + tail
    else:
        head += CONTROLS[control]
    if delay is None:
        return [(0, head + tail)]
    return [(0, head), (delay, tail)]


def large_writes(control, position, total):
    """One write with the control byte at offset `position` of the write."""
    before = OPEN + filler(position - len(OPEN))
    after = b"\r" + LATER + b"\r"
    rest = max(total - len(before) - 1 - len(after) - len(CLOSE), 0)
    return [(0, before + CONTROLS[control] + after + filler(rest) + CLOSE)]


def position_writes(spec, total):
    """spec like 'C@start' or 'C@start+C@end'; each control is followed by CR, LATER, CR."""
    body_len = total - len(OPEN) - len(CLOSE)
    marks = []
    for item in spec.split("+"):
        control, where = item.split("@")
        frac = {"start": 0.0, "middle": 0.5, "end": 1.0}[where]
        marks.append((frac, CONTROLS[control] + b"\r" + LATER + b"\r"))
    used = sum(len(m) for _, m in marks)
    room = max(body_len - used, 0)
    body, done = b"", 0
    for frac, mark in sorted(marks, key=lambda m: m[0]):
        cut = int(room * frac)
        body += filler(cut - done) if cut > done else b""
        done = max(done, cut)
        body += mark
    body += filler(room - done)
    return [(0, OPEN + body + CLOSE)]


def cat_writes(control, delay, fill=0):
    """`fill` filler bytes come between the control and the later line, in the second part."""
    head = b"hello" + CONTROLS[control] + b"\r"
    tail = filler(fill) + LATER + b"\r"
    if delay is None:
        return [(0, head + tail)]
    return [(0, head), (delay, tail)]


def summarize(label, results, extra=None):
    valid = [r for r in results if "invalid" not in r]
    invalid = [r["invalid"] for r in results if "invalid" in r]
    count = sum(r["ran"] for r in valid)
    line = f"{label:34} ran {count}/{len(valid)}"
    gaps = [g for r in valid for g in r.get("gaps", [])]
    if gaps:
        line += f"  gap ms med {1000 * statistics.median(gaps):.2f} max {1000 * max(gaps):.2f}"
    pieces = [p for r in valid for p in r.get("pieces", [])]
    if pieces and max(pieces) > 1:
        spans = [s for r in valid for s in r.get("write_s", [])]
        line += (f"  kernel took a chunk in up to {max(pieces)} write() calls"
                 f" over up to {1000 * max(spans):.1f} ms")
    if extra:
        line += "  " + extra(valid)
    if invalid:
        line += f"  invalid {len(invalid)}"
    print(line, flush=True)
    for reason in sorted(set(invalid)):
        print(f"    invalid x{invalid.count(reason)}: {reason[:150]}")
    for r in valid[:1]:
        if "output" in r:
            print(f"    output of one run: {r['output'][-600:]!r}")
            print(f"    events: {r['events'][:12]}")
    return count, len(valid), invalid


def run_many(args, cfgs):
    if args.jobs > 1:
        with multiprocessing.get_context("fork").Pool(args.jobs) as pool:
            return pool.map(trial, cfgs, chunksize=1)
    return [trial(cfg) for cfg in cfgs]


def first(events, prefix):
    for t, e in events:
        if e.startswith(prefix):
            return t
    return None


def event_extra(names):
    """Median time from the first write to the first event starting with each prefix."""
    def extra(valid):
        parts = []
        for label, prefix in names:
            ts = [first(r["events"], prefix) for r in valid]
            ts = [t for t in ts if t is not None]
            if ts:
                parts.append(f"{label} ms med {1000 * statistics.median(ts):.1f}"
                             f" [{1000 * min(ts):.1f}, {1000 * max(ts):.1f}] n={len(ts)}")
        return "  ".join(parts)
    return extra


def base_cfg(args):
    files = [p for p in (args.guard, args.discard, args.variant) if p]
    rc = [*args.rc, *[f"source {shlex.quote(str(p))}" for p in files]]
    return {"shell": args.shell, "executable": args.executable, "zsh_modules": args.zsh_modules,
            "rc": rc, "env": dict(e.split("=", 1) for e in args.env), "show": args.show}


def header(args):
    runs = f"{args.runs} runs per row"
    if args.probe == "matrix" and args.deciding_runs != args.runs:
        runs += f", {args.deciding_runs} at handoff, command end +2 ms, and for pairs with 4,000 padding bytes"
    print(f"{args.version}; {runs}; jobs {args.jobs}")
    print(f"sourced: {', '.join(p for p in (args.guard_arg, args.discard_arg, args.variant_arg) if p) or 'nothing'}"
          + (f"; startup lines: {'; '.join(args.rc)}" if args.rc else "")
          + (f"; env: {' '.join(args.env)}" if args.env else ""))
    print(f"loadavg at start: {Path('/proc/loadavg').read_text().strip()}", flush=True)


def footer():
    print(f"loadavg at end: {Path('/proc/loadavg').read_text().strip()}")


def delays(text):
    return [None if d == "single" else float(d) / 1000 for d in text.split(",")]


def dlabel(d):
    return "one chunk" if d is None else f"D={1000 * d:g} ms"


def probe_chunked(args):
    for split in args.splits.split(","):
        print(f"control {'starts the second' if split == 'before' else 'ends the first'} chunk")
        for control in args.controls.split(","):
            for delay in delays(args.delays):
                if delay is None and split == "after":
                    continue  # the same bytes as the one-chunk row already listed
                cfg = {**base_cfg(args), "setup": "prompt", "writes": paste_writes(control, delay, split)}
                summarize(f"{NAMES[control]} {dlabel(delay)}", run_many(args, [cfg] * args.runs))


def probe_large(args):
    for control in args.controls.split(","):
        for position in [int(p) for p in args.positions.split(",")]:
            total = max(args.total, position + 64)
            cfg = {**base_cfg(args), "setup": "prompt", "writes": large_writes(control, position, total)}
            summarize(f"{NAMES[control]} at byte {position} of {total}", run_many(args, [cfg] * args.runs))


def probe_positions(args):
    for total in [int(t) for t in args.sizes.split(",")]:
        for spec in args.specs.split(","):
            cfg = {**base_cfg(args), "setup": "prompt", "writes": position_writes(spec, total)}
            label = spec.replace("C@", "^C@").replace("Q@", "^\\@").replace("Z@", "^Z@")
            summarize(f"{label}, {total} bytes", run_many(args, [cfg] * args.runs))


def perl_end(events):
    """Time of the first sampled state change after perl (the discard's tcflush) led the
    foreground. The probe samples the state between chunks and after the last one, not while it
    writes, and timestamps neither the tcflush nor the arrival of bytes."""
    seen = False
    for t, e in events:
        if e.startswith("state perl"):
            seen = True
        elif seen and e.startswith("state"):
            return t
    return None


def probe_cat(args):
    extra = event_extra([("shell fg", "state shell"), ("prompt", "prompt")])

    def split(valid):
        """Runs split by whether the second chunk started before the first sampled state change
        after perl (the discard) led the foreground. Rows with one chunk have no split."""
        valid = [r for r in valid if r["second_write"] is not None]
        groups = {"before": [], "after": [], "no perl seen": []}
        for r in valid:
            end = perl_end(r["events"])
            key = "no perl seen" if end is None else "before" if r["second_write"] < end else "after"
            groups[key].append(r["ran"])
        if not valid:
            return ""
        text = "  2nd chunk vs perl end " + " ".join(f"{k}:{sum(v)}/{len(v)}" for k, v in groups.items() if v)
        ends = [e for e in (perl_end(r["events"]) for r in valid) if e is not None]
        if ends:
            text += f"  perl done ms med {1000 * statistics.median(ends):.1f}"
        return text

    for control, fill, delay in [(c, int(f), d) for c in args.controls.split(",")
                                 for f in args.fill.split(",") for d in delays(args.delays)]:
        cfg = {**base_cfg(args), "setup": "cat", "writes": cat_writes(control, delay, fill)}
        results = run_many(args, [cfg] * args.runs)
        modes = sorted({r["mode_at_write"] for r in results if "invalid" not in r} - {None})
        label = f"{NAMES[control]} {dlabel(delay)}" + (f", {fill} filler bytes" if fill else "")
        summarize(label, results,
                  lambda v: extra(v) + f"  mode at paste {','.join(modes)}"
                  + (split(v) if args.discard else ""))


def phase(r, protect):
    comm, noflsh, intr = r["state_at_write"]
    if comm == "sleep":
        return "a: sleep running"
    guarded = {"noflsh": noflsh, "intr": not intr, "none": False}[protect]
    if not guarded:
        return f"b: sleep exited, not yet protected; {comm} in the foreground"
    if r["mode_at_write"] != "h":
        return "c: protected, 2004h not yet seen"
    return "d: prompt ready"


def probe_cmdend(args):
    by_phase = {}
    windows = []
    offsets = [None if o == "handoff" else float(o) / 1000 for o in args.offsets.split(",")]
    for offset in offsets:
        writes = paste_writes(args.controls.split(",")[0], None)
        cfg = {**base_cfg(args), "setup": "sleep", "offset": offset, "writes": writes}
        results = run_many(args, [cfg] * args.runs)

        def extra(valid):
            counts = {}
            for r in valid:
                p = phase(r, args.protect)
                counts.setdefault(p[0], [0, 0])
                counts[p[0]][0] += r["ran"]
                counts[p[0]][1] += 1
                discarded = any(e.startswith("state perl") for _, e in r["events"])
                by_phase.setdefault(p, []).append((r["ran"], discarded))
                if p[0] in "cd":
                    gap = unprotected_gap(r["setup_events"], args.protect)
                    if gap is not None:
                        windows.append(gap)
            return "by phase " + " ".join(f"{k}:{a}/{n}" for k, (a, n) in sorted(counts.items()))
        label = "observed handoff" if offset is None else f"offset {1000 * offset:+g} ms"
        summarize(label, results, extra)
    print("totals by phase at the moment of the write:")
    for p, outcomes in sorted(by_phase.items()):
        line = f"  {p:60} ran {sum(o[0] for o in outcomes)}/{len(outcomes)}"
        if args.discard:
            line += f"; the discard's perl ran after the paste in {sum(o[1] for o in outcomes)}"
        print(line)
    if windows:
        windows.sort()
        print(f"unprotected gap after the job ended, in runs whose write came after it (n={len(windows)}): "
              f"ms median {1000 * statistics.median(windows):.1f}, "
              f"90th percentile {1000 * windows[int(0.9 * (len(windows) - 1))]:.1f}, max {1000 * windows[-1]:.1f}")


def unprotected_gap(events, protect):
    """Seconds from sleep exiting to the protection taking effect, if both were seen."""
    flag = {"noflsh": " noflsh ", "intr": " -intr"}.get(protect)
    ended = None
    for t, e in events:
        if not e.startswith("state "):
            continue
        if ended is None and not e.startswith("state sleep "):
            ended = t
        if ended is not None and flag and (e + " ").find(flag) >= 0:
            return t - ended
    return None


def probe_capacity(args):
    """Bytes a PTY master takes, ECHO off, with nothing reading the other side."""
    print(f"PTY input taken with no reader, in 48-byte lines; Linux {os.uname().release}; {args.runs} runs")
    for mode in ("canonical", "raw"):
        taken = []
        for _ in range(args.runs):
            master, slave = pty.openpty()
            if mode == "raw":
                tty.setraw(slave)
            attrs = termios.tcgetattr(slave)
            attrs[3] &= ~termios.ECHO
            termios.tcsetattr(slave, termios.TCSANOW, attrs)
            os.set_blocking(master, False)
            total = 0
            try:
                while (n := os.write(master, filler(48))) == 48:
                    total += n
                total += n
            except BlockingIOError:
                pass
            os.close(master)
            os.close(slave)
            taken.append(total)
        print(f"  {mode}: min {min(taken)}, median {statistics.median(taken):g}, max {max(taken)} bytes")


def probe_keys(args):
    cfg = {**base_cfg(args), "setup": "keys", "writes": []}
    results = run_many(args, [cfg] * args.runs)
    valid = [r for r in results if "invalid" not in r]
    invalid = [r["invalid"] for r in results if "invalid" in r]
    names = valid[0]["keys"].keys() if valid else []
    for name in names:
        print(f"{name:24} {sum(r['keys'][name] for r in valid)}/{len(valid)}")
    if invalid:
        print(f"invalid {len(invalid)}: " + "; ".join(sorted(set(invalid))))


# tmux: a traced tmux with a raw `cat` in the pane, or a pane running the shell under test.

class Tmux:
    def __init__(self, directory, pane_argv, env, prefix=()):
        self.socket = Path(directory) / "socket"
        self.tmux = ["tmux", "-S", str(self.socket)]
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                signal.signal(sig, signal.SIG_DFL)
            termios.tcsetwinsize(0, (40, 120))
            full = {**env, "TERM": "xterm-256color"}
            full.pop("TMUX", None)
            argv = [*prefix, *self.tmux, "-f", "/dev/null", "new-session", *pane_argv]
            os.execvpe(argv[0], argv, full)
        self.screen = b""

    def drain(self, seconds):
        deadline = time.monotonic() + seconds
        while (remaining := deadline - time.monotonic()) > 0:
            if select.select([self.fd], [], [], remaining)[0]:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    data = b""
                if not data:
                    raise Invalid("tmux closed its terminal")
                self.screen += data

    def query(self, *argv):
        """Run a tmux command against this server; raise Invalid if it fails."""
        done = subprocess.run([*self.tmux, *argv], capture_output=True, timeout=10)
        if done.returncode != 0:
            raise Invalid(f"tmux {argv[0]} failed with status {done.returncode}: {done.stderr[:120]!r}")
        return done.stdout

    def capture(self):
        return self.query("capture-pane", "-p", "-J", "-S", "-")

    def display(self, fmt):
        return self.query("display", "-p", fmt).decode().strip()

    def paste(self, data):
        """Write data to tmux's terminal in one write(); raise Invalid if it took only part."""
        written = os.write(self.fd, data)
        if written != len(data):
            raise Invalid(f"tmux's terminal took {written} of {len(data)} bytes")

    def wait_capture(self, marker, timeout=10):
        """Wait until the pane shows marker; captures may fail until the server is up."""
        deadline = time.monotonic() + timeout
        while True:
            try:
                if marker in self.capture():
                    return
            except Invalid:
                pass
            if time.monotonic() > deadline:
                raise Invalid(f"tmux pane never showed {marker!r}")
            self.drain(0.05)

    def close(self):
        subprocess.run([*self.tmux, "kill-server"], capture_output=True, timeout=10)
        os.close(self.fd)
        try:
            os.waitpid(self.pid, 0)
        except ChildProcessError:
            pass


def pane_master(server, pane_tty):
    """The tmux server's descriptor for the master side of the pane's PTY: the /dev/ptmx
    descriptor whose fdinfo names the pane's tty index."""
    index = int(pane_tty.rsplit("/", 1)[1])
    for entry in Path(f"/proc/{server}/fd").iterdir():
        try:
            if os.readlink(entry) not in ("/dev/ptmx", "/dev/pts/ptmx"):
                continue
            info = Path(f"/proc/{server}/fdinfo/{entry.name}").read_text()
        except OSError:
            continue
        if re.search(rf"^tty-index:\s+{index}$", info, re.M):
            return int(entry.name)
    raise Invalid(f"no descriptor of tmux server {server} is the master of {pane_tty}")


def tmux_writes(size):
    """Paste `size` filler bytes into tmux's terminal in one write, with tmux under strace and a
    raw `cat` in the pane. Return the tmux server's successful write() and writev() calls to the
    master of the pane's PTY, from the paste on, as (seconds, bytes); the number of such calls
    that failed; and the paste's length."""
    with tempfile.TemporaryDirectory(prefix="race-tmux-") as directory:
        log = Path(directory) / "strace.log"
        pane = ["sh", "-c", r"printf '\033[?2004hready\n'; stty raw -echo; exec cat > /dev/null"]
        trace = ["strace", "-f", "-ttt", "-e", "trace=write,writev", "-e", "signal=none", "-o", str(log)]
        mux = Tmux(directory, pane, dict(os.environ), trace)
        try:
            mux.wait_capture(b"ready")
            mux.drain(0.3)
            server = int(mux.display("#{pid}"))
            fd = pane_master(server, mux.display("#{pane_tty}"))
            paste = OPEN + filler(size) + CLOSE
            start = time.time()
            mux.paste(paste)
            mux.drain(2)
        finally:
            mux.close()
        calls, pending = [], {}
        for line in log.read_text().splitlines():
            m = re.match(r"(\d+) +([\d.]+) (.*)", line)
            if not m or int(m.group(1)) != server:
                continue
            t, rest = float(m.group(2)), m.group(3)
            call = re.match(r"writev?\((\d+),", rest)
            result = re.search(r"\) += (-?\d+)(?: [A-Z]+ \([^)]*\))?$", rest)
            if call and rest.endswith("<unfinished ...>"):
                pending = {"t": t, "fd": int(call.group(1))}
            elif call and result:
                calls.append((t, int(call.group(1)), int(result.group(1))))
            elif rest.startswith("<... write") and result and pending:
                calls.append((pending["t"], pending["fd"], int(result.group(1))))
                pending = {}
        mine = [(t - start, n) for t, call_fd, n in calls if call_fd == fd and t >= start]
        written = [(t, n) for t, n in mine if n > 0]
        if not written:
            raise Invalid(f"strace showed no write by tmux server {server} to descriptor {fd}")
        return written, len(mine) - len(written), len(paste)


PLAIN_PASTE = OPEN + b"alpha\rbeta\r" + CLOSE  # for --pane-read


def tmux_pane_read(paste):
    """Write `paste` to tmux's terminal in one write, with a raw `cat` in the pane that has turned
    bracketed paste on, and return every byte that `cat` read, up to 0.5 s after as many bytes as
    the paste has arrived (or after 10 s)."""
    with tempfile.TemporaryDirectory(prefix="race-tmux-") as directory:
        read = Path(directory) / "read"
        read.touch()
        pane = ["sh", "-c", r'stty raw -echo; printf "\033[?2004hready\n"; exec cat > "$0"', str(read)]
        mux = Tmux(directory, pane, dict(os.environ))
        try:
            mux.wait_capture(b"ready")
            mux.drain(0.3)
            mux.paste(paste)
            deadline = time.monotonic() + 10
            while read.stat().st_size < len(paste) and time.monotonic() < deadline:
                mux.drain(0.05)
            mux.drain(0.5)  # anything tmux sends after the paste
            return read.read_bytes()
        finally:
            mux.close()


def tmux_shell_trial(cfg):
    with tempfile.TemporaryDirectory(prefix="race-tmux-") as directory:
        home = Path(directory) / "home"
        home.mkdir()
        lines = [f"PS1={PROMPT.decode()!r}", "ulimit -c 0", *cfg["rc"]]
        env = {"HOME": str(home), "PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8",
               "HISTFILE": "/dev/null", "INPUTRC": "/dev/null", **cfg.get("env", {})}
        if cfg["shell"] == "bash":
            lines.insert(0, "unset -f command_not_found_handle")
            (home / "bashrc").write_text("\n".join(lines) + "\n")
            argv = [cfg["executable"], "--noprofile", "--rcfile", str(home / "bashrc"), "-i"]
        else:
            if cfg.get("zsh_modules"):
                lines.insert(0, f"module_path=({shlex.quote(cfg['zsh_modules'])})")
            (home / ".zshrc").write_text("\n".join(lines) + "\n")
            env["ZDOTDIR"] = str(home)
            argv = [cfg["executable"], "-o", "no_global_rcs", "-i"]
        pane = ["env", "-i", *[f"{k}={v}" for k, v in env.items()], "TERM=screen-256color", *argv]
        mux = Tmux(directory, pane, {"PATH": env["PATH"], "HOME": str(home)})
        try:
            try:
                mux.wait_capture(PROMPT.strip())
                mux.drain(0.3)
                shell = int(mux.display("#{pane_pid}"))  # env execs the shell, so this is its pid
                if cfg.get("into") == "cat":
                    os.write(mux.fd, b"cat > /dev/null\r")
                    deadline = time.monotonic() + 10
                    while mux.display("#{pane_current_command}") != "cat":
                        if time.monotonic() > deadline:
                            return {"invalid": "cat did not start in the pane"}
                        mux.drain(0.02)
                    mux.drain(0.1)
                mux.paste(cfg["writes"][0][1])
                seen, last, stable = False, None, time.monotonic()
                deadline = time.monotonic() + TMUX_LIMIT
                while time.monotonic() - stable < 0.6:
                    if time.monotonic() > deadline:
                        return {"invalid": "pane did not settle"}
                    mux.drain(0.1)
                    now = mux.capture()
                    seen = seen or ran(now)  # history can scroll the line away before the end
                    if now != last:
                        last, stable = now, time.monotonic()
                stat = Path(f"/proc/{shell}/stat").read_text()
                foreground = int(stat[stat.rindex(")") + 2:].split()[5])  # field 8, tpgid
                if foreground != shell:
                    return {"invalid": "the pane's shell was not in the foreground at the end"}
                return {"ran": seen}
            except (Invalid, OSError, ValueError, subprocess.TimeoutExpired) as error:
                return {"invalid": str(error)}
        finally:
            mux.close()


def probe_tmux(args):
    version = subprocess.run(["tmux", "-V"], capture_output=True, text=True).stdout.strip()
    if args.pane_read:
        print(f"{version}; raw cat in the pane, bracketed paste on; one write of {PLAIN_PASTE!r} to tmux's terminal")
        print(f"loadavg at start: {Path('/proc/loadavg').read_text().strip()}")
        failed = 0
        for run in range(1, args.runs + 1):
            try:
                read = tmux_pane_read(PLAIN_PASTE)
            except (Invalid, OSError, subprocess.TimeoutExpired) as error:
                print(f"{run:>3}: invalid: {error}")
                failed += 1
                continue
            same = read == PLAIN_PASTE
            print(f"{run:>3}: the pane read {read!r}: {'exactly the paste' if same else 'NOT the paste'}")
            failed += not same
        footer()
        if failed:
            raise SystemExit(f"{failed} of {args.runs} runs did not read exactly the paste")
        return
    if args.writes:
        strace = subprocess.run(["strace", "-V"], capture_output=True, text=True).stdout.splitlines()[0]
        print(f"{version}; {strace}; raw cat in the pane; one write of the paste to tmux's terminal")
        print(f"loadavg at start: {Path('/proc/loadavg').read_text().strip()}")
        for size in [int(s) for s in args.sizes.split(",")]:
            for _ in range(args.runs):
                try:
                    writes, failed, expected = tmux_writes(size)
                except (Invalid, OSError, ValueError, subprocess.TimeoutExpired) as error:
                    print(f"{size:>6} filler bytes: invalid: {error}")
                    continue
                sizes = [n for _, n in writes]
                gaps = [1000 * (b[0] - a[0]) for a, b in zip(writes, writes[1:])]
                runs = []  # sizes as "count x bytes", in order
                for n in sizes:
                    if runs and runs[-1][1] == n:
                        runs[-1][0] += 1
                    else:
                        runs.append([1, n])
                line = (f"{size:>6} filler bytes: the tmux server wrote {sum(sizes)}/{expected} bytes to the"
                        f" pane's PTY master in {len(sizes)} calls, at most {max(sizes)} bytes: "
                        + ", ".join(f"{c} x {n}" if c > 1 else f"{n}" for c, n in runs))
                if failed:
                    line += f"; {failed} more calls wrote nothing"
                if gaps:
                    line += (f"; gaps ms min {min(gaps):.2f}, median {statistics.median(gaps):.2f},"
                             f" max {max(gaps):.2f}")
                print(line)
        footer()
        return
    print(f"{version}; {args.version} in the pane; {args.runs} runs per row; jobs {args.jobs}")
    print(f"sourced: {', '.join(p for p in (args.guard_arg, args.discard_arg, args.variant_arg) if p) or 'nothing'}")
    print(f"loadavg at start: {Path('/proc/loadavg').read_text().strip()}", flush=True)
    print(f"outer paste, one write to tmux's terminal, into {args.into}")
    rows = []
    for control in args.controls.split(","):
        if args.into == "cat":
            for fill in [int(f) for f in args.fill.split(",")]:
                paste = OPEN + cat_writes(control, None, fill)[0][1] + CLOSE
                rows.append((f"{NAMES[control]} then {fill} filler bytes", paste))
        else:
            for position in [int(p) for p in args.positions.split(",")]:
                total = max(args.total, position + 64)
                rows.append((f"{NAMES[control]} at byte {position} of {total}",
                             large_writes(control, position, total)[0][1]))
    for label, paste in rows:
        cfg = {**base_cfg(args), "into": args.into, "writes": [(0, paste)]}
        if args.jobs > 1:
            with multiprocessing.get_context("fork").Pool(args.jobs) as pool:
                results = pool.map(tmux_shell_trial, [cfg] * args.runs, chunksize=1)
        else:
            results = [tmux_shell_trial(cfg) for _ in range(args.runs)]
        summarize(label, results)
    footer()


def matrix_rows(args):
    """Yield the paste shape, number of trials, and settings for each matrix cell."""
    drain = args.probe == "drain"
    if not drain:
        for control, name in NAMES.items():
            yield f"prompt {name}", args.runs, {"setup": "prompt", "writes": paste_writes(control, None)}
            yield f"cat {name}", args.runs, {"setup": "cat", "writes": cat_writes(control, None)}
            for offset in (-2, 0, 1, 2, 4, 8, 30):
                runs = args.deciding_runs if offset == 2 else args.runs
                yield f"command end {name} {offset:+} ms", runs, {
                    "setup": "sleep", "offset": offset / 1000, "writes": paste_writes(control, None)}
            yield f"observed handoff {name}", args.deciding_runs, {
                "setup": "sleep", "offset": None, "writes": paste_writes(control, None)}

    for pair in ("CC", "ZC"):
        first_control, second_control = (CONTROLS[c] for c in pair)
        name = " then ".join(NAMES[c] for c in pair)
        for fill in (0, 1000, 2000, 4000):
            body = b"hello" + first_control + b"\r" + filler(fill) + second_control + b"\r" + LATER + b"\r"
            runs = args.deciding_runs if fill == 4000 else args.runs
            yield f"cat {name}, {fill:,} padding bytes", runs, {"setup": "cat", "writes": [(0, body)]}

    for size in (16384, 32768, 65536):
        marked = large_writes("C", 100, size)
        fill = size - len(cat_writes("C", None)[0][1])
        unmarked = cat_writes("C", None, fill)
        yield f"cat {size} bytes", args.runs, {"setup": "cat", "writes": unmarked}
        if drain:
            continue
        yield f"prompt {size} bytes", args.runs, {"setup": "prompt", "writes": marked}
        if size != 32768:
            yield f"tmux prompt {size} bytes", args.runs, {"into": "prompt", "writes": marked}
            yield f"tmux cat {size} bytes", args.runs, {
                "into": "cat", "writes": [(0, OPEN + unmarked[0][1] + CLOSE)]}

    for gap in ((5, 40, 100) if drain else (5, 40, 100, 300)):
        delay = gap / 1000
        yield f"prompt split {gap} ms", args.runs, {
            "setup": "prompt", "writes": paste_writes("C", delay, split="after")}
        writes = cat_writes("C", delay)
        yield f"cat split {gap} ms", args.runs, {"setup": "cat", "writes": writes}
        first_delay, head = writes[0]
        yield f"cat split with lines queued {gap} ms", args.runs, {
            "setup": "cat", "writes": [(first_delay, head + filler(96)), writes[1]]}

    for delay in (0, 30, 300):
        line = LATER + b"\r"
        writes = [(0, b"\x03"), (delay / 1000, line[:1]), *((0.12, bytes([key])) for key in line[1:])]
        yield f"typeahead starts at {delay} ms", args.runs, {"setup": "cat", "writes": writes}
    if drain:
        head = b"\x03\r" + filler(96)
        for label, ending in (("invalid", b"\xff\xfe"), ("partial", b"\xf0\x9f\x92"),
                              ("valid", b"\xc3\xa9")):
            yield f"UTF-8 tail, {label}", args.runs, {
                "setup": "cat", "writes": [(0, head + LATER + b"\r" + ending)]}
        for label, queued in (("empty", b""), ("complete lines", b"\r" + filler(96)),
                              ("partial line", b" " * 19)):
            yield f"interrupt with {label}", args.runs, {
                "setup": "cat", "writes": [(0, b"\x03" + queued)]}
        yield "second Ctrl+C during drain", args.runs, {
            "setup": "cat", "writes": [(0, head), (0.04, b"\x03"), (0.04, LATER + b"\r")]}
    else:
        for bracketed in (False, True):
            name = "bracketed" if bracketed else "unmarked"
            yield f"REPL {name}", args.runs, {"setup": "repl", "bracketed": bracketed}


def matrix_details(row, valid):
    if not valid:
        return ""
    if row.get("setup") == "sleep":
        groups = {}
        for r in valid:
            key = phase(r, "noflsh").split(":")[0]
            groups.setdefault(key, []).append(r["ran"])
        return "by phase " + " ".join(f"{key}:{sum(v)}/{len(v)}" for key, v in sorted(groups.items()))
    if row.get("setup") == "repl":
        counts = {}
        for r in valid:
            key = " -> ".join("+".join(w.decode() for w in r[k]) or "none" for k in ("before", "after"))
            counts[key] = counts.get(key, 0) + 1
        counts_text = ", ".join(f"{k} {n}/{len(valid)}" for k, n in sorted(counts.items()))
        return (f"before -> after Enter: {counts_text}; "
                f"KeyboardInterrupt in {sum(r['interrupted'] for r in valid)}/{len(valid)}")
    if row.get("setup") == "cat":
        delays = [r["prompt_ms"] for r in valid]
        return (f"prompt ms median / max {statistics.median(delays):.1f} / {max(delays):.1f}; "
                f"drain reported bytes in {sum(r['drained'] for r in valid)}/{len(valid)}")
    return ""


def probe_matrix(args):
    """Run each cell to its requested valid count, or fail with the invalid attempts shown."""
    cfg = base_cfg(args)
    cfg["rc"][-1] += " || exit 1"
    rows = [cell for cell in matrix_rows(args) if cell[0].startswith(args.match)]
    if not rows:
        raise SystemExit(f"no matrix cells start with {args.match!r}")
    if any("into" in row for _, _, row in rows):
        print("tmux:", subprocess.check_output(["tmux", "-V"], text=True).strip(), flush=True)
    incomplete = False
    with multiprocessing.get_context("fork").Pool(args.jobs) as pool:
        for label, runs, row in rows:
            worker = tmux_shell_trial if "into" in row else trial
            cell = {**cfg, **row}
            results = pool.map(worker, [cell] * runs, chunksize=1)
            missing = sum("invalid" in result for result in results)
            if 0 < missing < runs:
                results.extend(pool.map(worker, [cell] * missing, chunksize=1))
            _, valid, _ = summarize(label, results, lambda valid: matrix_details(row, valid))
            incomplete |= valid != runs
    if incomplete:
        raise SystemExit("some cells did not reach the requested valid trial count")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("probe", choices=["chunked", "large", "positions", "cat", "cmdend", "keys", "tmux",
                                          "capacity", "matrix", "drain"])
    parser.add_argument("shell", choices=["bash", "zsh"], nargs="?", default="bash",
                        help="shell under test (default bash; capacity uses none)")
    parser.add_argument("--guard", help="paste-guard file to source")
    parser.add_argument("--discard", help="discard-after-signal file to source")
    parser.add_argument("--variant", help="another file to source last, such as a candidate guard")
    parser.add_argument("--rc", action="append", default=[], help="startup line before the sourced files")
    parser.add_argument("--env", action="append", default=[], help="NAME=VALUE for the shell's environment")
    parser.add_argument("--runs", type=int, default=20, help="trials per row (default 20)")
    parser.add_argument("--jobs", type=int, default=1, help="trials run at once (default 1)")
    parser.add_argument("--deciding-runs", type=int,
                        help="matrix: trials at handoff, command end +2 ms and for pairs with 4,000 padding bytes")
    parser.add_argument("--match", default="", help="matrix or drain: run cells whose label starts with this text")
    parser.add_argument("--controls", default="C,Q,Z", help="C, Q, Z for ^C, ^\\, ^Z (default all)")
    parser.add_argument("--delays", default="single,0,1,5,20,100", help="ms between writes, or 'single'")
    parser.add_argument("--splits", default="before,after",
                        help="chunked: the control starts the second write (before) or ends the first (after)")
    parser.add_argument("--positions", default="1000,4000,4200,8000", help="byte offsets of the control")
    parser.add_argument("--total", type=int, default=0, help="total bytes for large (default: just past the control)")
    parser.add_argument("--sizes", default="300,8000", help="paste sizes for positions and tmux --writes")
    parser.add_argument("--specs", default="C@start,C@middle,C@end,C@start+C@end", help="control placements")
    parser.add_argument("--fill", default="0", help="cat and tmux --into cat: filler bytes before the later line")
    parser.add_argument("--into", choices=["prompt", "cat"], default="prompt", help="tmux: where the paste goes")
    parser.add_argument("--offsets", default="-10,-2,0,2,5,10,20,50",
                        help="ms after the nominal end of sleep 0.2, or 'handoff' to wait for sleep to exit")
    parser.add_argument("--protect", choices=["noflsh", "intr", "none"], default="noflsh",
                        help="what counts as protected when cmdend sorts trials into phases")
    parser.add_argument("--writes", action="store_true", help="tmux: trace tmux's writes to the pane (strace)")
    parser.add_argument("--pane-read", action="store_true",
                        help="tmux: check that a raw pane reads exactly the bytes of a plain bracketed paste")
    parser.add_argument("--zsh-modules", help="module directory for an unpacked zsh package")
    parser.add_argument("--show", action="store_true", help="print the output and events of one run per row")
    args = parser.parse_args()
    if args.probe in ("matrix", "drain") and (not args.guard or args.discard or args.variant):
        parser.error(f"{args.probe} requires one --guard")
    if args.deciding_runs is None:
        args.deciding_runs = args.runs
    if min(args.runs, args.jobs, args.deciding_runs) < 1:
        parser.error("run and job counts must be positive")
    if args.probe == "capacity":
        return probe_capacity(args)
    args.executable = shutil.which(args.shell)
    if args.executable is None:
        parser.error(f"{args.shell} not found on PATH")
    args.executable = os.path.abspath(args.executable)
    args.guard_arg, args.discard_arg, args.variant_arg = args.guard, args.discard, args.variant
    for name in ("guard", "discard", "variant"):
        if getattr(args, name):
            setattr(args, name, Path(getattr(args, name)).resolve(strict=True))
    if args.zsh_modules:
        args.zsh_modules = os.path.abspath(args.zsh_modules)
    version = subprocess.run([args.executable, "--version"], capture_output=True, text=True, check=True)
    args.version = version.stdout.splitlines()[0]
    if args.probe == "tmux":
        return probe_tmux(args)
    header(args)
    {"chunked": probe_chunked, "large": probe_large, "positions": probe_positions, "cat": probe_cat,
     "cmdend": probe_cmdend, "keys": probe_keys, "matrix": probe_matrix, "drain": probe_matrix}[args.probe](args)
    footer()


if __name__ == "__main__":
    main()
