"""Raw recorder for a zellij pane. Puts its tty in raw mode, sets bracketed-paste mode on request,
and logs every byte it reads with a CLOCK_MONOTONIC timestamp. It never executes input.

argv: CTL_FIFO ACK_FIFO LOG INITIAL_MODE(h|l)
Control lines on CTL_FIFO: "m h N" / "m l N" write the mode sequence and ack "M N t_ns";
"q" exits. When the read stream gains a tag b"T%04d." the recorder acks "G N t_ns".
LOG lines: "R t_ns hex" for reads, "M t_ns mode N" for mode writes.
"""
import os
import re
import select
import sys
import time
import tty

ctl, ack, log, initial = sys.argv[1:5]
tty.setraw(0)
os.write(1, b"\x1b[?2004h" if initial == "h" else b"\x1b[?2004l")
cfd = os.open(ctl, os.O_RDWR | os.O_NONBLOCK)
afd = os.open(ack, os.O_RDWR)
out = open(log, "a", buffering=1)
out.write(f"M {time.monotonic_ns()} {initial} -1\n")
os.write(1, b"RECORDER READY\r\n")
seen = b""
acked = set()
pending = b""
while True:
    ready = select.select([0, cfd], [], [])[0]
    if 0 in ready:
        data = os.read(0, 65536)
        t = time.monotonic_ns()
        if not data:
            break
        out.write(f"R {t} {data.hex()}\n")
        seen = (seen + data)[-200000:]
        for m in re.finditer(rb"T(\d{4})\.", seen[-(len(data) + 8):]):
            n = int(m.group(1))
            if n not in acked:
                acked.add(n)
                os.write(afd, f"G {n} {t}\n".encode())
    if cfd in ready:
        pending += os.read(cfd, 4096)
        while b"\n" in pending:
            line, pending = pending.split(b"\n", 1)
            parts = line.decode().split()
            if parts and parts[0] == "q":
                sys.exit(0)
            if len(parts) == 3 and parts[0] == "m":
                os.write(1, b"\x1b[?2004h" if parts[1] == "h" else b"\x1b[?2004l")
                t = time.monotonic_ns()
                out.write(f"M {t} {parts[1]} {parts[2]}\n")
                os.write(afd, f"M {parts[2]} {t}\n".encode())
