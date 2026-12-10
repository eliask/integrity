import os
from pathlib import Path
import select
import signal
import sys
import termios
import time
import tty


def record(output):
    fd = sys.stdin.fileno()
    original = termios.tcgetattr(fd)
    bracketed = os.environ.get("PASTE_BRACKETED_MODE") == "on"
    stopping = False

    def stop(_signum, _frame):
        nonlocal stopping
        stopping = True

    signal.signal(signal.SIGTERM, stop)
    with (output / "received.bin").open("xb", buffering=0) as raw, (
        output / "bytes.tsv"
    ).open("x", encoding="ascii", buffering=1) as log:
        log.write("offset\tunix_ns\thex\n")
        offset = 0
        try:
            tty.setraw(fd, termios.TCSANOW)
            sys.stdout.write("\x1b[?2004h" if bracketed else "\x1b[?2004l")
            sys.stdout.write("\x1b]0;Paste byte recorder\x07Recording paste input.\r\n")
            sys.stdout.flush()
            (output / "recorder.pid").write_text(f"{os.getpid()}\n", encoding="ascii")
            while not stopping:
                readable, _, _ = select.select([fd], [], [], 0.1)
                if not readable:
                    continue
                data = os.read(fd, 65536)
                if not data:
                    break
                timestamp = time.time_ns()
                raw.write(data)
                log.writelines(
                    f"{offset + index}\t{timestamp}\t{byte:02x}\n"
                    for index, byte in enumerate(data)
                )
                offset += len(data)
        finally:
            termios.tcsetattr(fd, termios.TCSANOW, original)
            if bracketed:
                sys.stdout.write("\x1b[?2004l")
                sys.stdout.flush()


if __name__ == "__main__":
    record(Path(sys.argv[1]))
