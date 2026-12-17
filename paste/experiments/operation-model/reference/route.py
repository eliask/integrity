"""Routes for the reference operation: the same messages as link.py, carried over a real terminal chain.

A chain is the argv of what the session's terminal side runs in a pty (ssh, tmux, screen, zellij, or the
application directly); the application is the last hop. Two carriers:

  inband   each message is one escape-sequence frame (APC, OSC or DCS) on the byte stream, both directions
  side     each message is one length-prefixed record on a unix stream socket the application connects to,
           reached by environment, argument or ssh -R forwarding; the terminal stream is not used

The session end plays the terminal emulator: it owns the master of the pty the first hop runs in."""
import base64, fcntl, json, os, pty, select, signal, socket, struct, subprocess, sys, tempfile, termios, time

from link import enc, dec

HERE = os.path.dirname(os.path.abspath(__file__))
TTYAPP = os.path.join(HERE, "ttyapp.py")
PY = sys.executable
FRAMES = {"apc": (b"\x1b_om;", b"\x1b\\"), "osc": (b"\x1b]7771;om;", b"\x1b\\"), "dcs": (b"\x1bPom;", b"\x1b\\")}
START, END = b"\x1b[200~", b"\x1b[201~"
KEY = os.path.expanduser("~/.ssh/e5key")
SSH = ["ssh", "-F", "/dev/null", "-i", KEY, "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no",
       "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", "-o", "ExitOnForwardFailure=yes"]


def frame(kind, m):
    head, tail = FRAMES[kind]
    return head + base64.b64encode(enc(m)) + tail


class Deframer:
    """Splits a byte stream into messages and the bytes between frames."""
    def __init__(self, kind):
        self.head, self.tail = FRAMES[kind]
        self.buf = b""

    def feed(self, data):
        self.buf += data
        msgs, stray = [], b""
        while True:
            i = self.buf.find(self.head)
            if i < 0:
                keep = max((k for k in range(1, len(self.head)) if self.buf.endswith(self.head[:k])), default=0)
                stray += self.buf[:len(self.buf) - keep]
                self.buf = self.buf[len(self.buf) - keep:]
                return msgs, stray
            j = self.buf.find(self.tail, i + len(self.head))
            if j < 0:
                stray += self.buf[:i]
                self.buf = self.buf[i:]
                return msgs, stray
            stray += self.buf[:i]
            try:
                msgs.append(dec(base64.b64decode(self.buf[i + len(self.head):j])))
            except Exception:
                stray += self.buf[i:j + len(self.tail)]
            self.buf = self.buf[j + len(self.tail):]


def sh(argv):
    return " ".join(__import__("shlex").quote(a) for a in argv)


class Chain:
    """What to run in the session's pty for a route name, and how to clean up after it."""
    def __init__(self, name, work):
        self.name, self.work = name, work
        self.id = os.path.basename(work)
        self.tsock = f"om-{self.id}"            # tmux/screen socket name
        self.rsock = f"/tmp/om-fwd-{self.id}.sock"
        self.ready = os.path.join(work, "ready")
        self.log = os.path.join(work, "raw.log")
        self.sidepath = os.path.join(work, "side.sock")
        self.extra = []              # more ttyapp arguments
        self.override = None         # run this instead of ttyapp (an unchanged application)
        self.tmuxconf = "/dev/null"
        self.env = {}

    def app_argv(self, carrier, side=False, raw_log=False):
        if self.override:
            return self.override
        a = [PY, TTYAPP, "--ready", self.ready, "--spec", self.spec, "--emit-log", os.path.join(self.work, "emit.log"), *self.extra]
        if carrier:
            a += ["--carrier", carrier]
        if side:
            a += ["--sock", self.rsock if "ssh" in self.name else self.sidepath]
        if raw_log:
            a += ["--raw-log", self.log]
        return a

    def argv(self, spec, carrier="apc", side=False, raw_log=False):
        self.spec = json.dumps(spec)
        app = self.app_argv(carrier, side, raw_log)
        n = self.name.replace("-pt", "")
        ssh = SSH + (["-R", f"{self.rsock}:{self.sidepath}"] if side and "ssh" in n else [])
        inner_tmux = ["tmux", "-L", self.tsock, "-f", self.tmuxconf, "new-session", "--", *app]
        if n == "pty":
            return app
        if n == "tmux":
            return inner_tmux
        if n == "screen":
            return ["screen", "-L", "-c", "/dev/null", "-S", self.tsock, *app]
        if n == "zellij":
            cfg = self.zellij_config(app)
            return ["zellij", "--config", cfg, "--config-dir", self.work, "-s", self.tsock]
        if n == "ssh":
            return [*ssh, "-tt", "localhost", "--", sh(app)]
        if n == "ssh-e":                      # the usual hardening: no escape character
            return [*ssh, "-tt", "-e", "none", "localhost", "--", sh(app)]
        if n == "ssh+tmux":                   # ssh outside, tmux on the far side
            return [*ssh, "-tt", "localhost", "--", sh(inner_tmux)]
        if n == "tmux+ssh":                   # tmux outside, ssh inside
            return ["tmux", "-L", self.tsock, "-f", self.tmuxconf, "new-session", "--", *ssh, "-tt", "localhost", "--", sh(app)]
        raise ValueError(n)

    def zellij_config(self, app):
        lay, cfg = os.path.join(self.work, "layout.kdl"), os.path.join(self.work, "config.kdl")
        args = " ".join('"%s"' % x.replace("\\", "\\\\").replace('"', '\\"') for x in app[1:])
        open(lay, "w").write('layout {\n pane borderless=true close_on_exit=true command="%s" {\n args %s\n }\n}\n' % (app[0], args))
        open(cfg, "w").write('default_layout "%s"\nshow_startup_tips false\nshow_release_notes false\n'
                             'session_serialization false\npane_frames false\nmouse_mode false\nload_plugins {\n}\n' % lay)
        self.env = {"ZELLIJ_SOCKET_DIR": os.path.join(self.work, "zs"), "XDG_CACHE_HOME": os.path.join(self.work, "xc"),
                    "XDG_DATA_HOME": os.path.join(self.work, "xd")}
        for d in self.env.values():
            os.makedirs(d, exist_ok=True)
        return cfg

    def cleanup(self):
        n = self.name
        if "tmux" in n:
            subprocess.run(["tmux", "-L", self.tsock, "kill-server"], capture_output=True)
        if n == "screen":
            subprocess.run(["screen", "-S", self.tsock, "-X", "quit"], capture_output=True)
        if n == "zellij":
            e = {**os.environ, **self.env}
            subprocess.run(["zellij", "kill-session", self.tsock], capture_output=True, env=e)
            subprocess.run(["zellij", "delete-session", "-f", self.tsock], capture_output=True, env=e)
        for p in (self.rsock,):
            try:
                os.remove(p)
            except OSError:
                pass


def winsize(fd, rows=40, cols=120):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))


def spawn_pty(argv, env=None):
    """Run argv with a new controlling pty; returns (pid, master)."""
    pid, fd = pty.fork()
    if pid == 0:
        e = dict(os.environ, TERM="xterm-256color", LANG="C.UTF-8", **(env or {}))
        os.environ.clear()
        os.environ.update(e)
        try:
            os.execvp(argv[0], argv)
        finally:
            os._exit(127)
    winsize(fd)
    os.set_blocking(fd, False)
    return pid, fd


class PtyLink:
    """Session-side link over a chain. carrier is a frame kind (inband) or None with side=True (sideband)."""
    def __init__(self, name, spec, carrier="apc", side=False, raw_log=False, work=None, wait_ready=8.0, env=None,
                 extra=(), override=None):
        self.work = work or tempfile.mkdtemp(prefix="e5b-")
        self.chain = Chain(name, self.work)
        self.chain.extra, self.chain.override = list(extra), override
        if "tmux-pt" in name:
            self.chain.tmuxconf = os.path.join(self.work, "tmux.conf")
            open(self.chain.tmuxconf, "w").write("set -g allow-passthrough on\n")
            self.chain.extra.append("--wrap=tmux")
        self.carrier, self.side, self.closed = carrier, side, False
        self.de = Deframer(carrier) if carrier else None
        self.stray, self.master_log, self.queue, self.conn, self.sbuf, self.pid_app = bytearray(), bytearray(), [], None, b"", None
        self.listen = None
        self.answer_da = name == "zellij"
        if side:
            self.listen = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.listen.bind(self.chain.sidepath)
            self.listen.listen(4)
            self.listen.setblocking(False)
        argv = self.chain.argv(spec, carrier, side, raw_log)
        self.pid, self.fd = spawn_pty(argv, {**self.chain.env, **(env or {})})
        self.t0 = time.monotonic()
        end = self.t0 + wait_ready
        while not os.path.exists(self.chain.ready) and time.monotonic() < end and not self.closed:
            self.pump_fd(0.02)
        self.up = os.path.exists(self.chain.ready)

    # ---- bytes
    def pump_fd(self, timeout=0.0):
        fds = [self.fd] + ([self.listen] if self.listen else []) + ([self.conn] if self.conn else [])
        r, _, _ = select.select(fds, [], [], timeout)
        msgs = []
        for f in r:
            if f is self.listen:
                self.conn, _ = self.listen.accept()
                self.conn.setblocking(False)
                for q in self.queue:
                    self.conn.sendall(struct.pack(">I", len(q)) + q)
                self.queue = []
            elif f is self.conn:
                try:
                    d = self.conn.recv(1 << 20)
                except (BlockingIOError, OSError):
                    d = None
                if d == b"":
                    self.conn.close()
                    self.conn = None
                    self.closed = True
                elif d:
                    self.sbuf += d
                    while len(self.sbuf) >= 4 and len(self.sbuf) >= 4 + struct.unpack(">I", self.sbuf[:4])[0]:
                        n = struct.unpack(">I", self.sbuf[:4])[0]
                        msgs.append(dec(self.sbuf[4:4 + n]))
                        self.sbuf = self.sbuf[4 + n:]
            else:
                try:
                    d = os.read(self.fd, 1 << 20)
                except BlockingIOError:
                    continue
                except OSError:
                    d = b""
                if not d:
                    self.closed = True
                    continue
                self.master_log += d
                if self.answer_da and b"\x1b[c" in d:       # a terminal answers primary DA; zellij holds input until it does
                    os.write(self.fd, b"\x1b[?62;c")
                if self.de and not self.side:
                    m, s = self.de.feed(d)
                    msgs += m
                    self.stray += s
                else:
                    self.stray += d
        return msgs

    # ---- the link interface used by Session
    def send(self, m):
        if self.side:
            b = enc(m)
            if self.conn:
                try:
                    self.conn.sendall(struct.pack(">I", len(b)) + b)
                except OSError:
                    pass
            else:
                self.queue.append(b)
        else:
            self.write(frame(self.carrier, m))

    def write(self, data):
        """Raw bytes into the terminal side, as a user's terminal would send them."""
        try:
            os.write(self.fd, data) if len(data) < 4096 else self._bigwrite(data)
        except OSError:
            self.closed = True

    def _bigwrite(self, data):
        view = memoryview(data)
        while view:
            r = select.select([self.fd], [self.fd], [], 5)
            if r[0]:
                self.pump_fd(0)
            if r[1]:
                try:
                    n = os.write(self.fd, view[:4096])
                except (BlockingIOError, InterruptedError):
                    continue
                view = view[n:]
            elif not r[0]:
                break

    def recv(self):
        out = []
        for m in self.pump_fd(0):
            if m.get("t") == "pid":
                self.pid_app = m["pid"]
            else:
                out.append(m)
        if self.closed and not getattr(self, "eof_sent", False):
            self.eof_sent = True
            out.append({"t": "eof"})
        return out

    def wait(self, timeout):
        if not self.closed:
            r, _, _ = select.select([self.fd] + ([self.conn] if self.conn else []) + ([self.listen] if self.listen else []), [], [], timeout)

    def app_pid(self):
        p = os.path.join(self.work, "pid")
        try:
            return int(open(p).read())
        except (OSError, ValueError):
            return None

    def kill(self):
        pid = self.app_pid()
        if pid:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        end = time.monotonic() + 3
        while not self.closed and time.monotonic() < end:
            self.pump_fd(0.05)

    def close(self):
        self.chain.cleanup()
        for p in (self.pid,):
            try:
                os.kill(p, signal.SIGKILL)
            except OSError:
                pass
            try:
                os.waitpid(p, 0)
            except OSError:
                pass
        try:
            os.close(self.fd)
        except OSError:
            pass
        for s in (self.listen, self.conn):
            if s:
                s.close()
        self.closed = True
        import shutil
        shutil.rmtree(self.work, ignore_errors=True)


def rawframe(kind, body):
    head, tail = FRAMES[kind]
    return head + body + tail


def test_body(size, tag):
    """Deterministic base64-alphabet body of exactly size bytes, so a lost or altered byte is findable."""
    import hashlib
    out, i = b"", 0
    while len(out) < size:
        out += base64.b64encode(hashlib.sha256(f"{tag}:{i}".encode()).digest())
        i += 1
    return out[:size]


def wrap_tmux(b):
    """tmux's passthrough: DCS tmux; with every ESC doubled."""
    return b"\x1bPtmux;" + b.replace(b"\x1b", b"\x1b\x1b") + b"\x1b\\"
