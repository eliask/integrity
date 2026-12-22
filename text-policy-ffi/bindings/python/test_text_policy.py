"""Tests for the zero-dependency Python ctypes bindings of text-policy-ffi."""

from __future__ import annotations

import array
import ctypes
import json
import os
import re
import sys
import unittest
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


EDITION_ID = "u18.0.0-e18.0-cldr49-r1"
EDITION_DIGEST = "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded"

PROSE_STRIP = {"edition": EDITION_ID, "preset": "prose@1", "repertoire": "any", "bom": "strip"}
LABEL_ANY = {"edition": EDITION_ID, "preset": "label@1", "repertoire": "any"}
NO_RULES = {"edition": EDITION_ID, "repertoire": "any"}


def native_units(units: list[int]) -> bytes:
    """Integer UTF-16 code units as native-endian bytes."""
    return array.array("H", units).tobytes()


def accepted_record(result: tp.Accepted) -> dict[str, object]:
    return {"counts": result.counts, "ingress": result.ingress, "repairs": result.repairs}


def refusal_record(result: tp.Refused) -> dict[str, object]:
    record: dict[str, object] = {"at": result.at, "counts": result.counts}
    if result.diagnostic is not None:
        record["diagnostic"] = result.diagnostic
    record["violations"] = result.violations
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


class TestTextPolicyBindings(unittest.TestCase):
    def test_abi_and_struct_layouts(self) -> None:
        self.assertEqual(tp.ABI_VERSION, 3)
        self.assertEqual(ctypes.sizeof(tp.tp_options_t), 24)
        self.assertEqual(ctypes.sizeof(tp._tp_inspection_request_t), 3 * ctypes.sizeof(ctypes.c_void_p) + 16)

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
        self.assertGreater(options.storage_bytes, options.input_bytes)

    def test_a_refusal_lists_its_violations_in_order_and_names_their_characters(self) -> None:
        actions = {"bidi-controls@1": "reject", "space-variants@1": "reject"}
        options = tp.Options.for_max_input(1024)
        text = "a\u00a0b\u00a0c\u202ed"
        with tp.Policy.build(**NO_RULES, actions=actions) as policy:
            refused = policy.admit(text, options, diagnostic=True)
            plain = policy.admit(text, options)
        self.assertIsInstance(refused, tp.Refused)
        self.assertEqual(refused.outcome, tp.OUTCOME_REFUSE)
        self.assertEqual(refused.at, {"stage": "candidate"})
        nbsp = ("space-variants@1", 0xA0, "NO-BREAK SPACE", ["White_Space"])
        rlo = ("bidi-controls@1", 0x202E, "RIGHT-TO-LEFT OVERRIDE", ["Cf", "Bidi_Control", "Default_Ignorable_Code_Point"])
        # Native UTF-16 input: each character takes one code unit.
        self.assertEqual(
            refused.violations,
            {
                "items": [
                    rule_violation(nbsp[0], [1, 2], *nbsp[1:]),
                    rule_violation(nbsp[0], [3, 4], *nbsp[1:]),
                    rule_violation(rlo[0], [5, 6], *rlo[1:]),
                ],
                "total": 3,
                "truncated": False,
            },
        )
        self.assertEqual(
            refused.counts,
            [
                {"count": 1, "subject": {"kind": "rule", "rule": "bidi-controls@1"}},
                {"count": 2, "subject": {"kind": "rule", "rule": "space-variants@1"}},
            ],
        )
        self.assertEqual(refused.diagnostic, {"at": {"stage": "candidate"}, "text": text})
        self.assertIsNone(plain.diagnostic)
        self.assertEqual(plain.violations, refused.violations)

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
        self.assertEqual(result.ingress, {"consumed_signature": None, "encoding": "utf-16", "offset_unit": "utf16_units"})
        self.assertFalse(any(f["feature"].startswith("rule/") for f in result.features))
        from_bytes = tp.inspect(EDITION_ID, text.encode("utf-8"), options, rules=[], packs=False)
        self.assertEqual((from_bytes.scripts, from_bytes.counts), (result.scripts, result.counts))
        # Each value can list its distinct characters, lowest first, up to a count over all values.
        self.assertFalse(any("characters" in entry for entry in result.scripts))
        listed = tp.inspect(EDITION_ID, text, options, rules=[], packs=False, script_characters=6)
        self.assertEqual(
            [entry["characters"] for entry in listed.scripts],
            [
                {"items": [], "total": 6, "truncated": True},
                {"items": [0x627, 0x628, 0x62D, 0x631, 0x645], "total": 5, "truncated": False},
                {"items": [0x60C], "total": 1, "truncated": False},
            ],
        )

        invalid = tp.inspect(EDITION_ID, "a\udc00", options)
        self.assertIsInstance(invalid, tp.InvalidEncoding)
        self.assertEqual(invalid.outcome, tp.INSPECTION_INVALID_ENCODING)
        self.assertEqual(
            (invalid.error, invalid.location), ("unpaired_low_surrogate", {"kind": "exact", "span": [1, 2]})
        )
        with self.assertRaises(TypeError):
            tp.inspect(EDITION_ID, text, None)  # type: ignore[arg-type]
        with self.assertRaises(tp.TextPolicyError) as absent:
            tp.inspect("u99.0.0-e99.0-cldr99-r1", text, options)
        self.assertEqual(absent.exception.status, tp.STATUS_UNSUPPORTED)
        with self.assertRaises(tp.TextPolicyError) as negative:
            tp.inspect(EDITION_ID, text, options, occurrences=-1)
        self.assertEqual(negative.exception.status, tp.STATUS_INVALID_ARGUMENT)

    def test_inspect_counts_only_the_rules_and_packs_it_asks_for(self) -> None:
        options = tp.Options.for_max_input(4096)
        # A right-to-left override, a zero width space and a Cyrillic letter.
        text = "a\u202eb\u200bc\u0430"
        matched = lambda result: [f["feature"] for f in result.features if f["feature"].startswith(("rule/", "repertoire/"))]
        listed = tp.inspect(EDITION_ID, text, options, rules=["bidi-controls@1"], packs=False)
        self.assertEqual(matched(listed), ["rule/bidi-controls@1"])
        with_packs = tp.inspect(EDITION_ID, text, options, rules=["bidi-controls@1"])
        self.assertIn("repertoire/latin@1", matched(with_packs))
        self.assertNotIn("rule/invisibles@1", matched(with_packs))
        self.assertIn("rule/invisibles@1", matched(tp.inspect(EDITION_ID, text, options)))
        with self.assertRaises(tp.TextPolicyError) as raised:
            tp.inspect(EDITION_ID, text, options, rules=["no-such-rule@1"])
        self.assertEqual(raised.exception.status, tp.Status.UNSUPPORTED)

    def test_inspect_locates_occurrences_and_characters_in_the_input_units(self) -> None:
        options = tp.Options.for_max_input(4096)
        # U+1F600 takes two UTF-16 units and four UTF-8 bytes before the zero width space.
        text = "\U0001f600a\u200bb"
        zwsp = {"classes": ["Cf", "Default_Ignorable_Code_Point"], "kind": "scalar", "name": "ZERO WIDTH SPACE", "scalar": 0x200B}
        for data, span in ((text, [3, 4]), (text.encode("utf-8"), [5, 8])):
            with self.subTest(data=ascii(data)):
                result = tp.inspect(EDITION_ID, data, options, occurrences=64, occurrences_per_feature=8, characters=8)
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
                "select a repertoire: unrestricted, or one or more packs",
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
                {"repertoire": "any", "actions": {"emoij@1": "reject"}},
                unknown,
                "this library does not know rule 'emoij@1'",
            ),
            ({"repertoire": ["klingon@1"]}, unknown, "this library does not know pack 'klingon@1'"),
            ({"preset": "prose@9", "repertoire": "any"}, unknown, "this library does not know preset 'prose@9'"),
            (
                {"repertoire": "any", "actions": {"emoji@1": "off"}},
                invalid,
                "action must be one of 'permit', 'reject', 'repair', got 'off'",
            ),
            ({"repertoire": "latin@1"}, invalid, "repertoire must be \"any\" or a list of pack IDs, got 'latin@1'"),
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
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.build(edition="u99.0.0-e99.0-cldr99-r1", repertoire="any")
        self.assertEqual(ctx.exception.status, tp.STATUS_UNSUPPORTED)

    def test_a_built_policy_round_trips_through_its_pinned_string(self) -> None:
        with tp.Policy.build(
            edition=EDITION_ID,
            preset="prose@1",
            actions={"emoji@1": "reject", "line-end-whitespace@1": "permit"},
            repertoire=["latin@1", "greek-limited@1"],
            limits={"graphemes": {"max": 80}, "bytes": {"min": 0, "max": None}},
            bom="strip",
        ) as policy:
            pinned = policy.policy_string
            self.assertEqual(
                pinned.rsplit(":", 1)[0],
                f"tp1:{EDITION_ID}:greek-limited@1+latin@1:bidi-controls@1=reject,bom=strip,bytes=0..,"
                "controls-except-lf@1=reject,cr@1=repair,detached-marks@1=reject,emoji@1=reject,"
                "excessive-marks@1=reject,graphemes=..80,invisibles@1=reject,non-nfc@1=repair,"
                "nonstandard-separators@1=reject,paste-debris@1=repair,private-use@1=reject,"
                "tag-payloads@1=reject,unassigned@1=reject",
            )
            with tp.Policy.parse(pinned) as parsed:
                self.assertEqual(parsed.policy_string, pinned)

        # Idempotent close & closed-handle rejection.
        policy.close()
        with self.assertRaises(tp.TextPolicyError):
            _ = policy.policy_string
        with self.assertRaises(tp.TextPolicyError):
            policy.admit("a", tp.Options.for_max_input(8))

    def test_policy_strings_parse_build_and_refuse_like_the_vectors(self) -> None:
        for name, entry in POLICY_STRING_VECTORS["valid"].items():
            with self.subTest(name=name):
                with tp.Policy.parse(entry["string"]) as policy:
                    self.assertEqual(policy.policy_string, entry["string"])
                with tp.Policy.build(
                    edition=entry["edition"],
                    repertoire=entry["repertoire"],
                    actions=entry["rules"],
                    limits=entry["limits"],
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

        # The strict reader refuses every short form, even one that expands to a valid policy.
        for name, entry in POLICY_STRING_VECTORS["short"].items():
            with self.subTest(name=name):
                with self.assertRaises(tp.TextPolicyError) as ctx:
                    tp.Policy.parse(entry["short"])
                self.assertEqual(ctx.exception.status, tp.STATUS_POLICY_ERROR)
                self.assertIsInstance(ctx.exception.kind, tp.PolicyErrorKind)
                self.assertIn("(bytes ", str(ctx.exception))
                with tp.Policy.parse(entry["pinned"]) as policy:
                    self.assertEqual(policy.policy_string, entry["pinned"])

        prose = POLICY_STRING_VECTORS["valid"]["prose-any"]["string"]
        changed = prose[:-1] + ("0" if prose[-1] != "0" else "1")
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse(changed)
        start = len(prose) - 16
        self.assertEqual(str(ctx.exception), f"checksum does not match the policy (bytes {start}..{start + 16})")
        self.assertEqual(
            (ctx.exception.kind, ctx.exception.span), (tp.PolicyErrorKind.CHECKSUM_MISMATCH, (start, start + 16))
        )
        with self.assertRaises(TypeError):
            tp.Policy.parse(prose.encode("ascii"))  # type: ignore[arg-type]

    def test_label_unrestricted_multilingual_and_prose(self) -> None:
        options = tp.Options.for_max_input(4096)

        def first_rule(result: tp.Accepted | tp.Refused) -> str:
            self.assertIsInstance(result, tp.Refused)
            return result.violations["items"][0]["reason"]["rule"]

        with tp.Policy.build(**LABEL_ANY) as label_policy:
            for sample in ("\U00020bb7\u7530", "\u0645\u062d\u0645\u062f", "Kal\u0101\u02bbau", "\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35\u200b\u0e04\u0e23\u0e31\u0e1a"):
                result = label_policy.admit(sample, options)
                self.assertIsInstance(result, tp.Accepted)
                self.assertEqual(result.text, sample)

            trimmed = label_policy.admit("  Caf\u00e9 de Paris  ", options)
            self.assertEqual((trimmed.outcome, trimmed.text), (tp.OUTCOME_PASS, "Caf\u00e9 de Paris"))
            self.assertEqual([r["rule"] for r in trimmed.repairs], ["outer-whitespace@1", "outer-whitespace@1"])

            self.assertEqual(first_rule(label_policy.admit("Caf\u00e9   de Paris", options)), "repeated-spaces@1")
            crlf = label_policy.admit("a\r\nb", options)
            self.assertEqual(first_rule(crlf), "line-breaks@1")
            self.assertEqual(crlf.violations["items"][0]["reason"]["match"]["kind"], "hard_break")

        with tp.Policy.build(**PROSE_STRIP) as prose_policy:
            result = prose_policy.admit("Hyv\u00e4\u00e4 p\u00e4iv\u00e4\u00e4!\r\nKuinka voit?", options)
            self.assertEqual(result.text, "Hyv\u00e4\u00e4 p\u00e4iv\u00e4\u00e4!\nKuinka voit?")
            self.assertEqual(result.repairs[0]["rule"], "cr@1")
            self.assertEqual(first_rule(prose_policy.admit("a \u0301 \n", options)), "detached-marks@1")

    def test_python_str_lone_surrogates_and_native_utf16_spans(self) -> None:
        options = tp.Options.for_max_input(1024)
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for sample, expected_kind, expected_span in [
                ("\ud800", "unpaired_high_surrogate", [0, 1]),
                ("a\udc00b", "unpaired_low_surrogate", [1, 2]),
            ]:
                result = policy.admit(sample, options)
                self.assertIsInstance(result, tp.Refused)
                self.assertEqual(result.at, {"stage": "ingress"})
                self.assertEqual(result.counts, [{"count": 1, "subject": {"kind": "encoding"}}])
                self.assertEqual(
                    result.violations["items"],
                    [
                        {
                            "at": {"stage": "ingress"},
                            "location": {"kind": "exact", "span": expected_span},
                            "reason": {"error": expected_kind, "kind": "invalid_encoding"},
                        }
                    ],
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
            refused.violations["items"][0],
            rule_violation("controls-except-lf@1", [1, 2], 0, "NULL", ["Cc"]),
        )

    def test_encodings_bom_and_nfc(self) -> None:
        options = tp.Options.for_max_input(1024)
        decomposed = "e\u0301 @name"
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for data, encoding, signature in [
                (b"\xef\xbb\xbf" + decomposed.encode("utf-8"), "utf-8", [0, 3]),
                (b"\xff\xfe" + decomposed.encode("utf-16-le"), "utf-16-le", [0, 2]),
                (b"\xfe\xff" + decomposed.encode("utf-16-be"), "utf-16-be", [0, 2]),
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
                data, encoding = native_units(inp["units"]), "utf-16-native"
            else:
                data = bytes(inp["bytes"])
                encoding = {"utf8_bytes": "utf-8", "utf16le_bytes": "utf-16-le", "utf16be_bytes": "utf-16-be"}[kind]
            return policy.admit(data, options, encoding=encoding, diagnostic=True)

        def verify(result: tp.Accepted | tp.Refused, exp: dict[str, object], ctx: str) -> None:
            if exp["outcome"] == "pass":
                self.assertIsInstance(result, tp.Accepted, ctx)
                self.assertEqual(result.text, exp["output"], ctx)
                self.assertEqual(accepted_record(result), exp["accepted"], ctx)
            else:
                self.assertIsInstance(result, tp.Refused, ctx)
                self.assertEqual(refusal_record(result), exp["refusal"], ctx)

        def located_elsewhere(record: dict[str, object]) -> dict[str, object]:
            """`record` without what counts the input: its locations and its ingress."""
            return {key: value for key, value in record.items() if key not in ("location", "source", "ingress")}

        for vec in doc["vectors"]:
            vid, inp, exp = vec["id"], vec["input"], vec["expected"]
            with self.subTest(vector=vid), tp.Policy.parse(vec["policy"]) as policy:
                verify(admit(policy, inp), exp, vid)
                if inp["kind"] != "str":
                    continue
                # A Python str passes as native UTF-16: the same decision, text, repairs and
                # reasons, located in code units.
                native = policy.admit(inp["text"], options, diagnostic=True)
                if exp["outcome"] == "pass":
                    self.assertEqual(native.text, exp["output"], vid)
                    self.assertEqual(native.ingress["encoding"], "utf-16", vid)
                    self.assertEqual(native.counts, exp["accepted"]["counts"], vid)
                    self.assertEqual(
                        [located_elsewhere(r) for r in native.repairs],
                        [located_elsewhere(r) for r in exp["accepted"]["repairs"]],
                        vid,
                    )
                else:
                    want = exp["refusal"]
                    self.assertEqual(
                        (native.at, native.counts, native.diagnostic),
                        (want["at"], want["counts"], want.get("diagnostic")),
                        vid,
                    )
                    self.assertEqual(
                        [located_elsewhere(v) for v in native.violations["items"]],
                        [located_elsewhere(v) for v in want["violations"]["items"]],
                        vid,
                    )

        for pair in doc["equivalence_pairs"]:
            with self.subTest(pair=pair["id"]), tp.Policy.parse(pair["policy"]) as policy:
                first, second = admit(policy, pair["first"]), admit(policy, pair["second"])
                self.assertEqual(first.text == second.text, pair["relation"] == "same")

        for case in doc["reentry_cases"]:
            with self.subTest(reentry=case["id"]), tp.Policy.parse(case["policy"]) as policy:
                first = admit(policy, case["input"])
                verify(first, case["first_pass"], f"{case['id']}.first_pass")
                verify(admit(policy, {"kind": "str", "text": first.text}), case["reentry"], f"{case['id']}.reentry")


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
            (b"\x00a\x00", "utf-16-le", 3),
            (b"\x00a\x00b", "utf-16-native", 4),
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

    def test_zero_caps_refuse_every_non_empty_input(self) -> None:
        with tp.Policy.build(**PROSE_STRIP) as policy:
            self.assertEqual(self._status(lambda: policy.admit("a", tp.Options())), tp.STATUS_INPUT_TOO_LARGE)
            result = policy.admit("", tp.Options())
            self.assertEqual((result.outcome, result.text), (tp.OUTCOME_PASS, ""))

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


if __name__ == "__main__":
    unittest.main()
