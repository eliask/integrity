"""`zellij web` worlds for the web cases, after target/zellij-6155/web/webenv.py.

WebEnv is one isolated zellij world (zj.Session: HOME, XDG dirs, TMPDIR and ZELLIJ_SOCKET_DIR
under the attempt's directory) whose one pane runs recorder.py with bracketed paste on. It makes a
login token, starts `zellij web` on a free loopback port and creates the session in the
background. Clients then attach as a web client:
  Socket        a minimal RFC 6455 client sending exact text or binary frames;
  RemoteClient  `zellij attach http://127.0.0.1:PORT/NAME --token T` on a PTY: the native client
                forwards each read of its stdin as one binary frame;
  Browser       the page the build serves, in headless Chromium (_web_browser.mjs).
Auth (the same on every build): POST /command/login sets the session_token cookie, POST
/session?session=NAME returns web_client_id, then GET /ws/terminal/NAME and /ws/control.
"""

import base64
import http.client
import json
import os
from pathlib import Path
import pty
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import termios
import threading
import time

HERE = Path(__file__).resolve().parent
# Set by delivery.py: the suite's zj, describe and patience, and isolated().
zj = describe = patience = isolated = None
MODE_ON = b"\x1b[?2004h"


class Invalid(Exception):
    pass


def default_signals():
    """A harness started in the background ignores SIGINT and SIGQUIT; panes would inherit that."""
    for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
        signal.signal(sig, signal.SIG_DFL)


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
    return free_port() if port == 8082 else port  # 8082 is zellij web's default port


class WebEnv:
    def __init__(self, binary, work):
        self.s = zj.Session(binary, ("recorder", "h"))
        self.binary = zj.BINS[binary]
        self.root, self.home, self.name = self.s.root, self.s.home, self.s.name
        self.port = free_port()
        self.base = f"http://127.0.0.1:{self.port}"
        self.cfg = self.home / "config.kdl"
        with self.cfg.open("a") as config:
            config.write(f'web_sharing "on"\nweb_server_ip "127.0.0.1"\nweb_server_port {self.port}\n')
        self.web = None
        self.token = None

    def run(self, *argv, timeout=30):
        done = subprocess.run([self.binary, "--config", str(self.cfg), "--config-dir", str(self.home), *argv],
                              env=self.s.env, cwd=self.home, capture_output=True, timeout=timeout,
                              preexec_fn=default_signals)
        if done.returncode != 0:
            raise Invalid(f"zellij {' '.join(argv[:2])} failed {done.returncode}: {done.stderr[-300:]!r}")
        return done.stdout.decode(errors="replace")

    def new_token(self, *flags):
        match = re.search(r"^(\S+): ([0-9a-fA-F-]{20,})", self.run("web", *flags), re.M)
        if not match:
            raise Invalid("zellij web printed no token")
        return match.group(2)

    def start(self):
        self.token = self.new_token("--create-token")
        self.log = (self.root / "web.log").open("wb")
        self.web = subprocess.Popen(
            [self.binary, "--config", str(self.cfg), "--config-dir", str(self.home), "web", "--start",
             "--ip", "127.0.0.1", "--port", str(self.port)],
            env=self.s.env, cwd=self.home, stdout=self.log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
            start_new_session=True, preexec_fn=default_signals)
        deadline = time.monotonic() + 20
        while True:
            try:
                if self.http("GET", "/info/version")[0] == 200:
                    break
            except OSError:
                pass
            if self.web.poll() is not None or time.monotonic() > deadline:
                raise Invalid(f"web server did not come up: {self.log_tail()!r}")
            time.sleep(0.05)
        self.run("attach", "--create-background", self.name)
        log = self.home / "rec.log"
        deadline = time.monotonic() + 30
        while not (log.exists() and log.read_text().startswith("M ")):
            if time.monotonic() > deadline:
                raise Invalid("the recorder pane did not start")
            time.sleep(0.02)

    def http(self, method, path, body=None, cookie=None):
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        headers = {"Content-Type": "application/json"} if body is not None else {}
        if cookie:
            headers["Cookie"] = cookie
        conn.request(method, path, body=json.dumps(body).encode() if body is not None else None, headers=headers)
        response = conn.getresponse()
        data = response.read()
        cookies = response.headers.get_all("Set-Cookie") or []
        conn.close()
        return response.status, data, cookies

    def login(self, token=None):
        status, data, cookies = self.http("POST", "/command/login", {"auth_token": token or self.token, "remember_me": False})
        if status != 200:
            raise Invalid(f"login failed with {status}: {data[:200]!r}")
        for cookie in cookies:
            if cookie.startswith("session_token="):
                return cookie.split(";", 1)[0]
        raise Invalid("login set no session cookie")

    def read_only_token(self):
        return self.new_token("--create-read-only-token")

    def alive(self):
        return self.web is not None and self.web.poll() is None

    def log_tail(self):
        path = self.root / "web.log"
        return path.read_bytes()[-300:].decode(errors="replace") if path.exists() else ""

    # -- the pane ----------------------------------------------------------------------------------
    def reads(self):
        """Everything the recorder has read, in order."""
        out = bytearray()
        log = self.home / "rec.log"
        for line in log.read_text().splitlines() if log.exists() else ():
            parts = line.split()
            if parts and parts[0] == "R":
                out += bytes.fromhex(parts[2])
        return bytes(out)

    def settle(self, quiet=0.7, limit=5.0):
        quiet, limit = patience(quiet), patience(limit)
        log = self.home / "rec.log"
        start = last_change = time.monotonic()
        last = -1
        while time.monotonic() - start < limit:
            size = log.stat().st_size
            if size != last:
                last, last_change = size, time.monotonic()
            elif time.monotonic() - last_change > quiet:
                return
            time.sleep(0.05)

    def step(self, label, expected, start=0, sent=None):
        """What the recorder read since `start`, once it has settled, with what a correct path delivers."""
        self.settle()
        got = self.reads()[start:]
        step = {"label": label, "got": describe(got), **expected}
        if sent is not None:
            step["sent"] = sent
        if not self.alive():
            step["web_log_tail"] = self.log_tail()
        return step

    def close(self):
        try:
            if self.web is not None:
                try:
                    self.run("kill-session", self.name, timeout=10)
                except (Invalid, subprocess.TimeoutExpired):
                    pass
                if self.web.poll() is None:
                    os.killpg(self.web.pid, signal.SIGTERM)
                    try:
                        self.web.wait(5)
                    except subprocess.TimeoutExpired:
                        os.killpg(self.web.pid, signal.SIGKILL)
                self.log.close()
        finally:
            self.s.close()  # kills what is left of this world (matched by its environment) and removes it


class RawWS:
    """A minimal RFC 6455 client: exact frames out; frames in are collected by a thread."""

    def __init__(self, env, path, cookie):
        self.sock = socket.create_connection(("127.0.0.1", env.port), timeout=10)
        key = base64.b64encode(os.urandom(16)).decode()
        self.sock.sendall((f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{env.port}\r\nUpgrade: websocket\r\n"
                           f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
                           f"Cookie: {cookie}\r\n\r\n").encode())
        response = b""
        while b"\r\n\r\n" not in response:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise Invalid(f"WebSocket handshake closed: {response[:200]!r}")
            response += chunk
        head, self.pending = response.split(b"\r\n\r\n", 1)
        if b" 101 " not in head.split(b"\r\n")[0]:
            raise Invalid(f"WebSocket handshake failed: {head[:200]!r}")
        self.sock.settimeout(None)
        self.data = bytearray()
        self.lock = threading.Lock()
        self.closed = False
        threading.Thread(target=self._reader, daemon=True).start()

    def _exact(self, n):
        while len(self.pending) < n:
            chunk = self.sock.recv(65536)
            if not chunk:
                raise EOFError
            self.pending += chunk
        out, self.pending = self.pending[:n], self.pending[n:]
        return out

    def _reader(self):
        try:
            while True:
                b0, b1 = self._exact(2)
                op, n = b0 & 0x0F, b1 & 0x7F
                if n == 126:
                    n = struct.unpack(">H", self._exact(2))[0]
                elif n == 127:
                    n = struct.unpack(">Q", self._exact(8))[0]
                payload = self._exact(n)
                if op == 0x9:
                    self._send(0xA, payload)
                elif op == 0x8:
                    break
                else:
                    with self.lock:
                        self.data += payload
        except (EOFError, OSError):
            pass
        self.closed = True

    def _send(self, op, payload):
        mask = os.urandom(4)
        n = len(payload)
        if n < 126:
            head = struct.pack(">BB", 0x80 | op, 0x80 | n)
        elif n < 65536:
            head = struct.pack(">BBH", 0x80 | op, 0x80 | 126, n)
        else:
            head = struct.pack(">BBQ", 0x80 | op, 0x80 | 127, n)
        self.sock.sendall(head + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload)))

    def received(self):
        with self.lock:
            return bytes(self.data)

    def close(self):
        try:
            self._send(0x8, struct.pack(">H", 1000))
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass


class Socket:
    """A web client from exact WebSocket frames: each write is one frame."""

    def __init__(self, env, token=None):
        cookie = env.login(token)
        status, data, _ = env.http("POST", f"/session?session={env.name}", None, cookie)
        if status != 200:
            raise Invalid(f"/session failed with {status}: {data[:200]!r}")
        client = json.loads(data)["web_client_id"]
        self.term = RawWS(env, f"/ws/terminal/{env.name}?web_client_id={client}&rows=40&cols=120", cookie)
        try:
            self.control = RawWS(env, f"/ws/control?web_client_id={client}", cookie)
        except Exception:
            self.term.close()
            raise
        try:
            if token is not None:  # a read-only watcher gets no render to wait for
                time.sleep(2.0)
            else:
                deadline = time.monotonic() + 15
                while MODE_ON not in self.term.received():
                    if time.monotonic() > deadline or self.term.closed:
                        raise Invalid("no first render on the WebSocket")
                    time.sleep(0.02)
            env.settle(0.3, 1.5)
        except Exception:  # nobody holds this client yet, so close it here
            self.close()
            raise

    def send(self, writes, binary=False):
        for item in writes:
            if isinstance(item, float):
                time.sleep(item)
            else:
                self.term._send(0x2 if binary else 0x1, item)

    def close(self):
        self.term.close()
        self.control.close()


class RemoteClient:
    """The native client attached over the web on a PTY; each write is one stdin read for it."""

    def __init__(self, env):
        self.out = bytearray()
        self.lock = threading.Lock()
        argv = [env.binary, "attach", f"{env.base}/{env.name}", "--token", env.token]
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            try:
                default_signals()
                os.chdir(env.home)
                termios.tcsetwinsize(0, (40, 120))
                os.execve(argv[0], argv, env.s.env)
            finally:
                os._exit(127)
        threading.Thread(target=self._reader, daemon=True).start()
        try:
            # The pane's text may come split by escape sequences, so look for it with them removed.
            deadline = time.monotonic() + 30
            while b"RECORDER READY" not in zj.CSI.sub(b"", self.text()):
                if time.monotonic() > deadline:
                    raise Invalid(f"the remote client never showed the pane: {self.text()[-200:]!r}")
                time.sleep(0.05)
            env.settle(0.3, 1.5)
        except Exception:  # nobody holds this client yet, so close it here
            self.close()
            raise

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

    def text(self):
        with self.lock:
            return bytes(self.out)

    def send(self, writes, binary=False):
        for item in writes:
            if isinstance(item, float):
                time.sleep(item)
            else:
                while item:
                    item = item[os.write(self.fd, item):]

    def alive(self):
        try:
            return os.waitpid(self.pid, os.WNOHANG)[0] == 0
        except ChildProcessError:
            return False

    def close(self):
        try:
            os.kill(self.pid, signal.SIGTERM)
            os.waitpid(self.pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass
        try:
            os.close(self.fd)
        except OSError:
            pass


class Browser:
    """The served page in headless Chromium; needs Node, PLAYWRIGHT_CORE and CHROME_PATH."""

    def __init__(self, env, work, early=None):
        node = os.environ.get("NODE") or shutil.which("node")
        core, chrome = os.environ.get("PLAYWRIGHT_CORE"), os.environ.get("CHROME_PATH")
        missing = [name for name, value in (("node (NODE or PATH)", node), ("PLAYWRIGHT_CORE", core),
                                            ("CHROME_PATH", chrome)) if not value or not Path(value).exists()]
        if missing:
            raise Invalid("browser entry needs " + ", ".join(missing) +
                          ": PLAYWRIGHT_CORE is the playwright-core package directory, CHROME_PATH a Chromium binary")
        scratch = work / "browser"
        scratch.mkdir(exist_ok=True)
        plan = {"base": env.base, "token": env.token, "session": env.name, "ready_text": "RECORDER READY",
                "early": early}
        self.errors = (scratch / "stderr").open("wb")
        self.proc = subprocess.Popen([node, str(HERE / "_web_browser.mjs"), json.dumps(plan)], stdin=subprocess.PIPE,
                                     stdout=subprocess.PIPE, stderr=self.errors, cwd=scratch,
                                     env={**isolated(scratch), "PLAYWRIGHT_CORE": core, "CHROME_PATH": chrome},
                                     start_new_session=True)
        try:
            self.ready = self._line(60)
        except Exception:  # nobody holds this browser yet, so close it here
            self.close()
            raise

    def _line(self, timeout):
        if not select.select([self.proc.stdout], [], [], timeout)[0]:
            raise Invalid("the browser did not answer in time")
        line = self.proc.stdout.readline()
        try:
            return json.loads(line)
        except json.JSONDecodeError:
            self.errors.flush()
            tail = (Path(self.errors.name).read_bytes()[-300:]).decode(errors="replace")
            raise Invalid(f"the browser gave no result: {line[:200]!r} {tail}") from None

    def paste(self, text):
        self.proc.stdin.write((json.dumps({"paste": text}) + "\n").encode())
        self.proc.stdin.flush()
        return self._line(30)

    def close(self):
        try:
            self.proc.stdin.write(b'{"end": true}\n')
            self.proc.stdin.close()
            self.proc.wait(15)
        except (OSError, subprocess.TimeoutExpired):
            pass
        if self.proc.poll() is None:
            os.killpg(self.proc.pid, signal.SIGKILL)
            self.proc.wait()
        self.errors.close()
