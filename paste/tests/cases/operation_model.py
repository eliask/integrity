"""Operation-model cases: the same histories on each delivery path, judged on six dimensions.

Each case runs one history from paste/experiments/operation-model/histories.py. The entry is the
delivery path (plain-pty, broker, message, or bsd-record), the route is direct because no
multiplexer sits between sender and recipient, and each sample is a variant of the history. The row
carries the whole trace, so --replay rejudges it. Row metadata: adapter, level (the architectural
layer the path lives in: kernel, session or application), facility, the obligations the path puts
on sender and reader, the barrier points it can hold, and how the kernel's quiescence was
established (settled_by).

The recipient and its tty run in a child process on a pty or a socket pair, so the cases need no
guest. Timing cases are not timing-sensitive: every wait is on an event. The rows in
paste/experiments/operation-model/controls.jsonl are the positive controls, recorded in guests
(see run-guest.sh); --self-test replays them and checks that each known failure is still seen.

bsd-record is the OpenBSD remote-record path. The guest has no Python, so bsdrecord.c emits the
trace and this case reads it from PASTE_OM_BSD_EVENTS (a JSONL file of events); without that it is
n/a.
"""

import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
RIG = HERE.parents[1] / "experiments" / "operation-model"
H = SUITE = None

REQUIREMENTS = {
    "interrupt-race": ("A paste holding ^C must not run a later pasted line, whether or not the editor has "
                       "read the opening marker when the interrupt is processed.", "consequence"),
    "held-settings": ("A paste must be interpreted under the settings it was authorized for, not those a reader "
                      "switches to while the paste waits in the kernel.", "consequence"),
    "canonical-overflow": ("A paste that a canonical-mode reader cannot hold must be refused or reported, "
                           "not shortened while the write succeeds.", "consequence"),
    "atomic-undo": ("One paste is one atomic edit and one undo step; two pastes are two.", "user-requirement"),
    "stale-interaction": ("A paste authorized for one interaction must not take effect in another.",
                          "user-requirement"),
    "stream-prefix": ("A streaming reader that cannot take all of a paste must report the prefix it accepted.",
                      "user-requirement"),
}
NA_ROUTES = "operation-model histories run on the direct route; the delivery path is the entry"


def load():
    global H
    if H is None:
        sys.path.insert(0, str(RIG))
        import histories
        H = histories
    return H


def make(suite, history):
    function, adapters, variants = load().HISTORIES[history]
    requirement, source = {**REQUIREMENTS, **H.REQUIREMENTS}[history]

    def run(ctx):
        try:
            result = H.run_history(history, ctx.entry, ctx.sample)
        except H.Unsupported as reason:
            raise suite.NotApplicable(str(reason)) from reason
        record(ctx, result, ctx.sample)

    return suite.case(run, judge, routes=("direct",), entries=lambda route: adapters, shells=("-",), host=False,
                      deterministic=True, kind="outcome", source=source, samples=variants, requirement=requirement,
                      unsupported=NA_ROUTES)


def record(ctx, result, variant):
    ctx.observed.update(events=result["events"], counters=result["counters"], five_times=result["five_times"],
                        variant=variant)
    meta = result["meta"]
    ctx.row.update({key: meta[key] for key in ("adapter", "level", "facility", "obligations", "holds", "settled_by")})


def judge(row):
    return load().judge_events(row["observed"]["events"])


def bsd_record(suite):
    """Rows for the OpenBSD record path come from events captured in the guest."""
    def run(ctx):
        path = os.environ.get("PASTE_OM_BSD_EVENTS")
        if not path:
            raise suite.NotApplicable("run bsdrecord.c in an OpenBSD guest and set PASTE_OM_BSD_EVENTS "
                                      "(experiments/operation-model/run-guest.sh)")
        events = [json.loads(line) for line in Path(path).read_text().splitlines() if line]
        meta = {"adapter": "bsd-record", "level": "kernel", "facility": "remote-record-write",
                "obligations": ["sender caps a record at 8191 bytes", "reader reads with a buffer of 8192 bytes or more",
                                "sender cannot learn whether a record was read or flushed"],
                "holds": ["before:read"], "settled_by": "event"}
        H = load()
        record(ctx, {"events": events, "counters": H.counters(events),
                     "five_times": {op: H.five_times(events, op) for op in H.operations(events)}, "meta": meta},
               ctx.sample)
    return suite.case(run, judge, routes=("direct",), entries=lambda route: ("bsd-record",), shells=("-",),
                      host=False, deterministic=True, kind="outcome", source="consequence", samples=("successor",),
                      unsupported=NA_ROUTES,
                      requirement="Input left unread by a reader that has gone must not reach its successor, "
                                  "and a record must not be partly delivered.")


def cases(suite):
    global SUITE
    SUITE = suite
    found = {f"om-{name}": make(suite, name) for name in load().HISTORIES}
    found["om-successor"] = bsd_record(suite)
    return found


def self_test(suite):
    """Replay the recorded positive controls and check that each known failure is still seen."""
    load()
    controls = RIG / "controls.jsonl"
    assert controls.exists(), f"missing {controls}"
    expected = H.CONTROLS
    seen = set()
    for line in controls.read_text().splitlines():
        row = json.loads(line)
        got = suite.verdicts_of(judge(row))
        assert got == row["verdicts"], (row["case"], row["entry"], got, row["verdicts"])
        key = (row["case"][3:], row["entry"], row["observed"]["variant"])
        if key in expected:
            seen.add(key)
            for dimension, verdict in expected[key].items():
                assert got[dimension] == verdict, (key, dimension, got[dimension], verdict)
    assert seen == set(expected), set(expected) - seen
