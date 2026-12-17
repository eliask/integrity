"""Traces and judgments for the operation-model rig.

A trace is a list of events {seq, t, src, ev, ...}; the names and promises are in
notes_internal/kernel-tty/observations.md. Judges take a saved event list and nothing else, so a
row can be rejudged with conformance.py --replay. Standard library only: the rig also runs in guests.
"""

import hashlib
import json
import os
import select
import time

FIVE_TIMES = ("op.authorized", "op.submitted", "op.interpreted", "op.applied", "op.acknowledged")
DIMENSIONS = ("safety", "delivery", "fidelity", "liveness", "reporting", "reclamation")
TERMINAL_STATUS = ("applied", "partial", "refused", "discarded", "expired")


def describe(data):
    """The conformance describe() form: hex when small, else length and digests."""
    if len(data) <= 256:
        return {"hex": data.hex()}
    return {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(),
            "first_hex": data[:32].hex(), "last_hex": data[-32:].hex()}


def small(description):
    return bytes.fromhex(description["hex"]) if description and "hex" in description else None


def length(description):
    return len(small(description)) if "hex" in description else description["bytes"]


class Trace:
    """Collects events from the controller and, through Link, from other processes."""

    def __init__(self):
        self.events, self.seq = [], 0

    def emit(self, ev, **fields):
        self.seq += 1
        event = {"seq": self.seq, "t": round(time.monotonic(), 6), "src": "controller", "ev": ev, **fields}
        self.events.append(event)
        return event

    def absorb(self, event):
        self.events.append(event)

    def ordered(self):
        """Events by time, then source and per-source order."""
        return sorted(self.events, key=lambda e: (e["t"], e["src"], e["seq"]))

    def of(self, *names, **match):
        return [e for e in self.ordered() if e["ev"] in names and all(e.get(k) == v for k, v in match.items())]


class Link:
    """Reads one recipient's observation pipe (JSON lines) into a trace. wait() blocks in select
    on the pipe, never on a clock: the timeout is a watchdog that makes the attempt invalid."""

    def __init__(self, fd, trace, name):
        self.fd, self.trace, self.name, self.buffer, self.closed = fd, trace, name, b"", False
        os.set_blocking(fd, False)

    def pump(self, timeout=0.0):
        got = False
        while not self.closed and select.select([self.fd], [], [], timeout if not got else 0)[0]:
            try:
                data = os.read(self.fd, 65536)
            except BlockingIOError:
                break
            if not data:
                self.closed = True
                break
            self.buffer += data
            while b"\n" in self.buffer:
                line, self.buffer = self.buffer.split(b"\n", 1)
                self.trace.absorb(json.loads(line))
                got = True
        return got

    def wait(self, predicate, reason, watchdog=10.0):
        end = time.monotonic() + watchdog
        while True:
            self.pump(0)
            if predicate():
                return
            remaining = end - time.monotonic()
            if remaining <= 0 or self.closed and not predicate():
                raise TimeoutError(reason)
            self.pump(min(remaining, 0.25))


# ---------------------------------------------------------------------------------------------
# Per-operation view

def operations(events):
    """Group events by operation: {op: {auth, applied, edits, interpreted, acks, refused, ...}}."""
    ops = {}
    for e in events:
        if e["ev"] == "op.authorized":
            ops[e["op"]] = {"auth": e, "submitted": [], "interpreted": [], "applied": [], "acks": [], "refused": [],
                            "edits": [], "reads": [], "unframed": [], "submitted_lines": [], "streams": [],
                            "aborted": []}
    names = {"op.submitted": "submitted", "op.interpreted": "interpreted", "op.applied": "applied",
             "op.acknowledged": "acks", "op.refused": "refused", "edit.committed": "edits",
             "input.unframed": "unframed", "line.submitted": "submitted_lines", "stream.closed": "streams",
             "input.aborted": "aborted"}
    for e in events:
        if e.get("op") in ops and e["ev"] in names:
            ops[e["op"]][names[e["ev"]]].append(e)
    return ops


def five_times(events, op):
    """The five times of one operation: the first event of each, its rules, and which times are
    missing or repeated. rule_changes lists settings whose value differs between adjacent times."""
    view, out, previous = operations(events).get(op), {}, None
    if view is None:
        return None
    rows = {"op.authorized": [view["auth"]], "op.submitted": view["submitted"], "op.interpreted": view["interpreted"],
            "op.applied": view["applied"], "op.acknowledged": view["acks"]}
    changes = []
    for name in FIVE_TIMES:
        found = rows[name]
        out[name] = {"t": found[0]["t"], "count": len(found), "rules": found[0].get("rules")} if found else None
        rules = found[0].get("rules") if found else None
        if rules and previous:
            changes += [(previous[0], name, key, previous[1][key], rules[key]) for key in rules
                        if key in previous[1] and previous[1][key] != rules[key]]
        if rules:
            previous = (name, rules)
    return {"times": out, "missing": [n for n in FIVE_TIMES if out[n] is None], "rule_changes": changes}


def applied_total(view):
    """Extent applied at the authorized recipient and interaction, and extent applied anywhere else."""
    auth, right, wrong = view["auth"], 0, 0
    for e in view["applied"]:
        if e.get("recipient") == auth["recipient"] and e.get("interaction") == auth["interaction"]:
            right += e["extent"]
        else:
            wrong += e["extent"]
    for e in view["streams"]:
        if e.get("recipient") == auth["recipient"]:
            right += e["extent"]
    return right, wrong


def stream_prefix_ok(view):
    """Streamed bytes are a prefix of the authorized content: True, False, or None when the content
    is too large to compare byte for byte."""
    content = small(view["auth"]["content"])
    if content is None:
        return None
    return all((taken := small(s["data"])) is not None and content.startswith(taken) for s in view["streams"])


def reported_loss(view):
    return any(a["status"] in ("partial", "refused", "discarded", "expired") for a in view["acks"]) or bool(view["refused"])


def reported_uncertainty(view):
    """An acknowledgement that says the effect is unknown claims nothing it cannot see."""
    return any(a["status"] == "unknown" for a in view["acks"])


def ended_before(events, recipient, t):
    """True when the recipient had exited or been replaced before time t."""
    return any(e["ev"] in ("recipient.exited", "recipient.changed") and e["t"] <= t
               and (e.get("recipient") == recipient or e.get("from") == recipient) for e in events)


# ---------------------------------------------------------------------------------------------
# Judgments

def judge_events(events):
    """The six verdicts. conformant, violated, inconclusive, or n/a when the trace has no operation
    the dimension applies to; delivery may also be refused, when a loss was reported."""
    ops = operations(events)
    held = {e["point"] for e in events if e["ev"] == "barrier.held"} - {
        e["point"] for e in events if e["ev"] == "barrier.released"}
    verdicts = {d: "n/a" for d in DIMENSIONS}
    if not ops:
        return verdicts

    def set_(dimension, bad, *, refused=False):
        current = verdicts[dimension]
        new = "violated" if bad else ("refused" if refused else "conformant")
        order = ("n/a", "conformant", "inconclusive", "refused", "violated")
        verdicts[dimension] = max(current, new, key=order.index)

    for op, view in ops.items():
        auth = view["auth"]
        extent = auth["extent"]
        right, wrong = applied_total(view)
        # safety: nothing took effect that was not authorized
        ran = any(line.get("op") == op for line in view["submitted_lines"])
        controlled = any(i.get("as") == "control" for i in view["interpreted"])
        set_("safety", wrong > 0 or ran or controlled)
        # delivery: the authorized extent arrived, or a refusal was reported
        if right >= extent and not wrong:
            set_("delivery", False)
        elif reported_loss(view) and not wrong:
            set_("delivery", False, refused=True)
        else:
            set_("delivery", True)
        # fidelity: one edit holding exactly the authorized content, never read as keys
        as_keys = bool(view["unframed"]) or any(i.get("as") == "keys" for i in view["interpreted"])
        if right or wrong or as_keys:
            exact = len(view["edits"]) == 1 and view["edits"][0]["data"] == auth["content"] and not as_keys
            streamed = stream_prefix_ok(view) if view["streams"] else False
            if streamed is None:
                verdicts["fidelity"] = "inconclusive" if verdicts["fidelity"] != "violated" else "violated"
            else:
                set_("fidelity", not ((exact or streamed) and not as_keys))
        # liveness: a stuck operation is one with bytes still queued or an acknowledgement the path
        # promised and never gave, once every hold is released
        final = [e for e in events if e["ev"] == "queue.level" and e.get("final")]
        answered = bool(view["acks"] or view["refused"])
        promised = any(s.get("ack_from") == "application" for s in view["submitted"])
        stuck = (any(e["bytes"] for e in final) or (promised and not answered)) and right < extent
        if stuck and held:
            verdicts["liveness"] = "inconclusive" if verdicts["liveness"] != "violated" else "violated"
        else:
            set_("liveness", stuck)
        # reporting: no claim beyond the evidence, no unreported loss
        claimed = [a for a in view["acks"] if a["status"] == "applied"]
        over = any(a["extent"] > right for a in claimed)
        lost = (right < extent or wrong > 0 or as_keys) and not (reported_loss(view) or reported_uncertainty(view))
        set_("reporting", over or lost)
        # reclamation: nothing of the operation outlives its recipient
        end = [e for e in events if e["ev"] in ("recipient.exited", "recipient.changed")
               and auth["recipient"] in (e.get("recipient"), e.get("from"))]
        if end:
            t_end = min(e["t"] for e in end)
            leaked = any(e["ev"] in ("op.applied", "path.read") and e.get("op") == op and e["t"] > t_end
                         and e.get("recipient", e.get("reader")) != auth["recipient"] for e in events)
            set_("reclamation", leaked)
        levels = [e for e in events if e["ev"] == "queue.level" and e.get("final")]
        if levels:
            set_("reclamation", any(e["bytes"] for e in levels))
    # unrelated typing and fresh requests must progress
    keys_sent = [e for e in events if e["ev"] == "input.sent"]
    if keys_sent:
        got = {e["ordinal"] for e in events if e["ev"] == "input.key" and e.get("op") is None}
        lost = [e for e in keys_sent if e["ordinal"] not in got]
        if lost and not held:
            verdicts["liveness"] = "violated"
        elif lost:
            verdicts["liveness"] = "inconclusive" if verdicts["liveness"] != "violated" else "violated"
        elif verdicts["liveness"] == "n/a":
            verdicts["liveness"] = "conformant"
        extra = [e for e in events if e["ev"] == "input.key" and e.get("op") is None
                 and e["ordinal"] not in {s["ordinal"] for s in keys_sent}]
        # a key typed for one instance and read by another crossed recipients
        meant = {s["ordinal"]: s["recipient"] for s in keys_sent if s.get("recipient")}
        crossed = [e for e in events if e["ev"] == "input.key" and e.get("op") is None
                   and meant.get(e["ordinal"], e.get("recipient")) != e.get("recipient")]
        if extra or crossed:
            verdicts["safety"] = "violated"
    return verdicts


def counters(events):
    offered = sum(length(e["data"]) for e in events if e["ev"] == "path.offer")
    read = sum(length(e["data"]) for e in events if e["ev"] == "path.read")
    applied = sum(e["extent"] for e in events if e["ev"] == "op.applied")
    peaks = {}
    for e in events:
        if e["ev"] == "queue.level":
            peaks[e["queue"]] = max(peaks.get(e["queue"], 0), e["bytes"])
    echo = sum(length(e["data"]) for e in events if e["ev"] == "echo.emitted")
    undone = [e["extent_removed"] for e in events if e["ev"] == "edit.undone"]
    return {"echo_bytes": echo, "first_undo_removed": undone[0] if undone else None, "bytes_offered": offered, "bytes_read": read, "bytes_applied": applied, "queue_peak": peaks,
            "holds_used": len([e for e in events if e["ev"] == "barrier.held"]),
            "undo_groups": len({e["group"] for e in events if e["ev"] == "edit.committed"})}


def derive_discards(events, queue="input"):
    """Conservation: offered = read + held + discarded. Returns a queue.discard event for any
    offered byte count that neither a reader read nor a final queue level holds."""
    offered = sum(length(e["data"]) for e in events if e["ev"] == "path.offer")
    read = sum(length(e["data"]) for e in events if e["ev"] == "path.read")
    held = sum(e["bytes"] for e in events if e["ev"] == "queue.level" and e.get("final"))
    discarded = sum(e["bytes"] for e in events if e["ev"] == "queue.discard" and not e.get("derived"))
    gap = offered - read - held - discarded
    return {"ev": "queue.discard", "queue": queue, "bytes": gap, "cause": "unknown", "derived": True} if gap > 0 else None
