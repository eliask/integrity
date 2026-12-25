"""Test the Markdown table check with uv run --offline --no-project python -I scripts/test-check-md-tables.py."""

import runpy
import unittest
from pathlib import Path
from types import SimpleNamespace

checker = SimpleNamespace(**runpy.run_path(str(Path(__file__).resolve().parent / "check-md-tables.py")))


def flagged(markdown):
    return [number for number, _ in checker.problems(markdown)]


PROSE = (
    "| Class | Consequence | Configuration | Reproducer | Limits |\n| --- | --- | --- | --- | --- |\n"
    "| Starterless mark floods | NFC scans, orders and compares a large run. | With text-policy, rejecting or "
    "repairing `non-nfc@1` normalizes the run in working storage, checked against the storage cap. | "
    "Gate-tested: nfc_reject_and_repair_fit_a_long_combining_run in core_rules.rs | Normalization scratch "
    "grows up to the storage cap, and the worst-case suites check its growth. |\n"
)


class TableTests(unittest.TestCase):
    def test_short_values_pass(self):
        numbers = "| Case | Right | Wrong | Unknown |\n| --- | ---: | ---: | ---: |\n| Pass-through | 4 | 0 | 0 |\n"
        self.assertEqual(flagged(numbers), [])
        codes = "| Call | Raises |\n| --- | --- |\n| `tp.editions(lib_path=None)` | `TypeError` |\n"
        self.assertEqual(flagged(codes), [])

    def test_prose_cells_that_wrap_into_strips_fail(self):
        self.assertEqual(flagged("intro\n\n" + PROSE), [3])

    def test_a_long_first_column_beside_numbers_wraps_without_failing(self):
        label = "prose@1 replacing space and hyphen variants, deleting soft hyphens"
        table = f"| Case | Right | Wrong |\n| --- | ---: | ---: |\n| {label} | 2 | 3 |\n"
        self.assertEqual(flagged(table), [])

    def test_too_many_columns_run_off_the_page(self):
        row = " | ".join(["`Rene\\u{0301}e`"] * 12)
        table = f"| {row} |\n| {' | '.join(['---'] * 12)} |\n| {row} |\n"
        self.assertEqual(flagged(table), [1])

    def test_link_targets_do_not_count_and_a_header_wraps_at_words(self):
        link = "[a](../text-policy/docs/policies.md#a-very-long-anchor-name-that-readers-never-see-in-the-page)"
        table = f"| Histories violating reclamation of the queue | Link |\n| --- | --- |\n| 0/23 | {link} |\n"
        self.assertEqual(flagged(table), [])

    def test_tables_inside_code_fences_are_not_checked(self):
        self.assertEqual(flagged("```\n" + PROSE + "```\n"), [])


class CodeSpanTests(unittest.TestCase):
    # The FFI guide's line as a table-to-list conversion left it: cut at a `|` inside code.
    CUT = '- **`x->check_bytes`**: Experimental: write `{"accepted":B,"text":"...\n'

    def test_a_code_span_cut_mid_line_fails(self):
        self.assertEqual(flagged("intro\n\n" + self.CUT), [3])

    def test_closed_spans_escapes_and_double_backticks_pass(self):
        self.assertEqual(flagged('write `{"text":"..."|null}` and `` a`b `` or \\` alone\n'), [])

    def test_a_pipe_inside_code_in_a_table_cell_fails(self):
        self.assertEqual(flagged('| Call | Writes |\n| --- | --- |\n| `check` | `"..."|null` |\n'), [3])
        self.assertEqual(flagged('| Call | Writes |\n| --- | --- |\n| `check` | `"..."\\|null` |\n'), [])

    def test_code_blocks_are_not_checked(self):
        self.assertEqual(flagged("```sh\necho `date\n```\n"), [])


if __name__ == "__main__":
    unittest.main()
