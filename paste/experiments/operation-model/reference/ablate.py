"""Capability ablations of the reference model (E5a). Each removes one capability and leaves the rest running:

  boundaries   no operation unit: the application receives anonymous per-character elements (still marked as
               data, tagged with the interaction), acknowledges each, and the session counts them. No grouping,
               no extent, no operation identity, no way to name one operation to cancel.
  lifetime     the queue and the owner state belong to the view, not to the endpoint: they outlive an exiting
               recipient and reach its successor, and the session no longer refuses a stale interaction at
               admission. Two parts can be removed alone: lifetime-endpoint, lifetime-admission.
  validation   the application does not check, where the effect happens, that the interaction is the one the
               operation was authorized for, nor that the content is valid text.
  completion   the application never reports a result. The session can only say what it saw: a receipt, so the
               operation ends as `unknown`. completion-claim is the same but reports the receipt as an effect.

    ablate.make(spec) builds the application, `AbSession(ab=...)` the session; with no ablation both are the reference."""
from apps import App, Editor, StreamReader, make as base_make
from session import Session

LIFE_E, LIFE_A, COMP = ("lifetime", "lifetime-endpoint"), ("lifetime", "lifetime-admission"), ("completion", "completion-claim")


class Missing(Exception):
    """A history needs information the ablated model no longer produces. args[0] says what; `dim` is the judgment it costs."""
    def __init__(self, what, dim="reporting"):
        super().__init__(what)
        self.dim = dim


def has(ab, *names):
    return bool(ab & set(names))


class AbApp:
    ab = frozenset()

    @property
    def emit(self):
        return self.out

    @emit.setter
    def emit(self, f):
        self.raw = f

    def out(self, m):
        if has(self.ab, *COMP) and m["t"] in ("result", "late"):
            return                                          # completion: nothing is ever reported
        if m["t"] == "eres" and has(self.ab, *COMP):
            return
        self.raw(m)

    def misaddressed(self, m):
        return False if has(self.ab, *LIFE_E) else super().misaddressed(m)

    def stale(self, m):
        return False if "validation" in self.ab else super().stale(m)

    def handle(self, m):
        t = m["t"]
        if t == "el":
            self.inbox.append(m)
            return self.run()
        if t == "flush":                                    # without operation identity a cancel can only empty the queue
            for x in self.inbox:
                if x["t"] == "el":
                    self.eres(x, "discarded", 0, "cancel")
            self.obs("queue.discard", queue="reader", bytes=len(self.inbox), cause="flush", reason="cancel")
            self.inbox.clear()
            return
        super().handle(m)

    def process(self, x):
        if x["t"] == "el":
            self.element(x)
        else:
            super().process(x)
        if "mid" in x:
            self.emit({"t": "consumed", "mid": x["mid"]})

    def element(self, x):
        b = x["k"].encode("utf-8", "surrogateescape")
        if self.stale(x):
            return self.eres(x, "expired", 0, "interaction-changed")
        outcome, extent, reason = self.apply_element(x, b)
        self.eres(x, outcome, extent, reason)

    def eres(self, x, outcome, extent, reason):
        if self.lose:                                       # the acknowledgement is lost
            self.lose -= 1
            return
        self.emit({"t": "eres", "eid": x["eid"], "outcome": outcome, "extent": extent, "reason": reason, "rules": self.rules()})


class AbEditor(AbApp, Editor):
    def decode(self, c):
        return c.decode("utf-8", "replace") if "validation" in self.ab else c.decode()

    def apply_element(self, x, b):
        try:
            s = self.decode(b)
        except UnicodeDecodeError:
            return "refused", 0, "invalid-utf8"
        self.commit(s, el=x["eid"])
        return "applied", len(b), None


class AbStream(AbApp, StreamReader):
    def apply_element(self, x, b):
        if len(self.sink) + len(b) > self.cap:
            return "partial", 0, "full"
        self.sink += b
        self.prefix += len(b)
        return "applied", len(b), None


def make(spec):
    ab = frozenset(spec.get("ablate") or ())
    if not ab:
        return base_make(spec)
    cls = {"editor": AbEditor, "stream": AbStream}[spec["kind"]]
    app = cls(**{k: v for k, v in spec.items() if k not in ("kind", "ablate")})
    app.ab = ab
    return app


class AbSession(Session):
    def __init__(self, ab=(), **kw):
        super().__init__(**kw)
        self.ab = frozenset(ab)
        self.journal, self.orphans, self.nmid = {}, {}, 0   # sent but unconsumed messages, per endpoint; per view, after exit

    def admit(self, op, ep, by, route):
        if op.by not in self.rights:
            return "unauthorized"
        if ep is None or not (ep.alive or has(self.ab, *LIFE_E)):
            return "no-recipient"
        if op.ix != ep.ix and not has(self.ab, *LIFE_A):
            return "expired"
        if route == "message" and op.n > self.max_content:
            return "too-large"
        if len(ep.pend) >= self.max_out:
            return "busy"

    def paste(self, *a, **kw):
        op = super().paste(*a, **kw)
        if "boundaries" in self.ab and op.status == "sent" and (op.n == 0 or has(self.ab, *COMP)):
            self.end_on_receipt(op, receipt=op.n > 0)
        return op

    def end_on_receipt(self, op, receipt=True):
        if has(self.ab, "completion-claim") and receipt:
            self.finish(op, "applied", op.n, None, "session", evidence="application-effect")
        else:
            self.finish(op, "unknown", None, "receipt-only" if receipt else "nothing-sent", "session",
                        evidence="transport-receipt" if receipt else None)

    def send(self, ep, m, op=None):
        t = m["t"]
        if "boundaries" in self.ab:
            if t == "op":
                return self.send_elements(ep, m, op)
            if t == "cancel":
                m = {"t": "flush"}
        if has(self.ab, *LIFE_E) and t in ("op", "key", "el"):
            if "mid" not in m:
                self.nmid += 1
                m = {**m, "mid": self.nmid}
            (self.journal.setdefault(ep.id, []) if ep.alive else self.orphans.setdefault(ep.view.id, [])).append(m)
        ep.link.send(m)

    def send_elements(self, ep, m, op):
        els = m["c"].decode("utf-8", "surrogateescape")
        op.left = op.tot = len(els)
        op.okn, op.fail = 0, None
        for i, ch in enumerate(els):
            ep.seq += 1
            self.send(ep, {"t": "el", "ep": ep.id, "seq": ep.seq, "k": ch, "ix": op.ix, "eid": f"{op.id}:{i}"})

    def attach(self, view, owner, link):
        ep = super().attach(view, owner, link)
        if has(self.ab, *LIFE_E):
            for m in self.orphans.pop(ep.view.id, []):
                self.send(ep, {**m, "ep": ep.id})
        return ep

    def retire(self, ep, status, reason, where):
        if not has(self.ab, *LIFE_E):
            return super().retire(ep, status, reason, where)
        ep.alive = False                                    # the endpoint stays in the view: its queue and its preferences remain
        self.orphans.setdefault(ep.view.id, []).extend(self.journal.pop(ep.id, []))
        self.ev("recipient.exited", recipient=ep.id)

    def release(self, op):
        if has(self.ab, *COMP) and op.ref:
            op.content = None                               # nothing says when the application is done with the snapshot
        else:
            super().release(op)

    def cancel(self, op, by="user"):
        if not has(self.ab, *COMP) or by not in (op.by, "user"):
            return super().cancel(op, by)
        op.cancel = "requested"                             # nothing says whether it is too late: always ask
        self.send(self.eps[op.ep], {"t": "cancel", "op": op.id}, op)
        return op.cancel

    def continue_(self, op, by="user"):
        if op.extent is None or op.status != "partial":
            raise Missing("no accepted extent without completion evidence: the rest cannot be continued", "delivery")
        return super().continue_(op, by)

    def on(self, ep, m):
        t = m["t"]
        if t == "consumed":
            self.journal[ep.id] = [x for x in self.journal.get(ep.id, []) if x["mid"] != m["mid"]]
        elif t == "eres":
            op = self.ops[m["eid"].split(":")[0]]
            if not op.terminal:
                op.left -= 1
                ok = m["outcome"] == "applied"
                op.okn += m["extent"] if ok else 0
                op.fail = op.fail or (None if ok else (m["outcome"], m["reason"]))
                if not op.left:
                    status = "applied" if not op.fail else "partial" if op.okn else op.fail[0]
                    self.finish(op, status, op.okn, op.fail and op.fail[1], "app", rules=m["rules"])
        elif t == "received" and has(self.ab, *COMP):
            if self.ops[m["op"]].status == "sent":
                self.end_on_receipt(self.ops[m["op"]])
        else:
            super().on(ep, m)
