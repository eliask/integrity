"""Tests that the destination checker fails closed: a missing, unpinned or contradictory
observation never becomes a pass, an incomplete run is refused, and a case that cannot fail
is refused.

Usage: uv run --offline --no-project python -I destinations/tests/test_check.py -v
"""

import copy
import importlib.util
import shutil
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("destination_check", ROOT / "destinations/check.py")
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


class Saved(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.suite, cls.experiments = check.load_suite()
        cls.keys = check.plan(cls.suite, cls.experiments)
        cls.header, cls.attempts = check.read_evidence(check.SUITE / cls.suite["evidence"], cls.keys)

    def judge(self, header=None, attempts=None):
        judged, _ = check.judge(self.suite, self.experiments, header or self.header, attempts or self.attempts)
        return judged

    def changed(self, key, change):
        attempts = copy.deepcopy(self.attempts)
        change(attempts[key])
        return attempts

    def test_saved_evidence_is_complete_and_every_case_discriminates(self):
        judged = self.judge()
        check.check_witnesses(self.experiments, judged)
        self.assertNotIn("invalid", {result["verdict"] for result in judged.values()})
        self.assertNotIn("inconclusive", {result["verdict"] for result in judged.values()})

    def test_a_missing_browser_observation_is_inconclusive(self):
        key = ("markdown-two-space-break", "markdown", "pass-through")
        self.assertEqual(self.judge()[key]["verdict"], "pass")
        judged = self.judge(attempts=self.changed(key, lambda row: row.pop("chromium")))
        self.assertEqual(judged[key]["verdict"], "inconclusive")

    def test_a_missing_column_width_is_inconclusive(self):
        key = ("quantity-no-break-space", "narrow-prose", "pass-through")
        self.assertEqual(self.judge()[key]["verdict"], "pass")
        judged = self.judge(attempts=self.changed(key, lambda row: row["chromium"]["layouts"].pop(3)))
        self.assertEqual(judged[key]["verdict"], "inconclusive")

    def test_a_missing_resave_is_inconclusive(self):
        key = ("name-ordinary", "label-api", "label")
        judged = self.judge(attempts=self.changed(key, lambda row: row.pop("resave")))
        self.assertEqual(judged[key]["verdict"], "inconclusive")

    def test_parsers_that_disagree_give_no_verdict(self):
        key = ("markdown-soft-break", "markdown", "pass-through")
        expected = self.attempts[key]["markdown-it-py"]["structure"]
        judged = self.judge(attempts=self.changed(key, lambda row: row["pandoc"].update(structure=["paragraph(\"x\")"])))
        self.assertEqual(judged[key]["verdict"], "inconclusive")
        self.assertEqual(self.attempts[key]["markdown-it-py"]["structure"], expected)

    def test_a_missing_form_observation_is_inconclusive(self):
        key = ("name-empty", "label-form", "label")
        self.assertEqual(self.judge()[key]["verdict"], "refused")
        judged = self.judge(attempts=self.changed(key, lambda row: row.pop("form")))
        self.assertEqual(judged[key]["verdict"], "inconclusive")

    def test_a_client_check_without_the_field_it_filled_is_inconclusive(self):
        key = ("length-decomposed-name", "maxlength-client", "label-max-5-utf16")
        self.assertEqual(self.judge()[key]["verdict"], "pass")
        judged = self.judge(attempts=self.changed(key, lambda row: row.pop("form")))
        self.assertEqual(judged[key]["verdict"], "inconclusive")

    def test_a_crashed_component_is_inconclusive(self):
        key = ("name-ordinary", "label-api", "label")
        judged = self.judge(attempts=self.changed(key, lambda row: row.update(run={"outcome": "error", "exit": 101})))
        self.assertEqual(judged[key]["verdict"], "inconclusive")

    def test_an_unpinned_observer_makes_its_contexts_invalid(self):
        header = copy.deepcopy(self.header)
        header["observers"]["pandoc"]["version"] = "3.1.3"
        judged = self.judge(header=header)
        self.assertEqual(judged[("markdown-soft-break", "markdown", "prose")]["verdict"], "invalid")
        self.assertEqual(judged[("plain-lines", "plain", "prose")]["verdict"], "pass")

    def test_a_failed_ink_check_makes_every_browser_result_invalid(self):
        header = copy.deepcopy(self.header)
        header["observers"]["chromium"]["ink_check"] = {"letter": True, "empty": True}
        judged = self.judge(header=header)
        self.assertEqual({result["verdict"] for result in judged.values()}, {"invalid"})

    def test_a_different_or_unreported_policy_is_invalid(self):
        key = ("markdown-two-space-break", "markdown", "prose")
        judged = self.judge(attempts=self.changed(key, lambda row: row["run"].update(policy="tp1:other")))
        self.assertEqual(judged[key]["verdict"], "invalid")
        judged = self.judge(attempts=self.changed(key, lambda row: row["run"].pop("policy")))
        self.assertEqual(judged[key]["verdict"], "invalid")

    def test_a_case_that_its_broken_component_passes_is_refused(self):
        key = ("markdown-two-space-break", "markdown", "strip-line-end-spaces")
        good = self.attempts[("markdown-two-space-break", "markdown", "pass-through")]
        attempts = self.changed(key, lambda row: row.update(copy.deepcopy({k: good[k] for k in ("run", "resave", "markdown-it-py", "pandoc", "chromium")})))
        with self.assertRaisesRegex(check.SuiteError, "does not discriminate"):
            check.check_witnesses(self.experiments, self.judge(attempts=attempts))

    def test_missing_and_duplicate_attempts_are_refused(self):
        lines = (check.SUITE / self.suite["evidence"]).read_text(encoding="utf-8").splitlines(keepends=True)
        with tempfile.TemporaryDirectory(dir=ROOT / "target") as scratch:
            path = Path(scratch) / "run.jsonl"
            path.write_text("".join(lines[:-1]), encoding="utf-8")
            with self.assertRaisesRegex(check.SuiteError, "missing"):
                check.read_evidence(path, self.keys)
            path.write_text("".join(lines + lines[-1:]), encoding="utf-8")
            with self.assertRaisesRegex(check.SuiteError, "duplicate"):
                check.read_evidence(path, self.keys)
            path.write_text("", encoding="utf-8")
            with self.assertRaisesRegex(check.SuiteError, "empty"):
                check.read_evidence(path, self.keys)

    def test_the_page_tables_are_regenerated_from_the_evidence(self):
        judged, problems = check.judge(self.suite, self.experiments, self.header, self.attempts)
        tables, replace = check.tables(self.suite, self.experiments, self.header, self.attempts, judged, problems)
        page = (check.SUITE / "README.md").read_text(encoding="utf-8")
        self.assertEqual(replace("README.md", page, tables), page)
        edited = page.replace("**Fail**: `first second`", "**Pass**: `first second`", 1)
        self.assertNotEqual(edited, page)
        self.assertEqual(replace("README.md", edited, tables), page)


class Cases(unittest.TestCase):
    """Case files are checked before any evidence is read."""

    def edited(self, name, old, new):
        scratch = Path(tempfile.mkdtemp(dir=ROOT / "target"))
        self.addCleanup(shutil.rmtree, scratch)
        shutil.copy(check.SUITE / "suite.toml", scratch)
        shutil.copytree(check.SUITE / "cases", scratch / "cases")
        path = scratch / "cases" / name
        text = path.read_text(encoding="ascii")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8")
        return scratch

    def test_a_case_that_names_a_rule_is_refused(self):
        scratch = self.edited("markdown-line-breaks.toml", "the CommonMark spelling of a line break",
                              "which line-end-whitespace@1 trims")
        with self.assertRaisesRegex(check.SuiteError, "names no rule"):
            check.load_suite(scratch)

    def test_an_expectation_without_a_source_is_refused(self):
        scratch = self.edited("required-names.toml", 'for = "name"\nsource = "Accessible Name',
                              'for = "withheld"\nsource = "Accessible Name')
        with self.assertRaisesRegex(check.SuiteError, "citation for 'withheld'|no source"):
            check.load_suite(scratch)

    def test_a_raw_invisible_character_is_refused(self):
        scratch = self.edited("required-names.toml", 'source = "\\u00A0"', 'source = "\u00a0"')
        with self.assertRaisesRegex(check.SuiteError, "outside ASCII"):
            check.load_suite(scratch)

    def test_a_known_bad_component_must_not_be_the_subject(self):
        scratch = self.edited("markdown-line-breaks.toml",
                              'known_bad = { component = "strip-line-end-spaces"', 'known_bad = { component = "prose"')
        with self.assertRaisesRegex(check.SuiteError, "known-bad component"):
            check.load_suite(scratch)

    def test_each_destination_needs_an_ordinary_case(self):
        scratch = self.edited("markdown-line-breaks.toml", 'id = "plain-lines"\nrole = "ordinary"',
                              'id = "plain-lines"\nrole = "neighbour"')
        with self.assertRaisesRegex(check.SuiteError, "needs an ordinary case"):
            check.load_suite(scratch)


if __name__ == "__main__":
    unittest.main()
