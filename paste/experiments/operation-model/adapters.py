"""Delivery paths for the operation-model rig, swappable under one controller interface.

    plain-pty    one write of the framed content to a pty master; the recipient reads its slave
    broker       a recipient-bound relay: content goes in lines, each only after the recipient took
                 the last, and it stops and reports when the recipient is replaced or interrupted
    message      operations as messages on a SOCK_SEQPACKET channel, validated at the application

The BSD remote-record path is a C program (bsdrecord.c) that emits this trace format on OpenBSD,
where the guest has no Python; its rows are judged by the same functions.

Every adapter exposes the same controller calls: start, authorize, paste, type_key, hold, release,
wait_reached, settle, drain, finish. The path decides what its acknowledgement claims: pty paths
report what they know when their write returns (evidence transport-receipt), the message path
takes the recipient's own report (evidence application-effect).
"""

import fcntl
import json
import os
import pty
import select
import socket
import subprocess
import sys
import termios
import time
from pathlib import Path

from observe import Link, Trace, derive_discards, describe, length

HERE = Path(__file__).resolve().parent
RECIPIENT = str(HERE / "recipient.py")
START, END = b"\x1b[200~", b"\x1b[201~"


class Unsupported(Exception):
    """The adapter cannot run on this system, or cannot hold the requested point."""


class Adapter:
    name = level = facility = ""
    obligations = ()
    holds = ()  # barrier points this adapter can hold

    def __init__(self, trace=None, *, front="term", mode="raw", bracketed=True, noflsh=False, validate=True,
                 limit=None, isig=True, chunk=4096, split_marker=False):
        self.trace = trace or Trace()
        self.spec = {"front": front, "mode": mode, "bracketed": bracketed, "noflsh": noflsh, "isig": isig, "validate": validate,
                     "chunk": chunk, "recipient": "r1"}
        if limit is not None:
            self.spec.update(app="stream", limit=limit)
        self.split_marker = split_marker
        self.recipient = "r1"
        self.interaction = "i0"
        self.sent_keys, self.local_held, self.relay = 0, set(), []
        self.token, self.child = 0, None
        self.tokens_seen = set()

    # ---- metadata for the row
    def meta(self):
        return {"adapter": self.name, "level": self.level, "facility": self.facility,
                "obligations": list(self.obligations), "holds": list(self.holds)}

    # ---- process plumbing
    def spawn_args(self):
        """Create the control and observation pipes and return the fds the child must inherit."""
        ctrl_r, self.ctrl_w = os.pipe()
        self.obs_r, obs_w = os.pipe()
        for fd in (ctrl_r, obs_w):
            os.set_inheritable(fd, True)
        self.spec.update(ctrl=ctrl_r, obs=obs_w)
        self.link = Link(self.obs_r, self.trace, self.recipient)
        return ctrl_r, obs_w

    def fds(self):
        return [self.obs_r]

    def pump(self, timeout=0.0):
        """Serve the recipient's events and any other readable source, once."""
        ready = select.select(self.fds(), [], [], timeout)[0]
        for fd in ready:
            self.serve(fd)
        self.link.pump(0)
        return bool(ready)

    def serve(self, fd):
        if fd == self.obs_r:
            self.link.pump(0)

    def wait(self, predicate, reason, watchdog=10.0):
        end = time.monotonic() + watchdog
        while True:
            self.pump(0)
            if predicate():
                return
            if time.monotonic() > end:
                raise TimeoutError(reason)
            if self.link.closed and not predicate():
                self.pump(0)
                if predicate():
                    return
                raise TimeoutError(f"{reason} (recipient closed)")
            self.pump(0.05)

    def control(self, **cmd):
        os.write(self.ctrl_w, (json.dumps(cmd) + "\n").encode())

    def seen(self, ev, **match):
        return [e for e in self.trace.events if e["ev"] == ev and all(e.get(k) == v for k, v in match.items())]

    def fence(self):
        """Everything sent to the recipient before this call has been handled."""
        self.token += 1
        token = self.token
        self.control(cmd="ping", token=token)
        self.wait(lambda: any(e.get("token") == token for e in self.trace.events if e["ev"] == "pong"),
                  "recipient did not answer a fence")

    # ---- barriers
    def hold(self, point):
        if point not in self.holds:
            self.trace.emit("barrier.refused", point=point)
            raise Unsupported(f"{self.name} cannot hold {point}")
        self.trace.emit("barrier.held", point=point)
        if point in self.local_points():
            self.local_held.add(point)
        else:
            self.control(cmd="hold", point=point)

    def local_points(self):
        return ()

    def wait_reached(self, point):
        if point in self.local_held:
            return
        self.wait(lambda: any(e.get("point") == point for e in self.seen("barrier.reached")),
                  f"nothing reached {point}")

    def release(self, point):
        self.trace.emit("barrier.released", point=point)
        if point in self.local_held:
            self.local_held.discard(point)
            self.on_release(point)
        else:
            self.control(cmd="release", point=point)
            self.fence()

    def on_release(self, point):
        pass

    # ---- operations
    def assumed_rules(self):
        rules = {"recipient": self.recipient, "interaction": self.interaction, "validate": self.spec["validate"]}
        if self.spec["front"] == "term":
            rules.update({"line-editing": self.spec["mode"] == "canonical", "interrupt-keys": self.spec["isig"],
                          "echo": self.spec["mode"] == "canonical", "quoting": self.spec["mode"] == "canonical",
                          "flush-on-interrupt": not self.spec["noflsh"]})
        return rules

    def authorize(self, op, content):
        self.trace.emit("op.authorized", op=op, recipient=self.recipient, interaction=self.interaction,
                        content=describe(content), extent=len(content), rules=self.assumed_rules())

    def acknowledge(self, op, status, extent, evidence, rules=None):
        self.trace.emit("op.acknowledged", op=op, status=status, extent=extent, evidence=evidence,
                        rules=rules or self.assumed_rules())

    def scope(self, op):
        self.control(cmd="scope", op=op)

    def end_scope(self):
        self.control(cmd="scope_end")
        self.fence()

    def new_interaction(self, name, reason="controller"):
        self.interaction = name
        self.control(cmd="interaction", name=name, reason=reason)
        self.fence()

    def set(self, setting, value):
        self.control(cmd="set", setting=setting, value=value)
        self.fence()

    def undo(self):
        self.control(cmd="undo")
        self.fence()

    def drain(self):
        """The recipient has read everything that is readable by it now."""
        before = len(self.seen("drained"))
        self.control(cmd="drain")
        self.wait(lambda: len(self.seen("drained")) > before, "recipient did not drain")

    def nread(self):
        return sum(length(e["data"]) for e in self.trace.events if e["ev"] == "path.read")

    def settle(self, expected=None):
        raise Unsupported(f"{self.name} has no settle")

    def finish(self):
        self.control(cmd="snapshot", final=True)
        self.fence()
        self.control(cmd="quit")
        self.close()
        derived = derive_discards(self.trace.events)
        if derived:
            self.trace.emit(derived.pop("ev"), **derived)
        self.trace.emit("trace.end", released=not (
            {e["point"] for e in self.trace.events if e["ev"] == "barrier.held"}
            - {e["point"] for e in self.trace.events if e["ev"] == "barrier.released"}))

    def close(self):
        raise NotImplementedError


class PtyAdapter(Adapter):
    """Shared by the paths that end at a pty master."""

    def start(self):
        ctrl_r, obs_w = self.spawn_args()
        pid, self.master = pty.fork()
        if pid == 0:
            try:
                os.execv(sys.executable, [sys.executable, "-I", RECIPIENT, json.dumps(self.spec)])
            finally:
                os._exit(127)
        self.child = pid
        os.close(ctrl_r)
        os.close(obs_w)
        os.set_blocking(self.master, False)
        self.slave = os.open(os.ptsname(self.master), os.O_RDWR | os.O_NOCTTY)
        self.wait(lambda: self.seen("ready"), "recipient never became ready")
        return self

    def fds(self):
        return [self.obs_r, self.master]

    def serve(self, fd):
        if fd == self.master:
            try:
                data = os.read(self.master, 65536)
            except (BlockingIOError, OSError):
                return
            if data:
                self.trace.emit("echo.emitted", data=describe(data))
        else:
            super().serve(fd)

    def wire(self, content):
        """The bytes a terminal sends for content: framed when the recipient asks for brackets, and
        for a canonical reader the terminating newline that commits the line."""
        if self.spec["mode"] == "canonical":
            return content + b"\n"
        return START + content + END if self.spec["bracketed"] else content

    def write(self, data, op=None):
        """One write to the master. The receipt is the count the write accepted."""
        self.trace.emit("path.offer", path=self.name, data=describe(data), op=op)
        while True:
            try:
                accepted = os.write(self.master, data)
                break
            except BlockingIOError:
                self.pump(0.01)
        self.trace.emit("path.receipt", path=self.name, accepted=accepted, op=op)
        return accepted

    def inq(self):
        buffer = bytearray(4)
        fcntl.ioctl(self.slave, termios.FIONREAD, buffer, True)
        return int.from_bytes(buffer, sys.byteorder)

    def settle(self, expected=None):
        """Wait for the kernel to finish interpreting what was written. The kernel gives no event
        for this, so this is the one place the rig polls: it waits until the unread count equals
        expected, or, when expected is None, has not changed for five consecutive polls of 5 ms
        (E1 measured the worker at 12.1 ms at most). Rows carry settled_by."""
        if expected is not None:
            self.wait(lambda: self.inq() == expected, f"input queue never reached {expected}")
            return
        last, stable = -1, 0
        while stable < 5:
            now = self.inq()
            stable = stable + 1 if now == last else 0
            last = now
            self.pump(0.005)

    def type_key(self, data):
        self.sent_keys += 1
        self.trace.emit("input.sent", key=data.hex(), ordinal=self.sent_keys)
        self.write(data)

    def fill_input(self, size=4095):
        """Hold delivery in the kernel: with the reader held at before:read, write size filler bytes so
        the line discipline's input queue is full (4095 bytes on Linux). Whatever is written next waits
        unprocessed in the pty's buffer, so the settings in force when the reader finally reads are the
        ones that interpret it. The filler is not an operation; it is recorded as filler."""
        data = b"." * size
        self.trace.emit("path.offer", path=self.name, data=describe(data), filler=True)
        accepted = os.write(self.master, data)
        self.trace.emit("path.receipt", path=self.name, accepted=accepted, filler=True)
        self.settle(expected=accepted)
        self.control(cmd="skip", n=accepted)
        self.control(cmd="snapshot")
        self.fence()

    def close(self):
        for _ in range(100):
            try:
                if os.waitpid(self.child, os.WNOHANG)[0]:
                    break
            except ChildProcessError:
                break
            self.pump(0.02)
        else:
            os.kill(self.child, 9)
            os.waitpid(self.child, 0)
        self.pump(0)
        for fd in (self.master, self.slave, self.ctrl_w, self.obs_r):
            os.close(fd)


class PlainPty(PtyAdapter):
    name, level, facility = "plain-pty", "kernel", "pty-master-write"
    obligations = ("sender frames with the reader's paste markers", "sender cannot learn reader settings in force")
    holds = ("before:read", "after:read", "before:interpret", "before:apply", "after:apply")

    def paste(self, op, content, *, ack="receipt"):
        """Write the whole framed content in one write, as a terminal emulator does."""
        self.authorize(op, content)
        self.scope(op)
        self.fence()
        wire = self.wire(content)
        pieces = [START, wire[len(START):]] if self.split_marker and self.spec["bracketed"] else [wire]
        accepted = sum(self.write(piece, op) for piece in pieces)
        self.trace.emit("op.submitted", op=op, route=self.name, extent_offered=len(wire), ack_from="receipt",
                        rules=self.assumed_rules())
        if ack == "receipt":
            # What a paste command reports: the write returned.
            full = accepted == len(wire)
            self.acknowledge(op, "applied" if full else "partial", len(content) if full else 0, "transport-receipt")
        return accepted


class Broker(PtyAdapter):
    name, level, facility = "broker", "session", "recipient-bound-relay"
    obligations = ("relay stays between sender and pty", "relay tracks reader consumption", "relay detects replacement")
    holds = PlainPty.holds + ("before:transfer",)

    def local_points(self):
        return ("before:transfer",)

    def paste(self, op, content, *, ack="receipt"):
        """Send the content a line at a time. Each line goes only after the recipient has read the
        one before, and the relay stops, flushes what is unread and closes the frame if the recipient
        is interrupted or replaced."""
        self.authorize(op, content)
        self.scope(op)
        self.fence()
        wire = self.wire(content)
        pieces = wire.splitlines(keepends=True) if self.spec["mode"] == "raw" else [wire]
        self.relay = [(op, piece) for piece in pieces]
        self.pending_ack = (op, content, ack)
        self.trace.emit("op.submitted", op=op, route=self.name, extent_offered=len(wire), ack_from="receipt",
                        rules=self.assumed_rules())
        if "before:transfer" in self.local_held:
            self.trace.emit("barrier.reached", point="before:transfer")
            return
        self.transfer()

    def on_release(self, point):
        if point == "before:transfer":
            self.transfer()

    def transfer(self):
        op, content, ack = self.pending_ack
        written, signals = 0, len(self.seen("signal.caught"))
        gone = lambda: self.seen("recipient.exited") or self.seen("recipient.changed")  # noqa: E731
        status = "applied"
        for index, (_, piece) in enumerate(self.relay):
            if gone():
                status = "expired"
                break
            self.write(piece, op)
            written += len(piece)
            self.wait(lambda: self.nread() >= written or len(self.seen("signal.caught")) > signals or gone(),
                      "recipient neither read the line nor was interrupted")
            if len(self.seen("signal.caught")) > signals:
                self.settle()
                termios.tcflush(self.slave, termios.TCIFLUSH)
                self.write(END, op) if self.spec["bracketed"] and index < len(self.relay) - 1 else None
                status = "discarded"
                break
        self.relay = []
        if ack == "receipt":
            self.acknowledge(op, status, len(content) if status == "applied" else 0, "transport-receipt")


class Message(Adapter):
    name, level, facility = "message", "application", "seqpacket-channel"
    obligations = ("sender carries operation, recipient and interaction", "receiver validates at effect")
    holds = ("before:transfer", "before:read", "after:read", "before:interpret", "before:apply", "before:acknowledge")

    def __init__(self, trace=None, **spec):
        super().__init__(trace, front="message", mode="message", **spec)
        self.queued = []

    def local_points(self):
        return ("before:transfer",)

    def start(self):
        ctrl_r, obs_w = self.spawn_args()
        self.sock, child_sock = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        os.set_inheritable(child_sock.fileno(), True)
        self.spec["sock"] = child_sock.fileno()
        self.child = subprocess.Popen([sys.executable, "-I", RECIPIENT, json.dumps(self.spec)],
                                      pass_fds=[ctrl_r, obs_w, child_sock.fileno()])
        os.close(ctrl_r)
        os.close(obs_w)
        child_sock.close()
        self.sock.setblocking(False)
        self.wait(lambda: self.seen("ready"), "recipient never became ready")
        return self

    def fds(self):
        return [self.obs_r, self.sock.fileno()]

    def serve(self, fd):
        if fd == self.sock.fileno():
            try:
                data = self.sock.recv(65536)
            except BlockingIOError:
                return
            if data:
                ack = json.loads(data)
                self.acknowledge(ack["op"], ack["status"], ack["extent"], "application-effect", ack["rules"])
        else:
            super().serve(fd)

    def paste(self, op, content):
        self.authorize(op, content)
        message = {"type": "paste", "op": op, "recipient": self.recipient, "interaction": self.interaction,
                   "data": content.hex()}
        self.trace.emit("op.submitted", op=op, route=self.name, extent_offered=len(content),
                        ack_from="application", rules=self.assumed_rules())
        if "before:transfer" in self.local_held:
            self.queued.append(message)
            self.trace.emit("barrier.reached", point="before:transfer")
            return
        self.send(message)

    def send(self, message):
        data = json.dumps(message).encode()
        self.trace.emit("path.offer", path=self.name, data=describe(data), op=message.get("op"))
        accepted = self.sock.send(data)
        self.trace.emit("path.receipt", path=self.name, accepted=accepted, op=message.get("op"))

    def on_release(self, point):
        for message in self.queued:
            self.send(message)
        self.queued = []

    def type_key(self, data):
        self.sent_keys += 1
        self.trace.emit("input.sent", key=data.hex(), ordinal=self.sent_keys)
        self.send({"type": "key", "data": data.hex(), "ordinal": self.sent_keys})

    def settle(self, expected=None):
        self.fence()

    def close(self):
        self.child.wait(timeout=10)
        self.pump(0)
        self.sock.close()
        os.close(self.ctrl_w)
        os.close(self.obs_r)


ADAPTERS = {"plain-pty": PlainPty, "broker": Broker, "message": Message}
