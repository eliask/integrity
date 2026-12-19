#!/usr/bin/env python3
"""Concurrency check for the literal-input prototype; run in the test guest only.

    python3 -I stress.py [SECONDS] [PTYS]

Each pty gets a literal sender (random sizes up to 8192, continuing positive prefixes), an
ordinary writer, a reader, a termios toggler (noncanonical settings that ordinary letters
ignore: ISIG IEXTEN IXON IXANY ISTRIP IUCLC PARMRK ECHO EXTPROC), a master drain and the
measurement ioctl, all racing. Literal bytes avoid 'a'-'z' and ordinary bytes use only 'a'-'z',
so the read stream splits into the two streams. Each must arrive complete, in order and
unduplicated. Prints one line per pty and exits non-zero on any mismatch or kernel warning.
"""

import os
import random
import sys
import termios
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import probes  # noqa: E402  (interface helpers only)

ORDINARY = bytes(range(ord("a"), ord("z") + 1))
LITERAL = bytes(b for b in range(256) if b not in ORDINARY)
SETTINGS = [
    (0, 0),
    (termios.IXON | termios.IXANY, termios.ISIG | termios.IEXTEN),
    (termios.ISTRIP | termios.IUCLC | termios.PARMRK, termios.IEXTEN | termios.ECHO),
    (termios.IXON, probes.EXTPROC | termios.ISIG),
]


def one_pty(seconds, seed):
    rng = random.Random(seed)
    p = probes.Pty()
    probes.setmode(p.s, **probes.RAW)
    sent_lit, sent_ord, got = bytearray(), bytearray(), bytearray()
    stop = threading.Event()
    errors = []

    def sender():
        r = random.Random(seed + 1)
        while not stop.is_set():
            chunk = bytes(r.choice(LITERAL) for _ in range(r.randint(1, probes.REQUEST_MAX)))
            offset = 0
            while offset < len(chunk):
                ret = probes.lit(p.m, chunk[offset:])
                if ret <= 0:
                    errors.append("literal request returned %d" % ret)
                    return
                sent_lit.extend(chunk[offset:offset + ret])
                offset += ret

    def writer():
        r = random.Random(seed + 2)
        while not stop.is_set():
            data = bytes(r.choice(ORDINARY) for _ in range(r.randint(1, 300)))
            n = os.write(p.m, data)
            sent_ord.extend(data[:n])
            time.sleep(r.random() * 0.002)

    def toggler():
        r = random.Random(seed + 3)
        while not stop.is_set():
            i, l = r.choice(SETTINGS)
            probes.setmode(p.s, i=i, l=l)
            time.sleep(r.random() * 0.005)

    def prober():
        while not stop.is_set():
            st = probes.lit_state(p.m)
            if not isinstance(st, tuple):
                errors.append("TIOCGLITERAL returned %d" % st)
                return
            if st[0] > st[1] or st[2] > 4096:
                errors.append("impossible state %r" % (st,))
            time.sleep(0.001)

    def drain_master():
        while not stop.is_set():
            if probes.readable(p.m, 0.05):
                os.read(p.m, 65536)

    senders_done = threading.Event()

    def reader():
        # Keep reading until the senders have finished and everything they had accepted
        # has arrived; give up only after 3 s without any input once they have finished.
        last = time.monotonic()
        while not (senders_done.is_set() and len(got) >= len(sent_lit) + len(sent_ord)):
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
    senders_done.set()
    probes.setmode(p.s, **probes.RAW)
    rd.join(30)
    state = probes.lit_state(p.m)
    lit_got = bytes(b for b in got if b not in ORDINARY)
    ord_got = bytes(b for b in got if b in ORDINARY)
    ok = not errors and lit_got == bytes(sent_lit) and ord_got == bytes(sent_ord)
    detail = "; ".join(errors)
    if lit_got != bytes(sent_lit):
        n = next((i for i, (a, b) in enumerate(zip(lit_got, sent_lit)) if a != b),
                 min(len(lit_got), len(sent_lit)))
        detail += " literal stream differs at %d (got %d, sent %d)" % (n, len(lit_got), len(sent_lit))
    if ord_got != bytes(sent_ord):
        detail += " ordinary stream differs (got %d, sent %d)" % (len(ord_got), len(sent_ord))
    if not ok:
        detail += " state (pending, flip, read_queue) %r" % (state,)
    print("%s\tpty %d\tliteral %d bytes\tordinary %d bytes\t%s" % (
        "PASS" if ok else "FAIL", seed, len(sent_lit), len(sent_ord), detail.strip()), flush=True)
    return ok


def teardown(rounds):
    """Close the slave or flush while a run waits and a second request blocks."""
    bad = 0
    for i in range(rounds):
        p = probes.Pty()
        probes.setmode(p.s, **probes.RAW)
        os.write(p.m, b"f" * probes.CANON_MAX)
        probes.wait_inq(p.s, probes.CANON_MAX)
        first = probes.lit(p.m, b"W" * 100)
        second = probes.Sender(p.m, b"X" * 100)
        second.start()
        time.sleep(0.002 * (i % 5))
        how = i % 3
        if how == 0:
            os.close(p.s)
        elif how == 1:
            termios.tcflush(p.s, termios.TCIFLUSH)
        else:
            termios.tcflush(p.m, termios.TCOFLUSH)
        second.join(5)
        expected = (-5,) if how == 0 else (100,)  # EIO after the close; accepted after a flush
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
