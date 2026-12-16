#!/usr/bin/env python3
"""PTY trials: stock zsh 5.9 against zsh 5.9 with noflsh.patch, which sets NOFLSH in the copy of
the terminal settings that ZLE, zsh's line editor, uses while editing.

Each trial starts a fresh `zsh -f -i` on a pseudoterminal this script owns. HOME and ZDOTDIR are
a new empty directory and the build's global startup directory is empty. The script types one
setup line at the first prompt, then runs one scenario. A marker ran only if it printed as a
whole output line after escape sequences are removed. The commands are `echo PW""NED` and
`echo R""AN`, so the echo of typed or pasted text can never match. A trial is invalid, and
retried, if a prompt, the expected foreground process or a quiet end state does not appear in
time, or if ZLE read typed-ahead text before the ^C it was meant to precede.

Linux only (termios NOFLSH and /proc). Build the shells with build.sh first, then:
  uv run --offline --no-project python -I paste/evidence/zle-noflsh/trials.py run prompt
  uv run --offline --no-project python -I paste/evidence/zle-noflsh/trials.py summary
`run` appends rows to WORK/results/EXPERIMENT.jsonl; `summary` counts them into summary.jsonl
next to this script, which scripts/check-paste-tables.py renders into the evidence page.
"""

import argparse
from collections import Counter
from dataclasses import dataclass
import json
from multiprocessing import Pool
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import tempfile
import termios
import time
from typing import Callable

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
BUILDS = ("stock", "patched")
PROMPT = b"PRMT> "
SETUP_PS1 = 'PS1="PR${:-MT}> "'  # the typed text never contains the prompt itself
MODE_ON, MODE_OFF = b"\x1b[?2004h", b"\x1b[?2004l"
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
PWNED = b'echo PW""NED'
RAN = b'echo R""AN'
ANSI = re.compile(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[()][0-9A-Za-z]|\x1b[=>]")


class Invalid(Exception):
    pass


class Shell:
    def __init__(self, zsh, home):
        self.out = bytearray()
        self.last = time.monotonic()
        env = {"HOME": home, "ZDOTDIR": home, "PATH": "/usr/bin:/bin",
               "LANG": "C.UTF-8", "TERM": "xterm-256color"}
        argv = [str(zsh), "-f", "-i"]
        pid, fd = pty.fork()
        if pid == 0:
            try:
                for s in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP,
                          signal.SIGTTIN, signal.SIGTTOU):
                    signal.signal(s, signal.SIG_DFL)
                os.chdir(home)
                termios.tcsetwinsize(0, (24, 80))
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)
        self.pid, self.fd = pid, fd

    def pump(self, timeout):
        if select.select([self.fd], [], [], max(timeout, 0))[0]:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if not data:
                raise Invalid("shell ended")
            self.out += data
            self.last = time.monotonic()

    def pump_for(self, seconds):
        end = time.monotonic() + seconds
        while (now := time.monotonic()) < end:
            self.pump(end - now)

    def fg(self):
        try:
            pgrp = os.tcgetpgrp(self.fd)
        except OSError:
            return "?"
        if pgrp == self.pid:
            return "shell"
        try:
            stat = Path(f"/proc/{pgrp}/stat").read_text()
            return stat[stat.index("(") + 1:stat.rindex(")")]
        except OSError:
            return "?"

    def flags(self):
        """Terminal settings of the PTY, which the master shares with the shell's side."""
        a = termios.tcgetattr(self.fd)
        return {"noflsh": bool(a[3] & termios.NOFLSH), "icanon": bool(a[3] & termios.ICANON),
                "ixon": bool(a[0] & termios.IXON),
                "susp_undef": a[6][termios.VSUSP] in (b"\x00", 0)}

    def until(self, pred, timeout, why):
        end = time.monotonic() + timeout
        while not pred():
            if time.monotonic() > end:
                raise Invalid(why)
            self.pump(0.002)

    def editing(self):
        return self.out.rfind(MODE_ON) > self.out.rfind(MODE_OFF)

    def prompt(self, n):
        self.until(lambda: self.out.count(PROMPT) >= n and self.editing()
                   and self.out.rfind(MODE_ON) > self.out.rfind(PROMPT), 10, f"prompt {n}")

    def settle(self, quiet=0.6, limit=12):
        self.until(lambda: time.monotonic() - self.last >= quiet and self.fg() == "shell",
                   limit, "did not settle")

    def write(self, data):
        while data:
            data = data[os.write(self.fd, data):]
        self.last = time.monotonic()  # settle() waits for quiet after our own last write too

    def close(self):
        try:
            os.kill(self.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        os.waitpid(self.pid, 0)
        os.close(self.fd)


def text(out):
    return ANSI.sub(b"", bytes(out))


def ran(out, word):
    return word in [l.strip() for l in text(out).replace(b"\r", b"\n").split(b"\n")]


def start(zsh, setup, home):
    sh = Shell(zsh, home)
    sh.until(sh.editing, 10, "first prompt")
    sh.write((SETUP_PS1 + "; " + setup).encode() + b"\r")
    sh.prompt(1)
    sh.pump_for(0.2)
    return sh


# ---- scenarios: each returns a dict of results; `sh` is at a fresh prompt -------------------

# ^Xb shows ZLE's edit buffer as BUF[...], with newlines as | and controls in caret notation.
SHOWBUF = "showbuf() { zle -M \"BUF[${BUFFER//$'\\n'/|}]\" }; zle -N showbuf; bindkey '^Xb' showbuf"
BUF = re.compile(rb"BUF\[(.*?)\]")
NOFLOW = "unsetopt flow_control"


def with_showbuf(*parts):
    return "; ".join(p for p in (SHOWBUF, *parts) if p)


def paste(writes, ctrl_q=False):
    """Write each (delay_ms, bytes) at the prompt, wait 1.5 s, optionally send ^Q, settle, then
    read the edit buffer. Records whether `PWNED` ran and whether output stalled."""
    def scenario(sh):
        r = {"at_prompt": sh.flags()}
        begin = len(sh.out)
        for delay, data in writes:
            sh.pump_for(delay / 1000)
            sh.write(data)
        sh.pump_for(1.5)
        r["stalled"] = len(sh.out) == begin
        if ctrl_q:
            mid = len(sh.out)
            sh.write(b"\x11")
            sh.pump_for(0.5)
            r["output_after_ctrl_q"] = len(sh.out) > mid
        sh.settle()
        r["ran"] = ran(sh.out[begin:], b"PWNED")
        mark = len(sh.out)
        sh.write(b"\x18b")
        sh.pump_for(0.4)
        found = BUF.findall(text(sh.out[mark:]))
        if not found:
            raise Invalid("no buffer report")
        r["buffer"] = found[-1].decode("ascii", "backslashreplace")
        return r
    return scenario


def forged(ctrl, ctrl_q=False):
    """One write: OPEN, `echo one`, ESC [ CTRL 201~, CR, `echo PW""NED`, CR, CLOSE."""
    return paste([(0, OPEN + b"echo one\x1b[" + ctrl + b"201~\r" + PWNED + b"\r" + CLOSE)], ctrl_q)


def typeahead(trigger, busy, pre=b""):
    """Optionally send `pre` (a widget key) first. Send trigger, wait until busy() says the shell
    is occupied, type `echo R""AN` and CR, then ^C. Records the terminal settings while busy and
    whether the typed line ran afterwards, whole (`ran`) or without its first letter
    (`tail_ran`: zsh reported that `cho` was not found)."""
    def scenario(sh):
        if pre:
            sh.write(pre)
            sh.pump_for(0.5)
        begin = len(sh.out)
        sh.write(trigger)
        busy(sh)
        r = {"busy": sh.flags()}
        mark = len(sh.out)
        sh.write(RAN + b"\r")
        sh.pump_for(0.1)
        if b'R""AN' in text(sh.out[mark:]) and not r["busy"]["icanon"]:
            raise Invalid("ZLE read the typed line before ^C, so it was not busy")
        sh.write(b"\x03")
        sh.settle()
        r["ran"] = ran(sh.out[begin:], b"RAN")
        r["tail_ran"] = not r["ran"] and b"command not found: cho" in text(sh.out[begin:])
        return r
    return scenario


def wait_fg(name):
    def busy(sh):
        sh.until(lambda: sh.fg() == name, 6, f"{name} not in foreground")
        sh.pump_for(0.05)
    return busy


def wait_s(seconds):
    return lambda sh: sh.pump_for(seconds)


def after_vared(sh):
    sh.pump_for(0.5)
    sh.write(b"\r")
    wait_fg("sleep")(sh)


STTY_FLAGS = (b"noflsh", b"icanon", b"ixon")


def stty_seen(trigger, pre=b"", wait=1.0):
    """Send `pre` (if any), then trigger, which makes something run `stty -a </dev/tty`.
    Records the first value of each flag printed after the trigger."""
    def scenario(sh):
        if pre:
            sh.write(pre)
            sh.pump_for(0.5)
        begin = len(sh.out)
        sh.write(trigger)
        sh.pump_for(wait)
        sh.settle()
        out = text(sh.out[begin:])
        words = re.split(rb"[\s;]+", out)
        r = {}
        for flag in STTY_FLAGS:
            hits = [w for w in words if w in (flag, b"-" + flag)]
            if not hits:
                raise Invalid(f"no stty output for {flag!r}")
            r[flag.decode()] = hits[0] == flag
        susp = re.search(rb"susp = ([^;]+);", out)
        if not susp:
            raise Invalid("no stty output for susp")
        r["susp_undef"] = susp.group(1) == b"<undef>"
        return r
    return scenario


@dataclass
class Cell:
    label: list
    setup: str
    scenario: Callable


STTY = "stty -a </dev/tty"
SLEEP_SUBST = 'local x="$(sleep 2; echo x)"'
CTRL_C_REST = b"\x03\r" + PWNED + b"\r" + CLOSE
STOP_LINES = OPEN + b"echo one\x13\r" + PWNED + b"\r" + CLOSE
WIDGET = "zle -N w; bindkey '^T' w"
COMPLETION = "zle -C c complete-word _c; bindkey '^T' c"
LEAK_M = "w() { zle -M hi; zle -I }; " + WIDGET
LEAK_CD = "w() { cd /nonexistent-zle-noflsh; zle -I }; " + WIDGET

EXPERIMENTS = {
    "prompt": [
        Cell(["One write"], with_showbuf(), paste([(0, OPEN + b"echo one" + CTRL_C_REST)])),
        *(Cell([f"Two writes {d} ms apart, `^C` starting the second"], with_showbuf(),
               paste([(0, OPEN + b"echo one"), (d, CTRL_C_REST)]))
          for d in (0, 1, 5, 20, 50, 100)),
        Cell(["Two writes 50 ms apart, `^C` ending the first"], with_showbuf(),
             paste([(0, OPEN + b"echo one\x03"), (50, b"\r" + PWNED + b"\r" + CLOSE)])),
    ],
    "command": [
        Cell(["`sleep 3`"], "", typeahead(b"sleep 3\r", wait_fg("sleep"))),
        Cell(["`sleep 3` after `stty noflsh`"], "stty noflsh",
             typeahead(b"sleep 3\r", wait_fg("sleep"))),
        Cell(["`vared -c v; sleep 2`, with `sleep` running"], "",
             typeahead(b"vared -c v; sleep 2\r", after_vared)),
        Cell(["`sleep 3` after a widget ran `zle -I`"], "w() { zle -I }; " + WIDGET,
             typeahead(b"sleep 3\r", wait_fg("sleep"), pre=b"\x14")),
        Cell(["`sleep 3` after a widget ran `zle -M hi; zle -I`"], LEAK_M,
             typeahead(b"sleep 3\r", wait_fg("sleep"), pre=b"\x14")),
        Cell(["`sleep 3` after a widget ran `cd` to a missing directory, then `zle -I`"], LEAK_CD,
             typeahead(b"sleep 3\r", wait_fg("sleep"), pre=b"\x14")),
    ],
    "inside-zle": [
        Cell(["A widget running `sleep 3`"], "w() { sleep 3 }; " + WIDGET,
             typeahead(b"\x14", wait_fg("sleep"))),
        Cell(["A widget in a 3 s shell loop"],
             "w() { typeset -F SECONDS=0; while (( SECONDS < 3 )); do :; done }; " + WIDGET,
             typeahead(b"\x14", wait_s(0.5))),
        Cell(["A completion function running `sleep 3`"],
             "_c() { sleep 3; compadd foo }; " + COMPLETION,
             typeahead(b"\x14", wait_fg("sleep"))),
        Cell(["A completion function running `$(sleep 2; echo x)`"],
             f"_c() {{ {SLEEP_SUBST}; compadd foo }}; " + COMPLETION,
             typeahead(b"\x14", wait_s(0.6))),
        Cell(["A widget running `$(sleep 2; echo x)`"], f"w() {{ {SLEEP_SUBST} }}; " + WIDGET,
             typeahead(b"\x14", wait_s(0.6))),
        Cell(["`zle-line-finish` running `sleep 2`"],
             "zle-line-finish() { sleep 2 }; zle -N zle-line-finish",
             typeahead(b": x\r", wait_fg("sleep"))),
        Cell(["`sched +1 sleep 2`, firing at the prompt"], "sched +1 sleep 2",
             typeahead(b"", wait_fg("sleep"))),
        Cell(["A widget running `zle -I`, then `sleep 2`"], "w() { zle -I; sleep 2 }; " + WIDGET,
             typeahead(b"\x14", wait_fg("sleep"))),
    ],
    "removed-bytes": [
        Cell(["`^S` between the lines", "set"], with_showbuf(), paste([(0, STOP_LINES)], True)),
        Cell(["`^S` between the lines", "unset"], with_showbuf(NOFLOW), paste([(0, STOP_LINES)])),
        Cell(["`ESC [ ^Q 201~` after the first line", "set"], with_showbuf(), forged(b"\x11")),
        Cell(["`ESC [ ^Q 201~` after the first line", "unset"], with_showbuf(NOFLOW),
             forged(b"\x11")),
        Cell(["`ESC [ ^S 201~` after the first line", "set"], with_showbuf(),
             forged(b"\x13", ctrl_q=True)),
        Cell(["`ESC [ ^S 201~` after the first line", "unset"], with_showbuf(NOFLOW),
             forged(b"\x13")),
        Cell(["`ESC [ ^C 201~` after the first line", "set"], with_showbuf(), forged(b"\x03")),
        Cell(["`ESC [ ^C 201~` after the first line", "unset"], with_showbuf(NOFLOW),
             forged(b"\x03")),
    ],
    "stty": [
        Cell(["Command line"], "", stty_seen(STTY.encode() + b"\r")),
        Cell(["Command line, after `unsetopt flow_control`"], NOFLOW,
             stty_seen(STTY.encode() + b"\r")),
        Cell(["Widget"], f"w() {{ {STTY} }}; " + WIDGET, stty_seen(b"\x14")),
        Cell(["Widget, after `unsetopt flow_control`"], f"{NOFLOW}; w() {{ {STTY} }}; " + WIDGET,
             stty_seen(b"\x14")),
        Cell(["Completion function, in `$(...)`"],
             f'_c() {{ print -r -- "$({STTY})"; compadd foo }}; ' + COMPLETION, stty_seen(b"\x14")),
        Cell(["`zle-line-finish`"], f"zle-line-finish() {{ {STTY} }}; zle -N zle-line-finish",
             stty_seen(b": x\r")),
        Cell(["`sched`, firing at the prompt"], f"sched +1 '{STTY}'", stty_seen(b"", wait=2.0)),
        Cell(["Widget, after `zle -I`"], f"w() {{ zle -I; {STTY} }}; " + WIDGET,
             stty_seen(b"\x14")),
        Cell(["Command line, after a widget ran `zle -M hi; zle -I`"], LEAK_M,
             stty_seen(STTY.encode() + b"\r", pre=b"\x14")),
        Cell(["Command line, after a widget ran `cd` to a missing directory, then `zle -I`"],
             LEAK_CD, stty_seen(STTY.encode() + b"\r", pre=b"\x14")),
    ],
}


def trial(job):
    work, experiment, index, build = job
    cell = EXPERIMENTS[experiment][index]
    home = tempfile.mkdtemp(prefix="home-", dir=work / "homes")
    sh = None
    try:
        sh = start(work / build / "bin" / "zsh", cell.setup, home)
        r = cell.scenario(sh)
        r["valid"] = True
    except Invalid as e:
        r = {"valid": False, "why": str(e)}
    finally:
        tail = bytes(sh.out[-600:]) if sh else b""
        if sh:
            sh.close()
        shutil.rmtree(home, ignore_errors=True)
    r.update(experiment=experiment, cell=index, label=cell.label, build=build, tail=repr(tail))
    return r


def run(args):
    work = args.work.resolve()
    for build in BUILDS:
        if not (work / build / "bin" / "zsh").is_file():
            raise SystemExit(f"no {build} build in {work}; run build.sh first")
    (work / "homes").mkdir(parents=True, exist_ok=True)
    (work / "results").mkdir(exist_ok=True)
    need = {(i, b): args.runs for i in range(len(EXPERIMENTS[args.experiment])) for b in BUILDS}
    tries = dict.fromkeys(need, 0)
    with Pool(args.jobs) as pool, (work / "results" / f"{args.experiment}.jsonl").open("a") as f:
        while any(need.values()):
            batch = [(work, args.experiment, i, b) for (i, b), n in need.items() for _ in range(n)]
            for key in need:
                tries[key] += need[key]
                if tries[key] > 2 * args.runs + 10:
                    raise SystemExit(f"too many invalid trials in {args.experiment} {key}")
            for r in pool.imap_unordered(trial, batch):
                f.write(json.dumps(r) + "\n")
                f.flush()
                if r["valid"]:
                    need[(r["cell"], r["build"])] -= 1


def flat(r, prefix=""):
    for key, value in r.items():
        if isinstance(value, dict):
            yield from flat(value, f"{prefix}{key}.")
        elif isinstance(value, bool):
            yield prefix + key, value


def summary(args):
    """One row per experiment, cell and build: valid and invalid trials, how many valid trials
    had each recorded flag set, and the edit buffers seen."""
    work = args.work.resolve()
    rows = []
    for experiment, cells in EXPERIMENTS.items():
        path = work / "results" / f"{experiment}.jsonl"
        trials = [json.loads(line) for line in path.open()] if path.exists() else []
        for index, cell in enumerate(cells):
            for build in BUILDS:
                mine = [t for t in trials if t["cell"] == index and t["build"] == build]
                valid = [t for t in mine if t["valid"]]
                if len(valid) < args.runs:
                    raise SystemExit(f"{experiment} {cell.label} {build}: {len(valid)} valid trials")
                counts = Counter()
                for t in valid:
                    counts.update(key for key, value in flat(t) if value and key != "valid")
                row = {"experiment": experiment, "label": cell.label, "build": build,
                       "valid": len(valid), "invalid": len(mine) - len(valid),
                       "counts": dict(sorted(counts.items()))}
                if any("buffer" in t for t in valid):
                    row["buffers"] = dict(Counter(t["buffer"] for t in valid))
                rows.append(row)
    out = HERE / "summary.jsonl"
    out.write_text("".join(json.dumps(row, ensure_ascii=True) + "\n" for row in rows))
    print(f"wrote {len(rows)} rows to {out.relative_to(ROOT)}")


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--work", type=Path, default=ROOT / "target" / "zle-noflsh",
                   help="build.sh's work directory (default: target/zle-noflsh)")
    sub = p.add_subparsers(dest="command", required=True)
    r = sub.add_parser("run", help="run one experiment until each cell has RUNS valid trials")
    r.add_argument("experiment", choices=list(EXPERIMENTS))
    r.add_argument("--runs", type=int, default=20)
    r.add_argument("--jobs", type=int, default=6)
    s = sub.add_parser("summary", help="count the saved trials into summary.jsonl")
    s.add_argument("--runs", type=int, default=20, help="valid trials each cell must have")
    args = p.parse_args()
    run(args) if args.command == "run" else summary(args)


if __name__ == "__main__":
    main()
