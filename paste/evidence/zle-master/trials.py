#!/usr/bin/env python3
"""PTY trials on zsh master builds, for two questions from zsh-workers.

leak:          after a widget runs `zle -I` (alone, after `zle -M`, after a warning, or around
               `stty`), do ^Z and ^\\ still work in the next command, and what are its VSUSP,
               VQUIT, IXON and NOFLSH settings? Builds: stock, leak-candidate, leak-fix.
typeahead:     a line typed ahead while ZLE or a command is busy, then ^C: does it run?
prompt:        a paste with a ^C at the prompt, in one or two writes: does the later line run?
widget-paste:  the same paste while a widget runs `sleep 3`.
               Builds for the last three: stock, noflsh, noflsh-scan.

Derived from paste/evidence/zle-noflsh/trials.py. Each trial starts a fresh `zsh -f -i` on a PTY
this script owns, with HOME and ZDOTDIR a new empty directory and an empty global startup
directory, types one setup line, then runs one scenario. A marker ran only if it printed as a
whole output line once escape sequences are removed; the commands are `echo PW""NED` and
`echo R""AN` so the echo of typed text cannot match. Invalid trials are retried.

  python3 trials.py --work WORK run EXPERIMENT [--jobs N]
  python3 trials.py --work WORK summary      # WORK/summary.jsonl and Markdown tables
"""

import argparse
import ast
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

PROMPT = b"PRMT> "
SETUP_PS1 = 'PS1="PR${:-MT}> "'  # the typed text never contains the prompt itself
MODE_ON, MODE_OFF = b"\x1b[?2004h", b"\x1b[?2004l"
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
PWNED = b'echo PW""NED'
RAN = b'echo R""AN'
# Master marks prompts and command output with OSC 133 (ESC ] ... ST), so strip OSC too.
ANSI = re.compile(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)"
                  rb"|\x1b[()][0-9A-Za-z]|\x1b[=>]")
CTRL_C, CTRL_Z, CTRL_BS = b"\x03", b"\x1a", b"\x1c"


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
                "susp_undef": a[6][termios.VSUSP] in (b"\x00", 0),
                "quit_undef": a[6][termios.VQUIT] in (b"\x00", 0)}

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


# ^Xb shows ZLE's edit buffer as BUF[...], with newlines as | and controls in caret notation.
SHOWBUF = "showbuf() { zle -M \"BUF[${BUFFER//$'\\n'/|}]\" }; zle -N showbuf; bindkey '^Xb' showbuf"
BUF = re.compile(rb"BUF\[(.*?)\]")


def with_showbuf(*parts):
    return "; ".join(p for p in (SHOWBUF, *parts) if p)


def read_buffer(sh, r):
    """Ask for the edit buffer, twice if needed: after ^C stopped a `sched` event at the prompt,
    ZLE takes the next key into the line the interrupt cancelled, in every build."""
    for _ in range(2):
        mark = len(sh.out)
        sh.write(b"\x18b")
        sh.pump_for(0.4)
        found = BUF.findall(text(sh.out[mark:]))
        if found:
            r["buffer"] = found[-1].decode("ascii", "backslashreplace")
            return
    raise Invalid("no buffer report")


def wait_fg(name):
    def busy(sh):
        sh.until(lambda: sh.fg() == name, 6, f"{name} not in foreground")
        sh.pump_for(0.05)
    return busy


def wait_s(seconds):
    return lambda sh: sh.pump_for(seconds)


# ---- leak -------------------------------------------------------------------------------------

def after_widget(key):
    """Press ^T (bound to the row's widget, if any), run `sleep 30`, read the terminal settings
    while it runs, then send `key` (^Z or ^\\). The key worked if within 2 s the shell is back in
    the foreground and reported the job as suspended or quit."""
    word = {CTRL_Z: b"suspended", CTRL_BS: b"quit"}[key]

    def scenario(sh):
        sh.write(b"\x14")
        sh.pump_for(0.5)
        sh.write(b"sleep 30\r")
        wait_fg("sleep")(sh)
        r = {"cmd": sh.flags()}
        mark = len(sh.out)
        sh.write(key)
        end = time.monotonic() + 2
        while time.monotonic() < end and sh.fg() != "shell":
            sh.pump(0.01)
        sh.pump_for(0.3)
        r["key_worked"] = sh.fg() == "shell" and word in text(sh.out[mark:])
        if sh.fg() != "shell":
            sh.write(CTRL_C)
        sh.settle()
        return r
    return scenario


# ---- typeahead and pastes ---------------------------------------------------------------------

def typeahead(trigger, busy):
    """Send trigger, wait until busy() says the shell is occupied, type `echo R""AN` and CR,
    then ^C. Records the settings while busy, whether the typed line ran whole (`ran`) or
    without its first letter (`tail_ran`), and the edit buffer afterwards."""
    def scenario(sh):
        begin = len(sh.out)
        sh.write(trigger)
        busy(sh)
        r = {"busy": sh.flags()}
        mark = len(sh.out)
        sh.write(RAN + b"\r")
        sh.pump_for(0.1)
        if b'R""AN' in text(sh.out[mark:]) and not r["busy"]["icanon"]:
            raise Invalid("ZLE read the typed line before ^C, so it was not busy")
        sh.write(CTRL_C)
        sh.settle()
        r["ran"] = ran(sh.out[begin:], b"RAN")
        r["tail_ran"] = not r["ran"] and b"command not found: cho" in text(sh.out[begin:])
        read_buffer(sh, r)
        return r
    return scenario


def paste(writes, trigger=b"", busy=None):
    """Optionally send trigger and wait for busy(). Then write each (delay_ms, bytes), wait
    1.5 s, settle, and read the edit buffer. Records whether `PWNED` ran."""
    def scenario(sh):
        begin = len(sh.out)
        if trigger:
            sh.write(trigger)
            busy(sh)
        for delay, data in writes:
            sh.pump_for(delay / 1000)
            sh.write(data)
        sh.pump_for(1.5)
        sh.settle()
        r = {"ran": ran(sh.out[begin:], b"PWNED")}
        read_buffer(sh, r)
        return r
    return scenario


@dataclass
class Cell:
    label: str
    setup: str
    scenario: Callable


WIDGET = "zle -N w; bindkey '^T' w"
COMPLETION = "zle -C c complete-word _c; bindkey '^T' c"
FIRST = OPEN + b"echo one"
REST = b"\r" + PWNED + b"\r" + CLOSE
LEAK_WIDGETS = [
    ("no widget", ""),
    ("`zle -I`", "w() { zle -I }; " + WIDGET),
    ("`zle -M hi; zle -I`", "w() { zle -M hi; zle -I }; " + WIDGET),
    ("`cd` to a missing directory, then `zle -I`", "w() { cd /nonexistent-zwp; zle -I }; " + WIDGET),
    ("`zle -I; stty -ixon; zle -I`", "w() { zle -I; stty -ixon </dev/tty; zle -I }; " + WIDGET),
]
SLOW_WIDGET = "w() { sleep 3 }; " + WIDGET

LEAK_BUILDS = ("stock", "leak-candidate", "leak-fix")
SCAN_BUILDS = ("stock", "noflsh", "noflsh-scan")
ALL_BUILDS = LEAK_BUILDS + SCAN_BUILDS[1:] + ("noflsh-scan2",)

EXPERIMENTS = {
    "leak": (LEAK_BUILDS, [
        Cell(f"{name}, then {keyname}", setup, after_widget(key))
        for name, setup in LEAK_WIDGETS for keyname, key in (("^Z", CTRL_Z), ("^\\", CTRL_BS))
    ]),
    "typeahead": (SCAN_BUILDS, [
        Cell("A widget running `sleep 3`", with_showbuf(SLOW_WIDGET),
             typeahead(b"\x14", wait_fg("sleep"))),
        Cell("A widget in a 3 s shell loop",
             with_showbuf("w() { typeset -F SECONDS=0; while (( SECONDS < 3 )); do :; done }; "
                          + WIDGET),
             typeahead(b"\x14", wait_s(0.5))),
        Cell("A completion function running `sleep 3`",
             with_showbuf("_c() { sleep 3; compadd foo }; " + COMPLETION),
             typeahead(b"\x14", wait_fg("sleep"))),
        Cell("`zle-line-finish` running `sleep 2`",
             with_showbuf("zle-line-finish() { sleep 2 }; zle -N zle-line-finish"),
             typeahead(b": x\r", wait_fg("sleep"))),
        Cell("`sched +1 sleep 2`, firing at the prompt", with_showbuf("sched +1 sleep 2"),
             typeahead(b"", wait_fg("sleep"))),
        Cell("`sleep 60`", with_showbuf(), typeahead(b"sleep 60\r", wait_fg("sleep"))),
    ]),
    "prompt": (SCAN_BUILDS, [
        Cell("One write", with_showbuf(), paste([(0, FIRST + CTRL_C + REST)])),
        *(Cell(f"Two writes {d} ms apart, `^C` starting the second", with_showbuf(),
               paste([(0, FIRST), (d, CTRL_C + REST)]))
          for d in (0, 1, 5, 20, 50, 100)),
        *(Cell(f"Two writes {d} ms apart, `^C` ending the first", with_showbuf(),
               paste([(0, FIRST + CTRL_C), (d, REST)]))
          for d in (50, 1000)),
    ]),
    "widget-paste": (SCAN_BUILDS, [
        Cell("One write", with_showbuf(SLOW_WIDGET),
             paste([(0, FIRST + CTRL_C + REST)], b"\x14", wait_fg("sleep"))),
        *(Cell(f"Two writes {d} ms apart, `^C` ending the first", with_showbuf(SLOW_WIDGET),
               paste([(0, FIRST + CTRL_C), (d, REST)], b"\x14", wait_fg("sleep")))
          for d in (100, 300, 500, 1000)),
    ]),
}


def trial(job):
    work, experiment, index, build = job
    cell = EXPERIMENTS[experiment][1][index]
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
    builds, cells = EXPERIMENTS[args.experiment]
    builds = args.builds.split(",") if args.builds else builds
    for build in builds:
        if not (work / build / "bin" / "zsh").is_file():
            raise SystemExit(f"no {build} build in {work}")
    (work / "homes").mkdir(parents=True, exist_ok=True)
    (work / "results").mkdir(exist_ok=True)
    need = {(i, b): args.runs for i in range(len(cells)) for b in builds}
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
    work = args.work.resolve()
    rows = []
    for experiment, (builds, cells) in EXPERIMENTS.items():
        path = work / "results" / f"{experiment}.jsonl"
        if not path.exists():
            continue
        trials = [json.loads(line) for line in path.open()]
        present = {t["build"] for t in trials}
        for index, cell in enumerate(cells):
            for build in [b for b in ALL_BUILDS if b in present]:
                mine = [t for t in trials if t["cell"] == index and t["build"] == build]
                valid = [t for t in mine if t["valid"]]
                counts = Counter()
                for t in valid:
                    counts.update(key for key, value in flat(t) if value and key != "valid")
                    # `ran` is judged when the shell goes quiet. A line that ZLE only reads
                    # once the next key (the buffer query) arrives runs after that; the
                    # trial's saved output tail shows it, sometimes after the terminal's echo
                    # of that key (^Xb) when it arrived while the line ran.
                    marker = b"RAN" if experiment == "typeahead" else b"PWNED"
                    tail = ast.literal_eval(t["tail"]).replace(b"^Xb", b"")
                    if "ran" in t and not t["ran"] and ran(tail, marker):
                        counts["ran_after_next_key"] += 1
                row = {"experiment": experiment, "label": cell.label, "build": build,
                       "valid": len(valid), "invalid": len(mine) - len(valid),
                       "counts": dict(sorted(counts.items()))}
                if any("buffer" in t for t in valid):
                    row["buffers"] = dict(Counter(t["buffer"] for t in valid))
                rows.append(row)
    (work / "summary.jsonl").write_text(
        "".join(json.dumps(row, ensure_ascii=True) + "\n" for row in rows))
    print(f"wrote {len(rows)} rows to {work / 'summary.jsonl'}")


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--work", type=Path, required=True)
    sub = p.add_subparsers(dest="command", required=True)
    r = sub.add_parser("run")
    r.add_argument("experiment", choices=list(EXPERIMENTS))
    r.add_argument("--runs", type=int, default=20)
    r.add_argument("--jobs", type=int, default=4)
    r.add_argument("--builds", help="comma-separated builds instead of the experiment's own")
    sub.add_parser("summary")
    args = p.parse_args()
    run(args) if args.command == "run" else summary(args)


if __name__ == "__main__":
    main()
