"""The raw recorder: a disposable endpoint that never interprets what it reads.
    recorder.py LOG CTL [--bp on|off]
Puts its tty in raw mode, sets bracketed paste on or off, and appends every byte read from the tty to LOG.
Each connection to the Unix socket CTL sends one hex line; the recorder writes those bytes to its tty (the
upstream probes: frames, mode sets, replies), then answers "ok"."""
import os, select, socket, sys, tty

log, ctl = sys.argv[1], sys.argv[2]
bp = "--bp" in sys.argv and sys.argv[sys.argv.index("--bp") + 1]
tty.setraw(0)
if bp:
    os.write(1, b"\x1b[?2004h" if bp == "on" else b"\x1b[?2004l")
out = open(log, "ab", buffering=0)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(ctl)
srv.listen(4)
while True:
    r, _, _ = select.select([0, srv], [], [])
    if 0 in r:
        d = os.read(0, 1 << 20)
        if not d:
            break
        out.write(d)
    if srv in r:
        c, _ = srv.accept()
        f = c.makefile("rb")
        data = bytes.fromhex(f.readline().decode().strip())
        view = memoryview(data)
        while view:
            view = view[os.write(1, view):]
        c.sendall(b"ok\n")
        c.close()
