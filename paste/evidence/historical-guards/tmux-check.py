"""Repeat the short Bash pastes and exact-byte pane checks through tmux."""

import importlib.util
import os
from pathlib import Path
import shutil
import tempfile
import time


def main():
    source = Path(__file__).with_name("race-probes.py")
    spec = importlib.util.spec_from_file_location("race_probes", source)
    probe = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(probe)

    plain = probe.OPEN + b"echo one\r" + probe.LATER + b"\r" + probe.CLOSE
    pastes = [("plain", plain)]
    pastes.extend((name, probe.paste_writes(control, None)[0][1])
                  for control, name in probe.NAMES.items())
    for label, paste in pastes:
        results = [probe.tmux_shell_trial({
            "shell": "bash", "executable": shutil.which("bash"), "rc": [],
            "into": "prompt", "writes": [(0, paste)],
        }) for _ in range(5)]
        valid = [result for result in results if "invalid" not in result]
        print(f"{label}: ran {sum(result['ran'] for result in valid)}/{len(valid)}")
        if len(valid) != len(results):
            raise SystemExit(next(result["invalid"] for result in results if "invalid" in result))

    for _ in range(5):
        got = probe.tmux_pane_read(probe.PLAIN_PASTE)
        if got != probe.PLAIN_PASTE:
            raise SystemExit(f"Unexpected bytes with pane mode on: {got!r}")
    print(f"Pane mode on: 5/5 read {probe.PLAIN_PASTE!r}")

    expected = probe.PLAIN_PASTE[len(probe.OPEN):-len(probe.CLOSE)]
    with tempfile.TemporaryDirectory(prefix="race-tmux-") as directory:
        read = Path(directory) / "read"
        read.touch()
        pane = ["sh", "-c", r'stty raw -echo; printf "\033[?2004lready\n"; exec cat > "$0"', str(read)]
        mux = probe.Tmux(directory, pane, dict(os.environ))
        try:
            mux.wait_capture(b"ready")
            mux.drain(0.3)
            mux.paste(probe.PLAIN_PASTE)
            deadline = time.monotonic() + 10
            while read.stat().st_size < len(expected) and time.monotonic() < deadline:
                mux.drain(0.05)
            mux.drain(0.5)
        finally:
            mux.close()
        got = read.read_bytes()
        if got != expected:
            raise SystemExit(f"Unexpected bytes with pane mode off: {got!r}")
    print(f"Pane mode off: 1/1 read {got!r}")


if __name__ == "__main__":
    main()
