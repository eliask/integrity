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
        profiles = catalogue.ROOT / "text-policy/tests/profiles.rs"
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
            artifact(profiles, "target/debug/deps/profiles-ghi"),
            "     Running unittests src/lib.rs (target/debug/deps/bounded_unicode-abc)",
            "test scan::malformed_source_prepays_findings_consolidation_at_any_retention_cap ... ok",
            "     Running unittests src/lib.rs (target/debug/deps/text_policy-def)",
            "test another::malformed_source_prepays_findings_consolidation_at_any_retention_cap ... ok",
            "     Running tests/profiles.rs (target/debug/deps/profiles-ghi)",
            "test scalar_rules_report_distinct_findings ... ok",
        ])
        passed = catalogue.passing_tests(results)
        with self.assertRaisesRegex(ValueError, "did not run and pass"):
            catalogue.test_link({
                "test": "text-policy/src/scan.rs::malformed_source_prepays_findings_consolidation_at_any_retention_cap",
                "bytes": r"\xFF",
            }, passed)
        catalogue.test_link({
            "test": "text-policy/tests/profiles.rs::scalar_rules_report_distinct_findings",
            "rule": "private-use@1",
        }, passed)

    def test_expectations_are_scoped_to_uncommented_rust_test_bodies(self):
        source = catalogue.ROOT / "text-policy/tests/profiles.rs"
        fixture = r'''
#[test]
fn earlier() {
    assert_eq!("}", "}");
    // Rule::PrivateUse
    /* outer /* nested */ Rule::PrivateUse */
}
#[test]
fn later() {
    assert_eq!(rule, Rule::PrivateUse);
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
        link = "[Trial results](../paste/evidence/2026-12-11-conformance.md#passes-by-route)"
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


if __name__ == "__main__":
    unittest.main()
