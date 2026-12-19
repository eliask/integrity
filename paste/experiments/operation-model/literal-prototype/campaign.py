"""Campaign driver for the literal-input prototype: senders, trial runner, schedule.

The frozen harness (literal.py, held.py) is imported unchanged. This file adds what the preregistration asks for
and the harness lacks: the prototype sender (decisions 21-23), the post-change EXTPROC stand-in (37-38), the
supplementary defer-and-resubmit arm (35), the ^S evidence and positive controls (36), the trace (33), the deadlines
(28) and the randomised block schedule (43).

    python3 -I campaign.py list [--trials TRIALS.tsv]
    python3 -I campaign.py run --trials TRIALS.tsv --arm ARM [--queue Q] --start S --count N [--shard j/J] --out FILE
    python3 -I campaign.py replay --cells 'QUEUE,READER,TRANSITION,PASTE;...' [--reps N] --out FILE

Runs inside the guest (Linux with bash, zsh, python3); `list` also runs on the host. One row per trial attempt is
appended to FILE as JSON (fields: see analyse.py). Exit status 3 means an anomaly that a stop condition of decision 44
covers (an unexpected errno, an invariant violation, a kernel refusal that contradicts the contract); the driver stops
the campaign on it and keeps every row.

Deadlines: the harness's own settling and status deadlines are unchanged. Added here: a sender deadline of five seconds
after the gate is released (SENDER_DEADLINE), a pre-gate state wait of five seconds (SETUP_DEADLINE), and a hard
watchdog of 90 seconds per trial (WATCHDOG). A trial the harness cannot set up is `invalid` (it gets one replacement);
a trial the watchdog or an exception ends is `infra`; a sender or reader that stops while the setup was valid is a
`stalled` trial with its cause recorded.
"""

import csv
import ctypes
import errno
import json
import os
import random
import resource
import select
import shutil
import signal
import struct
import sys
import tempfile
import termios
import threading
import time
import traceback
from collections import OrderedDict
from pathlib import Path

HERE = Path(__file__).resolve().parent
HARNESS = HERE if (HERE / "literal.py").exists() else HERE.parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HARNESS))
import held  # noqa: E402
import literal  # noqa: E402

SEED = 20261219
SENDER_DEADLINE = 5.0
SETUP_DEADLINE = 5.0
WATCHDOG = 90
REQUEST_MAX = 8192
CANON_MAX = 4095
LEVELS = ("fill:4095", "fill:4093", "fill:4090", "fill:4086", "fill:4000+typed:90")
BLOCK_ORDER = [("calibration-stock", q) for q in ("-",) + LEVELS] + [("calibration-patched", q) for q in ("-",) + LEVELS] + \
              [("positive-control", q) for q in ("-",) + LEVELS] + [("prototype-ordinary", "-")] + \
              [("prototype-held", q) for q in LEVELS] + [("extproc-post-change", q) for q in LEVELS] + \
              [("supplementary-readline", "fill:4095")]
TRACE_CAPS = {"admission": 60, "tty": 220, "reader": 20}

libc = ctypes.CDLL(None, use_errno=True)
libc.ioctl.argtypes = (ctypes.c_int, ctypes.c_ulong, ctypes.c_void_p)
libc.ioctl.restype = ctypes.c_int


def _ioc(direction, nr, size):
    return (direction << 30) | (size << 16) | (ord("T") << 8) | nr


# struct tty_literal_input { __u64 data, len; }, struct tty_literal_state { __u32 pending, flip, read_queue; }
TIOCWRITELITERAL = _ioc(1, 0xE0, 16)
TIOCGLITERAL = _ioc(2, 0xE1, 12)


def lit(fd, data):
    """One TIOCWRITELITERAL call: the count accepted, or -errno."""
    buf = ctypes.create_string_buffer(bytes(data), max(1, len(data)))
    req = ctypes.create_string_buffer(struct.pack("=QQ", ctypes.addressof(buf), len(data)), 16)
    ret = libc.ioctl(fd, TIOCWRITELITERAL, ctypes.addressof(req))
    return ret if ret >= 0 else -ctypes.get_errno()


def lit_state(fd):
    """(pending, flip, read_queue) or None where the ioctl is missing (stock kernel) or fails."""
    out = ctypes.create_string_buffer(12)
    if libc.ioctl(fd, TIOCGLITERAL, ctypes.addressof(out)) < 0:
        return None
    return struct.unpack("=III", out.raw)


class Watchdog(Exception):
    pass


class Anomaly(Exception):
    """A stop condition of decision 44 (the kernel broke its contract), not a result."""


# ---- trace: bounded, timestamped, per layer

class Trace:
    def __init__(self):
        self.t0 = time.monotonic()
        self.lock = threading.Lock()
        self.records = {k: [] for k in TRACE_CAPS}
        self.lost = 0
        self.failed_samples = 0

    def ms(self):
        return round((time.monotonic() - self.t0) * 1000)

    def add(self, layer, *fields):
        with self.lock:
            if len(self.records[layer]) >= TRACE_CAPS[layer]:
                self.lost += 1
            else:
                self.records[layer].append([self.ms(), *fields])

    def dump(self):
        with self.lock:
            return {"trace": self.records, "trace_n": sum(len(v) for v in self.records.values()), "trace_lost": self.lost,
                    "sample_failures": self.failed_samples}


FLAGS = (("ICANON", termios.ICANON), ("ISIG", termios.ISIG), ("IEXTEN", termios.IEXTEN), ("ECHO", termios.ECHO),
         ("EXTPROC", literal.EXTPROC))


def flag_bits(master):
    lflag = termios.tcgetattr(master)[3]
    iflag = termios.tcgetattr(master)[0]
    bits = "".join(n[0] if lflag & m else "-" for n, m in FLAGS)
    return bits + ("X" if iflag & termios.IXON else "-") + ("Y" if iflag & getattr(termios, "IXANY", 0) else "-")


def writable(poller, fd):
    """The slave's output is not stopped: poll reports it writable (pty_write_room is 0 while flow is stopped)."""
    return bool(poller.poll(0))


class Monitor(threading.Thread):
    """Samples the tty every 5 ms: TIOCGLITERAL, the settings and whether output is stopped (debounced over three
    samples). Changes go to the trace. It reads; it never writes to the pty."""

    def __init__(self, session, trace):
        super().__init__(daemon=True)
        self.session, self.trace = session, trace
        self.stop_event = threading.Event()
        self.poller = select.poll()
        self.poller.register(session.slave, select.POLLOUT)
        self.states = []          # stopped, at the start and at each change
        self.stopped_ever = False
        self.last_lit = self.last_flags = None
        self.stopped = None
        self.count = 0
        self.blocked = 0

    def sample(self):
        self.count += 1
        try:
            s = lit_state(self.session.master)
            if s is not None and s != self.last_lit:
                self.last_lit = s
                self.trace.add("tty", "lit", *s)
            f = flag_bits(self.session.master)
            if f != self.last_flags:
                self.last_flags = f
                self.trace.add("tty", "flags", f)
        except (OSError, termios.error):
            self.trace.failed_samples += 1
        self.blocked = self.blocked + 1 if not writable(self.poller, self.session.slave) else 0
        now = self.blocked >= 3
        if now != self.stopped:
            self.stopped = now
            self.states.append(now)
            self.stopped_ever = self.stopped_ever or now
            self.trace.add("tty", "stopped", now)

    def run(self):
        while not self.stop_event.is_set():
            self.sample()
            time.sleep(0.005)

    def finish(self):
        self.stop_event.set()
        self.join(1.0)
        self.sample()
        self.stopped_final = self.stopped


def output_stopped(session, poller, polls=3):
    """Direct reading: the slave's output is stopped when it is not writable in `polls` consecutive 10 ms polls."""
    for _ in range(polls):
        session.pump(0.01)
        if writable(poller, session.slave):
            return False
    return True


# ---- the prototype sender (decisions 21-23)

class Sender(threading.Thread):
    """Independent task: one literal insertion that refuses once, retries EAGAIN, continues short writes from the exact
    offset, and records every call. ENOSPC is never retried."""

    def __init__(self, fd, wire, trace):
        super().__init__(daemon=True)
        self.fd, self.wire, self.trace = fd, wire, trace
        self.offset = 0
        self.refused = False
        self.error = None
        self.calls = []            # [ms, requested, return, offset after] ; consecutive EAGAIN merged with a count
        self.eagain = 0
        self.stop_event = threading.Event()

    def run(self):
        while self.offset < len(self.wire) and not self.stop_event.is_set():
            n = min(REQUEST_MAX, len(self.wire) - self.offset)
            ret = lit(self.fd, self.wire[self.offset:self.offset + n])
            if ret == -errno.EAGAIN:
                self.eagain += 1
                if self.calls and self.calls[-1][2] == -errno.EAGAIN:
                    self.calls[-1][4] = self.eagain
                else:
                    self.calls.append([self.trace.ms(), n, ret, self.offset, self.eagain])
                time.sleep(0.002)
                continue
            self.calls.append([self.trace.ms(), n, ret, self.offset + max(ret, 0), 1])
            self.trace.add("admission", "call", n, ret, self.offset + max(ret, 0))
            if ret > 0:
                self.offset += ret
                continue
            if ret == -errno.ENOSPC:
                self.refused = True
            else:
                self.error = -ret
            break


def paste_state(accepted, pending):
    if accepted == 0:
        return "-"
    return "processed" if pending == 0 else "held" if pending >= accepted else "split"


class Ctx:
    """What one prototype or stand-in trial knows: the session, trace, monitor, and the admission result."""

    def __init__(self, reader, queue):
        self.reader, self.queue = reader, queue
        self.filler, self.prefix = held.queue_bytes(queue) if queue != "-" else (b"", b"")
        self.trace = Trace()
        self.monitor = None
        self.sender = None
        self.detail = {}
        self.session = None
        self.setup_invalid = None
        self.anomaly = None
        self.sender_stalled = False
        self.incomplete = None

    def attach(self, session):
        self.session = session
        self.monitor = Monitor(session, self.trace)
        self.monitor.sample()
        self.monitor.start()
        orig = session.close

        def close():
            self.final()
            orig()
        session.close = close

    def final(self):
        """The observation frozen at teardown, which comes straight after the final status wait."""
        if self.monitor is None or "final" in self.detail:
            return
        if self.sender is not None and self.sender.is_alive():
            self.sender.stop_event.set()
        self.monitor.finish()
        s = lit_state(self.session.master)
        self.detail["final"] = {"lit": s, "flags": self.monitor.last_flags, "stopped": self.monitor.stopped_final,
                                "samples": self.monitor.count}
        if s is not None and (s[2] > CANON_MAX or s[0] > max(len(self.sender.wire) if self.sender else 0, 0)):
            self.anomaly = f"invariant: state {s} at the end"

    def abort(self):
        if self.sender is not None:
            self.sender.stop_event.set()
        if self.monitor is not None and not self.monitor.stop_event.is_set():
            self.monitor.stop_event.set()

    def admit(self, wire, deadline_s):
        """Start the sender, wait for it up to the deadline while pumping the pty, and record the outcome."""
        s = self.sender = Sender(self.session.master, wire, self.trace)
        pre = lit_state(self.session.master)
        self.trace.add("admission", "settings", flag_bits(self.session.master), "state", *(pre or ()))
        self.detail.update(wire_len=len(wire), state_before_admission=pre,
                           settings_at_admission=literal.settings(termios.tcgetattr(self.session.master)))
        s.start()
        return s

    def wait_sender(self, deadline_s):
        s = self.sender
        end = time.monotonic() + deadline_s
        while s.is_alive() and time.monotonic() < end:
            self.session.pump(0.005)
        if s.is_alive():
            s.stop_event.set()
            s.join(1.0)
            self.sender_stalled = True
        self.record_sender()

    def record_sender(self):
        s = self.sender
        self.detail.update(accepted=s.offset, calls=s.calls, refused=s.refused and s.offset == 0, sender_errno=s.error,
                           sender_stalled=self.sender_stalled)
        if s.error is not None:
            self.anomaly = f"unexpected errno {errno.errorcode.get(s.error, s.error)} from literal insertion"
        elif s.refused and s.offset > 0:
            self.incomplete = "refusal after a positive prefix"
        elif self.sender_stalled and s.offset < len(s.wire):
            self.incomplete = "sender deadline"
        self.detail["incomplete"] = self.incomplete

    def settled_state(self, polls=10, limit=SETUP_DEADLINE):
        """TIOCGLITERAL unchanged over `polls` 5 ms polls (decision 26: how much is processed and how much waits)."""
        last, stable, end = None, 0, time.monotonic() + limit
        while stable < polls and time.monotonic() < end:
            self.session.pump(0.005)
            now = lit_state(self.session.master)
            stable = stable + 1 if now == last and now is not None else 0
            last = now
        return last

    def gate_state(self):
        """Admission is done and the sender has stopped: record what is processed and what still waits."""
        st = self.settled_state()
        acc = self.detail.get("accepted", 0)
        if st is None:
            self.trace.failed_samples += 1
            self.detail.update(pending_at_gate=None, processed_at_gate=None, paste_state="-")
            return
        self.trace.add("admission", "at-gate", *st)
        if st[0] > acc or st[2] > CANON_MAX:
            self.anomaly = f"invariant: pending {st[0]} accepted {acc} read queue {st[2]}"
        self.detail.update(state_at_gate=st, pending_at_gate=st[0], processed_at_gate=max(acc - st[0], 0),
                           paste_state=paste_state(acc, st[0]))


def stopped_evidence(ctx):
    m = ctx.monitor
    return list(m.states) + ([m.stopped_final] if getattr(m, "stopped_final", None) is not None else [])


# ---- the senders used through the frozen harness

CUR = None


def send_prototype(session, content):
    """Held sender: after the filler and the begun line are queued, confirm them, attempt admission, establish how much is
    processed and how much waits, and return without waiting for a blocked sender (decision 26)."""
    ctx = CUR
    ctx.attach(session)
    want = len(ctx.filler) + len(ctx.prefix)
    end = time.monotonic() + SETUP_DEADLINE
    st = lit_state(session.master)
    while (st is None or st[2] != want or st[0] or st[1]) and time.monotonic() < end:
        session.pump(0.005)
        st = lit_state(session.master)
    ctx.detail["queue_state"] = st
    if st is None or st[2] != want or st[0] or st[1]:
        ctx.setup_invalid = f"queue not as written: state {st}, expected read queue {want}"
        return "delivered", ctx.detail, lambda w=0: None
    wire = literal.frame(session, content)
    ctx.admit(wire, SENDER_DEADLINE)
    # Wait for the sender to finish or to block; a blocked sender stays running while the gate opens.
    end = time.monotonic() + 1.0
    while ctx.sender.is_alive() and time.monotonic() < end:
        session.pump(0.005)
    if not ctx.sender.is_alive():
        ctx.record_sender()
    else:
        ctx.detail.update(accepted=ctx.sender.offset, calls=ctx.sender.calls, sender_blocked_at_gate=True)
    ctx.gate_state()
    status = "refused" if ctx.sender.refused and ctx.sender.offset == 0 else "delivered"
    released = time.monotonic()

    def finish(watchdog=0):
        # Five seconds after the gate was released (decision 28).
        remaining = max(SENDER_DEADLINE - (time.monotonic() - released), 0.05)
        if ctx.sender.is_alive():
            ctx.wait_sender(remaining)
        ctx.detail["state_after_release"] = lit_state(session.master)
    return status, ctx.detail, finish


def wait_ready(session, ctx, limit=SETUP_DEADLINE):
    """After the gate is released: the change is done, the filler is consumed (the read queue holds at most the begun
    line) and the foreground reader waits for input. Returns the evidence dict."""
    end = time.monotonic() + limit
    info = {}
    while time.monotonic() < end:
        session.pump(0.005)
        st = lit_state(session.master)
        fg = session.foreground()
        info = {"lit": st, "foreground": fg, "shell": session.pid, "waiting": bool(fg and session.waiting(fg))}
        if st is not None and st[2] <= len(ctx.prefix) and st[1] == 0 and info["waiting"] and session.settle(min(1.0, end - time.monotonic() + 0.05)):
            info["ready"] = True
            info["line_reader_is_not_shell"] = fg != session.pid
            return info
    info["ready"] = False
    return info


def send_standin(session, content):
    """Post-change EXTPROC (decisions 37-38): nothing is written before the gate; after release, the change and the
    consumption of the filler, set EXTPROC, write the framed wire image, wait for processing, clear only our bit."""
    ctx = CUR
    ctx.attach(session)
    detail = ctx.detail

    def finish(watchdog=0):
        info = wait_ready(session, ctx)
        detail["reader_state"] = info
        if not info.get("ready"):
            ctx.setup_invalid = "reader not ready after the gate was released"
            return
        session.bracketed = ctx.reader in held.BRACKETED   # the published primary framing, as for the prototype
        status, d2, fin = held.send_extproc(session, content)
        detail["sender_status"] = status
        fin(5)
        detail.update(d2)   # after the wait: the reader's changes and clears are written into d2 by fin()
    return "delivered", detail, finish


def send_defer(session, content):
    """Supplementary (decision 35): the prototype refuses at the gate; after release, once the reader is ready and
    capacity is available, insert once."""
    ctx = CUR
    ctx.attach(session)
    want = len(ctx.filler) + len(ctx.prefix)
    st = ctx.settled_state()
    ctx.detail["queue_state"] = st
    if st is None or st[2] != want or st[0] or st[1]:
        ctx.setup_invalid = f"queue not as written: state {st}, expected read queue {want}"
        return "delivered", ctx.detail, lambda w=0: None
    wire = literal.frame(session, content)
    ctx.admit(wire, SENDER_DEADLINE)
    ctx.wait_sender(SENDER_DEADLINE)
    first = {"refused": ctx.detail["refused"], "accepted": ctx.detail["accepted"], "calls": ctx.detail["calls"]}
    ctx.detail["first_attempt"] = first
    ctx.gate_state()
    if not first["refused"]:
        ctx.anomaly = "the full-queue canonical insertion was not refused"

    def finish(watchdog=0):
        info = wait_ready(session, ctx)
        ctx.detail["reader_state"] = info
        if not info.get("ready"):
            ctx.setup_invalid = "reader not ready after the gate was released"
            return
        ctx.sender_stalled = False
        ctx.detail["state_before_resubmit"] = info["lit"]
        ctx.admit(wire, SENDER_DEADLINE)
        ctx.wait_sender(SENDER_DEADLINE)
        ctx.detail["second_attempt"] = {"accepted": ctx.detail["accepted"], "calls": ctx.detail["calls"]}
        session.settle(1)
    return "delivered", ctx.detail, finish


def send_postchange(session, content):
    """Matched replay (decision 34): the prototype's insertion, made after the gate is released, the settings change has
    happened and the filler is consumed, which is when the stand-in writes. Nothing is attempted before the gate."""
    ctx = CUR
    ctx.attach(session)

    def finish(watchdog=0):
        info = wait_ready(session, ctx)
        ctx.detail["reader_state"] = info
        if not info.get("ready"):
            ctx.setup_invalid = "reader not ready after the gate was released"
            return
        session.bracketed = ctx.reader in held.BRACKETED
        wire = literal.frame(session, content)
        ctx.detail["state_before_insert"] = info["lit"]
        ctx.admit(wire, SENDER_DEADLINE)
        ctx.wait_sender(SENDER_DEADLINE)
        ctx.detail["state_after_insert"] = lit_state(session.master)
        session.settle(1)
    return "delivered", ctx.detail, finish


held.SENDERS.update({"prototype": send_prototype, "standin": send_standin, "defer": send_defer,
                     "postchange": send_postchange})


def deliver_prototype(session, content):
    """Ordinary matrix: the literal-insertion sender with the reader running; waits for completion and for the tty to
    process what was accepted before literal.run_trial's settling and commit."""
    ctx = CUR
    ctx.attach(session)
    wire = literal.frame(session, content)
    ctx.admit(wire, SENDER_DEADLINE)
    ctx.wait_sender(SENDER_DEADLINE)
    ctx.gate_state()
    end = time.monotonic() + 3.0
    st = lit_state(session.master)
    while st is not None and (st[0] or st[1]) and time.monotonic() < end and not ctx.sender_stalled:
        session.pump(0.005)
        st = lit_state(session.master)
    ctx.detail["state_before_commit"] = st
    status = "refused" if ctx.detail.get("refused") else "delivered"
    return status, ctx.detail


# ---- trial rows

def base_row(spec):
    return {"id": spec["id"], "arm": spec["arm"], "queue": spec["queue"], "reader": spec["reader"],
            "transition": spec["transition"], "paste": spec["paste"], "sender": spec["sender"], "rep": spec["rep"],
            "attempt": spec.get("attempt", 1), "kernel": os.uname().release}


def judged(row, ctx):
    """Validity, stall cause and the evidence fields, from the harness row and the trial context."""
    row["validity"] = "valid"
    if row.get("outcome") == "invalid":
        row["validity"] = "invalid"
        row["invalid_reason"] = row.get("note", "setup")
    if ctx is not None:
        if ctx.setup_invalid:
            row.update(outcome="invalid", validity="invalid", invalid_reason=ctx.setup_invalid)
        d = ctx.detail
        row["accepted_bytes"] = d.get("accepted")
        row["paste_state"] = d.get("paste_state", "-")
        row["pending_at_gate"] = d.get("pending_at_gate")
        row["processed_at_gate"] = d.get("processed_at_gate")
        row["incomplete"] = ctx.incomplete
        if ctx.monitor is not None:
            row["stopped_samples"] = stopped_evidence(ctx)
        row.update(ctx.trace.dump())
        if row["validity"] == "valid":
            if ctx.sender_stalled and row.get("outcome") in ("literal", "altered"):
                row["outcome"] = "stalled"
            if row.get("outcome") == "stalled":
                row["stall_cause"] = ("sender" if ctx.sender_stalled else "flow-stop" if ctx.monitor is not None and ctx.monitor.stopped_ever else "reader")
        if ctx.anomaly:
            row.update(anomaly=ctx.anomaly, validity="infra")
    return row


def run_matrix_spec(spec, workroot):
    global CUR
    arm, queue, reader, transition, paste, sender = (spec[k] for k in ("arm", "queue", "reader", "transition", "paste", "sender"))
    arm = spec.get("via", arm)   # a relabelled re-run dispatches as the arm it repeats
    CUR = ctx = None
    if arm.startswith("calibration"):
        if queue == "-":
            row = literal.trial(reader, paste, sender, workroot)
        else:
            row = held.trial(reader, transition, paste, sender, workroot, "early", "expected", queue)
    elif arm == "prototype-ordinary":
        CUR = ctx = Ctx(reader, "-")
        row = {"history": "matrix", "reader": reader, "payload": paste, "comparator": "prototype",
               "content": literal.describe(literal.PAYLOADS[paste]), "kernel": os.uname().release}
        row = literal.run_trial(row, reader, literal.PAYLOADS[paste], deliver_prototype, workroot)
    else:
        name = {"prototype-held": "prototype", "extproc-post-change": "standin", "supplementary-readline": "defer",
                "replay-postchange": "postchange"}[arm]
        CUR = ctx = Ctx(reader, queue)
        row = held.trial(reader, transition, paste, name, workroot, "early", "expected", queue)
        ctx.final()
    out = base_row(spec)
    out.update({k: row.get(k) for k in ("outcome", "note", "delivery", "wire_len", "framed", "value_text", "unsubmitted_lines",
                                        "statuses_before_commit", "statuses_after_commit", "finished", "settings_inspected",
                                        "settings_before_commit", "settings_final", "output_tail", "gate_opened",
                                        "unread_at_send", "queue_after_send") if k in row})
    out["detail"] = (ctx.detail if ctx else row.get("detail"))
    if ctx is not None:
        ctx.final()
    return judged(out, ctx), ctx


# ---- positive controls (decision 36)

def positive_control(spec, workroot):
    queue, reader = spec["queue"], spec["reader"]
    shell, command, commit, kind = literal.READERS[reader]
    workdir = tempfile.mkdtemp(dir=workroot)
    row = base_row(spec)
    session = literal.Session(shell, workdir)
    ctx = Ctx(reader, queue)
    try:
        if not session.settle(10):
            row.update(outcome="invalid", validity="invalid", invalid_reason="shell never settled")
            return row
        if queue == "-":
            own = command.replace("{D}", workdir).encode() if command else None
            if own:
                session.write(own + b"\r")
                if not session.settle(10):
                    row.update(outcome="invalid", validity="invalid", invalid_reason="reader never settled")
                    return row
        else:
            os.mkfifo(f"{workdir}/gate")
            filler, prefix = ctx.filler, ctx.prefix
            session.write(held.typed_line(reader, "noop", workdir, skip=bool(filler)) + b"\r")
            if not held.gate_blocked(session, session.pid):
                row.update(outcome="invalid", validity="invalid", invalid_reason="the shell never blocked at the gate")
                return row
            session.write(filler + prefix)
            held.quiet(session)
        poller = select.poll()
        poller.register(session.slave, select.POLLOUT)
        before = output_stopped(session, poller)
        session.write(b"\x13")
        session.pump(0.05)
        stopped = output_stopped(session, poller)
        out0 = session.output_bytes
        session.write(b"q")
        session.pump(0.15)
        echo_blocked = session.output_bytes == out0
        session.write(b"\x11")
        session.pump(0.1)
        restarted = not output_stopped(session, poller)
        session.pump(0.3)
        row.update(pre_stopped=before, stop_seen=stopped, restart_seen=restarted, echo_blocked_while_stopped=echo_blocked,
                   echo_after_restart=session.output_bytes > out0, validity="valid",
                   outcome="literal" if stopped and restarted and not before else "altered",
                   settings=literal.settings(termios.tcgetattr(session.master)))
        return row
    finally:
        session.close()
        shutil.rmtree(workdir, ignore_errors=True)


# ---- the schedule

def read_trials(path):
    with open(path, newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def schedule(trials_path, only_rep=None, label=None):
    """Blocks in order: {(arm, queue): [spec, ...]}, each block's (cell, repetition) pairs shuffled by a generator seeded
    with SEED (decision 43: one arm at one queue level per block)."""
    cells = OrderedDict()
    for r in read_trials(trials_path):
        arm = r["arm"]
        key = (arm, r["queue"])
        cells.setdefault(key, []).append(r)
    out = OrderedDict()
    for key in BLOCK_ORDER:
        rs = cells.get(key)
        if not rs or (label and key[0] != "extproc-post-change"):   # a relabelled re-run repeats the stand-in arm only
            continue
        items = [(r, rep) for r in rs for rep in range(1, int(r["reps"]) + 1)]
        random.Random(SEED).shuffle(items)
        if only_rep:
            items = [(r, rep) for r, rep in items if rep == only_rep]
        specs = []
        for r, rep in items:
            tr = r["transition"]
            arm = label or r["arm"]
            specs.append({"id": "|".join([arm, r["queue"], r["reader"], tr, r["paste"], r["sender"], f"r{rep}"]),
                          "arm": arm, "via": r["arm"], "queue": r["queue"], "reader": r["reader"], "transition": tr,
                          "paste": r["paste"], "sender": r["sender"], "rep": rep})
        out[(label or key[0], key[1])] = specs
    return out


def watchdog_handler(signum, frame):
    raise Watchdog()


def run_spec(spec, workroot):
    """One attempt, with the hard watchdog; always returns a row."""
    signal.signal(signal.SIGALRM, watchdog_handler)
    signal.setitimer(signal.ITIMER_REAL, WATCHDOG)
    start = time.time()
    global CUR
    CUR = None
    try:
        if spec["arm"] == "positive-control":
            row = positive_control(spec, workroot)
        else:
            row, ctx = run_matrix_spec(spec, workroot)
        if row.get("validity") is None:
            row["validity"] = "valid"
    except Watchdog:
        row = {**base_row(spec), "outcome": "invalid", "validity": "infra", "invalid_reason": f"watchdog {WATCHDOG}s"}
    except Exception as exc:  # the harness raised: an infrastructure failure, not an outcome
        row = {**base_row(spec), "outcome": "invalid", "validity": "infra",
               "invalid_reason": f"{type(exc).__name__}: {exc}", "traceback": traceback.format_exc()[-1200:]}
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        if CUR is not None:
            CUR.abort()
    row["attempt"] = spec.get("attempt", 1)
    row["elapsed"] = round(time.time() - start, 2)
    return row


def run_chunk(specs, out, workroot):
    anomalies = 0
    with open(out, "a") as sink:
        for spec in specs:
            row = run_spec(spec, workroot)
            if row["validity"] != "valid":
                sink.write(json.dumps(row) + "\n")
                sink.flush()
                if row["validity"] == "invalid" or row.get("invalid_reason", "").startswith("watchdog"):
                    spec = {**spec, "attempt": 2}
                    row = run_spec(spec, workroot)
            anomalies += "anomaly" in row
            sink.write(json.dumps(row) + "\n")
            sink.flush()
            print(spec["id"], row.get("outcome"), row.get("validity"), flush=True)
    return anomalies


def main(argv):
    def opt(name, default=None):
        return argv[argv.index(name) + 1] if name in argv else default
    trials = opt("--trials", str(HERE.parents[2] / "evidence" / "kernel-tty" / "prereg" / "trials.tsv"))
    if argv[:1] == ["list"]:
        for key, specs in schedule(trials).items():
            print(key[0], key[1], len(specs))
        return 0
    if argv[:1] == ["replay"]:
        # Matched replays of named cells: --cells 'queue,reader,transition,paste;...' --arm replay-postchange --reps N
        cells = [c.split(",") for c in opt("--cells").split(";")]
        specs = [{"id": "|".join(["replay-postchange", q, r, t, p, "postchange", f"r{rep}"]), "arm": opt("--arm", "replay-postchange"),
                  "queue": q, "reader": r, "transition": t, "paste": p, "sender": "postchange", "rep": rep}
                 for rep in range(1, int(opt("--reps", "3")) + 1) for q, r, t, p in cells]
        workroot = tempfile.mkdtemp(prefix="replay-")
        try:
            run_chunk(specs, opt("--out"), workroot)
        finally:
            shutil.rmtree(workroot, ignore_errors=True)
        return 0
    if argv[:1] != ["run"]:
        print(__doc__)
        return 2
    blocks = schedule(trials, int(opt("--only-rep", "0")) or None, opt("--label"))
    specs = blocks[(opt("--label") or opt("--arm"), opt("--queue", "-"))]
    start, count = int(opt("--start", "0")), int(opt("--count", str(len(specs))))
    j, jobs = (int(x) for x in opt("--shard", "0/1").split("/"))
    mine = specs[start:start + count][j::jobs]
    resource.setrlimit(resource.RLIMIT_FSIZE, (512 << 20, 512 << 20))
    workroot = tempfile.mkdtemp(prefix="campaign-")
    try:
        anomalies = run_chunk(mine, opt("--out"), workroot)
    finally:
        shutil.rmtree(workroot, ignore_errors=True)
    return 3 if anomalies else 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
