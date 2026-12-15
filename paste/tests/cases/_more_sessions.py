"""Sessions for mux_more.py: U's _sessions.py, plus extra attached clients and signal readers.

Every child that leads to a pane resets SIGINT, SIGQUIT and SIGTSTP to the default (_sessions
default_signals): the attached clients, the CLIs and the readers' parents. A reader that a case
expects a typed ^C to interrupt also has its SigIgn checked in /proc before the case relies on it.
"""

import importlib.util
import os
from pathlib import Path
import pty
import re
import signal
import termios
import threading
import time

HERE = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("paste_more_sessions_base", HERE / "_sessions.py")
base = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(base)

OPEN, CLOSE = base.OPEN, base.CLOSE
COLS, ROWS = base.COLS, base.ROWS
default_signals = base.default_signals
kill_tree_of = base.kill_tree_of
# SigIgn bit N is signal N+1: SIGINT 2, SIGQUIT 3, SIGTSTP 20.
SIGNAL_MASK = (1 << (signal.SIGINT - 1)) | (1 << (signal.SIGQUIT - 1)) | (1 << (signal.SIGTSTP - 1))

# A reader a typed ^C can interrupt: no canonical mode or echo, but ISIG on. It enables bracketed
# paste, records its pid (cat's, after exec) and every byte it reads to $1.
SIGNAL_READER = r"""#!/bin/sh
stty -icanon -echo
printf '\033[?2004h'
echo $$ > "$1.pid"
printf 'ready-%s' "$(basename "$1")"
exec cat > "$1"
"""


def ignored_signals(pid):
    """The pane-relevant ignored signals of pid, as a SigIgn mask; None if it cannot be read."""
    try:
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith("SigIgn:"):
                return int(line.split()[1], 16) & SIGNAL_MASK
    except (OSError, ValueError):
        pass
    return None


def alive(pid):
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return stat[stat.rindex(")") + 2] not in "ZX"


def stopped(pid):
    """Whether pid is stopped by a signal (state T)."""
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return stat[stat.rindex(")") + 2] == "T"


def install_reader(home):
    path = home / "sigrec.sh"
    path.write_text(SIGNAL_READER)
    path.chmod(0o755)
    return path


def fork_client(argv, env, cwd, job=False):
    """Start a client on a new PTY, with default signals. Returns (pid, fd, client pid).

    pty.fork makes the child a session leader in a process group of its own, which is orphaned (its
    parent, this harness, is in another session), so the kernel discards a SIGTSTP sent to it. With
    job, the PTY child stays as a waiting session leader, as a job-control shell does, and runs the
    client as the foreground job in a process group of its own. That group is not orphaned, so
    suspending the client really stops it, until a SIGCONT."""
    pipe = os.pipe() if job else None
    pid, fd = pty.fork()
    if pid == 0:
        try:
            default_signals()
            os.chdir(cwd)
            termios.tcsetwinsize(0, (ROWS, COLS))
            if not job:
                os.execve(argv[0], argv, env)
            os.close(pipe[0])
            child = os.fork()
            if child == 0:
                os.setpgid(0, 0)
                # Take the terminal; from a background group that would raise SIGTTOU.
                signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTTOU})
                os.tcsetpgrp(0, os.getpgrp())
                signal.pthread_sigmask(signal.SIG_UNBLOCK, {signal.SIGTTOU})
                os.execve(argv[0], argv, env)
            try:
                os.setpgid(child, child)
            except OSError:
                pass
            os.write(pipe[1], str(child).encode())
            os.close(pipe[1])
            while True:
                _, status = os.waitpid(child, os.WUNTRACED)
                if not os.WIFSTOPPED(status):
                    os._exit(os.waitstatus_to_exitcode(status) & 0xFF)
        finally:
            os._exit(127)
    client = pid
    if job:
        os.close(pipe[1])
        with os.fdopen(pipe[0], "rb") as source:
            client = int(source.read() or pid)
    return pid, fd, client


class PtyClient:
    """One more attached client on a PTY of its own, driven like a host terminal."""

    def __init__(self, argv, env, cwd):
        self.out = bytearray()
        self.lock = threading.Lock()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                default_signals()
                os.chdir(cwd)
                termios.tcsetwinsize(0, (ROWS, COLS))
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)
        threading.Thread(target=self._reader, daemon=True).start()

    def _reader(self):
        while True:
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                return
            if not data:
                return
            with self.lock:
                self.out += data

    def output(self):
        with self.lock:
            return bytes(self.out)

    def type(self, data):
        while data:
            data = data[os.write(self.fd, data):]

    def alive(self):
        return alive(self.pid)

    def close(self):
        if self.fd is not None:
            try:
                os.close(self.fd)
            except OSError:
                pass
            self.fd = None
        if self.pid:
            deadline = time.monotonic() + 3
            try:
                while not os.waitpid(self.pid, os.WNOHANG)[0]:
                    if time.monotonic() > deadline:
                        os.kill(self.pid, signal.SIGKILL)
                        os.waitpid(self.pid, 0)
                        break
                    time.sleep(0.02)
            except ChildProcessError:
                pass
            self.pid = None


class Tmux(base.Tmux):
    def __init__(self, suite, work):
        super().__init__(suite, work)
        self.clients = []
        self.client_pid = None

    def start(self, first="main", options=(), job=False):
        """As _sessions.Tmux.start; with job, the client runs as a foreground job (fork_client)."""
        pane = self.query("new-session", "-d", "-s", "ui", "-x", str(COLS), "-y", str(ROWS - 1),
                          "-P", "-F", "#{pane_id}", self.recorder(first))
        for option in (("assume-paste-time", "0"), ("display-time", "10000"), ("status-keys", "emacs"),
                       *options):
            self.query("set", "-g", *option)
        self.wait_ready(pane, first)
        self.pid, self.fd, self.client_pid = fork_client([*self.tmux, "attach", "-t", "ui"], self.env, self.home, job)
        threading.Thread(target=self._reader, daemon=True).start()
        self.wait(lambda: self.cli("list-clients", "-F", "#{client_name}")["stdout"], "the client to attach")
        self.client = self.query("list-clients", "-F", "#{client_name}").splitlines()[0]
        return pane

    def attach(self):
        """Attach another client. Returns (PtyClient, client name)."""
        before = set(self.client_names())
        client = PtyClient([*self.tmux, "attach", "-t", "ui"], self.env, self.home)
        self.clients.append(client)
        name = self.wait(lambda: sorted(set(self.client_names()) - before), "another client to attach")[0]
        return client, name

    def client_names(self):
        return self.cli("list-clients", "-F", "#{client_name}")["stdout"].split()

    def barrier_on(self, client, name):
        """The theme-report barrier (see Tmux.barrier) for another client."""
        theme = self.cli("display", "-p", "-c", name, "#{client_theme}")["stdout"]
        report, expect = (b"\x1b[?997;2n", "light") if theme == "dark" else (b"\x1b[?997;1n", "dark")
        client.type(report)
        self.wait(lambda: self.cli("display", "-p", "-c", name, "#{client_theme}")["stdout"] == expect,
                  "the client to read a theme report")
        time.sleep(0.5)

    def messages(self, name):
        """The server's message log, without its record of the commands clients ran."""
        log = self.cli("show-messages", "-t", name)["stdout"].splitlines()
        return "\n".join(line for line in log if not re.match(r"\d+:\d+: client-\S+ command: ", line))

    def close(self):
        try:
            super().close()
        finally:
            for client in self.clients:
                client.close()


class Zellij(base.Zellij):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.clients = []

    def attach_argv(self):
        return [self.binary, "--config", str(self.config), "--config-dir", str(self.home), "attach", self.name]

    def attach(self):
        """Attach another client to this session."""
        client = PtyClient(self.attach_argv(), self.env, self.home)
        self.clients.append(client)
        return client

    def reattach(self):
        """Replace the session's own client, after it detached, with a newly attached one."""
        try:
            os.close(self.fd)
        except OSError:
            pass
        try:
            os.waitpid(self.pid, 0)
        except ChildProcessError:
            pass
        with self.lock:
            self.out.clear()
        argv = self.attach_argv()
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                default_signals()
                os.chdir(self.home)
                termios.tcsetwinsize(0, (ROWS, COLS))
                os.execve(argv[0], argv, self.env)
            finally:
                os._exit(127)
        threading.Thread(target=self._reader, daemon=True).start()

    def close(self):
        try:
            super().close()
        finally:
            for client in self.clients:
                client.close()


class Screen(base.Screen):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, **kwargs)
        self.clients = []
        self.client_pid = None

    def start(self, first="main", job=False):
        """As _sessions.Screen.start; with job, the display runs as a foreground job (fork_client)."""
        argv = [self.screen, "-S", self.name, "-c", str(self.home / "screenrc"), *self.recorder(first)]
        self.pid, self.fd, self.client_pid = fork_client(argv, self.env, self.home, job)
        threading.Thread(target=self._reader, daemon=True).start()
        self.wait_rec(first)

    def output(self):
        with self.lock:
            return bytes(self.out)

    def reattach(self):
        """Replace the session's own display, after it detached, with a newly attached one."""
        try:
            os.close(self.fd)
        except OSError:
            pass
        try:
            os.waitpid(self.pid, 0)
        except ChildProcessError:
            pass
        with self.lock:
            self.out.clear()
        argv = [self.screen, "-r", self.name]
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                default_signals()
                os.chdir(self.home)
                termios.tcsetwinsize(0, (ROWS, COLS))
                os.execve(argv[0], argv, self.env)
            finally:
                os._exit(127)
        threading.Thread(target=self._reader, daemon=True).start()

    def attach(self):
        """Attach another display to this session (multi-display mode, screen -x)."""
        client = PtyClient([self.screen, "-x", self.name], self.env, self.home)
        self.clients.append(client)
        return client

    def close(self):
        try:
            super().close()
        finally:
            for client in self.clients:
                client.close()

