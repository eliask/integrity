#!/usr/bin/env python3
"""Which code path abandons a paste when ^C arrives after Readline has started reading it.

Each trial starts a stock program on a PTY, attaches gdb with SIGINT passed through and
breakpoints that print a backtrace and continue, then writes the split paste
OPEN "echo one", 20 ms, ^C CR LATER CR CLOSE. Bash gets breakpoints on throw_to_top_level and
_rl_abort_internal; the callback program cbtest.c, which sets no event hook, on
_rl_abort_internal. Programs: Bash devel, the callback program on Readline devel, Bash 5.3.

Needs gdb, and sudo when /proc/sys/kernel/yama/ptrace_scope is not 0. Rows go to
WORK/results/path-TIME.jsonl, which `trials.py summary` counts with the other blocks:
  uv run --offline --no-project python -I paste/evidence/readline-noflsh/signal-path.py

--scenario residue traces Bash 5.3 instead, on the one write ^C "echo one" and then Enter, which
runs `cho one`. Breakpoints on sigint_sighandler, yy_readline_get and throw_to_top_level print
interrupt_state and Bash's copy of the Readline line, current_readline_line and the index of the
next character it hands the parser. The yy_readline_get call that waits in readline() has already
started when gdb attaches, so the character it returns shows only as the index at the throw. Rows go to
WORK/path-residue-TIME.jsonl, outside results, so `trials.py summary` leaves them out.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))  # -I leaves the script directory out
import trials as t  # noqa: E402

GDB_HEAD = """set pagination off
set confirm off
handle SIGINT nostop noprint pass
handle SIGHUP nostop noprint pass
handle SIGCHLD nostop noprint pass
handle SIGWINCH nostop noprint pass
"""
BREAK = """break {fn}
commands
  bt 12
  continue
end
"""
# pair -> (program, is a Bash, breakpoints)
PROGRAMS = {"devel": ("bash-devel-stock", True, ("throw_to_top_level", "_rl_abort_internal")),
            "callback": ("cbtest-stock", False, ("_rl_abort_internal",)),
            "5.3": ("bash-5.3-stock", True, ("throw_to_top_level", "_rl_abort_internal"))}
CELL = t.split_label("C", 20, "before")
# --scenario residue: what each breakpoint prints, as one "HIT" line each, then a backtrace at the throw.
RESIDUE = b"\x03echo one"
RESIDUE_CELL = "`^C` then `echo one` in one write, then Enter"
RESIDUE_BREAKS = """break sigint_sighandler
commands
  silent
  printf "HIT sigint_sighandler interrupt_state=%d\\n", interrupt_state
  bt 8
  continue
end
break yy_readline_get
commands
  silent
  if current_readline_line
    printf "HIT yy_readline_get index=%d next=%d interrupt_state=%d\\n", current_readline_line_index, current_readline_line[current_readline_line_index], interrupt_state
  else
    printf "HIT yy_readline_get line=NULL interrupt_state=%d\\n", interrupt_state
  end
  continue
end
break throw_to_top_level
commands
  silent
  printf "HIT throw_to_top_level interrupt_state=%d index=%d\\n", interrupt_state, current_readline_line_index
  if current_readline_line
    printf "LINE "
    output current_readline_line
    echo \\n
  end
  bt 12
  continue
end
"""


def gdb_command():
    scope = Path("/proc/sys/kernel/yama/ptrace_scope")
    needs_root = scope.exists() and scope.read_text().strip() != "0" and os.geteuid() != 0
    return (["sudo"] if needs_root else []) + ["gdb", "-q", "-batch"]


def attach(pid, home, breaks):
    cmds = home / "gdb.cmds"
    cmds.write_text(GDB_HEAD + (breaks if isinstance(breaks, str) else "".join(BREAK.format(fn=fn) for fn in breaks))
                    + "continue\n")
    log = home / "gdb.log"
    proc = subprocess.Popen([*gdb_command(), "-x", str(cmds), "-p", str(pid)],
                            stdout=log.open("w"), stderr=subprocess.STDOUT)
    deadline = time.monotonic() + 90
    while True:  # attached, and the program is running again (sleeping in its read)
        status = Path(f"/proc/{pid}/status").read_text()
        tracer = int(status.split("TracerPid:")[1].split()[0])
        state = status.split("State:")[1].split()[0]
        if tracer and state == "S":
            return proc, log
        if time.monotonic() > deadline or proc.poll() is not None:
            raise t.Invalid("gdb did not attach: " + log.read_text()[-300:])
        time.sleep(0.1)


def frames(text):
    """Function names per breakpoint hit, innermost first."""
    hits, cur = [], None
    for line in text.splitlines():
        if line.startswith("Thread ") or line.startswith("Breakpoint ") and ", " in line:
            if cur:
                hits.append(cur)
            cur = []
        elif line.startswith("#") and cur is not None:
            parts = line.split()
            name = parts[3] if len(parts) > 3 and parts[2] == "in" else parts[1]
            cur.append(name)
    if cur:
        hits.append(cur)
    return hits


def path_trial(home, pair):
    _, is_bash, breaks = PROGRAMS[pair]
    s = (t.bash_session("stock", home) if is_bash
         else t.Session([t.PROGRAMS["stock"]], home, prompt=t.CBPROMPT))
    gdb = log = None
    try:
        s.prompt()
        gdb, log = attach(s.pid, home, breaks)
        time.sleep(1.0)
        s.quiet(0.3)
        begin = len(s.out)
        prev = None
        for delay, data in t.split_writes("C", 20, "before"):
            if prev is not None:
                s.wait_until(prev + delay / 1000)
            prev = s.write(data)
        s.settle()
        out = s.out[begin:]
        ran = (b'LINE[echo PW""NED]' in out) if not is_bash else t.ran(out)
    finally:
        s.close()
        if gdb:
            try:
                gdb.wait(timeout=30)
            except subprocess.TimeoutExpired:
                subprocess.run([*gdb_command()[:-3], "kill", str(gdb.pid)])
                gdb.wait(timeout=10)
    text = log.read_text()
    return {"ran": ran, "hits": frames(text), "gdb_tail": text[-600:], "out": t.esc(out[-300:])}


def hits(text):
    """Each breakpoint hit of the residue scenario: its HIT line, the LINE it printed, and frames."""
    found = []
    for line in text.splitlines():
        if line.startswith("HIT "):
            found.append({"hit": line[4:], "frames": []})
        elif line.startswith("LINE ") and found:
            found[-1]["line"] = line[5:]
        elif line.startswith("#") and found:
            found[-1]["frames"].append(line)
    return found


def residue_trial(home):
    s = t.bash_session("stock", home)
    gdb = log = None
    try:
        s.prompt()
        gdb, log = attach(s.pid, home, RESIDUE_BREAKS)
        time.sleep(1.0)
        s.quiet(0.3)
        begin = len(s.out)
        s.write(RESIDUE)
        s.settle()
        mark = len(s.out)
        s.write(b"\r")
        s.settle()
        before, after = s.out[begin:mark], s.out[mark:]
    finally:
        s.close()
        if gdb:
            try:
                gdb.wait(timeout=30)
            except subprocess.TimeoutExpired:
                subprocess.run([*gdb_command()[:-3], "kill", str(gdb.pid)])
                gdb.wait(timeout=10)
    return {"cho": b"cho: command not found" in after, "hits": hits(log.read_text()),
            "before": t.esc(before[-300:]), "after": t.esc(after[-300:])}


def residue(args, work):
    t.PROGRAMS["stock"] = work / "bin" / PROGRAMS["5.3"][0]
    path = work / f"path-residue-{time.strftime('%Y%m%dT%H%M%S')}.jsonl"
    with path.open("w") as log:
        log.write(json.dumps({"block": "path-residue", "runs": args.runs, "uptime_start": t.uptime()}) + "\n")
        for i in range(args.runs):
            r = t.record(log, t.run_trial(residue_trial), block="path-residue", pair="5.3", cell=RESIDUE_CELL,
                         build="stock", trial=i)
            throws = [hit for hit in r.get("hits", []) if hit["hit"].startswith("throw_to_top_level")]
            print(f"residue 5.3 {i}: cho={r.get('cho')} " + (
                "; ".join(f"{hit['hit']} line={hit.get('line')!r}" for hit in throws) or str(r.get("invalid"))),
                flush=True)
        log.write(json.dumps({"uptime_end": t.uptime()}) + "\n")
    print(f"# {path}")


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--work", type=Path, default=t.ROOT / "target" / "readline-noflsh",
                   help="the directory build.sh built into (default: %(default)s)")
    p.add_argument("--runs", type=int, default=3, help="trials per program")
    p.add_argument("--scenario", choices=("split", "residue"), default="split",
                   help="split: ^C in a split paste, on three programs (default); residue: ^C and "
                        "echo one in one write, then Enter, on Bash 5.3")
    args = p.parse_args()
    work = args.work.resolve()
    if args.scenario == "residue":
        return residue(args, work)
    results = work / "results"
    results.mkdir(parents=True, exist_ok=True)
    path = results / f"path-{time.strftime('%Y%m%dT%H%M%S')}.jsonl"
    with path.open("w") as log:
        log.write(json.dumps({"block": "path", "runs": args.runs, "uptime_start": t.uptime()}) + "\n")
        for pair, (name, _, _) in PROGRAMS.items():
            t.PROGRAMS["stock"] = work / "bin" / name
            for i in range(args.runs):
                r = t.record(log, t.run_trial(path_trial, pair), block="path", pair=pair,
                             cell=CELL, build="stock", trial=i)
                hits = [" < ".join(h[:4]) for h in r.get("hits", [])]
                print(f"path {pair:8} {i}: ran={r.get('ran')} hits={hits or r.get('invalid')}",
                      flush=True)
        log.write(json.dumps({"uptime_end": t.uptime()}) + "\n")
    print(f"# {path}")


if __name__ == "__main__":
    main()
