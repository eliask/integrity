"""Check that every client reaches the reviewed decision on every reference case, in its own
offset units. The gate runs this after it builds the clients:

  uv run --offline --no-project python -I text-policy/tests/client-agreement/run.py

The cases are those of the reference tables: tests/fixtures/invisibles/audit-cases.txt and
tests/fixtures/preset-matrix.txt, each with the outcome reviewed for prose@1, label@1 and source@1.
Each client checks each case under the preset's pinned string, given the text as that client takes
it:

  text-inspect           the file's UTF-8 bytes, located in bytes;
  the Python binding     a str, located in code points;
  the JavaScript binding a string, located in UTF-16 units;
  the debugger's engine  the page's text, located in UTF-16 units.

A text that starts with U+FEFF goes to every client as a file's bytes instead, since only a file
has an encoding signature. Each client's outcome must be the reviewed one, and its violations and
repairs, converted to UTF-8 bytes, must be text-inspect's. The debugger shows the accepted text but
not the repairs, so its repairs are not compared.
"""

from __future__ import annotations

import dataclasses
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
CLI = ROOT / "target/debug/text-inspect"
LIBRARY = ROOT / "target/debug/libtext_policy_ffi.so"
BINDING_WASM = ROOT / "target/wasm32-unknown-unknown/release/text_policy_ffi.wasm"
DEBUGGER_WASM = ROOT / "target/wasm32-unknown-unknown/release/text_policy_debugger.wasm"
PRESETS = ("prose@1", "label@1", "source@1")
# Each fixture: its path, the column of the code points, and the first of the three outcomes.
FIXTURES = (
    ("text-policy/tests/fixtures/invisibles/audit-cases.txt", 11, 6, 7),
    ("text-policy/tests/fixtures/preset-matrix.txt", 8, 3, 4),
)

if (ROOT / "target/debug/libtext_policy_ffi.dylib").is_file():
    LIBRARY = ROOT / "target/debug/libtext_policy_ffi.dylib"
os.environ.setdefault("TEXT_POLICY_LIB", str(LIBRARY))
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "text-policy-ffi/bindings/python"))
import text_policy as tp  # noqa: E402

OPTIONS = tp.Options.for_max_input(4096)


def cases() -> list[tuple[str, str, tuple[str, str, str]]]:
    out = []
    for path, columns, points, first in FIXTURES:
        for line in (ROOT / path).read_text(encoding="utf-8").splitlines():
            if not line or line.startswith("#"):
                continue
            cols = line.split("|")
            if len(cols) != columns:
                raise SystemExit(f"{path}: {line!r} has {len(cols)} columns, not {columns}")
            text = "".join(chr(int(point, 16)) for point in cols[points].split())
            out.append((cols[0], text, tuple(cols[first:first + 3])))
    ids = [case_id for case_id, _, _ in out]
    if len(ids) != len(set(ids)):
        raise SystemExit("case IDs repeat across the fixtures")
    return out


def to_bytes(text: str, offset: int, unit: str) -> int:
    """The UTF-8 byte offset of `offset` units of `unit` into `text`."""
    if unit == "bytes":
        return offset
    count = 0
    for at, char in enumerate(text):
        if count == offset:
            return len(text[:at].encode("utf-8"))
        count += 2 if unit == "utf16_units" and ord(char) > 0xFFFF else 1
    if count == offset:
        return len(text.encode("utf-8"))
    raise ValueError(f"offset {offset} in {unit} splits a character of {text!r} or lies outside it")


def spans_in_bytes(text: str, spans, unit: str):
    if spans == "field":
        return "field"
    return [[to_bytes(text, start, unit), to_bytes(text, end, unit)] for start, end in spans]


def location_spans(location: dict):
    if location["kind"] == "whole_field":
        return "field"
    if location["kind"] == "disjoint":
        return location["spans"]
    return [location["span"]]


def subject(reason: dict) -> str:
    if reason["kind"] == "rule":
        return reason["rule"]
    if reason["kind"] == "repair_conflict":
        return f"conflict:{reason['rule']}"
    return reason["kind"]


@dataclasses.dataclass
class Decision:
    """A client's decision in the fixtures' vocabulary, and its locations in UTF-8 bytes."""

    outcome: str
    violations: list
    repairs: list | None

    @classmethod
    def of(cls, text: str, reply: dict) -> "Decision":
        unit = reply["unit"]
        if reply["outcome"] == "refuse":
            violations = sorted(
                (violation["subject"], spans_in_bytes(text, violation["spans"], unit))
                for violation in reply["violations"]
            )
            subjects = sorted({name for name, _ in violations})
            return cls(f"refuse:{'+'.join(subjects)}", violations, [])
        accepted = bytes.fromhex(reply["accepted"]).decode("utf-8")
        repairs = None
        rules = "?"
        if reply["repairs"] is not None:
            repairs = sorted(
                (
                    repair["rule"],
                    spans_in_bytes(text, repair["source"], unit),
                    None if repair["surviving"] is None
                    else spans_in_bytes(accepted, [repair["surviving"]], reply["surviving_unit"]),
                )
                for repair in reply["repairs"]
            )
            rules = "+".join(sorted({rule for rule, _, _ in repairs}))
        if accepted == text or (reply["signature"] and accepted == text[1:] and not repairs):
            return cls("signature" if reply["signature"] else "pass", [], repairs)
        points = " ".join(f"{ord(char):04X}" for char in accepted)
        return cls(f"repair:{rules}={points}", [], repairs)


def as_file(text: str) -> bool:
    return text.startswith("\ufeff")


def via_cli(pin: str, text: str, scratch: Path) -> dict:
    out = scratch / "accepted"
    out.unlink(missing_ok=True)
    result = subprocess.run(
        [str(CLI), "--policy-string", pin, "--format", "json", "-o", str(out), "-"],
        input=text.encode("utf-8"), capture_output=True,
    )
    report = json.loads(result.stdout)
    if report["outcome"] == "refuse":
        return {
            "outcome": "refuse",
            "unit": "bytes",
            "violations": [
                {"subject": subject(item["reason"]), "spans": location_spans(item["location"])}
                for item in report["refusal"]["violations"]["items"]
            ],
        }
    if report["outcome"] != "pass":
        raise SystemExit(f"text-inspect: {report}")
    accepted = report["accepted"]
    return {
        "outcome": "pass",
        "unit": "bytes",
        "surviving_unit": "bytes",
        "accepted": out.read_bytes().hex(),
        "signature": accepted["ingress"]["consumed_signature"] is not None,
        "repairs": [
            {"rule": repair["rule"], "source": location_spans(repair["source"]), "surviving": repair["surviving"]}
            for repair in accepted["repairs"]
        ],
    }


def via_python(pin: str, text: str) -> dict:
    policy = tp.Policy.parse(pin)
    result = dataclasses.asdict(policy.admit(text.encode("utf-8") if as_file(text) else text, OPTIONS))
    unit = result["ingress"]["offset_unit"]
    if "violations" in result:
        return {
            "outcome": "refuse",
            "unit": unit,
            "violations": [
                {"subject": subject(item["reason"]), "spans": location_spans(item["location"])}
                for item in result["violations"]["items"]
            ],
        }
    return {
        "outcome": "pass",
        "unit": unit,
        "surviving_unit": "code_points",
        "accepted": result["text"].encode("utf-8").hex(),
        "signature": result["ingress"]["consumed_signature"] is not None,
        "repairs": [
            {"rule": repair["rule"], "source": location_spans(repair["source"]), "surviving": repair["surviving"]}
            for repair in result["repairs"]
        ],
    }


def main() -> None:
    for artifact in (CLI, LIBRARY, BINDING_WASM, DEBUGGER_WASM):
        if not artifact.is_file():
            raise SystemExit(f"{artifact.relative_to(ROOT)} is missing; build the clients first")
    pins = {
        preset: subprocess.run(
            [str(CLI), "--print-policy-string", "--policy", preset], check=True, capture_output=True, text=True
        ).stdout.strip()
        for preset in PRESETS
    }
    work = [(case_id, text, index, expected[index]) for case_id, text, expected in cases() for index in range(3)]
    requests = "".join(
        json.dumps({"pin": pins[PRESETS[index]], "text": text, "file": as_file(text)}) + "\n"
        for _, text, index, _ in work
    )
    node = subprocess.run(
        ["node", str(HERE / "clients.mjs"), str(BINDING_WASM), str(DEBUGGER_WASM)],
        input=requests.encode("utf-8"), capture_output=True, check=False,
    )
    if node.returncode != 0:
        sys.stderr.write(node.stderr.decode("utf-8", "replace"))
        raise SystemExit("the JavaScript and debugger clients failed")
    replies = [json.loads(line) for line in node.stdout.decode("utf-8").splitlines()]
    if len(replies) != len(work):
        raise SystemExit(f"the JavaScript and debugger clients answered {len(replies)} of {len(work)} requests")

    failures = []
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as scratch:
        for (case_id, text, index, expected), reply in zip(work, replies):
            pin = pins[PRESETS[index]]
            for reply_part in (reply["js"], reply["debugger"]):
                reply_part.setdefault("surviving_unit", "utf16_units")
            decisions = {
                "text-inspect": Decision.of(text, via_cli(pin, text, Path(scratch))),
                "Python": Decision.of(text, via_python(pin, text)),
                "JavaScript": Decision.of(text, reply["js"]),
                "debugger": Decision.of(text, reply["debugger"]),
            }
            where = f"{case_id} under {PRESETS[index]}"
            reference = decisions["text-inspect"]
            for client, decision in decisions.items():
                outcome = decision.outcome
                if client == "debugger" and outcome.startswith("repair:?="):
                    # The debugger names no repair rules; compare the accepted text.
                    outcome = expected.split("=")[0] + "=" + outcome.split("=", 1)[1]
                if outcome != expected:
                    failures.append(f"{where}: {client} gives {decision.outcome}, reviewed {expected}")
                if decision.violations != reference.violations:
                    failures.append(f"{where}: {client} locates {decision.violations}, text-inspect {reference.violations}")
                if decision.repairs is not None and decision.repairs != reference.repairs:
                    failures.append(f"{where}: {client} repairs {decision.repairs}, text-inspect {reference.repairs}")
    print(
        f"{len(work) // 3} reference cases x 3 presets: text-inspect, the Python and JavaScript bindings and the "
        f"debugger's engine {'agree' if not failures else 'disagree'}"
    )
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
