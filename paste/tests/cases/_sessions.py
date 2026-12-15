"""Sessions for the multiplexer UI and recipient cases in multiplexer.py.

Every session lives in the attempt's work directory with its own HOME, XDG directories and
TMPDIR, plus its own ZELLIJ_SOCKET_DIR or tmux socket. One attached client runs on a PTY that this
process drives as the host terminal. Panes are raw recorders: each logs every byte it reads to
HOME/<name> and never runs its input. Cleanup kills only the session's own server and the
processes whose environment names the session's root.

Zellij follows the routing probes' rz.py: Alt+1..4 open the four text fields, each cleared first,
as the default bindings do. tmux follows target/tmux-stages/probes and tmux's regress/paste-*.sh.
"""

import os
from pathlib import Path
import pty
import re
import shlex
import shutil
import signal
import subprocess
import tempfile
import termios
import threading
import time
import types

OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
COLS, ROWS = 120, 40
SIGNALS = (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP)
FIELDS = {"tab": b"\x1b1", "pane": b"\x1b2", "session": b"\x1b3", "search": b"\x1b4"}

KEYBINDS = """keybinds {
    normal {
        bind "Alt 1" { SwitchToMode "RenameTab"; TabNameInput 0; }
        bind "Alt 2" { SwitchToMode "RenamePane"; PaneNameInput 0; }
        bind "Alt 3" { SwitchToMode "RenameSession"; SessionNameInput 0; }
        bind "Alt 4" { SwitchToMode "EnterSearch"; SearchInput 0; }
    }
}
"""

# Raw tty (no signals, echo or CR mapping), bracketed paste on if asked, then every byte read is
# appended to LOG.
RECORDER = r"""#!/bin/sh
stty raw -echo
if [ "$2" = h ]; then printf '\033[?2004h'; fi
printf 'REC %s\r\n' "$(basename "$1")"
: > "$1"
: > "$1.ready"
exec cat >> "$1"
"""


def default_signals():
    """A harness started in the background inherits SIGINT and SIGQUIT as ignored, and
    multiplexers pass dispositions on to their panes. Run in every child that leads to a pane."""
    for sig in SIGNALS:
        signal.signal(sig, signal.SIG_DFL)


def process_alive(pid):
    """The process exists and has not exited; a zombie has."""
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return False
    return stat[stat.rindex(")") + 2] not in "ZX"


def recorder_pane(name, mode="h", extra=""):
    """KDL for a command pane running the recorder; its log is HOME/<name>."""
    return (f'pane name="{name}" command="{{HOME}}/rec.sh" {extra} {{\n'
            f'    args "{{HOME}}/{name}" "{mode}"\n}}\n')


def plugin_pane(location, config, extra=""):
    settings = "".join(f'        {key} "{value}"\n' for key, value in config.items())
    return f'pane {extra} {{\n    plugin location="{location}" {{\n{settings}    }}\n}}\n'


def layout(*panes):
    """Panes side by side."""
    return 'layout {\n    pane split_direction="vertical" {\n' + "".join(panes) + "    }\n}\n"


class Zellij:
    def __init__(self, suite, binary, work, layout_text, *, frames=False):
        self.suite = suite
        self.binary = binary
        self.root = Path(tempfile.mkdtemp(prefix="z", dir=work))
        self.home = self.root / "h"
        self.home.mkdir()
        for name in ("t", "s", "c", "x", "d"):
            (self.root / name).mkdir()
        # Where Zellij offers desktop integration, a new session opens its setup wizard over the
        # pane. Record the setup as declined, as a returning user would have (as zj.py does).
        (self.root / "d" / "zellij").mkdir()
        (self.root / "d" / "zellij" / "desktop_integration.json").write_text(
            '{"flags": ["SetupNeverShow", "WelcomeCardShown", "DesktopAppIntroduced"]}\n')
        self.name = "u" + self.root.name[1:]
        self.out = bytearray()
        self.last = time.monotonic()
        self.lock = threading.Lock()
        self.pid = self.fd = None
        (self.home / "rec.sh").write_text(RECORDER)
        (self.home / "rec.sh").chmod(0o755)
        (self.home / "sh").write_text(f"#!/bin/sh\nexec {self.home}/rec.sh $HOME/default-$$ h\n")
        (self.home / "sh").chmod(0o755)
        (self.home / "layout.kdl").write_text(layout_text.replace("{HOME}", str(self.home)))
        self.config = self.home / "config.kdl"
        self.config.write_text(f"""default_shell "{self.home / 'sh'}"
default_layout "{self.home / 'layout.kdl'}"
show_startup_tips false
show_release_notes false
session_serialization false
pane_frames {'true' if frames else 'false'}
mouse_mode false
copy_on_select false
load_plugins {{
}}
{KEYBINDS}""")
        self.env = {
            "HOME": str(self.home), "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "LANG": "C.UTF-8", "TERM": "xterm-256color", "SHELL": str(self.home / "sh"),
            "TMPDIR": str(self.root / "t"), "ZELLIJ_SOCKET_DIR": str(self.root / "s"),
            "XDG_CONFIG_HOME": str(self.root / "c"), "XDG_CACHE_HOME": str(self.root / "x"),
            "XDG_DATA_HOME": str(self.root / "d"), "XDG_RUNTIME_DIR": str(self.root / "t"),
        }

    # -- the host side ----------------------------------------------------------------------
    def start(self):
        argv = [self.binary, "--config", str(self.config), "--config-dir", str(self.home), "-s", self.name]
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
                self.last = time.monotonic()

    def type(self, data):
        while data:
            data = data[os.write(self.fd, data):]

    def paste(self, body):
        self.type(OPEN + body + CLOSE)

    def cli(self, *argv, timeout=20):
        """Run a zellij CLI command for this session: {"rc", "stdout", "stderr"}; rc "timeout"."""
        env = {**self.env, "ZELLIJ_SESSION_NAME": self.name}
        try:
            done = subprocess.run([self.binary, *argv], env=env, capture_output=True, timeout=timeout,
                                  cwd=self.home, preexec_fn=default_signals)
        except subprocess.TimeoutExpired:
            return {"rc": "timeout", "stdout": "", "stderr": ""}
        return {"rc": done.returncode, "stdout": done.stdout.decode(errors="replace").strip(),
                "stderr": done.stderr.decode(errors="replace").strip()[-300:]}

    def query(self, *argv):
        result = self.cli(*argv)
        self.suite.require(result["rc"] == 0, f"zellij {' '.join(argv[:2])} failed: {result}")
        return result["stdout"]

    def screen(self):
        """The host screen as rows of text, rendered by the suite's xterm.js replay."""
        with self.lock:
            raw = bytes(self.out)
        return self.suite.terminal_screen(types.SimpleNamespace(route="zellij", output=raw))["rows"]

    def shows(self, text):
        return any(text in row for row in self.screen())

    def wait(self, predicate, what, timeout=20, step=0.05):
        deadline = time.monotonic() + timeout
        while not (value := predicate()):
            self.suite.require(time.monotonic() < deadline, f"timed out waiting for {what}")
            time.sleep(step)
        return value

    def settle(self, quiet=0.3, limit=5):
        deadline = time.monotonic() + limit
        while time.monotonic() - self.last < quiet and time.monotonic() < deadline:
            time.sleep(0.05)

    def panes(self):
        """`zellij action list-panes -s` as {pane id: {column: value}}. Columns are separated by
        two or more spaces, so a title may hold single spaces."""
        rows = [re.split(r" {2,}", line.strip())
                for line in self.cli("action", "list-panes", "-s")["stdout"].splitlines() if line.strip()]
        if not rows:
            return {}
        return {row[0]: dict(zip(rows[0], row)) for row in rows[1:] if len(row) == len(rows[0])}

    def pane_id(self, title):
        ids = [pane for pane, row in self.panes().items() if row["TITLE"] == title]
        self.suite.require(len(ids) == 1, f"no single pane titled {title}: {self.panes()}")
        return ids[0]

    def title(self, pane):
        return self.panes().get(pane, {}).get("TITLE")

    def held(self, pane):
        return self.panes().get(pane, {}).get("EXITED") == "true"

    def tab_name(self):
        return self.query("action", "query-tab-names")

    def sessions(self):
        result = self.cli("list-sessions", "-s")
        return sorted(line.strip() for line in result["stdout"].splitlines() if line.strip())

    def wait_renamed(self, timeout=3.0):
        """After a rename was submitted, address the session by its new name. Returns the name the
        session has after the wait, or None if it lists no single session."""
        deadline = time.monotonic() + timeout
        while True:
            names = self.sessions()
            if len(names) == 1 and names[0] != self.name:
                self.name = names[0]
                return self.name
            if time.monotonic() > deadline:
                return names[0] if len(names) == 1 else None
            time.sleep(0.2)

    # -- the pane side ----------------------------------------------------------------------
    def rec(self, name):
        path = self.home / name
        return path.read_bytes() if path.exists() else b""

    def wait_rec(self, *names, timeout=30):
        for name in names:
            self.wait((self.home / f"{name}.ready").exists, f"recorder {name}", timeout)

    def events(self, name="probe.events"):
        path = self.home / name
        return path.read_text().splitlines() if path.exists() else []

    def make_last_active(self, key=b"k", pane="main"):
        """The CLI acts for the client that last typed a key; type one and see it arrive."""
        before = len(self.rec(pane))
        self.type(key)
        self.wait(lambda: key in self.rec(pane)[before:], f"typed key reaches {pane}")

    def alive(self):
        """The attached client has not exited (or was never started)."""
        return self.pid is None or process_alive(self.pid)

    def close(self):
        try:
            if self.pid:
                self.cli("kill-session", self.name, timeout=10)
        finally:
            if self.fd is not None:
                try:
                    os.close(self.fd)
                except OSError:
                    pass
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
            kill_tree_of(self.root)
            shutil.rmtree(self.root, ignore_errors=True)


def kill_tree_of(root):
    """Kill every process whose environment names root; nothing else is touched."""
    marker = str(root).encode()
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            environ = (entry / "environ").read_bytes()
        except OSError:
            continue
        if marker in environ:
            try:
                os.kill(int(entry.name), signal.SIGKILL)
            except OSError:
                pass


class Tmux:
    def __init__(self, suite, work):
        self.suite = suite
        self.root = Path(tempfile.mkdtemp(prefix="t", dir=work))
        self.home = self.root / "h"
        self.home.mkdir()
        self.socket = self.root / "sock"
        self.env = {
            "HOME": str(self.home), "PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8",
            "TERM": "xterm-256color", "TMPDIR": str(self.root), "SHELL": "/bin/sh",
            "XDG_CONFIG_HOME": str(self.home / ".config"), "XDG_RUNTIME_DIR": str(self.root),
        }
        self.tmux = [shutil.which("tmux"), "-S", str(self.socket), "-f", "/dev/null"]
        self.out = bytearray()
        self.lock = threading.Lock()
        self.pid = self.fd = None
        self.client = None
        self.waiting = []

    def cli(self, *argv, data=None, timeout=10):
        try:
            done = subprocess.run([*self.tmux, *argv], env=self.env, input=data, capture_output=True,
                                  timeout=timeout, cwd=self.home, preexec_fn=default_signals)
        except subprocess.TimeoutExpired:
            return {"rc": "timeout", "stdout": "", "stderr": ""}
        return {"rc": done.returncode, "stdout": done.stdout.decode(errors="replace").strip(),
                "stderr": done.stderr.decode(errors="replace").strip()[-300:]}

    def query(self, *argv, data=None):
        result = self.cli(*argv, data=data)
        self.suite.require(result["rc"] == 0, f"tmux {argv[0]} failed: {result}")
        return result["stdout"]

    def background(self, *argv):
        """Run a tmux command that blocks until the client answers it, such as display-menu."""
        process = subprocess.Popen([*self.tmux, *argv], env=self.env, cwd=self.home, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, preexec_fn=default_signals)
        self.waiting.append(process)
        return process

    def recorder(self, name):
        """A pane command: raw tty, bracketed paste on, title ready-NAME, then record input."""
        path = shlex.quote(str(self.home / name))
        return f"stty raw -echo; printf '\\033[?2004h\\033]2;ready-{name}\\007'; exec cat > {path}"

    def start(self, first="main", options=()):
        """Start the server with one recorder pane and attach the client. Returns the pane id."""
        pane = self.query("new-session", "-d", "-s", "ui", "-x", str(COLS), "-y", str(ROWS - 1),
                          "-P", "-F", "#{pane_id}", self.recorder(first))
        for option in (("assume-paste-time", "0"), ("display-time", "10000"), ("status-keys", "emacs"),
                       *options):
            self.query("set", "-g", *option)
        self.wait_ready(pane, first)
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                default_signals()
                termios.tcsetwinsize(0, (ROWS, COLS))
                os.execve(self.tmux[0], [*self.tmux, "attach", "-t", "ui"], self.env)
            finally:
                os._exit(127)
        threading.Thread(target=self._reader, daemon=True).start()
        self.wait(lambda: self.cli("list-clients", "-F", "#{client_name}")["stdout"], "the client to attach")
        self.client = self.query("list-clients", "-F", "#{client_name}").splitlines()[0]
        return pane

    def split(self, name, target):
        pane = self.query("split-window", "-d", "-t", target, "-P", "-F", "#{pane_id}", self.recorder(name))
        self.wait_ready(pane, name)
        return pane

    def wait_ready(self, pane, name):
        self.wait(lambda: self.cli("display", "-p", "-t", pane, "#{pane_title}")["stdout"] == f"ready-{name}",
                  f"recorder {name}")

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

    def type(self, data):
        while data:
            data = data[os.write(self.fd, data):]

    def paste(self, body):
        self.type(OPEN + body + CLOSE)

    def wait(self, predicate, what, timeout=10, step=0.05):
        deadline = time.monotonic() + timeout
        while not (value := predicate()):
            self.suite.require(time.monotonic() < deadline, f"timed out waiting for {what}")
            time.sleep(step)
        return value

    def option(self, name):
        return self.cli("show", "-gqv", name)["stdout"]

    def barrier(self):
        """The client handles a theme report as soon as it reads it, so a changed theme shows the
        client has read everything sent before it (probe-common.inc). The pause lets the command
        queue run the keys read before it."""
        theme = self.cli("display", "-p", "-c", self.client, "#{client_theme}")["stdout"]
        report, expect = (b"\x1b[?997;2n", "light") if theme == "dark" else (b"\x1b[?997;1n", "dark")
        self.type(report)
        self.wait(lambda: self.cli("display", "-p", "-c", self.client, "#{client_theme}")["stdout"] == expect,
                  "the client to read a theme report")
        time.sleep(0.5)

    def rec(self, name):
        path = self.home / name
        return path.read_bytes() if path.exists() else b""

    def pane_dead(self, pane):
        return self.cli("display", "-p", "-t", pane, "#{pane_dead}")["stdout"] == "1"

    def pane_exists(self, pane):
        return pane in self.cli("list-panes", "-a", "-F", "#{pane_id}")["stdout"].split()

    def alive(self):
        """The attached client has not exited (or was never started)."""
        return self.pid is None or process_alive(self.pid)

    def close(self):
        try:
            if self.socket.exists():
                self.cli("kill-server")
        finally:
            for process in self.waiting:
                if process.poll() is None:
                    process.kill()
                process.wait()
            if self.fd is not None:
                try:
                    os.close(self.fd)
                except OSError:
                    pass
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
            kill_tree_of(self.root)
            shutil.rmtree(self.root, ignore_errors=True)


class Screen:
    """GNU Screen with one attached display. Screen has no paste framing of its own: it passes
    the window's bracketed-paste mode to the host terminal, so a host paste is marked only while
    that mode is on, as a terminal would send it."""

    def __init__(self, suite, work, screenrc=()):
        self.suite = suite
        self.root = Path(tempfile.mkdtemp(prefix="s", dir=work))
        self.home = self.root / "h"
        self.home.mkdir()
        (self.root / "sd").mkdir(mode=0o700)
        self.name = "u" + self.root.name[1:]
        (self.home / "rec.sh").write_text(RECORDER)
        (self.home / "rec.sh").chmod(0o755)
        (self.home / "screenrc").write_text("\n".join(("startup_message off", *screenrc)) + "\n")
        self.env = {
            "HOME": str(self.home), "PATH": os.environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8",
            "TERM": "xterm-256color", "TMPDIR": str(self.root), "SHELL": "/bin/sh",
            "SCREENDIR": str(self.root / "sd"), "SYSSCREENRC": "/dev/null",
            "XDG_CONFIG_HOME": str(self.home / ".config"), "XDG_RUNTIME_DIR": str(self.root),
        }
        self.screen = shutil.which("screen")
        self.out = bytearray()
        self.lock = threading.Lock()
        self.pid = self.fd = None
        self.framing = []

    def start(self, first="main"):
        argv = [self.screen, "-S", self.name, "-c", str(self.home / "screenrc"), *self.recorder(first)]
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
        self.wait_rec(first)

    def recorder(self, name):
        return [str(self.home / "rec.sh"), str(self.home / name), "h"]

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

    def cli(self, *argv, flag="-X", timeout=20):
        try:
            done = subprocess.run([self.screen, "-S", self.name, flag, *argv], env=self.env, capture_output=True,
                                  timeout=timeout, cwd=self.home, preexec_fn=default_signals)
        except subprocess.TimeoutExpired:
            return {"rc": "timeout", "stdout": "", "stderr": ""}
        return {"rc": done.returncode, "stdout": done.stdout.decode(errors="replace").strip(),
                "stderr": done.stderr.decode(errors="replace").strip()[-300:]}

    def query(self, *argv):
        result = self.cli(*argv, flag="-Q")
        self.suite.require(result["rc"] == 0, f"screen -Q {argv[0]} failed: {result}")
        return result["stdout"]

    def command(self, *argv):
        result = self.cli(*argv)
        self.suite.require(result["rc"] == 0, f"screen -X {argv[0]} failed: {result}")

    def type(self, data):
        while data:
            data = data[os.write(self.fd, data):]

    def marked(self):
        with self.lock:
            out = bytes(self.out)
        return out.rfind(b"\x1b[?2004h") > out.rfind(b"\x1b[?2004l")

    def paste(self, body):
        marked = self.marked()
        self.framing.append("marked" if marked else "unmarked")
        self.type(OPEN + body + CLOSE if marked else body)

    def wait(self, predicate, what, timeout=10, step=0.25):
        # Rapid -Q queries can keep Screen from noticing that a window's program exited.
        deadline = time.monotonic() + timeout
        while not (value := predicate()):
            self.suite.require(time.monotonic() < deadline, f"timed out waiting for {what}")
            time.sleep(step)
        return value

    def rec(self, name):
        path = self.home / name
        return path.read_bytes() if path.exists() else b""

    def wait_rec(self, *names, timeout=20):
        for name in names:
            self.wait((self.home / f"{name}.ready").exists, f"recorder {name}", timeout)

    def alive(self):
        """The attached client has not exited (or was never started)."""
        return self.pid is None or process_alive(self.pid)

    def close(self):
        try:
            if self.pid:
                self.cli("quit")
        finally:
            if self.fd is not None:
                try:
                    os.close(self.fd)
                except OSError:
                    pass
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
            kill_tree_of(self.root)
            shutil.rmtree(self.root, ignore_errors=True)
