#!/usr/bin/env python3
"""Probes for guard configurations, built on an unchanged copy of tests/race-probes.py (its Shell class,
startup file, validity rules and polling).

Probes (each trial is a fresh interactive shell on a PTY in a throwaway HOME):
  recipient  item 4: a whole paste into a reader that exits normally (cat at a pasted ^D, head -n1), with
             the shell or a second recording program as the next reader
  catcher    item 5: a paste with ^C into a program that catches SIGINT and keeps reading (read loop in a
             subshell, Python REPL, less)
  keys       items 8 and 17: genuine keystrokes around a pasted ^C at the prompt, the user's own ^C or ^D,
             and commands that exit with a chosen status; the edit buffer is read with a key binding
  caught     item 17: a paste into a perl reader that catches SIGINT and exits with a chosen status
  cat2       item 18: a paste into cat with two control characters
"""

import argparse
import importlib.util
import multiprocessing
import os
from pathlib import Path
import re
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("race_probes", HERE / "race-probes.py")
rp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rp)
Invalid, Shell = rp.Invalid, rp.Shell
OPEN, CLOSE, PROMPT = rp.OPEN, rp.CLOSE, rp.PROMPT

ANSI = re.compile(rb"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][A-Za-z0-9]|\x1b[=>78M]")
KEYS = b"jkqvwx"  # typed keys: letters that appear in no prompt, paste or command used here

BINDINGS = {
    "bash": ["bind -x '\"\\C-xp\": printf %s \"$READLINE_LINE\" > \"$HOME/buf\"'"],
    "zsh": ['dumpbuf() { print -rn -- "$BUFFER" > "$HOME/buf" }', "zle -N dumpbuf", "bindkey '^Xp' dumpbuf"],
}
CONFIGS = {  # name: (rc lines before the files, guard?, discard?)
    "none": ([], False, False),
    "A": ([], True, False),
    "B": ([], True, True),
    "C": (["stty noflsh"], True, False),
    "D": (["stty noflsh"], True, True),
    "N": (["stty noflsh"], False, False),
    "E": (["stty noflsh"], False, True),
}


def clean(data):
    return ANSI.sub(b"", data).replace(b"\r", b"\n")


def lines(data):
    return [line.strip() for line in clean(data).split(b"\n")]


def has_line(data, word):
    return word in lines(data)


def not_found(data, word):
    """The shell reported `word` as an unknown command."""
    text = clean(data)
    return (word + b": command not found") in text or (b"command not found: " + word) in text


def quiet(shell, seconds=0.4, limit=8.0, need_shell=False):
    deadline = time.monotonic() + limit
    while True:
        now = time.monotonic()
        if now - shell.last >= seconds and now - shell.mark >= seconds and (
                not need_shell or shell.state()[0] == "shell"):
            return
        if now > deadline:
            if need_shell and shell.state()[0] != "shell":
                raise Invalid(f"{shell.state()[0]} still in the foreground at the end")
            raise Invalid("output did not settle")
        shell.watch(min(now + 0.02, deadline))


def wait_not_shell(shell, timeout=5.0):
    deadline = time.monotonic() + timeout
    while shell.state()[0] in ("shell", "?"):
        if time.monotonic() > deadline:
            raise Invalid("the command did not reach the foreground")
        shell.pump(rp.POLL)
    return time.monotonic()


def send(shell, data):
    os.write(shell.fd, data)
    shell.mark = time.monotonic()


def dump_buffer(shell, home):
    """At a ready prompt, have the editor write its buffer to $HOME/buf; return the bytes."""
    path = home / "buf"
    if path.exists():
        path.unlink()
    send(shell, b"\x18p")
    deadline = time.monotonic() + 3
    while not path.exists():
        if time.monotonic() > deadline:
            raise Invalid("the buffer dump binding did not run")
        shell.watch(time.monotonic() + 0.02)
    shell.watch(time.monotonic() + 0.05)
    return path.read_bytes()


def perl_seen(events):
    return any(e.startswith("state perl") for _, e in events)


def perl_after_shell(events):
    """The discard's perl led the foreground after the shell had taken the terminal back (the reader
    under test may itself be perl)."""
    back = False
    for _, e in events:
        if not e.startswith("state "):
            continue
        comm = e.split()[1]
        if comm != "perl":
            back = True
        elif back:
            return True
    return False


def perl_times(events):
    start = end = None
    for t, e in events:
        if start is None and e.startswith("state perl"):
            start = t
        elif start is not None and end is None and e.startswith("state") and not e.startswith("state perl"):
            end = t
    return start, end


# ---------------------------------------------------------------- flows

def flow_recipient(shell, cfg, home):
    """cfg['reader']: 'cat-eof' or 'head'; cfg['second']: 'shell' or 'program'."""
    reader, second = cfg["reader"], cfg["second"]
    if reader == "cat-eof":
        paste = b"one\r\x04" + b'echo TA""G2\r' + b'echo TA""G3\r'
        first = b"cat > A"
    else:
        paste = b'echo TA""G1\r' + b'echo TA""G2\r' + b'echo TA""G3\r'
        first = b"head -n1 > A"
    command = first + (b"; cat > B" if second == "program" else b"")
    send(shell, command + b"\r")
    wait_not_shell(shell)
    shell.watch(time.monotonic() + 0.05)
    begin = len(shell.out)
    shell.events.clear()
    shell.state_now = None
    t0 = time.monotonic()
    shell.write(paste)
    if second == "program":
        quiet(shell, 0.5)
        if shell.state()[0] == "shell":
            raise Invalid("the second reader was not in the foreground after the paste")
        send(shell, b"\x04")  # end cat > B at a line start
    quiet(shell, need_shell=True)
    out = shell.out[begin:]
    a = (home / "A").read_bytes() if (home / "A").exists() else None
    b = (home / "B").read_bytes() if (home / "B").exists() else None
    return {"ran": [t for t in (b"TAG1", b"TAG2", b"TAG3") if has_line(out, t)], "A": a, "B": b,
            "perl": perl_seen(shell.events), "sent": len(paste)}


def flow_catcher(shell, cfg, home):
    """cfg['program']: 'readloop', 'repl', 'repl-basic' or 'less'; cfg['bracket']: wrap the paste in markers."""
    program = cfg["program"]
    log = home / "LOG"
    if program == "readloop":
        command = (b"( trap 'echo GOT\"\"INT' INT; n=0; while [ $n -lt 50 ]; do if IFS= read -r l; then "
                   b"printf '%s\\n' \"$l\" >> LOG; [ \"$l\" = STOP ] && exit 0; else n=$((n+1)); fi; done )")
        paste = b"PRE1\rPRE2\x03\rPOST1\r"
    elif program.startswith("repl"):
        uv = b"uv run --offline --no-project python -I -q"
        command = (b"PYTHON_BASIC_REPL=1 " if program == "repl-basic" else b"") + uv
        paste = b'print("PRE"+"1")\rprint("PRE"+"2")\x03\rprint("POST"+"1")\r'
    elif program == "less":
        rows = "".join(f"row {i:03d}\n" for i in range(1, 301))
        (home / "rows.txt").write_text(rows)
        command = b"LESSHISTFILE=- less rows.txt"
        paste = b"j50g\x03j250g"
    else:
        raise ValueError(program)
    send(shell, command + b"\r")
    wait_not_shell(shell, 15)
    start_out = len(shell.out)
    if program.startswith("repl"):
        shell.wait_for(b">>> ", timeout=20)
    elif program == "less":
        shell.wait_for(b"row 001", timeout=10)
    shell.watch(time.monotonic() + 0.3)
    mode = shell.mode
    if cfg.get("bracket"):
        paste = OPEN + paste + CLOSE
    begin = len(shell.out)
    shell.events.clear()
    shell.state_now = None
    shell.write(paste)
    quiet(shell, 0.6, limit=10)
    during = shell.out[begin:]
    fg_after = shell.state()[0]
    result = {"mode_before": mode, "fg_after_paste": fg_after, "flag_after_paste": shell.state()[1]}
    if program == "readloop":
        result["got_int"] = has_line(during, b"GOTINT")
        send(shell, b"STOP\r")
        quiet(shell, need_shell=True)
        result["log"] = log.read_bytes().split(b"\n")[:-1] if log.exists() else []
        result["shell_ran"] = [w for w in (b"PRE1", b"PRE2", b"POST1") if not_found(shell.out[begin:], w)]
    elif program.startswith("repl"):
        result["executed"] = [w for w in (b"PRE1", b"PRE2", b"POST1") if has_line(during, w)]
        result["kbint"] = b"KeyboardInterrupt" in clean(during)
        if fg_after != "shell":
            mark = len(shell.out)
            send(shell, b"\r")  # one Enter, as a user might press after a paste left in the input
            quiet(shell, 0.6, limit=10)
            result["after_enter"] = [w for w in (b"PRE1", b"PRE2", b"POST1") if has_line(shell.out[mark:], w)]
            fg_after = shell.state()[0]
        if fg_after == "shell":
            result["repl_exited"] = True
        else:
            result["repl_exited"] = False
            send(shell, b"\x04")
            shell.watch(time.monotonic() + 1.0)
            if shell.state()[0] != "shell":
                send(shell, b"\x15exit()\r")
            quiet(shell, need_shell=True, limit=15)
        after = shell.out[begin:]
        result["shell_ran"] = [w for w in (b"PRE1", b"PRE2", b"POST1") if not_found(after, w)]
    else:  # less
        result["less_exited"] = fg_after == "shell"
        result["pre_reached"] = b"row 050" in clean(during)
        result["post_reached"] = b"row 250" in clean(during)
        if fg_after != "shell":
            send(shell, b"q")
        quiet(shell, need_shell=True)
    result["perl"] = perl_seen(shell.events)
    return result


def type_keys(shell, at, gap):
    """Write KEYS one byte at a time from monotonic time `at`, `gap` seconds apart; return send times."""
    times = []
    for i, key in enumerate(KEYS):
        target = at + i * gap
        shell.watch(target)
        send(shell, bytes([key]))
        times.append(time.monotonic())
    return times


def flow_keys(shell, cfg, home):
    """cfg['case']: 'prompt-paste' (bracketed paste with ^C at a ready prompt, then keys),
    'own-intr' (cat, the user's own ^C, then keys), 'own-eof' (cat, the user's ^D, then keys),
    'during-intr' (keys typed while cat runs, then the user's ^C), 'status' (keys typed while
    `sh -c 'sleep 0.3; exit S'` runs). cfg['delay'] seconds from the trigger to the first key."""
    case, delay, gap = cfg["case"], cfg.get("delay", 0.0), cfg.get("gap", 0.05)
    shell.events.clear()
    shell.state_now = None
    if case == "prompt-paste":
        start, end = shell.write(OPEN + b"echo one\x03\r" + rp.LATER + b"\r" + CLOSE)
        t0 = end
        sent = type_keys(shell, end + delay, gap)
    elif case in ("own-intr", "own-eof"):
        send(shell, b"cat > /dev/null\r")
        shell.wait_fg("cat")
        shell.watch(time.monotonic() + 0.1)
        shell.events.clear()
        shell.state_now = None
        send(shell, b"\x03" if case == "own-intr" else b"\x04")
        t0 = shell.mark
        sent = type_keys(shell, t0 + delay, gap)
    elif case == "during-intr":
        send(shell, b"cat > /dev/null\r")
        shell.wait_fg("cat")
        shell.watch(time.monotonic() + 0.1)
        sent = type_keys(shell, time.monotonic(), 0.01)
        shell.watch(time.monotonic() + 0.1)
        shell.events.clear()
        shell.state_now = None
        send(shell, b"\x03")
        t0 = shell.mark
    elif case == "status":
        send(shell, f"sh -c 'sleep 0.3; exit {cfg['status']}'\r".encode())
        shell.wait_fg("sh")
        shell.watch(time.monotonic() + 0.1)
        shell.events.clear()
        shell.state_now = None
        t0 = time.monotonic()
        sent = type_keys(shell, t0, 0.01)
        if shell.state()[0] != "sh":
            raise Invalid("the command ended before the keys were typed")
    else:
        raise ValueError(case)
    quiet(shell, need_shell=True)
    if shell.mode != "h":
        raise Invalid("no prompt with bracketed paste on before the buffer dump")
    if case == "prompt-paste" and cfg["shell"] == "bash":
        # Bash keeps the paste in the buffer after the pasted ^C, and the pending interrupt discards the
        # line when a binding runs a command; Readline echoes only keys it has read (ECHO is off), so read
        # the kept keys from what it echoed after the paste.
        buf = clean(shell.out)
        buf = buf[buf.rfind(b"NED"):]
    else:
        buf = dump_buffer(shell, home)
    kept = bytes(k for k in KEYS if k in buf)
    pstart, pend = perl_times(shell.events)
    return {"buffer": buf, "kept": kept, "all": kept == KEYS, "none": kept == b"",
            "perl": pstart is not None, "perl_end": None if pend is None else pend - t0,
            "first_key": sent[0] - t0 if sent else None,
            "pwned": has_line(shell.out, b"PWNED")}


def flow_caught(shell, cfg, home):
    status = cfg["status"]
    reader = (f"perl -e '$SIG{{INT}} = sub {{ exit {status} }}; 1 while <STDIN>'" if status is not None
              else "cat > /dev/null")
    send(shell, reader.encode() + b"\r")
    wait_not_shell(shell)
    shell.watch(time.monotonic() + 0.05)
    begin = len(shell.out)
    shell.events.clear()
    shell.state_now = None
    shell.write(b"hello" + rp.CONTROLS[cfg["control"]] + b"\r" + rp.LATER + b"\r")
    quiet(shell, need_shell=True)
    return {"ran": rp.ran(shell.out[begin:]), "perl": perl_after_shell(shell.events)}


def flow_cat2(shell, cfg, home):
    """Into cat: hello, first control, CR, `fill` filler bytes, second control, CR, LATER, CR (one chunk)."""
    c1, c2 = (rp.CONTROLS[c] for c in cfg["controls"])
    send(shell, b"cat > /dev/null\r")
    shell.wait_fg("cat")
    shell.watch(time.monotonic() + 0.05)
    begin = len(shell.out)
    shell.events.clear()
    shell.state_now = None
    t0, _ = shell.write(b"hello" + c1 + b"\r" + rp.filler(cfg["fill"]) + c2 + b"\r" + rp.LATER + b"\r")
    quiet(shell, need_shell=True)
    states = [f"{1000 * (t - t0):.1f}ms {e[6:]}" for t, e in shell.events if e.startswith("state")]
    return {"ran": rp.ran(shell.out[begin:]), "perl": perl_seen(shell.events), "states": states}


def flow_cmdend(shell, cfg, home):
    """As race-probes cmdend (sleep 0.2, one bracketed paste with ^C at its nominal end + offset), then read
    the edit buffer: which pasted lines ran, and which are left in the buffer for the user."""
    send(shell, b"sleep 0.2\r")
    started = shell.wait_fg("sleep")
    shell.watch(started + 0.2 + cfg["offset"])
    begin = len(shell.out)
    shell.events.clear()
    shell.state_now = None
    at_write = shell.state()
    mode = shell.mode
    shell.write(OPEN + b"echo one" + rp.CONTROLS[cfg["control"]] + b"\r" + rp.LATER + b"\r" + CLOSE)
    quiet(shell, need_shell=True)
    out = shell.out[begin:]
    try:
        buf = dump_buffer(shell, home)
        dumped = True
    except Invalid:
        buf, dumped = None, False
    return {"phase": "sleep running" if at_write[0] == "sleep" else "after sleep", "mode": mode,
            "ran": has_line(out, b"PWNED"), "one_ran": has_line(out, b"one"),
            "kept": None if buf is None else (b'echo PW""NED' in buf), "buffer": buf, "dumped": dumped}


FLOWS = {"cmdend": flow_cmdend, "recipient": flow_recipient, "catcher": flow_catcher, "keys": flow_keys, "caught": flow_caught,
         "cat2": flow_cat2}


def trial(cfg):
    with tempfile.TemporaryDirectory(prefix="gcfg-") as home:
        home = Path(home)
        try:
            shell = Shell(cfg, home)
        except OSError as error:
            return {"invalid": f"could not start the shell: {error}"}
        try:
            shell.prompt()
            shell.watch(time.monotonic() + 0.05)
            return FLOWS[cfg["flow"]](shell, cfg, home)
        except Invalid as error:
            return {"invalid": str(error)}
        finally:
            shell.close()


def run_many(cfgs, jobs):
    if jobs > 1:
        with multiprocessing.get_context("fork").Pool(jobs) as pool:
            return pool.map(trial, cfgs, chunksize=1)
    return [trial(c) for c in cfgs]


def base(args, shell, config):
    pre, guard, discard = CONFIGS[config]
    mit = HERE.parent / "mitigations" / shell
    ext = "bash" if shell == "bash" else "zsh"
    files = ([mit / f"paste-guard.{ext}"] if guard else []) + ([mit / f"discard-after-signal.{ext}"] if discard else [])
    rc = [*BINDINGS[shell], *pre, *[f"source {shlex.quote(str(p))}" for p in files]]
    exe = shutil.which(shell, path=os.environ["PATH"] if shell == "bash" else
                       f"/tmp/zshpkg/root/usr/bin:{os.environ['PATH']}")
    env = {"PATH": f"/tmp/zshpkg/root/usr/bin:{os.environ['PATH']}"} if shell == "zsh" else {}
    env.update({"UV_PYTHON_INSTALL_DIR": str(Path.home() / ".local/share/uv/python"),
                "UV_CACHE_DIR": str(Path.home() / ".cache/uv")})
    return {"shell": shell, "executable": os.path.abspath(exe),
            "zsh_modules": "/tmp/zshpkg/root/usr/lib/x86_64-linux-gnu/zsh/5.9" if shell == "zsh" else None,
            "rc": rc, "env": env, "show": False}


def summarize(label, results, fmt):
    valid = [r for r in results if "invalid" not in r]
    invalid = [r["invalid"] for r in results if "invalid" in r]
    line = f"{label:44} n={len(valid):3d}  " + fmt(valid)
    if invalid:
        line += f"  invalid {len(invalid)}"
    print(line, flush=True)
    for reason in sorted(set(invalid)):
        print(f"    invalid x{invalid.count(reason)}: {reason[:160]}", flush=True)
    return valid


def frac(valid, pred):
    return f"{sum(1 for r in valid if pred(r))}/{len(valid)}"


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("probe", choices=list(FLOWS))
    p.add_argument("--shells", default="bash,zsh")
    p.add_argument("--configs", default="A,C")
    p.add_argument("--runs", type=int, default=20)
    p.add_argument("--jobs", type=int, default=4)
    p.add_argument("--variants", default="", help="probe-specific list")
    p.add_argument("--delays", default="0", help="keys: ms from the trigger to the first key")
    p.add_argument("--gap", type=float, default=50, help="keys: ms between keys")
    p.add_argument("--controls", default="C")
    p.add_argument("--fills", default="0")
    p.add_argument("--bracket", action="store_true")
    p.add_argument("--dump", action="store_true", help="print every valid result")
    args = p.parse_args()
    print(f"{args.probe}; runs {args.runs}; jobs {args.jobs}; loadavg {Path('/proc/loadavg').read_text().strip()}",
          flush=True)
    exit_status = 0
    for shell in args.shells.split(","):
        for config in args.configs.split(","):
            b = base(args, shell, config)
            rows = []
            if args.probe == "recipient":
                for v in (args.variants or "cat-eof:shell,head:shell,cat-eof:program,head:program").split(","):
                    reader, second = v.split(":")
                    rows.append((v, {**b, "flow": "recipient", "reader": reader, "second": second}))
            elif args.probe == "catcher":
                for v in (args.variants or "readloop,repl,repl-basic,less").split(","):
                    rows.append((v + (" bracketed" if args.bracket else ""),
                                 {**b, "flow": "catcher", "program": v, "bracket": args.bracket}))
            elif args.probe == "keys":
                for v in (args.variants or "prompt-paste").split(","):
                    case, _, status = v.partition(":")
                    for d in args.delays.split(","):
                        rows.append((f"{v} d={d}ms", {**b, "flow": "keys", "case": case,
                                                      "status": status or None, "delay": float(d) / 1000,
                                                      "gap": args.gap / 1000}))
            elif args.probe == "caught":
                for v in (args.variants or "cat,0,1").split(","):
                    for c in args.controls.split(","):
                        rows.append((f"{'cat' if v == 'cat' else 'perl exits ' + v} {rp.NAMES[c]}",
                                     {**b, "flow": "caught", "status": None if v == "cat" else int(v), "control": c}))
            elif args.probe == "cmdend":
                for c in args.controls.split(","):
                    for off in args.delays.split(","):
                        rows.append((f"{rp.NAMES[c]} offset {off} ms", {**b, "flow": "cmdend", "control": c,
                                                                       "offset": float(off) / 1000}))
            elif args.probe == "cat2":
                for v in (args.variants or "CC").split(","):
                    for f in args.fills.split(","):
                        rows.append((f"{rp.NAMES[v[0]]} then {rp.NAMES[v[1]]}, {f} filler", {**b, "flow": "cat2",
                                     "controls": v, "fill": int(f)}))
            for label, cfg in rows:
                results = run_many([cfg] * args.runs, args.jobs)
                name = f"{shell} {config} {label}"
                if args.probe == "recipient":
                    def fmt(v):
                        a = sorted({repr(r["A"]) for r in v})
                        b2 = sorted({repr(r["B"]) for r in v})
                        return (f"TAG2 ran {frac(v, lambda r: b'TAG2' in r['ran'])} TAG3 ran "
                                f"{frac(v, lambda r: b'TAG3' in r['ran'])} perl {frac(v, lambda r: r['perl'])}"
                                f"  A={','.join(a)} B={','.join(b2)}")
                elif args.probe == "catcher":
                    def fmt(v):
                        prog = cfg["program"]
                        s = f"fg after paste {sorted({r['fg_after_paste'] for r in v})} mode {sorted({str(r['mode_before']) for r in v})}"
                        if prog == "readloop":
                            logs = {}
                            for r in v:
                                logs[repr(r["log"])] = logs.get(repr(r["log"]), 0) + 1
                            s += f" GOTINT {frac(v, lambda r: r['got_int'])} logs {logs}"
                        elif prog.startswith("repl"):
                            ex = {}
                            for r in v:
                                k = "+".join(x.decode() for x in r["executed"]) or "nothing"
                                ex[k] = ex.get(k, 0) + 1
                            ae = {}
                            for r in v:
                                k = "+".join(x.decode() for x in r.get("after_enter", [])) or "nothing"
                                ae[k] = ae.get(k, 0) + 1
                            s += (f" executed {ex} after one Enter {ae} KeyboardInterrupt {frac(v, lambda r: r['kbint'])}"
                                  f" repl exited {frac(v, lambda r: r['repl_exited'])}")
                        else:
                            s += (f" less exited {frac(v, lambda r: r['less_exited'])} pre-^C part reached less "
                                  f"{frac(v, lambda r: r['pre_reached'])} post-^C part reached less "
                                  f"{frac(v, lambda r: r['post_reached'])}")
                        s += f" shell ran {sorted({repr(r.get('shell_ran')) for r in v})}"
                        return s
                elif args.probe == "keys":
                    def fmt(v):
                        ends = [r["perl_end"] for r in v if r["perl_end"] is not None]
                        dist = {}
                        for r in v:
                            dist[len(r["kept"])] = dist.get(len(r["kept"]), 0) + 1
                        s = (f"all keys kept {frac(v, lambda r: r['all'])} none kept {frac(v, lambda r: r['none'])}"
                             f" keys kept dist {dict(sorted(dist.items()))} perl {frac(v, lambda r: r['perl'])}")
                        if ends:
                            s += f" perl done ms med {1000 * statistics.median(ends):.1f} max {1000 * max(ends):.1f}"
                        s += f" PWNED {frac(v, lambda r: r['pwned'])}"
                        return s
                elif args.probe == "cmdend":
                    def fmt(v):
                        phases = {}
                        for r in v:
                            key = r["phase"]
                            c = phases.setdefault(key, [0, 0, 0, 0, 0])
                            c[0] += r["ran"]; c[1] += bool(r["kept"]); c[2] += not r["dumped"]; c[3] += r["one_ran"]
                            c[4] += 1
                        return "  ".join(f"{k}: later line ran {a[0]}/{a[4]}, first line ran {a[3]}/{a[4]}, "
                                         f"paste left in buffer {a[1]}/{a[4]}, buffer not readable {a[2]}/{a[4]}"
                                         for k, a in sorted(phases.items()))
                else:
                    def fmt(v):
                        return f"ran {frac(v, lambda r: r['ran'])} perl {frac(v, lambda r: r['perl'])}"
                valid = summarize(name, results, fmt)
                if len(valid) != args.runs:
                    exit_status = 1
                if args.dump:
                    for r in valid:
                        print("   ", {k: v for k, v in r.items()})
    print(f"loadavg at end {Path('/proc/loadavg').read_text().strip()}", flush=True)
    return exit_status


if __name__ == "__main__":
    raise SystemExit(main())
