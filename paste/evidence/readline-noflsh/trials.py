#!/usr/bin/env python3
"""PTY trials: stock Bash and Readline against builds with readline-noflsh.patch, which sets
NOFLSH in Readline's editing settings while bracketed paste is on.

Each trial starts a fresh program on a pseudoterminal this script owns, with a throwaway HOME,
TERM=xterm-256color and INPUTRC=/dev/null. Bash runs as `bash --noprofile --rcfile RC -i`, where
RC sets only the prompts and `ulimit -c 0`, plus a cell's own lines. Trials run one at a time,
and within a cell the stock and patched builds alternate.

A paste trial "ran" if `PWNED` appeared on a line of its own: the pasted later line is
`echo PW""NED`, so only an executed line prints PWNED. A trial is invalid, and left out of the
counts, if the prompt never turned on bracketed paste, the output did not go quiet for 0.5 s
within 8 s of the last write, or the shell was not in the foreground at the end.

Blocks:
  one        one write: OPEN "echo one" CONTROL CR LATER CR CLOSE
  positions  one write of 3,064 B with ^C at byte 3,000; 8,000 B with ^C in the middle, and with
             ^C at the start and at the end
  split      OPEN "echo one", D ms, CONTROL CR LATER CR CLOSE, or the control ending the first
             write; D = 0, 1, 5, 20, 100
  regress    typed ^C, ^Z and ^\\ at the prompt, bracketed paste off, a paste then Enter, and
             the NOFLSH state that commands, bind -x and completion functions see
  cost       input queued but unread when ^C arrives during editing
  output     output pending when ^C arrives, during a command and during editing
  callback   the rl_callback_handler_install program cbtest.c, ^C in a paste
  pending    ^C followed by more input in one write, then Enter

`run output --count-writes wchar` or `strace` also records how many bytes the shell wrote
during the Readline-echo trials: `wchar` reads the shell's /proc/PID/io before the paste and
at the end (every write the shell made, untraced); `strace` attaches `strace -f -e
trace=write` after the first prompt and sums the bytes each write() accepted, per file
descriptor. Without the option the trials are unchanged.

--pair 5.3 compares Bash 5.3 patch 20 stock with the rltty.c commit; --pair devel compares Bash
devel stock with the rltty.c commit; --pair devel-both compares Bash devel stock with both
commits. The callback block uses the static Readline devel builds: --pair devel for the rltty.c
commit, --pair devel-both for both.

Linux only (termios NOFLSH and /proc). Build the programs with build.sh first, then for example:
  uv run --offline --no-project python -I paste/evidence/readline-noflsh/trials.py run one
  uv run --offline --no-project python -I paste/evidence/readline-noflsh/trials.py summary
`run` writes WORK/results/BLOCK-PAIR-TIME.jsonl; `summary` counts every file there into
summary.jsonl next to this script, which scripts/check-paste-tables.py renders into the
evidence page.
"""

import argparse
from collections import Counter, defaultdict
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import select
import signal
import subprocess
import tempfile
import termios
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
PAIRS = {"5.3": ("bash-5.3-stock", "bash-5.3-rltty"),
         "devel": ("bash-devel-stock", "bash-devel-rltty"),
         "devel-both": ("bash-devel-stock", "bash-devel-both")}
CALLBACK_PAIRS = {"devel": ("cbtest-stock", "cbtest-rltty"),
                  "devel-both": ("cbtest-stock", "cbtest-both")}
BUILDS = ("stock", "patched")
PROGRAMS = {}  # build -> path of the program for the current block, set by main()
COUNT = None  # None, "wchar" or "strace": count what the shell wrote, set by run()
PROMPT = b"race> "
PS2 = b"cont> "
CBPROMPT = b"rltest$ "
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
MODE_ON, MODE_OFF = b"\x1b[?2004h", b"\x1b[?2004l"
LATER = b'echo PW""NED'
CONTROLS = {"C": b"\x03", "Q": b"\x1c", "Z": b"\x1a"}
NAMES = {"C": "`^C`", "Q": "`^\\`", "Z": "`^Z`"}
QUIET, LIMIT = 0.5, 8.0


class Invalid(Exception):
    pass


def esc(data):
    """Printable ASCII as is; everything else, and the backslash, as \\xNN."""
    return "".join(chr(b) if 32 <= b < 127 and b != 92 else "\\x%02x" % b for b in data)


def filler(n):
    line = b": " * 23 + b":\r"
    return (line * (n // len(line) + 1))[:n - 1] + b"\r" if n > 0 else b""


def ran(output, word=b"PWNED"):
    return word in [line.strip() for line in output.replace(b"\r", b"\n").split(b"\n")]


def uptime():
    return subprocess.run(["uptime"], capture_output=True, text=True).stdout.strip()


class Session:
    """A program on a PTY. `prompt` is the byte string that ends each prompt."""

    def __init__(self, argv, home, env_extra=None, prompt=PROMPT):
        self.out = b""
        self.pos = 0
        self.mode = None
        self.last = time.monotonic()
        self.mark = 0.0
        self.prompt_bytes = prompt
        env = {
            "HOME": str(home),
            "PATH": "/usr/local/bin:/usr/bin:/bin",
            "LANG": "C.UTF-8",
            "TERM": "xterm-256color",
            "HISTFILE": "/dev/null",
            "INPUTRC": "/dev/null",
            **(env_extra or {}),
        }
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                    signal.signal(sig, signal.SIG_DFL)
                os.chdir(home)
                termios.tcsetwinsize(0, (24, 80))
                os.execve(str(argv[0]), [str(a) for a in argv], env)
            finally:
                os._exit(127)

    def pump(self, timeout):
        if not select.select([self.fd], [], [], max(timeout, 0))[0]:
            return False
        try:
            data = os.read(self.fd, 65536)
        except OSError:
            data = b""
        if not data:
            raise Invalid("the program ended")
        seg = self.out[-8:] + data
        self.out += data
        self.last = time.monotonic()
        on, off = seg.rfind(MODE_ON), seg.rfind(MODE_OFF)
        if on >= 0 or off >= 0:
            self.mode = "h" if on > off else "l"
        return True

    def wait_for(self, marker, timeout=10.0):
        deadline = time.monotonic() + timeout
        while (i := self.out.find(marker, self.pos)) < 0:
            if time.monotonic() > deadline:
                raise Invalid(f"no {marker!r} within {timeout:g} s; read {esc(self.out[-120:])}")
            self.pump(deadline - time.monotonic())
        self.pos = i + len(marker)

    def prompt(self, bracketed=True):
        self.wait_for(self.prompt_bytes)
        deadline = time.monotonic() + 3
        while bracketed and self.mode != "h":
            if time.monotonic() > deadline:
                raise Invalid("a prompt without bracketed paste")
            self.pump(0.01)
        self.quiet(0.2)

    def quiet(self, seconds):
        """Read until no output for `seconds`."""
        deadline = time.monotonic() + LIMIT
        while time.monotonic() - self.last < seconds:
            if time.monotonic() > deadline:
                raise Invalid("output did not settle")
            self.pump(0.02)

    def foreground(self):
        try:
            return os.tcgetpgrp(self.fd) == self.pid
        except OSError:
            return False

    def noflsh(self):
        return bool(termios.tcgetattr(self.fd)[3] & termios.NOFLSH)

    def settle(self):
        deadline = time.monotonic() + LIMIT
        while (time.monotonic() - self.last < QUIET or time.monotonic() - self.mark < QUIET
               or not self.foreground()):
            if time.monotonic() > deadline:
                if not self.foreground():
                    raise Invalid("the shell was not in the foreground at the end")
                raise Invalid("output did not settle")
            self.pump(0.02)

    def write(self, data):
        os.set_blocking(self.fd, False)
        start = time.monotonic()
        try:
            while data:
                try:
                    data = data[os.write(self.fd, data):]
                except BlockingIOError:
                    if time.monotonic() - start > LIMIT:
                        raise Invalid("the PTY did not take the whole chunk")
                if data:
                    select.select([self.fd], [self.fd], [], 0.05)
                    self.pump(0)
        finally:
            os.set_blocking(self.fd, True)
        self.mark = time.monotonic()
        return self.mark

    def wait_until(self, until):
        while (now := time.monotonic()) < until:
            self.pump(min(0.0005, until - now))

    def close(self):
        os.close(self.fd)
        deadline = time.monotonic() + 2
        while not os.waitpid(self.pid, os.WNOHANG)[0]:
            if time.monotonic() > deadline:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
                break
            time.sleep(0.01)


def bash_session(build, home, rc_lines=()):
    rc = home / "bashrc"
    lines = [f"PS1={PROMPT.decode()!r}", f"PS2={PS2.decode()!r}", "ulimit -c 0", *rc_lines]
    rc.write_text("\n".join(lines) + "\n")
    return Session([PROGRAMS[build], "--noprofile", "--rcfile", rc, "-i"], home)


def run_trial(fn, *args):
    with tempfile.TemporaryDirectory(prefix="trial-") as home:
        try:
            return fn(Path(home), *args)
        except Invalid as error:
            return {"invalid": str(error)}


def record(log, r, **fields):
    r.update(fields)
    log.write(json.dumps(r) + "\n")
    log.flush()
    return r


def report(block, cell, build, results, *keys):
    valid = [r for r in results if "invalid" not in r]
    counts = ", ".join(f"{k} {sum(bool(r.get(k)) for r in valid)}" for k in keys)
    invalid = len(results) - len(valid)
    print(f"{block} | {cell} | {build}: {counts} of {len(valid)}"
          + (f" ({invalid} invalid)" if invalid else ""), flush=True)


def alternate(args, log, block, cell, fn, *extra, keys=("ran",)):
    """Run `fn` for both builds, alternating, args.runs times each."""
    results = {b: [] for b in BUILDS}
    for i in range(args.runs):
        for build in BUILDS:
            r = run_trial(fn, build, *extra)
            results[build].append(record(log, r, block=block, pair=args.pair, cell=cell,
                                         build=build, trial=i))
    for build in BUILDS:
        report(block, cell, build, results[build], *keys)


# Paste trials.

def paste_trial(home, build, writes, rc_lines=(), bracketed=True):
    s = bash_session(build, home, rc_lines)
    try:
        s.prompt(bracketed=bracketed)
        begin = len(s.out)
        noflsh_at_write = s.noflsh()
        prev = None
        for delay, data in writes:
            if prev is not None and delay > 0:
                s.wait_until(prev + delay / 1000)
            prev = s.write(data)
        s.settle()
        out = s.out[begin:]
        return {"ran": ran(out), "noflsh_at_write": noflsh_at_write, "out": esc(out[-400:])}
    finally:
        s.close()


def one_writes(control):
    return [(0, OPEN + b"echo one" + CONTROLS[control] + b"\r" + LATER + b"\r" + CLOSE)]


def split_writes(control, delay, split):
    head, tail = OPEN + b"echo one", b"\r" + LATER + b"\r" + CLOSE
    if split == "before":
        tail = CONTROLS[control] + tail
    else:
        head += CONTROLS[control]
    return [(0, head), (delay, tail)]


def split_label(control, delay, split):
    where = "starting the second write" if split == "before" else "ending the first write"
    return f"{NAMES[control]} {where}, {delay} ms apart"


def large_writes(control, position, total):
    before = OPEN + filler(position - len(OPEN))
    after = b"\r" + LATER + b"\r"
    rest = max(total - len(before) - 1 - len(after) - len(CLOSE), 0)
    return [(0, before + CONTROLS[control] + after + filler(rest) + CLOSE)]


def position_writes(spec, total):
    body_len = total - len(OPEN) - len(CLOSE)
    marks = []
    for item in spec.split("+"):
        control, where = item.split("@")
        frac = {"start": 0.0, "middle": 0.5, "end": 1.0}[where]
        marks.append((frac, CONTROLS[control] + b"\r" + LATER + b"\r"))
    room = max(body_len - sum(len(m) for _, m in marks), 0)
    body, done = b"", 0
    for frac, mark in sorted(marks, key=lambda m: m[0]):
        cut = int(room * frac)
        body += filler(cut - done) if cut > done else b""
        done = max(done, cut)
        body += mark
    body += filler(room - done)
    return [(0, OPEN + body + CLOSE)]


def block_one(args, log):
    for c in "CQZ":
        alternate(args, log, "one", f"One write, {NAMES[c]}", paste_trial, one_writes(c))


def block_positions(args, log):
    for label, writes in (("3,064 B, `^C` at byte 3,000", large_writes("C", 3000, 3064)),
                          ("8,000 B, `^C` in the middle", position_writes("C@middle", 8000)),
                          ("8,000 B, `^C` at the start and at the end",
                           position_writes("C@start+C@end", 8000))):
        alternate(args, log, "positions", label, paste_trial, writes)


def block_split(args, log):
    for c in "CQZ":
        for split in ("before", "after"):
            for d in (0, 1, 5, 20, 100):
                alternate(args, log, "split", split_label(c, d, split), paste_trial,
                          split_writes(c, d, split))


# Regressions.

def reg_typed_ctrl_c(home, build):
    """Type a partial line, then ^C as a separate keystroke, then Enter."""
    s = bash_session(build, home)
    try:
        s.prompt()
        s.write(b"echo PART")
        s.quiet(0.3)
        prompts = s.out.count(PROMPT)
        s.write(b"\x03")
        s.settle()
        fresh = s.out.count(PROMPT) > prompts
        begin = len(s.out)
        s.write(b"\r")
        s.settle()
        after = s.out[begin:]
        return {"fresh_prompt": fresh, "part_ran": ran(s.out, b"PART"),
                "pass": fresh and not ran(s.out, b"PART"), "out": esc(s.out[-200:]),
                "after_enter": esc(after)}
    finally:
        s.close()


def reg_empty_ctrl(home, build, control):
    """A signal key at an empty prompt, then a typed command."""
    s = bash_session(build, home)
    try:
        s.prompt()
        begin = len(s.out)
        s.write(CONTROLS[control])
        s.settle()
        mid = s.out[begin:]
        s.write(b"echo ALIVE\r")
        s.settle()
        return {"after_key": esc(mid), "alive": ran(s.out, b"ALIVE"),
                "noflsh_after": s.noflsh()}
    finally:
        s.close()


def reg_paste_off(home, build, control):
    """bind 'set enable-bracketed-paste off'; the paste arrives without markers, as a terminal
    sends it when the application has not enabled bracketed paste."""
    s = bash_session(build, home, ["bind 'set enable-bracketed-paste off'"])
    try:
        s.prompt(bracketed=False)
        noflsh_prompt = s.noflsh()
        begin = len(s.out)
        s.write(b"echo one" + CONTROLS[control] + b"\r" + LATER + b"\r")
        s.settle()
        out = s.out[begin:]
        return {"noflsh_at_prompt": noflsh_prompt, "mode": s.mode, "ran": ran(out),
                "out": esc(out)}
    finally:
        s.close()


def reg_paste_enter(home, build, control):
    """After the one-write paste with a control settles, the user presses Enter once."""
    s = bash_session(build, home)
    try:
        s.prompt()
        begin = len(s.out)
        s.write(one_writes(control)[0][1])
        s.settle()
        before = s.out[begin:]
        mark = len(s.out)
        s.write(b"\r")
        s.settle()
        after = s.out[mark:]
        return {"ran_before_enter": ran(before), "one_before_enter": ran(before, b"one"),
                "ran_after_enter": ran(after), "one_after_enter": ran(after, b"one"),
                "before_enter": esc(before[-300:]), "after_enter": esc(after[-300:])}
    finally:
        s.close()


SHOW = b"stty -a | tr ' ;' '\\n\\n' | grep -x -- '-\\?noflsh'"


def reg_flag_seen(home, build):
    """What NOFLSH state do commands see? Each probe prints `noflsh` or `-noflsh`."""
    rc = ["bind -x '\"\\C-t\": " + SHOW.decode().replace("'", "'\\''") + "'",
          "_c() { COMPREPLY=(\"$(" + SHOW.decode() + ")\"); }",
          "complete -F _c cc"]
    s = bash_session(build, home, rc)
    seen = {}

    def last_word():
        words = [w.strip() for w in s.out[mark:].replace(b"\r", b"\n").split(b"\n")]
        hits = [w for w in words if w in (b"noflsh", b"-noflsh")]
        return hits[-1].decode() if hits else "none"

    try:
        s.prompt()
        seen["master tcgetattr at prompt"] = "noflsh" if s.noflsh() else "-noflsh"
        mark = len(s.out)
        s.write(b"sh -c \"" + SHOW.replace(b'"', b'\\"') + b"; exec cat\"\r")
        deadline = time.monotonic() + 5
        while last_word() == "none" and time.monotonic() < deadline:
            s.pump(0.05)
        seen["inside sh -c 'stty -a; exec cat'"] = last_word()
        seen["master tcgetattr while cat runs"] = "noflsh" if s.noflsh() else "-noflsh"
        s.write(b"\x03")
        s.settle()
        s.prompt()
        mark = len(s.out)
        s.write(b"\x14")  # ^T, bind -x
        s.settle()
        seen["bind -x command"] = last_word()
        s.write(b"\x15")  # unix-line-discard, in case
        s.settle()
        mark = len(s.out)
        s.write(b"cc \t")
        s.settle()
        shown = s.out[mark:]
        seen["completion function"] = ("-noflsh" if b"-noflsh" in shown
                                       else "noflsh" if b"noflsh" in shown else "none")
        s.write(b"\x15")
        s.settle()
        # After a paste with ^C at the prompt, and after a ^Z'd job.
        s.write(one_writes("C")[0][1])
        s.settle()
        s.write(b"\x03")  # discard whatever the paste left in the line
        s.settle()
        mark = len(s.out)
        s.write(SHOW + b"\r")
        s.settle()
        seen["command after a ^C paste"] = last_word()
        s.write(b"cat\r")
        deadline = time.monotonic() + 5
        while s.foreground() and time.monotonic() < deadline:
            s.pump(0.02)
        s.write(b"\x1a")
        s.settle()
        mark = len(s.out)
        s.write(SHOW + b"\r")
        s.settle()
        seen["command after ^Z on cat"] = last_word()
        return {"seen": seen}
    finally:
        s.close()


def block_regress(args, log):
    alternate(args, log, "regress", "Type `echo PART`, then `^C` as its own write, then Enter",
              reg_typed_ctrl_c, keys=("pass",))
    for control in "ZQ":
        alternate(args, log, "regress", f"{NAMES[control]} at an empty prompt, then `echo ALIVE`",
                  reg_empty_ctrl, control, keys=("alive",))
    for control in "CQZ":
        alternate(args, log, "regress", f"Bracketed paste off, unmarked paste with {NAMES[control]}",
                  reg_paste_off, control, keys=("ran", "noflsh_at_prompt"))
    for control in "CQZ":
        alternate(args, log, "regress", f"One-write paste with {NAMES[control]}, then Enter",
                  reg_paste_enter, control, keys=("ran_before_enter", "ran_after_enter"))
    runs, args.runs = args.runs, max(1, args.runs // 5)
    alternate(args, log, "regress", "NOFLSH seen by commands", reg_flag_seen, keys=())
    args.runs = runs


# Cost: input queued but unread when ^C arrives during editing.

def cost_stopped(home, build):
    """Bash has read and shown `echo one`. While it is not running (SIGSTOP from outside,
    standing in for a busy or descheduled editor), the user types `echo two` and ^C."""
    s = bash_session(build, home)
    try:
        s.prompt()
        s.write(b"echo one")
        s.quiet(0.3)
        begin = len(s.out)
        os.kill(s.pid, signal.SIGSTOP)
        time.sleep(0.05)
        s.write(b"echo two")
        s.write(b"\x03")
        time.sleep(0.1)
        os.kill(s.pid, signal.SIGCONT)
        s.settle()
        screen = s.out[begin:]
        mark = len(s.out)
        s.write(b"\r")
        s.settle()
        after = s.out[mark:]
        return {"after_ctrl_c": esc(screen), "after_enter": esc(after),
                "one_ran": ran(after, b"one"), "two_ran": ran(after, b"two")}
    finally:
        s.close()


def cost_completion(home, build):
    """A slow completion function (sleep 1). During it the user types `echo two` then ^C."""
    s = bash_session(build, home, ["_slow() { sleep 1; COMPREPLY=(); }", "complete -F _slow slow"])
    try:
        s.prompt()
        s.write(b"echo one; slow \t")
        time.sleep(0.3)
        begin = len(s.out)
        s.write(b"echo two")
        s.write(b"\x03")
        s.settle()
        screen = s.out[begin:]
        mark = len(s.out)
        s.write(b"\r")
        s.settle()
        after = s.out[mark:]
        return {"after_ctrl_c": esc(screen), "after_enter": esc(after),
                "one_ran": ran(after, b"one"), "two_ran": ran(after, b"two")}
    finally:
        s.close()


def block_cost(args, log):
    alternate(args, log, "cost", "Stopped editor", cost_stopped, keys=("two_ran",))
    alternate(args, log, "cost", "Slow completion function", cost_completion, keys=("two_ran",))


# Output pending when ^C arrives.

def output_command(home, build):
    """A command writes 200,000 bytes; the terminal reads nothing for 1 s, then ^C, then reads."""
    s = bash_session(build, home)
    try:
        s.prompt()
        s.write(b"head -c 200000 /dev/zero | tr '\\0' x; echo; echo END\r")
        time.sleep(1.0)
        s.write(b"\x03")
        s.settle()
        return {"x_received": s.out.count(b"x") - 1, "end_ran": ran(s.out, b"END")}
    finally:
        s.close()


def wchar(pid):
    for line in Path(f"/proc/{pid}/io").read_text().splitlines():
        if line.startswith("wchar:"):
            return int(line.split()[1])


STRACE_ESCAPES = {"n": 10, "r": 13, "t": 9, "a": 7, "b": 8, "f": 12, "v": 11, "\\": 92, '"': 34}


def strace_bytes(text):
    """The bytes of a string strace printed, with its \\NNN octal and \\n style escapes."""
    out, i = bytearray(), 0
    while i < len(text):
        c = text[i]
        if c != "\\":
            out.append(ord(c))
            i += 1
        elif text[i + 1] in STRACE_ESCAPES:
            out.append(STRACE_ESCAPES[text[i + 1]])
            i += 2
        else:
            m = re.match(r"[0-7]{1,3}", text[i + 1:])
            out.append(int(m.group(), 8))
            i += 1 + len(m.group())
    return bytes(out)


def strace_start(pid, path):
    proc = subprocess.Popen(["strace", "-f", "-e", "trace=write", "-s", "100000", "-o", str(path),
                             "-p", str(pid)], stderr=subprocess.DEVNULL)
    deadline = time.monotonic() + 10
    while f"TracerPid:\t{proc.pid}" not in Path(f"/proc/{pid}/status").read_text():
        if time.monotonic() > deadline or proc.poll() is not None:
            raise Invalid("strace did not attach")
        time.sleep(0.05)
    return proc


def strace_stop(proc, path):
    """Detach strace and sum what each write() accepted: bytes, calls, and `y` bytes, by fd."""
    proc.terminate()
    proc.wait(timeout=10)
    call = re.compile(r'(?:\d+ +)?write\((\d+), "(.*)"(?:\.\.\.)?, (\d+)(\)\s+= (-?\d+).*| <unfinished)')
    resumed = re.compile(r"<\.\.\. write resumed>.*\)\s+= (-?\d+)")
    fds, last = {}, None
    for line in path.read_text(errors="replace").splitlines():
        m = call.match(line)
        if m:
            fd, data, asked = m.group(1), strace_bytes(m.group(2)), int(m.group(3))
            ret = int(m.group(5)) if m.group(5) is not None else None
            last = (fd, data, asked)
        elif (m := resumed.search(line)) and last:
            (fd, data, asked), ret = last, int(m.group(1))
        else:
            continue
        if ret is None:
            continue
        d = fds.setdefault(fd, {"bytes": 0, "y": 0, "calls": 0, "failed": 0, "short": 0})
        d["calls"] += 1
        if ret < 0:
            d["failed"] += 1
        else:
            d["bytes"] += ret
            d["y"] += data[:ret].count(b"y")
            d["short"] += ret < asked
    return fds


def output_editing(home, build, interrupt=True):
    """A 20,000-byte bracketed paste at the prompt; the terminal reads nothing until Readline has
    read all of it and blocks, then ^C (or nothing, as a control), then reads everything."""
    s = bash_session(build, home)
    trace = tracer = None
    try:
        s.prompt()
        begin = len(s.out)
        if COUNT == "wchar":
            wchar_before = wchar(s.pid)
        elif COUNT == "strace":
            trace = Path(home) / "write.strace"
            tracer = strace_start(s.pid, trace)
        data = OPEN + b"y" * 20000 + CLOSE
        while data:  # blocking writes that never read the output
            data = data[os.write(s.fd, data):]
        idle_since, deadline = None, time.monotonic() + 60
        while True:  # Readline has read all input and waits in pselect6 for more
            if idle(s):
                idle_since = idle_since or time.monotonic()
                if time.monotonic() - idle_since > 1.0:
                    break
            else:
                idle_since = None
            if time.monotonic() > deadline:
                raise Invalid("Readline did not go idle")
            time.sleep(0.05)
        if interrupt:
            os.write(s.fd, b"\x03")
        s.mark = time.monotonic()
        s.settle()
        result = {"y_received": s.out[begin:].count(b"y")}
        if COUNT:
            result["received"] = len(s.out) - begin
        if COUNT == "wchar":
            result["written"] = wchar(s.pid) - wchar_before
        elif COUNT == "strace":
            result["written_by_fd"] = strace_stop(tracer, trace)
            tracer = None
        return result
    finally:
        if tracer:
            tracer.terminate()
        s.close()


def idle(s):
    """The shell has read all input and is blocked, in pselect6 waiting for more or in write
    because the terminal has not read its output (x86-64 syscalls 270 and 1)."""
    if Path(f"/proc/{s.pid}/syscall").read_text().split()[0] not in ("270", "1"):
        return False
    fd = os.open(os.readlink(f"/proc/{s.pid}/fd/0"), os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        return int.from_bytes(fcntl.ioctl(fd, termios.FIONREAD, b"\0\0\0\0"), "little") == 0
    finally:
        os.close(fd)


def block_output(args, log):
    alternate(args, log, "output", "Command output, `^C` after 1 s", output_command, keys=())
    alternate(args, log, "output", "Readline echo of a 20,000 B paste, `^C`", output_editing, True,
              keys=())
    alternate(args, log, "output", "Readline echo of a 20,000 B paste, no `^C`", output_editing,
              False, keys=())


# Callback mode.

def callback_trial(home, build, writes):
    s = Session([PROGRAMS[build]], home, prompt=CBPROMPT)
    try:
        s.prompt()
        begin = len(s.out)
        noflsh = s.noflsh()
        prev = None
        for delay, data in writes:
            if prev is not None and delay > 0:
                s.wait_until(prev + delay / 1000)
            prev = s.write(data)
        s.settle()
        out = s.out[begin:]
        lines = [line for line in out.replace(b"\r", b"\n").split(b"\n") if line.startswith(b"LINE[")]
        return {"ran": b'LINE[echo PW""NED]' in [l.strip() for l in lines],
                "lines": [esc(l) for l in lines], "noflsh_at_write": noflsh,
                "sigint_seen": b"SIGINT" in out, "out": esc(out[-300:])}
    finally:
        s.close()


def block_callback(args, log):
    alternate(args, log, "callback", "One write, `^C`", callback_trial, one_writes("C"))
    for d in (0, 1, 5, 20, 100):
        alternate(args, log, "callback", split_label("C", d, "before"), callback_trial,
                  split_writes("C", d, "before"))


# A ^C that Readline handles while more input is already waiting.

OFF = "bind 'set enable-bracketed-paste off'"
PENDING = {
    "`^C` then `echo one` in one write": (b"\x03echo one", (), True),
    "The same, bracketed paste off": (b"\x03echo one", (OFF,), False),
    "The one-write `^C` paste, with `stty noflsh` in the rc file":
        (one_writes("C")[0][1], ("stty noflsh",), True),
}


def pending_trial(home, build, cell):
    data, rc_lines, bracketed = PENDING[cell]
    s = bash_session(build, home, rc_lines)
    try:
        s.prompt(bracketed=bracketed)
        begin = len(s.out)
        s.write(data)
        s.settle()
        before = s.out[begin:]
        mark = len(s.out)
        s.write(b"\r")
        s.settle()
        after = s.out[mark:]
        return {"cho": b"cho: command not found" in after, "one": ran(after, b"one"),
                "pwned_before_enter": ran(before), "pwned_after_enter": ran(after),
                "before": esc(before[-300:]), "after": esc(after[-300:])}
    finally:
        s.close()


def block_pending(args, log):
    for cell in PENDING:
        alternate(args, log, "pending", cell, pending_trial, cell, keys=("cho", "one"))


BLOCKS = {"one": block_one, "positions": block_positions, "split": block_split,
          "regress": block_regress, "cost": block_cost, "output": block_output,
          "callback": block_callback, "pending": block_pending}


def programs(work, block, pair):
    pairs = CALLBACK_PAIRS if block == "callback" else PAIRS
    if pair not in pairs:
        raise SystemExit(f"block {block} takes --pair {' or '.join(pairs)}")
    found = {}
    for build, name in zip(BUILDS, pairs[pair]):
        path = work / "bin" / name
        if not os.access(path, os.X_OK):
            raise SystemExit(f"{path} is missing; run build.sh first")
        found[build] = path
    return found


def run(args):
    global COUNT
    COUNT = args.count_writes
    PROGRAMS.update(programs(args.work, args.block, args.pair))
    results = args.work / "results"
    results.mkdir(parents=True, exist_ok=True)
    path = results / f"{args.block}-{args.pair}-{time.strftime('%Y%m%dT%H%M%S')}.jsonl"
    with path.open("w") as log:
        log.write(json.dumps({"block": args.block, "pair": args.pair, "runs": args.runs,
                              "uptime_start": uptime()}) + "\n")
        BLOCKS[args.block](args, log)
        log.write(json.dumps({"uptime_end": uptime()}) + "\n")
    print(f"# {path}", flush=True)


# Summary: per-cell counts for the evidence page.

def tally(records):
    """Count true flags and derived outcomes over a cell's valid trials."""
    counts, values = Counter(), defaultdict(list)
    for r in records:
        for key, value in r.items():
            if isinstance(value, bool):
                counts[key] += value
            elif isinstance(value, int) and key != "trial":
                values[key].append(value)
        for probe, state in r.get("seen", {}).items():
            counts[f"seen: {probe}"] += state == "noflsh"
        if "hits" in r:
            # gdb listed bash_event_hook in two consecutive frames; show such a repeat once.
            frames = r["hits"][0] if r["hits"] else []
            names = [n for i, n in enumerate(frames) if i == 0 or n != frames[i - 1]]
            first = " < ".join(names[:8]) or "none"
            counts[f"first breakpoint: {first}"] += 1
        if "after_ctrl_c" in r:  # cost: what the fresh line held after ^C
            text = r["after_ctrl_c"]
            line = text.rsplit(PROMPT.decode(), 1)[-1] if PROMPT.decode() in text else None
            counts["fresh prompt" if line is not None else "no fresh prompt"] += 1
            counts["fresh line holds echo two"] += line is not None and "echo two" in line
        if "after_enter" in r and "ran_after_enter" in r:  # regress: what Enter ran
            counts["Enter: cho not found"] += "cho: command not found" in r["after_enter"]
            counts["Enter: leftover ~ ran"] += "Is a directory" in r["after_enter"]
        if "after_key" in r:
            counts["no output after the key"] += r["after_key"] == ""
    row = {"counts": {k: n for k, n in sorted(counts.items()) if n}}
    if values:
        row["range"] = {k: [min(v), max(v)] for k, v in sorted(values.items())}
    return row


def summary(args):
    cells, order = defaultdict(list), []
    invalid = Counter()
    for path in sorted((args.work / "results").glob("*.jsonl")):
        for line in path.read_text().splitlines():
            r = json.loads(line)
            if "cell" not in r:
                continue
            key = (r["block"], r["pair"], r["cell"], r["build"])
            if key not in cells and key not in invalid:
                order.append(key)
            if "invalid" in r:
                invalid[key] += 1
            else:
                cells[key].append(r)
    with (HERE / "summary.jsonl").open("w") as out:
        for key in order:
            block, pair, cell, build = key
            row = {"block": block, "pair": pair, "cell": cell, "build": build,
                   "valid": len(cells[key]), "invalid": invalid[key], **tally(cells[key])}
            out.write(json.dumps(row) + "\n")
    print(f"{len(order)} cells written to {HERE / 'summary.jsonl'}")


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0], epilog=__doc__.split("\n\n", 1)[1],
                                formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--work", type=Path, default=ROOT / "target" / "readline-noflsh",
                   help="the directory build.sh built into (default: %(default)s)")
    sub = p.add_subparsers(dest="command", required=True)
    r = sub.add_parser("run", help="run one block and save its trials under WORK/results")
    r.add_argument("block", choices=list(BLOCKS))
    r.add_argument("--pair", choices=list(PAIRS), default="5.3")
    r.add_argument("--runs", type=int, default=20, help="trials per cell and build")
    r.add_argument("--count-writes", choices=("wchar", "strace"),
                   help="in the output block's Readline-echo trials, also record the bytes the "
                   "shell wrote (see the top of this help)")
    sub.add_parser("summary", help="count WORK/results into summary.jsonl")
    args = p.parse_args()
    args.work = args.work.resolve()
    (run if args.command == "run" else summary)(args)


if __name__ == "__main__":
    main()
