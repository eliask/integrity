"""The Python producer and consumer of the edition matrix (run.py), through the Python binding
over the native library that TEXT_POLICY_LIB names. It answers the requests agent.rs describes,
one JSON line per request line, with `Policy.build`, `Policy.parse`, `Policy.admit` and
`inspect` on UTF-8 bytes. Records are the binding's results as dictionaries; their locations are
the binding's own (`surviving` in code points of the accepted text), which run.py converts."""

from __future__ import annotations

import dataclasses
import json
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "text-policy-ffi/bindings/python"))
import text_policy as tp  # noqa: E402

OPTIONS = tp.tp_options_t.for_max_input(65536)
KINDS = {kind: kind.name.lower() for kind in tp.PolicyErrorKind}


def build(edition, preset, repertoire, actions, limits, bom):
    bounds = {}
    for limit in () if limits == "-" else limits.split(","):
        unit, low, high = limit.split(":")
        bounds[unit] = {"min": None if low == "-" else int(low), "max": None if high == "-" else int(high)}
    try:
        policy = tp.Policy.build(
            edition=edition,
            preset=None if preset == "-" else preset,
            repertoire="any" if repertoire == "any" else repertoire.split(","),
            actions={} if actions == "-" else dict(item.split("=") for item in actions.split(",")),
            limits=bounds,
            bom=bom,
        )
    except tp.TextPolicyError as error:
        if error.status == tp.Status.UNSUPPORTED:
            return {"error": {"status": "unsupported"}}
        return {"error": {"status": "policy_error"}}
    return {"pin": policy.policy_string}


def admit(pin, data):
    try:
        policy = tp.Policy.parse(pin)
    except tp.TextPolicyError as error:
        return {"error": {"kind": KINDS[error.kind], "span": list(error.span), "stage": "parse"}}
    result = policy.admit(data, OPTIONS, diagnostic=True)
    record = dataclasses.asdict(result)
    accepted = record.pop("text", None)
    return {
        "accepted": None if accepted is None else accepted.encode().hex(),
        "policy": policy.policy_string,
        "record": record,
    }


def inspect(edition, data):
    try:
        result = tp.inspect(
            edition, data, OPTIONS, occurrences=32, occurrences_per_feature=8, characters=32, scalars=32
        )
    except tp.TextPolicyError as error:
        if error.status == tp.Status.UNSUPPORTED:
            return {"error": {"status": "unsupported"}}
        raise
    return {"record": dataclasses.asdict(result)}


def answer(fields):
    match fields:
        case ["editions"]:
            return {"editions": tp.editions()}
        case ["build", *rest] if len(rest) == 6:
            return build(*rest)
        case ["admit", pin, data]:
            return admit(pin, bytes.fromhex(data))
        case ["inspect", edition, data]:
            return inspect(edition, bytes.fromhex(data))
    return {"error": {"status": "agent"}}


for line in sys.stdin:
    print(json.dumps(answer(line.rstrip("\n").split("\t")), ensure_ascii=False, sort_keys=True), flush=True)
