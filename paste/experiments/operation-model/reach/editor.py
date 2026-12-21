"""The test editor: the reference apps.Editor behind a real tty, with a display, an Undo key (Ctrl+Z) and an
independent effect journal. With --legacy it is the legacy test reader: no session, no label, and a bracketed
paste is a classic paste with no operation identity, as in the reference's ttyapp.Legacy.
    editor.py --journal FILE --raw-log FILE (--sock PATH --group G | --legacy) [--focus-label]
Session messages arrive as length-prefixed records on the Unix socket (route.py's sideband framing); bytes
on the tty are what an unchanged terminal stack delivers: typed keys, focus reports and ordinary pastes.
The interaction label is drawn on the first row; with --focus-label only while the pane has focus, and a
focus change starts a new interaction."""
import argparse, json, os, re, select, socket, struct, sys, time, tty

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [os.path.join(HERE, "..", "reference")]
import apps
from link import enc, dec

ap = argparse.ArgumentParser()
ap.add_argument("--journal", required=True)
ap.add_argument("--raw-log", required=True)
ap.add_argument("--sock")
ap.add_argument("--group", default="-")
ap.add_argument("--legacy", action="store_true")
ap.add_argument("--focus-label", action="store_true")
a = ap.parse_args()
START, END = b"\x1b[200~", b"\x1b[201~"
TOKEN = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]|\x1b[^\[]|[^\x1b]", re.S)
PARTIAL = re.compile(rb"\x1b(\[[0-?]*[ -/]*)?")

tty.setraw(0)
journal, raw = open(a.journal, "a"), open(a.raw_log, "ab", buffering=0)
conn = None
if not a.legacy:
    conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    conn.connect(a.sock)
run, cue, withdrawn, focused, events, npaste = "", "", False, not a.focus_label, [], 0


def note(**e):
    journal.write(json.dumps({"wall": round(time.time(), 4), "pid": os.getpid(), **e}) + "\n")
    journal.flush()


def send(m):
    if conn:
        b = enc(m)
        conn.sendall(struct.pack(">I", len(b)) + b)


def emit(m):
    if m["t"] == "obs":
        e = m["e"]
        note(**e)
        line = {"op.applied": lambda: f"applied {e['op']}, {e['extent']} bytes", "edit.undone": lambda: "undo",
                "op.refused": lambda: f"{e['reason']} {e['op']}", "line.submitted": lambda: f"submitted {e['text']!r}",
                "legacy.paste": lambda: "ordinary paste"}.get(e["ev"])
        if line:
            events.append(line())
    send(m)


app = apps.Editor()
app.emit = emit
if a.legacy:
    app.handle({"t": "hello", "ep": "legacy"})
else:
    send({"t": "attach", "group": a.group, "pid": os.getpid()})
if a.focus_label:
    os.write(1, b"\x1b[?1004h")
os.write(1, b"\x1b[?2004h")             # an editor asks for bracketed paste, as zsh and readline do


def label():
    if a.legacy or not app.ix or not run or withdrawn or not focused:
        return None
    return f"{run}-{app.ix.replace(':', '-')}"


def draw():
    if not hasattr(app, "text"):            # before the session's hello
        return
    note(ev="state", text=app.text, hist=app.hist, ix=app.ix, label=label(), groups=[g for g, _, _ in app.undo])
    if a.legacy:
        out = f"\r\nlegacy reader> {app.text}  " + "  ".join(events[-3:])
    else:
        lab = label()
        lines = [(f"[[reach:{lab}]]" if lab else "(no label)") + f"  test editor {a.group}  Undo: Ctrl+Z",
                 f"cue: {cue}", "> " + app.text, ""] + events[-10:]
        out = "\x1b[H\x1b[2J" + "\r\n".join(lines)
    os.write(1, out.encode())


def paste(content):                     # an ordinary paste: one edit with no operation identity
    global npaste
    npaste += 1
    real, app.emit = app.emit, lambda m: emit(m) if m["t"] == "obs" else None
    app.obs("legacy.paste", data=apps.desc(content), seq=npaste)
    app.handle({"t": "op", "ep": app.ep, "seq": 0, "op": f"legacy{npaste}", "ix": app.ix, "n": len(content), "c": content})
    app.emit = real


def focus(on):
    global focused
    if a.focus_label and on != focused:
        focused = on
        send({"t": "withdraw", "on": not on})
        app.fresh()


buf, pasted = b"", None


def feed(data):
    global buf, pasted
    buf += data
    while buf:
        if pasted is not None:
            j = buf.find(END)
            if j < 0:
                keep = max((k for k in range(1, len(END)) if buf.endswith(END[:k])), default=0)
                pasted, buf = pasted + buf[:len(buf) - keep], buf[len(buf) - keep:]
                return
            pasted, buf = pasted + buf[:j], buf[j + len(END):]
            paste(pasted)
            pasted = None
            continue
        if PARTIAL.fullmatch(buf):
            return
        t = TOKEN.match(buf).group()
        buf = buf[len(t):]
        key = {b"\r": "Enter", b"\x03": "C-c", b"\x1a": "Undo"}.get(t)
        if t == START:
            pasted = b""
        elif t in (b"\x1b[I", b"\x1b[O"):
            focus(t == b"\x1b[I")
        elif key or (len(t) == 1 and 32 <= t[0] < 127):
            app.handle({"t": "key", "ep": app.ep, "seq": 0, "k": key or t.decode()})


sbuf = b""
draw()
while not app.dead:
    r, _, _ = select.select([0] + ([conn] if conn else []), [], [], 1.0)
    if not r:
        continue
    if 0 in r:                          # the tty first: what the terminal stack delivered earlier goes first
        d = os.read(0, 1 << 16)
        if not d:
            break
        raw.write(d)
        feed(d)
    if conn in r:
        d = conn.recv(1 << 20)
        if not d:
            break
        sbuf += d
        while len(sbuf) >= 4 and len(sbuf) >= 4 + struct.unpack(">I", sbuf[:4])[0]:
            n = struct.unpack(">I", sbuf[:4])[0]
            m, sbuf = dec(sbuf[4:4 + n]), sbuf[4 + n:]
            if m["t"] == "run":
                run = m["run"]
            elif m["t"] == "cue":
                cue = m["text"]
            elif m["t"] == "withdraw":      # test hook: the editor withdraws its publication now
                withdrawn = True
                send({"t": "withdraw", "on": True})
            else:
                app.handle(m)
    draw()
note(ev="exit")
