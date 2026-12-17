"""The session: views, live endpoints, operations, owner-scoped preferences and
a renderer. It routes; it never interprets content and never reads a terminal
setting to learn what an application is doing."""
import os, shutil, tempfile, time
from dataclasses import dataclass
from apps import RULE, desc

TERMINAL = {"applied", "partial", "refused", "discarded", "expired", "unknown"}


@dataclass
class Op:
    id: str
    view: str
    ep: str
    ix: str
    n: int
    by: str
    route: str                 # "message": content travels on the link; "direct": the app fetches a snapshot
    content: bytes = None      # kept only until a terminal status other than partial
    ref: str = None
    parent: str = None
    base: int = 0
    status: str = "new"        # new, sent, received, then a status in TERMINAL
    extent: int = None
    reason: str = None
    where: str = None          # which enforcement point decided
    cancel: str = None         # requested | too-late

    @property
    def terminal(self):
        return self.status in TERMINAL

    @property
    def accepted(self):
        return self.base + (self.extent or 0)


class Ep:
    def __init__(self, id, view, owner, link):
        self.id, self.view, self.owner, self.link = id, view, owner, link
        self.ix, self.prefs, self.alive, self.pend, self.seq, self.pong = None, {}, True, [], 0, None


class View:
    def __init__(self, id):
        self.id, self.stack, self.fg, self.rev, self.eff = id, [], None, 0, {}


class Session:
    def __init__(self, max_content=65536, max_out=4, barrier=True):
        self.max_content, self.max_out, self.barrier, self.policy = max_content, max_out, barrier, 1
        self.trace, self.seq = [], 0
        self.eps, self.views, self.ops, self.states = {}, {}, {}, {}
        self.rights, self.focused, self.nep, self.nop, self.nping = {"user"}, None, 0, 0, 0
        self.applied, self.pending = {}, []            # renderer: applied revision per view, requests not yet applied
        self.tmp = tempfile.mkdtemp(prefix="opmodel-")

    def ev(self, ev, **kv):
        self.seq += 1
        self.trace.append({"seq": self.seq, "t": time.monotonic(), "src": "controller", "ev": ev, **kv})

    def close(self):
        for ep in self.eps.values():
            ep.link.close()
        shutil.rmtree(self.tmp, ignore_errors=True)

    # ---- endpoints and views
    def view(self, id):
        return self.views.setdefault(id, View(id))

    def attach(self, view, owner, link):
        v, self.nep = self.view(view), self.nep + 1
        ep = self.eps[f"e{self.nep}"] = Ep(f"e{self.nep}", v, owner, link)
        v.stack.append(ep)
        self.set_fg(v, ep)
        link.send({"t": "hello", "ep": ep.id, "view": view, "owner": owner})
        return ep

    def set_fg(self, v, ep):
        old, v.fg = v.fg, ep
        self.ev("recipient.changed", **{"from": old and old.id, "to": ep and ep.id, "view": v.id})
        self.refresh(v)

    def activate(self, ep):
        self.set_fg(ep.view, ep)

    def suspend(self, ep):
        v = ep.view
        i = v.stack.index(ep)
        if v.fg is ep and i > 0:
            self.set_fg(v, v.stack[i - 1])

    def focus(self, view):
        self.focused = self.view(view).id

    def retire(self, ep, status, reason, where):
        """The recipient is gone. Outstanding operations end without a claim about effect."""
        ep.alive = False
        v = ep.view
        v.stack.remove(ep)
        for oid in list(ep.pend):
            op = self.ops[oid]
            self.finish(op, status, None, reason, where, evidence="transport-receipt" if op.status == "received" else None)
        self.ev("recipient.exited", recipient=ep.id)
        if v.fg is ep:
            self.set_fg(v, v.stack[-1] if v.stack else None)
        else:
            self.refresh(v)

    def detach(self, ep):
        self.pump()
        ep.link.send({"t": "exit"})
        self.retire(ep, "expired", "recipient-withdrawn", "session")
        ep.link.close()

    # ---- operations
    def paste(self, content, by="user", route="message", ep=None, ix=None, parent=None):
        ep = ep or (self.views[self.focused].fg if self.focused else None)
        content = content.encode() if isinstance(content, str) else content
        self.nop += 1
        op = self.ops[f"op{self.nop}"] = Op(f"op{self.nop}", ep and ep.view.id, ep and ep.id, ix or (ep and ep.ix),
                                              len(content), by, route, content, parent=parent)
        rules = {"interaction": op.ix, "recipient": op.ep, "interp": RULE, "policy": self.policy, **(ep.view.eff if ep else {})}
        self.ev("op.authorized", op=op.id, recipient=op.ep, interaction=op.ix, content=desc(content), extent=op.n, rules=rules)
        reason = self.admit(op, ep, by, route)
        if reason:
            return self.refuse(op, reason, rules)
        ep.seq += 1
        m = {"t": "op", "ep": ep.id, "seq": ep.seq, "op": op.id, "ix": op.ix, "n": op.n}
        if route == "message":
            m["c"] = content
            self.ev("path.offer", op=op.id, path="link", data=desc(content))
        else:
            op.ref = os.path.join(self.tmp, op.id)
            with open(op.ref, "wb") as f:
                f.write(content)
            os.chmod(op.ref, 0o400)
            m["ref"] = op.ref
        self.send(ep, m, op)
        if route == "message":
            self.ev("path.receipt", op=op.id, path="link", accepted=op.n)
        self.ev("op.submitted", op=op.id, route=route, extent_offered=op.n, rules=rules)
        op.status = "sent"
        ep.pend.append(op.id)
        return op

    def admit(self, op, ep, by, route):
        """The refusal reason at admission, or None."""
        if op.by not in self.rights:
            return "unauthorized"
        if ep is None or not ep.alive:
            return "no-recipient"
        if op.ix != ep.ix:
            return "expired"
        if route == "message" and op.n > self.max_content:
            return "too-large"
        if len(ep.pend) >= self.max_out:
            return "busy"

    def send(self, ep, m, op=None):
        ep.link.send(m)

    def retry(self, op):
        """Resend an operation that has no terminal status (its result or the message itself was lost). The
        application applies it at most once and reports the same result again."""
        if not op.terminal:
            ep = self.eps[op.ep]
            ep.seq += 1
            m = {"t": "op", "ep": ep.id, "seq": ep.seq, "op": op.id, "ix": op.ix, "n": op.n}
            m.update({"c": op.content} if op.route == "message" else {"ref": op.ref})
            self.send(ep, m, op)
        return op

    def refuse(self, op, reason, rules):
        self.ev("op.refused", op=op.id, reason=reason, rules=rules)
        self.finish(op, "refused", 0, reason, "session", evidence=None)
        return op

    def finish(self, op, status, extent, reason, where, evidence="application-effect", rules=None):
        op.status, op.extent, op.reason, op.where = status, extent, reason, where
        ep = self.eps.get(op.ep)
        if ep and op.id in ep.pend:
            ep.pend.remove(op.id)
        if status != "partial":
            self.release(op)
        self.ev("op.acknowledged", op=op.id, status=status, extent=extent, evidence=evidence, reason=reason, rules=rules)

    def release(self, op):
        op.content = None
        if op.ref and os.path.exists(op.ref):
            os.remove(op.ref)

    def continue_(self, op, by="user"):
        """Offer the unaccepted rest of a partial operation to the same recipient and interaction."""
        rest = op.content[op.extent:]
        new = self.paste(rest, by, op.route, self.eps[op.ep], op.ix, parent=op.id)
        new.base = op.accepted
        self.release(op)
        return new

    def cancel(self, op, by="user"):
        if by not in (op.by, "user"):
            return "unauthorized"
        if op.status == "partial":                          # drop the unaccepted rest; the accepted prefix stays
            self.release(op)
            op.cancel = "rest-released"
        elif op.terminal:
            op.cancel = "too-late"
        else:
            op.cancel = "requested"
            self.send(self.eps[op.ep], {"t": "cancel", "op": op.id}, op)
        return op.cancel

    def key(self, k):
        ep = self.views[self.focused].fg
        if ep:
            ep.seq += 1
            self.send(ep, {"t": "key", "ep": ep.id, "seq": ep.seq, "k": k})

    # ---- receiving from applications
    def pump(self):
        for ep in list(self.eps.values()):
            if ep.alive:
                for m in ep.link.recv():
                    self.on(ep, m)

    def settle(self, timeout=10):
        self.nping += 1
        live = [e for e in self.eps.values() if e.alive]
        for e in live:
            e.link.send({"t": "ping", "n": self.nping})
        end = time.monotonic() + timeout
        while True:
            self.pump()
            waiting = [e for e in live if e.alive and e.pong != self.nping]
            if not waiting:
                return
            if time.monotonic() > end:
                raise TimeoutError([e.id for e in waiting])
            waiting[0].link.wait(0.05)

    def on(self, ep, m):
        t = m["t"]
        op = self.ops.get(m.get("op"))
        if t == "obs":
            self.trace.append(m["e"])
        elif t == "publish":
            ep.ix = m["ix"]
        elif t == "pref":
            ep.prefs[m["k"]] = m["v"]
            self.refresh(ep.view)
        elif t == "received" and op.status == "sent":
            op.status = "received"
            self.ev("op.acknowledged", op=op.id, status="unknown", extent=None, evidence="transport-receipt", reason=None, rules=None)
        elif t == "result":
            self.finish(op, m["outcome"], m["extent"], m["reason"], "app", rules=m["rules"])
        elif t == "late":
            op.cancel = "too-late"
        elif t == "pong":
            ep.pong = m["n"]
        elif t == "state":
            self.states[ep.id] = m
        elif t == "eof" and ep.alive:
            self.retire(ep, "unknown", "recipient-exited", "session")

    # ---- owner-scoped preferences and the renderer
    def refresh(self, v):
        eff = {}
        for e in v.stack:                    # owners at or below the foreground owner, newest value wins
            eff.update(e.prefs)
            if e is v.fg:
                break
        if eff != v.eff:
            v.rev, v.eff = v.rev + 1, eff
            self.pending.append((v.id, v.rev))
            self.ev("ref.pref.requested", view=v.id, rev=v.rev, effective=eff)

    def step(self):
        """The renderer applies one pending request (it is asynchronous, so the caller decides when)."""
        if self.pending:
            view, rev = self.pending.pop(0)
            self.applied[view] = rev
            self.ev("ref.pref.applied", view=view, rev=rev)

    def frame(self, view):
        while self.barrier and any(p[0] == view for p in self.pending):
            self.step()                      # confirm application before the first frame
        rev, ok = self.applied.get(view, 0), self.applied.get(view, 0) == self.views[view].rev
        self.ev("ref.frame", view=view, applied_rev=rev, rev=self.views[view].rev, ok=ok)
        return ok
