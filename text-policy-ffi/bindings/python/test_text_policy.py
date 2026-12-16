"""Tests for the zero-dependency Python ctypes bindings of text-policy-ffi."""

from __future__ import annotations

import ctypes
import json
import os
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


def _check_attribution_matches(
    testcase: unittest.TestCase,
    actual: dict[str, object],
    expected: dict[str, object],
    ctx: str,
) -> None:
    testcase.assertEqual(actual["kind"], expected["kind"], f"{ctx}.kind")
    kind = expected["kind"]
    if kind in ("exact", "covering"):
        testcase.assertEqual(actual["span"], expected["span"], f"{ctx}.span")
    elif kind == "disjoint":
        testcase.assertEqual(actual["spans"], expected["spans"], f"{ctx}.spans")
    elif kind == "unavailable":
        pass
    else:
        testcase.fail(f"{ctx}: unexpected attribution kind {kind!r}")


class TestTextPolicyBindings(unittest.TestCase):
    def test_abi_and_struct_layouts(self) -> None:
        self.assertEqual(tp.ABI_VERSION, 1)
        self.assertEqual(ctypes.sizeof(tp.tp_options_t), 24)
        self.assertEqual(ctypes.sizeof(tp.tp_report_options_t), 12)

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

        opts = tp.ReportOptions.default()
        self.assertEqual(opts.counts, 1)
        self.assertEqual(opts.refused_candidate, 0)
        self.assertEqual(opts.edit_map, 0)
        self.assertEqual(opts.findings, 64)
        self.assertEqual(opts.observations, 0)

    def test_capped_findings_read_truncated_and_name_their_characters(self) -> None:
        actions = {"bidi-controls@1": "reject", "space-variants@1": "reject"}
        options = tp.Options.for_max_input(1024)
        text = "a\u00a0b\u00a0c\u202ed"
        with tp.Policy.build(**NO_RULES, actions=actions) as policy:
            reports = {}
            for cap in (0, 1, 8):
                opts = tp.ReportOptions.default()
                opts.findings = cap
                with policy.evaluate(text, options, opts) as ev:
                    reports[cap] = ev.report
                    if cap == 8:
                        refusal = ev.refusal
        self.assertEqual(reports[8]["findings_state"], {"kind": "complete"})
        self.assertEqual(reports[8]["omitted_findings"], 0)
        self.assertEqual(
            [(f["name"], f["scalar"]) for f in reports[8]["findings"]],
            [("RIGHT-TO-LEFT OVERRIDE", 0x202E), ("NO-BREAK SPACE", 0xA0), ("NO-BREAK SPACE", 0xA0)],
        )
        self.assertEqual((refusal["name"], refusal["scalar"]), ("RIGHT-TO-LEFT OVERRIDE", 0x202E))
        self.assertEqual(reports[1]["findings_state"], {"kind": "truncated"})
        self.assertEqual((len(reports[1]["findings"]), reports[1]["omitted_findings"]), (1, 2))
        self.assertEqual(reports[0]["findings_state"], {"kind": "omitted"})

    def test_scripts_counts_each_script_extensions_value(self) -> None:
        options = tp.Options.for_max_input(4096)
        # "ภาษาไทย" (Thai) beside an Arabic word with a comma.
        text = "\u0e20\u0e32\u0e29\u0e32\u0e44\u0e17\u0e22 \u0645\u0631\u062d\u0628\u0627\u060c"
        result = tp.scripts(EDITION_ID, text, options)
        self.assertEqual(sorted(result), ["counts", "edition", "encoding", "outcome"])
        self.assertEqual(result["outcome"], "complete")
        self.assertEqual(result["edition"], EDITION_ID)
        self.assertEqual(
            [([s["code"] for s in c["scripts"]], c["scalars"]) for c in result["counts"]],
            [
                (["Thai"], 7),
                (["Arab"], 5),
                (["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"], 1),
            ],
        )
        self.assertEqual(result["counts"][0]["scripts"], [{"code": "Thai", "name": "Thai"}])
        from_bytes = tp.scripts(EDITION_ID, text.encode("utf-8"), options)
        self.assertEqual(from_bytes, result)

        invalid = tp.scripts(EDITION_ID, "a\udc00", options)
        self.assertEqual((invalid["outcome"], invalid["counts"]), ("invalid-encoding", []))
        self.assertEqual(invalid["encoding"]["kind"], "unpaired_low_surrogate")
        with self.assertRaises(TypeError):
            tp.scripts(EDITION_ID, text, None)  # type: ignore[arg-type]
        with self.assertRaises(tp.TextPolicyError) as absent:
            tp.scripts("u99.0.0-e99.0-cldr99-r1", text, options)
        self.assertEqual(absent.exception.status, tp.STATUS_UNSUPPORTED)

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
                "excessive-marks@1=reject,graphemes=..80,hyphen-variants@1=repair,invisibles@1=reject,"
                "non-nfc@1=repair,nonstandard-separators@1=reject,paste-debris@1=repair,"
                "private-use@1=reject,space-variants@1=repair,tag-payloads@1=reject,unassigned@1=reject",
            )
            with tp.Policy.parse(pinned) as parsed:
                self.assertEqual(parsed.policy_string, pinned)

        # Idempotent close & closed-handle rejection.
        policy.close()
        with self.assertRaises(tp.TextPolicyError):
            _ = policy.policy_string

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

        for name, entry in POLICY_STRING_VECTORS["invalid"].items():
            with self.subTest(name=name), self.assertRaises(tp.TextPolicyError) as ctx:
                tp.Policy.parse(entry["string"])
            self.assertEqual(ctx.exception.status, tp.STATUS_POLICY_ERROR)
            self.assertIn("(bytes ", str(ctx.exception))

        # The strict reader refuses every short form, even one that expands to a valid policy.
        for name, entry in POLICY_STRING_VECTORS["short"].items():
            with self.subTest(name=name):
                with self.assertRaises(tp.TextPolicyError) as ctx:
                    tp.Policy.parse(entry["short"])
                self.assertEqual(ctx.exception.status, tp.STATUS_POLICY_ERROR)
                self.assertIn("(bytes ", str(ctx.exception))
                with tp.Policy.parse(entry["pinned"]) as policy:
                    self.assertEqual(policy.policy_string, entry["pinned"])

        prose = POLICY_STRING_VECTORS["valid"]["prose-any"]["string"]
        changed = prose[:-1] + ("0" if prose[-1] != "0" else "1")
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.parse(changed)
        start = len(prose) - 16
        self.assertEqual(str(ctx.exception), f"checksum does not match the policy (bytes {start}..{start + 16})")
        with self.assertRaises(TypeError):
            tp.Policy.parse(prose.encode("ascii"))  # type: ignore[arg-type]

    def test_label_unrestricted_multilingual_and_prose(self) -> None:
        options = tp.Options.for_max_input(4096)
        with tp.Policy.build(**LABEL_ANY) as label_policy:
            for sample in ("𠮷田", "محمد", "Kalāʻau", "สวัสดี\u200bครับ"):
                with label_policy.evaluate(sample, options) as ev:
                    self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                    self.assertEqual(ev.accepted, sample)

            with label_policy.evaluate("  Café de Paris  ", options) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "Café de Paris")

            with label_policy.evaluate("Café   de Paris", options) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev.refusal_class, tp.REFUSAL_RULE)
                ref = ev.refusal
                assert ref is not None
                self.assertEqual(ref["matcher"], "repeated-spaces@1")

            with label_policy.evaluate("a\r\nb", options) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev.refusal_class, tp.REFUSAL_RULE)
                ref = ev.refusal
                assert ref is not None
                self.assertEqual(ref["matcher"], "line-breaks@1")
                self.assertEqual(ref["match_kind"], "hard_break")

        with tp.Policy.build(**PROSE_STRIP) as prose_policy:
            with prose_policy.evaluate("Hyvää päivää!\r\nKuinka voit?", options) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "Hyvää päivää!\nKuinka voit?")
                self.assertEqual(ev.ledger[0]["rule"], "cr@1")

            with prose_policy.evaluate("a \u0301 \n", options) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev.refusal_class, tp.REFUSAL_RULE)
                ref = ev.refusal
                assert ref is not None
                self.assertEqual(ref["matcher"], "detached-marks@1")
                with self.assertRaises(tp.TextPolicyError) as acc_err:
                    _ = ev.accepted
                self.assertEqual(acc_err.exception.status, tp.STATUS_UNSUPPORTED)

    def test_python_str_lone_surrogates_and_native_utf16_spans(self) -> None:
        options = tp.Options.for_max_input(1024)
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for sample, expected_kind, expected_span in [
                ("\ud800", "unpaired_high_surrogate", [0, 1]),
                ("a\udc00b", "unpaired_low_surrogate", [1, 2]),
            ]:
                with policy.evaluate(sample, options) as ev:
                    self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                    self.assertEqual(ev.refusal_class, tp.REFUSAL_INVALID_ENCODING)
                    refusal = ev.refusal
                    self.assertIsNotNone(refusal)
                    assert refusal is not None
                    self.assertEqual(refusal["class"], "invalid_encoding")
                    self.assertEqual(refusal["encoding"]["kind"], expected_kind)
                    self.assertEqual(refusal["encoding"]["span"], expected_span)
                    self.assertEqual(refusal["spans"], [expected_span])
                    report = ev.report
                    self.assertEqual(report["sources"][0]["encoding"], "utf-16-native")
                    self.assertEqual(report["sources"][0]["offset_unit"], "utf16-units")
                    with self.assertRaises(tp.TextPolicyError) as acc_err:
                        _ = ev.accepted
                    self.assertEqual(acc_err.exception.status, tp.STATUS_UNSUPPORTED)

    def test_embedded_nul_bytes_and_buffer_independence(self) -> None:
        options = tp.Options.for_max_input(1024)
        opts = tp.ReportOptions.default()
        opts.edit_map = 1

        with tp.Policy.build(**NO_RULES) as allow_nul:
            mutable = bytearray(b"a\x00b")
            ev = allow_nul.evaluate(mutable, options, opts, encoding="utf-8")
            # Mutate and drop input buffer AND close policy before reading evaluation.
            mutable[:] = b"XXX"
            del mutable
            allow_nul.close()

            with ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "a\x00b")
                self.assertEqual(ev.accepted_bytes, b"a\x00b")

            ev.close()
            with self.assertRaises(tp.TextPolicyError):
                _ = ev.outcome

        with tp.Policy.build(**PROSE_STRIP) as prose:
            with prose.evaluate(b"a\x00b", options, encoding="utf-8") as ev_ref:
                self.assertEqual(ev_ref.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev_ref.refusal_class, tp.REFUSAL_RULE)
                ref = ev_ref.refusal
                assert ref is not None
                self.assertEqual(ref["spans"], [[1, 2]])

    def test_encodings_bom_and_nfc(self) -> None:
        options = tp.Options.for_max_input(1024)
        opts = tp.ReportOptions.default()
        opts.edit_map = 1

        with tp.Policy.build(**PROSE_STRIP) as policy:
            # UTF-8 BOM + "e\u0301 @name" -> "\u00e9 @name".
            utf8_bom_input = b"\xef\xbb\xbfe\xcc\x81 @name"
            with policy.evaluate(utf8_bom_input, options, opts, encoding="utf-8") as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "\u00e9 @name")
                self.assertEqual(ev.report["consumed_signature"], [0, 3])

            # UTF-16LE BOM + "e\u0301 @name"
            utf16le = "e\u0301 @name".encode("utf-16-le")
            with policy.evaluate(b"\xff\xfe" + utf16le, options, opts, encoding="utf-16-le") as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "\u00e9 @name")
                self.assertEqual(ev.report["consumed_signature"], [0, 2])

            # UTF-16BE BOM + "e\u0301 @name"
            utf16be = "e\u0301 @name".encode("utf-16-be")
            with policy.evaluate(b"\xfe\xff" + utf16be, options, opts, encoding="utf-16-be") as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "\u00e9 @name")
                self.assertEqual(ev.report["consumed_signature"], [0, 2])

    def test_semantic_core_1_vector_parity(self) -> None:
        doc = json.loads(VECTORS_PATH.read_text(encoding="utf-8"))
        self.assertEqual(doc["schema"], 1)
        self.assertEqual(doc["semantics"], "core@1")
        vectors = doc["vectors"]
        self.assertGreaterEqual(len(vectors), 44)

        options = tp.Options.for_max_input(65_536)
        opts = tp.ReportOptions.default()
        opts.counts = 1
        opts.findings = 64
        opts.observations = 64
        opts.refused_candidate = 1
        opts.edit_map = 1

        for vec in vectors:
            vid = vec["id"]
            inp = vec["input"]
            exp = vec["expected"]

            with self.subTest(vector=vid):
                with tp.Policy.parse(vec["policy"]) as policy:
                    kind = inp["kind"]
                    if kind == "str":
                        raw_input: bytes = inp["text"].encode("utf-8", "surrogatepass")
                        encoding = "utf-8"
                    elif kind == "utf8_bytes":
                        raw_input = bytes(inp["bytes"])
                        encoding = "utf-8"
                    elif kind == "utf16le_bytes":
                        raw_input = bytes(inp["bytes"])
                        encoding = "utf-16-le"
                    elif kind == "utf16be_bytes":
                        raw_input = bytes(inp["bytes"])
                        encoding = "utf-16-be"
                    elif kind == "utf16_units":
                        raw_input = tp.iter_u16_units(inp["units"])
                        encoding = "utf-16-native"
                    else:
                        self.fail(f"unsupported input kind {kind!r}")

                    with policy.evaluate(raw_input, options, opts, encoding=encoding) as ev:
                        report = ev.report
                        if "source" in exp:
                            src0 = report["sources"][0]
                            self.assertEqual(src0["encoding"], exp["source"]["encoding"])
                            self.assertEqual(src0["offset_unit"], exp["source"]["offset_unit"])

                        if "consumed_signature" in exp:
                            self.assertEqual(
                                report["consumed_signature"],
                                exp["consumed_signature"],
                            )

                        if exp["outcome"] == "pass":
                            self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                            self.assertEqual(ev.accepted, exp["output"])
                            self.assertIsNone(ev.refusal)

                            actual_ledger = ev.ledger
                            exp_ledger = exp["ledger"]
                            self.assertEqual(len(actual_ledger), len(exp_ledger))
                            for idx, (act_rec, exp_rec) in enumerate(zip(actual_ledger, exp_ledger)):
                                rctx = f"{vid}.ledger[{idx}]"
                                self.assertEqual(act_rec["rule"], exp_rec["rule"], rctx)
                                self.assertEqual(act_rec["impact"], exp_rec["impact"], rctx)
                                self.assertEqual(
                                    act_rec["pass_range"],
                                    exp_rec["pass_input_range"],
                                    rctx,
                                )
                                self.assertEqual(act_rec["replacement"], exp_rec["replacement"], rctx)
                                self.assertEqual(act_rec["output_span"], exp_rec["final_span"], rctx)
                                _check_attribution_matches(
                                    self,
                                    act_rec["original_attribution"],
                                    exp_rec["attribution"],
                                    f"{rctx}.attribution",
                                )

                        elif exp["outcome"] == "refuse":
                            self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                            with self.assertRaises(tp.TextPolicyError) as acc_err:
                                _ = ev.accepted
                            self.assertEqual(acc_err.exception.status, tp.STATUS_UNSUPPORTED)

                            ref = ev.refusal
                            assert ref is not None
                            dr = exp["deciding_refusal"]
                            self.assertEqual(ref["class"], dr["class"])
                            self.assertEqual(ref["source"], 1)
                            _check_attribution_matches(
                                self,
                                ref["attribution"],
                                exp["attribution"],
                                f"{vid}.attribution",
                            )
                            if "consumed_signature" in exp:
                                self.assertEqual(ref["consumed_signature"], exp["consumed_signature"])
                            if "diagnostic_candidate" in exp:
                                self.assertEqual(
                                    ref["diagnostic_candidate"],
                                    exp["diagnostic_candidate"],
                                )

                            cls = dr["class"]
                            if cls == "rule":
                                self.assertEqual(ref["matcher"], dr["matcher"])
                                if "match_kind" in exp:
                                    self.assertEqual(ref["match_kind"], exp["match_kind"])
                            elif cls == "repair_conflict":
                                self.assertEqual(ref["conflict"]["cause"], dr["cause"])
                                self.assertEqual(ref["conflict"]["rule"], dr["rule"])
                            elif cls == "max_limit_exceeded":
                                self.assertEqual(ref["limit"]["unit"], dr["limit"]["unit"])
                                self.assertEqual(ref["limit"]["bound"], dr["limit"]["bound"])
                                if "over_by" in exp:
                                    self.assertEqual(ref["limit"]["over_by"], exp["over_by"])
                                if "fit_boundary" in exp:
                                    self.assertEqual(ref["limit"]["fit_boundary"], exp["fit_boundary"])
                            elif cls == "min_limit_not_met":
                                self.assertEqual(ref["limit"]["unit"], dr["limit"]["unit"])
                                self.assertEqual(ref["limit"]["bound"], dr["limit"]["bound"])
                                if "actual" in exp:
                                    self.assertEqual(ref["limit"]["actual"], exp["actual"])
                            elif cls == "invalid_encoding":
                                if "encoding_error_kind" in exp:
                                    self.assertEqual(
                                        ref["encoding"]["kind"],
                                        exp["encoding_error_kind"],
                                    )
                            else:
                                self.fail(f"unexpected refusal class {cls!r}")
                        else:
                            self.fail(f"unexpected outcome {exp['outcome']!r}")

                    # Also evaluate Python native `str` inputs directly via tp_evaluate_utf16
                    # and verify identical semantic verdict, output, ledger, and refusal tuple.
                    if kind == "str":
                        with policy.evaluate(inp["text"], options, opts) as ev_str:
                            self.assertEqual(
                                ev_str.report["sources"][0],
                                {"encoding": "utf-16-native", "id": 1, "offset_unit": "utf16-units", "stage": "original"},
                            )
                            if exp["outcome"] == "pass":
                                self.assertEqual(ev_str.outcome, tp.OUTCOME_PASS)
                                self.assertEqual(ev_str.accepted, exp["output"])
                                self.assertEqual(len(ev_str.ledger), len(exp["ledger"]))
                                for act_rec, exp_rec in zip(ev_str.ledger, exp["ledger"]):
                                    self.assertEqual(act_rec["rule"], exp_rec["rule"])
                                    self.assertEqual(act_rec["impact"], exp_rec["impact"])
                                    self.assertEqual(act_rec["replacement"], exp_rec["replacement"])
                                    self.assertEqual(act_rec["output_span"], exp_rec["final_span"])
                            else:
                                self.assertEqual(ev_str.outcome, tp.OUTCOME_REFUSE)
                                ref_str = ev_str.refusal
                                assert ref_str is not None
                                dr = exp["deciding_refusal"]
                                self.assertEqual(ref_str["class"], dr["class"])
                                if dr["class"] == "rule":
                                    self.assertEqual(ref_str["matcher"], dr["matcher"])
                                elif dr["class"] == "repair_conflict":
                                    self.assertEqual(ref_str["conflict"]["cause"], dr["cause"])
                                    self.assertEqual(ref_str["conflict"]["rule"], dr["rule"])
                                elif dr["class"] == "max_limit_exceeded":
                                    self.assertEqual(ref_str["limit"]["unit"], dr["limit"]["unit"])
                                    self.assertEqual(ref_str["limit"]["bound"], dr["limit"]["bound"])
                                elif dr["class"] == "min_limit_not_met":
                                    self.assertEqual(ref_str["limit"]["unit"], dr["limit"]["unit"])
                                    self.assertEqual(ref_str["limit"]["bound"], dr["limit"]["bound"])
                                if "diagnostic_candidate" in exp:
                                    self.assertEqual(
                                        ref_str["diagnostic_candidate"],
                                        exp["diagnostic_candidate"],
                                    )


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
                        self._status(lambda: policy.evaluate(data, over, encoding=encoding)),
                        tp.STATUS_INPUT_TOO_LARGE,
                    )
                    self.assertEqual(
                        self._status(lambda: tp.scripts(EDITION_ID, data, over, encoding=encoding)),
                        tp.STATUS_INPUT_TOO_LARGE,
                    )
                    for copy in copies.values():
                        copy.assert_not_called()
                # At its cap the same input is evaluated, malformed or not.
                with self.subTest(data=ascii(data), at_cap=True):
                    at_cap = self._caps(size)
                    with policy.evaluate(data, at_cap, encoding=encoding) as ev:
                        self.assertIn(ev.outcome, (tp.OUTCOME_PASS, tp.OUTCOME_REFUSE))
                    self.assertIn(
                        tp.scripts(EDITION_ID, data, at_cap, encoding=encoding)["outcome"],
                        ("complete", "invalid-encoding"),
                    )

    def test_the_library_applies_the_input_cap_the_binding_checks(self) -> None:
        lib = tp._get_library()
        data = b"\xff" + b"a" * 8
        buf = (ctypes.c_uint8 * len(data)).from_buffer_copy(data)
        out_eval = tp._TpEvaluationPtr()
        with tp.Policy.build(**PROSE_STRIP) as policy:
            for cap, status in ((8, tp.STATUS_INPUT_TOO_LARGE), (9, tp.STATUS_OK)):
                options = self._caps(cap)
                self.assertEqual(
                    lib.tp_evaluate_bytes(
                        policy._ptr, tp.ENCODING_UTF8, buf, len(data), ctypes.byref(options), None,
                        ctypes.byref(out_eval),
                    ),
                    status,
                )
                lib.tp_evaluation_free(out_eval)

    def test_zero_caps_refuse_every_non_empty_input(self) -> None:
        with tp.Policy.build(**PROSE_STRIP) as policy:
            self.assertEqual(self._status(lambda: policy.evaluate("a", tp.Options())), tp.STATUS_INPUT_TOO_LARGE)
            with policy.evaluate("", tp.Options()) as ev:
                self.assertEqual((ev.outcome, ev.accepted), (tp.OUTCOME_PASS, ""))

    def test_output_and_storage_caps_raise_their_own_status(self) -> None:
        nbsp = "a\u00a0b".encode("utf-8")
        with tp.Policy.build(**PROSE_STRIP) as policy:
            # The repaired output "a b" is 3 bytes.
            short_output = tp.Options.for_max_input(64)
            short_output.output_bytes = 2
            self.assertEqual(
                self._status(lambda: policy.evaluate(nbsp, short_output, encoding="utf-8")),
                tp.STATUS_OUTPUT_CAPACITY,
            )
            enough_output = tp.Options.for_max_input(64)
            enough_output.output_bytes = 3
            with policy.evaluate(nbsp, enough_output, encoding="utf-8") as ev:
                self.assertEqual((ev.outcome, ev.accepted), (tp.OUTCOME_PASS, "a b"))

            no_storage = tp.Options.for_max_input(64)
            no_storage.storage_bytes = 0
            self.assertEqual(
                self._status(lambda: policy.evaluate(nbsp, no_storage, encoding="utf-8")),
                tp.STATUS_STORAGE_CAPACITY,
            )
            self.assertEqual(
                self._status(lambda: tp.scripts(EDITION_ID, "\u0e20\u0e32", no_storage)),
                tp.STATUS_STORAGE_CAPACITY,
            )

    def test_reports_carry_no_usage_and_states_only_their_kind(self) -> None:
        report_options = tp.ReportOptions.default()
        report_options.observations = 8
        report_options.edit_map = 1
        with tp.Policy.build(**PROSE_STRIP) as policy:
            with policy.evaluate("a\u00a0b", tp.Options.for_max_input(64), report_options) as ev:
                report = ev.report
        self.assertNotIn("usage", report)
        for section in ("counts", "edit_map", "findings", "observations"):
            self.assertEqual(list(report[f"{section}_state"]), ["kind"], section)


if __name__ == "__main__":
    unittest.main()
