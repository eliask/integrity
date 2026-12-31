"""Check that every client reaches the reviewed decision on every reference case, in its own
offset units. The gate runs this after it builds the clients:

  uv run --offline --no-project python -I text-policy/tests/client-agreement/run.py

The cases are those of the reference tables: tests/fixtures/invisibles/audit-cases.txt and
tests/fixtures/preset-matrix.txt, each with the outcome reviewed for prose, label and source.
Each client checks each case under the preset's pinned string, given the text as that client takes
it:

  text-inspect           the file's UTF-8 bytes, located in bytes;
  the Python binding     a str, located in code points;
  the JavaScript binding a string, located in UTF-16 units;
  the debugger's engine  the page's text, located in UTF-16 units.

The JavaScript binding and the debugger's engine each run twice, as their baseline WebAssembly
module and as the module built with WebAssembly SIMD, and every client must agree.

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
DEBUGGER_WASM = ROOT / "target/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm"
# The same modules built with WebAssembly SIMD, which browsers and Node load where they can.
BINDING_SIMD_WASM = ROOT / "target/wasm-simd/wasm32-unknown-unknown/release/text_policy_ffi.wasm"
DEBUGGER_SIMD_WASM = ROOT / "target/wasm-simd/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm"
PRESETS = ("prose", "label", "source")
# Each fixture: its path, the column of the code points, and the first of the three outcomes.
FIXTURES = (
    ("text-policy/tests/fixtures/invisibles/audit-cases.txt", 11, 6, 7),
    ("text-policy/tests/fixtures/preset-matrix.txt", 8, 3, 4),
)

_TP = None


def _python_binding():
    global _TP
    if _TP is None:
        if (ROOT / "target/debug/libtext_policy_ffi.dylib").is_file():
            library = ROOT / "target/debug/libtext_policy_ffi.dylib"
        else:
            library = LIBRARY
        os.environ.setdefault("TEXT_POLICY_LIB", str(library))
        sys.dont_write_bytecode = True
        sys.path.insert(0, str(ROOT / "text-policy-ffi/bindings/python"))
        import text_policy as tp  # noqa: E402

        _TP = (tp, tp.Options.for_max_input(4096))
    return _TP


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
    tp, options = _python_binding()
    policy = tp.Policy.parse(pin)
    result = dataclasses.asdict(policy.admit(text.encode("utf-8") if as_file(text) else text, options))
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


def compare_case(case_id: str, text: str, preset: str, expected: str, raw_replies: dict[str, dict]) -> list[str]:
    failures = []
    decisions = {name: Decision.of(text, reply) for name, reply in raw_replies.items()}
    where = f"{case_id} under {preset}"
    reference = decisions["text-inspect"]
    for client, decision in decisions.items():
        outcome = decision.outcome
        if client.startswith("debugger") and outcome.startswith("repair:?="):
            # The debugger names no repair rules; compare the accepted text.
            outcome = expected.split("=")[0] + "=" + outcome.split("=", 1)[1]
        if outcome != expected:
            failures.append(f"{where}: {client} gives {decision.outcome}, reviewed {expected}")
        if decision.violations != reference.violations:
            failures.append(f"{where}: {client} locates {decision.violations}, text-inspect {reference.violations}")
        if decision.repairs is not None and decision.repairs != reference.repairs:
            failures.append(f"{where}: {client} repairs {decision.repairs}, text-inspect {reference.repairs}")
    return failures


def self_test() -> None:
    def require_failure(errs: list[str], needle: str, case: str) -> None:
        if not any(needle in e for e in errs):
            raise SystemExit(f"self-test: {case}: expected failure containing {needle!r}, got {errs!r}")

    text = "a\u202eb"
    agreeing = {
        "text-inspect": {"outcome": "refuse", "unit": "bytes", "violations": [{"subject": "direction-overrides", "spans": [[1, 4]]}]},
        "Python": {"outcome": "refuse", "unit": "code_points", "violations": [{"subject": "direction-overrides", "spans": [[1, 2]]}]},
        "JavaScript": {"outcome": "refuse", "unit": "utf16_units", "violations": [{"subject": "direction-overrides", "spans": [[1, 2]]}]},
        "debugger": {"outcome": "refuse", "unit": "utf16_units", "violations": [{"subject": "direction-overrides", "spans": [[1, 2]]}]},
    }
    if errs := compare_case("bidi", text, "prose", "refuse:direction-overrides", agreeing):
        raise SystemExit(f"self-test: agreeing refusal failed: {errs!r}")

    wrong_outcome = {
        **agreeing,
        "JavaScript": {"outcome": "pass", "unit": "utf16_units", "surviving_unit": "utf16_units", "accepted": text.encode("utf-8").hex(), "signature": False, "repairs": []},
    }
    require_failure(
        compare_case("bidi", text, "prose", "refuse:direction-overrides", wrong_outcome),
        "gives pass, reviewed refuse:direction-overrides",
        "wrong client outcome",
    )

    simd_differs = {
        **agreeing,
        "JavaScript (SIMD)": {"outcome": "pass", "unit": "utf16_units", "surviving_unit": "utf16_units", "accepted": text.encode("utf-8").hex(), "signature": False, "repairs": []},
    }
    require_failure(
        compare_case("bidi", text, "prose", "refuse:direction-overrides", simd_differs),
        "JavaScript (SIMD) gives pass",
        "SIMD module disagrees",
    )

    wrong_span = {
        **agreeing,
        "Python": {"outcome": "refuse", "unit": "code_points", "violations": [{"subject": "direction-overrides", "spans": [[0, 1]]}]},
    }
    require_failure(
        compare_case("bidi", text, "prose", "refuse:direction-overrides", wrong_span),
        "locates",
        "shifted violation span",
    )

    repaired_hex = "a".encode("utf-8").hex()
    repair_agree = {
        "text-inspect": {
            "outcome": "pass", "unit": "bytes", "surviving_unit": "bytes", "accepted": repaired_hex,
            "signature": False, "repairs": [{"rule": "outer-whitespace", "source": [[1, 2]], "surviving": None}],
        },
        "Python": {
            "outcome": "pass", "unit": "code_points", "surviving_unit": "code_points", "accepted": repaired_hex,
            "signature": False, "repairs": [{"rule": "outer-whitespace", "source": [[1, 2]], "surviving": None}],
        },
    }
    missing_repair = {
        **repair_agree,
        "Python": {**repair_agree["Python"], "repairs": []},
    }
    require_failure(
        compare_case("trim", "a ", "label", "repair:outer-whitespace=0061", missing_repair),
        "repairs",
        "missing repair record",
    )
    print("client-agreement/run.py self-test passed.")


def main() -> None:
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return
    for artifact in (CLI, LIBRARY, BINDING_WASM, BINDING_SIMD_WASM, DEBUGGER_WASM, DEBUGGER_SIMD_WASM):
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
        ["node", str(HERE / "clients.mjs"), str(BINDING_WASM), str(BINDING_SIMD_WASM), str(DEBUGGER_WASM), str(DEBUGGER_SIMD_WASM)],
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
            for reply_part in (reply["js"], reply["js_simd"], reply["debugger"], reply["debugger_simd"]):
                reply_part.setdefault("surviving_unit", "utf16_units")
            failures.extend(
                compare_case(
                    case_id,
                    text,
                    PRESETS[index],
                    expected,
                    {
                        "text-inspect": via_cli(pin, text, Path(scratch)),
                        "Python": via_python(pin, text),
                        "JavaScript": reply["js"],
                        "JavaScript (SIMD)": reply["js_simd"],
                        "debugger": reply["debugger"],
                        "debugger (SIMD)": reply["debugger_simd"],
                    },
                )
            )
    print(
        f"{len(work) // 3} reference cases x 3 presets: text-inspect, the Python and JavaScript bindings and the "
        f"debugger's engine, the last two as baseline and SIMD modules, {'agree' if not failures else 'disagree'}"
    )
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
