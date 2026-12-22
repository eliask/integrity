"""How the conformance suite starts a line reader on a PTY and reads its processes, on Linux, OpenBSD and
NetBSD.

race-probes.py stays the Linux-only script whose checksum pins the drain-variant results. This module
loads it and gives the suite what it adds: process observation through /proc on Linux and ps(1) on the
BSDs, which have no /proc, and a Shell that also starts Readline's callback program, keeps the name of
the program's tty and works without /proc. The rest of race-probes (its constants, Tmux and Invalid) the
suite takes from `race` here, so that both modules raise the same Invalid.
"""

import importlib.util
import os
from pathlib import Path
import re
import resource
import select
import shlex
import signal
import subprocess
import sys
import termios
import time

spec = importlib.util.spec_from_file_location("race_probes", Path(__file__).with_name("race-probes.py"))
race = importlib.util.module_from_spec(spec)
spec.loader.exec_module(race)

LINE_PROMPT = b"rltest$ "  # the prompt of cbtest.c, Readline's callback-mode test program
LINUX = sys.platform.startswith("linux")


def ps(keywords, *args):
    """ps(1) output lines for these arguments, each split into fields, with one headerless -o per keyword:
    NetBSD, as POSIX says, takes all of an -o argument after its = as the header, commas included."""
    options = [option for keyword in keywords for option in ("-o", f"{keyword}=")]
    result = subprocess.run(["ps", *options, *args], capture_output=True, text=True)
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
    # ucomm is the name the program runs as on OpenBSD and NetBSD; NetBSD's comm is argv[0].
    rows = ps(("state", "ppid", "pgid", "tpgid", "ucomm"), "-p", str(pid))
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
        mask = int(ps(("sigignore",), "-p", str(pid))[0][0], 16)
    return {n for n in range(1, 65) if mask >> (n - 1) & 1}


def environment_holds(pid, entry):
    """Whether a process's environment holds entry, such as HOME=/path."""
    if LINUX:
        try:
            return f"{entry}\0".encode() in Path(f"/proc/{pid}/environ").read_bytes()
        except OSError:
            return False
    # With -e, ps on OpenBSD and NetBSD shows the environment with the command.
    return any(entry in fields for fields in ps(("command",), "-e", "-ww", "-p", str(pid)))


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
    return [int(child) for child, parent, *name in ps(("pid", "ppid", "ucomm"), "-ax")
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
# channels of the same on OpenBSD and NetBSD. A tty read waits in ttyin on OpenBSD, in ttyraw on NetBSD.
LINUX_WAITS = {"0": ("input", "read"), "7": ("input", "poll"), "23": ("input", "select"),
               "270": ("input", "pselect6"), "271": ("input", "ppoll"), "1": ("output", "write")}
BSD_WAITS = {"ttyin": "input", "ttyraw": "input", "select": "input", "poll": "input", "kqread": "input",
             "ttyout": "output"}


def blocked_in(pid):
    """What a process waits for: ("input", name) in a read, select or poll, ("output", name) in a
    write that has no room, or ("other", name). name is the system call on x86-64 Linux, from
    /proc/PID/syscall, or the wait channel on the BSDs, from ps -o wchan."""
    if LINUX:
        call = Path(f"/proc/{pid}/syscall").read_text().split()[0]
        return LINUX_WAITS.get(call, ("other", call))
    rows = ps(("wchan",), "-p", str(pid))
    channel = rows[0][0] if rows else "gone"
    return BSD_WAITS.get(channel, "other"), channel


class Shell(race.Shell):
    """race-probes' Shell, with the start, prompt and state below in place of its own."""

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
        lines = [f"PS1={race.PROMPT.decode()!r}", f"PS2={race.PS2.decode()!r}", "ulimit -c 0", *cfg["rc"]]
        self.prompt_bytes = race.PROMPT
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
            raise race.Invalid("the shell ended early")
        now = time.monotonic()
        seg = self.out[-8:] + data
        self.out += data
        self.last = now
        on, off = seg.rfind(race.MODE_ON), seg.rfind(race.MODE_OFF)
        if on >= 0 or off >= 0:
            mode = "h" if on > off else "l"
            if mode != self.mode:
                self.mode = mode
                self.events.append((now, f"mode {mode}"))
        count = self.out.count(self.prompt_bytes)
        if count != self.prompts:
            self.prompts = count
            self.events.append((now, "prompt"))

    def prompt(self):
        self.wait_for(self.prompt_bytes)
        deadline = time.monotonic() + 3
        while self.mode != "h":
            if time.monotonic() > deadline:
                raise race.Invalid("a prompt without bracketed paste")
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
