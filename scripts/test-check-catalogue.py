"""Regression tests for the catalogue's test references."""

import importlib.util
import json
from pathlib import Path
import unittest
from unittest.mock import patch


script = Path(__file__).with_name("check-catalogue.py")
spec = importlib.util.spec_from_file_location("check_catalogue", script)
catalogue = importlib.util.module_from_spec(spec)
with patch("sys.dont_write_bytecode", True):
    spec.loader.exec_module(catalogue)


class TestReferences(unittest.TestCase):
    def test_passing_rust_tests_are_tied_to_the_cargo_suite_and_module(self):
        core_rules = catalogue.ROOT / "text-policy/tests/core_rules.rs"
        crate = catalogue.ROOT / "text-policy/src/lib.rs"
        other = catalogue.ROOT / "bounded-unicode/src/lib.rs"

        def artifact(path, executable):
            return json.dumps({
                "reason": "compiler-artifact",
                "profile": {"test": True},
                "target": {"src_path": str(path)},
                "executable": executable,
            })

        results = "\n".join([
            artifact(other, "target/debug/deps/bounded_unicode-abc"),
            artifact(crate, "target/debug/deps/text_policy-def"),
            artifact(core_rules, "target/debug/deps/core_rules-ghi"),
            "     Running unittests src/lib.rs (target/debug/deps/bounded_unicode-abc)",
            "test finding_amplification_refuses_malformed_bytes_and_caps_retained_findings ... ok",
            "     Running unittests src/lib.rs (target/debug/deps/text_policy-def)",
            "test another::finding_amplification_refuses_malformed_bytes_and_caps_retained_findings ... ok",
            "     Running tests/core_rules.rs (target/debug/deps/core_rules-ghi)",
            "test scalar_rules_report_distinct_findings ... ok",
        ])
        passed = catalogue.passing_tests(results)
        with self.assertRaisesRegex(ValueError, "did not run and pass"):
            catalogue.test_link({
                "test": "text-policy/tests/core_rules.rs::finding_amplification_refuses_malformed_bytes_and_caps_retained_findings",
                "bytes": r"\xFF",
            }, passed)
        catalogue.test_link({
            "test": "text-policy/tests/core_rules.rs::scalar_rules_report_distinct_findings",
            "rule": "private-use@1",
        }, passed)

    def test_expectations_are_scoped_to_uncommented_rust_test_bodies(self):
        source = catalogue.ROOT / "text-policy/tests/core_rules.rs"
        fixture = r'''
#[test]
fn earlier() {
    assert_eq!("}", "}");
    // RuleId::PRIVATE_USE_V1
    /* outer /* nested */ RuleId::PRIVATE_USE_V1 */
}
#[test]
fn later() {
    assert_eq!(rule, RuleId::PRIVATE_USE_V1);
}
'''
        with patch.object(Path, "read_text", return_value=fixture):
            tests = catalogue.rust_tests.__wrapped__(source)
        self.assertFalse(catalogue.has_expectation("rule", "private-use@1", tests["earlier"][0][1]))
        self.assertTrue(catalogue.has_expectation("rule", "private-use@1", tests["later"][0][1]))
        with self.assertRaisesRegex(ValueError, "invalid test expectation"):
            catalogue.has_expectation("rule", "private-use@99", tests["later"][0][1])

    def test_passing_python_results_require_the_cited_method(self):
        script = "scripts/test-recipient-bound-broker.py"
        method = "BrokerTests.test_mode_change_at_every_split"
        result = "test_mode_change_at_every_split (__main__.BrokerTests.test_mode_change_at_every_split) ... ok"
        test = {"test": f"{script}::{method}", "bytes": r"\x1B"}
        passed = catalogue.passing_tests(f"== scripts/test-check-paste-tables.py ==\n{result}")
        with self.assertRaisesRegex(ValueError, "did not run and pass"):
            catalogue.test_link(test, passed)
        passed = catalogue.passing_tests(f"== {script} ==\n{result}")
        catalogue.test_link(test, passed)
        with self.assertRaisesRegex(ValueError, "must name"):
            catalogue.test_link({**test, "test": script}, passed)
        with self.assertRaisesRegex(ValueError, "body does not contain"):
            catalogue.test_link({
                **test, "test": f"{script}::BrokerTests.test_empty_paste_does_not_touch_the_terminal",
            }, None)

    def test_statuses_require_the_corresponding_evidence(self):
        row = dict.fromkeys(catalogue.FIELDS, "word") | {"incidents": []}
        with self.assertRaisesRegex(ValueError, "unknown handling status"):
            catalogue.render_row(row, {}, None)
        with self.assertRaisesRegex(ValueError, "require tests"):
            catalogue.render_row({**row, "status": "gate-tested"}, {}, None)
        catalogue.render_row({**row, "status": "unsupported"}, {}, None)

    def test_evidence_only_reproducer_links_to_recorded_repository_evidence(self):
        row = dict.fromkeys(catalogue.FIELDS, "word") | {"incidents": [], "status": "evidence-only"}
        link = "[Trial results](../paste/evidence/2026-12-14-conformance.md#routes)"
        with self.assertRaisesRegex(ValueError, "require a reproducer link"):
            catalogue.render_row(row, {}, None)
        for invalid in [
            "Trial results",
            "[Trial results](https://example.com/results)",
            "[Readme](../README.md)",
            "[Readme](../paste/evidence/../../README.md)",
            "[Missing results](../paste/evidence/missing.md)",
            f"{link} See also [Readme](../README.md).",
        ]:
            with self.subTest(reproducer=invalid), self.assertRaisesRegex(ValueError, "require a reproducer link"):
                catalogue.render_row({**row, "reproducer": invalid}, {}, None)
        self.assertIn(link, catalogue.render_row({**row, "reproducer": link}, {}, None))

    def test_result_returning_rust_tests_and_versioned_rule_ids_are_recognized(self):
        source = catalogue.ROOT / "text-policy/tests/properties.rs"
        fixture = r'''
#[test]
fn commented_only() -> TestResult {
    // RuleId::PRIVATE_USE_V1
    /* outer /* nested */ PolicyMatcher::Repertoire */
    Ok(())
}
#[test]
fn with_result() -> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(rule, RuleId::PRIVATE_USE_V1);
    Ok(())
}
#[test]
fn with_multiline_result()
-> Result<(), Box<dyn std::error::Error>> {
    assert_eq!(matcher, PolicyMatcher::Repertoire);
    Ok(())
}
'''
        with patch.object(Path, "read_text", return_value=fixture):
            tests = catalogue.rust_tests.__wrapped__(source)
        self.assertFalse(catalogue.has_expectation("rule", "private-use@1", tests["commented_only"][0][1]))
        self.assertFalse(catalogue.has_expectation("rule", "repertoire@1", tests["commented_only"][0][1]))
        self.assertTrue(catalogue.has_expectation("rule", "private-use@1", tests["with_result"][0][1]))
        self.assertTrue(catalogue.has_expectation("rule", "repertoire@1", tests["with_multiline_result"][0][1]))
        for unknown in ["private-use@99", "repertoire@99", "nonexistent@1"]:
            with self.assertRaisesRegex(ValueError, "invalid test expectation"):
                catalogue.has_expectation("rule", unknown, tests["with_result"][0][1])

        broken_ids = '''
impl RuleId {
    pub const PRIVATE_USE_V1: Self = Self(RuleIdInner::PrivateUseV1);
    pub const UNASSIGNED_V1: Self = Self(RuleIdInner::UnassignedV1);
    pub const ALL: &'static [Self] = &[Self::PRIVATE_USE_V1, Self::UNASSIGNED_V1];
    pub const fn descriptor(&self) -> &'static RuleDescriptor {
        match self.0 {
            RuleIdInner::PrivateUseV1 => &RuleDescriptor { id: "private-use@1", matcher_priority: 8, repair_priority: None, impact: None },
        }
    }
}
'''
        with self.assertRaisesRegex(ValueError, "do not match|missing RuleDescriptor"):
            catalogue.parse_rule_id_constants(broken_ids)

    def test_handling_does_not_nest_backticks_around_policy_ids(self):
        row = dict.fromkeys(catalogue.FIELDS, "word") | {
            "incidents": [],
            "status": "unsupported",
            "handling": "Run `text-inspect --policy source@1 FILE` or reject bidi-controls@1.",
        }
        rendered = catalogue.render_row(row, {}, None)
        self.assertIn("`text-inspect --policy source@1 FILE`", rendered)
        self.assertIn("`bidi-controls@1`", rendered)
        self.assertNotIn("`source@1`", rendered)

    def test_duplicate_test_links_are_deduplicated_after_checking_expectations(self):
        row = dict.fromkeys(catalogue.FIELDS, "word") | {
            "incidents": [],
            "status": "gate-tested",
            "tests": [
                {
                    "test": "text-policy/tests/core_rules.rs::copy_paste_repairs_are_opt_in_and_keep_original_ranges",
                    "rule": "paste-debris@1",
                    "scalar": "U+2060",
                },
                {
                    "test": "text-policy/tests/core_rules.rs::copy_paste_repairs_are_opt_in_and_keep_original_ranges",
                    "rule": "soft-hyphens@1",
                    "scalar": "U+00AD",
                },
            ],
        }
        rendered = catalogue.render_row(row, {}, None)
        self.assertEqual(rendered.count("copy_<wbr>paste_<wbr>repairs"), 1)
        row["tests"].append({
            "test": "text-policy/tests/core_rules.rs::copy_paste_repairs_are_opt_in_and_keep_original_ranges",
            "rule": "nonexistent@1",
        })
        with self.assertRaisesRegex(ValueError, "invalid test expectation"):
            catalogue.render_row(row, {}, None)

    def test_verify_cli_checks_catches_claims_that_contradict_text_inspect(self):
        binary = catalogue.default_text_inspect()
        if binary is None:
            self.skipTest("text-inspect binary not built")
        good = {
            "classes": [{
                "family": "Contextual invisibles",
                "class": "Bidi controls",
                "checks": [
                    {
                        "args": ["--policy", "source@1"],
                        "input": r"a\u{200F}b",
                        "outcome": "refuse",
                        "rule": "direction-marks@1",
                    },
                ],
            }],
        }
        catalogue.verify_cli_checks(good, binary)
        bad = {
            "classes": [{
                "family": "Contextual invisibles",
                "class": "Bidi controls",
                "checks": [
                    {
                        "args": ["--policy", "source@1"],
                        "input": r"a\u{200F}b",
                        "outcome": "pass",
                    },
                ],
            }],
        }
        with self.assertRaisesRegex(ValueError, "expected outcome='pass', got outcome='refuse'"):
            catalogue.verify_cli_checks(bad, binary)


if __name__ == "__main__":
    unittest.main()
