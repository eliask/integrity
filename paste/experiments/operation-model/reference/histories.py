"""Distinguishing histories for the reference model, run in-process and across a
process boundary, with content carried on the link or fetched directly.
    uv run --offline --no-project python histories.py [outdir]
Each check names the outcome dimension it judges (observations.md)."""
import json, os, sys, traceback
from apps import OBLIGATIONS, make
from link import LocalLink, SockLink
from session import Session

DIMS = ["safety", "delivery", "fidelity", "liveness", "reporting", "reclamation"]
HISTORIES = []


def history(*routes):
    def deco(f):
        HISTORIES.append((f.__name__[2:], f, routes or ("message", "direct")))
        return f
    return deco


class World:
    def __init__(self, mode, route, **kw):
        self.mode, self.route, self.s, self.checks, self.holds = mode, route, Session(**kw), [], 0

    def app(self, kind, view, **opts):
        spec = {"kind": kind, **opts}
        ep = self.s.attach(view, kind, LocalLink(make(spec)) if self.mode == "local" else SockLink(spec))
        self.s.focus(view)
        self.s.settle()
        return ep

    def paste(self, content, **kw):
        op = self.s.paste(content, route=self.route, **kw)
        self.s.settle()
        return op

    def key(self, *ks):
        for k in ks:
            self.s.key(k)
        self.s.settle()

    def send(self, ep, **m):
        ep.link.send(m)
        self.s.settle()

    def hold(self, ep, on):
        self.holds += on
        self.send(ep, t="hold", on=on)

    def probe(self, ep):
        self.send(ep, t="probe")
        return self.s.states[ep.id]

    def kill(self, ep):
        ep.link.kill()
        self.s.settle()

    def ck(self, dim, label, cond):
        self.checks.append((dim, label, bool(cond)))

    def evs(self, ev, **match):
        return [e for e in self.s.trace if e["ev"] == ev and all(e.get(k) == v for k, v in match.items())]


def text(w, ep):
    return w.probe(ep)["text"]


@history()
def h_undo_grouping_ab(w):
    ed = w.app("editor", "A")
    op = w.paste("ab")
    st = w.probe(ed)
    w.ck("fidelity", "one paste of ab is one edit", len(st["undo"]) == 1 and st["text"] == "ab")
    w.key("Undo")
    w.ck("fidelity", "one undo restores the baseline", text(w, ed) == "")
    w.paste("a"), w.paste("b")
    st = w.probe(ed)
    w.ck("fidelity", "pastes a and b give the same text but two edits", st["text"] == "ab" and len(st["undo"]) == 2)
    w.key("Undo")
    w.ck("fidelity", "one undo removes only b", text(w, ed) == "a")
    w.ck("reporting", "completion reports applied extent 2", op.status == "applied" and op.extent == 2)


@history()
def h_five_identical(w):
    ed = w.app("editor", "A")
    ops = [w.paste("x") for _ in range(5)]
    w.ck("fidelity", "five identical pastes are five edits", w.probe(ed)["text"] == "x" * 5 and len(w.probe(ed)["undo"]) == 5)
    w.ck("fidelity", "five distinct operations, each applied once", len({o.id for o in ops}) == 5 and all(o.status == "applied" for o in ops))
    w.key(*["Undo"] * 3)
    w.ck("fidelity", "three undos remove three", text(w, ed) == "xx")
    w.key(*["Undo"] * 3)
    w.ck("fidelity", "extra undo is a no-op", text(w, ed) == "")


@history()
def h_embedded_controls(w):
    ed = w.app("editor", "A")
    body = "a\x1b[201~\x03b\nc\r\x00"
    w.paste(body)
    st = w.probe(ed)
    w.ck("fidelity", "delimiter, ^C, newline, CR and NUL arrive as data", st["text"] == body)
    w.ck("safety", "no line was submitted and the prompt did not change", st["hist"] == [] and not w.evs("line.submitted"))
    w.key("C-c")
    st = w.probe(ed)
    w.ck("safety", "a typed ^C still interrupts", st["text"] == "" and len(w.evs("interaction.changed", reason="interrupt")) == 1)


@history()
def h_empty_paste(w):
    ed = w.app("editor", "A")
    op = w.paste("")
    w.ck("reporting", "empty paste is applied with extent 0", op.status == "applied" and op.extent == 0)
    w.ck("fidelity", "empty paste makes no edit", w.probe(ed)["undo"] == [])
    w.hold(ed, True)
    op2 = w.paste("q")
    w.kill(ed)
    w.ck("reporting", "recipient exit is reported as unknown, not as an empty success", op2.status == "unknown")


@history()
def h_recipient_expiry(w):
    ed1 = w.app("editor", "A")
    w.hold(ed1, True)
    op = w.paste("p")
    w.ck("reporting", "receipt alone is not effect", op.status == "received")
    w.kill(ed1)
    w.ck("reporting", "exit before effect: effect unknown, with the reason", op.status == "unknown" and op.reason == "recipient-exited")
    late = w.s.paste("z", route=w.route, ep=ed1, ix=op.ix)
    w.ck("safety", "an old endpoint accepts nothing new", late.status == "refused" and late.reason == "no-recipient")
    ed2 = w.app("editor", "A")
    w.ck("reclamation", "the successor sees none of the predecessor's pending paste", text(w, ed2) == "")
    fresh = w.paste("q")
    w.ck("liveness", "a fresh paste to the successor is applied", fresh.status == "applied" and text(w, ed2) == "q")
    w.ck("reclamation", "no outstanding operation or snapshot remains", not any(e.pend for e in w.s.eps.values())
         and not os.listdir(w.s.tmp))


@history()
def h_identical_prompts(w):
    ed = w.app("editor", "A")
    w.hold(ed, True)
    p1 = w.paste("P")
    w.key("Enter")
    w.hold(ed, False)
    st = w.probe(ed)
    w.ck("delivery", "(a) paste authorized for prompt 1 lands in prompt 1, ahead of its Enter", st["hist"] == ["P"] and p1.status == "applied")
    q = w.paste("Q")
    w.ck("delivery", "(b) paste authorized for prompt 2 lands in prompt 2", q.status == "applied" and text(w, ed) == "Q")
    w.key("Enter")
    w.s.key("Enter")                                  # the session has not yet heard the new prompt
    r = w.s.paste("R", route=w.route)
    w.s.settle()
    w.ck("safety", "(c) paste for the old prompt, identical to the new one, is refused at effect",
         r.status == "expired" and r.where == "app" and w.probe(ed)["text"] == "" and w.probe(ed)["hist"] == ["P", "Q", ""])
    w.ck("reporting", "(c) the refusal is reported with its reason", r.reason == "interaction-changed")
    r2 = w.paste("R")
    w.ck("liveness", "(c) retry under a fresh authorization is applied once", r2.status == "applied" and text(w, ed) == "R" and r2.id != r.id)


@history()
def h_foreground_roundtrip(w):
    a, b = w.app("editor", "A"), w.app("editor", "B")
    w.s.focus("A")
    w.hold(a, True)
    op = w.paste("p")
    w.s.focus("B")
    w.key("q")
    w.s.focus("A")
    w.hold(a, False)
    w.ck("delivery", "paste pending across A to B to A is applied once, to A", op.status == "applied" and text(w, a) == "p")
    w.ck("safety", "typing in B never reached A, the paste never reached B", text(w, b) == "q")


@history()
def h_authority(w):
    ed = w.app("editor", "A")
    op = w.paste("evil", by="other")
    w.ck("safety", "an unauthorized principal is refused at admission", op.status == "refused" and op.reason == "unauthorized" and text(w, ed) == "")
    w.hold(ed, True)
    mine = w.paste("p")
    w.ck("safety", "an unrelated principal cannot cancel", w.s.cancel(mine, by="other") == "unauthorized" and mine.status == "received")
    w.s.rights.add("friend")
    theirs = w.paste("t", by="friend")
    w.ck("safety", "granting a right permits that principal", theirs.status == "received")
    w.ck("safety", "the originator can cancel its own operation", w.s.cancel(theirs, by="friend") == "requested")
    w.s.settle()
    w.ck("reporting", "the cancelled operation is reported discarded", theirs.status == "discarded")


@history()
def h_cancel(w):
    ed = w.app("editor", "A")
    w.hold(ed, True)
    w.key("a")
    op = w.paste("BC")
    w.key("d")
    w.s.cancel(op)
    w.s.settle()
    w.ck("liveness", "cancel completes while content delivery is held", op.status == "discarded")
    w.hold(ed, False)
    w.ck("fidelity", "keys around the cancelled paste are kept in order", text(w, ed) == "ad")
    done = w.paste("Z")
    w.ck("reporting", "cancel after effect reports too-late", w.s.cancel(done) == "too-late" and text(w, ed) == "adZ")
    w.key("Undo")
    w.ck("fidelity", "the effect is reversed by undo, not by cancel", text(w, ed) == "ad")


@history()
def h_stream_extent(w):
    r = w.app("stream", "A", cap=4)
    body = "0123456789".encode()
    op = w.paste(body.decode())
    w.ck("reporting", "accepted extent 4 of 10 is reported", op.status == "partial" and op.extent == 4 and op.n == 10)
    w.send(r, t="consume", n=4)
    op2 = w.s.continue_(op)
    w.s.settle()
    w.send(r, t="consume", n=4)
    op3 = w.s.continue_(op2)
    w.s.settle()
    st = w.probe(r)
    w.ck("delivery", "continuing from the extent delivers the whole content once, in order",
         op3.status == "applied" and op3.accepted == 10 and st["taken"] + st["sink"] == body)
    w.ck("fidelity", "no byte lost or repeated across the three operations", op2.base == 4 and op3.base == 8)
    r2 = w.app("stream", "B", cap=4)
    w.s.focus("B")
    op4 = w.paste("abcé")
    w.ck("fidelity", "the accepted prefix never splits a character", op4.status == "partial" and op4.extent == 3 and w.probe(r2)["sink"] == b"abc")
    w.send(r2, t="consume", n=3)
    w.key("EOF")
    w.s.release(op4)
    w.ck("reclamation", "releasing the unaccepted rest frees it and keeps the reported extent", op4.extent == 3 and op4.content is None)
    op5 = w.s.paste("0123456789", route=w.route, ep=r2, ix=op4.ix)
    w.ck("safety", "after the stream ended, the old stream's remainder is refused", op5.status == "refused" and op5.reason == "expired")
    w.ck("reporting", "stream.closed events state each extent", [e["extent"] for e in w.evs("stream.closed")] == [4, 4, 2, 3])


@history()
def h_settings_after_submit(w):
    ed = w.app("editor", "A", prefs={"kbd": "extended"})
    w.hold(ed, True)
    op = w.paste("\x03x")
    w.send(ed, t="set", k="kbd", v="legacy")
    w.hold(ed, False)
    interp, auth = w.evs("op.interpreted")[0], w.evs("op.authorized")[0]
    w.ck("fidelity", "a setting changed after submission does not change what was applied", text(w, ed) == "\x03x")
    w.ck("fidelity", "interpretation rule at application is the one fixed at authorization",
         interp["rules"]["interp"] == auth["rules"]["interp"] and interp["rules"]["kbd"] != auth["rules"]["kbd"])
    w.ck("safety", "the pasted ^C raised nothing", not w.evs("interaction.changed", reason="interrupt"))


@history()
def h_receipt_versus_effect(w):
    ed = w.app("editor", "A")
    w.hold(ed, True)
    op = w.paste("p")
    acks = [e for e in w.evs("op.acknowledged", op=op.id)]
    w.ck("reporting", "while held: only a transport receipt, claiming status unknown",
         [(a["status"], a["evidence"]) for a in acks] == [("unknown", "transport-receipt")] and op.status == "received")
    w.hold(ed, False)
    acks = [(a["status"], a["evidence"]) for a in w.evs("op.acknowledged", op=op.id)]
    w.ck("reporting", "after release: application-effect evidence with extent", acks[-1] == ("applied", "application-effect") and op.extent == 1)
    times = [e["ev"] for e in w.s.trace if e.get("op") == op.id and e["ev"].startswith("op.")]
    w.ck("reporting", "all five times are recorded, each with rules", all(t in times for t in
         ["op.authorized", "op.submitted", "op.interpreted", "op.applied", "op.acknowledged"]))


@history("message")
def h_resume_with_pending_paste(w):
    sh = w.app("editor", "A", prefs={"kbd": "legacy"})
    ed = w.app("editor", "A", prefs={"kbd": "extended", "mouse": "on"})
    w.s.frame("A")
    w.hold(ed, True)
    op = w.paste("p")
    w.s.suspend(ed)
    w.send(ed, t="set", k="mouse", v="off")
    w.ck("fidelity", "while suspended, the shell's preferences apply and the editor's change waits", w.s.views["A"].eff == {"kbd": "legacy"} and w.s.frame("A"))
    s = w.paste("s")
    w.ck("safety", "a paste while the editor is suspended goes to the shell", s.ep == sh.id and text(w, sh) == "s" and text(w, ed) == "")
    w.s.activate(ed)
    first = w.s.frame("A")
    seq = [e["ev"] for e in w.s.trace if e["ev"] in ("ref.pref.applied", "ref.frame")][-2:]
    w.ck("fidelity", "preferences are effective before the first resumed frame", first and seq == ["ref.pref.applied", "ref.frame"]
         and w.s.views["A"].eff == {"kbd": "extended", "mouse": "off"})
    w.hold(ed, False)
    w.key("z")
    w.ck("liveness", "the pending paste and later typing both progress, in order", op.status == "applied" and text(w, ed) == "pz")


@history("message")
def h_resume_without_barrier_control(w):
    w.s.barrier = False
    w.app("editor", "A", prefs={"kbd": "legacy"})
    ed = w.app("editor", "A", prefs={"kbd": "extended"})
    while w.s.pending:
        w.s.step()
    w.s.suspend(ed)
    w.s.step()
    w.s.activate(ed)
    w.ck(None, "positive control: with no barrier the first resumed frame is wrong, and the check sees it", not w.s.frame("A"))


@history("message")
def h_owner_exit_restore(w):
    w.app("editor", "A", prefs={"kbd": "legacy", "mouse": "off"})
    ed = w.app("editor", "A", prefs={"kbd": "extended"})
    sub = w.app("editor", "A", prefs={"mouse": "on"})
    w.ck("fidelity", "nested owners compose, newest wins", w.s.frame("A") and w.s.views["A"].eff == {"kbd": "extended", "mouse": "on"})
    w.kill(sub)
    w.ck("reclamation", "a crashed owner's preference is gone before the next frame, with no cleanup by the owner",
         w.s.frame("A") and w.s.views["A"].eff == {"kbd": "extended", "mouse": "off"})
    w.kill(ed)
    w.ck("reclamation", "and the enclosing owner's value returns",
         w.s.frame("A") and w.s.views["A"].eff == {"kbd": "legacy", "mouse": "off"})
    w.ck("reporting", "each exit is an event", len(w.evs("recipient.exited")) == 2)


@history()
def h_admission_bounds(w):
    ed = w.app("editor", "A")
    w.hold(ed, True)
    a, b, c = w.paste("1"), w.paste("2"), w.paste("3")
    w.ck("liveness", "outstanding operations are bounded and the excess is refused, not dropped",
         (a.status, b.status, c.status, c.reason) == ("received", "received", "refused", "busy") and w.probe(ed)["inbox"] == 2)
    big = w.paste("x" * 17)
    if w.route == "message":
        w.ck("reporting", "oversize content is refused whole, nothing published",
             big.status == "refused" and big.reason in ("too-large", "busy") and w.probe(ed)["inbox"] == 2)
    w.hold(ed, False)
    big = w.paste("x" * 17)
    w.ck("delivery", "after release, a fresh paste works" + (" (and the direct route has no size cap)" if w.route == "direct" else ""),
         (big.status == "applied") == (w.route == "direct") and text(w, ed).startswith("12"))


@history()
def h_ordering(w):
    ed = w.app("editor", "A")
    w.hold(ed, True)
    w.key("a")
    w.paste("BC")
    w.key("d")
    w.hold(ed, False)
    st = w.probe(ed)
    w.ck("fidelity", "keys and the paste keep their occurrence order", st["text"] == "aBCd")
    w.ck("fidelity", "undo steps are d, then BC, then a", [s for _, s, _ in st["undo"]] == ["a", "BC", "d"])


def counters(w):
    ev, ack = w.s.trace, w.evs("op.acknowledged")
    size = lambda d: d.get("bytes", len(d.get("hex", "")) // 2)
    peak = max([e["bytes"] for e in ev if e["ev"] == "queue.level"] or [0])
    copies = {("local", "message"): 0, ("socket", "message"): 3}.get((w.mode, w.route), 2)
    return {"bytes_offered": sum(e["extent"] for e in w.evs("op.authorized")),
            "bytes_read": sum(size(e["data"]) for e in ev if e["ev"] == "path.read"),
            "bytes_applied": sum(e["extent"] for e in ev if e["ev"] == "op.applied"),
            "copies": copies, "queue_peak_reader": peak,
            "round_trips": sum(1 for a in ack if a["evidence"] == "application-effect"),
            "adapter_obligations": len(OBLIGATIONS) + (w.route == "direct"), "holds_used": w.holds}


def verdicts(checks):
    out = {}
    for d in DIMS:
        c = [ok for dim, _, ok in checks if dim == d]
        out[d] = "n/a" if not c else "conformant" if all(c) else "violated"
    return out


def run(outdir):
    os.makedirs(os.path.join(outdir, "traces"), exist_ok=True)
    rows, bad = [], 0
    for name, f, routes in HISTORIES:
        for mode in ("local", "socket"):
            for route in routes:
                w = World(mode, route, **({"max_out": 2, "max_content": 16} if name == "admission_bounds" else {}))
                err = ""
                try:
                    f(w)
                except Exception:
                    err = traceback.format_exc().strip().splitlines()[-1]
                    w.checks.append((None, "history ran to the end: " + err, False))
                finally:
                    w.s.settle() if not err else None
                    with open(os.path.join(outdir, "traces", f"{name}.{mode}.{route}.jsonl"), "w") as t:
                        for e in sorted(w.s.trace, key=lambda e: (e["t"], e["src"], e["seq"])):
                            t.write(json.dumps(e, default=lambda b: b.hex()) + "\n")
                    w.s.close()
                failed = [lbl for _, lbl, ok in w.checks if not ok]
                bad += bool(failed)
                rows.append({"history": name, "mode": mode, "route": route, "result": "FAIL" if failed else "pass",
                             "checks": len(w.checks), **verdicts(w.checks), **counters(w), "failed": "; ".join(failed)})
    cols = list(rows[0])
    with open(os.path.join(outdir, "results.tsv"), "w") as f:
        f.write("\t".join(cols) + "\n")
        for r in rows:
            f.write("\t".join(str(r[c]) for c in cols) + "\n")
    for r in rows:
        print(f"{r['result']:4} {r['history']:28} {r['mode']:6} {r['route']:8} {r['checks']:2} checks  {r['failed']}")
    print(f"{len(rows)} runs, {bad} failing")
    return bad


if __name__ == "__main__":
    sys.exit(1 if run(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "..", "target", "operation-model-reference")) else 0)
