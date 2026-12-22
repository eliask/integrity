"""Which path Bash takes on OpenBSD when ^C arrives after Readline has started reading a paste.

The shell gets OPEN "echo one", then 20 ms later ^C CR LATER CR CLOSE, once a debugger is attached;
the script prints whether LATER ran. OpenBSD lets only root attach to a process it did not start, so
the debugger runs as root. As the user, from the repository root:
  python3.12 -I paste/evidence/readline-noflsh/openbsd-split-trace.py BASH WORK
When WORK/pid.txt appears, as root, with BASH the executable itself, not a symlink:
  egdb -q -batch -x WORK/trace.gdb BASH $(cat WORK/pid.txt) > WORK/gdb.log 2>&1 &
  sleep 5; touch WORK/go
WORK/gdb.log then holds a backtrace for each hit of throw_to_top_level and _rl_abort_internal.
"""

import importlib.util
import sys
import tempfile
import time
from pathlib import Path

GDB = """set pagination off
set confirm off
handle SIGINT nostop noprint pass
handle SIGCHLD nostop noprint pass
handle SIGWINCH nostop noprint pass
break throw_to_top_level
commands
  bt 12
  continue
end
break _rl_abort_internal
commands
  bt 12
  continue
end
continue
"""

spec = importlib.util.spec_from_file_location(
    "process_probe", Path(__file__).resolve().parents[2] / "tests/process_probe.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
race = probe.race

work = Path(sys.argv[2])
work.mkdir(exist_ok=True)
(work / "trace.gdb").write_text(GDB)
shell = probe.Shell({"shell": "bash", "executable": sys.argv[1], "rc": [], "env": {}}, Path(tempfile.mkdtemp()))
shell.prompt()
(work / "pid.txt").write_text(str(shell.pid))
deadline = time.monotonic() + 60
while not (work / "go").exists():
    shell.pump(0.05)
    if time.monotonic() > deadline:
        sys.exit("no debugger attached within 60 s")
time.sleep(1.0)
shell.pump(0.2)
begin = len(shell.out)
written = shell.write(race.OPEN + b"echo one")[1]
while time.monotonic() < written + 0.020:
    shell.pump(0.0005)
shell.write(b"\x03\r" + race.LATER + b"\r" + race.CLOSE)
shell.settle()
print("later line ran:", race.ran(shell.out[begin:]))
shell.close()
