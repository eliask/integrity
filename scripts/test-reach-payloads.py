"""Check the validator every reach-test payload passes before it is put on the clipboard or sent."""

import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch


path = Path(__file__).resolve().parents[1] / "paste/experiments/operation-model/reach/payload.py"
spec = importlib.util.spec_from_file_location("payload", path)
payload = importlib.util.module_from_spec(spec)
with patch("sys.dont_write_bytecode", True):
    spec.loader.exec_module(payload)


class PayloadTests(unittest.TestCase):
    def test_every_payload_in_the_table_is_harmless(self):
        for name, direction, reader, data in payload.table():
            with self.subTest(name=name):
                self.assertIsNone(payload.problem(data, reader, up=direction == "up"))

    def test_colon_segments_and_control_splits_pass(self):
        for data in (b"", b"\x03", b"\r\n", b": reach-x-1", b": reach-a1-2\x03: reach-b-3\r",
                     payload.START + b": reach-p-9" + payload.END):
            with self.subTest(data=data):
                self.assertIsNone(payload.problem(data, "shell"))

    def test_shell_syntax_is_refused(self):
        for data in (b": reach-x;rm-1", b": reach-$x-1", b": reach-x-1 | y", b": reach-`x`-1", b": reach-x-1#",
                     b": reach-x=1-2", b"echo hi", b"ls", b": reach-x-1 && y", b": reach-*-1", b"\x1b]7771;: reach-x-1"):
            with self.subTest(data=data):
                self.assertIsNotNone(payload.problem(data, "shell"))

    def test_a_cut_cannot_leave_a_command_word(self):
        # Cut after ': reach-ab-' the rest 'cd' would be a builtin; the validator wants a digit-only or hyphenated rest.
        self.assertIsNotNone(payload.problem(b": reach-ab-cd", "shell"))
        self.assertIsNotNone(payload.problem(b": reach-x-1\x03r", "shell"))
        self.assertIsNotNone(payload.problem(b": reach-x-", "shell"))

    def test_short_tokens_only_for_test_programs(self):
        for token in (b"a", b"b", b"ab", b"xy"):
            with self.subTest(token=token):
                self.assertIsNone(payload.problem(token, "editor"))
                self.assertIsNone(payload.problem(payload.START + token + payload.END, "legacy-test-reader"))
                self.assertIsNotNone(payload.problem(token, "shell"))
        self.assertIsNotNone(payload.problem(b"r", "editor"))
        self.assertIsNotNone(payload.problem(b".", "editor"))

    def test_non_ascii_is_refused(self):
        self.assertIsNotNone(payload.problem(": reach-é-1".encode(), "editor"))

    def test_reply_syntax_only_upstream(self):
        data = b"\x1b]1337;SetUserVar=reach=" + payload.label_value("reach-k3-r1x") + b"\x1b\\"
        self.assertIsNone(payload.problem(data, "recorder", up=True))
        self.assertIsNotNone(payload.problem(data, "recorder"))

    def test_bodies_have_exact_size_and_pass(self):
        for size in (64, 4096, 65536):
            data = payload.body(size, f"down-apc-{size}")
            self.assertEqual(len(data), size)
            self.assertIsNone(payload.problem(payload.frame("dcs", data), "shell"))

    def test_checked_stops_the_run(self):
        with self.assertRaises(SystemExit):
            payload.checked(b"ab", "shell")


if __name__ == "__main__":
    unittest.main()
