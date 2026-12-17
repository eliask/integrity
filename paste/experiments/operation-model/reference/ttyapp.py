"""An application process behind a terminal chain or a sideband socket (route.py).
    ttyapp.py --spec JSON --ready FILE [--carrier apc|osc|dcs] [--sock PATH] [--raw-log FILE] [--no-bp]
Messages arrive as frames on stdin (--carrier) or records on the socket (--sock). Bytes that are not frames are
what an unchanged terminal stack would deliver: bracketed pastes are applied as classic pastes with no operation
identity, other bytes are typed keys. Every byte read from stdin is also appended to --raw-log."""
import argparse, json, os, select, socket, struct, sys, termios, time, tty

import apps
from link import enc, dec
from route import Deframer, frame, rawframe, test_body, wrap_tmux, START, END

ap = argparse.ArgumentParser()
ap.add_argument("--spec", required=True)
ap.add_argument("--ready", required=True)
ap.add_argument("--carrier")
ap.add_argument("--sock")
ap.add_argument("--raw-log")
ap.add_argument("--no-bp", action="store_true")
ap.add_argument("--emit-log")              # every message the application sends, whether or not the route delivers it
ap.add_argument("--wrap")                  # tmux: wrap upstream output in tmux's DCS passthrough
ap.add_argument("--burst")                 # KIND:SIZE,SIZE...: emit test frames upstream, no protocol meaning
a = ap.parse_args()

app = apps.make(json.loads(a.spec))
tty.setraw(0)
conn = None
if a.sock:
    end = time.monotonic() + 6
    while True:
        try:
            conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            conn.connect(a.sock)
            break
        except OSError:
            conn.close()
            if time.monotonic() > end:
                conn = None
                break
            time.sleep(0.05)
raw = open(a.raw_log, "ab", buffering=0) if a.raw_log else None


def up(m):
    if a.emit_log:
        with open(a.emit_log, "ab") as f:
            f.write(enc(m) + b"\n")
    if conn:
        b = enc(m)
        conn.sendall(struct.pack(">I", len(b)) + b)
    elif a.carrier:
        out(frame(a.carrier, m))


def out(b):
    os.write(1, wrap_tmux(b) if a.wrap == "tmux" else b)


app.emit = up
if not a.no_bp:
    os.write(1, b"\x1b[?2004h")             # an editor asks for bracketed paste, as zsh and readline do
here = os.path.dirname(a.ready)
open(os.path.join(here, "pid"), "w").write(str(os.getpid()))
up({"t": "pid", "pid": os.getpid()})
open(a.ready, "w").close()
if a.burst:
    kind, sizes = a.burst.split(":")
    for z in sizes.split(","):
        if kind == "mode":                  # a capability announcement as a private-mode set, like 2004h
            os.write(1, b"\x1b[?7771h")
        else:
            out(rawframe(kind, test_body(int(z), f"up-{kind}-{z}")))
        time.sleep(0.05)


class Legacy:
    """What an unchanged reader does with the byte stream: brackets end a paste, anything else is a key."""
    def __init__(self):
        self.buf, self.paste, self.n = b"", None, 0

    def typed(self, b):
        for c in b.decode("latin-1"):
            k = "Enter" if c == "\r" else "C-c" if c == "\x03" else c if c.isprintable() else None
            if k and app.ep:
                app.handle({"t": "key", "ep": app.ep, "seq": 0, "k": k})

    def feed(self, data):
        self.buf += data
        while True:
            if self.paste is None:
                i = self.buf.find(START)
                if i < 0:
                    keep = max((k for k in range(1, len(START)) if self.buf.endswith(START[:k])), default=0)
                    self.typed(self.buf[:len(self.buf) - keep])
                    self.buf = self.buf[len(self.buf) - keep:]
                    return
                self.typed(self.buf[:i])
                self.buf, self.paste = self.buf[i + len(START):], b""
            else:
                j = self.buf.find(END)
                if j < 0:
                    keep = max((k for k in range(1, len(END)) if self.buf.endswith(END[:k])), default=0)
                    self.paste += self.buf[:len(self.buf) - keep]
                    self.buf = self.buf[len(self.buf) - keep:]
                    return
                self.paste += self.buf[:j]
                self.buf = self.buf[j + len(END):]
                self.done(self.paste)
                self.paste = None

    def done(self, content):
        self.n += 1
        real, app.emit = app.emit, lambda m: up(m) if m["t"] == "obs" else None
        app.obs("legacy.paste", data=apps.desc(content), seq=self.n)
        if app.ep:
            app.handle({"t": "op", "ep": app.ep, "seq": 0, "op": f"legacy{self.n}", "ix": app.ix, "n": len(content), "c": content})
        app.emit = real


leg, de, sbuf = Legacy(), Deframer(a.carrier) if a.carrier else None, b""
while not app.dead:
    fds = [0] + ([conn] if conn else [])
    r, _, _ = select.select(fds, [], [], 1.0)
    for f in r:
        if f == 0:
            d = os.read(0, 1 << 20)
            if not d:
                sys.exit(0)
            if raw:
                raw.write(d)
            if de:
                msgs, stray = de.feed(d)
                for m in msgs:
                    app.handle(m)
                if stray:
                    leg.feed(stray)
            else:
                leg.feed(d)
        else:
            d = conn.recv(1 << 20)
            if not d:
                sys.exit(0)
            sbuf += d
            while len(sbuf) >= 4 and len(sbuf) >= 4 + struct.unpack(">I", sbuf[:4])[0]:
                n = struct.unpack(">I", sbuf[:4])[0]
                app.handle(dec(sbuf[4:4 + n]))
                sbuf = sbuf[4 + n:]
