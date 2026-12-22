#!/usr/bin/env python3
"""Trace where ZLE loses the first character typed after ^C in the same write, on zsh master.

Starts `zsh -o no_global_rcs -i` on a PTY with PS1='race> ', attaches gdb with SIGINT passed
through, writes ^C and "echo CF_RESIDUE" in one write, waits, then writes Enter. Breakpoints print
one HIT line each (and backtraces) at: zhandler; the line after the read() in raw_getbyte(); the
EINTR return of getbyte(); zlecore() after getkeycmd(); selfinsert(); zleread() after zlecore().
Line numbers are for zsh master 9f2a94f1a. --no-gdb runs the same trial without gdb.

Needs gdb and a build with debug information. configure links with -s unless LDFLAGS is set, so
build with `CFLAGS="-g -O0" LDFLAGS=-g bash build.sh WORK VARIANT`. In a VM only:
  uv run --offline --no-project python -I residue-path.py --zsh WORK/VARIANT/bin/zsh --runs 3 --out DIR
"""

import argparse
import json
import os
from pathlib import Path
import pty
import select
import signal
import subprocess
import tempfile
import termios
import time

PROMPT = b"race> "
LINES = {"read": 852, "eintr": 919, "getkeycmd": 1137, "after_zlecore": 1369}
GDB = """set pagination off
set confirm off
handle SIGINT nostop noprint pass
handle SIGCHLD nostop noprint pass
handle SIGWINCH nostop noprint pass
handle SIGALRM nostop noprint pass
break zhandler
commands
  silent
  printf "HIT zhandler sig=%d errflag=%d\\n", sig, errflag
  bt 12
  continue
end
break zle_main.c:{read}
commands
  silent
  printf "HIT raw_getbyte read ret=%d byte=%d errflag=%d\\n", ret, *cptr, errflag
  bt 10
  continue
end
break zle_main.c:{eintr}
commands
  silent
  printf "HIT getbyte EINTR return errflag=%d\\n", errflag
  bt 6
  continue
end
break zle_main.c:{getkeycmd}
commands
  silent
  if bindk
    printf "HIT zlecore after getkeycmd bindk=%s lastchar=%d errflag=%d\\n", bindk->nam, lastchar, errflag
  else
    printf "HIT zlecore after getkeycmd bindk=NULL lastchar=%d errflag=%d\\n", lastchar, errflag
  end
  continue
end
break selfinsert
commands
  silent
  printf "HIT selfinsert lastchar=%d errflag=%d zlell=%d\\n", lastchar, errflag, zlell
  bt 8
  continue
end
break zle_main.c:{after_zlecore}
commands
  silent
  printf "HIT zleread after zlecore errflag=%d zlell=%d\\n", errflag, zlell
  if zlell > 0
    printf "LINE "
    output zleline[0]@zlell
    echo \\n
  end
  continue
end
continue
"""


def esc(data):
    return "".join(chr(b) if 32 <= b < 127 and b != 92 else "\\x%02x" % b for b in data)


class Pty:
    def __init__(self, argv, env):
        self.out = b""
        self.last = time.monotonic()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                    signal.signal(sig, signal.SIG_DFL)
                os.chdir(env["HOME"])
                termios.tcsetwinsize(0, (24, 80))
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)

    def pump(self, timeout):
        if select.select([self.fd], [], [], max(timeout, 0))[0]:
            data = os.read(self.fd, 65536)
            if not data:
                raise RuntimeError("the shell ended")
            self.out += data
            self.last = time.monotonic()

    def quiet(self, seconds, limit=60):
        deadline = time.monotonic() + limit
        while time.monotonic() - self.last < seconds:
            if time.monotonic() > deadline:
                raise RuntimeError("output did not settle")
            self.pump(0.05)

    def wait_for(self, marker, limit=30):
        deadline = time.monotonic() + limit
        while marker not in self.out:
            if time.monotonic() > deadline:
                raise RuntimeError(f"no {marker!r}: {esc(self.out[-200:])}")
            self.pump(0.05)

    def close(self):
        os.close(self.fd)
        deadline = time.monotonic() + 3
        while not os.waitpid(self.pid, os.WNOHANG)[0]:
            if time.monotonic() > deadline:
                os.kill(self.pid, signal.SIGKILL)
                os.waitpid(self.pid, 0)
                break
            time.sleep(0.05)


def attach(pid, home):
    cmds = home / "gdb.cmds"
    text = GDB
    for key, value in LINES.items():
        text = text.replace("{" + key + "}", str(value))
    cmds.write_text(text)
    log = home / "gdb.log"
    proc = subprocess.Popen(["gdb", "-q", "-batch", "-x", str(cmds), "-p", str(pid)],
                            stdout=log.open("w"), stderr=subprocess.STDOUT)
    deadline = time.monotonic() + 120
    while True:
        status = Path(f"/proc/{pid}/status").read_text()
        tracer = int(status.split("TracerPid:")[1].split()[0])
        state = status.split("State:")[1].split()[0]
        if tracer and state == "S" and "Breakpoint 6 at" in log.read_text():
            return proc, log
        if time.monotonic() > deadline or proc.poll() is not None:
            raise RuntimeError("gdb did not attach: " + log.read_text()[-400:])
        time.sleep(0.2)


def trial(zsh, modules, gdb_on):
    with tempfile.TemporaryDirectory(prefix="residue-path-") as name:
        home = Path(name)
        (home / ".zshrc").write_text(f"module_path=({modules})\nPS1='race> '\nbindkey -e\n")
        env = {"HOME": str(home), "ZDOTDIR": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8",
               "TERM": "xterm-256color", "HISTFILE": "/dev/null"}
        s = Pty([zsh, "-o", "no_global_rcs", "-i"], env)
        proc = log = None
        try:
            s.wait_for(PROMPT)
            s.quiet(0.5)
            if gdb_on:
                proc, log = attach(s.pid, home)
                s.quiet(1.0)
            begin = len(s.out)
            os.write(s.fd, b"\x03echo CF_RESIDUE")
            s.last = time.monotonic()
            s.quiet(3.0 if gdb_on else 0.5)
            mark = len(s.out)
            os.write(s.fd, b"\r")
            s.last = time.monotonic()
            s.quiet(3.0 if gdb_on else 0.5)
            before, after = s.out[begin:mark], s.out[mark:]
        finally:
            s.close()
            if proc:
                try:
                    proc.wait(timeout=60)
                except subprocess.TimeoutExpired:
                    proc.kill()
        text = log.read_text() if log else ""
        return {"gdb": gdb_on, "cho_ran": b"command not found: cho" in after,
                "echo_ran": b"\nCF_RESIDUE" in after.replace(b"\r", b""),
                "before": esc(before), "after": esc(after), "gdb_log": text}


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--zsh", required=True)
    p.add_argument("--runs", type=int, default=3)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--no-gdb", action="store_true", help="the same trial without gdb, as a control")
    args = p.parse_args()
    zsh = str(Path(args.zsh).resolve())
    version = subprocess.run([zsh, "-fc", "print -r -- $ZSH_VERSION"], capture_output=True,
                             text=True).stdout.strip()
    modules = Path(zsh).parent.parent / "lib" / "zsh" / version
    args.out.mkdir(parents=True, exist_ok=True)
    kind = "nogdb" if args.no_gdb else "gdb"
    path = args.out / f"residue-path-{kind}-{time.strftime('%Y%m%dT%H%M%S')}.jsonl"
    with path.open("w") as out:
        for i in range(args.runs):
            r = trial(zsh, modules, not args.no_gdb)
            r["trial"] = i
            out.write(json.dumps(r) + "\n")
            print(f"trial {i}: cho_ran={r['cho_ran']} echo_ran={r['echo_ran']}", flush=True)
            for line in r["gdb_log"].splitlines():
                if line.startswith(("HIT", "LINE")):
                    print("   ", line, flush=True)
    print(f"# {path}")


if __name__ == "__main__":
    main()
