"""Tests for the zero-dependency Python ctypes bindings of text-policy-ffi."""

from __future__ import annotations

import array
import ast
import ctypes
import dataclasses
import hashlib
import inspect
import json
import mmap
import os
import re
import sys
import typing
import unittest
from collections.abc import Callable
from pathlib import Path
from unittest import mock

BINDINGS_DIR = Path(__file__).resolve().parent
REPO_ROOT = BINDINGS_DIR.parents[2]
VECTORS_PATH = REPO_ROOT / "text-policy/spec/vectors/semantic-core-1.json"
POLICY_STRING_VECTORS = json.loads(
    (REPO_ROOT / "text-policy/spec/vectors/vectors.json").read_text(encoding="utf-8")
)["policy_strings"]

sys.path.insert(0, str(BINDINGS_DIR))
import text_policy as tp  # noqa: E402

sys.path.insert(0, str(BINDINGS_DIR.parent))
import record_types  # noqa: E402


EDITION_ID = "u18.0r1"
EDITION_DIGEST = "89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de"

PROSE_STRIP = {"edition": EDITION_ID, "preset": "prose@1", "repertoire": "any", "bom": "strip"}
LABEL_ANY = {"edition": EDITION_ID, "preset": "label@1", "repertoire": "any"}
NO_RULES = {"edition": EDITION_ID, "repertoire": "any"}


def native_units(units: list[int]) -> bytes:
    """Integer UTF-16 code units as native-endian bytes."""
    return array.array("H", units).tobytes()


def code_points_of_bytes(text: str) -> dict[int, int]:
    """The code-point index of each UTF-8 byte offset of `text` that starts or ends a code point."""
    index, offset = {0: 0}, 0
    for i, ch in enumerate(text):
        offset += len(ch.encode("utf-8"))
        index[offset] = i + 1
    return index


def same(offset: int) -> int:
    return offset


def relocated(
    record: object, inputs: Callable[[int], int], outputs: Callable[[int], int] = same
) -> object:
    """`record` with every range into the input moved through `inputs` and each `surviving`
    range through `outputs`; `before`, which counts UTF-8 bytes of a repair pass's input, is left
    as it is."""
    if isinstance(record, dict):
        moved = {}
        for key, value in record.items():
            if key in ("span", "consumed_signature") and value is not None:
                moved[key] = [inputs(value[0]), inputs(value[1])]
            elif key == "spans":
                moved[key] = [[inputs(a), inputs(b)] for a, b in value]
            elif key == "surviving" and value is not None:
                moved[key] = [outputs(value[0]), outputs(value[1])]
            elif key == "before":
                moved[key] = value
            else:
                moved[key] = relocated(value, inputs, outputs)
        return moved
    if isinstance(record, list):
        return [relocated(item, inputs, outputs) for item in record]
    return record


def accepted_record(result: tp.Accepted) -> dict[str, object]:
    return {"counts": result.counts, "ingress": result.ingress, "repairs": result.repairs}


def refusal_record(result: tp.Refused) -> dict[str, object]:
    record: dict[str, object] = {"at": result.at, "counts": result.counts, "ingress": result.ingress}
    if result.diagnostic is not None:
        record["diagnostic"] = result.diagnostic
    record["violations"] = dataclasses.asdict(result.violations)
    return record


def rule_violation(rule: str, span: list[int], scalar: int, name: str, classes: list[str]) -> dict[str, object]:
    return {
        "at": {"stage": "candidate"},
        "location": {"kind": "exact", "span": span},
        "reason": {
            "kind": "rule",
            "match": {"classes": classes, "kind": "scalar", "name": name, "scalar": scalar},
            "rule": rule,
        },
    }



GUARANTEES = REPO_ROOT / "text-policy/docs/guarantees.md"
SYMBOLS = REPO_ROOT / "text-policy-ffi/abi/symbols.txt"


def inventory(surface: str) -> list[tuple[set[str], str]]:
    """The bullets of the stability inventory in guarantees.md whose text starts with `surface`,
    such as "Python": the identifiers in each one's code spans, and its tier. A code span such as
    `STATUS_` or `tp_policy_builder_*` names every identifier with that prefix and is kept as the
    prefix; a span naming a file or package, such as `text-policy.d.ts`, names no identifier."""
    section = GUARANTEES.read_text(encoding="utf-8").partition("\n## Stability tiers\n")[2].partition("\n## ")[0]
    bullets = re.findall(r"^- (.*)\n  - \*\*Tier\.\*\* (.*)$", section, re.M)
    found = []
    for text, tier in bullets:
        if text.startswith(surface):
            spans = [span for span in re.findall(r"`([^`]+)`", text) if "-" not in span]
            names = {name.rstrip("*") for span in spans for name in re.findall(r"[A-Za-z_][A-Za-z0-9_]*\*?", span)}
            found.append((names, tier))
    if not found:
        raise AssertionError(f"guarantees.md lists no {surface} bullet")
    return found


def unlisted(names: set[str], listed: set[str]) -> list[str]:
    """The names in `names` that `listed` neither names nor covers with a prefix ending in `_`."""
    prefixes = tuple(name for name in listed if name.endswith("_"))
    return sorted(name for name in names if name not in listed and not name.startswith(prefixes))


def _found(reason_id: str) -> str:
    """The catalogue's phrase that completes "Your name ..." for a rule or reason ID."""
    catalogue = tp.catalogue()
    return next(entry["found"] for entry in [*catalogue["rules"], *catalogue["reasons"]] if entry["id"] == reason_id)

class TestTextPolicyBindings(unittest.TestCase):
    def test_the_stability_inventory_lists_every_python_export(self) -> None:
        listed = set().union(*(names for names, _ in inventory("Python")))
        exported = set(tp.__all__)
        methods = {name for name in dir(tp.Policy) if not name.startswith("_")}
        self.assertEqual(unlisted(exported | methods, listed), [], "exports guarantees.md does not list")
        # What a listed name can be: an export, or a member of an exported class or record.
        with self.assertRaises(tp.TextPolicyError) as raised:
            tp.Policy.parse("tp1:")
        members = {"text_policy"} | exported | set(vars(raised.exception))
        for name in exported:
            value = getattr(tp, name)
            if isinstance(value, type):
                members |= set(dir(value)) | set(getattr(value, "__annotations__", {}))
        prefixes = {name for name in listed if name.endswith("_")}
        self.assertEqual(sorted(listed - members - prefixes), [], "names guarantees.md lists that the binding lacks")
        self.assertEqual(
            sorted(prefix for prefix in prefixes if not any(name.startswith(prefix) for name in exported)), []
        )


    def test_typed_names_resolve_and_the_pin_is_exact(self):
        # A bare name, as a programmer types it, selects the latest version this library has; the
        # pinned string always records the exact versions and edition.
        bare = tp.Policy.build(
            edition="u18", preset="label", repertoire=["latin-text"], actions={"emoji": "reject"}
        )
        exact = tp.Policy.build(
            edition=EDITION_ID, preset="label@1", repertoire=["latin-text@1"], actions={"emoji@1": "reject"}
        )
        self.assertEqual(bare.policy_string, exact.policy_string)
        self.assertTrue(bare.policy_string.startswith(f"tp1:{EDITION_ID}:latin-text@1:"))
        self.assertIn(",emoji@1=reject,", bare.policy_string)
    def test_the_stability_inventory_lists_every_c_function_and_table_member_with_its_tier(self) -> None:
        bullets = inventory("C:")
        tiers = {"stable": "Stable", "experimental": "Experimental"}
        listed = {tier: set().union(*(n for n, t in bullets if t.startswith(word))) for tier, word in tiers.items()}
        symbols = [line.split() for line in SYMBOLS.read_text(encoding="utf-8").splitlines() if line and line[0] != "#"]
        stable = {name for name, version in symbols if not version.startswith("experimental")}
        members = {name.partition(".")[2] for name, version in symbols if version.startswith("experimental")}
        self.assertEqual(unlisted(stable, listed["stable"]), [], "stable functions the stable C bullet leaves out")
        self.assertEqual(unlisted(members, listed["experimental"]), [], "table members the experimental C bullet leaves out")
        # Every function listed is one the header declares, exported or inline.
        header = (REPO_ROOT / "text-policy-ffi/include/text_policy.h").read_text(encoding="utf-8")
        declared = set(re.findall(r"\b(tp_[a-z0-9_]+)\(", header))
        functions = {name for names in listed.values() for name in names if name.startswith("tp_") and not name.endswith("_t")}
        self.assertEqual(sorted(functions - declared - {"tp_policy_builder_"}), [])

    def test_abi_and_struct_layouts(self) -> None:
        self.assertEqual(
            (tp.ABI_VERSION_MAJOR, tp.ABI_VERSION_MINOR, tp.EXPERIMENTAL_ABI_VERSION, tp.INSPECTION_FORMAT),
            (1, 0, 7, "inspection-experimental-3"),
        )
        # The growable structs start with their size, which the binding sets.
        self.assertEqual(ctypes.sizeof(tp.Options), 32)
        self.assertEqual(tp.Options().size, 32)
        self.assertEqual(ctypes.sizeof(tp._tp_policy_error_t), 40)
        pointer = ctypes.sizeof(ctypes.c_void_p)

        def offsets(struct: type[ctypes.Structure]) -> list[tuple[str, int]]:
            return [(name, getattr(struct, name).offset) for name, *_ in struct._fields_]

        # LP64: 0, 4, 8, 16, 24 and 32 bytes; wasm32: 0, 4, 8, 12, 16 and 20.
        diagnostic = tp._tp_diagnostic_t
        self.assertEqual(ctypes.sizeof(diagnostic), 8 + 3 * pointer)
        self.assertEqual(
            offsets(diagnostic), [("size", 0), ("status", 4), ("buf", 8), ("cap", 8 + pointer), ("len", 8 + 2 * pointer)]
        )
        # The experimental request has no size or version: its layout is exact for the tier.
        request = tp._tp_inspection_request_t
        rules = -(-19 // pointer) * pointer
        self.assertEqual(ctypes.sizeof(request), rules + 2 * pointer)
        self.assertEqual(
            offsets(request),
            [
                ("occurrences", 0),
                ("occurrences_per_feature", 4),
                ("characters", 8),
                ("scalars", 12),
                ("every_rule", 16),
                ("packs", 17),
                ("skip_plain_whitespace", 18),
                ("rules", rules),
                ("rules_len", rules + pointer),
            ],
        )
        # The table's members are the header's, in its order: a function pointer each.
        header = (REPO_ROOT / "text-policy-ffi/include/text_policy.h").read_text(encoding="utf-8")
        table = header[header.index("typedef struct tp_experimental_v7_t {") : header.index("} tp_experimental_v7_t;")]
        members = re.findall(r"\(\*(\w+)\)\(", table)
        self.assertEqual([name for name, _ in tp._tp_experimental_v7_t._fields_], members)
        self.assertEqual(ctypes.sizeof(tp._tp_experimental_v7_t), len(members) * pointer)
        lib = tp._get_library()
        self.assertEqual(lib.tp_abi_version(), tp.ABI_VERSION_MAJOR << 16 | tp.ABI_VERSION_MINOR)
        self.assertIsNotNone(lib.tp_experimental_api(tp.EXPERIMENTAL_ABI_VERSION))
        self.assertIsNone(lib.tp_experimental_api(tp.EXPERIMENTAL_ABI_VERSION - 1))
        self.assertIsNotNone(lib.experimental)
        # A native library exports no experimental call by name: only the table reaches them.
        for name in members:
            with self.subTest(name), self.assertRaises(AttributeError):
                getattr(lib, f"tp_{name}")
        format_tag = tp._read_borrowed_bytes(lib.experimental.inspection_format, "tp_inspection_format")
        self.assertEqual(format_tag.decode("ascii"), tp.INSPECTION_FORMAT)

        zero = tp.Options()
        self.assertEqual((zero.input_bytes, zero.output_bytes, zero.storage_bytes), (0, 0, 0))

    def test_library_discovery_overrides(self) -> None:
        discovered = tp._discover_library_path()
        self.assertTrue(discovered.is_file())
        self.assertGreaterEqual(len(tp.editions(lib_path=discovered)), 1)

        prev = os.environ.get("TEXT_POLICY_LIB")
        try:
            os.environ["TEXT_POLICY_LIB"] = str(discovered)
            self.assertEqual(tp._discover_library_path(), discovered.resolve())
            os.environ["TEXT_POLICY_LIB"] = str(discovered.parent / "nonexistent_lib_name.so")
            with self.assertRaises(tp.TextPolicyError):
                tp._discover_library_path()
        finally:
            if prev is None:
                os.environ.pop("TEXT_POLICY_LIB", None)
            else:
                os.environ["TEXT_POLICY_LIB"] = prev

    def test_editions_and_default_options(self) -> None:
        eds = tp.editions()
        self.assertGreaterEqual(len(eds), 1)
        self.assertIn({"id": EDITION_ID, "digest": EDITION_DIGEST}, eds)

        options = tp.Options.for_max_input(1024)
        self.assertEqual(options.input_bytes, 1024)
        self.assertEqual(options.output_bytes, 4096)
        self.assertEqual(options.storage_bytes, 72 * 1024 + 65_536)

    def test_a_refusal_lists_its_violations_in_order_and_names_their_characters(self) -> None:
        actions = {"direction-overrides@1": "reject", "space-variants@1": "reject"}
        options = tp.Options.for_max_input(1024)
        text = "a\u00a0b\u00a0c\u202ed"
        with tp.Policy.build(**NO_RULES, actions=actions) as policy:
            refused = policy.admit(text, options, diagnostic=True)
            plain = policy.admit(text, options)
        self.assertIsInstance(refused, tp.Refused)
        self.assertEqual(refused.outcome, tp.OUTCOME_REFUSE)
        self.assertEqual(refused.at, {"stage": "candidate"})
        nbsp = ("space-variants@1", 0xA0, "NO-BREAK SPACE", ["White_Space"])
        rlo = ("direction-overrides@1", 0x202E, "RIGHT-TO-LEFT OVERRIDE", ["Cf", "Bidi_Control", "Default_Ignorable_Code_Point"])
        # Native UTF-16 input: each character takes one code unit.
        self.assertEqual(
            refused.violations,
            tp.KeptList(
                [
                    rule_violation(nbsp[0], [1, 2], *nbsp[1:]),
                    rule_violation(nbsp[0], [3, 4], *nbsp[1:]),
                    rule_violation(rlo[0], [5, 6], *rlo[1:]),
                ],
                total=3,
                truncated=False,
            ),
        )
        # Iterating a kept list gives the violations themselves.
        self.assertEqual([v["reason"]["rule"] for v in refused.violations], [nbsp[0], nbsp[0], rlo[0]])
        self.assertEqual((len(refused.violations), refused.violations[2]["location"]["span"]), (3, [5, 6]))
        self.assertEqual(
            refused.counts,
            [
                {"count": 1, "subject": {"kind": "rule", "rule": "direction-overrides@1"}},
                {"count": 2, "subject": {"kind": "rule", "rule": "space-variants@1"}},
            ],
        )
        self.assertEqual(refused.diagnostic, {"at": {"stage": "candidate"}, "text": text})
        self.assertIsNone(plain.diagnostic)
        self.assertEqual(plain.violations, refused.violations)

    def test_a_refusal_groups_its_findings_and_says_what_it_did_not_check(self) -> None:
        username = dict(
            edition=EDITION_ID,
            preset="label@1",
            repertoire=["latin-text@1"],
            actions={"paste-debris@1": "reject"},
            limits={"graphemes": {"min": 3, "max": 20}},
        )
        with tp.Policy.build(**username) as policy:
            # Two violations name one character (repertoire delegates Cf): one finding, at code points [2, 3).
            refused = policy.admit("Al\u200bice", policy.options_for_text(40))
            assert isinstance(refused, tp.Refused) and refused.findings is not None
            self.assertEqual(refused.violations.total, 2)
            (finding,) = refused.findings["items"]
            self.assertEqual(finding["location"], {"kind": "exact", "span": [2, 3]})
            self.assertEqual((finding["scalar"], finding["name"]), (0x200B, "ZERO WIDTH SPACE"))
            self.assertEqual(
                [reason["id"] for reason in finding["reasons"]],
                ["invisibles@1", "paste-debris@1"],
            )
            # The candidate check failed, so normalization and the length limits never ran.
            self.assertEqual(refused.findings["checks_not_run"], ["normalization", "limits"])
            self.assertEqual(refused.findings["ingress"], refused.ingress)
            explanation, next_step = tp.explain(finding["reasons"][0]["id"]) or ("", "")
            self.assertTrue(explanation and next_step.startswith("Remove"))
            # The finding in words, from the catalogue's phrases and the refusal alone: no text
            # around it, which only the check, holding the input, quotes.
            invisible = f"{_found('invisibles@1')} (U+200B ZERO WIDTH SPACE)"
            self.assertEqual(refused.descriptions, [invisible])
            checked = policy.check("Al\u200bice", policy.options_for_text(40))
            self.assertEqual([message["text"] for message in checked.messages], [f"{invisible} after 'Al'"])
            short = policy.admit("ab", policy.options_for_text(40))
            assert isinstance(short, tp.Refused)
            self.assertEqual(short.descriptions, [f"{_found('limit:min')} (2 graphemes, at least 3)"])
            # The check quotes bytes in their own encoding, and a later line says which line.
            text = "one\ntwo \u200b".encode("utf-16-le")
            in_bytes = policy.admit(text, policy.options_for_input(80), encoding="utf-16le")
            assert isinstance(in_bytes, tp.Refused) and in_bytes.descriptions is not None
            self.assertEqual(in_bytes.descriptions[-1], invisible)
            checked = policy.check(text, policy.options_for_input(80), encoding="utf-16le")
            self.assertEqual(checked.messages[-1]["text"], f"{invisible} after 'two ' on line 2")
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as prose:
            # A grapheme conflict names the character whose removal causes it, in code points.
            refused = prose.admit("\U0001F600e\u200b\u0301", prose.options_for_text(40))
            assert isinstance(refused, tp.Refused) and refused.findings is not None
            (finding,) = refused.findings["items"]
            self.assertEqual(
                finding["edited"],
                {"location": {"kind": "exact", "span": [2, 3]}, "name": "ZERO WIDTH SPACE", "scalar": 0x200B},
            )
            self.assertEqual(finding["reasons"][0]["id"], "repair_conflict:changes_grapheme_segmentation")
        self.assertIsNone(tp.explain("cr@2"))
        catalogue = tp.catalogue()
        self.assertEqual([check["id"] for check in catalogue["checks"]], ["repairs", "rules", "normalization", "limits"])
        self.assertTrue(all(rule["next_step"] for rule in catalogue["rules"]))
        for preset in catalogue["presets"]:
            with tp.Policy.build(edition=EDITION_ID, preset=preset["id"]) as built:
                settings = built.settings
                self.assertEqual(preset["bom"], settings["bom"], preset["id"])
                self.assertEqual(preset["rules"], settings["actions"], preset["id"])

    def test_a_refusal_names_its_input_form_and_units_as_a_pass_does(self) -> None:
        options = tp.Options.for_max_input(1024)
        native = "utf-16-le" if sys.byteorder == "little" else "utf-16-be"
        # U+1F600 before a right-to-left override: one code point, four UTF-8 bytes, two units.
        refused_text, passed_text = "\U0001f600\u202e", "\U0001f600"
        forms: list[tuple[Callable[[str], str | bytes], str | None, dict[str, object], list[int]]] = [
            (lambda t: t, None, {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "code_points"}, [1, 2]),
            (
                lambda t: t.encode("utf-8"),
                None,
                {"consumed_signature": None, "encoding": "utf-8", "offset_unit": "bytes"},
                [4, 7],
            ),
            (
                lambda t: b"\xff\xfe" + t.encode("utf-16-le"),
                "utf-16le",
                {"consumed_signature": [0, 2], "encoding": "utf-16le", "offset_unit": "bytes"},
                [6, 8],
            ),
            (
                lambda t: t.encode(native),
                "utf-16",
                {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "utf16_units"},
                [2, 3],
            ),
        ]
        with tp.Policy.build(**NO_RULES, actions={"direction-overrides@1": "reject"}, bom="strip") as policy:
            for encode, encoding, ingress, span in forms:
                data = encode(refused_text)
                with self.subTest(data=ascii(data)):
                    refused = policy.admit(data, options, encoding=encoding)
                    assert isinstance(refused, tp.Refused) and refused.findings is not None
                    self.assertEqual(refused.ingress, ingress)
                    self.assertEqual(refused.findings["ingress"], ingress)
                    self.assertEqual(refused.violations[0]["location"]["span"], span)
                    self.assertEqual(policy.check(data, options, encoding=encoding).ingress, ingress)
                    # A pass of the same form names it alike.
                    passed = policy.admit(encode(passed_text), options, encoding=encoding)
                    self.assertEqual((passed.outcome, passed.ingress), (tp.OUTCOME_PASS, ingress))

    def test_a_long_diagnostic_arrives_whole(self) -> None:
        # An unknown pack ID of 1500 letters under an intact checksum: the words name it, longer
        # than the first buffer the binding offers.
        pack = "x" * 1500 + "-text@1"
        body = f"tp1:{EDITION_ID}:{pack}"
        pinned = f"{body}:{hashlib.sha256(body.encode('ascii')).hexdigest()[:16]}"
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse(pinned)
        start = len(f"tp1:{EDITION_ID}:")
        self.assertEqual((ctx.exception.kind, ctx.exception.span), (tp.PolicyErrorKind.UNKNOWN_ID, (start, start + len(pack))))
        self.assertEqual(str(ctx.exception), f"unknown preset, rule or pack ID: {pack} (bytes {start}..{start + len(pack)})")
        self.assertGreater(len(str(ctx.exception)), tp._diagnosed.__defaults__[0])  # type: ignore[index]

    def test_too_large_to_check_names_the_resource_its_maximum_and_the_size(self) -> None:
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1", limits={"scalars": {"max": 4000}}) as policy:
            options = policy.options_for_text(4000)
            self.assertEqual((options.max_code_points, options.input_bytes), (4000, 16000))
            # 4000 code points above U+FFFF fit, though each takes two UTF-16 units.
            self.assertIsInstance(policy.admit("\U0001F600" * 4000, options), tp.Accepted)
            with self.assertRaises(tp.TextPolicyError) as ctx:
                policy.admit("x" * 4001, options)
            error = ctx.exception
            self.assertEqual(error.status, tp.STATUS_INPUT_TOO_LARGE)
            self.assertEqual(
                (error.resource, error.limit, error.actual, error.actual_exact, error.unit),
                ("input", 4000, 4001, True, "code_points"),
            )
            # Bytes count against the byte cap, located in bytes.
            with self.assertRaises(tp.TextPolicyError) as ctx:
                policy.admit(b"x" * 16001, options)
            self.assertEqual(
                (ctx.exception.resource, ctx.exception.limit, ctx.exception.actual, ctx.exception.unit),
                ("input", 16000, 16001, "bytes"),
            )
            # A cap the library hits gives its resource and a lower bound.
            tight = policy.options_for_input(64)
            tight.storage_bytes = 1
            with self.assertRaises(tp.TextPolicyError) as ctx:
                policy.admit("e\u0301" * 10, tight)
            self.assertEqual(
                (ctx.exception.status, ctx.exception.resource, ctx.exception.limit, ctx.exception.actual_exact),
                (tp.STATUS_STORAGE_CAPACITY, "storage", 1, False),
            )
        with tp.Policy.build(edition=EDITION_ID, actions={"direction-overrides@1": "reject"}) as rejecting:
            # A policy that repairs nothing produces only the decoded input.
            self.assertEqual(rejecting.options_for_input(4096).output_bytes, 6144)

    def test_inspect_counts_each_script_extensions_value(self) -> None:
        options = tp.Options.for_max_input(4096)
        # Seven Thai letters beside an Arabic word with a comma.
        text = "\u0e20\u0e32\u0e29\u0e32\u0e44\u0e17\u0e22 \u0645\u0631\u062d\u0628\u0627\u060c"
        result = tp.inspect(EDITION_ID, text, options, rules=[], packs=False)
        self.assertIsInstance(result, tp.Inspection)
        self.assertEqual(result.outcome, tp.INSPECTION_COMPLETE)
        codes = [(entry["scalars"], [script["code"] for script in entry["scripts"]]) for entry in result.scripts]
        self.assertEqual(
            codes,
            [(7, ["Thai"]), (5, ["Arab"]), (1, ["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"])],
        )
        self.assertEqual(result.scripts[0]["scripts"], [{"code": "Thai", "name": "Thai"}])
        self.assertEqual(
            [script["name"] for script in result.scripts[2]["scripts"]],
            ["Arabic", "Garay", "Nko", "Hanifi_Rohingya", "Syriac", "Thaana", "Yezidi"],
        )
        self.assertFalse(any(f["feature"].startswith("rule/") for f in result.features))
        self.assertEqual(
            result.ingress, {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "code_points"}
        )
        self.assertEqual((result.format, result.scalars), (tp.INSPECTION_FORMAT, None))
        from_bytes = tp.inspect(EDITION_ID, text.encode("utf-8"), options, rules=[], packs=False)
        self.assertEqual((from_bytes.scripts, from_bytes.counts), (result.scripts, result.counts))
        self.assertEqual(from_bytes.ingress, {"consumed_signature": None, "encoding": "utf-8", "offset_unit": "bytes"})

        invalid = tp.inspect(EDITION_ID, "a\udc00", options)
        self.assertIsInstance(invalid, tp.InvalidEncoding)
        self.assertEqual(invalid.outcome, tp.INSPECTION_INVALID_ENCODING)
        self.assertEqual(
            (invalid.error, invalid.format, invalid.location),
            ("unpaired_low_surrogate", tp.INSPECTION_FORMAT, {"kind": "exact", "span": [1, 2]}),
        )
        self.assertEqual(invalid.ingress, result.ingress)
        with self.assertRaises(TypeError):
            tp.inspect(EDITION_ID, text, None)  # type: ignore[arg-type]
        with self.assertRaises(tp.TextPolicyError) as absent:
            tp.inspect("u99", text, options)
        self.assertEqual(absent.exception.status, tp.STATUS_UNSUPPORTED)
        with self.assertRaises(tp.TextPolicyError) as negative:
            tp.inspect(EDITION_ID, text, options, occurrences=-1)
        self.assertEqual(negative.exception.status, tp.STATUS_INVALID_ARGUMENT)

    def test_inspect_keeps_the_lowest_distinct_scalars_with_their_facts(self) -> None:
        options = tp.Options.for_max_input(4096)
        # Two Latin a's, a digit, a space, VARIATION SELECTOR-1 (Inherited and nothing else),
        # ROMAN NUMERAL EIGHT (Latin, Nl), SUPERSCRIPT TWO (Common, No), an unassigned scalar,
        # the Arabic comma (Common, with seven Script_Extensions), a Thai letter and the
        # combining acute accent (Inherited, with eight Script_Extensions).
        text = "aa1 \ufe00\u2167\u00b2\u0378\u060c\u0e01\u0301"
        full = tp.inspect(EDITION_ID, text, options, rules=[], packs=False, scalars=64)
        arabic_comma = ["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"]
        acute = ["Cher", "Cyrl", "Grek", "Latn", "Osge", "Sunu", "Tale", "Todr"]

        def scripts_of(item: dict[str, object]) -> list[str] | None:
            if item["script_set"] is None:
                return None
            return [script["code"] for script in full.scripts[item["script_set"]]["scripts"]]

        self.assertEqual(
            [(item["scalar"], item["category"], item["white_space"], scripts_of(item)) for item in full.scalars["items"]],
            [
                (0x20, "Zs", True, None),
                (0x31, "Nd", False, None),
                (0x61, "Ll", False, ["Latn"]),
                (0xB2, "No", False, None),
                (0x301, "Mn", False, acute),
                (0x378, "Cn", False, None),
                (0x60C, "Po", False, arabic_comma),
                (0xE01, "Lo", False, ["Thai"]),
                (0x2167, "Nl", False, ["Latn"]),
                (0xFE00, "Mn", False, None),
            ],
        )
        self.assertEqual((full.scalars["total"], full.scalars["truncated"]), (10, False))
        # Script entries count scalars, the two a's twice; the table lists each scalar once.
        self.assertEqual([entry["scalars"] for entry in full.scripts], [3, 1, 1, 1])

        # Keeping fewer keeps the lowest, with the exact total, and changes no count.
        four = tp.inspect(EDITION_ID, text, options, rules=[], packs=False, scalars=4)
        self.assertEqual(four.scalars, {"items": full.scalars["items"][:4], "total": 10, "truncated": True})
        self.assertEqual((four.counts, four.features, four.scripts), (full.counts, full.features, full.scripts))
        exact = tp.inspect(EDITION_ID, text, options, rules=[], packs=False, scalars=10)
        self.assertEqual(exact.scalars, full.scalars)
        from_bytes = tp.inspect(EDITION_ID, text.encode("utf-8"), options, rules=[], packs=False, scalars=64)
        self.assertEqual(from_bytes.scalars, full.scalars)
        empty = tp.inspect(EDITION_ID, "", options, scalars=4)
        self.assertEqual(empty.scalars, {"items": [], "total": 0, "truncated": False})
        with self.assertRaises(tp.TextPolicyError) as too_many:
            tp.inspect(EDITION_ID, text, options, scalars=1 << 32)
        self.assertEqual(too_many.exception.status, tp.STATUS_INVALID_ARGUMENT)

    def test_inspect_counts_only_the_rules_and_packs_it_asks_for(self) -> None:
        options = tp.Options.for_max_input(4096)
        # A right-to-left override, a zero width space and a Cyrillic letter.
        text = "a\u202eb\u200bc\u0430"
        matched = lambda result: [f["feature"] for f in result.features if f["feature"].startswith(("rule/", "repertoire/"))]
        listed = tp.inspect(EDITION_ID, text, options, rules=["direction-overrides@1"], packs=False)
        self.assertEqual(matched(listed), ["rule/direction-overrides@1"])
        with_packs = tp.inspect(EDITION_ID, text, options, rules=["direction-overrides@1"])
        self.assertIn("repertoire/latin-text@1", matched(with_packs))
        self.assertNotIn("rule/invisibles@1", matched(with_packs))
        self.assertIn("rule/invisibles@1", matched(tp.inspect(EDITION_ID, text, options)))
        with self.assertRaises(tp.TextPolicyError) as raised:
            tp.inspect(EDITION_ID, text, options, rules=["no-such-rule"])
        self.assertEqual(raised.exception.status, tp.Status.UNSUPPORTED)

    def test_inspect_locates_occurrences_and_characters_in_the_input_units(self) -> None:
        options = tp.Options.for_max_input(4096)
        # U+1F600 is one code point, two UTF-16 units and four UTF-8 bytes before the zero width
        # space, and the code points index the str.
        text = "\U0001f600a\u200bb"
        zwsp = {"classes": ["Cf", "Default_Ignorable_Code_Point"], "kind": "scalar", "name": "ZERO WIDTH SPACE", "scalar": 0x200B}
        self.assertEqual(text[2:3], "\u200b")
        native = text.encode("utf-16le" if sys.byteorder == "little" else "utf-16be")
        for data, encoding, span in (
            (text, None, [2, 3]),
            (text.encode("utf-8"), "utf-8", [5, 8]),
            (native, "utf-16", [3, 4]),
        ):
            with self.subTest(data=ascii(data)):
                result = tp.inspect(
                    EDITION_ID, data, options, encoding=encoding, occurrences=64, occurrences_per_feature=8, characters=8
                )
                location = {"kind": "exact", "span": span}
                self.assertIn(
                    {"feature": "rule/invisibles@1", "location": location, "match": zwsp},
                    result.occurrences["items"],
                )
                self.assertEqual(
                    result.characters,
                    {
                        "items": [{"classes": zwsp["classes"], "location": location, "name": "ZERO WIDTH SPACE", "scalar": 0x200B}],
                        "total": 1,
                        "truncated": False,
                    },
                )
                self.assertIn({"count": 1, "feature": "rule/emoji@1"}, result.features)
        # Keeping less changes no count.
        counted = tp.inspect(EDITION_ID, text, options)
        detailed = tp.inspect(EDITION_ID, text, options, occurrences=64, occurrences_per_feature=8, characters=8)
        self.assertEqual(counted.features, detailed.features)
        self.assertEqual(counted.characters, {"items": [], "total": 1, "truncated": True})

    def test_build_refuses_what_it_cannot_make(self) -> None:
        unknown = tp.STATUS_UNSUPPORTED
        invalid = tp.STATUS_INVALID_ARGUMENT
        refused = tp.STATUS_POLICY_ERROR
        cases = [
            (
                {"preset": "prose@1", "repertoire": []},
                refused,
                "select at least one repertoire pack",
            ),
            ({"repertoire": "any", "actions": {"emoji@1": "repair"}}, refused, "emoji@1 has no repair"),
            (
                {"repertoire": "any", "limits": {"graphemes": {"min": 3, "max": 2}}},
                refused,
                "graphemes minimum limit exceeds maximum",
            ),
            (
                {"repertoire": "any", "limits": {"bytes": {"max": 2**53}}},
                refused,
                "bytes limit exceeds the maximum 9007199254740991",
            ),
            (
                {"repertoire": "any", "actions": {"emoij": "reject"}},
                unknown,
                "this library does not know rule 'emoij'",
            ),
            ({"repertoire": ["klingon"]}, unknown, "this library does not know pack 'klingon'"),
            ({"preset": "prose@9", "repertoire": "any"}, tp.STATUS_UNSUPPORTED, "this library does not know preset 'prose@9'"),
            (
                {"repertoire": "any", "actions": {"emoji@1": "off"}},
                invalid,
                "action must be one of 'permit', 'reject', 'repair', got 'off'",
            ),
            ({"repertoire": "latin-text"}, invalid, "repertoire must be \"any\" or a list of pack IDs, got 'latin-text'"),
            (
                {"repertoire": "any", "limits": {"lines": {"max": 1}}},
                invalid,
                "unit must be one of 'bytes', 'scalars', 'utf16', 'graphemes', got 'lines'",
            ),
            (
                {"repertoire": "any", "limits": {"bytes": {"maximum": 1}}},
                invalid,
                "bytes bounds take min and max, got ['maximum']",
            ),
            ({"repertoire": "any", "limits": {"bytes": {"max": -1}}}, invalid, "bytes max out of u64 range"),
            ({"repertoire": "any", "bom": "signature"}, invalid, "bom must be one of 'text', 'strip', got 'signature'"),
        ]
        for kwargs, status, message in cases:
            with self.subTest(message), self.assertRaises(tp.TextPolicyError) as ctx:
                tp.Policy.build(edition=EDITION_ID, **kwargs)
            self.assertEqual(ctx.exception.status, status)
            self.assertEqual(str(ctx.exception), message)
        absent = "u99"
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.build(edition=absent, repertoire="any")
        error = ctx.exception
        self.assertEqual(
            (error.status, error.requested_edition, error.installed_editions, error.is_unavailable()),
            (tp.STATUS_UNSUPPORTED, absent, [EDITION_ID], False),
        )
        self.assertEqual(str(error), f"this library does not install edition {absent!r}; it installs {EDITION_ID}")

    def test_a_policy_reads_back_its_settings_and_migrates_only_to_a_named_edition(self) -> None:
        settings = {
            "edition": EDITION_ID,
            "repertoire": ["greek-text@1", "latin-text@1"],
            "actions": {"cr@1": "repair", "emoji@1": "reject"},
            "limits": {"bytes": {"max": 64}, "graphemes": {"max": 20, "min": 3}},
            "bom": "strip",
        }
        with tp.Policy.build(**settings) as built, tp.Policy.parse(built.policy_string) as parsed:
            self.assertEqual(parsed.settings, settings)
            # Equal pinned strings are equal policies, as the README says, and hash alike.
            self.assertEqual(parsed, built)
            self.assertEqual(len({parsed, built}), 1)
            self.assertEqual(repr(parsed), f"Policy.parse({parsed.policy_string!r})")
            with tp.Policy.build(**{**settings, "bom": "text"}) as other:
                self.assertNotEqual(other, built)
            with parsed.with_edition(EDITION_ID) as same:
                self.assertEqual(same, parsed)
            absent = "u99"
            with self.assertRaises(tp.TextPolicyError) as ctx:
                parsed.with_edition(absent)
            self.assertEqual(
                (ctx.exception.status, ctx.exception.requested_edition, ctx.exception.installed_editions),
                (tp.STATUS_UNSUPPORTED, absent, [EDITION_ID]),
            )
        with self.assertRaises(tp.TextPolicyError):
            _ = built.settings

    def test_a_built_policy_round_trips_through_its_pinned_string(self) -> None:
        with tp.Policy.build(
            edition=EDITION_ID,
            preset="prose@1",
            actions={"emoji@1": "reject", "line-end-whitespace@1": "permit"},
            repertoire=["latin-text@1", "greek-text@1"],
            limits={"graphemes": {"max": 80}, "bytes": {"min": 0, "max": None}},
            bom="strip",
        ) as policy:
            pinned = policy.policy_string
            self.assertEqual(
                pinned.rsplit(":", 1)[0],
                f"tp1:{EDITION_ID}:greek-text@1+latin-text@1:bom=strip,bytes=0..,"
                "controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,"
                "direction-isolates@1=reject,direction-overrides@1=reject,emoji@1=reject,"
                "excessive-marks@1=reject,graphemes=..80,ideographic-space@1=reject,invisibles@1=reject,"
                "non-nfc@1=repair,"
                "nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject,"
                "replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject",
            )
            with tp.Policy.parse(pinned) as parsed:
                self.assertEqual(parsed.policy_string, pinned)

        # Idempotent close & closed-handle rejection.
        policy.close()
        with self.assertRaises(tp.TextPolicyError):
            _ = policy.policy_string
        with self.assertRaises(tp.TextPolicyError):
            policy.admit("a", tp.Options.for_max_input(8))

    def test_refuse_hidden_deletions_keeps_substitutions_and_refuses_invisibles(self) -> None:
        with self.assertRaises(TypeError):
            tp.Policy.build(edition=EDITION_ID, preset="prose@1", refuse_hidden_deletions=1)  # type: ignore[arg-type]
        for preset in ("prose@1", "label@1"):
            with tp.Policy.build(edition=EDITION_ID, preset=preset, refuse_hidden_deletions=True) as policy:
                pin = policy.policy_string
                self.assertIn("paste-debris@1=reject", pin)
                self.assertIn("non-nfc@1=repair", pin)
                with tp.Policy.parse(pin) as parsed:
                    self.assertEqual(parsed, policy)
                refused = policy.admit("Jo\u200bhn", policy.options_for_text(16))
                self.assertIsInstance(refused, tp.Refused)
        with tp.Policy.build(edition=EDITION_ID, preset="label@1", refuse_hidden_deletions=True) as policy:
            accepted = policy.admit("12\u2009b\u00a7", policy.options_for_text(16))
            self.assertIsInstance(accepted, tp.Accepted)
            self.assertEqual(accepted.text, "12 b\u00a7")
            refused_shy = policy.admit("hand\u00adbook", policy.options_for_text(16))
            self.assertIsInstance(refused_shy, tp.Refused)
            self.assertEqual(policy.settings["actions"]["soft-hyphens@1"], "reject")
            self.assertEqual(policy.settings["actions"]["space-variants@1"], "repair")
        with tp.Policy.build(
            edition=EDITION_ID,
            preset="label@1",
            refuse_hidden_deletions=True,
            actions={"soft-hyphens@1": "repair"},
        ) as policy:
            self.assertEqual(policy.settings["actions"]["soft-hyphens@1"], "repair")
            self.assertEqual(policy.settings["actions"]["paste-debris@1"], "reject")

    def test_policy_strings_parse_build_and_refuse_like_the_vectors(self) -> None:
        for name, entry in POLICY_STRING_VECTORS["valid"].items():
            with self.subTest(name=name):
                with tp.Policy.parse(entry["string"]) as policy:
                    self.assertEqual(policy.policy_string, entry["string"])
                    limits = {
                        unit: {key: bound for key, bound in bounds.items() if bound is not None}
                        for unit, bounds in entry["limits"].items()
                    }
                    self.assertEqual(
                        policy.settings,
                        {key: entry[key] for key in ("edition", "repertoire", "bom")}
                        | {"actions": entry["rules"], "limits": limits},
                    )
                    with tp.Policy.build(**policy.settings) as again:
                        self.assertEqual(again, policy)
                with tp.Policy.build(
                    edition=entry["edition"],
                    repertoire=entry["repertoire"],
                    actions=entry["rules"],
                    limits=entry["limits"],
                    bom=entry["bom"],
                ) as policy:
                    self.assertEqual(policy.policy_string, entry["string"])
                # Defaults spelled out describe the same policy: Vectors in policy-string-1.
                spelled = {"emoji@1": "permit"} if "emoji@1" not in entry["rules"] else {}
                unbounded = {} if "utf16" in entry["limits"] else {"utf16": {"min": None, "max": None}}
                with tp.Policy.build(
                    edition=entry["edition"],
                    repertoire=entry["repertoire"],
                    actions={**entry["rules"], **spelled},
                    limits={**entry["limits"], **unbounded},
                    bom=entry["bom"],
                ) as policy:
                    self.assertEqual(policy.policy_string, entry["string"])

        # Each refused string gives the kind the vector names and the bytes its message ends with.
        for name, entry in POLICY_STRING_VECTORS["invalid"].items():
            with self.subTest(name=name), self.assertRaises(tp.TextPolicyError) as ctx:
                tp.Policy.parse(entry["string"])
            error = ctx.exception
            self.assertEqual(error.status, tp.STATUS_POLICY_ERROR)
            self.assertEqual(error.kind, tp.PolicyErrorKind[re.sub(r"(?<!^)(?=[A-Z])", "_", entry["error"]).upper()])
            self.assertTrue(str(error).endswith(f"(bytes {error.span[0]}..{error.span[1]})"), str(error))
            unavailable = entry["error"] in ("UnsupportedVersion", "UnsupportedEdition", "UnknownId", "FeatureDisabled")
            self.assertEqual(error.is_unavailable(), unavailable)
            # From the reader's edition step on, the error names the pin's edition.
            if entry["error"] in ("InvalidSyntax", "UnsupportedVersion", "ChecksumMismatch"):
                self.assertEqual((error.requested_edition, error.installed_editions), (None, None))
            else:
                self.assertEqual(error.requested_edition, entry["string"].split(":")[1])
                self.assertEqual(error.installed_editions, [EDITION_ID])

        # The strict reader refuses every short form, even one that expands to a valid policy.
        for name, entry in POLICY_STRING_VECTORS["short"].items():
            with self.subTest(name=name):
                with self.assertRaises(tp.TextPolicyError) as ctx:
                    tp.Policy.parse(entry["short"])
                self.assertEqual(ctx.exception.status, tp.STATUS_POLICY_ERROR)
                self.assertIsInstance(ctx.exception.kind, tp.PolicyErrorKind)
                self.assertIn("(bytes ", str(ctx.exception))
                # Only Rust has Policy::parse_or_expand; Python is told its own route.
                self.assertNotIn("parse_or_expand", str(ctx.exception))
                with tp.Policy.parse(entry["pinned"]) as policy:
                    self.assertEqual(policy.policy_string, entry["pinned"])

        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse("prose:any")
        self.assertIn("pin it with Policy.build", str(ctx.exception))

        prose = POLICY_STRING_VECTORS["valid"]["prose-any"]["string"]
        changed = prose[:-1] + ("0" if prose[-1] != "0" else "1")
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse(changed)
        start = len(prose) - 16
        self.assertEqual(str(ctx.exception), f"checksum does not match the policy (bytes {start}..{start + 16})")
        self.assertEqual(
            (ctx.exception.kind, ctx.exception.span), (tp.PolicyErrorKind.CHECKSUM_MISMATCH, (start, start + 16))
        )

    def test_parse_reads_the_bytes_of_a_policy_file_utf8_or_not(self) -> None:
        prose = POLICY_STRING_VECTORS["valid"]["prose-any"]["string"]
        for data in (prose.encode("ascii"), bytearray(prose.encode("ascii")), memoryview(prose.encode("ascii"))):
            with self.subTest(type=type(data).__name__), tp.Policy.parse(data) as policy:
                self.assertEqual(policy.policy_string, prose)
        # The grammar is bytes: a byte that is not UTF-8 is refused there, as the specification says.
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse(b"tp1:\xff" + prose[4:].encode("ascii"))
        self.assertEqual(
            (ctx.exception.status, ctx.exception.kind, ctx.exception.span),
            (tp.STATUS_POLICY_ERROR, tp.PolicyErrorKind.INVALID_SYNTAX, (4, 5)),
        )
        with self.assertRaises(TypeError):
            tp.Policy.parse(4)  # type: ignore[arg-type]

    def test_options_and_mappings_refuse_what_they_do_not_take(self) -> None:
        def raises(error: type[Exception], call: Callable[[], object], message: str) -> None:
            with self.subTest(message), self.assertRaises(error) as ctx:
                call()
            self.assertEqual(str(ctx.exception), message)
            if error is tp.TextPolicyError:
                self.assertEqual(ctx.exception.status, tp.STATUS_INVALID_ARGUMENT)  # type: ignore[attr-defined]

        # A wrong type or keyword is TypeError, a missing attribute AttributeError, and a value of
        # the right type that the library does not take TextPolicyError, as the README says.
        attributes = "its attributes are input_bytes, output_bytes, storage_bytes"
        options = tp.Options.for_max_input(64)
        self.assertEqual(repr(options), f"Options(input_bytes=64, output_bytes=256, storage_bytes={72 * 64 + 65_536})")
        raises(AttributeError, lambda: setattr(options, "outputBytes", 1), f"Options has no attribute 'outputBytes'; {attributes}")
        # Python words these itself, differently in each version.
        with self.assertRaises(TypeError):
            tp.Options(inputBytes=64)  # type: ignore[call-arg]
        with self.assertRaises(TypeError):
            tp.Options(64)  # type: ignore[misc]
        raises(tp.TextPolicyError, lambda: setattr(options, "storage_bytes", -1), "storage_bytes out of u64 range")
        raises(tp.TextPolicyError, lambda: setattr(options, "storage_bytes", 1 << 64), "storage_bytes out of u64 range")
        raises(TypeError, lambda: setattr(options, "storage_bytes", True), "storage_bytes must be an int, got bool")
        raises(tp.TextPolicyError, lambda: tp.Options(input_bytes=-1), "input_bytes out of u64 range")
        raises(TypeError, lambda: tp.Options.for_max_input("1"), "max_input_bytes must be an int, got str")  # type: ignore[arg-type]
        raises(
            TypeError,
            lambda: tp.inspect(EDITION_ID, "a", options, characters=1.5),  # type: ignore[arg-type]
            "characters must be an int, got float",
        )
        self.assertEqual((options.output_bytes, options.storage_bytes), (256, 72 * 64 + 65_536))
        with tp.Policy.build(**LABEL_ANY) as policy:
            raises(
                TypeError,
                lambda: policy.admit("a", 4096),  # type: ignore[arg-type]
                "options must be an Options, such as Options.for_max_input(max_input_bytes), got int",
            )
            raises(TypeError, lambda: policy.admit(123, options), "input_data must be str, bytes, bytearray, or memoryview, got int")  # type: ignore[arg-type]
            raises(TypeError, lambda: policy.admit(b"a", options, encoding=1.5), "encoding must be str, int or None, got float")  # type: ignore[arg-type]
            raises(
                tp.TextPolicyError,
                lambda: policy.admit(b"a", options, encoding="utf-16-le"),
                "encoding must be one of 'utf-8', 'utf-16le', 'utf-16be', 'utf-16' or an ENCODING_ constant, got 'utf-16-le'",
            )
            raises(TypeError, lambda: tp.Policy.build(**LABEL_ANY, actions={"cr": 3}), "action must be str, got int")

        commonmark = {"edition": EDITION_ID, "preset": "prose@1", "repertoire": "any"}
        # A keyword the signature does not have is Python's TypeError, as for any function.
        with self.assertRaises(TypeError):
            tp.Policy.build(**commonmark, rules={"line-end-whitespace@1": "permit"})  # type: ignore[call-arg]
        with tp.Policy.build(**commonmark, actions={"line-end-whitespace@1": "permit"}) as policy:
            self.assertTrue(policy.policy_string.endswith(":00b1b4ff875f315f"))
        for kwargs in (
            {"actions": [("line-end-whitespace", "permit")]},
            {"limits": [("graphemes", {"max": 80})]},
            {"limits": {"graphemes": 80}},
        ):
            with self.subTest(kwargs=kwargs), self.assertRaises(TypeError):
                tp.Policy.build(**commonmark, **kwargs)  # type: ignore[arg-type]

    def test_label_unrestricted_multilingual_and_prose(self) -> None:
        options = tp.Options.for_max_input(4096)

        def first_rule(result: tp.Accepted | tp.Refused) -> str:
            self.assertIsInstance(result, tp.Refused)
            return result.violations.items[0]["reason"]["rule"]

        with tp.Policy.build(**LABEL_ANY) as label_policy:
            for sample in ("\U00020bb7\u7530", "\u0645\u062d\u0645\u062f", "Kal\u0101\u02bbau", "\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35\u200b\u0e04\u0e23\u0e31\u0e1a"):
                result = label_policy.admit(sample, options)
                self.assertIsInstance(result, tp.Accepted)
                self.assertEqual(result.text, sample)

            trimmed = label_policy.admit("  Caf\u00e9 de Paris  ", options)
            self.assertEqual((trimmed.outcome, trimmed.text), (tp.OUTCOME_PASS, "Caf\u00e9 de Paris"))
            self.assertEqual([r["rule"] for r in trimmed.repairs], ["outer-whitespace@1", "outer-whitespace@1"])

            collapsed = label_policy.admit("Caf\u00e9   de Paris", options)
            self.assertEqual(collapsed.text, "Caf\u00e9 de Paris")
            self.assertEqual([r["rule"] for r in collapsed.repairs], ["repeated-spaces@1"])
            crlf = label_policy.admit("a\r\nb", options)
            self.assertEqual(first_rule(crlf), "line-breaks@1")
            self.assertEqual(crlf.violations.items[0]["reason"]["match"]["kind"], "hard_break")

        with tp.Policy.build(**PROSE_STRIP) as prose_policy:
            result = prose_policy.admit("Hyv\u00e4\u00e4 p\u00e4iv\u00e4\u00e4!\r\nKuinka voit?", options)
            self.assertEqual(result.text, "Hyv\u00e4\u00e4 p\u00e4iv\u00e4\u00e4!\nKuinka voit?")
            self.assertEqual(result.repairs[0]["rule"], "cr@1")
            self.assertEqual(first_rule(prose_policy.admit("a \u0301 \n", options)), "detached-marks@1")

    def test_a_str_is_located_in_the_code_points_that_slice_it(self) -> None:
        options = tp.Options.for_max_input(1024)
        # Two supplementary code points: two code points, four UTF-16 units, eight UTF-8 bytes.
        astral = "\U0001d400\U0001f600"
        actions = {"space-variants@1": "reject", "direction-overrides@1": "reject"}
        with tp.Policy.build(**NO_RULES, actions=actions) as policy:
            text = astral + "a\u00a0b" + astral + "\u202e"
            refused = policy.admit(text, options)
            spans = [item["location"]["span"] for item in refused.violations.items]
            self.assertEqual(spans, [[3, 4], [7, 8]])
            self.assertEqual([text[start:end] for start, end in spans], ["\u00a0", "\u202e"])
            from_bytes = policy.admit(text.encode("utf-8"), options)
            self.assertEqual([item["location"]["span"] for item in from_bytes.violations.items], [[9, 11], [20, 23]])
            # utf16_range gives the UTF-16 units a browser selects, which a UTF-16 admission reports.
            from_units = policy.admit(text.encode("utf-16-le"), options, encoding="utf-16le")
            self.assertEqual(
                [tp.utf16_range(text, start, end) for start, end in spans],
                [(start // 2, end // 2) for start, end in (item["location"]["span"] for item in from_units.violations)],
            )
        self.assertEqual(tp.utf16_range("e\u0301\U0001f600x\u200b!", 4, 5), (5, 6))
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.utf16_range("ab", 1, 3)
        self.assertEqual(ctx.exception.status, tp.STATUS_INVALID_ARGUMENT)
        with self.assertRaises(TypeError):
            tp.utf16_range(b"ab", 0, 1)  # type: ignore[arg-type]

        with tp.Policy.build(**NO_RULES, actions={"space-variants@1": "repair"}) as policy:
            text = astral + "a\u00a0b"
            repaired = policy.admit(text, options)
            self.assertEqual(
                repaired.repairs,
                [
                    {
                        "before": [9, 11],
                        "replacement": " ",
                        "rule": "space-variants@1",
                        "source": {"kind": "exact", "span": [3, 4]},
                        "surviving": [3, 4],
                    }
                ],
            )
            self.assertEqual((text[3:4], repaired.text[3:4]), ("\u00a0", " "))
            self.assertEqual(repaired.ingress["offset_unit"], "code_points")
            # From bytes, the source counts bytes and `surviving` still the accepted str's code
            # points; `before` counts UTF-8 bytes of the pass input either way.
            from_bytes = policy.admit(text.encode("utf-8"), options).repairs[0]
            self.assertEqual(
                (from_bytes["before"], from_bytes["source"]["span"], from_bytes["surviving"]), ([9, 11], [9, 11], [3, 4])
            )

        # Several repairs, in pass order, each surviving where it says in the accepted text.
        with tp.Policy.build(**LABEL_ANY) as policy:
            text = "  \U00020bb7\U00020bb7\u00e9e\u0301 x  "
            accepted = policy.admit(text, options)
            self.assertIsInstance(accepted, tp.Accepted)
            for repair in accepted.repairs:
                if repair["surviving"] is not None:
                    start, end = repair["surviving"]
                    self.assertEqual(accepted.text[start:end], repair["replacement"], repair)
            self.assertIn([3, 4], [repair["surviving"] for repair in accepted.repairs])

        # A repair conflict located in two disjoint spans.
        with tp.Policy.build(**NO_RULES, actions={"paste-debris@1": "repair"}) as policy:
            text = astral + "e\u200b\u0301"
            conflict = policy.admit(text, options)
            location = conflict.violations.items[0]["location"]
            self.assertEqual(location, {"kind": "disjoint", "spans": [[2, 3], [4, 5]]})
            self.assertEqual([text[start:end] for start, end in location["spans"]], ["e", "\u0301"])

        # A lone surrogate after supplementary code points.
        with tp.Policy.build(**PROSE_STRIP) as policy:
            text = "a" + astral + "\udc00"
            lone = policy.admit(text, options)
            self.assertEqual(lone.violations.items[0]["location"], {"kind": "exact", "span": [3, 4]})
            self.assertEqual(text[3:4], "\udc00")
            # A str has no encoded signature: a leading U+FEFF is text, here removed by a repair.
            leading = policy.admit("\ufeff" + astral, options)
            self.assertEqual((leading.ingress["consumed_signature"], leading.text), (None, astral))
            self.assertEqual(leading.repairs[0]["source"], {"kind": "exact", "span": [0, 1]})
        invalid = tp.inspect(EDITION_ID, astral + "\ud800a", options)
        self.assertEqual(invalid.location, {"kind": "exact", "span": [2, 3]})

        # No range from the library splits a code point; one that did would be refused.
        for record, text in (
            ({"location": {"kind": "exact", "span": [1, 2]}}, "\U0001f600"),
            ({"location": {"kind": "disjoint", "spans": [[0, 1], [2, 3]]}}, "a\U0001f600"),
        ):
            with self.subTest(record=record), self.assertRaises(tp.TextPolicyError) as split:
                tp._locate_input_in_code_points(record, text)
            self.assertEqual(split.exception.status, tp.STATUS_INTERNAL_ERROR)
        for surviving in ([1, 2], [0, 3]):
            with self.subTest(surviving=surviving), self.assertRaises(tp.TextPolicyError) as split:
                tp._locate_surviving_in_code_points([{"surviving": surviving}], "\u00e9\U0001f600")
            self.assertEqual(split.exception.status, tp.STATUS_INTERNAL_ERROR)

    def test_python_str_surrogates_are_refused_at_ingress(self) -> None:
        # Every surrogate code point in a str is unpaired, a high one followed by a low one
        # included: the first is refused, located in code points of the str.
        options = tp.Options.for_max_input(1024)
        with tp.Policy.build(**NO_RULES) as policy:
            for sample, expected_kind, expected_span in [
                ("\ud800", "unpaired_high_surrogate", [0, 1]),
                ("a\udc00b", "unpaired_low_surrogate", [1, 2]),
                ("a\ud83d\ude00", "unpaired_high_surrogate", [1, 2]),
                ("\udc00\ud800", "unpaired_low_surrogate", [0, 1]),
                ("\U0001f600\udc00b", "unpaired_low_surrogate", [1, 2]),
                ("\U0001f600\ud83d\ude00b", "unpaired_high_surrogate", [1, 2]),
            ]:
                with self.subTest(sample=ascii(sample)):
                    result = policy.admit(sample, options)
                    self.assertIsInstance(result, tp.Refused)
                    self.assertEqual(result.at, {"stage": "ingress"})
                    self.assertEqual(result.counts, [{"count": 1, "subject": {"kind": "encoding"}}])
                    self.assertEqual(
                        result.violations.items,
                        [
                            {
                                "at": {"stage": "ingress"},
                                "location": {"kind": "exact", "span": expected_span},
                                "reason": {"error": expected_kind, "kind": "invalid_encoding"},
                            }
                        ],
                    )
                    inspected = tp.inspect(EDITION_ID, sample, options)
                    self.assertIsInstance(inspected, tp.InvalidEncoding)
                    self.assertEqual(
                        (inspected.error, inspected.ingress, inspected.location),
                        (expected_kind, result.ingress, {"kind": "exact", "span": expected_span}),
                    )

    def test_embedded_nul_bytes_and_buffer_independence(self) -> None:
        options = tp.Options.for_max_input(1024)
        with tp.Policy.build(**NO_RULES) as allow_nul:
            mutable = bytearray(b"a\x00b")
            result = allow_nul.admit(mutable, options, encoding="utf-8")
            mutable[:] = b"XXX"
        self.assertEqual(result.text, "a\x00b")

        with tp.Policy.build(**PROSE_STRIP) as prose:
            refused = prose.admit(b"a\x00b", options, encoding="utf-8")
        self.assertEqual(
            refused.violations.items[0],
            rule_violation("controls-except-tab-lf@1", [1, 2], 0, "NULL", ["Cc"]),
        )

    def test_a_preset_sets_its_byte_order_mark_handling(self) -> None:
        # source checks files, so it reads a file's signature as its encoding unless told not
        # to, as its short form and text-inspect do; the other presets keep U+FEFF as text.
        with tp.Policy.build(edition=EDITION_ID, preset="source@1") as source:
            self.assertEqual(source.settings["bom"], "strip")
            self.assertIsInstance(source.admit(b"\xef\xbb\xbfa = 1\n", source.options_for_input(64)), tp.Accepted)
        with tp.Policy.build(edition=EDITION_ID, preset="source@1", bom="text") as literal:
            self.assertEqual(literal.settings["bom"], "text")
            self.assertIsInstance(literal.admit(b"\xef\xbb\xbfa = 1\n", literal.options_for_input(64)), tp.Refused)
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as prose:
            self.assertEqual(prose.settings["bom"], "text")

    def test_encodings_bom_and_nfc(self) -> None:
        options = tp.Options.for_max_input(1024)
        decomposed = "e\u0301 @name"
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for data, encoding, signature in [
                (b"\xef\xbb\xbf" + decomposed.encode("utf-8"), "utf-8", [0, 3]),
                (b"\xff\xfe" + decomposed.encode("utf-16le"), "utf-16le", [0, 2]),
                (b"\xfe\xff" + decomposed.encode("utf-16be"), "utf-16be", [0, 2]),
            ]:
                with self.subTest(encoding=encoding):
                    result = policy.admit(data, options, encoding=encoding)
                    self.assertEqual(result.text, "\u00e9 @name")
                    self.assertEqual(result.ingress["consumed_signature"], signature)
                    self.assertEqual([r["rule"] for r in result.repairs], ["non-nfc@1"])

    def test_semantic_core_1_vector_parity(self) -> None:
        doc = json.loads(VECTORS_PATH.read_text(encoding="utf-8"))
        self.assertEqual((doc["schema"], doc["semantics"]), (2, "core@1"))
        self.assertGreaterEqual(len(doc["vectors"]), 44)
        options = tp.Options.for_max_input(65_536)

        def admit(policy: tp.Policy, inp: dict[str, object]) -> tp.Accepted | tp.Refused:
            kind = inp["kind"]
            if kind == "str":
                data, encoding = inp["text"].encode("utf-8", "surrogatepass"), "utf-8"
            elif kind == "utf16_units":
                data, encoding = native_units(inp["units"]), "utf-16"
            else:
                data = bytes(inp["bytes"])
                encoding = {"utf8_bytes": "utf-8", "utf16le_bytes": "utf-16le", "utf16be_bytes": "utf-16be"}[kind]
            return policy.admit(data, options, encoding=encoding, diagnostic=True)

        def verify(result: tp.Accepted | tp.Refused, exp: dict[str, object], ctx: str) -> None:
            if exp["outcome"] == "pass":
                self.assertIsInstance(result, tp.Accepted, ctx)
                self.assertEqual(result.text, exp["output"], ctx)
                # Locations count the input's bytes or units, and `surviving` the code points of
                # the accepted str.
                want = relocated(exp["accepted"], same, code_points_of_bytes(exp["output"]).__getitem__)
                self.assertEqual(accepted_record(result), want, ctx)
            else:
                self.assertIsInstance(result, tp.Refused, ctx)
                self.assertEqual(refusal_record(result), exp["refusal"], ctx)

        for vec in doc["vectors"]:
            vid, inp, exp = vec["id"], vec["input"], vec["expected"]
            with self.subTest(vector=vid), tp.Policy.parse(vec["policy"]) as policy:
                verify(admit(policy, inp), exp, vid)
                if inp["kind"] != "str":
                    continue
                # A Python str passes as UTF-16 and is located in code points: the same record,
                # with each UTF-8 location moved to the code point it starts or ends.
                native = policy.admit(inp["text"], options, diagnostic=True)
                index = code_points_of_bytes(inp["text"]).__getitem__
                if exp["outcome"] == "pass":
                    self.assertIsInstance(native, tp.Accepted, vid)
                    self.assertEqual(native.text, exp["output"], vid)
                    want = relocated(exp["accepted"], index, code_points_of_bytes(exp["output"]).__getitem__)
                    want["ingress"].update(encoding="utf-16", offset_unit="code_points")
                    self.assertEqual(accepted_record(native), want, vid)
                else:
                    self.assertIsInstance(native, tp.Refused, vid)
                    want = relocated(exp["refusal"], index)
                    want["ingress"].update(encoding="utf-16", offset_unit="code_points")
                    self.assertEqual(refusal_record(native), want, vid)

        for pair in doc["equivalence_pairs"]:
            with self.subTest(pair=pair["id"]), tp.Policy.parse(pair["policy"]) as policy:
                first, second = admit(policy, pair["first"]), admit(policy, pair["second"])
                self.assertEqual(first.text == second.text, pair["relation"] == "same")

        for case in doc["reentry_cases"]:
            with self.subTest(reentry=case["id"]), tp.Policy.parse(case["policy"]) as policy:
                first = admit(policy, case["input"])
                verify(first, case["first_pass"], f"{case['id']}.first_pass")
                verify(admit(policy, {"kind": "str", "text": first.text}), case["reentry"], f"{case['id']}.reentry")


README = REPO_ROOT / "text-policy-ffi/README.md"


def reference_tables(heading: str) -> list[list[list[str]]]:
    """The entry lists of the README section under `heading`: each a list of entries, each entry
    a one-item list holding its bold key (call or parameter names), nested bullets left out. A
    paragraph ends a list."""
    text = README.read_text(encoding="utf-8")
    start = text.index(f"\n{heading}\n")
    end = text.find("\n## ", start + 1)
    tables: list[list[list[str]]] = []
    current: list[list[str]] | None = None
    for line in text[start:end].splitlines():
        if line.startswith("- **"):
            if current is None:
                current = []
                tables.append(current)
            key = re.match(r"- \*\*(.*?)\*\*(?: |$)", line)
            assert key, line
            current.append([key[1]])
        elif line and not line.startswith("  "):
            current = None
    return tables


def code_spans(cell: str) -> list[str]:
    return re.findall(r"`([^`]+)`", cell)


def python_signature(shown: str) -> tuple[str, list[tuple[str, str, object]] | None]:
    """`tp.Policy.build(*, edition, bom="text")` as its path and its parameters, each (name, kind,
    default), with the default `inspect.Parameter.empty` when it has none; no parameters for a
    property."""
    match = re.fullmatch(r"([\w.]+)(?:\((.*)\))?", shown)
    assert match, shown
    path, params = match.groups()
    if params is None:
        return path, None
    found: list[tuple[str, str, object]] = []
    kind = "positional"
    for param in filter(None, (part.strip() for part in params.split(","))):
        if param == "*":
            kind = "keyword"
            continue
        name, _, default = param.partition("=")
        found.append((name, kind, ast.literal_eval(default) if default else inspect.Parameter.empty))
    return path, found


class TestReference(unittest.TestCase):
    """The README's Python reference names every public call with its real parameters."""

    def test_every_stated_abi_version_is_the_headers(self) -> None:
        # A caller comparing against a stale number silently loses findings, so each place that
        # states the current ABI or experimental version must give the header's.
        header = (REPO_ROOT / "text-policy-ffi/include/text_policy.h").read_text(encoding="utf-8")

        def define(name: str) -> int:
            (value,) = re.findall(rf"^#define {name} UINT32_C\((\d+)\)$", header, re.M)
            return int(value)

        abi = f"{define('TP_ABI_VERSION_MAJOR')}.{define('TP_ABI_VERSION_MINOR')}"
        # The tier is the one the header's typed helper asks `tp_experimental_api` for.
        (experimental,) = re.findall(r"tp_experimental_api\(UINT32_C\((\d+)\)\)", header)
        readme = README.read_text(encoding="utf-8")
        mjs = (BINDINGS_DIR.parent / "js/text-policy.mjs").read_text(encoding="utf-8")
        dts = (BINDINGS_DIR.parent / "js/text-policy.d.ts").read_text(encoding="utf-8")
        stated = {
            "README, opening": (readme, r"the stable interface, ABI (\d+\.\d+)", abi),
            "README, What stays fixed": (readme, r"a major and a minor version, now (\d+\.\d+)", abi),
            "header comment, admission": (header, r"`TP_ABI_VERSION_MINOR`\n \*   \((\d+\.\d+)\)", abi),
            "text-policy.mjs": (mjs, r"export const EXPERIMENTAL_ABI_VERSION = (\d+);", experimental),
            "text-policy.d.ts": (dts, r"export declare const EXPERIMENTAL_ABI_VERSION: (\d+);", experimental),
        }
        for place, (text, pattern, want) in stated.items():
            with self.subTest(place):
                self.assertEqual(re.findall(pattern, text), [want])
        # The header names the current tier and the README no other, and neither names the
        # version call and constant the table replaced.
        self.assertEqual(set(re.findall(r"[Ee]xperimental tier (\d+)", header)), {experimental})
        for place, text in (("header", header), ("README", readme)):
            with self.subTest(place):
                self.assertLessEqual(set(re.findall(r"[Ee]xperimental tier (\d+)", text)), {experimental})
                self.assertEqual(re.findall(r"tp_experimental_abi_version|TP_EXPERIMENTAL_ABI_VERSION", text), [])
        self.assertEqual((f"{tp.ABI_VERSION_MAJOR}.{tp.ABI_VERSION_MINOR}", str(tp.EXPERIMENTAL_ABI_VERSION)), (abi, experimental))
        for text, kind in ((mjs, "export const"), (dts, "export declare const")):
            major = re.findall(rf"{kind} ABI_VERSION_MAJOR(?:: | = )(\d+);", text)
            minor = re.findall(rf"{kind} ABI_VERSION_MINOR(?:: | = )(\d+);", text)
            self.assertEqual(f"{major[0]}.{minor[0]}", abi, kind)

    def test_the_reference_lists_every_call_and_parameter(self) -> None:
        calls, parameters = reference_tables("## Python reference")
        shown = [python_signature(span) for row in calls for span in code_spans(row[0])]
        documented = dict(shown)
        self.assertEqual(len(documented), len(shown), "a call is listed twice")

        public: set[str] = {f"tp.{name}" for name in tp.__all__ if inspect.isfunction(getattr(tp, name))}
        public.update({"tp.Options", "tp.TextPolicy"})
        for cls, instance in ((tp.Policy, "policy"), (tp.Options, None)):
            prefix = "tp.Policy" if cls is tp.Policy else "tp.Options"
            for name, member in vars(cls).items():
                if name.startswith("_"):
                    continue
                if isinstance(member, classmethod):
                    public.add(f"{prefix}.{name}")
                elif instance and (inspect.isfunction(member) or isinstance(member, property)):
                    public.add(f"{instance}.{name}")
        self.assertEqual(set(documented), public)

        for path, params in documented.items():
            with self.subTest(path):
                head, *rest = path.split(".")
                target: object = tp if head == "tp" else tp.Policy
                for part in rest:
                    target = vars(target)[part] if isinstance(target, type) and part in vars(target) else getattr(target, part)
                if isinstance(target, property):
                    self.assertIsNone(params)
                    continue
                if target in (tp.Options, tp.TextPolicy):
                    function = target.__init__  # type: ignore[misc]
                else:
                    function = target.__func__ if isinstance(target, classmethod) else target
                signature = list(inspect.signature(function).parameters.values())
                if signature and signature[0].name in ("self", "cls"):
                    signature = signature[1:]
                actual = [(p.name, "keyword" if p.kind is p.KEYWORD_ONLY else "positional", p.default) for p in signature]
                self.assertEqual(params, actual)

        named = {name for params in documented.values() for name, _, _ in params or ()}
        listed = [name.strip() for row in parameters for span in code_spans(row[0]) for name in span.split(",")]
        self.assertEqual(len(set(listed)), len(listed), "a parameter is listed twice")
        self.assertEqual(set(listed), named)

    def test_the_tell_the_user_recipe_refuses_hidden_deletions_and_keeps_substitutions(self) -> None:
        # Verify the README lists the exact hidden-deleting rules flipped to reject and the
        # substituting/trimming rules left repairing for label and prose.
        hidden_deleting = {"direction-marks@1", "paste-debris@1", "soft-hyphens@1", "word-joiners@1"}
        text = README.read_text(encoding="utf-8")
        start = text.index("\n### Tell the user instead of repairing\n")
        section = text[start : text.index("\n### ", start + 1)]
        repairing = {
            preset["id"]: {rule for rule, action in preset["rules"].items() if action == "repair"}
            for preset in tp.catalogue()["presets"]
        }
        def bare(rules: set[str]) -> set[str]:
            return {rule.split("@", 1)[0] for rule in rules}

        label_match = re.search(
            r"For `label` this turns (.*?) into `reject`, while leaving (.*?) repairing\.",
            section,
            re.S,
        )
        assert label_match, "the recipe no longer lists label's flipped and remaining rules"
        self.assertEqual(set(code_spans(label_match[1])), bare(repairing["label@1"] & hidden_deleting))
        self.assertEqual(set(code_spans(label_match[2])), bare(repairing["label@1"] - hidden_deleting))

        prose_match = re.search(
            r"For `prose` it turns (.*?) into `reject`, while leaving (.*?) repairing\.",
            section,
            re.S,
        )
        assert prose_match, "the recipe no longer lists prose's flipped and remaining rules"
        self.assertEqual(set(code_spans(prose_match[1])), bare(repairing["prose@1"] & hidden_deleting))
        self.assertEqual(set(code_spans(prose_match[2])), bare(repairing["prose@1"] - hidden_deleting))

        (snippet,) = re.findall(r"^```python\n(.*?)^```$", section, re.M | re.S)
        scope: dict[str, object] = {"tp": tp, "EDITION": EDITION_ID}
        exec(snippet, scope)
        with scope["policy"] as policy:  # type: ignore[attr-defined]
            for value, rule, span in (
                ("Jo\u200bhn", "paste-debris@1", [2, 3]),
                ("hand\u00adbook", "soft-hyphens@1", [4, 5]),
            ):
                with self.subTest(value=value):
                    refused = policy.admit(value, policy.options_for_text(40))
                    self.assertIsInstance(refused, tp.Refused)
                    self.assertIn(rule, {v["reason"].get("rule") for v in refused.violations})
                    self.assertIn(span, [v["location"].get("span") for v in refused.violations])
            for value, expected in (
                ("12\u2009b\u00a7", "12 b\u00a7"),
                ("a\u00a0b", "a b"),
            ):
                with self.subTest(value=value):
                    accepted = policy.admit(value, policy.options_for_text(40))
                    self.assertIsInstance(accepted, tp.Accepted)
                    self.assertEqual(accepted.text, expected)

    def test_the_match_members_follow_the_specification(self) -> None:
        # The README's copy of core-1.md's match kinds went stale once; hold its kinds, the kinds
        # that carry `scalar` and the order of `classes` to the specification.
        spec = (REPO_ROOT / "text-policy/spec/core-1.md").read_text(encoding="utf-8")
        table = spec[spec.index("\n### Match kinds\n") : spec.index("\n### Active matchers\n")]
        entries = re.findall(r"^- \*\*`(\w+)`\*\*\n  - \*\*Members besides `kind` and `name`\.\*\* (.*)$", table, re.M)
        kinds = [kind for kind, _ in entries]
        with_scalar = {kind for kind, members in entries if "scalar" in code_spans(members)}
        (spec_order,) = re.findall(r"It lists the scalar's classes in this order: (.*?)\.", table)

        text = README.read_text(encoding="utf-8")
        members = text[text.index("A match `M` is") : text.index("[Refusals](")]
        (readme_kinds,) = re.findall(r"- `K` is one of (.*?)\.\n", members)
        (readme_scalar,) = re.findall(r"- `scalar`, the code point, comes with kinds (.*?)\.", members)
        (readme_order,) = re.findall(r"It lists them in this order: (.*?)\.\n", members)
        self.assertEqual(code_spans(readme_kinds), kinds)
        self.assertEqual(set(code_spans(readme_scalar)), with_scalar)
        self.assertEqual(code_spans(readme_order), code_spans(spec_order))


def c_record(policy: tp.Policy, data: bytes, encoding: int, options: tp.Options) -> dict[str, object]:
    """The record C gets for `data`: the library's own JSON, read through ctypes."""
    lib, out = policy._lib, tp._TpAdmissionPtr()
    buf, length = tp._bytes_arg(data)
    status = lib.tp_admit_bytes(policy._require_ptr(), encoding, buf, length, ctypes.byref(options), 1, ctypes.byref(out))
    assert status == tp.STATUS_OK, status
    try:
        return tp._read_json(lambda b, c, n: lib.tp_admission_json(out, b, c, n), "tp_admission_json")
    finally:
        lib.tp_admission_free(out)


def python_record(result: object) -> tuple[str, dict[str, object]]:
    """A Python result's shape and its record in JSON form, as record_types.py checks it."""
    record = {field.name: getattr(result, field.name) for field in dataclasses.fields(result)}  # type: ignore[arg-type]
    record = json.loads(json.dumps(record, default=dataclasses.asdict))
    for name in ("text", "proposed", "admission"):
        record.pop(name, None)
    shape = {
        tp.Accepted: "pass",
        tp.Refused: "refusal",
        tp.Inspection: "inspection",
        tp.InvalidEncoding: "invalid_encoding",
        tp.Transformed: "cleaning",
        tp.Cleaned: "cleaning",
        tp.MalformedInput: "malformed_input",
    }
    return shape[type(result)], record


class TestRecordTypes(unittest.TestCase):
    """The record types have one source, text_policy.py's TypedDicts: record_types.py writes the
    JavaScript declarations from them and checks real records against them. test.mjs sends the
    JavaScript records through the same check."""

    def test_the_javascript_declarations_are_written_from_the_typed_dicts(self) -> None:
        self.assertEqual(record_types.names_cover_the_binding(), [])
        text = record_types.DTS.read_text(encoding="utf-8")
        self.assertEqual(text, record_types.updated(text), "run text-policy-ffi/bindings/record_types.py write")

    def test_records_from_c_python_and_the_vectors_have_their_types(self) -> None:
        doc = json.loads(VECTORS_PATH.read_text(encoding="utf-8"))
        options = tp.Options.for_max_input(65_536)
        encodings = {"utf8_bytes": tp.ENCODING_UTF8, "utf16le_bytes": tp.ENCODING_UTF16_LE, "utf16be_bytes": tp.ENCODING_UTF16_BE}
        entries: list[dict[str, object]] = []

        def add(shape: str, record: object) -> None:
            entries.append({"shape": shape, "record": record})

        for vec in doc["vectors"]:
            inp, exp = vec["input"], vec["expected"]
            add(exp["outcome"] if exp["outcome"] == "pass" else "refusal", exp.get("accepted") or exp.get("refusal"))
            with tp.Policy.parse(vec["policy"]) as policy:
                add("settings", policy.settings)
                if inp["kind"] == "str":
                    add(*python_record(policy.admit(inp["text"], options, diagnostic=True)))
                    data, encoding = inp["text"].encode("utf-8", "surrogatepass"), tp.ENCODING_UTF8
                elif inp["kind"] == "utf16_units":
                    add(*python_record(policy.admit(native_units(inp["units"]), options, encoding="utf-16")))
                    continue
                else:
                    data, encoding = bytes(inp["bytes"]), encodings[inp["kind"]]
                add(*python_record(policy.admit(data, options, encoding=encoding)))
                c = c_record(policy, data, encoding, options)
                add("pass" if "repairs" in c else "refusal", c)
        for data in ("Caf\u00e9 \u0430\u200b\U0001F600", b"a\xff"):
            add(*python_record(tp.inspect(EDITION_ID, data, options, occurrences=8, characters=8, scalars=8)))
        # Findings from a refusal at each stage, the edited character of a grapheme conflict
        # included, and the catalogue.
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1", limits={"bytes": {"max": 4}}) as policy:
            for data in ("e\u200b\u0301", "a\u202eb", "plain text", "a\ud800"):
                refused = policy.admit(data, options)
                assert isinstance(refused, tp.Refused) and refused.findings is not None
                add("findings", refused.findings)
        add("catalogue", tp.catalogue())
        # Cleanings, accepted and refused, a transform, and malformed input, with C's records.
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as policy:
            for data in ("a\u0003b", "a\u0003\u0007"):
                cleaned = policy.clean(REMOVE_ETX, data, options)
                assert isinstance(cleaned, tp.Cleaned)
                add(*python_record(cleaned))
                add(*python_record(cleaned.admission))
        add(*python_record(tp.transform(REMOVE_ETX, "\U0001F600\u0003", options)))
        add(*python_record(tp.transform(REMOVE_ETX, b"a\xff", options)))
        x, out = tp._get_library().experimental, tp._TpCleaningPtr()
        for data in (b"a\x03", b"a\xff"):
            buf, length = tp._bytes_arg(data)
            recipe, recipe_len = tp._bytes_arg(REMOVE_ETX.encode())
            status = x.transform_bytes(
                recipe, recipe_len, tp.ENCODING_UTF8, buf, length, ctypes.byref(options), ctypes.byref(out), None
            )
            self.assertEqual(status, tp.STATUS_OK)
            try:
                c = tp._read_json(lambda b, cap, n: x.cleaning_json(out, b, cap, n), "tp_cleaning_json")
            finally:
                x.cleaning_free(out)
            add("cleaning" if "history" in c else "malformed_input", c)
        self.assertEqual({entry["shape"] for entry in entries}, set(record_types.SHAPES))
        self.assertEqual(record_types.check_records(entries), [])

        # The check holds: a type slip, a member too many and a member too few are each found.
        refusal = next(entry["record"] for entry in entries if entry["shape"] == "refusal")
        for slip in (
            {**refusal, "violations": {**refusal["violations"], "total": True}},  # type: ignore[dict-item]
            {**refusal, "extra": 1},
            {key: value for key, value in refusal.items() if key != "at"},  # type: ignore[union-attr]
        ):
            with self.subTest(slip=slip.keys()):
                self.assertNotEqual(record_types.check_records([{"shape": "refusal", "record": slip}]), [])


REMOVE_ETX = f"tx-experimental-1:{EDITION_ID}:remove=U+0003"


class TestCleaning(unittest.TestCase):
    """Cleaning: a recipe's proposed text, its admission, its changes and history, with ranges in
    the caller's units."""

    def test_the_field_case_is_accepted_without_its_end_of_text(self) -> None:
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as policy:
            cleaned = policy.clean(REMOVE_ETX, "echo hi\u0003 && rm -rf foo\n", policy.options_for_text(1000))
        assert isinstance(cleaned, tp.Cleaned) and isinstance(cleaned.admission, tp.Accepted)
        self.assertEqual(cleaned.outcome, tp.CleaningOutcome.COMPLETE)
        self.assertEqual((cleaned.proposed, cleaned.admission.text), ("echo hi && rm -rf foo\n",) * 2)
        self.assertEqual(
            cleaned.changes,
            [
                {
                    "may_stand_for_character": True,
                    "operations": [0],
                    "original": [7, 8],
                    "output": [7, 7],
                    "precision": "exact",
                    "removed": "\u0003",
                    "replacement": "",
                    "rules": [],
                }
            ],
        )
        self.assertEqual(
            cleaned.history,
            {
                "recipe": REMOVE_ETX,
                "steps": [
                    {"edits": [{"after": [7, 7], "before": [7, 8], "replacement": ""}], "index": 0, "operation": "remove=U+0003"}
                ],
            },
        )

    def test_change_ranges_count_the_input_as_passed_and_the_result_in_code_points(self) -> None:
        text = "\U0001F600a\u0003b"
        options = tp.Options.for_max_input(64)
        # Code points of a str, bytes of UTF-8 and UTF-16LE bytes, code units of "utf-16" bytes.
        for data, encoding, original in [
            (text, None, [2, 3]),
            (text.encode("utf-8"), None, [5, 6]),
            (text.encode("utf-16-le"), "utf-16le", [6, 8]),
            (text.encode("utf-16-le" if sys.byteorder == "little" else "utf-16-be"), "utf-16", [3, 4]),
        ]:
            with self.subTest(encoding=encoding, kind=type(data).__name__):
                result = tp.transform(REMOVE_ETX, data, options, encoding=encoding)
                assert isinstance(result, tp.Transformed)
                self.assertEqual(result.proposed, "\U0001F600ab")
                (change,) = result.changes
                self.assertEqual((change["original"], change["output"]), (original, [2, 2]))
                # The history counts UTF-8 bytes of the texts each operation read and wrote.
                self.assertEqual(result.history["steps"][0]["edits"][0]["before"], [5, 6])
        self.assertEqual(text[2:3], "\u0003")
        # A policy that strips a byte-order mark counts it in the input.
        with tp.Policy.build(**PROSE_STRIP) as policy:
            cleaned = policy.clean(REMOVE_ETX, b"\xef\xbb\xbfa\x03b", options)
        assert isinstance(cleaned, tp.Cleaned) and cleaned.changes is not None
        self.assertEqual([(c["original"], c["output"]) for c in cleaned.changes], [([4, 5], [1, 1])])

    def test_scalar_labels_tell_apart_a_change_whose_texts_look_alike(self) -> None:
        # The field application's normalization change showed removed 'e\u0301' and replacement
        # '\u00e9' as the same letter.
        with tp.Policy.build(**LABEL_ANY) as policy:
            cleaned = policy.clean(f"tx-experimental-1:{EDITION_ID}:", "Jose\u0301", policy.options_for_text(16))
        assert isinstance(cleaned, tp.Cleaned) and cleaned.changes is not None
        (change,) = cleaned.changes
        self.assertEqual(
            (tp.scalar_labels(EDITION_ID, change["removed"]), tp.scalar_labels(EDITION_ID, change["replacement"])),
            (["U+0065 LATIN SMALL LETTER E", "U+0301 COMBINING ACUTE ACCENT"], ["U+00E9 LATIN SMALL LETTER E WITH ACUTE"]),
        )
        self.assertEqual(
            tp.scalar_labels(EDITION_ID, "\x00\ue000\u0378\ud800\U0001F600"),
            ["U+0000 NULL", "U+E000 PRIVATE USE", "U+0378 UNASSIGNED", "U+D800", "U+1F600 GRINNING FACE"],
        )
        self.assertEqual(tp.scalar_labels(EDITION_ID, ""), [])
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.scalar_labels("u99", "a")
        self.assertEqual((ctx.exception.status, ctx.exception.requested_edition), (tp.STATUS_UNSUPPORTED, "u99"))
        for edition, text in ((EDITION_ID, b"a"), (None, "a")):
            with self.subTest(edition=edition, text=text), self.assertRaises(TypeError):
                tp.scalar_labels(edition, text)  # type: ignore[arg-type]

    def test_a_refused_cleaning_gives_the_proposed_text_and_the_refusal_in_it(self) -> None:
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as policy:
            cleaned = policy.clean(REMOVE_ETX, "\U0001F600\u0003b\u0007", tp.Options.for_max_input(64))
        assert isinstance(cleaned, tp.Cleaned)
        self.assertIsInstance(cleaned.admission, tp.Refused)
        self.assertFalse(hasattr(cleaned.admission, "text"))
        self.assertEqual(cleaned.proposed, "\U0001F600b\u0007")
        self.assertIsNone(cleaned.changes)
        # The refusal and its findings count code points of the proposed text.
        (violation,) = cleaned.admission.violations
        self.assertEqual(violation["location"], {"kind": "exact", "span": [2, 3]})
        assert cleaned.admission.findings is not None
        self.assertEqual(cleaned.admission.findings["items"][0]["location"]["span"], [2, 3])
        self.assertEqual(cleaned.proposed[2:3], "\u0007")
        # Its descriptions come from the refusal alone.
        self.assertEqual(cleaned.admission.descriptions, [f"{_found('controls-except-tab-lf@1')} (U+0007 BELL)"])
        # The changes count code points of the str passed, the admission code points of the
        # proposed text it read as UTF-8, and each ingress says so.
        self.assertEqual(cleaned.ingress, {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "code_points"})
        utf8_in_code_points = {"consumed_signature": None, "encoding": "utf-8", "offset_unit": "code_points"}
        self.assertEqual((cleaned.admission.ingress, cleaned.admission.findings["ingress"]), (utf8_in_code_points,) * 2)

    def test_recipe_errors_unavailable_editions_and_malformed_input_are_told_apart(self) -> None:
        options = tp.Options.for_max_input(64)
        for recipe, status, message in [
            (f"tx-experimental-1:{EDITION_ID}:remove=bogus", tp.STATUS_POLICY_ERROR, "not a recipe: recipe does not parse at byte 26"),
            ("", tp.STATUS_POLICY_ERROR, "not a recipe: recipe does not parse at byte 0"),
            (
                "tx-experimental-1:u99:nfkc",
                tp.STATUS_UNSUPPORTED,
                f"this library does not install edition 'u99'; it installs {EDITION_ID}",
            ),
        ]:
            with self.subTest(recipe=recipe), self.assertRaises(tp.TextPolicyError) as ctx:
                tp.transform(recipe, "a", options)
            self.assertEqual((ctx.exception.status, str(ctx.exception)), (status, message))
        self.assertEqual(ctx.exception.requested_edition, "u99")
        with self.assertRaises(TypeError):
            tp.transform(b"tx", "a", options)  # type: ignore[arg-type]
        # Malformed input runs no operation and replaces nothing. The record names the input's
        # form, as an admission's does.
        located = {"kind": "exact", "span": [1, 2]}
        in_code_points = {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "code_points"}
        in_bytes = {"consumed_signature": None, "encoding": "utf-8", "offset_unit": "bytes"}
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as policy:
            for data, error, ingress in [
                ("\U0001F600\ud800\u0003", "unpaired_high_surrogate", in_code_points),
                (b"a\xff\x03", "invalid_utf8", in_bytes),
            ]:
                for result in (tp.transform(REMOVE_ETX, data, options), policy.clean(REMOVE_ETX, data, options)):
                    with self.subTest(data=ascii(data)):
                        self.assertEqual(result, tp.MalformedInput(error=error, ingress=ingress, location=located))
                        self.assertEqual(result.outcome, tp.CleaningOutcome.INVALID_ENCODING)
                        self.assertEqual(result.ingress, policy.admit(data, options).ingress)
            # The input cap applies before the input is copied.
            with self.assertRaises(tp.TextPolicyError) as ctx:
                policy.clean(REMOVE_ETX, "abc", tp.Options.for_max_input(4))
            self.assertEqual(ctx.exception.status, tp.STATUS_INPUT_TOO_LARGE)
        # A cleaning consumes the byte-order mark its policy strips, as admission does; a
        # transform reads it as text. Directly before #!, it is never consumed.
        signed = b"\xef\xbb\xbfa\xff"
        signed_shebang = b"\xef\xbb\xbf#!/bin/sh\n\xff"
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1", bom="strip") as policy:
            cleaned = policy.clean(REMOVE_ETX, signed, options)
            self.assertEqual(cleaned.ingress, {**in_bytes, "consumed_signature": [0, 3]})
            self.assertEqual(cleaned.ingress, policy.admit(signed, options).ingress)
            cleaned_shebang = policy.clean(REMOVE_ETX, signed_shebang, options)
            self.assertEqual(cleaned_shebang.ingress, in_bytes)
            self.assertEqual(cleaned_shebang.ingress, policy.admit(signed_shebang, options).ingress)
        self.assertEqual(tp.transform(REMOVE_ETX, signed, options).ingress, in_bytes)
        self.assertEqual(tp.transform(REMOVE_ETX, signed_shebang, options).ingress, in_bytes)


class _OtherAbiLibrary:
    """A library whose `tp_abi_version` returns `version` and which fails on any other lookup."""

    def __init__(self, version: int) -> None:
        self.tp_abi_version = lambda: version

    def __getattr__(self, name: str) -> object:
        raise AssertionError(f"the binding looked up {name} in a library of another ABI")


def _lending(data: bytes) -> object:
    """A stand-in for `tp_inspection_format` that lends `data`."""
    buf = ctypes.create_string_buffer(data, len(data))

    def call(out_ptr: object, out_len: object) -> int:
        slot = ctypes.cast(ctypes.pointer(out_ptr._obj), ctypes.POINTER(ctypes.c_void_p))  # type: ignore[attr-defined]
        slot[0] = ctypes.addressof(buf)
        out_len._obj.value = len(data)  # type: ignore[attr-defined]
        return tp.STATUS_OK

    return call


class _WithoutExperimental:
    """The real library as a build without experimental tier 7 could ship it: `tp_experimental_api`
    gives no table."""

    def __init__(self, lib: ctypes.CDLL) -> None:
        self._lib = lib
        self.tp_experimental_api = lambda version: None

    def __getattr__(self, name: str) -> object:
        return getattr(self._lib, name)


class _Table:
    """The real experimental table with the given members replaced."""

    def __init__(self, table: object, **members: object) -> None:
        self._table = table
        vars(self).update(members)

    def __getattr__(self, name: str) -> object:
        return getattr(self._table, name)


# Field-trial texts: hidden characters, direction marks, decomposed accents, emoji, lookalikes,
# hidden tag text, lengths over and under a limit, and line breaks.
CHECK_TEXTS = [
    "Alice",
    "  Jo\u200bhn\u00a0Smith  ",
    "a\u200fb",
    "\u200ex",
    "Jose\u0301",
    "Ali\u202ece",
    "e\u200b\u0301",
    "",
    "   ",
    "a\r\nb",
    "line\u0003feed",
    "\U0001F469\u200d\U0001F52C and \U0001F1EB\U0001F1EE",
    "p\u0430ypal",
    "x\U000E0041\U000E0042y",
    "a very long name that is over the limit of twenty graphemes",
]


def check_policies() -> list[tp.Policy]:
    label = next(p["rules"] for p in tp.catalogue()["presets"] if p["id"] == "label@1")
    rejecting = {rule: "reject" for rule, action in label.items() if action == "repair"}
    return [
        tp.Policy.build(**LABEL_ANY, limits={"graphemes": {"min": 1, "max": 20}}),
        tp.Policy.build(edition=EDITION_ID, preset="prose@1"),
        tp.Policy.build(edition=EDITION_ID, preset="label@1", repertoire=["latin-text@1"]),
        tp.Policy.build(**LABEL_ANY, actions=rejecting),
    ]


class TestCheck(unittest.TestCase):
    """`Policy.check` gives what admit and an empty-recipe cleaning give, with each refusal
    description followed by the text before its finding."""

    def test_a_check_gives_what_the_three_steps_give(self) -> None:
        options = tp.Options.for_max_input(4096)
        for policy in check_policies():
            empty = f"tx-experimental-1:{EDITION_ID}:"
            with policy:
                for text in CHECK_TEXTS:
                    for data in (text, text.encode("utf-8"), b"a\xffb"):
                        with self.subTest(policy=policy.policy_string[-16:], data=data):
                            checked = policy.check(data, options)
                            admitted = policy.admit(data, options)
                            if isinstance(admitted, tp.Accepted):
                                cleaned = policy.clean(empty, data, options)
                                assert isinstance(cleaned, tp.Cleaned)
                                expected = tp.Checked(
                                    accepted=True, text=admitted.text, messages=[], checks_not_run=[],
                                    changes=cleaned.changes or [], ingress=admitted.ingress,
                                )
                            else:
                                assert admitted.findings is not None and admitted.descriptions is not None
                                messages: list[tp.CheckMessage] = []
                                contextual = [message["text"] for message in checked.messages]
                                for item, words, said in zip(
                                    admitted.findings["items"], admitted.descriptions, contextual, strict=True
                                ):
                                    # The context follows the context-free words, when there is any.
                                    self.assertTrue(said == words or said.startswith(f"{words} "), (said, words))
                                    reason_id = item["reasons"][0]["id"]
                                    explained = tp.explain(reason_id)
                                    assert explained is not None
                                    location = item["location"]
                                    span = (
                                        None if location["kind"] == "whole_field"
                                        else [location["spans"][0][0], location["spans"][-1][1]] if location["kind"] == "disjoint"
                                        else location["span"]
                                    )
                                    messages.append({"id": reason_id, "next_step": explained[1], "span": span, "text": said})
                                expected = tp.Checked(
                                    accepted=False, text=None, messages=messages,
                                    checks_not_run=admitted.findings["checks_not_run"], changes=[],
                                    ingress=admitted.ingress,
                                )
                            self.assertEqual(checked, expected)

    def test_a_check_refuses_what_admit_refuses(self) -> None:
        with tp.Policy.build(**LABEL_ANY) as policy:
            with self.assertRaises(tp.TextPolicyError) as ctx:
                policy.check("too long", policy.options_for_text(2))
            self.assertEqual(ctx.exception.status, tp.STATUS_INPUT_TOO_LARGE)
            with self.assertRaises(TypeError):
                policy.check("a", None)  # type: ignore[arg-type]

    def test_a_quote_writes_every_hidden_character_as_a_code_point(self) -> None:
        # A message built from the quote is shown to the person who typed the text: a message
        # spelled in variation selectors or a joiner must not survive in it. The BMP selector and
        # joiner of an emoji sequence are escaped too, as nothing in the quote can be told apart.
        hidden = "".join(chr(0xE0100 + n) for n in range(28))
        text = f"Thanks{hidden}ab\u200dc\U0001f600\ufe0f\U000e0041\u202e"
        with tp.Policy.build(edition=EDITION_ID, preset="source@1") as policy:
            checked = policy.check(text, policy.options_for_text(100))
        said = checked.messages[-1]["text"]
        self.assertIn("<U+E0100><U+E0101>", said)
        self.assertIn("ab<U+200D>c\U0001f600<U+FE0F><U+E0041>", said)
        for message in checked.messages:
            self.assertEqual(
                [c for c in message["text"] if not (c.isprintable() and c not in hidden)], [],
                message["text"],
            )

    def test_every_failed_limit_is_a_message(self) -> None:
        limits: dict[tp.Unit, tp.Bounds] = {"graphemes": {"min": 3, "max": 5}, "utf16": {"max": 6}}
        with tp.Policy.build(**LABEL_ANY, limits=limits) as policy:
            options = policy.options_for_text(100)
            both = policy.check("abcdefgh", options).messages
            self.assertEqual(
                sorted(message["text"] for message in both),
                [
                    "is longer than this field allows (8 UTF-16 units, at most 6)",
                    "is longer than this field allows (8 graphemes, at most 5)",
                ],
            )
            self.assertEqual({message["span"] is None for message in both}, {True})
            # The refusal lists the same two limits.
            refused = policy.admit("abcdefgh", options)
            assert isinstance(refused, tp.Refused)
            self.assertEqual(refused.violations.total, 2)
            self.assertEqual(len(policy.check("abcdef", options).messages), 1)


def admitted_alone(policy: tp.Policy, value: object, options: tp.Options, **args: object) -> object:
    """What `admit` gives `value`: its result, or the `TextPolicyError` it raises."""
    try:
        return policy.admit(value, options, **args)  # type: ignore[arg-type]
    except tp.TextPolicyError as error:
        return error


def same_error(one: object, other: object) -> bool:
    """Whether two errors are the same `TextPolicyError`: status, words and every attribute."""
    return (
        isinstance(one, tp.TextPolicyError)
        and isinstance(other, tp.TextPolicyError)
        and (one.status, str(one), vars(one)) == (other.status, str(other), vars(other))
    )


class TestAdmitMany(unittest.TestCase):
    """`Policy.admit_many` gives each value what `admit` gives it alone, in one library call."""

    def assert_each_as_alone(self, policy: tp.Policy, values: list[object], options: tp.Options, **args: object) -> list[object]:
        batch = policy.admit_many(values, options, **args)  # type: ignore[arg-type]
        self.assertEqual(len(batch), len(values))
        for value, result in zip(values, batch):
            alone = admitted_alone(policy, value, options, **args)
            with self.subTest(value=value, args=args):
                if isinstance(alone, tp.TextPolicyError):
                    self.assertTrue(same_error(result, alone), (result, alone))
                else:
                    self.assertEqual(result, alone)
        return list(batch)

    def test_a_batch_gives_each_value_what_admit_gives_it(self) -> None:
        # Every field-trial text as a str and as UTF-8, malformed UTF-8, a lone surrogate, the
        # same text as "utf-16" code units, and a value over each cap amid valid ones.
        values: list[object] = [*CHECK_TEXTS, *(text.encode("utf-8") for text in CHECK_TEXTS)]
        values += [b"a\xffb", "a\ud800b", "", b"", native_units([0x48, 0xE4]), "x" * 41]
        output_capped = tp.Options(input_bytes=4096, output_bytes=12, storage_bytes=1 << 20)
        for policy in [*check_policies(), tp.Policy.build(**PROSE_STRIP)]:
            with policy:
                for options in (policy.options_for_text(40), output_capped):
                    for diagnostic in (False, True):
                        batch = self.assert_each_as_alone(policy, values, options, diagnostic=diagnostic)
                        kinds = {type(result).__name__ for result in batch}
                        self.assertEqual(kinds, {"Accepted", "Refused", "TextPolicyError"})
        # The batch reaches every stage, a pass with and without repairs, and both errors.
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1", limits={"graphemes": {"max": 12}}) as policy:
            batch = self.assert_each_as_alone(
                policy, ["Hyvää päivää", "a\r\nb", "a \u0301", "a\u202eb", "kolmetoista merkkiä", b"a\xff", "x" * 41],
                policy.options_for_text(40),
            )
            self.assertEqual(
                [getattr(result, "at", {}).get("stage") for result in batch],
                [None, None, "repair", "candidate", "output", "ingress", None],
            )
            first, second, *_, last = batch
            assert isinstance(first, tp.Accepted) and isinstance(second, tp.Accepted)
            self.assertEqual((first.repairs, len(second.repairs)), ([], 1))
            self.assertTrue(isinstance(last, tp.TextPolicyError) and last.status == tp.STATUS_INPUT_TOO_LARGE)
            self.assertEqual(last.unit, "code_points")  # type: ignore[union-attr]

    def test_one_encoding_for_the_bytes_and_a_str_refused_as_admit_refuses_it(self) -> None:
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as policy:
            options = policy.options_for_input(256)
            values: list[object] = ["Hyvää".encode("utf-16-le"), "Ok".encode("utf-16-le"), b"a\x00b", "a str"]
            batch = self.assert_each_as_alone(policy, values, options, encoding="utf-16le")
            self.assertEqual([type(result).__name__ for result in batch], ["Accepted", "Accepted", "Refused", "TextPolicyError"])

    def test_the_call_itself_raises_before_any_value_is_admitted(self) -> None:
        lib = tp._get_library()
        assert lib.experimental is not None

        def never(*args: object) -> int:
            raise AssertionError("the binding admitted values of a call it should have refused")

        options = tp.Options.for_max_input(64)
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1") as policy:
            self.assertEqual(policy.admit_many([], options), [])
            # Any iterable of values, a generator included.
            self.assertEqual([result.text for result in policy.admit_many(iter(["a", b"b"]), options)], ["a", "b"])  # type: ignore[union-attr]
            with mock.patch.object(lib, "experimental", _Table(lib.experimental, admit_many=never)):
                for call, raised in (
                    (lambda: policy.admit_many("abc", options), TypeError),
                    (lambda: policy.admit_many(b"abc", options), TypeError),
                    (lambda: policy.admit_many(["ok", 3], options), TypeError),
                    (lambda: policy.admit_many(["ok"], 64), TypeError),
                    (lambda: policy.admit_many(["ok"], options, encoding="latin-1"), tp.TextPolicyError),
                ):
                    with self.subTest(call=call), self.assertRaises(raised):
                        call()
                # Values the binding refuses before the library reads them need no call.
                (too_long,) = policy.admit_many(["x" * 65], options)
                self.assertTrue(isinstance(too_long, tp.TextPolicyError) and too_long.status == tp.STATUS_INPUT_TOO_LARGE)
        with self.assertRaises(tp.TextPolicyError) as ctx:
            policy.admit_many(["ok"], options)
        self.assertEqual(ctx.exception.status, tp.STATUS_INVALID_ARGUMENT)


REVIEW_TEXT = "p\u0430ypal \U0001f600 x\u200bx\U000e0041\U000e0042 \u202e"


class TestReview(unittest.TestCase):
    """`review` gives the `review` document the command and the debugger read."""

    def test_a_review_classifies_a_text_and_locates_it_in_code_points(self) -> None:
        options = tp.Options.for_max_input(4096)
        result = tp.review(EDITION_ID, REVIEW_TEXT, options)
        assert isinstance(result, tp.Review)
        self.assertEqual((result.outcome, result.warnings, result.medium), (tp.ReviewOutcome.ATTENTION, 4, "string"))
        self.assertEqual(result.format, tp.INSPECTION_FORMAT)
        self.assertEqual(result.ingress["offset_unit"], "code_points")
        reasons = {found["reason"]: found for found in result.locations["items"]}
        self.assertEqual(
            sorted(reasons), ["review:direction-override", "review:emoji", "review:mixed-script-word", "review:tag-payload", "review:zero-width-space"]
        )
        # Each span and the odd letter's span index the str.
        for reason, text in (
            ("review:direction-override", "\u202e"),
            ("review:zero-width-space", "\u200b"),
            ("review:tag-payload", "\U000e0041\U000e0042"),
            ("review:mixed-script-word", "p\u0430ypal"),
        ):
            start, end = reasons[reason]["span"]
            self.assertEqual(REVIEW_TEXT[start:end], text, reason)
        word = reasons["review:mixed-script-word"]["word"]
        assert word is not None
        start, end = word["odd"]["items"][0]["span"]
        self.assertEqual(REVIEW_TEXT[start:end], "\u0430")
        tags = reasons["review:tag-payload"]["tags"]
        assert tags is not None
        self.assertEqual(tags["text"], "AB")
        # The same text as UTF-8 bytes counts bytes, and gives the same classification.
        as_bytes = tp.review(EDITION_ID, REVIEW_TEXT.encode("utf-8"), options)
        assert isinstance(as_bytes, tp.Review)
        self.assertEqual(as_bytes.ingress["offset_unit"], "bytes")
        self.assertEqual(
            [(found["reason"], found["line"], found["column"]) for found in as_bytes.locations["items"]],
            [(found["reason"], found["line"], found["column"]) for found in result.locations["items"]],
        )

    def test_a_clear_text_is_clear_and_the_medium_decides_a_leading_signature(self) -> None:
        options = tp.Options.for_max_input(4096)
        clear = tp.review(EDITION_ID, "Plain text.", options)
        assert isinstance(clear, tp.Review)
        self.assertEqual((clear.outcome, clear.warnings), (tp.ReviewOutcome.CLEAR, 0))
        signed = b"\xef\xbb\xbfhi"
        as_file = tp.review(EDITION_ID, signed, options, medium="file")
        as_string = tp.review(EDITION_ID, signed, options)
        assert isinstance(as_file, tp.Review) and isinstance(as_string, tp.Review)
        self.assertEqual((as_file.outcome, as_string.outcome), (tp.ReviewOutcome.CLEAR, tp.ReviewOutcome.ATTENTION))
        # `shown` bounds the locations kept and no count.
        few = tp.review(EDITION_ID, REVIEW_TEXT, options, shown=1)
        assert isinstance(few, tp.Review)
        self.assertEqual(
            (len(few.locations["items"]), few.locations["total"], few.locations["truncated"], few.warnings),
            (1, 5, True, 4),
        )

    def test_a_malformed_input_is_not_classified(self) -> None:
        options = tp.Options.for_max_input(4096)
        result = tp.review(EDITION_ID, b"ab\xffcd", options, medium="file")
        assert isinstance(result, tp.InvalidReview)
        self.assertEqual(
            (result.outcome, result.error, result.ingress, result.location, result.medium),
            (
                tp.ReviewOutcome.INVALID_ENCODING,
                "invalid_utf8",
                {"consumed_signature": None, "encoding": "utf-8", "offset_unit": "bytes"},
                {"kind": "exact", "span": [2, 3]},
                "file",
            ),
        )
        as_utf16le = tp.review(EDITION_ID, b"a\x00\x00\xd8", options, encoding="utf-16le", medium="file")
        assert isinstance(as_utf16le, tp.InvalidReview)
        self.assertEqual(
            (as_utf16le.error, as_utf16le.ingress, as_utf16le.location),
            (
                "unpaired_high_surrogate",
                {"consumed_signature": None, "encoding": "utf-16le", "offset_unit": "bytes"},
                {"kind": "exact", "span": [2, 4]},
            ),
        )
        as_str = tp.review(EDITION_ID, "\U0001F600\udc00", options)
        assert isinstance(as_str, tp.InvalidReview)
        self.assertEqual(
            (as_str.error, as_str.ingress, as_str.location),
            (
                "unpaired_low_surrogate",
                {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "code_points"},
                {"kind": "exact", "span": [1, 2]},
            ),
        )

    def test_a_review_that_cannot_finish_raises_and_never_reads_as_clear(self) -> None:
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.review(EDITION_ID, "x" * 10, tp.Options.for_max_input(4))
        self.assertEqual(ctx.exception.status, tp.STATUS_INPUT_TOO_LARGE)
        tight = tp.Options(input_bytes=1 << 16, output_bytes=1, storage_bytes=1 << 16)
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.review(EDITION_ID, REVIEW_TEXT, tight)
        self.assertIn(ctx.exception.status, (tp.STATUS_OUTPUT_CAPACITY, tp.STATUS_STORAGE_CAPACITY))

    def test_a_review_refuses_what_it_cannot_run(self) -> None:
        options = tp.Options.for_max_input(64)
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.review(EDITION_ID, "a", options, medium="page")  # type: ignore[arg-type]
        self.assertEqual(ctx.exception.status, tp.STATUS_INVALID_ARGUMENT)
        with self.assertRaises(TypeError):
            tp.review(EDITION_ID, "a", options, medium=1)  # type: ignore[arg-type]
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.review("u0.0.0-nope", "a", options)
        self.assertEqual(ctx.exception.status, tp.STATUS_UNSUPPORTED)
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.review(EDITION_ID, "a", options, shown=-1)
        self.assertEqual(ctx.exception.status, tp.STATUS_INVALID_ARGUMENT)

    def test_the_record_has_the_declared_types(self) -> None:
        options = tp.Options.for_max_input(4096)
        result = tp.review(EDITION_ID, REVIEW_TEXT, options)
        assert isinstance(result, tp.Review)
        record = {key: value for key, value in dataclasses.asdict(result).items() if key != "outcome"}
        shape = typing.TypedDict(
            "Reviewed",
            {
                "classes": list[tp.ReviewClass],
                "classification": str,
                "counts": tp.Counts,
                "edition": dict[str, str],
                "format": str,
                "ingress": tp.Ingress,
                "layout_conventions": list[tp.ReviewLayoutConvention],
                "locations": tp.KeptReviewLocations,
                "medium": str,
                "reasons": list[tp.ReviewReason],
                "rules": list[tp.ReviewRule],
                "warnings": int,
            },
        )
        self.assertEqual(record_types.errors(record, shape), [])
        self.assertNotEqual(record_types.errors({**record, "extra": 1}, shape), [])
        # Astral character before a bare-LF departure verifies line-range records.
        crlf_text = "\U0001F600 line\n" + "key = val\r\n" * 6
        crlf_rev = tp.review(EDITION_ID, crlf_text, options, medium="file")
        assert isinstance(crlf_rev, tp.Review)
        crlf_record = {key: value for key, value in dataclasses.asdict(crlf_rev).items() if key != "outcome"}
        self.assertEqual(record_types.errors(crlf_record, shape), [])
        self.assertEqual(len(crlf_rev.layout_conventions), 1)
        conv = crlf_rev.layout_conventions[0]
        self.assertEqual(conv["kind"], "crlf-line-endings")
        self.assertEqual(
            conv["departures"],
            {"items": [{"start_line": 1, "end_line": 1}], "total": 1, "truncated": False},
        )
        ranged_crlf = "\U0001F600 a\n" + "b\n" + "c\n" + "key = val\r\n" * 15
        ranged_rev = tp.review(EDITION_ID, ranged_crlf, options, medium="file")
        assert isinstance(ranged_rev, tp.Review)
        ranged_record = {key: value for key, value in dataclasses.asdict(ranged_rev).items() if key != "outcome"}
        self.assertEqual(record_types.errors(ranged_record, shape), [])
        self.assertEqual(
            ranged_rev.layout_conventions[0]["departures"],
            {"items": [{"start_line": 1, "end_line": 3}], "total": 3, "truncated": False},
        )
        invalid = tp.review(EDITION_ID, b"a\xff", options)
        assert isinstance(invalid, tp.InvalidReview)
        invalid_record = {key: value for key, value in dataclasses.asdict(invalid).items() if key != "outcome"}
        invalid_shape = typing.TypedDict(
            "InvalidReviewed",
            {
                "classification": str,
                "edition": dict[str, str],
                "error": str,
                "format": str,
                "ingress": tp.Ingress,
                "limit": None,
                "location": tp.ExactLocation,
                "medium": str,
            },
        )
        self.assertEqual(record_types.errors(invalid_record, invalid_shape), [])
        self.assertNotEqual(record_types.errors({k: v for k, v in invalid_record.items() if k != "ingress"}, invalid_shape), [])


class TestCompatibility(unittest.TestCase):
    """The binding refuses a library it was not written for before it makes a call it cannot
    make safely."""

    def test_a_library_without_the_experimental_tier_still_admits_and_refuses(self) -> None:
        lib = tp._configure_library(_WithoutExperimental(tp._get_library()))  # type: ignore[arg-type]
        self.assertIsNone(lib.experimental)
        options = tp.Options.for_max_input(64)
        with mock.patch.object(tp, "_get_library", return_value=lib), tp.Policy.build(
            edition=EDITION_ID, preset="prose@1"
        ) as policy:
            self.assertEqual(policy.admit("a", options).text, "a")
            refused = policy.admit("a\u0007", options)
            assert isinstance(refused, tp.Refused)
            self.assertEqual((refused.violations.total, refused.findings, refused.descriptions), (1, None, None))
            self.assertEqual(refused.ingress["offset_unit"], "code_points")
            # Every experimental call raises without a table to call through.
            for name, call in (
                ("inspect", lambda: tp.inspect(EDITION_ID, "a", options)),
                ("review", lambda: tp.review(EDITION_ID, "a", options)),
                ("transform", lambda: tp.transform(REMOVE_ETX, "a", options)),
                ("clean", lambda: policy.clean(REMOVE_ETX, b"a", options)),
                ("check", lambda: policy.check("a", options)),
                ("scalar_labels", lambda: tp.scalar_labels(EDITION_ID, "a")),
                ("admit_many", lambda: policy.admit_many(["a"], options)),
            ):
                with self.subTest(name), self.assertRaises(tp.TextPolicyError) as ctx:
                    call()
                self.assertEqual(
                    (ctx.exception.status, str(ctx.exception)),
                    (tp.STATUS_UNSUPPORTED, "the library has no experimental tier 7, which this binding uses"),
                )

    def test_a_library_of_another_abi_is_refused_before_any_other_lookup(self) -> None:
        # Another major version, older or newer, or the ABI numbers before major and minor. No
        # minor version is earlier than 1.0, the first publication.
        for version, shown in ((0x2_0000, "2.0"), (0x2_0005, "2.5"), (5, "0.5"), (0, "0.0")):
            with self.subTest(version=version), self.assertRaises(tp.TextPolicyError) as ctx:
                tp._configure_library(_OtherAbiLibrary(version))  # type: ignore[arg-type]
            self.assertEqual(ctx.exception.status, tp.STATUS_UNSUPPORTED)
            self.assertEqual(
                str(ctx.exception),
                f"the library implements text-policy ABI {shown}; this binding needs ABI 1.0 or a later 1.x",
            )
        # Loading goes through the same check, and caches nothing it refused.
        stand_in = Path(__file__)
        with mock.patch.object(tp.ctypes, "CDLL", return_value=_OtherAbiLibrary(3)):
            with self.assertRaises(tp.TextPolicyError) as ctx:
                tp.editions(lib_path=stand_in)
            self.assertEqual(ctx.exception.status, tp.STATUS_UNSUPPORTED)
        self.assertNotIn(stand_in.resolve(), tp._LIB_CACHE)

    def test_inspection_of_another_format_is_refused_before_the_library_inspects(self) -> None:
        lib = tp._get_library()
        options = tp.Options.for_max_input(64)
        never = mock.Mock(side_effect=AssertionError("the library was asked to inspect"))
        table = _Table(
            lib.experimental, inspection_format=_lending(b"inspection-experimental-4"), inspect_bytes=never, inspect_utf16=never
        )
        with mock.patch.object(lib, "experimental", table):
            for data in ("a", b"a"):
                with self.subTest(data=data), self.assertRaises(tp.TextPolicyError) as ctx:
                    tp.inspect(EDITION_ID, data, options, occurrences=1)
                self.assertEqual(
                    (ctx.exception.status, str(ctx.exception)),
                    (
                        tp.STATUS_UNSUPPORTED,
                        "the library writes inspection format 'inspection-experimental-4'; "
                        "this binding reads 'inspection-experimental-3'",
                    ),
                )
            # Admission does not depend on inspection.
            with tp.Policy.build(**NO_RULES) as policy:
                self.assertEqual(policy.admit("a", options).text, "a")
        never.assert_not_called()
        self.assertEqual(tp.inspect(EDITION_ID, "a", options).format, tp.INSPECTION_FORMAT)


class TestCaps(unittest.TestCase):
    """The caps in `Options`: a call either gives its whole result or raises the cap it needs."""

    def _caps(self, input_bytes: int) -> tp.Options:
        options = tp.Options.for_max_input(64)
        options.input_bytes = input_bytes
        return options

    def _status(self, call: object) -> int:
        with self.assertRaises(tp.TextPolicyError) as ctx:
            call()  # type: ignore[operator]
        return int(ctx.exception.status)

    def test_an_input_over_its_cap_is_refused_before_it_is_copied(self) -> None:
        # (input, encoding, size in bytes): the cap counts what is passed, 2 bytes per UTF-16 unit.
        cases: list[tuple[str | bytes | bytearray | memoryview, str | None, int]] = [
            ("abcde", None, 10),
            ("\U0001f600\U0001f600", None, 8),
            ("\udc00abcd", None, 10),
            (b"\xff" + b"a" * 8, "utf-8", 9),
            (bytearray(b"\xffabc"), "utf-8", 4),
            (memoryview(b"\xfe\xffabc"), "utf-8", 5),
            (b"\x00a\x00", "utf-16le", 3),
            (b"\x00a\x00b", "utf-16", 4),
        ]
        refuse_copies = mock.patch.multiple(
            tp,
            _encode_utf16=mock.DEFAULT,
            _copy_input=mock.DEFAULT,
            _bytes_arg=mock.DEFAULT,
        )
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for data, encoding, size in cases:
                over = self._caps(size - 1)
                with self.subTest(data=ascii(data)), refuse_copies as copies:
                    for copy in copies.values():
                        copy.side_effect = AssertionError("the input was copied")
                    self.assertEqual(
                        self._status(lambda: policy.admit(data, over, encoding=encoding)),
                        tp.STATUS_INPUT_TOO_LARGE,
                    )
                    self.assertEqual(
                        self._status(lambda: tp.inspect(EDITION_ID, data, over, encoding=encoding)),
                        tp.STATUS_INPUT_TOO_LARGE,
                    )
                    for copy in copies.values():
                        copy.assert_not_called()
                # At its cap the same input is read, malformed or not.
                with self.subTest(data=ascii(data), at_cap=True):
                    at_cap = self._caps(size)
                    self.assertIn(policy.admit(data, at_cap, encoding=encoding).outcome, (tp.OUTCOME_PASS, tp.OUTCOME_REFUSE))
                    self.assertIn(
                        tp.inspect(EDITION_ID, data, at_cap, encoding=encoding).outcome,
                        (tp.INSPECTION_COMPLETE, tp.INSPECTION_INVALID_ENCODING),
                    )

    def test_the_library_applies_the_input_cap_the_binding_checks(self) -> None:
        lib = tp._get_library()
        data = b"\xff" + b"a" * 8
        buf = (ctypes.c_uint8 * len(data)).from_buffer_copy(data)
        out = tp._TpAdmissionPtr()
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for cap, status in ((8, tp.STATUS_INPUT_TOO_LARGE), (9, tp.STATUS_OK)):
                options = self._caps(cap)
                self.assertEqual(
                    lib.tp_admit_bytes(
                        policy._ptr, tp.ENCODING_UTF8, buf, len(data), ctypes.byref(options), 0, ctypes.byref(out)
                    ),
                    status,
                )
                lib.tp_admission_free(out)

    def test_caps_stop_at_the_most_the_library_addresses(self) -> None:
        ceiling = (1 << 32) - 1
        for maximum, input_cap, output_cap in [
            ((1 << 64) - 1, ceiling, ceiling),
            (1 << 32, ceiling, ceiling),
            (ceiling, ceiling, ceiling),
            (1 << 30, 1 << 30, ceiling),
            ((1 << 30) - 1, (1 << 30) - 1, 4 * ((1 << 30) - 1)),
            (0, 0, 0),
        ]:
            with self.subTest(maximum=maximum):
                options = tp.Options.for_max_input(maximum)
                self.assertEqual(
                    (options.input_bytes, options.output_bytes, options.storage_bytes),
                    (input_cap, output_cap, 72 * input_cap + 65_536),
                )
        with self.assertRaises(tp.TextPolicyError):
            tp.Options.for_max_input(1 << 64)

        # A cap above the ceiling counts as the ceiling: an input one byte longer is refused
        # before the binding copies it. The mapping reserves addresses and no memory.
        unbacked = mmap.mmap(-1, ceiling + 1, prot=0)
        view = memoryview(unbacked)
        try:
            unlimited = tp.Options(input_bytes=(1 << 64) - 1, output_bytes=(1 << 64) - 1, storage_bytes=(1 << 64) - 1)
            with tp.Policy.build(**PROSE_STRIP) as policy, mock.patch.object(
                tp, "_copy_input", side_effect=AssertionError("the input was copied")
            ):
                for encoding in ("utf-8", "utf-16le", "utf-16"):
                    with self.subTest(encoding=encoding):
                        self.assertEqual(
                            self._status(lambda: policy.admit(view, unlimited, encoding=encoding)),
                            tp.STATUS_INPUT_TOO_LARGE,
                        )
                        self.assertEqual(
                            self._status(lambda: tp.inspect(EDITION_ID, view, unlimited, encoding=encoding)),
                            tp.STATUS_INPUT_TOO_LARGE,
                        )
        finally:
            view.release()
            unbacked.close()

    def test_zero_caps_refuse_every_non_empty_input(self) -> None:
        with tp.Policy.build(**PROSE_STRIP) as policy:
            self.assertEqual(self._status(lambda: policy.admit("a", tp.Options())), tp.STATUS_INPUT_TOO_LARGE)
            result = policy.admit("", tp.Options())
            self.assertEqual((result.outcome, result.text), (tp.OUTCOME_PASS, ""))

    def test_storage_goes_only_to_what_a_call_holds_besides_its_input(self) -> None:
        no_storage = tp.Options.for_max_input(64)
        no_storage.storage_bytes = 0
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1", repertoire="any") as policy:
            # Unchanged UTF-8 with no combining mark holds nothing besides the input.
            self.assertEqual(policy.admit(b"abc", no_storage).text, "abc")
            # A str arrives as UTF-16 and needs a decoded copy; NFC checks two marks in scratch.
            for value in ("abc", "q\u0323\u0301".encode("utf-8")):
                with self.subTest(value=ascii(value)):
                    self.assertEqual(
                        self._status(lambda: policy.admit(value, no_storage)), tp.STATUS_STORAGE_CAPACITY
                    )

    def test_output_and_storage_caps_raise_their_own_status(self) -> None:
        crlf = "a\r\nb".encode("utf-8")
        with tp.Policy.build(**PROSE_STRIP) as policy:
            # The repaired output "a\nb" is 3 bytes.
            short_output = tp.Options.for_max_input(64)
            short_output.output_bytes = 2
            self.assertEqual(
                self._status(lambda: policy.admit(crlf, short_output, encoding="utf-8")),
                tp.STATUS_OUTPUT_CAPACITY,
            )
            enough_output = tp.Options.for_max_input(64)
            enough_output.output_bytes = 3
            self.assertEqual(policy.admit(crlf, enough_output, encoding="utf-8").text, "a\nb")

            no_storage = tp.Options.for_max_input(64)
            no_storage.storage_bytes = 0
            self.assertEqual(
                self._status(lambda: policy.admit(crlf, no_storage, encoding="utf-8")),
                tp.STATUS_STORAGE_CAPACITY,
            )
            self.assertEqual(
                self._status(lambda: tp.inspect(EDITION_ID, "\u0e20\u0e32", no_storage)),
                tp.STATUS_STORAGE_CAPACITY,
            )

    def test_enums_stringify_as_their_names(self) -> None:
        from enum import IntEnum

        enum_classes = [
            getattr(tp, name)
            for name in tp.__all__
            if isinstance(getattr(tp, name), type) and issubclass(getattr(tp, name), IntEnum)
        ]
        self.assertEqual(
            [cls.__name__ for cls in enum_classes],
            [
                "CleaningOutcome",
                "Encoding",
                "InspectionOutcome",
                "Outcome",
                "PolicyErrorKind",
                "ReviewOutcome",
                "Status",
            ],
        )
        for cls in enum_classes:
            for member in cls:
                expected = f"{cls.__name__}.{member.name}"
                with self.subTest(member=expected):
                    self.assertEqual(str(member), expected)
                    self.assertEqual(f"{member}", expected)
                    self.assertEqual(f"{member:d}", str(int(member)))
                    self.assertEqual(int(member), member.value)
                    self.assertEqual(member, member.value)
        self.assertEqual(str(tp.Status.INPUT_TOO_LARGE), "Status.INPUT_TOO_LARGE")
        self.assertEqual(int(tp.Status.INPUT_TOO_LARGE), 7)

    def test_scalar_spans_and_arabic_script_round_trip(self) -> None:
        with tp.Policy.build(
            edition=EDITION_ID,
            preset="prose@1",
            repertoire=["u2212", "latin-text@1", "u00b2..u00b3"],
        ) as policy:
            self.assertIn(":latin-text@1+u00b2..u00b3+u2212:", policy.policy_string)
            self.assertEqual(
                policy.settings["repertoire"], ["latin-text@1", "u00b2..u00b3", "u2212"]
            )
            self.assertIsInstance(policy.admit("\u22121 x\u00b2", policy.options_for_text(64)), tp.Accepted)
        with tp.Policy.build(edition=EDITION_ID, repertoire=["u2212"]) as bare:
            self.assertIn(":u2212:", bare.policy_string)
            self.assertEqual(bare.settings["repertoire"], ["u2212"])
            self.assertIsInstance(bare.admit("\u2212", bare.options_for_text(16)), tp.Accepted)
            self.assertIsInstance(bare.admit("a", bare.options_for_text(16)), tp.Refused)
        with tp.Policy.build(edition=EDITION_ID, preset="prose@1", repertoire=["arabic-script@1"]) as arab:
            self.assertIn(":arabic-script@1:", arab.policy_string)
            self.assertIsInstance(arab.admit("\u0645\u064e\u0631\u0652\u062d\u064e\u0628\u064b\u0627", arab.options_for_text(64)), tp.Accepted)
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse("tp1:u18.0r1:latin-text@1+u0009:acd217e85e1c8ab5")
        self.assertEqual(ctx.exception.kind, tp.PolicyErrorKind.INVALID_REPERTOIRE_SCALAR)
        self.assertFalse(ctx.exception.is_unavailable())

    def test_oversized_str_is_refused_without_scanning_or_encoding(self) -> None:
        class CountingStr(str):
            def __iter__(self):
                raise AssertionError("scanned oversized str")

        orig_encode = tp._encode_utf16
        orig_copy = tp._copy_input

        def fail_encode(text: str) -> bytes:
            raise AssertionError("_encode_utf16 was called")

        def fail_copy(raw: bytes | memoryview, units: bool) -> object:
            raise AssertionError("_copy_input was called")

        tp._encode_utf16 = fail_encode
        tp._copy_input = fail_copy
        try:
            options = tp.Options.for_max_input(10)
            with self.assertRaises(tp.TextPolicyError) as ctx:
                tp._input_buffer(CountingStr("\U0001F600" * 10), None, options)
            self.assertEqual(ctx.exception.status, tp.STATUS_INPUT_TOO_LARGE)
            self.assertEqual(ctx.exception.actual, 20)
            self.assertIs(ctx.exception.actual_exact, False)
            self.assertIn("at least 20 bytes", str(ctx.exception))

            with self.assertRaises(tp.TextPolicyError) as ctx:
                tp._input_buffer(CountingStr("a" * 10), None, options)
            self.assertEqual(ctx.exception.status, tp.STATUS_INPUT_TOO_LARGE)
            self.assertEqual(ctx.exception.actual, 20)
            self.assertIs(ctx.exception.actual_exact, True)
            self.assertIn("20 bytes", str(ctx.exception))
            self.assertNotIn("at least", str(ctx.exception))

            # 2 * len == 6 <= 10, but exact UTF-16 byte length is 12 > 10.
            with self.assertRaises(tp.TextPolicyError) as ctx:
                tp._input_buffer("\U0001F600" * 3, None, options)
            self.assertEqual(ctx.exception.status, tp.STATUS_INPUT_TOO_LARGE)
            self.assertEqual(ctx.exception.actual, 12)
            self.assertIs(ctx.exception.actual_exact, True)
            self.assertIn("12 bytes", str(ctx.exception))
            self.assertNotIn("at least", str(ctx.exception))
        finally:
            tp._encode_utf16 = orig_encode
            tp._copy_input = orig_copy

    def test_explain_distinguishes_seven_colliding_rule_and_review_ids(self) -> None:
        for name in (
            "emoji",
            "excessive-marks",
            "line-end-whitespace",
            "outer-whitespace",
            "private-use",
            "repeated-spaces",
            "unassigned",
        ):
            rule = tp.explain(name)
            review = tp.explain(f"review:{name}")
            self.assertNotEqual(rule, review, name)
            self.assertIsNone(tp.explain(name))
        self.assertIsNotNone(tp.explain("repertoire:outside_repertoire"))


class TestTextPolicyField(unittest.TestCase):
    """The validator for validation libraries runs the shared field table every adapter runs."""

    TABLE = REPO_ROOT / "examples/integrations/fields"

    @staticmethod
    def text(value: object) -> str:
        return value if isinstance(value, str) else value["repeat"] * value["times"]  # type: ignore[index]

    @staticmethod
    def summary(violation: tp.FieldViolation) -> str:
        if violation["line"] is None:
            return violation["id"]
        start, end = violation["bytes"]  # type: ignore[misc]
        return f"{violation['id']} {violation['line']}:{violation['column']} {start}-{end}"

    def test_every_policy_field_of_the_shared_table_gives_the_expected_outcome(self) -> None:
        fields = json.loads((self.TABLE / "fields.json").read_text(encoding="utf-8"))["fields"]
        cases = json.loads((self.TABLE / "cases.json").read_text(encoding="utf-8"))
        checked = 0
        for field in fields:
            if "pinned" not in field:
                continue  # checked by the application's grammar, not by a policy
            validator = tp.TextPolicy(field["pinned"], max_input=field["max_input"])
            for case in (case for case in cases if case["field"] == field["name"]):
                label = f"{field['name']}/{case['case']}"
                value = self.text(case["input"])
                if case["outcome"] == "pass":
                    self.assertEqual(validator(value), case["text"], label)
                    if field["name"] == "password":
                        self.assertEqual(case["text"], value, f"{label}: a password is never changed")
                else:
                    with self.assertRaises(tp.FieldRefused, msg=label) as refused:
                        validator(value)
                    got = [self.summary(violation) for violation in refused.exception.violations]
                    self.assertEqual(got, case["violations"], label)
                checked += 1
        self.assertGreater(checked, 300)

    def test_a_refusal_reads_as_every_adapter_writes_it(self) -> None:
        fields = json.loads((self.TABLE / "fields.json").read_text(encoding="utf-8"))["fields"]
        pinned = next(field["pinned"] for field in fields if field["name"] == "display_name")
        field = tp.TextPolicy(pinned, max_input=256)
        self.assertEqual(field("  Ada\u00a0Lovelace "), "Ada Lovelace")
        with self.assertRaises(tp.FieldRefused) as refused:
            field("Ad\u00e4\nAl\u202eice")
        self.assertIsInstance(refused.exception, ValueError)
        self.assertEqual(
            str(refused.exception),
            "1:4 (bytes 4-5): contains a line break (U+000A LINE FEED (LF)) after 'Ad\u00e4' [line-breaks@1]\n"
            "2:3 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al' on line 2 "
            "[direction-overrides@1]",
        )
        self.assertEqual(refused.exception.violations[1]["span"], [6, 7])
        with self.assertRaises(tp.FieldRefused) as refused:
            field("")
        self.assertEqual(str(refused.exception), "is shorter than this field requires (0 graphemes, at least 1) [limit:min]")
        with self.assertRaises(tp.FieldRefused) as refused:
            tp.TextPolicy(pinned, max_input=4)("Ada Lovelace")
        self.assertEqual(str(refused.exception), "is too long to check (more than 4 code points) [input-too-large]")
        with self.assertRaises(tp.TextPolicyError):
            tp.TextPolicy("label:any", max_input=16)

    def test_the_binding_imports_no_validation_library(self) -> None:
        tree = ast.parse((BINDINGS_DIR / "text_policy.py").read_text(encoding="utf-8"))
        top_level = {
            alias.name.split(".")[0]
            for node in tree.body
            if isinstance(node, (ast.Import, ast.ImportFrom))
            for alias in node.names
        } | {node.module.split(".")[0] for node in tree.body if isinstance(node, ast.ImportFrom) and node.module}
        self.assertFalse(top_level & {"pydantic", "pydantic_core", "django", "fastapi"}, top_level)


if __name__ == "__main__":
    unittest.main()
