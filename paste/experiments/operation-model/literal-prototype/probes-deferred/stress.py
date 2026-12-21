#!/usr/bin/env python3
"""Concurrency check for the held variant's canonical path; run in the test guest only.

    python3 -I stress.py [SECONDS] [PTYS]

The first prototype's probes/stress.py covers the noncanonical path and runs unchanged on this
variant. This script covers what it cannot reach: canonical runs that wait behind completed
lines. It first runs 300 teardown rounds, each closing the slave or flushing while a canonical run
waits and a second request blocks. Then each pty gets a literal sender (runs of 1-2000 bytes, each
followed by an ordinary CR, which VEOL makes a line delimiter), an ordinary writer (lines of
'a'-'z' ending in LF), a reader, a toggler (ICANON on and off, with ISIG, IEXTEN, IXON, IXANY,
ISTRIP, IUCLC, PARMRK or ECHO), a master drain and the measurement ioctl, all racing. Lines stay
under 4095 bytes, so stock canonical overflow never drops input. Literal bytes avoid 'a'-'z', LF
and CR, so the read stream splits into the writer's stream and the sender's stream (runs and
CRs). Each must arrive complete, in order and unduplicated. The reader pauses now and then so
that runs wait; each pty's line reports how many measurement samples saw a run waiting for room
while ICANON was on before and after the sample. Prints one line per pty and exits non-zero on
any mismatch, unexpected refusal or kernel warning.
"""

import errno
import os
import random
import sys
import termios
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probes  # noqa: E402  (interface helpers only)

WRITER = bytes(range(ord("a"), ord("z") + 1))
LITERAL = bytes(b for b in range(256) if b not in WRITER and b not in b"\n\r")
CANON_CC = {termios.VEOL: ord("\r")}
SETTINGS = [
    (0, termios.ICANON),
    (0, 0),
    (termios.IXON | termios.IXANY, termios.ICANON | termios.ISIG | termios.IEXTEN),
    (termios.ISTRIP | termios.IUCLC | termios.PARMRK, termios.ICANON | termios.IEXTEN | termios.ECHO),
    (termios.IXON, termios.ISIG),
]


def one_pty(seconds, seed):
    p = probes.Pty()
    probes.setmode(p.s, l=termios.ICANON, cc=CANON_CC)
    sent_lit, sent_ord, got = bytearray(), bytearray(), bytearray()
    stop = threading.Event()
    errors = []
    waiting = [0]

    def sender():
        r = random.Random(seed + 1)
        while not stop.is_set():
            run = bytes(r.choice(LITERAL) for _ in range(r.randint(1, 2000)))
            ret = probes.lit(p.m, run)
            if ret != len(run):
                errors.append("literal request of %d returned %d" % (len(run), ret))
                return
            sent_lit.extend(run)
            os.write(p.m, b"\r")
            sent_lit.extend(b"\r")

    def writer():
        r = random.Random(seed + 2)
        while not stop.is_set():
            line = bytes(r.choice(WRITER) for _ in range(r.randint(0, 99))) + b"\n"
            n = os.write(p.m, line)
            sent_ord.extend(line[:n])
            time.sleep(r.random() * 0.002)

    def toggler():
        r = random.Random(seed + 3)
        while not stop.is_set():
            i, l = r.choice(SETTINGS)
            probes.setmode(p.s, i=i, l=l)
            time.sleep(r.random() * 0.005)

    def canonical():
        return bool(termios.tcgetattr(p.s)[3] & termios.ICANON)

    def prober():
        while not stop.is_set():
            before = canonical()
            st = probes.lit_state(p.m)
            if not isinstance(st, tuple):
                errors.append("TIOCGLITERAL returned %d" % st)
                return
            if st[0] > st[1] or st[2] > 4096:
                errors.append("impossible state %r" % (st,))
            if before and canonical() and st[0] and st[0] + st[2] > 4095:
                waiting[0] += 1
            time.sleep(0.001)

    def drain_master():
        while not stop.is_set():
            if probes.readable(p.m, 0.05):
                os.read(p.m, 65536)

    senders_done = threading.Event()

    def reader():
        r = random.Random(seed + 4)
        last = time.monotonic()
        while not (senders_done.is_set() and len(got) >= len(sent_lit) + len(sent_ord)):
            if not senders_done.is_set() and r.random() < 0.05:
                time.sleep(r.random() * 0.02)
            if probes.readable(p.s, 0.2):
                got.extend(os.read(p.s, 65536))
                last = time.monotonic()
            elif senders_done.is_set() and time.monotonic() - last > 3:
                break

    threads = [threading.Thread(target=f, daemon=True)
               for f in (sender, writer, toggler, prober, drain_master)]
    rd = threading.Thread(target=reader, daemon=True)
    for t in threads + [rd]:
        t.start()
    time.sleep(seconds)
    stop.set()
    for t in threads:
        t.join(30)
    stuck = [t for t in threads if t.is_alive()]
    if stuck:
        errors.append("%d threads still blocked after 30 s" % len(stuck))
    senders_done.set()
    probes.setmode(p.s, **probes.RAW)
    rd.join(30)
    state = probes.lit_state(p.m)
    lit_got = bytes(b for b in got if b not in WRITER and b != 0x0A)
    ord_got = bytes(b for b in got if b in WRITER or b == 0x0A)
    ok = not errors and lit_got == bytes(sent_lit) and ord_got == bytes(sent_ord)
    detail = "; ".join(errors)
    if lit_got != bytes(sent_lit):
        n = next((i for i, (a, b) in enumerate(zip(lit_got, sent_lit)) if a != b),
                 min(len(lit_got), len(sent_lit)))
        detail += " sender stream differs at %d (got %d, sent %d)" % (n, len(lit_got), len(sent_lit))
    if ord_got != bytes(sent_ord):
        detail += " writer stream differs (got %d, sent %d)" % (len(ord_got), len(sent_ord))
    if not ok:
        detail += " state (pending, flip, read_queue) %r" % (state,)
    print("%s\tpty %d\tliteral %d bytes\tordinary %d bytes\tcanonical waits seen %d\t%s" % (
        "PASS" if ok else "FAIL", seed, len(sent_lit), len(sent_ord), waiting[0], detail.strip()),
        flush=True)
    return ok


def teardown(rounds):
    """Close the slave or flush while a canonical run waits and a second request blocks."""
    bad = 0
    lines = b"".join(b"%03d" % i + b"." * 101 + b"\n" for i in range(39))  # 4095 bytes
    for i in range(rounds):
        p = probes.Pty()
        probes.setmode(p.s, **probes.CANON)
        os.write(p.m, lines)
        probes.wait_inq(p.s, len(lines))
        first = probes.lit(p.m, b"W" * 100)
        second = probes.Sender(p.m, b"X" * 100)
        second.start()
        time.sleep(0.002 * (i % 5))
        how = i % 4
        if how == 0:
            os.close(p.s)
        elif how == 1:
            termios.tcflush(p.s, termios.TCIFLUSH)
        elif how == 2:
            termios.tcflush(p.m, termios.TCOFLUSH)
        else:
            probes.setmode(p.s, **probes.RAW)  # releases the run through the noncanonical path
            probes.read_n(p.s, len(lines) + 100)
        second.join(5)
        # EIO after the close; admitted after a flush or once the first run is stored
        expected = (-errno.EIO,) if how == 0 else (100,)
        if first != 100 or second.is_alive() or second.result not in expected:
            bad += 1
            print("FAIL\tteardown round %d (%d): first %r second %r" % (
                i, how, first, None if second.is_alive() else second.result), flush=True)
        os.close(p.m)
        if how:
            os.close(p.s)
    print("%s\tteardown %d rounds" % ("PASS" if not bad else "FAIL", rounds), flush=True)
    return not bad


def main(argv):
    seconds = float(argv[0]) if argv else 20
    count = int(argv[1]) if len(argv) > 1 else 4
    before = probes.kernel_log()
    if not teardown(300):
        return 1
    pids = []
    for seed in range(count):
        pid = os.fork()
        if pid == 0:
            os._exit(0 if one_pty(seconds, seed * 10) else 1)
        pids.append(pid)
    ok = all(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]) == 0 for pid in pids)
    after = probes.kernel_log()
    new = after[len(before):] if after[:len(before)] == before else after
    for line in new:
        print("kernel:\t" + line)
    warn = any(probes.KERNEL_WARNING.search(line) for line in new)
    print("KERNEL-LOG\t%s" % ("clean" if not warn else "WARNINGS"))
    return 0 if ok and not warn else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
