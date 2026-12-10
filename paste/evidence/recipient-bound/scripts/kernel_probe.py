"""Linux pty kernel facts. Prints one JSON object per fact to stdout.

Run: uv run --offline --no-project python -I scripts/kernel_probe.py
"""
import array, fcntl, json, os, pty, select, struct, sys, termios, time

def fact(name, **kw):
    print(json.dumps({"fact": name, **kw}), flush=True)

def inq(fd):
    b = array.array("i", [0]); fcntl.ioctl(fd, termios.FIONREAD, b, True); return b[0]

def outq(fd):
    b = array.array("i", [0]); fcntl.ioctl(fd, termios.TIOCOUTQ, b, True); return b[0]

def newpty(raw=False, echo=False):
    m, s = pty.openpty()
    path = os.ttyname(s)
    a = termios.tcgetattr(s)
    if raw:
        a[3] &= ~(termios.ICANON | termios.ECHO | termios.ISIG)
        a[6][termios.VMIN] = 1; a[6][termios.VTIME] = 0
        a[0] &= ~(termios.ICRNL | termios.IXON); a[1] &= ~termios.OPOST
    else:
        a[3] &= ~termios.ECHO
        if echo: a[3] |= termios.ECHO
    termios.tcsetattr(s, termios.TCSANOW, a)
    return m, s, path

def readable(fd, t=0.05):
    return bool(select.select([fd], [], [], t)[0])

def drain_slave_nb(s):
    """Non-blocking read of everything the slave can currently read."""
    fl = fcntl.fcntl(s, fcntl.F_GETFL); fcntl.fcntl(s, fcntl.F_SETFL, fl | os.O_NONBLOCK)
    out = b""
    try:
        while True:
            out += os.read(s, 65536)
    except BlockingIOError:
        pass
    fcntl.fcntl(s, fcntl.F_SETFL, fl)
    return out

# 1. tcgetpgrp on master tracks slave foreground pgrp
def pgrp():
    m, s = pty.openpty()
    r, w = os.pipe()
    pid = os.fork()
    if pid == 0:
        os.close(m); os.setsid()
        fcntl.ioctl(s, termios.TIOCSCTTY, 0)
        os.dup2(s, 0)
        seen = [os.tcgetpgrp(0)]
        cpid = os.fork()
        if cpid == 0:
            os.setpgid(0, 0)
            os.write(w, b"x"); time.sleep(0.4); os._exit(0)
        os.setpgid(cpid, cpid)
        os.read(r, 1)
        signal_ign = __import__("signal"); signal_ign.signal(signal_ign.SIGTTOU, signal_ign.SIG_IGN)
        os.tcsetpgrp(0, cpid)
        time.sleep(0.15)
        os.tcsetpgrp(0, os.getpgrp())
        os.waitpid(cpid, 0)
        os._exit(0)
    seq = []
    t0 = time.time()
    last = None
    while time.time() - t0 < 0.7:
        try:
            g = os.tcgetpgrp(m)
        except OSError as e:
            g = "err:%s" % e.errno
        if g != last: seq.append(g); last = g
        time.sleep(0.002)
    os.waitpid(pid, 0)
    fact("tcgetpgrp_master", observed_sequence=seq, session_leader_pid=pid,
         note="0 = no foreground group (before the session exists / after it ended); then leader pgrp, child pgrp, leader pgrp",
         ok=(lambda z: len(z) >= 3 and z[0] == z[2] and z[1] != z[0])([g for g in seq if g != 0]))

# 2. unread bytes
def inq_probe():
    for mode in ("canonical", "raw"):
        m, s, path = newpty(raw=(mode == "raw"))
        s2 = os.open(path, os.O_RDWR | os.O_NOCTTY)   # writer-opened slave fd by path
        res = {}
        res["empty"] = inq(s2)
        os.write(m, b"abc")  # partial line
        time.sleep(0.05)
        res["partial_line_3B"] = inq(s2)
        os.write(m, b"\ndef\n")
        time.sleep(0.05)
        res["after_second_write_total_8B_(abc,\\ndef\\n)"] = inq(s2)
        res["master_FIONREAD"] = inq(m)
        try: res["master_TIOCOUTQ"] = outq(m)
        except OSError as e: res["master_TIOCOUTQ"] = "err%d" % e.errno
        try: res["slave_TIOCOUTQ"] = outq(s2)
        except OSError as e: res["slave_TIOCOUTQ"] = "err%d" % e.errno
        fl = fcntl.fcntl(s, fcntl.F_GETFL); fcntl.fcntl(s, fcntl.F_SETFL, fl | os.O_NONBLOCK)
        got = os.read(s, 4)   # consume 4 bytes via the other fd
        res["read_4B_got"] = got.decode()
        res["after_read_4B_(canon: reads 'abc\\n')"] = inq(s2)
        got2 = drain_slave_nb(s)
        res["rest"] = got2.decode(); res["after_drain"] = inq(s2)
        fact("slave_FIONREAD_" + mode, **res)
        for fd in (m, s, s2): os.close(fd)

# 2b. latency: does FIONREAD see the bytes immediately after a master write?
def inq_latency():
    for mode in ("canonical", "raw"):
        m, s, path = newpty(raw=(mode == "raw"))
        s2 = os.open(path, os.O_RDWR | os.O_NOCTTY)
        zero_immediate = 0; N = 20000
        for _ in range(N):
            os.write(m, b"x\n")
            if inq(s2) == 0: zero_immediate += 1
            drain_slave_nb(s)
        fact("inq_visible_immediately_after_master_write_" + mode, trials=N, zero_right_after_write=zero_immediate)
        for fd in (m, s, s2): os.close(fd)

# 2b'. how long until the bytes show up in the slave's queue after a master write
def inq_latency_us():
    for mode in ("canonical", "raw"):
        m, s, path = newpty(raw=(mode == "raw"))
        s2 = os.open(path, os.O_RDWR | os.O_NOCTTY)
        ts = []
        for _ in range(5000):
            t0 = time.perf_counter(); os.write(m, b"x\n")
            while inq(s2) == 0 and time.perf_counter() - t0 < 0.05: pass
            ts.append((time.perf_counter() - t0) * 1e6)
            drain_slave_nb(s)
        ts.sort()
        fact("us_from_master_write_until_slave_FIONREAD_nonzero_" + mode, n=len(ts),
             p50=round(ts[len(ts)//2], 1), p99=round(ts[int(len(ts)*.99)], 1), max=round(ts[-1], 1))
        for fd in (m, s, s2): os.close(fd)

# 2c. capacity: how much can the master accept with no reader
def capacity():
    for mode in ("canonical", "raw"):
        m, s, path = newpty(raw=(mode == "raw"))
        fl = fcntl.fcntl(m, fcntl.F_GETFL); fcntl.fcntl(m, fcntl.F_SETFL, fl | os.O_NONBLOCK)
        total = 0
        line = (b"y" * 79 + b"\n")
        t0 = time.time()
        while time.time() - t0 < 0.5:
            try: total += os.write(m, line)
            except BlockingIOError: time.sleep(0.01)
            if total > 4_000_000: break
        time.sleep(0.1)
        s2 = os.open(path, os.O_RDWR | os.O_NOCTTY)
        fact("master_write_capacity_no_reader_" + mode, accepted_bytes=total, slave_FIONREAD=inq(s2))
        for fd in (m, s, s2): os.close(fd)

# 3. flush semantics
def flush_probe():
    def setup(mode, big):
        m, s, path = newpty(raw=(mode == "raw"))
        fl = fcntl.fcntl(m, fcntl.F_GETFL); fcntl.fcntl(m, fcntl.F_SETFL, fl | os.O_NONBLOCK)
        if big:
            line = b"z" * 79 + b"\n"; total = 0
            t0 = time.time()
            while time.time() - t0 < 0.3:
                try: total += os.write(m, line)
                except BlockingIOError: break
        else:
            total = os.write(m, b"AAAA\nBBBB\n")
        time.sleep(0.15)
        return m, s, path, total
    for mode in ("canonical", "raw"):
        for big in (False, True):
            for who, qs in (("master", termios.TCIFLUSH), ("master", termios.TCOFLUSH), ("master", termios.TCIOFLUSH),
                            ("slave", termios.TCIFLUSH), ("slave", termios.TCOFLUSH), ("slave", termios.TCIOFLUSH)):
                m, s, path, total = setup(mode, big)
                s2 = os.open(path, os.O_RDWR | os.O_NOCTTY)
                before = inq(s2)
                fd = m if who == "master" else s2
                termios.tcflush(fd, qs)
                time.sleep(0.15)
                after = inq(s2)
                left = drain_slave_nb(s)
                name = {termios.TCIFLUSH: "TCIFLUSH", termios.TCOFLUSH: "TCOFLUSH", termios.TCIOFLUSH: "TCIOFLUSH"}[qs]
                fact("tcflush", mode=mode, bytes_written=total, scenario=("overfull_ldisc_plus_flip_buffer" if big else "small_in_ldisc"),
                     flush_on=who, queue=name, slave_FIONREAD_before=before, slave_FIONREAD_after=after,
                     slave_could_still_read=len(left))
                for x in (m, s, s2): os.close(x)

# 3b. EOF/exit: bytes stay after the reader closes its fd (other fd keeps slave open)
def after_close():
    m, s, path = newpty()
    os.write(m, b"one\ntwo\n"); time.sleep(0.05)
    r = os.read(s, 4)  # reader consumes 'one\n'
    s2 = os.open(path, os.O_RDWR | os.O_NOCTTY)
    fact("unread_bytes_survive_reader_exit", reader_got=r.decode(), inq_after_reader_done=inq(s2),
         next_reader_gets=os.read(s, 100).decode())

if __name__ == "__main__":
    for f in (pgrp, inq_probe, inq_latency, inq_latency_us, capacity, flush_probe, after_close):
        f()
