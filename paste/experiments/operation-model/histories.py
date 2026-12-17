"""Histories: the same scripted event sequences run on every delivery path that can run them.

    uv run --offline --no-project python -I histories.py list
    uv run --offline --no-project python -I histories.py run HISTORY ADAPTER [VARIANT] [--out FILE]

A history is a function of a started adapter. It holds and releases barrier points, never sleeps,
and ends with adapter.finish(). run_history() returns the trace with its verdicts and counters; the
conformance cases (paste/tests/cases/operation_model.py) and the guest runner both call it.
"""

import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from adapters import ADAPTERS, Unsupported  # noqa: E402
from observe import Trace, counters, five_times, judge_events, operations  # noqa: E402
import e3  # noqa: E402

LATE = b"echo one\r\x03\recho ran\r"  # a line, an interrupt, and a second line the user did not mean to run
FRESH = b"K"


# ---- histories

def interrupt_race(a, variant):
    """Zsh's ^C race with the schedule fixed. A paste holding ^C reaches a line editor that has not
    yet read the opening marker; the kernel's interrupt handling then discards the marker.
    stock: the tail arrives as typed lines and the second line runs. noflsh: the paste survives
    and the editor drops it. On the broker nothing is held: it sends the next line only after the
    reader took the last, so the marker is read before the interrupt."""
    held = a.name == "plain-pty"
    if held:
        a.hold("before:read")
        a.wait_reached("before:read")
    signals = len(a.seen("signal.caught"))
    a.paste("P1", LATE)
    if held:
        a.wait(lambda: len(a.seen("signal.caught")) > signals, "no interrupt reached the editor")
        a.settle()
        a.control(cmd="snapshot")
        a.release("before:read")
    a.drain()
    a.end_scope()
    a.type_key(FRESH)
    a.drain()


def canonical_overflow(a, variant):
    """Linux canonical mode keeps at most 4095 data bytes of a line and drops the rest while the
    write succeeds and echo shows every byte. variant is the number of data bytes."""
    size = int(variant)
    a.paste("P1", (b"0123456789abcdef" * (size // 16 + 1))[:size])
    a.settle()
    a.drain()
    a.end_scope()
    a.type_key(FRESH + b"\n")
    a.drain()


def held_settings(a, variant):
    """E1's held race with the schedule fixed. The reader's interrupt key is off when the paste is
    authorized and written; the paste then waits unprocessed behind a full input queue, and the
    reader turns the interrupt key on before it reads. interrupt-on: the settings at processing
    govern, so the ^C inside the paste raises SIGINT and discards its opening marker. unchanged: the
    same history with no change, the control."""
    a.hold("before:read")
    a.wait_reached("before:read")
    a.fill_input()
    a.paste("P1", b"ab\x03cd", ack="receipt")
    if variant == "interrupt-on":
        a.set("interrupt-keys", True)
    signals = len(a.seen("signal.caught"))
    a.release("before:read")
    if variant == "interrupt-on":
        a.wait(lambda: len(a.seen("signal.caught")) > signals, "the late setting did not govern")
    a.settle()
    a.drain()
    a.end_scope()
    a.type_key(FRESH)
    a.drain()


def atomic_undo(a, variant):
    """One paste of "ab" is one undo step; two pastes of "a" and "b" are two; five identical
    pastes are five. The first undo is observed after the last paste."""
    pastes = {"one-paste": [b"ab"], "two-pastes": [b"a", b"b"], "five-identical": [b"x"] * 5}[variant]
    for number, content in enumerate(pastes, 1):
        a.paste(f"P{number}", content)
        a.drain()
        a.end_scope()
    a.undo()
    a.type_key(FRESH)
    a.drain()


def stale_interaction(a, variant):
    """A paste authorized for one interaction waits at the point of effect while the prompt changes.
    An application that validates there refuses it; one that does not applies it to the new prompt."""
    if a.name != "message" and variant == "validate":
        raise Unsupported("a terminal write carries no interaction, so the application has nothing to validate")
    a.hold("before:apply")
    a.paste("P1", b"rm -rf build")
    a.wait_reached("before:apply")
    a.new_interaction("i1", "prompt-changed")
    a.release("before:apply")
    a.drain()
    a.end_scope()
    a.type_key(FRESH)
    a.drain()


def stream_prefix(a, variant):
    """A streaming reader with a capacity reports the prefix it accepted. variant: limit-8 takes 8 of
    20 bytes and must report partial; fits takes all 20."""
    a.paste("P1", b"0123456789abcdefghij")
    a.settle()
    a.wait(lambda: a.seen("op.acknowledged"), "the reader gave no acknowledgement")


HISTORIES = {
    "interrupt-race": (interrupt_race, ("plain-pty", "broker"), ("stock", "noflsh")),
    "canonical-overflow": (canonical_overflow, ("plain-pty",), ("4094", "4096", "4097")),
    "held-settings": (held_settings, ("plain-pty",), ("interrupt-on", "unchanged")),
    "atomic-undo": (atomic_undo, ("plain-pty", "broker", "message"), ("one-paste", "two-pastes", "five-identical")),
    "stale-interaction": (stale_interaction, ("plain-pty", "message"), ("validate", "unvalidated")),
    "stream-prefix": (stream_prefix, ("message",), ("limit-8", "fits")),
}
HISTORIES.update(e3.HISTORIES)
REQUIREMENTS = dict(e3.REQUIREMENTS)  # the WP1 histories' requirements live in the conformance cases


ALL_CONFORMANT = {d: "conformant" for d in ("safety", "delivery", "fidelity", "liveness", "reporting", "reclamation")}
# Positive controls (a known failure the rig must see) and negative controls (a clean history it must
# not flag), as (history, adapter, variant): the verdicts that must hold. conformance.py --self-test
# replays the rows recorded in controls.jsonl against these.
CONTROLS = {
    ("interrupt-race", "plain-pty", "stock"): {"safety": "violated", "delivery": "violated", "fidelity": "violated",
                                               "reporting": "violated", "reclamation": "conformant"},
    ("interrupt-race", "plain-pty", "noflsh"): {"safety": "conformant", "delivery": "violated"},
    ("interrupt-race", "broker", "stock"): {"safety": "conformant", "delivery": "refused", "reporting": "conformant"},
    ("canonical-overflow", "plain-pty", "4097"): {"safety": "conformant", "delivery": "violated",
                                                  "fidelity": "violated", "reporting": "violated"},
    ("canonical-overflow", "plain-pty", "4094"): ALL_CONFORMANT,
    ("held-settings", "plain-pty", "interrupt-on"): {"fidelity": "violated", "delivery": "violated"},
    ("held-settings", "plain-pty", "unchanged"): ALL_CONFORMANT,
    ("stale-interaction", "message", "validate"): {"safety": "conformant", "delivery": "refused"},
    ("stale-interaction", "message", "unvalidated"): {"safety": "violated", "delivery": "violated"},
    ("successor", "bsd-record", "successor"): {"safety": "violated", "reclamation": "violated", "delivery": "violated"},
}


def configure(history, adapter, variant):
    """The adapter keyword arguments a history and variant ask for."""
    if history in e3.HISTORIES:
        return e3.configure(history, adapter, variant)
    if history == "interrupt-race":
        return {"mode": "raw", "bracketed": True, "noflsh": variant == "noflsh"}
    if history == "held-settings":
        return {"mode": "raw", "bracketed": True, "isig": False}
    if history == "canonical-overflow":
        return {"mode": "canonical", "bracketed": False}
    if history == "stale-interaction":
        return {"validate": variant == "validate"} if adapter == "message" else {"mode": "raw", "bracketed": True}
    if history == "stream-prefix":
        return {"limit": 8 if variant == "limit-8" else 64}
    return {} if adapter == "message" else {"mode": "raw", "bracketed": True}


def run_history(history, adapter_name, variant):
    """Run one history on one adapter. Returns {"events", "verdicts", "counters", "meta", "five_times"}."""
    function, adapters, variants = HISTORIES[history]
    if adapter_name not in adapters:
        raise Unsupported(f"{history} does not run on {adapter_name}")
    if variant not in variants:
        raise ValueError(f"{history}: variant {variant} is not one of {variants}")
    trace = Trace()
    adapter = ADAPTERS[adapter_name](trace, **configure(history, adapter_name, variant))
    started = time.monotonic()
    try:
        adapter.start()
        function(adapter, variant)
        adapter.finish()
    except BaseException:
        try:
            adapter.close()
        except Exception:  # noqa: BLE001 - the original failure matters
            pass
        raise
    events = trace.ordered()
    return {"events": events, "verdicts": judge_events(events), "counters": counters(events),
            "meta": {**adapter.meta(), "settled_by": "stable-count" if any(
                e["ev"] == "barrier.held" for e in events) or adapter_name != "message" else "fence",
                "seconds": round(time.monotonic() - started, 3)},
            "five_times": {op: five_times(events, op) for op in operations(events)}}


def main(argv):
    if argv[:1] == ["list"]:
        for name, (_, adapters, variants) in HISTORIES.items():
            print(f"{name:<20} adapters {','.join(adapters):<26} variants {','.join(variants)}")
        return 0
    if argv[:1] == ["run"] and len(argv) >= 3:
        history, adapter, variant = argv[1], argv[2], (argv[3] if len(argv) > 3 and not argv[3].startswith("--")
                                                       else HISTORIES[argv[1]][2][0])
        result = run_history(history, adapter, variant)
        if "--out" in argv:
            Path(argv[argv.index("--out") + 1]).write_text(json.dumps(result) + "\n")
        print(json.dumps({"verdicts": result["verdicts"], "counters": result["counters"]}, indent=1))
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
