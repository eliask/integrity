"""A transparent pty tap between the terminal side (wsl.exe's tty) and a program, here Zellij's client.
    tap.py DIR -- ARGV...
Runs ARGV in a new pty and copies bytes both ways unchanged, appending what enters the program to DIR/in.bin
and what the program emits to DIR/out.bin, and passing window-size changes on."""
import fcntl, os, pty, select, signal, sys, termios, tty

d = sys.argv[1]
argv = sys.argv[sys.argv.index("--") + 1:]


def size():
    return fcntl.ioctl(0, termios.TIOCGWINSZ, b"\0" * 8)


pid, master = pty.fork()
if pid == 0:
    os.execvp(argv[0], argv)
fcntl.ioctl(master, termios.TIOCSWINSZ, size())
signal.signal(signal.SIGWINCH, lambda *_: fcntl.ioctl(master, termios.TIOCSWINSZ, size()))
tty.setraw(0)
logs = {0: open(os.path.join(d, "in.bin"), "ab", buffering=0), master: open(os.path.join(d, "out.bin"), "ab", buffering=0)}
dest = {0: master, master: 1}
while True:
    try:
        r, _, _ = select.select([0, master], [], [])
    except InterruptedError:
        continue
    for f in r:
        try:
            data = os.read(f, 1 << 16)
        except OSError:
            data = b""
        if not data:
            sys.exit(0)
        logs[f].write(data)
        view = memoryview(data)
        while view:
            view = view[os.write(dest[f], view):]
