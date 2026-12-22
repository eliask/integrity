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


class Evidence(unittest.TestCase):
    """The saved evidence, and ways to judge a changed copy of it."""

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



class Saved(Evidence):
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
        with tempfile.TemporaryDirectory() as scratch:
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


class ReviewFindings(Evidence):
    """Each test makes one observation contradict another, or malformed, in a way an
    independent review found the checker accepted."""

    def verdict(self, key, change=None, header=None):
        attempts = self.changed(key, change) if change else None
        return self.judge(header=header, attempts=attempts)[key]["verdict"]

    def take(self, key, source, fields):
        """Copy the named observations of the source attempt into the attempt."""
        donor = copy.deepcopy(self.attempts[source])
        return lambda row: row.update({field: donor[field] for field in fields})

    # 1. Observations bound to the value they observed.
    def test_1_a_browser_observation_of_another_value_is_invalid(self):
        # The repair folds the no-break space and the quantity splits; the donor keeps it and the
        # quantity holds. Taken alone, the donor's lines would turn the fail into a pass.
        key = ("quantity-no-break-space", "narrow-prose", "prose-repair-typography")
        donor = ("quantity-no-break-space", "narrow-prose", "prose")
        self.assertEqual(self.verdict(key), "fail")
        self.assertEqual(self.verdict(donor), "pass")
        self.assertNotEqual(self.attempts[key]["run"]["output"], self.attempts[donor]["run"]["output"])
        self.assertEqual(self.verdict(key, self.take(key, donor, ["chromium"])), "invalid")

    def test_1_parser_and_browser_observations_of_another_value_are_invalid(self):
        key = ("markdown-two-space-break", "markdown", "prose")
        swap = self.take(key, ("markdown-two-space-break", "markdown", "pass-through"),
                         ["markdown-it-py", "pandoc", "chromium"])
        self.assertEqual(self.verdict(key, swap), "invalid")

    def test_1_a_label_observation_of_another_value_is_invalid(self):
        key = ("length-decomposed-name", "maxlength-server", "lf")
        swap = self.take(key, ("length-composed-name", "maxlength-server", "lf"), ["chromium"])
        self.assertEqual(self.verdict(key, swap), "invalid")

    # 2. A browser refusal only for an empty field.
    def test_2_a_browser_refusal_of_a_nonempty_field_is_invalid(self):
        key = ("length-long-name", "maxlength-server", "pass-through")
        for form in ({"submitted": False, "value_missing": True},
                     {"input": "Alexander", "maxlength": 5, "submitted": False, "value_missing": True}):
            def refused(row):
                row.clear()
                row.update(case=key[0], context=key[1], component=key[2], form=form)
            judged = self.judge(attempts=self.changed(key, refused))[key]
            self.assertEqual(judged["verdict"], "invalid")
        self.assertIn("not empty", judged["why"])

    def test_2_a_browser_refusal_of_a_nonempty_component_output_is_invalid(self):
        key = ("length-emoji-name", "maxlength-client", "label-max-5-graphemes")
        def refused(row):
            row["form"] = {"input": row["run"]["output"], "maxlength": 5, "submitted": False, "value_missing": True}
            for field in ("resave", "chromium"):
                row.pop(field, None)
        self.assertEqual(self.verdict(key, refused), "invalid")

    # 3. What the browser sent, recomputed from what was pasted.
    def test_3_an_uncut_value_from_a_maxlength_field_is_invalid(self):
        key = ("length-decomposed-name", "maxlength-server", "pass-through")
        whole = "Rene\u0301e"
        def uncut(row):
            row["form"] = {"input": whole, "maxlength": 5, "submitted": True, "value": whole}
            row["run"] = {"outcome": "pass", "output": whole}
            row["resave"] = {"outcome": "pass", "output": whole}
            row["chromium"] = {"input": whole, "lines": [whole], "ink": True, "accessible_name": whole,
                               "role": "link", "ignored": False}
        self.assertEqual(self.verdict(key, uncut), "invalid")

    def test_3_an_uncut_value_after_a_client_check_is_invalid(self):
        key = ("length-decomposed-name", "maxlength-client", "lf")
        whole = "Rene\u0301e"
        def uncut(row):
            row["form"] = {"input": whole, "maxlength": 5, "submitted": True, "value": whole}
            row["resave"] = {"outcome": "pass", "output": whole}
            row["chromium"] = {"input": whole, "lines": [whole], "ink": True, "accessible_name": whole,
                               "role": "link", "ignored": False}
        self.assertEqual(self.verdict(key, uncut), "invalid")

    def test_3_a_sent_field_without_its_value_is_invalid(self):
        key = ("name-ordinary", "label-form", "pass-through")
        self.assertEqual(self.verdict(key, lambda row: row.update(form={"submitted": True})), "invalid")
        sent = {"input": "Ada Lovelace", "maxlength": None, "submitted": True}
        judged = self.judge(attempts=self.changed(key, lambda row: row.update(form=sent)))[key]
        self.assertEqual(judged["verdict"], "invalid")
        self.assertIn("sent something other", judged["why"])

    # 4. A known-bad component must deliver something the case rejects.
    def test_4_a_known_bad_failing_only_on_resave_does_not_discriminate(self):
        key = ("markdown-two-space-break", "markdown", "strip-line-end-spaces")
        good = ("markdown-two-space-break", "markdown", "pass-through")
        def right_delivery(row):
            self.take(key, good, ["run", "markdown-it-py", "pandoc", "chromium"])(row)
            row["resave"] = {"outcome": "pass", "output": "changed"}
        judged = self.judge(attempts=self.changed(key, right_delivery))
        self.assertEqual(judged[key]["verdict"], "fail")
        with self.assertRaisesRegex(check.SuiteError, "does not discriminate"):
            check.check_witnesses(self.experiments, judged)

    # 5. The resave must run the pinned policy too.
    def test_5_a_resave_under_another_policy_is_invalid(self):
        key = ("length-decomposed-name", "maxlength-client", "label")
        self.assertEqual(self.verdict(key, lambda row: row["resave"].update(policy="tp1:other")), "invalid")
        self.assertEqual(self.verdict(key, lambda row: row["resave"].pop("policy")), "invalid")

    # 6. Duplicate observations are refused, not resolved.
    def test_6_a_width_observed_twice_is_invalid(self):
        key = ("markdown-two-space-break", "markdown", "pass-through")
        extra = {"width": 600, "overflow": False, "lines": ["first second"]}
        self.assertEqual(self.verdict(key, lambda row: row["chromium"]["layouts"].append(extra)), "invalid")

    def test_6_a_duplicate_key_in_an_attempt_is_refused(self):
        lines = (check.SUITE / self.suite["evidence"]).read_text(encoding="utf-8").splitlines(keepends=True)
        row = lines[-1]
        doubled = row.replace('"run": ', '"run": {"outcome": "pass", "output": "wrong"}, "run": ', 1)
        self.assertNotEqual(doubled, row)
        with tempfile.TemporaryDirectory() as scratch:
            path = Path(scratch) / "run.jsonl"
            path.write_text("".join(lines[:-1] + [doubled]), encoding="utf-8")
            with self.assertRaisesRegex(check.SuiteError, "duplicate key"):
                check.read_evidence(path, self.keys)

    # 7. An announced name needs a link that assistive technology does not ignore.
    def test_7_an_ignored_or_unlinked_name_is_not_announced(self):
        key = ("name-ordinary", "label-api", "label")
        self.assertEqual(self.verdict(key, lambda row: row["chromium"].update(ignored=True)), "fail")
        self.assertEqual(self.verdict(key, lambda row: row["chromium"].update(role="generic")), "fail")

    # 8. Words kept together share one line.
    def test_8_tokens_on_different_lines_are_split(self):
        ctx = {"widths": [80]}
        chromium = {"layouts": [{"width": 80, "overflow": False, "lines": ["Total 10", "000 EUR"]}]}
        self.assertEqual(check.split_widths(ctx, chromium, ["10", "000"]), [80])

    # 9. The evidence names a clean, committed build of the inspector and the baselines' Python.
    def test_9_evidence_without_a_clean_committed_build_is_invalid(self):
        key = ("markdown-two-space-break", "markdown", "prose-keep-line-end")
        for change in (lambda header: header.pop("components"),
                       lambda header: header["components"]["text-inspect"].update(uncommitted_changes=True),
                       lambda header: header["components"]["text-inspect"].update(text_policy_tree="0" * 40)):
            header = copy.deepcopy(self.header)
            change(header)
            self.assertEqual(self.verdict(key, header=header), "invalid")
        header = copy.deepcopy(self.header)
        header["components"].pop("python")
        self.assertEqual(self.verdict(("markdown-two-space-break", "markdown", "nfc"), header=header), "invalid")

    # 10. Observations have exact types.
    def test_10_values_that_only_look_true_are_invalid(self):
        key = ("name-ordinary", "label-form", "pass-through")
        self.assertEqual(self.verdict(key, lambda row: row["form"].update(submitted="yes")), "invalid")
        for change in (lambda chromium: chromium.update(dejavu_sans_loaded="false"),
                       lambda chromium: chromium.update(ink_check={"letter": 1, "empty": 0})):
            header = copy.deepcopy(self.header)
            change(header["observers"]["chromium"])
            self.assertEqual(self.verdict(key, header=header), "invalid")


class Cases(unittest.TestCase):
    """Case files are checked before any evidence is read."""

    def edited(self, name, old, new):
        """A copy of the suite with one case file changed. Only contents are copied, so the copy
        is writable even when the checkout is not."""
        scratch = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, scratch)
        (scratch / "cases").mkdir()
        for source in [check.SUITE / "suite.toml", *(check.SUITE / "cases").glob("*.toml")]:
            target = scratch / source.relative_to(check.SUITE)
            target.write_bytes(source.read_bytes())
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

    def test_8_an_empty_expectation_is_refused(self):
        scratch = self.edited("nonbreaking-characters.toml", 'expect.together = ["10 000"]', "expect.together = []")
        with self.assertRaisesRegex(check.SuiteError, "nonempty"):
            check.load_suite(scratch)

    def test_each_destination_needs_an_ordinary_case(self):
        scratch = self.edited("markdown-line-breaks.toml", 'id = "plain-lines"\nrole = "ordinary"',
                              'id = "plain-lines"\nrole = "neighbour"')
        with self.assertRaisesRegex(check.SuiteError, "needs an ordinary case"):
            check.load_suite(scratch)


if __name__ == "__main__":
    unittest.main()
