"""The pane's raw recorder for coverage.py. It puts its tty in raw mode, asks for bracketed paste
(with `protocol`, also focus and SGR mouse reports, as an editor would), prints a ready line, and
appends every byte it reads to LOG as it arrives. It never interprets its input.

argv: LOG plain|protocol
"""

import os
import sys
import tty

MODE_ON = b"\x1b[?2004h"
PROTOCOL_ON = b"\x1b[?1004h\x1b[?1000h\x1b[?1006h"

log, mode = sys.argv[1], sys.argv[2]
tty.setraw(0)
out = os.open(log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
os.write(1, MODE_ON + (PROTOCOL_ON if mode == "protocol" else b"") + b"\r\nCV_RECORDER_READY\r\n")
try:
    while data := os.read(0, 65536):
        os.write(out, data)
except OSError:  # the pane's terminal hung up
    pass
