"""Check the broker used for new recipient-bound paste trials."""

import importlib.util
import os
from pathlib import Path
import unittest
from unittest.mock import patch


path = Path(__file__).resolve().parents[1] / "paste/experiments/recipient-bound/broker.py"
spec = importlib.util.spec_from_file_location("broker", path)
broker = importlib.util.module_from_spec(spec)
with patch("sys.dont_write_bytecode", True):
    spec.loader.exec_module(broker)


class BrokerTests(unittest.TestCase):
    def setUp(self):
        reader, self.writer = os.pipe()
        self.addCleanup(os.close, reader)
        self.addCleanup(os.close, self.writer)
        os.set_blocking(reader, False)
        # Feed controlled PTY output without launching a shell.
        self.session = broker.Broker.__new__(broker.Broker)
        self.session.master = reader
        self.session.out = bytearray()
        self.session.bracketed = False
        self.session._mode_tail = b""

    def feed(self, output):
        os.write(self.writer, output)
        self.assertEqual(self.session.pump(), len(output))

    def test_mode_change_at_every_split(self):
        for enabled, sequence in [(True, b"\x1b[?2004h"), (False, b"\x1b[?2004l")]:
            for split in range(1, len(sequence)):
                with self.subTest(enabled=enabled, split=split):
                    self.session.bracketed = not enabled
                    self.feed(b"output " + sequence[:split])
                    self.assertIs(self.session.bracketed, not enabled)
                    self.feed(sequence[split:] + b" output")
                    self.assertIs(self.session.bracketed, enabled)

    def test_mode_changes_in_stream_order(self):
        for first, last, enabled in [(broker.BP_ON, broker.BP_OFF, False),
                                     (broker.BP_OFF, broker.BP_ON, True)]:
            self.session.bracketed = not enabled
            self.feed(first[:2])
            self.feed(first[2:] + last)
            self.assertIs(self.session.bracketed, enabled)

    def test_start_uses_streaming_mode(self):
        chunks = iter([b"$ \x1b[?", b"2004h"])
        pump = self.session.pump

        def pump_next(timeout):
            os.write(self.writer, next(chunks))
            return pump(timeout)

        with (
            patch.object(self.session, "pump", side_effect=pump_next),
            patch.object(self.session, "fg", return_value=42),
        ):
            self.assertIs(self.session.start(), self.session)
        self.assertTrue(self.session.bracketed)
        self.assertEqual(self.session.shell_pgrp, 42)

    def test_start_requires_mode_to_still_be_on(self):
        self.feed(broker.BP_ON + b"$ " + broker.BP_OFF)
        with patch.object(broker, "now", side_effect=[0, 5]), self.assertRaises(TimeoutError):
            self.session.start()

    def test_empty_paste_does_not_touch_the_terminal(self):
        with patch.object(self.session, "send") as send, patch.object(self.session, "fg") as fg:
            for mode in ["plain", "gated"]:
                for enabled in [False, True]:
                    for empty in [b"", ""]:
                        with self.subTest(mode=mode, bracketed=enabled, data=empty):
                            self.session.bracketed = enabled
                            result = self.session.paste(empty, mode)
                            self.assertGreaterEqual(result.pop("t_write"), 0)
                            self.assertEqual(result, dict(mode=mode, bracketed=enabled, pieces=0,
                                                          sent_pieces=0, aborted=None, dropped_bytes=0))
            send.assert_not_called()
            fg.assert_not_called()

    def test_foreground_change_stops_delivery_between_lines(self):
        self.session.sfd = 19
        with (
            patch.object(self.session, "fg", side_effect=[42, 42, 43]),
            patch.object(self.session, "send") as send,
            patch.object(self.session, "_wait_consumed", return_value="ok"),
            patch.object(self.session, "inq", return_value=0),
            patch.object(broker.termios, "tcflush") as flush,
        ):
            result = self.session.paste(b"first\nsecond\n", "gated")
        send.assert_called_once_with(b"first\n")
        flush.assert_called_once_with(19, broker.termios.TCIFLUSH)
        self.assertEqual(result["aborted"], "group_changed")
        self.assertEqual(result["dropped_bytes"], len(b"second\n"))


if __name__ == "__main__":
    unittest.main()
