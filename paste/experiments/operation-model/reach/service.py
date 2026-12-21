"""The WSL session service for the reach test: the reference Session (session.py) behind three sockets.
    service.py WORK [WINDIR]
- WORK/app.sock: test editors attach here, one connection each, with route.py's length-prefixed records.
- 127.0.0.1, an ephemeral port: the Windows clipboard helper submits operations (line protocol, see clip.c).
  The port and a fresh random token go to WINDIR/service.txt; a submission without the token is ignored.
- WORK/ctl.sock: the driver's bindings, barriers, fault points and state queries, one JSON line each way.
Publications (label, kind, group, endpoint, interaction, UI incarnation) go to pub.tsv in WINDIR, or WORK on
Linux; the test WezTerm configuration compares the label it reads on screen with this table. Every session
and application event goes to WORK/trace.jsonl with the session's sequence numbers."""
import json, os, secrets, select, socket, struct, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path[:0] = [os.path.join(HERE, "..", "reference")]
from session import Session
from apps import desc
from link import enc, dec

RETRY, DEADLINE = 1.0, 5.0


class Link:
    """The session's end of one application's socket."""
    def __init__(self, conn):
        self.conn, self.buf, self.closed = conn, b"", False
        conn.setblocking(False)

    def send(self, m):
        b = enc(m)
        try:
            self.conn.setblocking(True)
            self.conn.sendall(struct.pack(">I", len(b)) + b)
            self.conn.setblocking(False)
        except OSError:
            pass

    def recv(self):
        out = []
        while not self.closed:
            try:
                d = self.conn.recv(1 << 20)
            except BlockingIOError:
                break
            except OSError:
                d = b""
            if not d:
                self.closed = True
                out.append({"t": "eof"})
                break
            self.buf += d
            while len(self.buf) >= 4 and len(self.buf) >= 4 + struct.unpack(">I", self.buf[:4])[0]:
                n = struct.unpack(">I", self.buf[:4])[0]
                out.append(dec(self.buf[4:4 + n]))
                self.buf = self.buf[4 + n:]
        return out

    def wait(self, timeout):
        pass

    def close(self):
        self.conn.close()


class Helper:
    """One connection from the Windows clipboard helper."""
    def __init__(self, conn):
        self.conn, self.buf, self.op, self.need = conn, b"", None, None

    def reply(self, line):
        try:
            self.conn.sendall(line.encode() + b"\n")
        except OSError:
            pass


class Svc(Session):
    def __init__(self, work, windir):
        super().__init__()
        self.work, self.windir, self.run = work, windir, secrets.token_hex(2)
        self.token = secrets.token_hex(16)
        self.bound, self.legacy, self.ext, self.group_of, self.reported = {}, {}, {}, {}, {}
        self.hold_send, self.held, self.hold_admit, self.admit_held, self.f3 = False, [], False, [], False
        self.sent_at, self.started, self.flushed = {}, {}, 0
        self.tracef = open(os.path.join(work, "trace.jsonl"), "a")

    def label(self, ix):
        return f"{self.run}-{ix.replace(':', '-')}"

    # ---- publications
    def rows(self):
        rows = [(self.label(e.ix), "editor", e.group, e.id, e.ix, self.bound.get(e.group, "-"))
                for e in self.eps.values() if e.alive and e.ix and not e.withdrawn]
        return rows + [(lab, "legacy", g, "-", "-", self.bound.get(g, "-")) for lab, g in self.legacy.items()]

    def publish(self):
        rows = self.rows()
        path = os.path.join(self.windir or self.work, "pub.tsv")
        with open(path + ".tmp", "w") as f:
            f.write("".join("\t".join(r) + "\n" for r in rows))
        os.replace(path + ".tmp", path)
        self.ev("publication", rows=rows)

    def attach_app(self, conn, m):
        ep = self.attach(f"{m['group']}/{m['pid']}", m["group"], Link(conn))
        ep.group, ep.pid, ep.withdrawn = m["group"], m["pid"], False
        ep.link.send({"t": "run", "run": self.run})

    def retire(self, ep, status, reason, where):
        super().retire(ep, status, reason, where)
        self.publish()

    def on(self, ep, m):
        t = m["t"]
        if t == "withdraw":
            ep.withdrawn = m["on"]
            self.ev("publication.withdrawn" if m["on"] else "publication.restored", recipient=ep.id)
            return self.publish()
        if t in ("received", "result") and m.get("op") not in self.ops:
            return self.ev("message.for-unknown-op", op=m.get("op"), type=t)    # after fault F3
        super().on(ep, m)
        if t == "publish":
            self.publish()
        if t == "obs" and m["e"]["ev"] == "edit.committed" and m["e"].get("op") in self.ops:
            self.group_of[m["e"]["op"]] = m["e"]["group"]
            if self.f3:
                self.f3 = False
                self.lose_state(m["e"]["op"])

    # ---- delivery, with the barrier before the application and the retry of an unfinished operation
    def send(self, ep, m, op=None):
        if m["t"] == "op":
            self.sent_at[m["op"]] = time.monotonic()
            if self.hold_send:
                if all(x[1]["op"] != m["op"] for x in self.held):
                    self.held.append((ep, m))
                    self.ev("barrier.held", point="before:delivery", op=m["op"])
                return
            self.ev("transport.send", op=m["op"], recipient=ep.id)
        ep.link.send(m)

    def tick(self):
        now = time.monotonic()
        for oid, op in list(self.ops.items()):
            if op.terminal or oid not in self.started:
                continue
            if now - self.started[oid] > DEADLINE:
                self.finish(op, "unknown", None, "deadline", "session", evidence=None)
            elif now - self.sent_at.get(oid, now) > RETRY and not any(x[1]["op"] == oid for x in self.held):
                self.ev("op.retried", op=oid, same_id=True)
                self.retry(op)

    # ---- the helper's submissions
    def helper_data(self, h):
        while True:
            if h.need is None:
                if b"\n" not in h.buf:
                    return
                line, h.buf = h.buf.split(b"\n", 1)
                w = line.decode(errors="replace").split()
                if len(w) < 2 or w[1] != self.token:
                    return self.ev("helper.rejected", reason="token")
                if w[0] == "RETRY" and len(w) == 4:
                    self.retried(h, w[2])
                    continue
                if w[0] != "SUBMIT" or len(w) != 8:
                    return self.ev("helper.rejected", reason="syntax")
                h.need = w[2:7] + [int(w[7])]
            if len(h.buf) < h.need[-1]:
                return
            (ext, ui, lab, epid, ix, n), content = h.need, h.buf[:h.need[-1]]
            h.buf, h.need = h.buf[n:], None
            self.ev("helper.submitted", ext=ext, ui=ui, label=lab, recipient=epid, interaction=ix, content=desc(content))
            if self.hold_admit:
                self.admit_held.append((h, ext, ui, lab, epid, ix, content))
                self.ev("barrier.held", point="before:admission", ext=ext)
            else:
                self.admit_submission(h, ext, ui, lab, epid, ix, content)

    def admit_submission(self, h, ext, ui, lab, epid, ix, content):
        """The sender chose this endpoint and interaction from the label it read. The session refuses if the
        endpoint is gone, withdrew its publication or is bound to another interface incarnation; the reference
        admission then refuses an interaction that has changed since (reason "expired")."""
        ep, reason = self.eps.get(epid), None
        if not ep or not ep.alive:
            reason = "no-recipient"
        elif ep.withdrawn:
            reason = "withdrawn"
        elif self.bound.get(ep.group) != ui:
            reason = "other-incarnation"
        if reason:
            self.ev("op.refused", ext=ext, label=lab, reason=reason, where="session-selection")
            return h.reply(f"REFUSED {reason}")
        op = self.paste(content, ep=ep, ix=ix)
        self.ext[op.id], h.op, self.started[op.id] = (ext, h), op.id, time.monotonic()
        self.ev("op.admitted", op=op.id, ext=ext, status=op.status)
        h.reply(f"ADMITTED {op.id}")
        self.report()

    def retried(self, h, ext):
        oid = next((o for o, (e, _) in self.ext.items() if e == ext), None)
        self.ev("helper.retry", ext=ext, known=oid is not None)
        if oid is None:
            return h.reply("UNKNOWN no-session-state")
        self.ext[oid] = (ext, h)
        self.reported.pop(oid, None)
        self.report()

    def report(self):
        for oid, (ext, h) in list(self.ext.items()):
            op = self.ops.get(oid)
            if not op or self.reported.get(oid) == op.status:
                continue
            self.reported[oid] = op.status
            if op.status == "received":
                h.reply(f"RECEIVED {oid}")
            elif op.terminal:
                if op.where == "app":
                    h.reply(f"RESULT {op.status} {op.extent} {self.group_of.get(oid, '-')} {op.reason or '-'}")
                elif op.status == "unknown":
                    h.reply(f"UNKNOWN {op.reason}")
                else:
                    h.reply(f"REFUSED {op.reason}")
                self.ev("ui.result.sent", op=oid, ext=ext, status=op.status)

    def lose_state(self, oid):
        """Fault point F3: the connection to the helper and the session's record of the operation are lost."""
        ext, h = self.ext.pop(oid)
        h.conn.close()
        op = self.ops.pop(oid)
        ep = self.eps.get(op.ep)
        if ep and oid in ep.pend:
            ep.pend.remove(oid)
        self.started.pop(oid, None)
        self.ev("fault.F3", op=oid, ext=ext)

    # ---- the driver
    def control(self, c):
        if c["do"] == "bind":
            old = self.bound.get(c["group"])
            self.bound[c["group"]] = c["ui"]
            self.ev("binding", group=c["group"], ui=c["ui"], previous=old)
            for e in self.eps.values():
                if e.alive and e.group == c["group"] and old not in (None, c["ui"]):
                    e.link.send({"t": "newix"})
            self.publish()
        elif c["do"] == "app":
            [e for e in self.eps.values() if e.alive and e.group == c["group"]][-1].link.send(c["m"])
        elif c["do"] == "hold_send":
            self.hold_send = c["on"]
            if not c["on"]:
                held, self.held = self.held, []
                for ep, m in held:
                    self.ev("barrier.released", point="before:delivery", op=m["op"])
                    self.send(ep, m)
        elif c["do"] == "hold_admit":
            self.hold_admit = c["on"]
            if not c["on"]:
                held, self.admit_held = self.admit_held, []
                for x in held:
                    self.ev("barrier.released", point="before:admission", ext=x[1])
                    self.admit_submission(*x)
        elif c["do"] == "f3":
            self.f3 = c["on"]
        elif c["do"] == "legacy":
            self.legacy[c["label"]] = c["group"]
            self.publish()
        elif c["do"] == "unlegacy":
            self.legacy.pop(c["label"], None)
            self.publish()
        return {"run": self.run, "eps": [{"id": e.id, "group": e.group, "pid": e.pid, "ix": e.ix, "alive": e.alive,
                                          "withdrawn": e.withdrawn, "label": e.ix and self.label(e.ix)} for e in self.eps.values()],
                "ops": [{"id": o.id, "ext": self.ext.get(o.id, ("-",))[0], "status": o.status, "extent": o.extent,
                         "reason": o.reason, "where": o.where, "group": self.group_of.get(o.id)} for o in self.ops.values()],
                "held": len(self.held), "admit_held": len(self.admit_held), "pub": self.rows(), "seq": self.seq}

    def flush(self):
        for e in self.trace[self.flushed:]:
            self.tracef.write(json.dumps({"wall": round(time.time(), 4), **e}, default=str) + "\n")
        self.flushed = len(self.trace)
        self.tracef.flush()


def main():
    work, windir = sys.argv[1], (sys.argv[2] if len(sys.argv) > 2 else None)
    s = Svc(work, windir)
    apps_l, ctl_l = socket.socket(socket.AF_UNIX), socket.socket(socket.AF_UNIX)
    apps_l.bind(os.path.join(work, "app.sock"))
    ctl_l.bind(os.path.join(work, "ctl.sock"))
    tcp = socket.socket()
    tcp.bind(("127.0.0.1", 0))
    for l in (apps_l, ctl_l, tcp):
        l.listen(16)
    with open(os.path.join(windir or work, "service.txt"), "w") as f:
        f.write(f"{tcp.getsockname()[1]} {s.token}\n")
    s.publish()
    pending, helpers = {}, {}             # app connections before attach; helper connections
    while True:
        for c in [c for c, h in helpers.items() if h.conn.fileno() < 0]:
            helpers.pop(c)
        socks = [apps_l, ctl_l, tcp, *pending, *helpers] + [e.link.conn for e in s.eps.values() if e.alive]
        r, _, _ = select.select(socks, [], [], 0.02)
        for x in r:
            if x is apps_l:
                c, _ = apps_l.accept()
                pending[c] = b""
            elif x is tcp:
                c, _ = tcp.accept()
                helpers[c] = Helper(c)
            elif x is ctl_l:
                c, _ = ctl_l.accept()
                c.sendall(json.dumps(s.control(json.loads(c.makefile("rb").readline())), default=str).encode() + b"\n")
                c.close()
            elif x in pending:
                pending[x] += x.recv(1 << 16)
                if len(pending[x]) >= 4 and len(pending[x]) >= 4 + struct.unpack(">I", pending[x][:4])[0]:
                    s.attach_app(x, dec(pending.pop(x)[4:]))
            elif x in helpers:
                try:
                    d = x.recv(1 << 20)
                except OSError:
                    d = b""
                if not d:
                    helpers.pop(x).conn.close()
                else:
                    helpers[x].buf += d
                    s.helper_data(helpers[x])
        s.pump()
        s.tick()
        s.report()
        s.flush()


if __name__ == "__main__":
    main()
