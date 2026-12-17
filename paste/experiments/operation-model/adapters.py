"""Delivery paths for the operation-model rig, swappable under one controller interface.

    plain-pty    one write of the framed content to a pty master; the recipient reads its slave
    broker       a recipient-bound relay: content goes in lines, each only after the recipient took
                 the last, bound to the foreground process group it saw at authorization; it stops,
                 flushes what is unread and reports when that group loses the foreground or the
                 recipient is interrupted
    message      operations as messages on a SOCK_SEQPACKET endpoint per recipient instance, closed
                 with the instance (an exclusive endpoint); the application validates at effect
    message-shared
                 one SOCK_SEQPACKET channel per view that children and successors inherit, as they
                 inherit a tty; binding is left to the application, which validates recipient and
                 interaction at effect
    message-unvalidated, message-shared-unvalidated
                 the same endpoints with an application that does not validate

The BSD remote-record path is a C program (bsdrecord.c) that emits this trace format on OpenBSD,
where the guest has no Python; its rows are judged by the same functions.

Every adapter exposes the same controller calls: start, authorize, paste, type_key, hold, release,
wait_reached, settle, drain, finish, and for histories with several recipient instances
spawn_child, take_back, suspend, resume, quit, successor and exec_instance. A call addresses the
instance the controller believes holds the foreground (self.recipient) unless it names another.
The path decides what its acknowledgement claims: pty paths report what they know when their write
returns (evidence transport-receipt), the message paths take the recipient's own report (evidence
application-effect).
"""

import fcntl
import json
import os
import pty
import select
import signal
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


class Peer:
    """One recipient instance: its control pipe and its observation link. An exec'd instance shares
    the pipes of the one it replaced."""

    def __init__(self, rid, ctrl_w, obs_r, link):
        self.id, self.ctrl_w, self.obs_r, self.link = rid, ctrl_w, obs_r, link
        self.pid, self.alive, self.stopped, self.parent = None, True, False, None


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
        self.interactions = {"r1": "i0"}
        self.sent_keys, self.local_held, self.relay = 0, set(), []
        self.token, self.child = 0, None
        self.peers, self.children, self.tracked = {}, [], 0
        self.scope_op, self.keymap = None, {}

    @property
    def interaction(self):
        return self.interactions.get(self.recipient, "i0")

    @interaction.setter
    def interaction(self, name):
        self.interactions[self.recipient] = name

    # ---- metadata for the row
    def meta(self):
        return {"adapter": self.name, "level": self.level, "facility": self.facility,
                "obligations": list(self.obligations), "holds": list(self.holds)}

    # ---- process plumbing
    def new_peer(self, rid):
        """Create the control and observation pipes for an instance and return the fds it must
        inherit (ctrl read end, obs write end)."""
        ctrl_r, ctrl_w = os.pipe()
        obs_r, obs_w = os.pipe()
        for fd in (ctrl_r, obs_w):
            os.set_inheritable(fd, True)
        os.set_blocking(ctrl_w, False)
        self.peers[rid] = Peer(rid, ctrl_w, obs_r, Link(obs_r, self.trace, rid))
        self.interactions.setdefault(rid, "i0")
        return ctrl_r, obs_w

    def spawn_args(self):
        ctrl_r, obs_w = self.new_peer(self.recipient)
        self.spec.update(ctrl=ctrl_r, obs=obs_w)
        return ctrl_r, obs_w

    @property
    def link(self):
        return self.peers[self.recipient].link

    @property
    def ctrl_w(self):
        return self.peers[self.recipient].ctrl_w

    def live(self):
        """Instances that can answer: alive and not stopped, one per process."""
        seen, out = set(), []
        for p in self.peers.values():
            if p.alive and not p.stopped and not p.link.closed and p.obs_r not in seen:
                seen.add(p.obs_r)
                out.append(p)
        return out

    def fds(self):
        return sorted({p.obs_r for p in self.peers.values() if not p.link.closed})

    def pump(self, timeout=0.0):
        """Serve the recipients' events and any other readable source, once."""
        ready = select.select(self.fds(), [], [], timeout)[0]
        for fd in ready:
            self.serve(fd)
        for p in list(self.peers.values()):
            p.link.pump(0)
        self.track()
        self.advance()
        return bool(ready)

    def track(self):
        """Record pids from ready; an instance that reported its end is no longer addressed."""
        events = self.trace.events
        for e in events[self.tracked:]:
            peer = self.peers.get(e.get("recipient"))
            if peer is None or e.get("src") != "recipient":
                continue
            if e["ev"] == "ready":
                peer.pid = e.get("pid")
            elif e["ev"] == "recipient.exited":
                peer.alive = False
        self.tracked = len(events)

    def advance(self):
        """Paths with work in progress (the relay, queued messages) move it on here."""

    def serve(self, fd):
        for p in self.peers.values():
            if p.obs_r == fd:
                p.link.pump(0)
                return

    def wait(self, predicate, reason, watchdog=10.0):
        end = time.monotonic() + watchdog
        while True:
            self.pump(0)
            if predicate():
                return
            if time.monotonic() > end:
                raise TimeoutError(reason)
            if all(p.link.closed for p in self.peers.values()) and not predicate():
                self.pump(0)
                if predicate():
                    return
                raise TimeoutError(f"{reason} (recipient closed)")
            self.pump(0.05)

    def control(self, to=None, **cmd):
        """Send a command to one instance. False when it can no longer receive."""
        peer = self.peers[to or self.recipient]
        if not peer.alive:
            return False
        data = (json.dumps(cmd) + "\n").encode()
        while data:
            try:
                data = data[os.write(peer.ctrl_w, data):]
            except BlockingIOError:
                self.pump(0.01)
            except BrokenPipeError:
                peer.alive = False
                return False
        return True

    def broadcast(self, **cmd):
        seen = set()
        for p in self.peers.values():
            if p.alive and p.obs_r not in seen:
                seen.add(p.obs_r)
                self.control(p.id, **cmd)

    def seen(self, ev, **match):
        return [e for e in self.trace.events if e["ev"] == ev and all(e.get(k) == v for k, v in match.items())]

    def fence(self, to=None):
        """Everything sent to the instance before this call has been handled."""
        peer = self.peers[to or self.recipient]
        if not peer.alive or peer.stopped:
            return
        self.token += 1
        token = self.token
        if self.control(peer.id, cmd="ping", token=token):
            self.wait(lambda: any(e.get("token") == token for e in self.trace.events if e["ev"] == "pong")
                      or not peer.alive, "recipient did not answer a fence")

    def fence_all(self):
        for p in self.live():
            self.fence(p.id)

    # ---- barriers
    def hold(self, point, to=None):
        if point not in self.holds:
            self.trace.emit("barrier.refused", point=point)
            raise Unsupported(f"{self.name} cannot hold {point}")
        local = point in self.local_points()
        self.trace.emit("barrier.held", point=point, recipient=None if local else to or self.recipient)
        if local:
            self.local_held.add(point)
        else:
            self.control(to, cmd="hold", point=point)

    def local_points(self):
        return ()

    def wait_reached(self, point, to=None):
        if point in self.local_held:
            return
        rid = to or self.recipient
        self.wait(lambda: any(e.get("point") == point and e.get("recipient") == rid
                              for e in self.seen("barrier.reached")), f"nothing reached {point}")

    def release(self, point, to=None):
        local = point in self.local_held
        self.trace.emit("barrier.released", point=point, recipient=None if local else to or self.recipient)
        if local:
            self.local_held.discard(point)
            self.on_release(point)
        elif self.control(to, cmd="release", point=point):
            self.fence(to)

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

    def acknowledge(self, op, status, extent, evidence, rules=None, **extra):
        self.trace.emit("op.acknowledged", op=op, status=status, extent=extent, evidence=evidence,
                        rules=rules or self.assumed_rules(), **extra)

    def scope(self, op):
        """Bytes read from a tty carry no identity: every instance that could read them is told
        which operation they belong to."""
        self.scope_op = op
        self.broadcast(cmd="scope", op=op)

    def end_scope(self):
        self.scope_op = None
        self.broadcast(cmd="scope_end")
        self.fence_all()

    def new_interaction(self, name, reason="controller", to=None):
        self.interactions[to or self.recipient] = name
        self.control(to, cmd="interaction", name=name, reason=reason)
        self.fence(to)

    def set(self, setting, value):
        self.control(cmd="set", setting=setting, value=value)
        self.fence()

    def undo(self):
        self.control(cmd="undo")
        self.fence()

    def drain(self, to=None):
        """The instance has read everything that is readable by it now."""
        rid = to or self.recipient
        before = len(self.seen("drained", recipient=rid))
        if self.control(rid, cmd="drain"):
            self.wait(lambda: len(self.seen("drained", recipient=rid)) > before or not self.peers[rid].alive,
                      "recipient did not drain")

    def nread(self):
        return sum(length(e["data"]) for e in self.trace.events if e["ev"] == "path.read")

    def consumed(self):
        """Bytes any reader has taken, filler excluded."""
        return sum(length(e["data"]) - (e.get("filler") or 0) for e in self.trace.events if e["ev"] == "path.read")

    def settle(self, expected=None):
        raise Unsupported(f"{self.name} has no settle")

    def child_spec(self, rid, **extra):
        spec = {**self.spec, "recipient": rid, "scope": self.scope_op, "keymap": self.keymap, "hold": [],
                "skip": self.unread_filler()}
        for key in ("ctrl", "obs", "fdsock", "sock"):
            spec.pop(key, None)
        spec.update(extra)
        return spec

    def unread_filler(self):
        offered = sum(length(e["data"]) for e in self.trace.events if e["ev"] == "path.offer" and e.get("filler"))
        read = sum(e.get("filler") or 0 for e in self.trace.events if e["ev"] == "path.read")
        return max(offered - read, 0)

    # ---- several instances
    def spawn_child(self, rid, group="own", **extra):
        """The current instance starts a child instance and hands it the foreground ("own" group),
        or runs it in its own process group ("same"); it stops reading until take_back."""
        parent = self.recipient
        ctrl_r, obs_w = self.new_peer(rid)
        fds = [ctrl_r, obs_w] + self.endpoint_for_child(rid)
        socket.send_fds(self.fdsock, [b"f"], fds)
        self.control(parent, cmd="spawn", spec=self.child_spec(rid, **extra), group=group)
        for fd in fds:
            os.close(fd)
        self.peers[rid].parent = parent
        self.wait(lambda: self.seen("ready", recipient=rid) and self.seen("recipient.changed", to=rid),
                  f"{rid} never became ready")
        self.recipient = rid
        self.fence(parent)

    def endpoint_for_child(self, rid):
        return []

    def take_back(self, rid=None):
        """The parent waits for its child to exit or stop and takes the foreground back."""
        rid = rid or self.recipient
        parent = self.peers[rid].parent
        before = len(self.seen("recipient.changed", to=parent))
        self.control(parent, cmd="fg_back")
        self.wait(lambda: len(self.seen("recipient.changed", to=parent)) > before, f"{parent} did not take back")
        self.recipient = parent

    def suspend(self, by="signal"):
        """Stop the foreground child: by "signal" (sent from outside the tty, no flush) or by "key"
        (the suspend character through the tty, which the kernel answers by flushing its input
        unless told not to). The parent then takes the foreground back."""
        rid = self.recipient
        peer = self.peers[rid]
        if by == "key":
            self.write_control(b"\x1a")
        else:
            os.kill(peer.pid, signal.SIGTSTP)
        peer.stopped = True
        self.take_back(rid)

    def resume(self, rid):
        """The parent continues its stopped child in the foreground."""
        parent = self.peers[rid].parent
        before = len(self.seen("recipient.changed", to=rid))
        self.control(parent, cmd="resume")
        self.wait(lambda: len(self.seen("recipient.changed", to=rid)) > before, f"{rid} was not resumed")
        self.peers[rid].stopped = False
        self.recipient = rid
        self.fence(rid)

    def write_control(self, data):
        raise Unsupported(f"{self.name} carries no control characters")

    def quit(self, rid=None):
        """The instance ends, whatever it holds."""
        rid = rid or self.recipient
        self.control(rid, cmd="quit")
        self.wait(lambda: not self.peers[rid].alive, f"{rid} did not exit")
        pid = self.peers[rid].pid
        if pid in self.children:
            # Reaped, so the kernel has finished tearing down its session before anyone looks.
            os.waitpid(pid, 0)
            self.children.remove(pid)
        self.pump(0)

    def exec_instance(self, rid, **extra):
        """The current instance execs a new one in the same process (same pid and group)."""
        old = self.recipient
        fds = self.endpoint_for_child(rid)
        if fds:
            socket.send_fds(self.fdsock, [b"f"], fds)
        self.control(old, cmd="exec", spec=self.child_spec(rid, **extra), fds=bool(fds))
        for fd in fds:
            os.close(fd)
        peer = self.peers[old]
        self.peers[rid] = Peer(rid, peer.ctrl_w, peer.obs_r, peer.link)
        self.peers[rid].parent = peer.parent
        self.interactions.setdefault(rid, "i0")
        self.wait(lambda: self.seen("ready", recipient=rid), f"{rid} never became ready")
        peer.alive = False
        self.recipient = rid

    def finish(self):
        self.final_level()
        for p in self.peers.values():
            if p.alive and p.stopped and p.pid:
                os.kill(p.pid, signal.SIGCONT)
                p.stopped = False
        # Children first, so that no parent ends while its child still holds the foreground.
        for p in sorted(self.live(), key=lambda p: p.parent is None):
            self.control(p.id, cmd="quit")
        self.close()
        derived = derive_discards(self.trace.events)
        if derived:
            self.trace.emit(derived.pop("ev"), **derived)
        self.trace.emit("trace.end", released=not (
            {e["point"] for e in self.trace.events if e["ev"] == "barrier.held"}
            - {e["point"] for e in self.trace.events if e["ev"] == "barrier.released"}))

    def final_level(self):
        self.control(cmd="snapshot", final=True)
        self.fence()

    def reap(self):
        """Wait for every instance's events to end; kill what is left after a grace period."""
        for _ in range(100):
            if all(p.link.closed for p in self.peers.values()):
                break
            self.pump(0.02)
        for p in self.peers.values():
            if not p.link.closed and p.pid:
                try:
                    os.kill(p.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
        for pid in self.children:
            try:
                os.waitpid(pid, 0)
            except ChildProcessError:
                pass
        self.children = []
        self.pump(0)

    def close_pipes(self):
        for p in self.peers.values():
            for fd in (p.ctrl_w, p.obs_r):
                try:
                    os.close(fd)
                except OSError:
                    pass
        self.fdsock.close()

    def close(self):
        raise NotImplementedError


class PtyAdapter(Adapter):
    """Shared by the paths that end at a pty master."""

    def start(self):
        ctrl_r, obs_w = self.spawn_args()
        self.fdsock, child_fdsock = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        os.set_inheritable(child_fdsock.fileno(), True)
        self.spec["fdsock"] = child_fdsock.fileno()
        pid, self.master = pty.fork()
        if pid == 0:
            try:
                os.execv(sys.executable, [sys.executable, "-I", RECIPIENT, json.dumps(self.spec)])
            finally:
                os._exit(127)
        self.child = pid
        self.children.append(pid)
        os.close(ctrl_r)
        os.close(obs_w)
        child_fdsock.close()
        os.set_blocking(self.master, False)
        self.slave = os.open(os.ptsname(self.master), os.O_RDWR | os.O_NOCTTY)
        self.wait(lambda: self.seen("ready"), "recipient never became ready")
        return self

    def fds(self):
        return super().fds() + [self.master]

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

    def write_control(self, data):
        """A control character the user typed for its effect (not an unrelated key)."""
        self.write(data)
        self.settle()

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
        """An unrelated typed key. A one-byte key is registered with every instance first, so
        whichever reads it reports it with its ordinal; input.sent names the instance it was meant
        for."""
        self.sent_keys += 1
        if len(data) == 1:
            self.keymap[str(data[0])] = self.sent_keys
            self.broadcast(cmd="keymap", map={str(data[0]): self.sent_keys})
            self.fence_all()
        self.trace.emit("input.sent", key=data.hex(), ordinal=self.sent_keys, recipient=self.recipient)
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
        self.broadcast(cmd="skip", n=accepted)
        self.control(cmd="snapshot")
        self.fence_all()

    def successor(self, rid, **extra):
        """The current instance has ended; a new session takes the same tty as its controlling
        terminal, as a new shell or login on the same view would."""
        old = self.recipient
        ctrl_r, obs_w = self.new_peer(rid)
        spec = {**self.child_spec(rid, **extra), "ctrl": ctrl_r, "obs": obs_w, "fdsock": None}
        self.trace.emit("recipient.changed", **{"from": old, "to": rid, "foreground": True, "cause": "successor"})
        name = os.ptsname(self.master)
        pid = os.fork()
        if pid == 0:
            try:
                os.setsid()
                fd = os.open(name, os.O_RDWR)  # a session leader without a tty acquires this one
                for target in (0, 1, 2):
                    os.dup2(fd, target)
                os.execv(sys.executable, [sys.executable, "-I", RECIPIENT, json.dumps(spec)])
            finally:
                os._exit(127)
        self.children.append(pid)
        os.close(ctrl_r)
        os.close(obs_w)
        self.recipient = rid
        self.wait(lambda: self.seen("ready", recipient=rid), f"{rid} never became ready")

    def final_level(self):
        """What is left unread in the tty's input queue, measured on the controller's own fd for the
        slave so that it does not depend on any instance being alive."""
        self.trace.emit("queue.level", queue="input", bytes=self.inq(), final=True)

    def close(self):
        self.reap()
        for fd in (self.master, self.slave):
            os.close(fd)
        self.close_pipes()


class PlainPty(PtyAdapter):
    name, level, facility = "plain-pty", "kernel", "pty-master-write"
    obligations = ("sender frames with the reader's paste markers", "sender cannot learn reader settings in force")
    holds = ("before:read", "after:read", "before:interpret", "before:apply", "after:apply")

    def paste(self, op, content, *, ack="receipt"):
        """Write the whole framed content in one write, as a terminal emulator does."""
        self.authorize(op, content)
        self.scope(op)
        self.fence_all()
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
    """The relay sees what a real one can: the tty's foreground process group, read on the master
    (tcgetpgrp), and whether the bytes it wrote were taken (the readers' read events stand in for
    the input-queue and wait-channel polling of recipient-bound/broker.py). It checks the group
    before every write and whenever the controller pumps. before:observe keeps it out of the loop,
    as a relay that has not polled yet."""
    name, level, facility = "broker", "session", "recipient-bound-relay"
    obligations = ("relay stays between sender and pty", "relay tracks reader consumption",
                   "relay polls the foreground process group")
    holds = PlainPty.holds + ("before:transfer", "before:observe")

    def __init__(self, trace=None, **spec):
        super().__init__(trace, **spec)
        self.job = None

    def local_points(self):
        return ("before:transfer", "before:observe")

    def foreground(self):
        try:
            return os.tcgetpgrp(self.master)
        except OSError:
            return 0

    def paste(self, op, content, *, ack="receipt"):
        """Send the content a line at a time, each only after the last was taken; stop, flush what is
        unread and report if the bound group loses the foreground or the recipient is interrupted."""
        self.authorize(op, content)
        self.scope(op)
        self.fence_all()
        wire = self.wire(content)
        pieces = wire.splitlines(keepends=True) if self.spec["mode"] == "raw" else [wire]
        self.job = {"op": op, "content": content, "ack": ack, "pieces": pieces, "index": 0, "written": 0,
                    "base": self.consumed(), "signals": len(self.seen("signal.caught")), "group": self.foreground()}
        self.trace.emit("op.submitted", op=op, route=self.name, extent_offered=len(wire), ack_from="receipt",
                        rules=self.assumed_rules())
        if "before:transfer" in self.local_held:
            self.trace.emit("barrier.reached", point="before:transfer")
            return
        self.advance()

    def on_release(self, point):
        self.advance()

    def advance(self):
        job = self.job
        if not job or self.local_held & {"before:transfer", "before:observe"}:
            return
        if self.foreground() != job["group"]:
            return self.stop(job, "expired", "recipient-changed")
        if len(self.seen("signal.caught")) > job["signals"]:
            return self.stop(job, "discarded", "interrupted")
        if job["index"] and self.consumed() - job["base"] < job["written"]:
            return  # the last line has not been taken
        if job["index"] == len(job["pieces"]):
            self.job = None
            if job["ack"] == "receipt":
                self.acknowledge(job["op"], "applied", len(job["content"]), "transport-receipt")
            return
        piece = job["pieces"][job["index"]]
        job["index"] += 1
        job["written"] += len(piece)
        self.write(piece, job["op"])

    def stop(self, job, status, reason):
        self.job = None
        self.settle()
        unread = self.inq()
        termios.tcflush(self.slave, termios.TCIFLUSH)
        self.trace.emit("queue.discard", queue="input", bytes=unread, cause="flush", by="broker", reason=reason)
        taken = self.consumed() - job["base"]
        if reason == "interrupted" and self.spec["bracketed"] and job["index"] < len(job["pieces"]):
            self.write(END, job["op"])
        if reason == "recipient-changed" and taken:
            status = "unknown"  # some reader took bytes the relay cannot attribute
        if job["ack"] == "receipt":
            self.acknowledge(job["op"], status, 0, "transport-receipt", reason=reason)


class Message(Adapter):
    """Operations as messages. endpoint "exclusive": a socket pair per recipient instance, whose
    instance end is close-on-exec and never passed to children, so the endpoint dies with the
    instance, its unread messages with it, and the session learns of it as end of file.
    endpoint "shared": one socket pair per view, whose application end the session keeps and
    passes to every instance on the view, as a tty is passed; the session is never told that an
    instance ended."""
    name, level, facility = "message", "application", "seqpacket-channel"
    obligations = ("sender carries operation, recipient and interaction", "receiver validates at effect")
    holds = ("before:transfer", "before:read", "after:read", "before:interpret", "before:apply", "before:acknowledge")
    endpoint = "exclusive"

    def __init__(self, trace=None, **spec):
        super().__init__(trace, front="message", mode="message", **spec)
        self.spec["endpoint"] = self.endpoint
        self.queued = []          # (message, endpoint key) not yet admitted to the kernel
        self.socks = {}           # endpoint key -> controller-side socket
        self.retired = set()      # endpoint keys whose instance has gone
        self.sent, self.received, self.answered = {}, set(), set()

    def local_points(self):
        return ("before:transfer",)

    def key_for(self, rid):
        return "view" if self.endpoint == "shared" else rid

    def pair(self, rid):
        """A new endpoint: the controller keeps one end and returns the other for the instance."""
        ours, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        ours.setblocking(False)
        os.set_inheritable(theirs.fileno(), True)
        self.socks[self.key_for(rid)] = ours
        return theirs

    def start(self):
        ctrl_r, obs_w = self.spawn_args()
        theirs = self.pair(self.recipient)
        if self.endpoint == "shared":
            self.view = theirs  # the session keeps the view's end open, as the pty keeps the tty
        self.fdsock, child_fdsock = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        os.set_inheritable(child_fdsock.fileno(), True)
        self.spec.update(sock=theirs.fileno(), fdsock=child_fdsock.fileno())
        self.child = subprocess.Popen([sys.executable, "-I", RECIPIENT, json.dumps(self.spec)],
                                      pass_fds=[ctrl_r, obs_w, theirs.fileno(), child_fdsock.fileno()])
        self.children.append(self.child.pid)
        os.close(ctrl_r)
        os.close(obs_w)
        child_fdsock.close()
        if self.endpoint == "exclusive":
            theirs.close()
        self.wait(lambda: self.seen("ready"), "recipient never became ready")
        return self

    def endpoint_for_child(self, rid):
        if self.endpoint == "shared":
            return []  # the child inherits the view's channel from its parent
        return [self.pair(rid).detach()]

    def successor(self, rid, **extra):
        old = self.recipient
        ctrl_r, obs_w = self.new_peer(rid)
        theirs = self.view if self.endpoint == "shared" else self.pair(rid)
        spec = {**self.child_spec(rid, **extra), "ctrl": ctrl_r, "obs": obs_w, "sock": theirs.fileno(), "fdsock": None}
        self.trace.emit("recipient.changed", **{"from": old, "to": rid, "foreground": True, "cause": "successor"})
        child = subprocess.Popen([sys.executable, "-I", RECIPIENT, json.dumps(spec)],
                                 pass_fds=[ctrl_r, obs_w, theirs.fileno()])
        self.children.append(child.pid)
        os.close(ctrl_r)
        os.close(obs_w)
        if self.endpoint == "exclusive":
            theirs.close()
        self.recipient = rid
        self.wait(lambda: self.seen("ready", recipient=rid), f"{rid} never became ready")

    def fds(self):
        return super().fds() + [s.fileno() for k, s in self.socks.items() if k not in self.retired]

    def serve(self, fd):
        for key, sock in self.socks.items():
            if sock.fileno() == fd and key not in self.retired:
                self.receive(key, sock)
                return
        super().serve(fd)

    def receive(self, key, sock):
        while True:
            try:
                data = sock.recv(65536)
            except BlockingIOError:
                return
            except ConnectionResetError:
                data = b""
            if not data:
                return self.retire(key)
            message = json.loads(data)
            if message["type"] == "received":
                self.received.add(message["op"])
            elif message["type"] == "ack":
                self.answered.add(message["op"])
                self.acknowledge(message["op"], message["status"], message["extent"], "application-effect",
                                 message["rules"])

    def retire(self, key):
        """The instance behind an exclusive endpoint has gone. Its unread messages went with it; the
        session reports every operation it had not answered, claiming no effect it cannot see."""
        self.retired.add(key)
        unread = 0
        for op, (k, size) in self.sent.items():
            if k != key or op in self.answered:
                continue
            self.answered.add(op)
            if op in self.received:
                self.acknowledge(op, "unknown", 0, "transport-receipt", reason="recipient-exited")
            else:
                unread += size
                self.acknowledge(op, "expired", 0, None, reason="recipient-exited")
        if unread:
            self.trace.emit("queue.discard", queue="input", bytes=unread, cause="close", by="session")

    def paste(self, op, content):
        self.authorize(op, content)
        message = {"type": "paste", "op": op, "recipient": self.recipient, "interaction": self.interaction,
                   "data": content.hex()}
        self.trace.emit("op.submitted", op=op, route=self.name, extent_offered=len(content),
                        ack_from="application", rules=self.assumed_rules())
        self.queued.append((message, self.key_for(self.recipient)))
        if "before:transfer" in self.local_held:
            self.trace.emit("barrier.reached", point="before:transfer")
            return
        self.advance()

    def advance(self):
        """Admit queued messages, in order per endpoint; one the kernel will not take yet waits here."""
        if "before:transfer" in self.local_held:
            return
        blocked, keep = set(), []
        for message, key in self.queued:
            if key in blocked or not self.send(message, key):
                blocked.add(key)
                keep.append((message, key))
        self.queued = keep

    def send(self, message, key, filler=False):
        """True when the message left the controller: admitted, or refused for good."""
        op = message.get("op")
        if key in self.retired:
            if op:
                self.answered.add(op)
                self.trace.emit("op.refused", op=op, reason="expired", rules=self.assumed_rules())
                self.acknowledge(op, "expired", 0, None, reason="recipient-exited")
            return True
        data = json.dumps(message).encode()
        try:
            accepted = self.socks[key].send(data)
        except BlockingIOError:
            return False
        except (BrokenPipeError, ConnectionResetError):
            self.retire(key)
            return self.send(message, key)
        self.trace.emit("path.offer", path=self.name, data=describe(data), op=op, filler=filler or None)
        self.trace.emit("path.receipt", path=self.name, accepted=accepted, op=op, filler=filler or None)
        if op:
            self.sent[op] = (key, len(data))
        return True

    def on_release(self, point):
        self.advance()

    def type_key(self, data):
        self.sent_keys += 1
        self.trace.emit("input.sent", key=data.hex(), ordinal=self.sent_keys, recipient=self.recipient)
        self.queued.append(({"type": "key", "data": data.hex(), "ordinal": self.sent_keys},
                            self.key_for(self.recipient)))
        self.advance()

    def fill_input(self, size=8192):
        """Hold delivery at admission: with the reader held at before:read, fill the endpoint with
        filler messages until the kernel takes no more. A paste sent next is not admitted; it waits
        in the sender, where the session still decides where it goes. Filler is not an operation."""
        key = self.key_for(self.recipient)
        while self.send({"type": "filler", "data": "2e" * size}, key, filler=True):
            pass
        self.fence_all()

    def settle(self, expected=None):
        self.fence()

    def final_level(self):
        for p in self.live():
            self.control(p.id, cmd="snapshot", final=True)
            self.fence(p.id)
        if self.endpoint == "shared" and not self.live():
            buffer = bytearray(4)
            fcntl.ioctl(self.view.fileno(), termios.FIONREAD, buffer, True)
            self.trace.emit("queue.level", queue="input", bytes=int.from_bytes(buffer, sys.byteorder), final=True)

    def close(self):
        self.reap()
        try:
            self.child.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.child.kill()
        for sock in self.socks.values():
            sock.close()
        if self.endpoint == "shared":
            self.view.close()
        self.close_pipes()


class MessageShared(Message):
    name, endpoint = "message-shared", "shared"
    obligations = ("sender carries operation, recipient and interaction",
                   "receiver validates recipient and interaction at effect")


def unvalidated(cls, name):
    """The same endpoint with an application that applies whatever arrives."""
    def init(self, trace=None, **spec):
        cls.__init__(self, trace, **{**spec, "validate": False})
    return type(cls.__name__ + "Unvalidated", (cls,), {
        "name": name, "__init__": init,
        "obligations": tuple(o for o in cls.obligations if "validates" not in o)})


ADAPTERS = {"plain-pty": PlainPty, "broker": Broker, "message": Message, "message-shared": MessageShared,
            "message-unvalidated": unvalidated(Message, "message-unvalidated"),
            "message-shared-unvalidated": unvalidated(MessageShared, "message-shared-unvalidated")}
