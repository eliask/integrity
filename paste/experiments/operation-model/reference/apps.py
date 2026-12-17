"""The application side of the reference: one small endpoint library plus two
applications, an editor (atomic, undoable edits) and a streaming reader
(bounded, reports an accepted extent). Control messages (cancel, ping, probe,
preference changes) are handled even while content processing is held."""
import hashlib, time

RULE = "literal-utf8@1"      # content is data: never keys, never control
OBLIGATIONS = ["publish interaction identity", "validate interaction at effect", "report a result with extent",
               "honor cancel for unapplied items", "answer control messages while content is held"]


def desc(b):
    if len(b) <= 256:
        return {"hex": b.hex()}
    return {"bytes": len(b), "sha256": hashlib.sha256(b).hexdigest(), "first_hex": b[:32].hex(), "last_hex": b[-32:].hex()}


class App:
    def __init__(self, prefs=None, **_):
        self.ep = self.ix = None
        self.inbox, self.held, self.reached, self.dead, self.emit = [], False, False, False, None
        self.prefs, self.n, self.oseq, self.keys = dict(prefs or {}), 0, 0, 0
        self.done, self.lose, self.deaf, self.fuse = {}, 0, 0, 0   # results by operation (idempotent retry); test hooks

    def obs(self, ev, **kv):
        self.oseq += 1
        self.emit({"t": "obs", "e": {"seq": self.oseq, "t": time.monotonic(), "src": "recipient", "ev": ev, **kv}})

    def rules(self):
        return {"interaction": self.ix, "recipient": self.ep, "interp": RULE, **self.prefs}

    def new_interaction(self, reason):
        self.n += 1
        self.ix = f"{self.ep}:{self.n}"
        self.emit({"t": "publish", "ix": self.ix})
        self.obs("interaction.changed", interaction=self.ix, reason=reason)

    def handle(self, m):
        t = m["t"]
        if t == "hello":
            self.ep = m["ep"]
            for k, v in self.prefs.items():
                self.emit({"t": "pref", "k": k, "v": v})
            self.start()
        elif t in ("key", "op"):
            if t == "op" and self.deaf:                     # test hook: the message is lost in transit
                self.deaf -= 1
                return
            if t == "op" and (m["op"] in self.done or any(x.get("op") == m["op"] for x in self.inbox)):
                return self.repeat(m)                       # a retry: report the earlier result, no second effect
            if t == "op":
                if "c" in m:
                    self.obs("path.read", reader=self.ep, data=desc(m["c"]))
                self.emit({"t": "received", "op": m["op"]})
            if self.misaddressed(m):
                return self.result(m, "refused", reason="wrong-endpoint")
            self.inbox.append(m)
            self.run()
        elif t == "cancel":
            for x in self.inbox:
                if x.get("op") == m["op"]:
                    self.inbox.remove(x)
                    self.obs("queue.discard", queue="reader", bytes=x["n"], cause="flush", reason="cancel")
                    return self.result(x, "discarded")
            self.emit({"t": "late", "op": m["op"]})
        elif t == "ping":
            self.emit({"t": "pong", "n": m["n"]})
        elif t == "hold":                                   # test hook: a barrier before apply
            self.held, self.reached = m["on"], False
            self.obs("barrier.held" if self.held else "barrier.released", point="before:apply")
            self.run()
        elif t == "probe":
            self.emit({"t": "state", **self.state(), "inbox": len(self.inbox)})
            self.obs("queue.level", queue="reader", bytes=sum(x.get("n", 0) for x in self.inbox),
                     units=len(self.inbox), capacity=None)
        elif t == "set":                                    # the owner changes its own preference
            self.prefs[m["k"]] = m["v"]
            self.emit({"t": "pref", "k": m["k"], "v": m["v"]})
        elif t == "lose":                                   # test hook: the next results never reach the session
            self.lose = m["n"]
        elif t == "deaf":                                   # test hook: the next op messages never arrive
            self.deaf = m["n"]
        elif t == "newix":                                  # test hook: the application starts a new interaction now
            self.fresh()
        elif t == "fuse":                                   # test hook: ... after this many more inbox items
            self.fuse = m["after"]
        elif t == "consume":
            self.consume(m["n"])
        elif t == "exit":
            self.dead = True

    def run(self):
        while self.inbox and not self.held:
            x = self.inbox.pop(0)
            self.process(x)
            if self.fuse:
                self.fuse -= 1
                if not self.fuse:
                    self.fresh()
        if self.held and self.inbox and not self.reached:
            self.reached = True
            self.obs("barrier.reached", point="before:apply")

    def process(self, x):
        self.effect(x) if x["t"] == "op" else self.key(x)

    def misaddressed(self, m):
        return m["ep"] != self.ep

    def stale(self, m):
        return m["ix"] != self.ix

    def fresh(self):
        self.new_interaction("redraw")

    def repeat(self, m):
        if m["op"] in self.done:
            self.emit(self.done[m["op"]])

    def result(self, m, outcome, extent=0, reason=None):
        r = {"t": "result", "op": m["op"], "outcome": outcome, "extent": extent, "n": m["n"],
             "reason": reason, "rules": self.rules()}
        self.done[m["op"]] = r
        if self.lose:
            self.lose -= 1
        else:
            self.emit(r)

    def effect(self, m):
        self.obs("op.interpreted", op=m["op"], **{"as": "content"}, extent=m["n"], rules=self.rules())
        if self.stale(m):                                   # validated where the effect happens
            self.obs("op.refused", op=m["op"], reason="expired", rules=self.rules())
            return self.result(m, "expired", reason="interaction-changed")
        if "c" in m:
            c = m["c"]
        else:                                               # direct route: fetch the snapshot ourselves
            with open(m["ref"], "rb") as f:
                c = f.read(self.want(m))
            self.obs("path.read", reader=self.ep, data=desc(c), source="clipboard")
        outcome, extent, reason = self.apply(m, c)
        if outcome == "refused":
            self.obs("op.refused", op=m["op"], reason=reason, rules=self.rules())
        else:
            self.obs("op.applied", op=m["op"], edit=self.edit_name, extent=extent, recipient=self.ep,
                     interaction=self.ix, rules=self.rules())
        self.result(m, outcome, extent, reason)

    def want(self, m):
        return m["n"]


class Editor(App):
    """Insert-at-end line editor. A paste, however long, is one undoable edit;
    each typed key is one. Enter submits the line and starts a new prompt."""
    edit_name = "insert"

    def start(self):
        self.text, self.undo, self.hist, self.groups, self.abandoned = "", [], [], 0, []
        self.new_interaction("start")

    def decode(self, c):
        return c.decode()

    def fresh(self):
        self.abandoned.append(self.text)
        self.text, self.undo = "", []
        self.new_interaction("redraw")

    def commit(self, text, **src):
        self.groups += 1
        self.text += text
        self.undo.append((f"g{self.groups}", text, src))
        self.obs("edit.committed", edit="insert", group=f"g{self.groups}", extent=len(text.encode()),
                 interaction=self.ix, **src)

    def apply(self, m, c):
        try:
            s = self.decode(c)
        except UnicodeDecodeError:
            return "refused", 0, "invalid-utf8"
        if s:
            self.commit(s, op=m["op"])
        return "applied", len(c), None

    def key(self, m):
        k = m["k"]
        self.keys += 1
        self.obs("input.key", key=k, ordinal=self.keys, interaction=self.ix)
        if k in ("Enter", "C-c"):
            if k == "Enter":
                self.hist.append(self.text)
                self.obs("line.submitted", text=self.text, interaction=self.ix)
            self.text, self.undo = "", []
            self.new_interaction("submit" if k == "Enter" else "interrupt")
        elif k == "Undo":
            if self.undo:
                g, s, _ = self.undo.pop()
                self.text = self.text[:-len(s)]
                self.obs("edit.undone", group=g, extent_removed=len(s.encode()))
        else:
            self.commit(k, key=self.keys)

    def state(self):
        return {"text": self.text, "undo": [[g, s, src] for g, s, src in self.undo], "hist": self.hist, "ix": self.ix,
                "abandoned": self.abandoned}


class StreamReader(App):
    """Bounded sink. Accepts a prefix that fits (never splitting a UTF-8
    character) and reports the accepted extent; the consumer frees space."""
    edit_name = "stream"

    def __init__(self, cap=8, **kw):
        super().__init__(**kw)
        self.cap = cap

    def start(self):
        self.sink, self.taken, self.closed, self.prefix = bytearray(), bytearray(), [], 0
        self.new_interaction("start")

    def want(self, m):
        return self.cap - len(self.sink) + 4

    def apply(self, m, c):
        n, k = m["n"], min(len(c), self.cap - len(self.sink))
        while 0 < k < len(c) and (c[k] & 0xC0) == 0x80:
            k -= 1
        self.sink += c[:k]
        self.prefix += k
        self.obs("stream.accepted", op=m["op"], prefix=self.prefix)
        self.obs("stream.closed", op=m["op"], extent=k, reason="complete" if k == n else "limit")
        return ("applied" if k == n else "partial"), k, None

    def consume(self, n):
        self.taken += self.sink[:n]
        del self.sink[:n]

    def key(self, m):
        self.keys += 1
        self.obs("input.key", key=m["k"], ordinal=self.keys, interaction=self.ix)
        if m["k"] == "EOF":
            self.closed.append(bytes(self.sink))
            self.new_interaction("stream-end")

    def state(self):
        return {"sink": bytes(self.sink), "taken": bytes(self.taken), "ix": self.ix, "closed": self.closed}


def make(spec):
    return {"editor": Editor, "stream": StreamReader}[spec["kind"]](**{k: v for k, v in spec.items() if k != "kind"})
