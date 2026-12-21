#!/usr/bin/env python3
"""Conformance probes for the held variant of the experimental literal-input operation.

The held variant changes one rule of the first prototype. A canonical-mode insertion is admitted
when the begun line's length plus the request's length is at most 4095, whatever completed input
the read queue holds; the whole run then waits in the slave's input queue until the read queue
has room for all of it, and is stored in one piece. Before, such a request was refused with
ENOSPC unless the read queue had room at once. The noncanonical path is unchanged.

Run them inside the test guest only, as an ordinary user with passwordless sudo (three probes
hang up a pty with TIOCVHANGUP through sudo):

    python3 -I probes.py --kernel literal    # contract probes and ordinary-path probes
    python3 -I probes.py --kernel stock      # ordinary-path probes on the unmodified kernel
    python3 -I probes.py --list              # what each probe checks and expects

Each probe names the decisions it checks and states its expected result. Decisions 1-20 are the
preregistered implementation contract (section 1), with decision 8 replaced by 8h: admit a
canonical insertion when begun + wire <= 4095, and retain the whole run until the read queue has
room for it (section 6 of the deferred design). Decision 21 is the no-progress rule: a reader that
never reads leaves the sender waiting or with EAGAIN. def1.2, def1.3 and def1.4 name sections of
the deferred design (canonical progress, ordering, lifecycle). Basis "contract" means the
expectation follows from the contract alone. Basis "choice" means the contract leaves the point
open and the probe checks the completion chosen before implementation. Suite "both" probes
exercise only the ordinary input path and must pass unchanged on the stock and the patched
kernel; suite "stock" probes run only on the stock kernel, suite "literal" probes only on a
patched one.

Probes C03 and C06 changed meaning from the first suite, where they expected ENOSPC; probes
W01-W21, E07 and E08 are new. Every other probe is the first suite's, unchanged. The probes still
labelled 8 have no completed input in the read queue, where decisions 8 and 8h agree.

Each probe runs in its own process with a deadline; a stall counts as a failure. The run fails if
the kernel log gains a warning. The exit status is 0 only when every selected probe passes.
"""

import argparse
import ctypes
import errno
import fcntl
import hashlib
import json
import mmap
import os
import re
import select
import signal
import struct
import subprocess
import sys
import termios
import threading
import time

CANON_MAX = 4095  # n_tty stores at most 4095 bytes before the delimiter slot
REQUEST_MAX = 8192  # decision 4

libc = ctypes.CDLL(None, use_errno=True)
libc.ioctl.argtypes = (ctypes.c_int, ctypes.c_ulong, ctypes.c_void_p)
libc.ioctl.restype = ctypes.c_int
libc.mprotect.argtypes = (ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int)
libc.mprotect.restype = ctypes.c_int


def _ioc(direction, nr, size):
    return (direction << 30) | (size << 16) | (ord("T") << 8) | nr


# The interface under test (decision 2). The kernel patch defines the same numbers and layouts.
#   struct tty_literal_input { __u64 data; __u64 len; };            _IOW('T', 0xE0, ...)
#   struct tty_literal_state { __u32 pending, flip, read_queue; };   _IOR('T', 0xE1, ...)
TIOCWRITELITERAL = _ioc(1, 0xE0, 16)
TIOCGLITERAL = _ioc(2, 0xE1, 12)

TIOCGPTN = _ioc(2, 0x30, 4)
TIOCSPTLCK = _ioc(1, 0x31, 4)
TIOCSTI = 0x5412
TIOCSETD = 0x5423
TIOCGETD = 0x5424
TIOCVHANGUP = 0x5437
FIONREAD = 0x541B
N_TTY, N_NULL = 0, 27
EXTPROC = getattr(termios, "EXTPROC", 0o200000)

# Bytes that ordinary input processing treats specially under the default control characters.
SPECIALS = bytes([0x00, 0x03, 0x04, 0x0A, 0x0D, 0x0F, 0x11, 0x12, 0x13, 0x15, 0x16, 0x17,
                  0x1A, 0x1C, 0x7F, 0xFF])
ALL_BYTES = bytes(range(256))
HOSTILE_IFLAG = (termios.ISTRIP | termios.IUCLC | termios.ICRNL | termios.INLCR | termios.IGNCR
                 | termios.PARMRK | termios.INPCK | termios.IXON | termios.IXANY | termios.IUTF8)
ECHOES = (termios.ECHO | termios.ECHOE | termios.ECHOK | termios.ECHONL | termios.ECHOCTL
          | termios.ECHOKE)
RAW = dict(i=0, o=0, l=0)
CANON = dict(i=0, o=0, l=termios.ICANON | termios.ISIG | termios.IEXTEN)


class Fail(Exception):
    pass


def esc(data):
    """Show bytes with every control and non-ASCII byte escaped; summarise long values."""
    data = bytes(data)
    def show(chunk):
        return "".join(chr(b) if 0x20 <= b < 0x7F and b != 0x5C else "\\x%02x" % b for b in chunk)
    if len(data) <= 48:
        return "'%s'" % show(data)
    return "%d bytes sha256:%s '%s'...'%s'" % (
        len(data), hashlib.sha256(data).hexdigest()[:12], show(data[:16]), show(data[-16:]))


def show(value):
    return esc(value) if isinstance(value, (bytes, bytearray)) else repr(value)


def check(condition, message):
    if not condition:
        raise Fail(message)


def eq(got, want, what):
    if got != want:
        raise Fail("%s: got %s, want %s" % (what, show(got), show(want)))


def err(code):
    return "-" + errno.errorcode.get(code, str(code))


def eq_err(got, code, what):
    if got != -code:
        raise Fail("%s: got %s, want %s" % (what, got if got >= 0 else err(-got), err(code)))


def pattern(n, seed=0):
    return bytes((i * 131 + seed * 17 + 7) & 0xFF for i in range(n))


# ---------------------------------------------------------------- the operation under test

def lit(fd, data=b"", *, addr=None, length=None, arg=None):
    """Request literal insertion; return the count accepted or -errno."""
    data = bytes(data)
    buf = ctypes.create_string_buffer(data, max(1, len(data)))
    req = ctypes.create_string_buffer(struct.pack(
        "=QQ", ctypes.addressof(buf) if addr is None else addr,
        len(data) if length is None else length), 16)
    ret = libc.ioctl(fd, TIOCWRITELITERAL, ctypes.addressof(req) if arg is None else arg)
    return ret if ret >= 0 else -ctypes.get_errno()


def lit_state(fd):
    """Return (pending, flip, read_queue) from the measurement ioctl, or -errno."""
    out = ctypes.create_string_buffer(12)
    ret = libc.ioctl(fd, TIOCGLITERAL, ctypes.addressof(out))
    return struct.unpack("=III", out.raw) if ret >= 0 else -ctypes.get_errno()


def send_all(fd, data):
    """Sender policy of decision 22: continue positive prefixes from the exact offset."""
    offset = 0
    while offset < len(data):
        ret = lit(fd, data[offset:offset + REQUEST_MAX])
        check(ret > 0, "literal insertion at offset %d returned %s" % (offset, err(-ret)))
        offset += ret
    return offset


class Sender(threading.Thread):
    """A blocking literal request on another thread, so the test can release it."""

    def __init__(self, fd, data):
        super().__init__(daemon=True)
        self.fd, self.data, self.result = fd, data, None

    def run(self):
        self.result = lit(self.fd, self.data)


def blocked(sender, wait=0.3):
    sender.start()
    time.sleep(wait)
    return sender.is_alive()


def finished(sender, timeout=3.0):
    sender.join(timeout)
    check(not sender.is_alive(), "blocked literal request was not released")
    return sender.result


# ---------------------------------------------------------------- pty helpers

class Pty:
    def __init__(self, slave=True, master_flags=os.O_RDWR):
        self.m = os.open("/dev/ptmx", master_flags | os.O_NOCTTY)
        fcntl.ioctl(self.m, TIOCSPTLCK, struct.pack("i", 0))
        self.path = "/dev/pts/%d" % struct.unpack("I", fcntl.ioctl(self.m, TIOCGPTN, bytes(4)))[0]
        self.s = os.open(self.path, os.O_RDWR | os.O_NOCTTY) if slave else None
        self._w = None

    def can_write(self):
        """Whether the slave can send output now, i.e. its output is not stopped."""
        if self._w is None:
            self._w = os.open(self.path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        try:
            return os.write(self._w, b".") == 1
        except BlockingIOError:
            return False


def setmode(fd, *, i=0, o=0, l=0, cc=None):
    """Set exactly these iflag, oflag and lflag bits; VMIN 1, VTIME 0, then cc overrides."""
    a = termios.tcgetattr(fd)
    a[0], a[1], a[3] = i, o, l
    a[6][termios.VMIN] = 1
    a[6][termios.VTIME] = 0
    for index, value in (cc or {}).items():
        a[6][index] = value
    termios.tcsetattr(fd, termios.TCSANOW, a)


def lflag(fd, l):
    a = termios.tcgetattr(fd)
    a[3] = l
    termios.tcsetattr(fd, termios.TCSANOW, a)


def readable(fd, timeout=0.3):
    poller = select.poll()
    poller.register(fd, select.POLLIN)
    return any(ev & select.POLLIN for _, ev in poller.poll(int(timeout * 1000)))


def pipe_ready(fd, timeout):
    """Data or end of file on a pipe (a closed pipe reports POLLHUP, not POLLIN)."""
    poller = select.poll()
    poller.register(fd, select.POLLIN)
    return any(ev & (select.POLLIN | select.POLLHUP) for _, ev in poller.poll(int(timeout * 1000)))


def read_n(fd, n, timeout=5.0):
    out = bytearray()
    end = time.monotonic() + timeout
    while len(out) < n:
        left = end - time.monotonic()
        if left <= 0 or not readable(fd, left):
            raise Fail("read %d of %d bytes before the deadline; got %s" % (len(out), n, esc(out)))
        chunk = os.read(fd, n - len(out))
        if not chunk:
            raise Fail("end of file after %d of %d bytes" % (len(out), n))
        out += chunk
    return bytes(out)


def read_once(fd, size=65536, timeout=5.0):
    check(readable(fd, timeout), "nothing became readable")
    return os.read(fd, size)


def drain(fd, quiet=0.3):
    out = bytearray()
    while readable(fd, quiet):
        chunk = os.read(fd, 65536)
        if not chunk:
            break
        out += chunk
    return bytes(out)


def inq(fd):
    return struct.unpack("i", fcntl.ioctl(fd, FIONREAD, bytes(4)))[0]


def wait_inq(fd, n, timeout=3.0):
    end = time.monotonic() + timeout
    while inq(fd) != n:
        if time.monotonic() > end:
            raise Fail("read queue holds %d bytes, want %d" % (inq(fd), n))
        time.sleep(0.01)


def settle():
    time.sleep(0.15)


def fill(p, n=CANON_MAX):
    """Fill the noncanonical read queue with ordinary bytes the reader has not read."""
    os.write(p.m, b"f" * n)
    wait_inq(p.s, n)


def nothing_more(fd, what="further input"):
    check(not readable(fd, 0.3), "%s arrived: %s" % (what, esc(drain(fd))))


def canon_lines(p, count, width):
    """Queue count completed ordinary lines of width bytes each (LF included) that the canonical
    reader has not read; return them."""
    lines = [b"%03d" % i + b"." * (width - 4) + b"\n" for i in range(count)]
    os.write(p.m, b"".join(lines))
    wait_inq(p.s, count * width)
    return lines


def begin(p, data):
    """Type an ordinary begun line (no delimiter) and let it be processed."""
    os.write(p.m, data)
    settle()


def admit(p, data, what="admission"):
    """A canonical request that the held rule admits: it returns its whole length at once."""
    started = time.monotonic()
    ret = lit(p.m, data)
    elapsed = time.monotonic() - started
    if ret != len(data):
        raise Fail("%s: returned %s, want %d" % (what, ret if ret >= 0 else err(-ret), len(data)))
    check(elapsed < 0.5, "%s returned after %.3f s" % (what, elapsed))


def wait_state(p, want, timeout=3.0):
    """Wait until the measurement ioctl reports want = (pending, flip, read_queue)."""
    end = time.monotonic() + timeout
    while True:
        got = lit_state(p.m)
        if got == want:
            return
        if time.monotonic() > end:
            raise Fail("state (pending, flip, read_queue): got %r, want %r" % (got, want))
        time.sleep(0.01)


def held_state(p, want, what="state"):
    """The run is retained: once processing has had time to act, the state is want, and it is
    still want 0.3 s later."""
    settle()
    eq(lit_state(p.m), want, "%s (pending, flip, read_queue)" % what)
    time.sleep(0.3)
    eq(lit_state(p.m), want, "%s 0.3 s later" % what)


def setldisc(fd, disc):
    try:
        fcntl.ioctl(fd, TIOCSETD, struct.pack("i", disc))
        return 0
    except OSError as e:
        return -e.errno


def getldisc(fd):
    return struct.unpack("i", fcntl.ioctl(fd, TIOCGETD, bytes(4)))[0]


def vhangup(path):
    """Hang up the pty slave at path. TIOCVHANGUP needs CAP_SYS_ADMIN, so this uses sudo."""
    code = ("import fcntl,os,sys; fd=os.open(sys.argv[1], os.O_RDWR|os.O_NOCTTY); "
            "fcntl.ioctl(fd, %d)" % TIOCVHANGUP)
    run = subprocess.run(["sudo", "-n", sys.executable, "-I", "-c", code, path],
                         capture_output=True, text=True, timeout=10)
    check(run.returncode == 0, "sudo TIOCVHANGUP failed: %s" % run.stderr.strip())


class Session:
    """A child process leading a new session with the pty slave as its controlling terminal.

    It records SIGINT, SIGQUIT and SIGTSTP, and on request reads one line from the terminal or
    injects a byte with TIOCSTI. It exits on 'exit' or when the parent goes away.
    """

    def __init__(self, path):
        cmd_r, self.cmd_w = os.pipe()
        self.ev_r, ev_w = os.pipe()
        self.pid = os.fork()
        if self.pid == 0:
            os.close(self.cmd_w)
            os.close(self.ev_r)
            self._child(path, cmd_r, ev_w)
        os.close(cmd_r)
        os.close(ev_w)
        self.buffer = b""
        eq(self.event(), "ready", "session child")

    @staticmethod
    def _child(path, cmd_r, ev_w):
        try:
            os.setsid()
            fd = os.open(path, os.O_RDWR)
            for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP):
                signal.signal(sig, lambda s, f: os.write(ev_w, b"sig %d\n" % s))
            os.write(ev_w, b"ready\n")
            pending = b""
            while True:
                while b"\n" not in pending:
                    chunk = os.read(cmd_r, 256)
                    if not chunk:
                        os._exit(0)
                    pending += chunk
                line, pending = pending.split(b"\n", 1)
                if line == b"exit":
                    os._exit(0)
                if line == b"read":
                    os.write(ev_w, b"data " + os.read(fd, 65536).hex().encode() + b"\n")
                elif line.startswith(b"sti "):
                    try:
                        fcntl.ioctl(fd, TIOCSTI, bytes.fromhex(line[4:].decode()))
                        os.write(ev_w, b"sti ok\n")
                    except OSError as e:
                        os.write(ev_w, b"sti %s\n" % errno.errorcode[e.errno].encode())
        finally:
            os._exit(1)

    def send(self, line):
        os.write(self.cmd_w, line.encode() + b"\n")

    def event(self, timeout=5.0):
        end = time.monotonic() + timeout
        while b"\n" not in self.buffer:
            left = end - time.monotonic()
            if left <= 0 or not pipe_ready(self.ev_r, left):
                raise Fail("session child did not answer")
            chunk = os.read(self.ev_r, 65536)
            if not chunk:
                raise Fail("session child exited")
            self.buffer += chunk
        line, self.buffer = self.buffer.split(b"\n", 1)
        return line.decode()

    def events_now(self, quiet=0.3):
        out = []
        while b"\n" in self.buffer or pipe_ready(self.ev_r, quiet):
            out.append(self.event())
        return out

    def exit(self):
        self.send("exit")
        os.waitpid(self.pid, 0)


# ---------------------------------------------------------------- registry and runner

PROBES = []


def probe(pid, suite, decisions, expect, basis="contract"):
    def register(fn):
        PROBES.append(dict(id=pid, suite=suite, decisions=decisions, basis=basis,
                           expect=" ".join(expect.split()), fn=fn))
        return fn
    return register


# ================================================================ interface (decisions 1-5)

@probe("I01", "literal", "1,3", """Raw mode: inserting 'hello' returns 5 and the slave's ordinary
       read returns exactly 'hello', with no framing.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    eq(lit(p.m, b"hello"), 5, "return")
    eq(read_n(p.s, 5), b"hello", "slave read")
    nothing_more(p.s)


@probe("I02", "literal", "1", """The operation is master-only: on the slave descriptor it fails
       and inserts nothing in either direction.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    ret = lit(p.s, b"x")
    check(ret < 0, "slave descriptor accepted %d bytes" % ret)
    nothing_more(p.s, "slave input")
    nothing_more(p.m, "master input")


@probe("I03", "literal", "2", """A master descriptor opened read-only cannot insert: the request
       fails and the slave receives nothing.""")
def _():
    p = Pty(slave=True, master_flags=os.O_RDONLY)
    setmode(p.s, **RAW)
    ret = lit(p.m, b"x")
    check(ret < 0, "read-only master accepted %d bytes" % ret)
    nothing_more(p.s)


@probe("I04", "literal", "3", "A zero-length request returns 0 and inserts nothing.")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    eq(lit(p.m, b""), 0, "return")
    nothing_more(p.s)


@probe("I05", "literal", "3", "An unmapped data address returns EFAULT and inserts nothing.")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    eq_err(lit(p.m, addr=0x10, length=5), errno.EFAULT, "return")
    nothing_more(p.s)


@probe("I06", "literal", "3", """Data whose first 10 bytes are readable and whose next 10 lie in
       an inaccessible page returns EFAULT and inserts nothing, not even the readable part.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    page = mmap.PAGESIZE
    area = mmap.mmap(-1, 2 * page)
    area[page - 10:page] = b"0123456789"
    base = ctypes.addressof(ctypes.c_char.from_buffer(area))
    eq(libc.mprotect(base + page, page, 0), 0, "mprotect PROT_NONE")  # Python's mmap lacks the name
    eq_err(lit(p.m, addr=base + page - 10, length=20), errno.EFAULT, "return")
    nothing_more(p.s)


@probe("I07", "literal", "2,3", "An unmapped argument pointer returns EFAULT and inserts nothing.")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    eq_err(lit(p.m, b"x", arg=0x10), errno.EFAULT, "return")
    nothing_more(p.s)


@probe("I08", "literal", "4,8", """Size bound: 8193 bytes return EMSGSIZE in canonical and raw
       mode; 8192 bytes in canonical mode exceed the 4095-byte capacity and return ENOSPC.
       Nothing is inserted.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq_err(lit(p.m, b"a" * (REQUEST_MAX + 1)), errno.EMSGSIZE, "8193 canonical")
    eq_err(lit(p.m, b"a" * REQUEST_MAX), errno.ENOSPC, "8192 canonical")
    setmode(p.s, **RAW)
    eq_err(lit(p.m, b"a" * (REQUEST_MAX + 1)), errno.EMSGSIZE, "8193 raw")
    nothing_more(p.s)


@probe("I09", "literal", "4,9", """Noncanonical 8192-byte request: returns a positive prefix of at
       most 4095 bytes, and the slave reads exactly that prefix.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    data = pattern(REQUEST_MAX)
    ret = lit(p.m, data)
    check(0 < ret <= CANON_MAX, "returned %s" % (ret if ret >= 0 else err(-ret)))
    eq(read_n(p.s, ret), data[:ret], "slave read")
    nothing_more(p.s)


@probe("I10", "literal", "5", "After the slave has been opened and closed, a request returns EIO.")
def _():
    p = Pty()
    os.close(p.s)
    eq_err(lit(p.m, b"x"), errno.EIO, "return")


@probe("I11", "literal", "5", """With the slave on another discipline (N_NULL) a request returns
       EOPNOTSUPP; after returning the slave to N_TTY, insertion works.""")
def _():
    p = Pty()
    eq(setldisc(p.s, N_NULL), 0, "TIOCSETD N_NULL")
    eq_err(lit(p.m, b"x"), errno.EOPNOTSUPP, "return under N_NULL")
    eq(setldisc(p.s, N_TTY), 0, "TIOCSETD N_TTY")
    setmode(p.s, **RAW)
    eq(lit(p.m, b"z"), 1, "return under N_TTY")
    eq(read_n(p.s, 1), b"z", "slave read")


@probe("I12", "literal", "5,7,9", """Backpressure with O_NONBLOCK: while an accepted run waits behind
       a full read queue, a further request returns EAGAIN and inserts nothing.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    first = lit(p.m, b"W" * 10)
    check(first > 0, "first request returned %s" % err(-first))
    flags = fcntl.fcntl(p.m, fcntl.F_GETFL)
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    eq_err(lit(p.m, b"X" * 10), errno.EAGAIN, "second request")
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags)
    eq(read_n(p.s, CANON_MAX + first), b"f" * CANON_MAX + b"W" * first, "slave read")
    nothing_more(p.s)


@probe("I13", "literal", "5", """A blocking request waiting under backpressure sleeps
       interruptibly: a signal without SA_RESTART ends it with EINTR, and it inserts nothing.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    first = lit(p.m, b"W" * 10)
    check(first > 0, "first request returned %s" % err(-first))
    signal.signal(signal.SIGALRM, lambda s, f: None)  # CPython installs it without SA_RESTART
    signal.setitimer(signal.ITIMER_REAL, 0.3)
    started = time.monotonic()
    ret = lit(p.m, b"X" * 5)
    elapsed = time.monotonic() - started
    eq_err(ret, errno.EINTR, "interrupted request")
    check(elapsed >= 0.2, "request returned after %.3f s, before the signal" % elapsed)
    eq(read_n(p.s, CANON_MAX + first), b"f" * CANON_MAX + b"W" * first, "slave read")
    nothing_more(p.s)


@probe("I14", "literal", "5,8", """A canonical capacity refusal returns ENOSPC at once, also for a
       blocking caller (within 0.5 s).""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"b" * 4000)
    settle()
    started = time.monotonic()
    eq_err(lit(p.m, b"x" * 200), errno.ENOSPC, "return")
    check(time.monotonic() - started < 0.5, "refusal waited")


# ================================================================ canonical admission (decision 8)

@probe("C01", "literal", "8,13", """Exact fit: after a begun line of 100 ordinary bytes, a
       3995-byte insertion is accepted whole; the ordinary delimiter then commits a 4096-byte
       line holding begun line, insertion and delimiter.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"b" * 100)
    settle()
    data = pattern(CANON_MAX - 100)
    eq(lit(p.m, data), CANON_MAX - 100, "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"b" * 100 + data + b"\n", "line")


@probe("C02", "literal", "8", """Excess by one: after a begun line of 100 bytes a 3996-byte
       insertion returns ENOSPC and nothing of it reaches the line.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"b" * 100)
    settle()
    eq_err(lit(p.m, pattern(CANON_MAX - 99)), errno.ENOSPC, "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"b" * 100 + b"\n", "line")


@probe("C03", "literal", "8h", """Unread completed lines do not count (changed from the first
       suite): with 'line1\\n' unread and 'ab' begun, 4094 bytes are refused with ENOSPC and 4093
       (begun plus wire exactly 4095) are admitted at once; the reader gets 'line1\\n' and then
       'ab' + insertion + delimiter.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"line1\nab")
    settle()
    data = pattern(CANON_MAX - 2, 1)
    eq_err(lit(p.m, data + b"z"), errno.ENOSPC, "4094 bytes")
    admit(p, data, "4093 bytes")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"line1\n", "first line")
    eq(read_once(p.s, 8192), b"ab" + data + b"\n", "second line")


@probe("C04", "literal", "8", """Empty queue: 4096 bytes are refused with ENOSPC; 4095 are
       accepted and the delimiter still fits (a 4096-byte line).""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq_err(lit(p.m, pattern(CANON_MAX + 1)), errno.ENOSPC, "4096 bytes")
    data = pattern(CANON_MAX, 2)
    eq(lit(p.m, data), CANON_MAX, "4095 bytes")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data + b"\n", "line")


@probe("C05", "literal", "8,11", """Special bytes count once (no quoting bytes are counted): after
       10 begun bytes, 4085 bytes made only of special characters are accepted with ISIG,
       IEXTEN and IXON on, and arrive unchanged.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON, l=termios.ICANON | termios.ISIG | termios.IEXTEN)
    os.write(p.m, b"x" * 10)
    settle()
    data = (SPECIALS * 300)[:CANON_MAX - 10]
    eq(lit(p.m, data), len(data), "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"x" * 10 + data + b"\n", "line")
    check(p.can_write(), "slave output stopped")


@probe("C06", "literal", "8h", """A queue already holding 4096 bytes (a completed, stock-truncated
       line) and no begun line (changed from the first suite): one byte is admitted at once and
       waits; after the long line is read, the next ordinary LF commits the line 'y\\n'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"x" * 5000 + b"\n")
    settle()
    admit(p, b"y", "one byte while full")
    os.write(p.m, b"\n")
    eq(len(read_once(p.s, 8192)), 4096, "truncated line length")
    eq(read_once(p.s, 8192), b"y\n", "line")


@probe("C07", "literal", "8,13", """A framed paste image (bracketed-paste markers around two lines)
       is accepted whole in canonical mode and arrives byte for byte, with nothing added.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    data = b"\x1b[200~echo one\necho two\n\x1b[201~"
    eq(lit(p.m, data), len(data), "return")
    nothing_more(p.s, "a line before the delimiter")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data + b"\n", "line")


# ================================================================ held canonical runs (8h, 21)
#
# A run is held when it is admitted in canonical mode but the read queue lacks room for all of
# it. 39 lines of 105 bytes fill the queue (4095 bytes, no room); 40 lines of 100 bytes and the
# begun 'ab' leave room for 93 bytes. The state is the measurement ioctl's (pending, flip,
# read_queue).

@probe("W01", "literal", "8h,def1.2", """Boundary with completed input filling the queue: with 39
       unread 105-byte lines (4095 bytes) and nothing begun, 4096 bytes are refused with ENOSPC and
       4095 are admitted at once; the run waits whole while any line is unread, and the next
       ordinary LF then commits exactly the insertion (a 4096-byte line).""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    data = pattern(CANON_MAX, 13)
    eq_err(lit(p.m, data + b"z"), errno.ENOSPC, "4096 bytes")
    admit(p, data, "4095 bytes")
    os.write(p.m, b"\n")
    held_state(p, (CANON_MAX, CANON_MAX + 1, CANON_MAX), "waiting")
    for i, line in enumerate(lines[:-1]):
        eq(read_once(p.s), line, "line %d" % i)
    held_state(p, (CANON_MAX, CANON_MAX + 1, 105), "one line unread")
    eq(read_once(p.s), lines[-1], "last line")
    eq(read_once(p.s, 8192), data + b"\n", "inserted line")


@probe("W02", "literal", "8h,def1.2", """Boundary beside a long begun line: with 20 unread 100-byte
       lines and 1000 ordinary bytes begun, 3096 bytes are refused with ENOSPC and 3095 are
       admitted at once; the run waits whole until the last line is read (after 19 lines part of
       it would fit), and the line is the begun bytes + insertion + LF.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 20, 100)
    begin(p, b"b" * 1000)
    data = pattern(CANON_MAX - 1000, 14)
    eq_err(lit(p.m, data + b"z"), errno.ENOSPC, "3096 bytes")
    admit(p, data, "3095 bytes")
    held_state(p, (3095, 3095, 3000), "waiting")
    for i, line in enumerate(lines[:-1]):
        eq(read_once(p.s), line, "line %d" % i)
    held_state(p, (3095, 3095, 1100), "one line unread")
    eq(read_once(p.s), lines[-1], "last line")
    wait_state(p, (0, 0, CANON_MAX))
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"b" * 1000 + data + b"\n", "line")


@probe("W03", "literal", "8h,def1.2", """A full begun line is refused: after 4094 ordinary bytes
       begun, one byte is admitted and a further byte (begun line now 4095) is refused with
       ENOSPC; after 5000 ordinary bytes begun (a stock-truncated line) one byte is refused with
       ENOSPC. The lines read are 4094 'x' + the inserted byte + LF, then 4095 'y' + LF.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    begin(p, b"x" * (CANON_MAX - 1))
    admit(p, b"L", "beside a 4094-byte begun line")
    eq_err(lit(p.m, b"M"), errno.ENOSPC, "beside a 4095-byte begun line")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"x" * (CANON_MAX - 1) + b"L\n", "first line")
    begin(p, b"y" * 5000)
    eq_err(lit(p.m, b"N"), errno.ENOSPC, "beside a stock-truncated begun line")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"y" * CANON_MAX + b"\n", "second line")


@probe("W04", "literal", "8h,def1.2,26", """Whole insertion: with 40 unread 100-byte lines and 'ab'
       begun, a 200-byte run is admitted and waits; after one line is read (room for 193 bytes)
       none of it has been stored; after the second it is stored whole; the line is 'ab' +
       insertion + LF.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    data = pattern(200, 15)
    admit(p, data)
    held_state(p, (200, 200, 4002), "waiting")
    eq(read_once(p.s), lines[0], "line 0")
    held_state(p, (200, 200, 3902), "room for 193 bytes")
    eq(read_once(p.s), lines[1], "line 1")
    wait_state(p, (0, 0, 4002))
    for i, line in enumerate(lines[2:], 2):
        eq(read_once(p.s), line, "line %d" % i)
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"ab" + data + b"\n", "line")


@probe("W05", "literal", "10,8h,def1.3", """Ordinary input written while a canonical run waits
       queues behind it: with 40 unread 100-byte lines, 'ab' begun and a waiting 200-byte run,
       ordinary 'cd DEL LF next LF' completes no line while the run waits (FIONREAD stays 4000);
       the reader gets the 40 lines, 'ab' + run + 'c\\n', then 'next\\n'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    data = pattern(200, 16)
    admit(p, data)
    os.write(p.m, b"cd\x7f\nnext\n")
    held_state(p, (200, 209, 4002), "waiting")
    eq(inq(p.s), 4000, "FIONREAD while waiting")
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    eq(read_once(p.s, 8192), b"ab" + data + b"c\n", "line with the run")
    eq(read_once(p.s), b"next\n", "next line")
    nothing_more(p.s)


@probe("W06", "literal", "7,10,8h", """Earlier ordinary input not yet processed still blocks
       canonical admission: with 39 unread 105-byte lines and an ordinary 'E' waiting behind
       them, O_NONBLOCK returns EAGAIN; a blocking 50-byte request waits and is admitted once a
       line is read and 'E' processed; the line is 'E' + insertion + LF.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    os.write(p.m, b"E")
    held_state(p, (0, 1, CANON_MAX), "ordinary byte waiting")
    flags = fcntl.fcntl(p.m, fcntl.F_GETFL)
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    eq_err(lit(p.m, b"L"), errno.EAGAIN, "nonblocking request")
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags)
    data = pattern(50, 17)
    sender = Sender(p.m, data)
    check(blocked(sender), "blocking request did not wait")
    eq(read_once(p.s), lines[0], "line 0")
    eq(finished(sender), 50, "blocking request")
    for i, line in enumerate(lines[1:], 1):
        eq(read_once(p.s), line, "line %d" % i)
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"E" + data + b"\n", "line")


@probe("W07", "literal", "21,7,8h", """No progress: with 39 unread 105-byte lines and a reader that
       does not read, a 100-byte run is admitted at once and waits; a further request returns
       EAGAIN with O_NONBLOCK and is still waiting after 1 s when blocking, and the state does not
       change. When the reader reads, nothing has been lost: the lines, then both runs in one
       line with the delimiter.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    first = pattern(100, 18)
    admit(p, first)
    held_state(p, (100, 100, CANON_MAX), "waiting")
    flags = fcntl.fcntl(p.m, fcntl.F_GETFL)
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    eq_err(lit(p.m, b"X"), errno.EAGAIN, "nonblocking request")
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags)
    second = pattern(50, 19)
    sender = Sender(p.m, second)
    check(blocked(sender, 1.0), "blocking request did not wait")
    eq(lit_state(p.m), (100, 100, CANON_MAX), "state after 1 s")
    eq(inq(p.s), CANON_MAX, "FIONREAD")
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    eq(finished(sender), 50, "blocking request")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), first + second + b"\n", "line")


@probe("W08", "literal", "18,def1.4", """Input flush on the slave (TCIFLUSH) while a canonical run
       waits behind 39 unread lines and a second request blocks: the lines and the run are
       discarded, the blocked request is admitted, and its bytes are then the only input.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    canon_lines(p, 39, 105)
    admit(p, b"W" * 100)
    sender = Sender(p.m, b"X" * 5)
    check(blocked(sender), "second request did not wait")
    termios.tcflush(p.s, termios.TCIFLUSH)
    eq(finished(sender), 5, "woken request")
    eq(inq(p.s), 0, "FIONREAD after the flush")
    os.write(p.m, b"\n")
    eq(read_once(p.s), b"XXXXX\n", "line")
    nothing_more(p.s)


@probe("W09", "literal", "18,def1.4", """Output flush on the master (TCOFLUSH, which flushes the
       slave's pending input) while a canonical run waits and a second request blocks: the run is
       discarded, the read queue keeps its 40 lines and the begun 'ab', and the woken request is
       admitted; the line after the 40 is 'abXXXXX\\n'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    admit(p, b"W" * 200)
    sender = Sender(p.m, b"X" * 5)
    check(blocked(sender), "second request did not wait")
    termios.tcflush(p.m, termios.TCOFLUSH)
    eq(finished(sender), 5, "woken request")
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    os.write(p.m, b"\n")
    eq(read_once(p.s), b"abXXXXX\n", "line")
    nothing_more(p.s)


@probe("W10", "literal", "5,18,def1.4", """Hangup of the slave (TIOCVHANGUP) while a canonical run
       waits and a second request blocks: the blocked request returns EIO, a new request returns
       EIO, and after the slave is reopened neither the lines nor the run are delivered; new
       insertion works again.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    canon_lines(p, 39, 105)
    admit(p, b"W" * 100)
    sender = Sender(p.m, b"X" * 5)
    check(blocked(sender), "second request did not wait")
    vhangup(p.path)
    eq_err(finished(sender), errno.EIO, "blocked request")
    eq_err(lit(p.m, b"Y"), errno.EIO, "request after hangup")
    os.close(p.s)
    s2 = os.open(p.path, os.O_RDWR | os.O_NOCTTY)
    setmode(s2, **RAW)
    settle()
    nothing_more(s2, "cancelled input after reopening")
    eq(lit(p.m, b"Y"), 1, "request after reopening")
    eq(read_n(s2, 1), b"Y", "slave read")
    nothing_more(s2)


@probe("W11", "literal", "18,def1.4", """Closing the master while a canonical run waits hangs up the
       slave: its reads never return the run, and end in end of file or EIO; no kernel warning
       follows (checked at the end of the run).""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    canon_lines(p, 39, 105)
    admit(p, b"W" * 100)
    os.close(p.m)
    settle()
    try:
        data = drain(p.s)
        check(b"W" not in data, "cancelled run delivered after master close")
    except OSError as e:
        eq(e.errno, errno.EIO, "read after master close")


@probe("W12", "literal", "11,15,17,18,def1.4", """Settings switched on while a canonical run of
       control characters waits (admitted under ICANON alone, behind 40 unread lines and 'ab'):
       ISIG, IEXTEN, every echo flag, IXON, IXANY, ISTRIP, IUCLC, PARMRK, ICRNL, VEOL 'A' and
       VEOL2 0xff. The run arrives unchanged in the line 'ab' + run + LF, only the ordinary LF is
       echoed, and output is not stopped.""")
def _():
    p = Pty()
    setmode(p.s, l=termios.ICANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    admit(p, HELD_CONTROLS)
    held_state(p, (len(HELD_CONTROLS), len(HELD_CONTROLS), 4002), "waiting")
    setmode(p.s, i=termios.IXON | termios.IXANY | termios.ISTRIP | termios.IUCLC | termios.PARMRK
            | termios.ICRNL, l=termios.ICANON | termios.ISIG | termios.IEXTEN | ECHOES,
            cc={termios.VEOL: ord("A"), termios.VEOL2: 0xFF})
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"ab" + HELD_CONTROLS + b"\n", "line")
    eq(drain(p.m), b"\n", "echo")
    check(p.can_write(), "slave output stopped")


@probe("W13", "literal", "17,18,def1.4", """Settings switched off while a canonical run of control
       characters waits (admitted under ISIG, IEXTEN and IXON, behind 40 unread lines and 'ab'):
       with ICANON alone left, the run arrives unchanged in the line 'ab' + run + LF, and output
       is not stopped.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON, l=termios.ICANON | termios.ISIG | termios.IEXTEN)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    admit(p, HELD_CONTROLS)
    held_state(p, (len(HELD_CONTROLS), len(HELD_CONTROLS), 4002), "waiting")
    setmode(p.s, l=termios.ICANON)
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), b"ab" + HELD_CONTROLS + b"\n", "line")
    check(p.can_write(), "slave output stopped")


@probe("W14", "literal", "18,def1.4", """ICANON on to off while a canonical run waits behind 40
       unread lines and 'ab': the run is released through the noncanonical path; the reader gets
       the lines, 'ab' and the run, in order, and nothing else.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    data = pattern(200, 20)
    admit(p, data)
    held_state(p, (200, 200, 4002), "waiting")
    setmode(p.s, **RAW)
    eq(read_n(p.s, 4202), b"".join(lines) + b"ab" + data, "drained")
    nothing_more(p.s)


@probe("W15", "literal", "18,20,def1.4", """ICANON off and on again while a canonical run waits
       behind 39 unread lines that fill the queue, with no read in between: the stock push makes
       the lines readable as one read; the run is then stored as canonical data with no
       synthesized delimiter (nothing readable, FIONREAD 0) until an ordinary LF commits it.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    data = pattern(200, 21)
    admit(p, data)
    held_state(p, (200, 200, CANON_MAX), "waiting")
    setmode(p.s, **RAW)
    setmode(p.s, **CANON)
    eq(read_once(p.s, 8192), b"".join(lines), "pushed input")
    wait_state(p, (0, 0, 200))
    nothing_more(p.s, "a line before the delimiter")
    eq(inq(p.s), 0, "FIONREAD")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data + b"\n", "line")


@probe("W16", "literal", "18,19,20,def1.4", """ICANON off while a canonical run waits behind 39
       unread lines, then 50 bytes read: exactly 50 run bytes are released through the
       noncanonical path, the 50th a NUL; ICANON on again: the pushed read ends with that NUL
       (not an EOF marker); the remaining 150 bytes become canonical data that the next ordinary
       LF commits.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    data = pattern(200, 22)
    data = data[:49] + b"\x00" + data[50:]
    admit(p, data)
    held_state(p, (200, 200, CANON_MAX), "waiting")
    setmode(p.s, **RAW)
    eq(os.read(p.s, 50), lines[0][:50], "first read")
    wait_state(p, (150, 150, CANON_MAX))
    setmode(p.s, **CANON)
    eq(read_once(p.s, 8192), b"".join(lines)[50:] + data[:50], "pushed input")
    wait_state(p, (0, 0, 150))
    nothing_more(p.s, "a line before the delimiter")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data[50:] + b"\n", "line")


@probe("W17", "literal", "18,19,def1.4", """EXTPROC set (ICANON staying on) while a canonical run of
       VEOF and ^C bytes waits behind 40 unread lines and 'ab': reads become noncanonical and
       deliver the lines, 'ab' and the run unchanged, with no end of file and no flush.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"ab")
    data = b"a\x04b\x03" * 50
    admit(p, data)
    held_state(p, (200, 200, 4002), "waiting")
    lflag(p.s, termios.ICANON | EXTPROC | termios.ISIG | termios.IEXTEN)
    eq(read_n(p.s, 4202), b"".join(lines) + b"ab" + data, "drained")
    nothing_more(p.s)


@probe("W18", "literal", "18,20,def1.4", """EXTPROC set and cleared again (ICANON staying on) while a
       canonical run waits behind 39 unread lines that fill the queue, with no read in between:
       the stock push makes the lines readable as one read; the run is then stored as canonical
       data with no synthesized delimiter until an ordinary LF commits it.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    data = pattern(200, 23)
    admit(p, data)
    held_state(p, (200, 200, CANON_MAX), "waiting")
    lflag(p.s, termios.ICANON | EXTPROC | termios.ISIG | termios.IEXTEN)
    lflag(p.s, termios.ICANON | termios.ISIG | termios.IEXTEN)
    eq(read_once(p.s, 8192), b"".join(lines), "pushed input")
    wait_state(p, (0, 0, 200))
    nothing_more(p.s, "a line before the delimiter")
    eq(inq(p.s), 0, "FIONREAD")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data + b"\n", "line")


@probe("W19", "literal", "18,def1.4", """A discipline change of the slave (to N_NULL) while a
       canonical run waits returns EBUSY and leaves N_TTY; the run is delivered intact once the
       lines are read; afterwards the change succeeds.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 39, 105)
    admit(p, b"W" * 5)
    eq(setldisc(p.s, N_NULL), -errno.EBUSY, "TIOCSETD while waiting")
    eq(getldisc(p.s), N_TTY, "discipline")
    os.write(p.m, b"\n")
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    eq(read_once(p.s), b"WWWWW\n", "line")
    settle()
    eq(setldisc(p.s, N_NULL), 0, "TIOCSETD after delivery")
    eq(setldisc(p.s, N_TTY), 0, "TIOCSETD back to N_TTY")


@probe("W20", "literal", "12,def1.3", """Flow-control lookahead skips a waiting canonical run: under
       IXON, a literal ^S waiting behind 39 unread lines leaves output running; an ordinary ^S
       queued behind it stops output early (stock lookahead); after the lines the reader gets
       '^S' + 'x\\n', and output stays stopped until an ordinary ^Q.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON, l=termios.ICANON | termios.ISIG | termios.IEXTEN)
    lines = canon_lines(p, 39, 105)
    admit(p, b"\x13")
    settle()
    check(p.can_write(), "waiting literal ^S stopped output")
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "ordinary ^S behind the run did not stop output")
    os.write(p.m, b"x\n")
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    eq(read_once(p.s), b"\x13x\n", "line")
    check(not p.can_write(), "output restarted without ^Q")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "ordinary ^Q did not restart output")


@probe("W21", "literal", "15,18,def1.3", """An ordinary ^C (ISIG, no NOFLSH) written while a
       canonical run waits takes effect only after the run is stored: with 40 unread 100-byte
       lines and 95 bytes begun, a 4000-byte run waits until every line is read; the ^C then
       flushes the begun line with the run, and the next line is 'z\\n'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    lines = canon_lines(p, 40, 100)
    begin(p, b"b" * 95)
    admit(p, pattern(4000, 24))
    os.write(p.m, b"\x03z\n")
    held_state(p, (4000, 4003, CANON_MAX), "waiting")
    for i, line in enumerate(lines):
        eq(read_once(p.s), line, "line %d" % i)
    eq(read_once(p.s), b"z\n", "line after the flush")
    nothing_more(p.s)


# ================================================================ noncanonical admission (4, 9)

@probe("N01", "literal", "7,9", """Full noncanonical read queue: a 100-byte request is accepted
       (positive count) into the waiting queue; the read queue stays at 4095; a second request
       with O_NONBLOCK returns EAGAIN; after the reader drains, the run arrives and the second
       request is accepted.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    data = pattern(100, 3)
    first = lit(p.m, data)
    check(0 < first <= 100, "returned %s" % (first if first >= 0 else err(-first)))
    settle()
    eq(inq(p.s), CANON_MAX, "read queue while waiting")
    flags = fcntl.fcntl(p.m, fcntl.F_GETFL)
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    eq_err(lit(p.m, b"Y"), errno.EAGAIN, "second request while waiting")
    eq(read_n(p.s, CANON_MAX + first), b"f" * CANON_MAX + data[:first], "drained")
    settle()
    eq(lit(p.m, b"Y"), 1, "second request after draining")
    eq(read_n(p.s, 1), b"Y", "second run")


@probe("N02", "literal", "4,9", """Continuation from positive prefixes: a 6000-byte paste sent by
       the decision-22 sender (every return positive and at most 4095) reaches a concurrent
       reader complete and in order.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    data = pattern(6000, 4)
    got = bytearray()
    reader = threading.Thread(target=lambda: got.extend(read_n(p.s, 6000, 10.0)), daemon=True)
    reader.start()
    offset = 0
    while offset < len(data):
        ret = lit(p.m, data[offset:offset + REQUEST_MAX])
        check(0 < ret <= CANON_MAX, "returned %s at offset %d" % (ret if ret >= 0 else err(-ret), offset))
        offset += ret
    reader.join(10.0)
    eq(bytes(got), data, "reader")


@probe("N03", "literal", "5,9", """A blocking request behind an outstanding run sleeps (still blocked
       after 0.3 s) and is accepted once the reader drains the queue; order is preserved.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    first = lit(p.m, b"W" * 10)
    check(first > 0, "first request returned %s" % err(-first))
    sender = Sender(p.m, b"Y" * 10)
    check(blocked(sender), "second request did not wait")
    eq(read_n(p.s, CANON_MAX + first), b"f" * CANON_MAX + b"W" * first, "drained")
    second = finished(sender)
    check(0 < second <= 10, "second request returned %s" % second)
    eq(read_n(p.s, second), b"Y" * second, "second run")


@probe("N04", "literal", "9", """Resumed processing: with the queue full and a 300-byte run
       waiting, reading 100 bytes lets 100 run bytes in (queue back at 4095); draining delivers
       the rest in order.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    data = pattern(300, 5)
    first = lit(p.m, data)
    check(first == 300, "returned %s (this probe needs the whole 300-byte run)" % first)
    eq(read_n(p.s, 100), b"f" * 100, "first read")
    wait_inq(p.s, CANON_MAX)
    eq(read_n(p.s, CANON_MAX - 100 + 300), b"f" * (CANON_MAX - 100) + data, "rest")


# ================================================================ processing (decisions 11-16)

@probe("P01", "literal", "11,12,13,15,16", """All 256 byte values in canonical mode under hostile
       settings (ISTRIP IUCLC ICRNL INLCR IGNCR PARMRK INPCK IXON IXANY IUTF8; ISIG IEXTEN and all
       echo flags; OPOST ONLCR; VEOL and VEOL2 remapped) are stored once and unchanged; an ordinary
       VEOF commits them; nothing is echoed; output is not stopped.""")
def _():
    p = Pty()
    setmode(p.s, i=HOSTILE_IFLAG, o=termios.OPOST | termios.ONLCR,
            l=termios.ICANON | termios.ISIG | termios.IEXTEN | ECHOES,
            cc={termios.VEOL: ord("E"), termios.VEOL2: 0xFF})
    eq(lit(p.m, ALL_BYTES), 256, "return")
    os.write(p.m, b"\x04")
    eq(read_once(p.s, 8192), ALL_BYTES, "line")
    eq(drain(p.m), b"", "echo")
    check(p.can_write(), "slave output stopped")


@probe("P02", "literal", "11,12,15,16", """All 256 byte values in noncanonical mode under the same
       hostile input flags, ISIG IEXTEN and echo are read back once and unchanged (no PARMRK
       doubling of 0xff, no stripping or mapping); nothing is echoed.""")
def _():
    p = Pty()
    setmode(p.s, i=HOSTILE_IFLAG, o=termios.OPOST | termios.ONLCR,
            l=termios.ISIG | termios.IEXTEN | ECHOES)
    send_all(p.m, ALL_BYTES)
    eq(read_n(p.s, 256), ALL_BYTES, "slave read")
    nothing_more(p.s)
    eq(drain(p.m), b"", "echo")
    check(p.can_write(), "slave output stopped")


@probe("P03", "literal", "11,16", "All 256 byte values in raw mode are read back unchanged.")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    send_all(p.m, ALL_BYTES)
    eq(read_n(p.s, 256), ALL_BYTES, "slave read")
    nothing_more(p.s)


@probe("P04", "literal", "12", """IXANY restart is bypassed: after an ordinary ^S stops output, a
       literal 'abc' leaves it stopped; an ordinary ^Q restarts it; the reader gets 'abc'.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON | termios.IXANY)
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "ordinary ^S did not stop output")
    eq(lit(p.m, b"abc"), 3, "return")
    settle()
    check(not p.can_write(), "literal input restarted output")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "ordinary ^Q did not restart output")
    eq(read_n(p.s, 3), b"abc", "slave read")
    nothing_more(p.s)


@probe("P05", "literal", "12", """Literal ^S and ^Q do not act as flow control under IXON: literal
       ^S leaves output running, ordinary ^S stops it, literal ^Q leaves it stopped, ordinary ^Q
       restarts it; the reader gets the two literal bytes only.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON)
    eq(lit(p.m, b"\x13"), 1, "literal ^S")
    settle()
    check(p.can_write(), "literal ^S stopped output")
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "ordinary ^S did not stop output")
    eq(lit(p.m, b"\x11"), 1, "literal ^Q")
    settle()
    check(not p.can_write(), "literal ^Q restarted output")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "ordinary ^Q did not restart output")
    eq(read_n(p.s, 2), b"\x13\x11", "slave read")
    nothing_more(p.s)


@probe("P06", "literal", "12", """Flow-control lookahead skips literal bytes: with the queue full,
       a waiting literal ^S leaves output running; an ordinary ^S queued behind it stops output
       early (stock lookahead); after draining, the reader gets the literal ^S only, output stays
       stopped until an ordinary ^Q.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON)
    fill(p)
    eq(lit(p.m, b"\x13"), 1, "literal ^S")
    settle()
    check(p.can_write(), "waiting literal ^S stopped output")
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "waiting ordinary ^S did not stop output")
    eq(read_n(p.s, CANON_MAX + 1), b"f" * CANON_MAX + b"\x13", "drained")
    nothing_more(p.s)
    check(not p.can_write(), "output restarted without ^Q")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "ordinary ^Q did not restart output")


@probe("P07", "literal", "12", """Lookahead accounting after a literal run: with the queue full, a
       waiting literal 'abc' and an ordinary 'x' behind it are delivered as 'abcx'; an ordinary ^S
       sent afterwards then stops output (it is not mistaken for an already-examined byte).""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON)
    fill(p)
    eq(lit(p.m, b"abc"), 3, "return")
    os.write(p.m, b"x")
    settle()
    eq(read_n(p.s, CANON_MAX + 4), b"f" * CANON_MAX + b"abcx", "drained")
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "ordinary ^S after the run did not stop output")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "ordinary ^Q did not restart output")


@probe("P08", "literal", "13", """Canonical: LF, CR, VEOF, VEOL, VEOL2 and NUL inserted literally
       are data: no line becomes readable and FIONREAD stays 0; the next ordinary LF commits one
       line holding all of them.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.ICRNL, l=termios.ICANON | termios.ISIG | termios.IEXTEN,
            cc={termios.VEOL: 0x01, termios.VEOL2: 0x02})
    data = b"a\nb\rc\x04d\x00e\x01f\x02g"
    eq(lit(p.m, data), len(data), "return")
    nothing_more(p.s, "a line before the delimiter")
    eq(inq(p.s), 0, "FIONREAD")
    os.write(p.m, b"\n")
    eq(read_once(p.s), data + b"\n", "line")


@probe("P09", "literal", "14", """A pending ordinary VLNEXT survives literal input and quotes the next
       ordinary byte: ^V, literal 'x', ordinary ^C (ISIG) gives the line 'x^C' without a flush.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"\x16")
    settle()
    eq(lit(p.m, b"x"), 1, "return")
    os.write(p.m, b"\x03\n")
    eq(read_once(p.s), b"x\x03\n", "line")


@probe("P10", "literal", "14", """A literal ^V does not establish a quote: ordinary 'ab', literal ^V,
       ordinary DEL erases the ^V; the line is 'ab'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"ab")
    settle()
    eq(lit(p.m, b"\x16"), 1, "return")
    os.write(p.m, b"\x7f\n")
    eq(read_once(p.s), b"ab\n", "line")


@probe("P11", "literal", "14", """Literal input does not consume a pending quote: ordinary ^V,
       literal DEL, ordinary DEL (quoted) gives the line DEL DEL.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"\x16")
    settle()
    eq(lit(p.m, b"\x7f"), 1, "return")
    os.write(p.m, b"\x7f\n")
    eq(read_once(p.s), b"\x7f\x7f\n", "line")


@probe("P12", "literal", "14", """Ordinary termios reset still clears a pending quote: ordinary ^V,
       literal 'y', ICANON off and on (the stock push makes 'y' readable), ordinary DEL is not
       quoted; the reads are 'y' then 'z\\n'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"\x16")
    settle()
    eq(lit(p.m, b"y"), 1, "return")
    settle()
    lflag(p.s, termios.ISIG | termios.IEXTEN)
    lflag(p.s, termios.ICANON | termios.ISIG | termios.IEXTEN)
    os.write(p.m, b"\x7fz\n")
    eq(read_once(p.s), b"y", "pushed line")
    eq(read_once(p.s), b"z\n", "next line")


@probe("P13", "literal", "15", """No echo on insertion: with ECHO ECHOE ECHOK ECHONL ECHOCTL ECHOKE
       and OPOST ONLCR, literal 'ab^A\\nDEL' produces no output; a following ordinary 'Z' is
       echoed alone.""")
def _():
    p = Pty()
    setmode(p.s, o=termios.OPOST | termios.ONLCR,
            l=termios.ICANON | termios.ISIG | termios.IEXTEN | ECHOES)
    eq(lit(p.m, b"ab\x01\n\x7f"), 5, "return")
    os.write(p.m, b"Z")
    settle()
    eq(drain(p.m), b"Z", "echo")


@probe("P14", "literal", "15", """ECHONL without ECHO: a literal LF is not echoed; the ordinary
       delimiter is echoed as CR LF; the line holds both LFs.""")
def _():
    p = Pty()
    setmode(p.s, o=termios.OPOST | termios.ONLCR, l=termios.ICANON | termios.ECHONL)
    eq(lit(p.m, b"\n"), 1, "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s), b"\n\n", "line")
    eq(drain(p.m), b"\r\n", "echo")


@probe("P15", "literal", "15", """Later ordinary editing has its ordinary effects on literal bytes:
       after literal 'abc', ordinary DEL echoes BS SP BS and erases 'c'; ordinary ^R reprints
       '^R CR LF ab'; the line is 'ab'.""")
def _():
    p = Pty()
    setmode(p.s, o=termios.OPOST | termios.ONLCR,
            l=termios.ICANON | termios.IEXTEN | termios.ECHO | termios.ECHOE | termios.ECHOCTL)
    eq(lit(p.m, b"abc"), 3, "return")
    os.write(p.m, b"\x7f\x12\n")
    eq(read_once(p.s), b"ab\n", "line")
    eq(drain(p.m), b"\x08 \x08^R\r\nab\r\n", "echo")


@probe("P16", "literal", "15", "Ordinary kill (^U) after literal 'abc' discards it; the line is 'z'.")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq(lit(p.m, b"abc"), 3, "return")
    os.write(p.m, b"\x15z\n")
    eq(read_once(p.s), b"z\n", "line")


@probe("P17", "literal", "11,18", """Literal ^C, ^\\ and ^Z raise no signal and flush nothing, while
       an ordinary ^C after them does both: a session leader reading the slave gets the line
       '^C^\\^Z' with no signal, then SIGINT for the ordinary ^C, which also flushes 'abc'.""")
def _():
    p = Pty()
    session = Session(p.path)
    try:
        setmode(p.s, **CANON)
        eq(lit(p.m, b"\x03\x1c\x1a"), 3, "return")
        os.write(p.m, b"\n")
        session.send("read")
        eq(session.event(), "data " + b"\x03\x1c\x1a\n".hex(), "line read by the session leader")
        eq(session.events_now(), [], "signals after literal input")
        eq(lit(p.m, b"abc"), 3, "second return")
        os.write(p.m, b"\x03")
        eq(session.event(), "sig %d" % signal.SIGINT, "ordinary ^C")
        os.write(p.m, b"z\n")
        eq(read_once(p.s), b"z\n", "line after the flush")
    finally:
        session.exit()


# ================================================================ settings transitions (17, 18, 20)

def waiting_run(p, data, mode=RAW):
    """Leave data accepted but unprocessed behind a full noncanonical queue of 4095 'f'.

    Requires the whole short run to be accepted, the completion that probe E06 checks.
    """
    setmode(p.s, **mode)
    fill(p)
    eq(lit(p.m, data), len(data), "insertion behind the full queue")
    settle()
    eq(inq(p.s), CANON_MAX, "read queue while the run waits")


CONTROLS = b"\x03\x1c\x1a\x16\x13\x11\x0f\x12\x17\x15\x7f\x04"
HELD_CONTROLS = (CONTROLS + b"\xff\xc1Ab\r\n") * 6  # 108 bytes, more than 93 bytes of room


@probe("T01", "literal", "17,18", """ISIG, IEXTEN and IXON switched on while a run of control
       characters waits: draining delivers it unchanged, with no flush and output not stopped.""")
def _():
    p = Pty()
    waiting_run(p, CONTROLS)
    setmode(p.s, i=termios.IXON, l=termios.ISIG | termios.IEXTEN)
    eq(read_n(p.s, CANON_MAX + len(CONTROLS)), b"f" * CANON_MAX + CONTROLS, "drained")
    check(p.can_write(), "slave output stopped")


@probe("T02", "literal", "17,18", """As T01 with split input: 5 run bytes are processed before the
       switch, the rest after; everything arrives unchanged.""")
def _():
    p = Pty()
    waiting_run(p, CONTROLS)
    eq(read_n(p.s, 5), b"fffff", "first read")
    wait_inq(p.s, CANON_MAX)
    setmode(p.s, i=termios.IXON, l=termios.ISIG | termios.IEXTEN)
    eq(read_n(p.s, CANON_MAX - 5 + len(CONTROLS)), b"f" * (CANON_MAX - 5) + CONTROLS, "rest")
    check(p.can_write(), "slave output stopped")


@probe("T03", "literal", "17,18", """ISIG, IEXTEN and IXON switched off while the run waits (it was
       accepted with them on): it arrives unchanged.""")
def _():
    p = Pty()
    waiting_run(p, CONTROLS, mode=dict(i=termios.IXON, o=0, l=termios.ISIG | termios.IEXTEN))
    setmode(p.s, **RAW)
    eq(read_n(p.s, CANON_MAX + len(CONTROLS)), b"f" * CANON_MAX + CONTROLS, "drained")


@probe("T04", "literal", "18,20", """ICANON off to on with the run wholly waiting: the stock push makes
       the 4095 processed bytes readable as one read; the run then becomes canonical data with no
       synthesized delimiter (nothing readable, FIONREAD 0) until an ordinary LF commits it.""")
def _():
    p = Pty()
    data = b"p\nq\x04r\x00s"
    waiting_run(p, data)
    setmode(p.s, **CANON)
    eq(read_once(p.s, 8192), b"f" * CANON_MAX, "pushed input")
    settle()
    nothing_more(p.s, "a line before the delimiter")
    eq(inq(p.s), 0, "FIONREAD")
    os.write(p.m, b"\n")
    eq(read_once(p.s), data + b"\n", "line")


@probe("T05", "literal", "18,19,20", """ICANON off to on with split input whose last processed byte
       is a literal NUL: the pushed read ends with that NUL (it is not treated as an EOF marker);
       the rest of the run becomes canonical data committed by the next ordinary LF.""")
def _():
    p = Pty()
    data = pattern(100, 6)
    data = data[:9] + b"\x00" + data[10:]
    waiting_run(p, data)
    eq(read_n(p.s, 10), b"f" * 10, "first read")
    wait_inq(p.s, CANON_MAX)
    setmode(p.s, **CANON)
    eq(read_once(p.s, 8192), b"f" * (CANON_MAX - 10) + data[:10], "pushed input")
    settle()
    nothing_more(p.s, "a line before the delimiter")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data[10:] + b"\n", "line")


@probe("T06", "literal", "18", """ICANON on and then off again while the run still waits: the run is
       published for ordinary noncanonical reads; everything arrives in order.""")
def _():
    p = Pty()
    data = pattern(100, 7)
    waiting_run(p, data)
    setmode(p.s, **CANON)
    settle()
    setmode(p.s, **RAW)
    eq(read_n(p.s, CANON_MAX + 100), b"f" * CANON_MAX + data, "drained")


@probe("T07", "literal", "18", """ICANON on and then off with split input: part of the run is in the
       pushed input, part in the begun canonical line, part still waiting when ICANON goes off;
       everything arrives in order.""")
def _():
    p = Pty()
    data = pattern(100, 8)
    waiting_run(p, data)
    eq(read_n(p.s, 10), b"f" * 10, "first read")
    wait_inq(p.s, CANON_MAX)
    setmode(p.s, **CANON)
    eq(os.read(p.s, 50), b"f" * 50, "partial canonical read")
    settle()
    setmode(p.s, **RAW)
    eq(read_n(p.s, CANON_MAX - 60 + 100), b"f" * (CANON_MAX - 60) + data, "drained")


@probe("T08", "literal", "18,19", """EXTPROC (with ICANON) set while the run waits: draining delivers
       it unchanged, including its VEOF and ^C bytes.""")
def _():
    p = Pty()
    data = b"a\x04b\x03"
    waiting_run(p, data)
    lflag(p.s, termios.ICANON | EXTPROC | termios.ISIG | termios.IEXTEN)
    eq(read_n(p.s, CANON_MAX + len(data)), b"f" * CANON_MAX + data, "drained")


@probe("T09", "literal", "18", """EXTPROC cleared (ICANON staying on) while the run waits: the stock
       push makes the processed input readable; the run becomes canonical data committed by the
       next ordinary LF.""")
def _():
    p = Pty()
    data = b"u\x04v\nw"
    waiting_run(p, data)
    lflag(p.s, termios.ICANON | EXTPROC)
    settle()
    lflag(p.s, termios.ICANON)
    eq(read_once(p.s, 8192), b"f" * CANON_MAX, "pushed input")
    settle()
    nothing_more(p.s, "a line before the delimiter")
    os.write(p.m, b"\n")
    eq(read_once(p.s), data + b"\n", "line")


@probe("T10", "literal", "20", """A waiting suffix of up to 4095 bytes survives ICANON off to on: it
       waits for the pushed input to be read, is then stored whole without needing a delimiter
       first, and the next ordinary LF commits it (no canonical overflow discard).""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    data = pattern(CANON_MAX, 9)
    accepted = lit(p.m, data)
    check(0 < accepted <= CANON_MAX, "returned %s" % accepted)
    settle()
    setmode(p.s, **CANON)
    eq(read_once(p.s, 8192), b"f" * CANON_MAX, "pushed input")
    settle()
    nothing_more(p.s, "a line before the delimiter")
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data[:accepted] + b"\n", "line")


# ================================================================ read boundaries (13, 19)

@probe("R01", "literal", "13", "Canonical: a literal VEOF at line start is data: the line is '^D\\n'.")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq(lit(p.m, b"\x04"), 1, "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s), b"\x04\n", "line")


@probe("R02", "literal", "13", "Canonical: a literal NUL at line start is data: the line is 'NUL\\n'.")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq(lit(p.m, b"\x00"), 1, "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s), b"\x00\n", "line")


@probe("R03", "literal", "13", """Canonical: literal 'abc^D' then an ordinary VEOF: the read returns
       'abc^D' and no end-of-file follows.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq(lit(p.m, b"abc\x04"), 4, "return")
    os.write(p.m, b"\x04")
    eq(read_once(p.s), b"abc\x04", "line")
    nothing_more(p.s, "an end-of-file or more input")


@probe("R04", "literal", "19", """EXTPROC with ICANON: a lone literal VEOF is returned as a one-byte
       read, not as end of file.""")
def _():
    p = Pty()
    setmode(p.s, l=termios.ICANON | EXTPROC)
    eq(lit(p.m, b"\x04"), 1, "return")
    eq(read_once(p.s), b"\x04", "read")


@probe("R05", "literal", "19", """The synthetic canonical push keeps a literal NUL: literal 'ab NUL'
       processed in noncanonical mode, then ICANON on: FIONREAD is 3 and the read is 'ab NUL'.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    eq(lit(p.m, b"ab\x00"), 3, "return")
    wait_inq(p.s, 3)
    setmode(p.s, **CANON)
    eq(inq(p.s), 3, "FIONREAD")
    eq(read_once(p.s), b"ab\x00", "read")


@probe("R06", "literal", "19", """A literal NUL at a read boundary after the push is not skipped as
       an EOF marker: reading 3 bytes gives 'abc', the next read gives the NUL.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    eq(lit(p.m, b"abc\x00"), 4, "return")
    wait_inq(p.s, 4)
    setmode(p.s, **CANON)
    eq(os.read(p.s, 3), b"abc", "first read")
    eq(read_once(p.s, 10, 1.0), b"\x00", "second read")


# ================================================================ ordering (decisions 7, 10)

@probe("O01", "literal", "10", """Ordinary/literal/ordinary/literal single bytes arrive in order:
       'abcd' in raw mode, 'abcd\\n' in canonical mode.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    os.write(p.m, b"a")
    eq(lit(p.m, b"b"), 1, "return")
    os.write(p.m, b"c")
    eq(lit(p.m, b"d"), 1, "return")
    eq(read_n(p.s, 4), b"abcd", "raw")
    setmode(p.s, **CANON)
    os.write(p.m, b"a")
    eq(lit(p.m, b"b"), 1, "return")
    os.write(p.m, b"c")
    eq(lit(p.m, b"d"), 1, "return")
    os.write(p.m, b"\n")
    eq(read_once(p.s), b"abcd\n", "canonical")


@probe("O02", "literal", "10", """An ordinary write made while a literal run waits queues behind it:
       the reader gets the run, then the ordinary byte.""")
def _():
    p = Pty()
    waiting_run(p, b"L")
    eq(os.write(p.m, b"O"), 1, "ordinary write")
    eq(read_n(p.s, CANON_MAX + 2), b"f" * CANON_MAX + b"LO", "drained")


@probe("O03", "literal", "7,10", """Earlier ordinary input not yet processed blocks admission: with
       the queue full and an ordinary 'E' waiting, O_NONBLOCK returns EAGAIN; a blocking request
       waits and is accepted after the reader drains; the reader gets 'E' before the run.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    os.write(p.m, b"E")
    settle()
    flags = fcntl.fcntl(p.m, fcntl.F_GETFL)
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    eq_err(lit(p.m, b"L"), errno.EAGAIN, "nonblocking request")
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags)
    sender = Sender(p.m, b"L")
    check(blocked(sender), "blocking request did not wait")
    eq(read_n(p.s, CANON_MAX), b"f" * CANON_MAX, "drained")
    eq(finished(sender), 1, "blocking request")
    eq(read_n(p.s, 2), b"EL", "order")


# ================================================================ flush, hangup, discipline (18)

@probe("F01", "literal", "18", """Input flush on the slave (TCIFLUSH) while a run waits discards the
       queue and the run, releases the backpressure and wakes a blocked request, whose bytes are
       then the only input.""")
def _():
    p = Pty()
    waiting_run(p, b"W" * 10)
    sender = Sender(p.m, b"X" * 5)
    check(blocked(sender), "second request did not wait")
    termios.tcflush(p.s, termios.TCIFLUSH)
    eq(finished(sender), 5, "woken request")
    eq(read_n(p.s, 5), b"X" * 5, "slave read")
    nothing_more(p.s)


@probe("F02", "literal", "18", """Output flush on the master (TCOFLUSH, which flushes the slave's
       pending input) while a run waits discards the run and wakes a blocked request; the read
       queue keeps its 4095 bytes.""")
def _():
    p = Pty()
    waiting_run(p, b"W" * 10)
    sender = Sender(p.m, b"X" * 5)
    check(blocked(sender), "second request did not wait")
    termios.tcflush(p.m, termios.TCOFLUSH)
    eq(finished(sender), 5, "woken request")
    eq(read_n(p.s, CANON_MAX + 5), b"f" * CANON_MAX + b"X" * 5, "slave read")
    nothing_more(p.s)


@probe("F03", "literal", "15,18", """An ordinary ^C (ISIG, no NOFLSH) after processed literal bytes
       flushes them as ordinary queued data; the next line is 'z'.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    eq(lit(p.m, b"abc"), 3, "return")
    settle()
    os.write(p.m, b"\x03z\n")
    eq(read_once(p.s), b"z\n", "line")


@probe("H01", "literal", "5,18", """Hangup of the slave (TIOCVHANGUP) while a run waits and a second
       request blocks: the blocked request returns EIO, a new request returns EIO, and after the
       slave is reopened the cancelled run is never delivered; new insertion works again.""")
def _():
    p = Pty()
    waiting_run(p, b"W" * 10)
    sender = Sender(p.m, b"X" * 5)
    check(blocked(sender), "second request did not wait")
    vhangup(p.path)
    eq_err(finished(sender), errno.EIO, "blocked request")
    eq_err(lit(p.m, b"Y"), errno.EIO, "request after hangup")
    os.close(p.s)
    s2 = os.open(p.path, os.O_RDWR | os.O_NOCTTY)
    setmode(s2, **RAW)
    settle()
    nothing_more(s2, "cancelled input after reopening")
    eq(lit(p.m, b"Y"), 1, "request after reopening")
    eq(read_n(s2, 1), b"Y", "slave read")
    nothing_more(s2)


@probe("H02", "literal", "18", """Closing the master while a run waits hangs up the slave: its read
       returns end of file or EIO and no kernel warning follows (checked at the end of the run).""")
def _():
    p = Pty()
    waiting_run(p, b"W" * 10)
    os.close(p.m)
    settle()
    try:
        data = drain(p.s)
        check(b"W" not in data, "cancelled run delivered after master close")
    except OSError as e:
        eq(e.errno, errno.EIO, "read after master close")


@probe("D01", "literal", "18", """A discipline change of the slave (to N_NULL) while a run is
       outstanding returns EBUSY and leaves N_TTY; the run is delivered intact; afterwards the
       change succeeds and literal requests return EOPNOTSUPP until N_TTY is back.""")
def _():
    p = Pty()
    waiting_run(p, b"W" * 5)
    eq(setldisc(p.s, N_NULL), -errno.EBUSY, "TIOCSETD while outstanding")
    eq(getldisc(p.s), N_TTY, "discipline")
    eq(read_n(p.s, CANON_MAX + 5), b"f" * CANON_MAX + b"W" * 5, "drained")
    settle()
    eq(setldisc(p.s, N_NULL), 0, "TIOCSETD after draining")
    eq_err(lit(p.m, b"x"), errno.EOPNOTSUPP, "request under N_NULL")
    eq(setldisc(p.s, N_TTY), 0, "TIOCSETD back to N_TTY")
    setmode(p.s, **RAW)
    eq(lit(p.m, b"x"), 1, "request under N_TTY")
    eq(read_n(p.s, 1), b"x", "slave read")


# ================================================================ completions chosen before implementation

@probe("E06", "literal", "4,9", """Noncanonical acceptance takes the whole request up to 4095
       bytes, whatever the read queue holds: 8192 bytes into an empty queue accept exactly 4095;
       4095 bytes behind a full queue accept 4095; both arrive in order.""", basis="choice")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    data = pattern(REQUEST_MAX, 12)
    eq(lit(p.m, data), CANON_MAX, "empty queue")
    eq(read_n(p.s, CANON_MAX), data[:CANON_MAX], "slave read")
    fill(p)
    eq(lit(p.m, data[:CANON_MAX]), CANON_MAX, "full queue")
    eq(read_n(p.s, 2 * CANON_MAX), b"f" * CANON_MAX + data[:CANON_MAX], "drained")


@probe("E01", "literal", "4,8,18", """ICANON with EXTPROC uses noncanonical admission (n_tty reads
       such input without line editing): with the queue full, a 10-byte request is accepted and
       delivered after draining, not refused with ENOSPC.""", basis="choice")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    lflag(p.s, termios.ICANON | EXTPROC)
    eq(lit(p.m, b"Q" * 10), 10, "return")
    eq(read_n(p.s, CANON_MAX + 10), b"f" * CANON_MAX + b"Q" * 10, "drained")


@probe("E02", "literal", "5", """A slave that was never opened is not a closed peer: insertion is
       accepted, and the bytes are readable once the slave is opened and set raw.""",
       basis="choice")
def _():
    p = Pty(slave=False)
    eq(lit(p.m, b"abc"), 3, "return")
    p.s = os.open(p.path, os.O_RDWR | os.O_NOCTTY)
    setmode(p.s, **RAW)
    eq(read_n(p.s, 3), b"abc", "slave read")


@probe("E03", "literal", "10", """TIOCSTI on the slave while a literal run is outstanding returns
       EBUSY, so it cannot take reserved capacity; once the run has drained, TIOCSTI works.""",
       basis="choice")
def _():
    p = Pty()
    session = Session(p.path)
    try:
        waiting_run(p, b"W" * 5)
        session.send("sti 78")
        eq(session.event(), "sti EBUSY", "TIOCSTI while outstanding")
        eq(read_n(p.s, CANON_MAX + 5), b"f" * CANON_MAX + b"W" * 5, "drained")
        settle()
        session.send("sti 79")
        eq(session.event(), "sti ok", "TIOCSTI after draining")
        eq(read_n(p.s, 1), b"y", "injected byte")
    finally:
        session.exit()


@probe("E04", "literal", "1,2", """Error codes: the slave descriptor returns ENOTTY; a read-only
       master returns EBADF.""", basis="choice")
def _():
    p = Pty()
    eq_err(lit(p.s, b"x"), errno.ENOTTY, "slave descriptor")
    q = Pty(master_flags=os.O_RDONLY)
    eq_err(lit(q.m, b"x"), errno.EBADF, "read-only master")


@probe("E05", "literal", "11", """Output flow control of the master (TCOOFF on the master, which
       stalls ordinary writes) does not block literal insertion.""", basis="choice")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    termios.tcflow(p.m, termios.TCOOFF)
    flags = fcntl.fcntl(p.m, fcntl.F_GETFL)
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags | os.O_NONBLOCK)
    try:
        os.write(p.m, b"o")
        raise Fail("ordinary write succeeded while the master was stopped")
    except BlockingIOError:
        pass
    fcntl.fcntl(p.m, fcntl.F_SETFL, flags)
    eq(lit(p.m, b"L"), 1, "return")
    eq(read_n(p.s, 1), b"L", "slave read")
    termios.tcflow(p.m, termios.TCOON)


@probe("E07", "literal", "9,20", """A noncanonically admitted run keeps the first prototype's
       processing after ICANON goes on: behind a full noncanonical queue a 300-byte run waits;
       after ICANON on, reading 100 bytes of the pushed input lets exactly 100 run bytes in (they
       are not held back until all 300 fit); the next ordinary LF commits the whole run.""",
       basis="choice")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    data = pattern(300, 25)
    eq(lit(p.m, data), 300, "return")
    settle()
    setmode(p.s, **CANON)
    eq(os.read(p.s, 100), b"f" * 100, "partial read of the pushed input")
    wait_state(p, (200, 200, CANON_MAX))
    eq(read_once(p.s, 8192), b"f" * (CANON_MAX - 100), "rest of the pushed input")
    wait_state(p, (0, 0, 300))
    os.write(p.m, b"\n")
    eq(read_once(p.s, 8192), data + b"\n", "line")


@probe("E08", "literal", "10", """TIOCSTI on the slave while a canonical run waits returns EBUSY,
       so it cannot lengthen the begun line the run was admitted beside; once the run is stored,
       TIOCSTI works and its byte follows the run in the line.""", basis="choice")
def _():
    p = Pty()
    session = Session(p.path)
    try:
        setmode(p.s, **CANON)
        lines = canon_lines(p, 39, 105)
        admit(p, b"W" * 5)
        session.send("sti 78")
        eq(session.event(), "sti EBUSY", "TIOCSTI while waiting")
        for i, line in enumerate(lines):
            eq(read_once(p.s), line, "line %d" % i)
        wait_state(p, (0, 0, 5))
        session.send("sti 79")
        eq(session.event(), "sti ok", "TIOCSTI after storing")
        os.write(p.m, b"\n")
        eq(read_once(p.s), b"WWWWWy\n", "line")
    finally:
        session.exit()


@probe("M01", "literal", "26", """Measurement ioctl on the master reports (pending literal bytes,
       unprocessed flip bytes, read-queue bytes including a begun line): (0,0,4095) when full,
       (10,10,4095) with a waiting 10-byte run, (10,11,4095) with an ordinary byte behind it,
       (0,0,11) after reading the 4095; a begun canonical line 'abc' shows read_queue 3.""",
       basis="choice")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    eq(lit_state(p.m), (0, 0, CANON_MAX), "full queue")
    eq(lit(p.m, b"W" * 10), 10, "return")
    settle()
    eq(lit_state(p.m), (10, 10, CANON_MAX), "waiting run")
    os.write(p.m, b"O")
    settle()
    eq(lit_state(p.m), (10, 11, CANON_MAX), "ordinary byte behind the run")
    eq(read_n(p.s, CANON_MAX), b"f" * CANON_MAX, "drained")
    settle()
    eq(lit_state(p.m), (0, 0, 11), "after draining")
    eq(read_n(p.s, 11), b"W" * 10 + b"O", "run and byte")
    setmode(p.s, **CANON)
    os.write(p.m, b"abc")
    settle()
    eq(lit_state(p.m), (0, 0, 3), "begun line")
    eq(inq(p.s), 0, "FIONREAD of a begun line")


# ================================================================ ordinary path, stock and patched

@probe("K01", "stock", "-", """The stock kernel does not know either new ioctl: both return
       ENOTTY on a pty master.""")
def _():
    p = Pty()
    eq_err(lit(p.m, b"x"), errno.ENOTTY, "TIOCWRITELITERAL")
    eq_err(lit_state(p.m), errno.ENOTTY, "TIOCGLITERAL")


@probe("K02", "both", "-", """Ordinary canonical editing and echo: 'ab DEL c LF' reads 'ac\\n' and
       echoes 'ab BS SP BS c CR LF'.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.ICRNL | termios.IXON, o=termios.OPOST | termios.ONLCR,
            l=termios.ICANON | termios.ISIG | termios.IEXTEN | termios.ECHO | termios.ECHOE
            | termios.ECHOK | termios.ECHOCTL | termios.ECHOKE)
    os.write(p.m, b"ab\x7fc\n")
    eq(read_once(p.s), b"ac\n", "line")
    eq(drain(p.m), b"ab\x08 \x08c\r\n", "echo")


@probe("K03", "both", "-", """Ordinary kill, word erase and quoting: '^U', '^W' and '^V' act as
       usual.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"abc\x15xy\n")
    eq(read_once(p.s), b"xy\n", "kill")
    os.write(p.m, b"ab cd\x17\n")
    eq(read_once(p.s), b"ab \n", "word erase")
    os.write(p.m, b"\x16\x03\n")
    eq(read_once(p.s), b"\x03\n", "quoted ^C")
    os.write(p.m, b"\x16\x7f\n")
    eq(read_once(p.s), b"\x7f\n", "quoted DEL")


@probe("K04", "both", "-", "Ordinary VEOF: 'abc^D' reads 'abc'; '^D' at line start reads end of file.")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"abc\x04")
    eq(read_once(p.s), b"abc", "line")
    os.write(p.m, b"\x04")
    eq(read_once(p.s), b"", "end of file")


@probe("K05", "both", "-", """Stock push quirk is unchanged: ordinary 'ab NUL' in noncanonical mode,
       then ICANON on: FIONREAD is 2 and the read is 'ab' (the NUL ends the pushed input).""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    os.write(p.m, b"ab\x00")
    wait_inq(p.s, 3)
    setmode(p.s, **CANON)
    eq(inq(p.s), 2, "FIONREAD")
    eq(read_once(p.s), b"ab", "read")


@probe("K06", "both", "-", """EXTPROC with ICANON: a lone ordinary VEOF reads as end of file
       (zero bytes).""")
def _():
    p = Pty()
    setmode(p.s, l=termios.ICANON | EXTPROC)
    os.write(p.m, b"\x04")
    eq(read_once(p.s), b"", "read")


@probe("K07", "both", "-", """Ordinary input mappings: ISTRIP 0xc1 -> 'A'; IUCLC with IEXTEN 'AbC' ->
       'abc'; ICRNL 'x CR' -> 'x LF'; INLCR LF -> CR; IGNCR drops CR; PARMRK doubles 0xff.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.ISTRIP)
    os.write(p.m, b"\xc1")
    eq(read_n(p.s, 1), b"A", "ISTRIP")
    setmode(p.s, i=termios.IUCLC, l=termios.IEXTEN)
    os.write(p.m, b"AbC")
    eq(read_n(p.s, 3), b"abc", "IUCLC")
    setmode(p.s, i=termios.ICRNL, l=termios.ICANON)
    os.write(p.m, b"x\r")
    eq(read_once(p.s), b"x\n", "ICRNL")
    setmode(p.s, i=termios.INLCR)
    os.write(p.m, b"\n")
    eq(read_n(p.s, 1), b"\r", "INLCR")
    setmode(p.s, i=termios.IGNCR)
    os.write(p.m, b"a\rb")
    eq(read_n(p.s, 2), b"ab", "IGNCR")
    setmode(p.s, i=termios.PARMRK)
    os.write(p.m, b"\xff")
    eq(read_n(p.s, 2), b"\xff\xff", "PARMRK")
    nothing_more(p.s)


@probe("K08", "both", "-", """Ordinary flow control: under IXON ^S stops and ^Q restarts output;
       with IXANY any byte restarts it; ^S and ^Q are not stored.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON)
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "^S did not stop output")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "^Q did not restart output")
    setmode(p.s, i=termios.IXON | termios.IXANY)
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "^S did not stop output")
    os.write(p.m, b"x")
    settle()
    check(p.can_write(), "IXANY did not restart output")
    eq(read_n(p.s, 1), b"x", "stored bytes")
    nothing_more(p.s)


@probe("K09", "both", "-", "Ordinary ISIG ^C flushes the begun line: 'abc ^C z LF' reads 'z\\n'.")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"abc")
    settle()
    os.write(p.m, b"\x03z\n")
    eq(read_once(p.s), b"z\n", "line")


@probe("K10", "both", "-", """Noncanonical capacity: 5000 ordinary bytes leave 4095 in the read
       queue and all 5000 arrive as the reader drains.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    data = pattern(5000, 10)
    os.write(p.m, data)
    wait_inq(p.s, CANON_MAX)
    eq(read_n(p.s, 5000), data, "drained")


@probe("K11", "both", "-", """Canonical overflow (without EXTPROC) is unchanged: 5000 'x' and LF read
       as 4095 'x' and LF.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"x" * 5000 + b"\n")
    eq(read_once(p.s, 8192), b"x" * CANON_MAX + b"\n", "line")
    nothing_more(p.s)


@probe("K12", "both", "-", """Ordinary lookahead is unchanged: with the queue full, a queued ^S stops
       output early and is not stored; after 'abcx' queued behind a full queue is drained, a new
       ^S still stops output.""")
def _():
    p = Pty()
    setmode(p.s, i=termios.IXON)
    fill(p)
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "queued ^S did not stop output")
    eq(read_n(p.s, CANON_MAX), b"f" * CANON_MAX, "drained")
    nothing_more(p.s)
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "^Q did not restart output")
    fill(p)
    os.write(p.m, b"abcx")
    settle()
    eq(read_n(p.s, CANON_MAX + 4), b"f" * CANON_MAX + b"abcx", "drained")
    os.write(p.m, b"\x13")
    settle()
    check(not p.can_write(), "^S after drain did not stop output")
    os.write(p.m, b"\x11")
    settle()
    check(p.can_write(), "^Q did not restart output")


@probe("K13", "both", "-", "TIOCSTI from the session leader on its controlling pty injects a byte.")
def _():
    p = Pty()
    session = Session(p.path)
    try:
        setmode(p.s, **RAW)
        session.send("sti 71")
        eq(session.event(), "sti ok", "TIOCSTI")
        eq(read_n(p.s, 1), b"q", "injected byte")
    finally:
        session.exit()


@probe("K14", "both", "-", "TIOCSETD to N_NULL and back to N_TTY succeeds on an idle slave.")
def _():
    p = Pty()
    eq(setldisc(p.s, N_NULL), 0, "to N_NULL")
    eq(getldisc(p.s), N_NULL, "discipline")
    eq(setldisc(p.s, N_TTY), 0, "to N_TTY")
    eq(getldisc(p.s), N_TTY, "discipline")


@probe("K15", "both", "-", """Hangup (TIOCVHANGUP) discards a begun line; after reopening, the slave
       reads nothing old and new input works.""")
def _():
    p = Pty()
    setmode(p.s, **CANON)
    os.write(p.m, b"abc")
    settle()
    vhangup(p.path)
    os.close(p.s)
    s2 = os.open(p.path, os.O_RDWR | os.O_NOCTTY)
    setmode(s2, **RAW)
    settle()
    nothing_more(s2, "old input after reopening")
    os.write(p.m, b"n")
    eq(read_n(s2, 1), b"n", "new input")


@probe("K16", "both", "-", """TCOFLUSH on the master discards input queued for the slave but not
       yet processed; the read queue keeps its bytes.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    os.write(p.m, b"Q")
    settle()
    termios.tcflush(p.m, termios.TCOFLUSH)
    eq(read_n(p.s, CANON_MAX), b"f" * CANON_MAX, "read queue")
    nothing_more(p.s)


@probe("K17", "both", "-", """TCIFLUSH on the slave discards the read queue and the unprocessed
       input behind it.""")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    fill(p)
    os.write(p.m, b"Q")
    settle()
    termios.tcflush(p.s, termios.TCIFLUSH)
    eq(inq(p.s), 0, "FIONREAD")
    nothing_more(p.s)


@probe("K18", "both", "-", "Ordinary ECHONL without ECHO echoes LF as CR LF.")
def _():
    p = Pty()
    setmode(p.s, o=termios.OPOST | termios.ONLCR, l=termios.ICANON | termios.ECHONL)
    os.write(p.m, b"a\n")
    eq(read_once(p.s), b"a\n", "line")
    eq(drain(p.m), b"\r\n", "echo")


@probe("K19", "both", "-", "3000 ordinary bytes of every value pass unchanged in raw mode.")
def _():
    p = Pty()
    setmode(p.s, **RAW)
    data = pattern(3000, 11)
    os.write(p.m, data)
    eq(read_n(p.s, 3000), data, "slave read")


# ---------------------------------------------------------------- runner

KERNEL_WARNING = re.compile(
    r"WARNING|BUG|Oops|Call Trace|unknown flag|lockdep|circular locking|sleeping function"
    r"|refcount_t|use-after-free|scheduling buffer work|invalid itty|still have not freed"
    r"|blocked for more than|hung_task")


def kernel_log():
    run = subprocess.run(["dmesg"], capture_output=True, text=True)
    return run.stdout.splitlines() if run.returncode == 0 else None


def run_one(entry, timeout):
    r, w = os.pipe()
    pid = os.fork()
    if pid == 0:
        os.close(r)
        os.setpgid(0, 0)
        try:
            entry["fn"]()
            result = {"ok": True, "detail": ""}
        except Fail as e:
            result = {"ok": False, "detail": str(e)}
        except Exception as e:  # report, do not hide, unexpected failures
            result = {"ok": False, "detail": "error %s: %s" % (type(e).__name__, e)}
        os.write(w, json.dumps(result).encode())
        os._exit(0)
    os.close(w)
    data = b""
    deadline = time.monotonic() + timeout
    while True:
        left = deadline - time.monotonic()
        if left <= 0:
            try:
                os.killpg(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.waitpid(pid, 0)
            os.close(r)
            return {"ok": False, "detail": "stalled: no result within %d s" % timeout}
        if pipe_ready(r, left):
            chunk = os.read(r, 65536)
            if not chunk:
                break
            data += chunk
    os.close(r)
    os.waitpid(pid, 0)
    return json.loads(data) if data else {"ok": False, "detail": "probe process died"}


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--kernel", choices=("stock", "literal"))
    parser.add_argument("--only", help="comma-separated probe ids")
    parser.add_argument("--list", action="store_true", help="list probes and expectations")
    parser.add_argument("--timeout", type=int, default=30)
    args = parser.parse_args(argv)
    if args.list:
        for e in PROBES:
            print("%s\t%s\td%s\t%s\t%s" % (e["id"], e["suite"], e["decisions"], e["basis"], e["expect"]))
        return 0
    if not args.kernel:
        parser.error("--kernel is required")
    suites = {"stock": ("both", "stock"), "literal": ("both", "literal")}[args.kernel]
    only = set(args.only.split(",")) if args.only else None
    selected = [e for e in PROBES if e["suite"] in suites and (only is None or e["id"] in only)]
    print("kernel %s (%s), %d probes" % (os.uname().release, args.kernel, len(selected)))
    before = kernel_log()
    failed = 0
    for entry in selected:
        result = run_one(entry, args.timeout)
        failed += not result["ok"]
        print("%s\t%s\t%s\td%s\t%s%s" % ("PASS" if result["ok"] else "FAIL", entry["id"],
                                         entry["suite"], entry["decisions"], entry["basis"],
                                         "" if result["ok"] else "\t" + result["detail"]))
        sys.stdout.flush()
    passed = len(selected) - failed
    after = kernel_log()
    log_ok = before is not None and after is not None
    if not log_ok:
        print("KERNEL-LOG\tunreadable")
    else:
        new = after[len(before):] if after[:len(before)] == before else after
        warnings = [line for line in new if KERNEL_WARNING.search(line)]
        for line in new:
            print("kernel:\t" + line)
        print("KERNEL-LOG\t%s" % ("clean" if not warnings else "%d warning lines" % len(warnings)))
        log_ok = not warnings
    print("summary\t%d pass\t%d fail\tkernel log %s" % (passed, failed, "clean" if log_ok else "NOT clean"))
    return 0 if failed == 0 and log_ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
