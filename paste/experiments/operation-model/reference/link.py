"""Message links between the session and one application. The same messages
travel either by direct call (in-process) or over a Unix SOCK_SEQPACKET socket
to a child process (cross-process). One message is one dict."""
import base64, json, os, select, socket, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))


def enc(m):
    return json.dumps(m, default=lambda b: {"b64": base64.b64encode(b).decode()}).encode()


def dec(b):
    return json.loads(b, object_hook=lambda d: base64.b64decode(d["b64"]) if list(d) == ["b64"] else d)


class LocalLink:
    """Session to app is a call; app to session replies queue until the session pumps."""
    def __init__(self, app):
        self.app, self.out, self.closed, self.eof_sent = app, [], False, False
        app.emit = self.out.append

    def send(self, m):
        if not self.closed:
            self.app.handle(m)
            self.closed = self.app.dead

    def recv(self):
        out = self.out[:]
        self.out.clear()
        if self.closed and not self.eof_sent:
            self.eof_sent = True
            out.append({"t": "eof"})
        return out

    def wait(self, timeout):
        pass

    def kill(self):
        self.closed = True

    close = kill


class SockLink:
    def __init__(self, spec):
        self.sock, child = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        self.proc = subprocess.Popen([sys.executable, os.path.join(HERE, "appproc.py"),
                                      str(child.fileno()), json.dumps(spec)], pass_fds=[child.fileno()])
        child.close()
        self.sock.setblocking(False)
        self.closed = False

    def send(self, m):
        try:
            self.sock.send(enc(m))
        except OSError:
            pass

    def recv(self):
        out = []
        while not self.closed:
            try:
                d = self.sock.recv(1 << 20)
            except BlockingIOError:
                break
            except OSError:
                d = b""
            if not d:
                self.closed = True
                out.append({"t": "eof"})
            else:
                out.append(dec(d))
        return out

    def wait(self, timeout):
        if not self.closed:
            select.select([self.sock], [], [], timeout)

    def kill(self):
        self.proc.kill()
        self.proc.wait()

    def close(self):
        self.sock.close()
        self.closed = True
        self.proc.wait()
