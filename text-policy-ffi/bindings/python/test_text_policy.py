"""Tests for the zero-dependency Python ctypes bindings of text-policy-ffi."""

from __future__ import annotations

import ctypes
import json
import os
import sys
import unittest
from pathlib import Path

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

PROSE_UNRESTRICTED = {
    "schema": 1,
    "edition": EDITION_ID,
    "field": "prose@1",
    "ingress": {"mode": "strict", "bom": "strip-encoded-signature"},
    "repertoire": {"mode": "unrestricted"},
}

LABEL_UNRESTRICTED = {
    "schema": 1,
    "edition": EDITION_ID,
    "field": "label@1",
    "repertoire": {"mode": "unrestricted"},
}

EMPTY_UNRESTRICTED = {
    "schema": 1,
    "semantics": "core@1",
    "edition": EDITION_ID,
    "edition_digest": EDITION_DIGEST,
    "field": None,
    "ingress": {"mode": "strict", "bom": "text"},
    "repertoire": {"mode": "unrestricted"},
    "rules": [],
}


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
        self.assertEqual(ctypes.sizeof(tp.tp_budget_t), 56)
        self.assertEqual(ctypes.sizeof(tp.tp_report_options_t), 12)
        self.assertEqual(ctypes.sizeof(tp.tp_projected_span_t), 40)

        zero_proj = tp.tp_projected_span_t()
        self.assertEqual(zero_proj.kind, tp.PROJECTION_INVALID)

        zero_budget = tp.Budget()
        self.assertEqual(zero_budget.input_bytes, 0)
        self.assertEqual(zero_budget.work, 0)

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

    def test_editions_and_budget_and_options_defaults(self) -> None:
        eds = tp.editions()
        self.assertGreaterEqual(len(eds), 1)
        self.assertIn({"id": EDITION_ID, "digest": EDITION_DIGEST}, eds)

        budget = tp.Budget.for_max_input(1024)
        self.assertEqual(budget.input_bytes, 1024)
        self.assertEqual(budget.output_bytes, 4096)
        self.assertEqual(budget.working_storage_bytes, 64 * 1024 + 65_536)
        self.assertEqual(budget.work, 256 * 1024 + 65_536)
        self.assertEqual(budget.has_optional_work, 1)
        self.assertEqual(budget.has_optional_storage_bytes, 1)

        opts = tp.ReportOptions.default()
        self.assertEqual(opts.counts, 1)
        self.assertEqual(opts.refused_candidate, 0)
        self.assertEqual(opts.edit_map, 0)
        self.assertEqual(opts.findings, 64)
        self.assertEqual(opts.observations, 0)

    def test_capped_findings_read_truncated_and_name_their_characters(self) -> None:
        reject = ["candidate-rejection", "output-rejection"]
        doc = dict(
            EMPTY_UNRESTRICTED,
            rules=[
                {"id": "bidi-controls@1", "action": "reject", "stages": reject},
                {"id": "space-variants@1", "action": "reject", "stages": reject},
            ],
        )
        budget = tp.Budget.for_max_input(1024)
        text = "a\u00a0b\u00a0c\u202ed"
        with tp.Policy.compile(doc) as policy:
            reports = {}
            for cap in (0, 1, 8):
                opts = tp.ReportOptions.default()
                opts.findings = cap
                with policy.evaluate(text, budget, opts) as ev:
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

    def test_scripts_counts_each_script_extensions_value_within_the_budget(self) -> None:
        budget = tp.Budget.for_max_input(4096)
        # "ภาษาไทย" (Thai) beside an Arabic word with a comma.
        text = "\u0e20\u0e32\u0e29\u0e32\u0e44\u0e17\u0e22 \u0645\u0631\u062d\u0628\u0627\u060c"
        result = tp.scripts(text, budget)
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
        from_bytes = tp.scripts(text.encode("utf-8"), budget)
        self.assertEqual(from_bytes["counts"], result["counts"])

        short = tp.Budget.for_max_input(4096)
        short.work = 3
        cut = tp.scripts(text, short)
        self.assertEqual((cut["outcome"], cut["exhaustion"], cut["counts"]), ("incomplete", "work", []))
        invalid = tp.scripts("a\udc00", budget)
        self.assertEqual(invalid["outcome"], "invalid-encoding")
        self.assertEqual(invalid["encoding"]["kind"], "unpaired_low_surrogate")
        with self.assertRaises(TypeError):
            tp.scripts(text, None)  # type: ignore[arg-type]

    def test_invalid_policy_diagnostic_and_canonical_digest(self) -> None:
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.compile('{"schema": 99}')
        self.assertEqual(ctx.exception.status, tp.STATUS_POLICY_ERROR)
        self.assertTrue(str(ctx.exception))

        with self.assertRaises(tp.TextPolicyError) as empty_ctx:
            tp.Policy.compile(b"")
        self.assertEqual(empty_ctx.exception.status, tp.STATUS_POLICY_ERROR)
        self.assertTrue(str(empty_ctx.exception))

        with tp.Policy.compile(LABEL_UNRESTRICTED) as policy:
            canon = json.loads(policy.canonical_json)
            self.assertEqual(canon["schema"], 1)
            self.assertEqual(canon["field"], "label@1")
            self.assertEqual(canon["repertoire"], {"mode": "unrestricted"})
            digest = policy.digest_hex
            self.assertEqual(len(digest), 64)
            self.assertTrue(all(c in "0123456789abcdef" for c in digest))

            # Re-compiling expanded canonical JSON produces the same digest.
            with tp.Policy.compile(policy.canonical_json) as reparsed:
                self.assertEqual(reparsed.digest_hex, digest)

        # Idempotent close & closed-handle rejection.
        policy.close()
        with self.assertRaises(tp.TextPolicyError):
            _ = policy.digest_hex

    def test_policy_strings_compile_format_and_refuse_like_the_vectors(self) -> None:
        for name, entry in POLICY_STRING_VECTORS["valid"].items():
            for text in (entry["string"], entry["short"]):
                with self.subTest(name=name, text=text), tp.Policy.compile_string(text) as policy:
                    self.assertEqual(policy.policy_string, entry["string"])
                    self.assertEqual(policy.canonical_json, entry["canonical"])
                    self.assertEqual(policy.digest_hex, entry["sha256"])
            with tp.Policy.compile(entry["canonical"]) as policy:
                self.assertEqual(policy.policy_string, entry["string"], name)

        for name, entry in POLICY_STRING_VECTORS["invalid"].items():
            with self.subTest(name=name), self.assertRaises(tp.TextPolicyError) as ctx:
                tp.Policy.compile_string(entry["string"])
            self.assertEqual(ctx.exception.status, tp.STATUS_POLICY_ERROR)
            self.assertIn("(bytes ", str(ctx.exception))

        prose = POLICY_STRING_VECTORS["valid"]["prose"]["string"]
        with self.assertRaises(tp.TextPolicyError) as ctx:
            tp.Policy.compile_string(prose[:-1] + "e")
        self.assertTrue(str(ctx.exception).startswith("checksum does not match the policy"))
        with self.assertRaises(TypeError):
            tp.Policy.compile_string(prose.encode("ascii"))  # type: ignore[arg-type]

    def test_label_unrestricted_multilingual_and_prose(self) -> None:
        budget = tp.Budget.for_max_input(4096)
        with tp.Policy.compile(LABEL_UNRESTRICTED) as label_policy:
            for sample in ("𠮷田", "محمد", "Kalāʻau", "สวัสดี\u200bครับ"):
                with label_policy.evaluate(sample, budget) as ev:
                    self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                    self.assertEqual(ev.accepted, sample)

            with label_policy.evaluate("  Café de Paris  ", budget) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "Café de Paris")

            with label_policy.evaluate("Café   de Paris", budget) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev.refusal_class, tp.REFUSAL_RULE)
                ref = ev.refusal
                assert ref is not None
                self.assertEqual(ref["matcher"], "repeated-spaces@1")

            with label_policy.evaluate("a\r\nb", budget) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev.refusal_class, tp.REFUSAL_RULE)
                ref = ev.refusal
                assert ref is not None
                self.assertEqual(ref["matcher"], "line-breaks@1")
                self.assertEqual(ref["match_kind"], "hard_break")

        with tp.Policy.compile(PROSE_UNRESTRICTED) as prose_policy:
            with prose_policy.evaluate("Hyvää päivää!\r\nKuinka voit?", budget) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "Hyvää päivää!\nKuinka voit?")
                self.assertEqual(ev.ledger[0]["rule"], "cr@1")

            with prose_policy.evaluate("a \u0301 \n", budget) as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev.refusal_class, tp.REFUSAL_RULE)
                ref = ev.refusal
                assert ref is not None
                self.assertEqual(ref["matcher"], "detached-marks@1")
                with self.assertRaises(tp.TextPolicyError) as acc_err:
                    _ = ev.accepted
                self.assertEqual(acc_err.exception.status, tp.STATUS_UNSUPPORTED)

    def test_python_str_lone_surrogates_and_native_utf16_spans(self) -> None:
        budget = tp.Budget.for_max_input(1024)
        with tp.Policy.compile(PROSE_UNRESTRICTED) as policy:
            for sample, expected_kind, expected_span in [
                ("\ud800", "unpaired_high_surrogate", [0, 1]),
                ("a\udc00b", "unpaired_low_surrogate", [1, 2]),
            ]:
                with policy.evaluate(sample, budget) as ev:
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
        budget = tp.Budget.for_max_input(1024)
        opts = tp.ReportOptions.default()
        opts.edit_map = 1

        with tp.Policy.compile(EMPTY_UNRESTRICTED) as allow_nul:
            mutable = bytearray(b"a\x00b")
            ev = allow_nul.evaluate(mutable, budget, opts, encoding="utf-8")
            # Mutate and drop input buffer AND close policy before reading evaluation.
            mutable[:] = b"XXX"
            del mutable
            allow_nul.close()

            with ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "a\x00b")
                self.assertEqual(ev.accepted_bytes, b"a\x00b")
                proj = ev.project_span(2, 3, 1024)
                self.assertEqual(proj.kind, tp.PROJECTION_EXACT)
                self.assertEqual(proj.span, (2, 3))

            ev.close()
            with self.assertRaises(tp.TextPolicyError):
                _ = ev.outcome

        with tp.Policy.compile(PROSE_UNRESTRICTED) as prose:
            with prose.evaluate(b"a\x00b", budget, encoding="utf-8") as ev_ref:
                self.assertEqual(ev_ref.outcome, tp.OUTCOME_REFUSE)
                self.assertEqual(ev_ref.refusal_class, tp.REFUSAL_RULE)
                ref = ev_ref.refusal
                assert ref is not None
                self.assertEqual(ref["spans"], [[1, 2]])

    def test_encodings_bom_nfc_span_projection_and_exhaustion(self) -> None:
        budget = tp.Budget.for_max_input(1024)
        opts = tp.ReportOptions.default()
        opts.edit_map = 1

        with tp.Policy.compile(PROSE_UNRESTRICTED) as policy:
            # UTF-8 BOM + "e\u0301 @name" -> "\u00e9 @name", "@name" at [7, 12) -> Exact([3, 8)).
            utf8_bom_input = b"\xef\xbb\xbfe\xcc\x81 @name"
            with policy.evaluate(utf8_bom_input, budget, opts, encoding="utf-8") as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "\u00e9 @name")
                self.assertEqual(ev.report["consumed_signature"], [0, 3])
                proj_name = ev.project_span(7, 12, 1024)
                self.assertEqual(proj_name.kind, tp.PROJECTION_EXACT)
                self.assertEqual(proj_name.span, (3, 8))
                proj_bom = ev.project_span(0, 3, 1024)
                self.assertEqual(proj_bom.kind, tp.PROJECTION_DELETED_LEFT)
                self.assertEqual(proj_bom.offset, 0)
                proj_ambig = ev.project_span(3, 4, 1024)
                self.assertEqual(proj_ambig.kind, tp.PROJECTION_AMBIGUOUS)
                self.assertEqual(proj_ambig.span, (0, 2))
                proj_zero_work = ev.project_span(7, 12, 0)
                self.assertEqual(proj_zero_work.kind, tp.PROJECTION_UNAVAILABLE)
                with self.assertRaises(tp.TextPolicyError):
                    ev.project_span(5, 3, 1024)

            # UTF-16LE BOM + "e\u0301 @name"
            utf16le = "e\u0301 @name".encode("utf-16-le")
            with policy.evaluate(b"\xff\xfe" + utf16le, budget, opts, encoding="utf-16-le") as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "\u00e9 @name")
                self.assertEqual(ev.report["consumed_signature"], [0, 2])
                proj = ev.project_span(8, 18, 1024)
                self.assertEqual(proj.kind, tp.PROJECTION_EXACT)
                self.assertEqual(proj.span, (3, 8))

            # UTF-16BE BOM + "e\u0301 @name"
            utf16be = "e\u0301 @name".encode("utf-16-be")
            with policy.evaluate(b"\xfe\xff" + utf16be, budget, opts, encoding="utf-16-be") as ev:
                self.assertEqual(ev.outcome, tp.OUTCOME_PASS)
                self.assertEqual(ev.accepted, "\u00e9 @name")
                self.assertEqual(ev.report["consumed_signature"], [0, 2])
                proj = ev.project_span(8, 18, 1024)
                self.assertEqual(proj.kind, tp.PROJECTION_EXACT)
                self.assertEqual(proj.span, (3, 8))

            # Exhaustion -> Incomplete, .accepted rejected.
            zero_budget = tp.Budget()
            with policy.evaluate("hello", zero_budget) as ev_inc:
                self.assertEqual(ev_inc.outcome, tp.OUTCOME_INCOMPLETE)
                self.assertEqual(ev_inc.exhaustion, tp.EXHAUSTION_INPUT_BYTES)
                self.assertIsNone(ev_inc.refusal)
                with self.assertRaises(tp.TextPolicyError) as acc_err:
                    _ = ev_inc.accepted
                self.assertEqual(acc_err.exception.status, tp.STATUS_UNSUPPORTED)

    def test_semantic_core_1_vector_parity(self) -> None:
        doc = json.loads(VECTORS_PATH.read_text(encoding="utf-8"))
        self.assertEqual(doc["schema"], 1)
        self.assertEqual(doc["semantics"], "core@1")
        vectors = doc["vectors"]
        self.assertGreaterEqual(len(vectors), 44)

        budget = tp.Budget.for_max_input(65_536)
        opts = tp.ReportOptions.default()
        opts.counts = 1
        opts.findings = 64
        opts.observations = 64
        opts.refused_candidate = 1
        opts.edit_map = 1

        proj_kind_map = {
            "exact": tp.PROJECTION_EXACT,
            "ambiguous": tp.PROJECTION_AMBIGUOUS,
            "deleted_left": tp.PROJECTION_DELETED_LEFT,
            "deleted_right": tp.PROJECTION_DELETED_RIGHT,
            "unavailable": tp.PROJECTION_UNAVAILABLE,
        }

        for vec in vectors:
            vid = vec["id"]
            inp = vec["input"]
            exp = vec["expected"]

            with self.subTest(vector=vid):
                with tp.Policy.compile(vec["policy"]) as policy:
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

                    with policy.evaluate(raw_input, budget, opts, encoding=encoding) as ev:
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

                            for idx, p in enumerate(exp.get("edit_map_projections", [])):
                                start, end = p["original"]
                                proj = ev.project_span(start, end, 1024)
                                exp_p = p["expected"]
                                self.assertEqual(
                                    proj.kind,
                                    proj_kind_map[exp_p["kind"]],
                                    f"{vid}.proj[{idx}]",
                                )
                                if exp_p["kind"] == "exact":
                                    self.assertEqual(list(proj.span or ()), exp_p["span"])
                                elif exp_p["kind"] == "ambiguous":
                                    self.assertEqual(list(proj.span or ()), exp_p["covering"])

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
                        with policy.evaluate(inp["text"], budget, opts) as ev_str:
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


if __name__ == "__main__":
    unittest.main()
