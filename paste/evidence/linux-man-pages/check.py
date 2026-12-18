"""Check the three termios statements in paste/reports/linux-man-pages.md against the running kernel.

Each line prints PASS when the kernel behaves as the report says (so the man page's wording differs),
FAIL otherwise. Run it on the Linux machine whose kernel you want to check:
    python3 -I check.py [MAN_PAGES_CHECKOUT]
With a man-pages checkout it also checks that TIOCPKT_IOCTL and EXTPROC appear on no page.
"""
import fcntl, os, pathlib, pty, select, signal, subprocess, sys, termios, time

EXTPROC = getattr(termios, "EXTPROC", 0o200000)
TIOCPKT_IOCTL = 64


def reader(lflag_on, lflag_off, iflag_on=0):
    """Start `cat -v` on a new pty with the given local and input flags; return (pid, master fd)."""
    pid, fd = pty.fork()
    if pid == 0:
        attrs = termios.tcgetattr(0)
        attrs[0] |= iflag_on
        attrs[3] = (attrs[3] | lflag_on) & ~lflag_off
        termios.tcsetattr(0, termios.TCSANOW, attrs)
        os.execvp("cat", ["cat", "-v"])
    time.sleep(0.2)
    return pid, fd


def drain(fd, seconds=0.5):
    out, end = b"", time.monotonic() + seconds
    while time.monotonic() < end:
        if select.select([fd], [], [], 0.05)[0]:
            try:
                out += os.read(fd, 4096)
            except OSError:
                break
    return out


def finish(pid, fd):
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    status = os.waitpid(pid, 0)[1]
    os.close(fd)
    return status


def wait_status(pid, seconds=1.0):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            return status
        time.sleep(0.02)
    return None


def report(name, ok, detail):
    print(f"{'PASS' if ok else 'FAIL'}  {name}: {detail}")
    return ok


results = []
# 1. VLNEXT is ignored outside canonical mode: ^V ^C in noncanonical mode with IEXTEN and ISIG on
#    still delivers SIGINT. This also shows noncanonical mode processing input (ISIG).
pid, fd = reader(termios.IEXTEN | termios.ISIG, termios.ICANON | termios.ECHO)
os.write(fd, b"\x16\x03")
status = wait_status(pid)
killed = status is not None and os.WIFSIGNALED(status) and os.WTERMSIG(status) == signal.SIGINT
if status is None:
    finish(pid, fd)
else:
    os.close(fd)
results.append(report("VLNEXT outside canonical mode", killed,
                      "^V ^C with ICANON off, IEXTEN and ISIG on: reader " + ("killed by SIGINT" if killed else "not killed")))

# Control: in canonical mode ^V protects ^C, which arrives as data.
pid, fd = reader(termios.ICANON | termios.IEXTEN | termios.ISIG, termios.ECHO)
os.write(fd, b"\x16\x03\n")
out = drain(fd)
alive = wait_status(pid, 0.2) is None
finish(pid, fd)
results.append(report("VLNEXT in canonical mode (control)", alive and b"^C" in out,
                      f"^V ^C newline with ICANON on: reader {'alive' if alive else 'gone'}, output {out!r}"))

# 2. Noncanonical mode still maps CR to NL (ICRNL).
pid, fd = reader(0, termios.ICANON | termios.ECHO, iflag_on=termios.ICRNL)
os.write(fd, b"a\r")
out = drain(fd)
finish(pid, fd)
results.append(report("ICRNL in noncanonical mode", b"^M" not in out and b"a" in out,
                      f"'a' CR with ICANON off, ICRNL on: cat -v printed {out!r}"))

# 3. TIOCPKT_IOCTL: with packet mode on the master and EXTPROC set, a settings change sets bit 64.
master, slave = os.openpty()
fcntl.ioctl(master, termios.TIOCPKT, b"\x01\x00\x00\x00")
attrs = termios.tcgetattr(slave)
attrs[3] |= EXTPROC
termios.tcsetattr(slave, termios.TCSANOW, attrs)
packet = drain(master, 0.3)
os.close(master)
os.close(slave)
fired = bool(packet) and bool(packet[0] & TIOCPKT_IOCTL)
results.append(report("TIOCPKT_IOCTL is sent", fired, f"first packet status byte {packet[:1]!r}"))

if len(sys.argv) > 1:
    pages = pathlib.Path(sys.argv[1]) / "man"
    found = subprocess.run(["grep", "-rlE", "TIOCPKT_IOCTL|EXTPROC", str(pages)], capture_output=True, text=True).stdout.split()
    results.append(report("TIOCPKT_IOCTL and EXTPROC undocumented", not found,
                          f"pages mentioning them: {found or 'none'}"))

print(f"kernel {os.uname().release}: {sum(results)}/{len(results)} PASS")
sys.exit(0 if all(results) else 1)
