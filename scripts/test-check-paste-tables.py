"""Test paste tables and Markdown checks with uv run --offline --no-project python -I scripts/test-check-paste-tables.py."""

import io
import json
import os
import re
import runpy
import subprocess
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch


SCRIPTS = Path(__file__).resolve().parent
validator = SimpleNamespace(**runpy.run_path(str(SCRIPTS / "check-paste-tables.py")))
link_checker = SimpleNamespace(**runpy.run_path(str(SCRIPTS / "check-md-links.py")))
EVIDENCE = "[Trial record](../evidence/trials.md)"


class EvidenceTests(unittest.TestCase):
    def setUp(self):
        self.row = {
            "subject": "Bash",
            "revision": "5.3.9",
            "configuration": "at the prompt",
            "results": {"ran": {"ran": 0, "valid": 20}},
            "evidence": EVIDENCE,
        }
        self.table = {"rows": [self.row]}

    def comparison(self, *, sources=False):
        return validator.comparison(
            self.table, [("Shell", validator.subject_revision)], {"ran": "Later line ran"},
            sources=sources, render_results=validator.trial_results,
        )

    def test_trial_rates_require_integer_counts_within_the_valid_runs(self):
        for value in (
            "20/0", {"ran": 20, "valid": 0}, {"ran": 0, "valid": 0}, {"ran": -1, "valid": 20},
            {"ran": 21, "valid": 20}, {"ran": True, "valid": 20}, {"ran": 0, "valid": True},
            {"ran": 0.0, "valid": 20}, {"ran": 0, "valid": "20"}, {"ran": 0},
            {"ran": 0, "valid": 20, "missing": True},
        ):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, r"at the prompt\.ran"):
                self.row["results"]["ran"] = value
                self.comparison()
        self.row["results"]["ran"] = {"ran": 20, "valid": 20}
        self.assertIn(f"| Bash 5.3.9 | 20/20 {EVIDENCE} |", self.comparison())

    def test_guard_denominators_match_runs_per_case(self):
        results = {"runs": 20, "prompt": {"ran": 0, "valid": 20}, "cat": {"ran": 20, "valid": 20}}
        self.assertEqual(validator.guard_results(results, "guard"), {"runs": "20", "prompt": "0/20", "cat": "20/20"})
        results["cat"]["valid"] = 21
        with self.assertRaisesRegex(ValueError, r"guard\.cat\.valid must match the runs per case"):
            validator.guard_results(results, "guard")

    def test_measured_prose_renders_one_validated_rate_per_placeholder(self):
        trials = [{"ran": 0, "valid": 20}, {"ran": 2, "valid": 20}]
        self.assertEqual(validator.measured_prose({"text": "Bash {}, zsh {}", "trials": trials}, "timing"),
                         "Bash 0/20, zsh 2/20")
        for value in (
            "20/0 missing", {"text": "{}", "trials": trials}, {"text": "{}", "trials": []},
            {"text": "{} 20 / 0", "trials": trials[:1]},
            {"text": "Bash {}, zsh {}", "trials": [trials[0], {"ran": 3, "valid": 2}]},
        ):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "timing"):
                validator.measured_prose(value, "timing")

    def test_evidence_requires_links_at_every_scope(self):
        self.table["evidence"] = EVIDENCE
        self.assertIn(f"0/20 | {EVIDENCE}", self.comparison(sources=True))
        for value in ("missing", " ", "[Unclosed]", "[ ](trials.md)", "[Trial]()", 20, {},
                      {"ran": "missing"}, {"unknown": EVIDENCE}):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, "evidence"):
                self.row["evidence"] = value
                self.comparison()
        self.row["evidence"] = {"ran": EVIDENCE}
        self.assertIn(f"0/20 {EVIDENCE}", self.comparison())
        self.row.pop("evidence")
        self.assertTrue(self.comparison().endswith(EVIDENCE))
        with self.assertRaisesRegex(ValueError, "Markdown evidence links"):
            self.comparison(sources=True)
        self.table["evidence"] = "missing"
        with self.assertRaisesRegex(ValueError, "shared evidence"):
            self.comparison()
        self.table.pop("evidence")
        with self.assertRaisesRegex(ValueError, "needs evidence"):
            self.comparison()


class ShellTableTests(unittest.TestCase):
    def test_larger_paste_table_precedes_the_supporting_tables(self):
        tables = validator.shell_tables()
        names = ("timing-trials", "editor-settings", "signal-trials", "guard-trials")
        blocks = {
            name: f"<!-- BEGIN TABLE: {name} -->\n\n<!-- END TABLE: {name} -->\n"
            for name in names
        }
        rendered = validator.replace_tables("shells.md", "\n".join(blocks.values()), tables)
        self.assertIn(tables["timing-trials"], rendered)
        old_order = (*names[1:], names[0])
        with self.assertRaisesRegex(ValueError, "out-of-order table markers"):
            validator.replace_tables("shells.md", "\n".join(blocks[name] for name in old_order), tables)


class TerminalTableTests(unittest.TestCase):
    def test_signal_changes_distinguish_partial_filtering_from_empty_delivery(self):
        capture = {"terminal": "example", "action": "drop"}
        capture["delivered_hex"] = b"<c03></c03><c1c>\x1c</c1c><c1a>\x1a</c1a>".hex()
        partial = validator.signal_changes(capture)
        self.assertEqual(partial, ("Removed", "Passed through", "Passed through"))
        cell = ("example", "1.0", "drop", "on")
        self.assertEqual(validator.gesture_outcome({cell: {partial, None}}, cell),
                         "Ctrl+C removed, Ctrl+backslash and Ctrl+Z passed through")
        for delivered in (b"", b"".join(validator.FRAME)):
            capture["delivered_hex"] = delivered.hex()
            self.assertIsNone(validator.signal_changes(capture))
        self.assertEqual(validator.gesture_outcome({cell: {None}}, cell), "No text delivered")
        with self.assertRaisesRegex(ValueError, "Different delivered signal bytes"):
            validator.gesture_outcome({cell: {partial, ("Spaces",) * 3}}, cell)

    def test_conformance_rerun_replaces_a_full_cell_and_keeps_other_routes(self):
        def attempts(route, statuses):
            return [
                {"route": route, "case": "queue", "entry": "host", "shell": "bash",
                 "run": index, "status": status}
                for index, status in enumerate(statuses, 1)
            ]

        target = SCRIPTS.parent / "target"
        target.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=target) as scratch:
            original, retest = (Path(scratch) / name for name in ("original.jsonl", "retest.jsonl"))
            original.write_text("\n".join(map(json.dumps, attempts("herdr", ["invalid", "pass", "pass"])
                                               + attempts("tmux", ["pass", "fail", "pass"]))), encoding="utf-8")
            rerun = attempts("herdr", ["pass", "pass", "pass"])
            retest.write_text("\n".join(map(json.dumps, rerun)), encoding="utf-8")
            cells, _ = validator.matrix_rows([original], [retest])
            self.assertEqual(validator.matrix_outcome(cells["queue", "herdr"]), "Pass")
            self.assertEqual(validator.matrix_outcome(cells["queue", "tmux"]), "Fail (2/3 pass)")
            retest.write_text(json.dumps(rerun[0]), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "incomplete or duplicate attempts"):
                validator.matrix_rows([original], [retest])
            # A rerun file may hold routes of another table, which this table ignores.
            retest.write_text("\n".join(map(json.dumps, rerun + attempts("screen", ["fail"] * 3))), encoding="utf-8")
            cells, _ = validator.matrix_rows([original], [retest])
            self.assertNotIn(("queue", "screen"), cells)
            retest.write_text("\n".join(map(json.dumps, [dict(row, case="framing") for row in rerun])),
                              encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "a rerun of a cell the main run lacks"):
                validator.matrix_rows([original], [retest])
            # A rerun must cover the same entries and shells as the cell it replaces.
            retest.write_text("\n".join(map(json.dumps, [dict(row, shell="zsh") for row in rerun])),
                              encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "not the cell's"):
                validator.matrix_rows([original], [retest])
            # Two rerun files cannot replace one cell, and a listed rerun file must touch the table.
            retest.write_text("\n".join(map(json.dumps, rerun)), encoding="utf-8")
            second = Path(scratch) / "second.jsonl"
            second.write_text("\n".join(map(json.dumps, rerun)), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "already replaced"):
                validator.matrix_rows([original], [retest, second])
            second.write_text("\n".join(map(json.dumps, attempts("screen", ["pass"] * 3))), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "no cell of this table's routes"):
                validator.matrix_rows([original], [retest, second])

    def test_conformance_retries_after_a_host_stall_count_as_invalid_attempts(self):
        rows = [{"route": "zellij", "case": "timing-slow", "entry": "host", "shell": "-", "run": run, "status": status,
                 **({"retry": retry} if retry else {})}
                for run, retry, status in ((1, 0, "pass"), (2, 0, "invalid"), (2, 1, "invalid"), (2, 2, "pass"),
                                           (3, 0, "pass"))]
        target = SCRIPTS.parent / "target"
        target.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=target) as scratch:
            path = Path(scratch) / "run.jsonl"
            path.write_text("\n".join(map(json.dumps, rows)), encoding="utf-8")
            cells, _ = validator.matrix_rows([path])
            self.assertEqual(validator.matrix_outcome(cells["timing-slow", "zellij"]), "Pass, 2 invalid")
            for broken in ([*rows, {**rows[0], "retry": 1}],  # a retry after a pass
                           [*rows, rows[2]]):  # a duplicate retry
                path.write_text("\n".join(map(json.dumps, broken)), encoding="utf-8")
                with self.assertRaisesRegex(ValueError, "a retry that follows no invalid attempt"):
                    validator.matrix_rows([path])

    def test_shell_build_tables_count_one_dimension_per_build_and_show_every_attempt(self):
        def attempts(build, verdicts, **observed):
            return [{"case": "signals", "entry": "host-split", "shell": "bash", "shell_build": build, "run": run,
                     "status": "invalid" if verdict is None else "fail" if verdict == "violated" else "pass",
                     **({"verdicts": {"execution": verdict}} if verdict else {}), "observed": observed}
                    for run, verdict in enumerate(verdicts, 1)]

        rows = (attempts("release", ["conformant"] * 3, control="^C")
                + attempts("devel", ["violated", "violated", None], control="^C"))
        table = {"name": "t", "corner": "Later line ran, of valid attempts", "dimension": "execution",
                 "rows": [{"case": "signals", "entry": "host-split", "observed": {"control": "^C"}, "label": "^C"}],
                 "columns": [{"shell": "bash", "build": "release", "label": "5.3"},
                             {"shell": "bash", "build": "devel", "label": "devel"}]}
        rendered = validator.shell_build_table(table, rows)
        self.assertIn("| Later line ran, of valid attempts | 5.3 | devel |", rendered)
        self.assertIn("| ^C | 0/3 | 2/2, 1 invalid |", rendered)
        self.assertTrue(all(row.get("_shown") for row in rows))
        with self.assertRaisesRegex(ValueError, r"no attempts for \^C on devel"):
            validator.shell_build_table(table, rows[:3])
        with self.assertRaisesRegex(ValueError, r"attempts \[1, 2\]"):
            validator.shell_build_table(table, rows[:5])
        # A route table refuses rows with a shell build, so builds never pool in a route cell.
        target = SCRIPTS.parent / "target"
        target.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=target) as scratch:
            path = Path(scratch) / "run.jsonl"
            path.write_text("\n".join(json.dumps({**row, "route": "direct"}) for row in rows), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "has a shell build"):
                validator.matrix_rows([path])

    def test_summary_tables_render_the_saved_capture_and_trial_results(self):
        tables = validator.terminal_tables()
        terminals = tables["terminal-defaults"]
        self.assertEqual(len(terminals.splitlines()), 13)
        self.assertIn("Ghostty 1.3.0 (advisory and source, unmeasured)", terminals)
        self.assertIn("[Prompt, default visible symbols; **Paste anyway** keeps them][gui-terminals]", terminals)
        # A prompt protects only through what its default delivers, so each prompt cell names it.
        prompts = re.findall(r"\[(Prompt[^\]]*)\]", terminals)
        self.assertTrue(prompts)
        for cell in prompts:
            self.assertIn("default", cell)
        self.assertIn("Ctrl+C removed, Ctrl+backslash and Ctrl+Z passed through", terminals)


class ReportTests(unittest.TestCase):
    def test_empty_columns_are_omitted_but_sparse_columns_stay(self):
        rendered = validator.markdown_table(
            ["Component", "Empty", "Count", "Prior discussion"],
            [["Bash", "", "2", ""], ["zsh", " ", "1", EVIDENCE]],
            numeric=("Count",),
        )
        self.assertEqual(rendered.splitlines(), [
            "| Component | Count | Prior discussion |",
            "| --- | ---: | --- |",
            "| Bash | 2 |  |",
            f"| zsh | 1 | {EVIDENCE} |",
        ])

    def test_report_index_rejects_tables_outside_generated_section(self):
        page = ("# Reports\n\n"
                "<!-- BEGIN TABLE: report-index -->\n\nGenerated\n\n<!-- END TABLE: report-index -->\n")
        tables = {"report-index": "Generated"}
        for extra in ("| Item | Count |\n| --- | ---: |", "Item | Count\n--- | ---:"):
            with self.subTest(extra=extra), self.assertRaisesRegex(ValueError, "table outside a generated section"):
                validator.replace_tables("index.md", f"{page}\n{extra}\n", tables)
        fenced = f"{page}\n```markdown\n| Item | Count |\n| --- | ---: |\n```\n"
        self.assertEqual(validator.replace_tables("index.md", fenced, tables), fenced)


class FindingsTests(unittest.TestCase):
    def tables_for(self, change=None):
        data = validator.load("findings")
        if change:
            change(data)
        with patch.dict(validator.findings_data.__globals__, {"load": lambda name: data}):
            return validator.findings_tables()

    def test_each_finding_has_one_class_and_the_counts_add_up(self):
        tables, count = self.tables_for()
        data = validator.load("findings")
        self.assertEqual(count, len(data["findings"]))
        classes = {f["classification"] for f in data["findings"]}
        self.assertLessEqual(classes, set(validator.FINDING_CLASSES))
        rows = [line.split(" | ") for line in tables["layer-counts"].splitlines()[2:]]
        self.assertEqual(sum(int(row[2]) for row in rows), count)
        self.assertEqual(sum(int(cell) for row in rows for cell in row[3:6]) + sum(
            int(row[6].rstrip(" |")) for row in rows), count)

    def test_findings_reject_unknown_vocabulary_and_missing_evidence(self):
        cases = {
            "classification": lambda data: data["findings"][0].update(classification="bug"),
            "property": lambda data: data["findings"][0].update(property="speed"),
            "status": lambda data: data["findings"][0].update(status="fixed"),
            "needs evidence": lambda data: data["findings"][0].update(ev=[]),
            "does not exist": lambda data: data["findings"][0].update(ev=["Gone|paste/no-such-page.md"]),
            "in order": lambda data: data["findings"].reverse(),
            "unknown finding": lambda data: data["events"][0].update(finding="F-999"),
            "public url": lambda data: data["events"][0].update(url="", private=True) or data["events"][0].update(
                url="https://example.org/x"),
        }
        for message, change in cases.items():
            with self.subTest(message), self.assertRaisesRegex(ValueError, message):
                self.tables_for(change)

    def test_repro_rejects_each_required_failure(self):
        def bad(repro):
            return lambda data: data["findings"][0].update(repro=repro)

        with self.assertRaisesRegex(ValueError, r"F-001.*repro must be a nonempty array"):
            self.tables_for(lambda data: data["findings"][0].pop("repro"))

        cases = [
            ("empty", [], "nonempty array"),
            ("zero kinds", [{}], "exactly one of case, script or none"),
            ("several kinds", [{"case": "signals", "script": "paste/evidence/linux-man-pages/check.py",
                                "fails_on": "Bash 5.3.9"}], "exactly one of case, script or none"),
            ("unknown key", [{"case": "signals", "fails_on": "Bash 5.3.9", "note": "x"}], "unknown key"),
            ("unknown case", [{"case": "not-a-case", "fails_on": "Bash 5.3.9"}], "not in the conformance registry"),
            ("unknown entry", [{"case": "signals", "entry": "not-an-entry", "fails_on": "Bash 5.3.9"}],
             "has no entry"),
            ("unknown sample", [{"case": "om-canonical-overflow", "entry": "plain-pty", "sample": "4098",
                                 "fails_on": "Linux 6.18"}], "has no sample"),
            ("untracked script", [{"script": "paste/evidence/no-such-script.py", "fails_on": "Ghostscript 10.08.1"}],
             "not a git-tracked file"),
            ("missing fails_on", [{"case": "signals"}], "needs nonempty fails_on"),
            ("empty fails_on", [{"script": "paste/evidence/linux-man-pages/check.py", "fails_on": "  "}],
             "needs nonempty fails_on"),
            ("none with another reference", [
                {"none": "This reason is long enough to pass the length check."},
                {"case": "signals", "fails_on": "Bash 5.3.9"},
            ], "must be the only reference"),
            ("short none reason", [{"none": "too short"}], "at least 20 characters"),
            ("duplicate references", [
                {"case": "signals", "fails_on": "Bash 5.3.9"},
                {"case": "signals", "fails_on": "Bash 5.3.9"},
            ], "duplicate repro reference"),
        ]
        for label, repro, message in cases:
            with self.subTest(label), self.assertRaisesRegex(ValueError, rf"F-001.*{message}"):
                self.tables_for(bad(repro))

    def test_a_private_event_has_no_link_and_a_public_event_has_one(self):
        tables, _ = self.tables_for()
        for line in tables["timeline"].splitlines()[2:]:
            self.assertEqual("private correspondence" in line, "](" not in line.split(" | ")[1], line)


class MarkdownReferenceTests(unittest.TestCase):
    def check_references(self, markdown):
        problems = []
        link_checker.check_release_references(SCRIPTS.parent, "example.md", markdown.splitlines(), {}, problems)
        return problems

    def test_private_paths_are_rejected_in_prose_links_and_code(self):
        markdown = (
            "Use /home/alex/log.txt.\n"
            "[Log](file:///Users/alex/log.txt)\n"
            "```text\n"
            "cat /home/alex/log.txt\n"
            "```\n"
            "[Encoded](%2FUsers/alex/log.txt)\n"
            "Use ~/log.txt or [the fixture](data/log.txt).\n"
        )
        problems = []
        link_checker.check_private_paths("example.md", markdown.splitlines(), problems)
        self.assertEqual(problems, [f"example.md:{line}: private home directory path" for line in (1, 2, 4, 6)])

    def test_scans_tracked_and_untracked_text_with_an_exact_fixture_exception(self):
        root = SCRIPTS.parent
        git_dir = subprocess.check_output(
            ["git", "-C", str(root), "rev-parse", "--absolute-git-dir"], text=True,
        ).strip()
        target = root / "target"
        target.mkdir(exist_ok=True)
        tracked_log = "paste/evidence/zellij/results/run-writes.txt"
        fixture_path = "scripts/test-check-paste-tables.py"
        other_path = "paste/test-check-paste-tables.py"
        private_log = b"Build started\nOutput: /home/alex/build\n"
        with tempfile.TemporaryDirectory(dir=target) as scratch:
            repository = Path(scratch)
            for name, data in {
                ".gitignore": b"ignored.log\n",
                link_checker.DEMO: (root / link_checker.DEMO).read_bytes(),
                tracked_log: private_log,
                fixture_path: private_log,
                other_path: b"Output: %2FUsers/alex/build\n",
                "capture.txt": b"\x00" + private_log,
                "ignored.log": private_log,
            }.items():
                path = repository / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)

            with (
                patch.dict(os.environ, GIT_DIR=git_dir, GIT_WORK_TREE=scratch),
                patch.dict(link_checker.main.__globals__, root=repository),
                redirect_stdout(io.StringIO()) as stdout,
                redirect_stderr(io.StringIO()) as stderr,
            ):
                self.assertEqual(link_checker.main(), 1)

        self.assertEqual(stdout.getvalue().splitlines(), [
            f"{tracked_log}:2: private home directory path",
            f"{other_path}:1: private home directory path",
        ])
        self.assertEqual(stderr.getvalue(), "2 problem(s)\n")

    def test_only_tokens_resolving_to_local_commits_are_rejected(self):
        commit, short, tree = (
            subprocess.check_output(
                ["git", "-C", str(SCRIPTS.parent), "rev-parse", *arguments], text=True,
            ).strip()
            for arguments in (("HEAD",), ("--short", "HEAD"), ("HEAD^{tree}",))
        )
        self.assertEqual(self.check_references(
            f"[Commit](https://example.org/commit/{commit})\n"
            f"```text\n{short}\n```\n"
            f"`{tree}`, `{'0' * 40}`, `{short[:5]}`, `CVE-2019-17068` and `prefix{short}`\n"
        ), [f"example.md:1: {commit}: commit from this repository",
            f"example.md:3: {short}: commit from this repository"])


if __name__ == "__main__":
    unittest.main()
