"""The recipient: an instrumented application that runs on the far side of a delivery path.

    python -I recipient.py SPEC_JSON

SPEC_JSON names the fds this process inherited: ctrl (commands in), obs (events out) and, for the
message front end, sock (a SOCK_SEQPACKET socket). Front ends:

  term     reads its stdin tty like a line editor: bracketed paste frames become one atomic edit, other
           bytes are keys, a newline submits the line, SIGINT aborts the line or a paste in progress.
  message  receives paste and key messages that carry the operation, recipient and interaction.

The controller drives it through the control pipe (JSON lines): hold/release a barrier point,
scope/scope_end to say which operation the bytes read belong to, keymap to say which typed key a
byte is, set a tty setting, interaction, undo, snapshot, drain, ping, quit. Nothing here waits on a
clock.

Job control, for histories with more than one instance (E3). The instance acts as a small shell:
spawn starts a child instance (in its own process group made the foreground, or in this group) and
stops reading until fg_back, which waits for the child to exit or stop and takes the foreground
back; resume continues a stopped child in the foreground; exec replaces this instance by a new one
in the same process. File descriptors for a new instance (its control and observation pipes, and a
message endpoint) arrive on the spec's fdsock. A spec may start with points held, filler to skip,
or a flush of whatever input is waiting (flush_on_start).
"""

import fcntl
import json
import os
import select
import signal
import socket
import sys
import termios
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from model import Editor, StreamReader  # noqa: E402
from observe import describe  # noqa: E402

START, END = b"\x1b[200~", b"\x1b[201~"
SETTINGS = {"line-editing": ("lflag", termios.ICANON), "echo": ("lflag", termios.ECHO),
            "interrupt-keys": ("lflag", termios.ISIG), "quoting": ("lflag", termios.IEXTEN)}


class Recipient:
    def __init__(self, spec):
        self.spec = spec
        self.id = spec["recipient"]
        self.ctrl, self.obs = spec["ctrl"], spec["obs"]
        self.control_buffer, self.seq, self.held = b"", 0, set(spec.get("hold", ()))
        self.scope, self.nread, self.drain_pending, self.running = spec.get("scope"), 0, False, True
        self.keymap = {int(k): v for k, v in spec.get("keymap", {}).items()}
        self.job = self.stopped = self.child = None  # foreground child pid, stopped child pid, child id
        self.fdsock = socket.socket(fileno=spec["fdsock"]) if spec.get("fdsock") is not None else None
        for fd in (self.ctrl, self.obs) + ((self.fdsock.fileno(),) if self.fdsock else ()):
            os.set_inheritable(fd, False)  # a child gets its own pipes, never this instance's
        self.interrupted = False
        self.editor = Editor(self.emit, self.id, validate=spec.get("validate", True))
        self.stream = StreamReader(self.emit, self.id, spec["limit"]) if spec.get("app") == "stream" else None
        self.frame, self.frame_op = None, None  # bytearray while inside a paste frame, and its operation
        self.frame_aborted = False
        self.tail = b""
        self.abort_next, self.skip = False, spec.get("skip", 0)
        self.keys = 0  # typed keys outside any scope, in order
        signal.signal(signal.SIGINT, self.on_interrupt)
        signal.signal(signal.SIGTTOU, signal.SIG_IGN)

    # ---- events and control
    def emit(self, ev, **fields):
        self.seq += 1
        line = {"seq": self.seq, "t": round(time.monotonic(), 6), "src": "recipient", "ev": ev,
                "recipient": self.id, **fields}
        data = (json.dumps(line) + "\n").encode()
        while data:
            data = data[os.write(self.obs, data):]

    def on_interrupt(self, signum, frame):
        self.interrupted = True
        self.emit("signal.caught", signal="SIGINT", nread=self.nread)

    def handle_control(self):
        data = os.read(self.ctrl, 65536)
        if not data:
            self.running = False
            return
        self.control_buffer += data
        while b"\n" in self.control_buffer:
            line, self.control_buffer = self.control_buffer.split(b"\n", 1)
            self.command(json.loads(line))

    def command(self, cmd):
        name = cmd["cmd"]
        if name == "hold":
            self.held.add(cmd["point"])
        elif name == "release":
            self.held.discard(cmd["point"])
        elif name == "skip":
            self.skip = cmd["n"]
        elif name == "scope":
            self.scope = cmd["op"]
        elif name == "scope_end":
            self.scope = None
        elif name == "keymap":
            self.keymap.update({int(k): v for k, v in cmd["map"].items()})
        elif name == "spawn":
            self.spawn(cmd)
        elif name == "fg_back":
            self.take_back()
        elif name == "resume":
            self.resume()
        elif name == "exec":
            self.exec_(cmd)
        elif name == "flush":
            self.flush("controller")
        elif name == "set":
            self.set_setting(cmd["setting"], cmd["value"], by="controller")
        elif name == "interaction":
            self.editor.new_interaction(cmd["name"], cmd.get("reason", "controller"))
        elif name == "undo":
            self.editor.undo()
        elif name == "snapshot":
            self.snapshot(final=cmd.get("final", False))
        elif name == "drain":
            self.drain_pending = True
        elif name == "ping":
            self.emit("pong", token=cmd.get("token"))
        elif name == "quit":
            self.running = False

    def gate(self, point):
        """Block at a held barrier point until the controller releases it."""
        if point not in self.held:
            return
        self.emit("barrier.reached", point=point)
        while point in self.held and self.running:
            select.select([self.ctrl], [], [])
            self.handle_control()
        if not self.running:
            raise Quit(point)  # told to end while held: the held work is abandoned, not done
        self.emit("barrier.passed", point=point)

    def wait_readable(self, fd):
        """Wait until fd has input, serving control commands; False once told to stop or drained.
        While a child holds the foreground this instance does not read, as a shell waiting for a job."""
        while self.running:
            self.gate("before:read")
            timeout = 0 if self.drain_pending else None
            ready = select.select([self.ctrl] if self.job else [fd, self.ctrl], [], [], timeout)[0]
            if self.ctrl in ready:
                self.handle_control()
            if fd in ready and "before:read" not in self.held and not self.job:
                return True
            if not ready and self.drain_pending:
                self.drain_pending = False
                self.emit("drained", nread=self.nread)
        return False

    # ---- tty settings
    def attrs(self):
        return termios.tcgetattr(0)

    def rules(self):
        extra = {}
        if self.spec["front"] == "term":
            lflag = self.attrs()[3]
            extra = {"line-editing": bool(lflag & termios.ICANON), "interrupt-keys": bool(lflag & termios.ISIG),
                     "echo": bool(lflag & termios.ECHO), "quoting": bool(lflag & termios.IEXTEN),
                     "flush-on-interrupt": not lflag & termios.NOFLSH}
        return self.editor.rules(**extra)

    def set_setting(self, setting, value, by):
        attrs = self.attrs()
        if setting == "flush-on-interrupt":
            bit, value = termios.NOFLSH, not value
        else:
            bit = SETTINGS[setting][1]
        attrs[3] = attrs[3] | bit if value else attrs[3] & ~bit
        termios.tcsetattr(0, termios.TCSANOW, attrs)
        self.emit("setting.changed", setting=setting, value=value if setting != "flush-on-interrupt" else not value,
                  by=by)

    def snapshot(self, final=False):
        if self.spec["front"] == "term":
            buffer = bytearray(4)
            fcntl.ioctl(0, termios.FIONREAD, buffer, True)
            self.emit("queue.level", queue="input", bytes=int.from_bytes(buffer, sys.byteorder), final=final)
        else:
            buffer = bytearray(4)
            fcntl.ioctl(self.spec["sock"], termios.FIONREAD, buffer, True)
            self.emit("queue.level", queue="input", bytes=int.from_bytes(buffer, sys.byteorder), final=final)

    def flush(self, by):
        """Discard whatever input is waiting for this instance, as a program that flushes on start."""
        if self.spec["front"] == "term":
            buffer = bytearray(4)
            fcntl.ioctl(0, termios.FIONREAD, buffer, True)
            termios.tcflush(0, termios.TCIFLUSH)
            self.skip = 0
            self.emit("queue.discard", queue="input", bytes=int.from_bytes(buffer, sys.byteorder), cause="flush",
                      by=by)
            return
        sock, dropped = socket.socket(fileno=os.dup(self.spec["sock"])), 0
        try:
            while True:
                dropped += len(sock.recv(1 << 20, socket.MSG_DONTWAIT))
        except BlockingIOError:
            pass
        finally:
            sock.close()
        self.emit("queue.discard", queue="input", bytes=dropped, cause="flush", by=by)

    # ---- job control: this instance as a small shell
    def spawn(self, cmd):
        """Start a child instance. Its fds arrive on fdsock in the order ctrl, obs[, sock]. group "own"
        gives it its own process group and the foreground; "same" leaves it in ours."""
        _, fds, _, _ = socket.recv_fds(self.fdsock, 16, 4)
        spec, group = dict(cmd["spec"]), cmd.get("group", "own")
        spec.update(ctrl=fds[0], obs=fds[1], fdsock=None)
        if len(fds) > 2:
            spec["sock"] = fds[2]
        elif self.spec["front"] == "message":
            spec["sock"] = self.spec["sock"]  # a shared endpoint is inherited
            os.set_inheritable(self.spec["sock"], True)
        pid = os.fork()
        if pid == 0:
            try:
                if group == "own":
                    os.setpgid(0, 0)
                    if self.spec["front"] == "term":
                        os.tcsetpgrp(0, os.getpid())
                for fd in fds:
                    os.set_inheritable(fd, True)
                os.execv(sys.executable, [sys.executable, "-I", os.path.abspath(__file__), json.dumps(spec)])
            finally:
                os._exit(127)
        for fd in fds:
            os.close(fd)
        if group == "own":
            try:
                os.setpgid(pid, pid)
            except OSError:
                pass  # the child already exec'd; it set its own group
            if self.spec["front"] == "term":
                os.tcsetpgrp(0, pid)
        self.job, self.child, self.child_group = pid, spec["recipient"], group
        self.emit("recipient.changed", **{"from": self.id, "to": self.child, "foreground": group == "own",
                                          "cause": "child"})

    def take_back(self):
        """The child exited or stopped: take the foreground back, as a shell does on SIGCHLD."""
        pid, status = os.waitpid(self.job, os.WUNTRACED)
        stopped = os.WIFSTOPPED(status)
        if self.spec["front"] == "term":
            os.tcsetpgrp(0, os.getpgrp())
        self.job, self.stopped = None, pid if stopped else None
        self.emit("recipient.changed", **{"from": self.child, "to": self.id, "foreground": self.child_group == "own",
                                          "cause": "stopped" if stopped else "exited"})

    def resume(self):
        """Continue the stopped child in the foreground (the shell's fg)."""
        pid, self.stopped = self.stopped, None
        if self.spec["front"] == "term":
            os.tcsetpgrp(0, pid)
        os.killpg(pid, signal.SIGCONT)
        self.job = pid
        self.emit("recipient.changed", **{"from": self.id, "to": self.child, "foreground": True, "cause": "resumed"})

    def exec_(self, cmd):
        """Replace this instance by a new one in the same process: same pid, group and tty. A new
        message endpoint, if any, arrives on fdsock."""
        spec = {**self.spec, **cmd["spec"]}
        if cmd.get("fds"):
            _, fds, _, _ = socket.recv_fds(self.fdsock, 16, 4)
            os.set_inheritable(fds[0], True)
            spec["sock"] = fds[0]
        for fd in (self.ctrl, self.obs) + ((self.fdsock.fileno(),) if self.fdsock else ()):
            os.set_inheritable(fd, True)
        self.emit("recipient.changed", **{"from": self.id, "to": spec["recipient"], "foreground": False,
                                          "cause": "exec"})
        os.execv(sys.executable, [sys.executable, "-I", os.path.abspath(__file__), json.dumps(spec)])

    # ---- terminal front end
    def setup_term(self):
        attrs = self.attrs()
        if self.spec["mode"] == "raw":
            attrs[0] &= ~(termios.ICRNL | termios.INLCR | termios.IGNCR | termios.ISTRIP | termios.IXON)
            attrs[3] &= ~(termios.ICANON | termios.ECHO | termios.IEXTEN)
            attrs[3] = attrs[3] | termios.ISIG if self.spec.get("isig", True) else attrs[3] & ~termios.ISIG
            attrs[6][termios.VMIN], attrs[6][termios.VTIME] = 1, 0
        if self.spec.get("noflsh"):
            attrs[3] |= termios.NOFLSH
        termios.tcsetattr(0, termios.TCSANOW, attrs)
        self.ready()

    def ready(self):
        if self.spec.get("flush_on_start"):
            self.flush("recipient")
        self.emit("ready", rules=self.rules(), pid=os.getpid(), leader=os.getsid(0) == os.getpid())

    def run_term(self):
        self.setup_term()
        while self.wait_readable(0):
            try:
                data = os.read(0, self.spec.get("chunk", 4096))
            except OSError:
                data = b""
            if not data:
                break
            self.nread += len(data)
            # Filler is a run of "." the controller wrote; any other byte ends the run, so filler that
            # another instance read or a flush discarded is never mistaken for input here.
            filler = 0
            while filler < len(data) and self.skip and data[filler] == 0x2e:
                filler, self.skip = filler + 1, self.skip - 1
            if filler < len(data):
                self.skip = 0
            self.emit("path.read", reader=self.id, data=describe(data), op=self.scope, filler=filler or None)
            data = data[filler:]
            self.gate("after:read")
            if not data:
                continue
            if self.spec["mode"] == "canonical":
                self.line(data)
            else:
                self.feed(data)
        self.emit("recipient.exited", nread=self.nread)

    def line(self, data):
        """Canonical mode: one read is one line, applied as one edit."""
        if self.interrupted:
            self.interrupted = False
            self.emit("input.aborted", extent=len(data), op=self.scope)
            return
        payload, op = (data[:-1] if data.endswith(b"\n") else data), self.scope
        if op is None:
            self.keys += 1
            self.emit("input.key", key=data.hex(), ordinal=self.keys, op=None, interaction=self.editor.interaction)
        self.gate("before:interpret")
        self.emit("op.interpreted", op=op, **{"as": "content"}, extent=len(payload), rules=self.rules())
        self.gate("before:apply")
        self.apply_content(payload, op)

    def apply_content(self, payload, op):
        if op is None:
            self.editor.insert(payload)
        else:
            self.editor.apply(op, self.editor.interaction, payload, self.rules())
        self.gate("after:apply")

    def feed(self, data):
        """Raw mode: split the byte stream into paste frames and keys."""
        buffer = self.tail + data
        if self.interrupted:
            # SIGINT drops the paste it interrupted, as ZLE does: the one in progress, or the one this
            # read opens. With no paste in sight it aborts the line.
            self.interrupted = False
            if self.frame is not None:
                self.frame_aborted = True
            elif START in buffer:
                self.abort_next = True
            else:
                self.emit("input.aborted", extent=self.editor.abort_line(), op=self.scope)
        self.tail = b""
        while buffer:
            if self.frame is None:
                index = buffer.find(START)
                if index < 0:
                    keep = self.partial(buffer, START)
                    self.keys_in(buffer[:len(buffer) - keep])
                    self.tail = buffer[len(buffer) - keep:]
                    return
                self.keys_in(buffer[:index])
                self.frame, self.frame_aborted, self.abort_next = bytearray(), self.abort_next, False
                self.frame_op = self.scope  # the frame belongs to the operation in scope when it opened
                buffer = buffer[index + len(START):]
            else:
                index = buffer.find(END)
                if index < 0:
                    keep = self.partial(buffer, END)
                    self.frame += buffer[:len(buffer) - keep]
                    self.tail = buffer[len(buffer) - keep:]
                    return
                self.frame += buffer[:index]
                buffer = buffer[index + len(END):]
                self.finish_frame()

    @staticmethod
    def partial(buffer, marker):
        for size in range(min(len(marker) - 1, len(buffer)), 0, -1):
            if buffer.endswith(marker[:size]):
                return size
        return 0

    def finish_frame(self):
        payload, aborted, self.frame, op = bytes(self.frame), self.frame_aborted, None, self.frame_op
        self.gate("before:interpret")
        if aborted:
            self.emit("input.aborted", extent=len(payload), op=op)
            return
        self.emit("op.interpreted", op=op, **{"as": "content"}, extent=len(payload), rules=self.rules())
        self.gate("before:apply")
        self.apply_content(payload, op)

    def keys_in(self, data):
        """Bytes outside a frame are keys. Bytes that belong to the scoped operation are unframed. A
        byte in the keymap is the typed key the controller sent, with its ordinal, scope or not."""
        if not data:
            return
        own = bytes(b for b in data if b not in self.keymap)
        if self.scope is not None and own:
            self.emit("input.unframed", op=self.scope, data=describe(own))
            self.emit("op.interpreted", op=self.scope, **{"as": "keys"}, extent=len(own), rules=self.rules())
        for byte in data:
            if byte in self.keymap:
                ordinal = self.keymap[byte]
                self.emit("input.key", key=f"{byte:02x}", ordinal=ordinal, op=None, interaction=self.editor.interaction)
                self.editor.insert(bytes((byte,)), key=ordinal)
                continue
            if byte in (10, 13):
                self.editor.submit(op=self.scope)
                continue
            if self.scope is None:
                self.keys += 1
            self.emit("input.key", key=f"{byte:02x}", ordinal=self.keys if self.scope is None else None, op=self.scope,
                      interaction=self.editor.interaction)
            self.editor.insert(bytes((byte,)), op=self.scope, key=self.keys)

    # ---- message front end
    def run_message(self):
        link = socket.socket(fileno=self.spec["sock"])
        if self.spec.get("endpoint", "exclusive") == "exclusive":
            os.set_inheritable(link.fileno(), False)  # a child or an exec'd image does not get it
        self.ready()
        while self.wait_readable(link.fileno()):
            data = link.recv(1 << 20)
            if not data:
                break
            self.nread += len(data)
            message = json.loads(data)
            filler = len(data) if message["type"] == "filler" else None
            self.emit("path.read", reader=self.id, data=describe(data), op=message.get("op"), filler=filler)
            if filler:
                continue
            if message["type"] == "paste":
                link.send(json.dumps({"type": "received", "op": message["op"]}).encode())
            self.gate("after:read")
            if message["type"] == "paste":
                self.paste(link, message)
            elif message["type"] == "key":
                self.keys += 1
                text = bytes.fromhex(message["data"])
                self.emit("input.key", key=text.hex(), ordinal=message["ordinal"], op=None,
                          interaction=self.editor.interaction)
                self.editor.insert(text, key=message["ordinal"])
        self.emit("recipient.exited", nread=self.nread)

    def paste(self, link, message):
        op, data = message["op"], bytes.fromhex(message["data"])
        self.gate("before:interpret")
        self.emit("op.interpreted", op=op, **{"as": "content"}, extent=len(data), rules=self.rules())
        self.gate("before:apply")
        if self.editor.validate and message["recipient"] != self.id:
            self.emit("op.refused", op=op, reason="wrong-recipient", rules=self.rules())
            status, extent = "refused", 0
        elif self.stream is not None:
            extent = self.stream.offer(op, data, last=True)
            status = "applied" if extent == len(data) else "partial"
        elif self.editor.apply(op, message["interaction"], data, self.rules()):
            status, extent = "applied", len(data)
        else:
            status, extent = "refused", 0
        self.gate("before:acknowledge")
        link.send(json.dumps({"type": "ack", "op": op, "status": status, "extent": extent,
                              "rules": self.rules()}).encode())

    def run(self):
        os.set_blocking(self.ctrl, True)
        try:
            (self.run_term if self.spec["front"] == "term" else self.run_message)()
        except Quit:
            self.emit("recipient.exited", nread=self.nread)
        finally:
            self.emit("closed")


class Quit(Exception):
    """Told to end while held at a barrier point."""


if __name__ == "__main__":
    Recipient(json.loads(sys.argv[1])).run()
