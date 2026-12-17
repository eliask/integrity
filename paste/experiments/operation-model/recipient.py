"""The recipient: an instrumented application that runs on the far side of a delivery path.

    python -I recipient.py SPEC_JSON

SPEC_JSON names the fds this process inherited: ctrl (commands in), obs (events out) and, for the
message front end, sock (a SOCK_SEQPACKET socket). Front ends:

  term     reads its stdin tty like a line editor: bracketed paste frames become one atomic edit, other
           bytes are keys, a newline submits the line, SIGINT aborts the line or a paste in progress.
  message  receives paste and key messages that carry the operation, recipient and interaction.

The controller drives it through the control pipe (JSON lines): hold/release a barrier point,
scope/scope_end to say which operation the bytes read belong to, set a tty setting, interaction,
undo, snapshot, drain, ping, quit. Nothing here waits on a clock.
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
        self.control_buffer, self.seq, self.held = b"", 0, set()
        self.scope, self.nread, self.drain_pending, self.running = None, 0, False, True
        self.interrupted = False
        self.editor = Editor(self.emit, self.id, validate=spec.get("validate", True))
        self.stream = StreamReader(self.emit, self.id, spec["limit"]) if spec.get("app") == "stream" else None
        self.frame = None  # bytearray while inside a paste frame
        self.frame_aborted = False
        self.tail = b""
        self.abort_next, self.skip = False, 0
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
        self.emit("barrier.passed", point=point)

    def wait_readable(self, fd):
        """Wait until fd has input, serving control commands; False once told to stop or drained."""
        while self.running:
            self.gate("before:read")
            timeout = 0 if self.drain_pending else None
            ready = select.select([fd, self.ctrl], [], [], timeout)[0]
            if self.ctrl in ready:
                self.handle_control()
            if fd in ready and "before:read" not in self.held:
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
            self.emit("queue.level", queue="input", bytes=0, final=final)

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
        self.emit("ready", rules=self.rules())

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
            filler = min(self.skip, len(data))
            self.skip -= filler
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
        payload = data[:-1] if data.endswith(b"\n") else data
        if self.scope is None:
            self.keys += 1
            self.emit("input.key", key=data.hex(), ordinal=self.keys, op=None, interaction=self.editor.interaction)
        self.gate("before:interpret")
        self.emit("op.interpreted", op=self.scope, **{"as": "content"}, extent=len(payload), rules=self.rules())
        self.gate("before:apply")
        self.apply_content(payload)

    def apply_content(self, payload):
        if self.scope is None:
            self.editor.insert(payload)
        else:
            self.editor.apply(self.scope, self.editor.interaction, payload, self.rules())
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
        payload, aborted, self.frame = bytes(self.frame), self.frame_aborted, None
        self.gate("before:interpret")
        if aborted:
            self.emit("input.aborted", extent=len(payload), op=self.scope)
            return
        self.emit("op.interpreted", op=self.scope, **{"as": "content"}, extent=len(payload), rules=self.rules())
        self.gate("before:apply")
        self.apply_content(payload)

    def keys_in(self, data):
        """Bytes outside a frame are keys. Bytes that belong to the scoped operation are unframed."""
        if not data:
            return
        if self.scope is not None:
            self.emit("input.unframed", op=self.scope, data=describe(data))
            self.emit("op.interpreted", op=self.scope, **{"as": "keys"}, extent=len(data), rules=self.rules())
        for byte in data:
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
        self.emit("ready", rules=self.rules())
        while self.wait_readable(link.fileno()):
            data = link.recv(1 << 20)
            if not data:
                break
            self.nread += len(data)
            message = json.loads(data)
            self.emit("path.read", reader=self.id, data=describe(data), op=message.get("op"))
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
        if message["recipient"] != self.id:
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
        finally:
            self.emit("closed")


if __name__ == "__main__":
    Recipient(json.loads(sys.argv[1])).run()
