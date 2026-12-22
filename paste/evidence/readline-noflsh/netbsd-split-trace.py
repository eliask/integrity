"""Which path Bash takes on NetBSD when ^C arrives after Readline has read a paste's start.

As openbsd-split-trace.py, except that the control follows the conformance suite's host-split wait: the
shell gets OPEN "echo one", and DELAY_MS (default 20) after its tty's input queue is empty, that is,
after it has read that start, ^C CR LATER CR CLOSE. The script prints whether the shell had read the
start at the first check right after the write, and whether LATER ran. gdb stops at each SIGINT the shell
receives, and at throw_to_top_level and _rl_abort_internal, and prints a backtrace at each.

NetBSD lets a user attach to their own processes, but PaX MPROTECT stops gdb from inserting
breakpoints. As root, for processes started afterwards:
  sysctl -w security.pax.mprotect.global=0
As the user, from the repository root:
  python3.13 -I paste/evidence/readline-noflsh/netbsd-split-trace.py BASH WORK [DELAY_MS]
When WORK/pid.txt appears, with BASH the executable itself, not a symlink:
  gdb -q -batch -x WORK/trace.gdb BASH $(cat WORK/pid.txt) > WORK/gdb.log 2>&1 &
  ktrace -f WORK/ktrace.out -t cis -p $(cat WORK/pid.txt)
  sleep 4; touch WORK/go
kdump -T -f WORK/ktrace.out then shows how the shell's pselect() ended when the SIGINT arrived. Run it
repeatedly: the outcome varies from attempt to attempt on stock Bash 5.3.
"""

import fcntl
import importlib.util
import os
import sys
import tempfile
import termios
import time
from array import array
from pathlib import Path

GDB = """set pagination off
set confirm off
handle SIGCHLD nostop noprint pass
handle SIGWINCH nostop noprint pass
handle SIGHUP nostop noprint pass
handle SIGTERM nostop noprint pass
handle SIGINT stop print pass
catch signal SIGINT
commands
  bt 14
  continue
end
break throw_to_top_level
commands
  bt 14
  continue
end
break _rl_abort_internal
commands
  bt 14
  continue
end
continue
"""

spec = importlib.util.spec_from_file_location(
    "process_probe", Path(__file__).resolve().parents[2] / "tests/process_probe.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
race = probe.race


def waiting(fd):
    """Bytes the tty holds that the shell has not read."""
    count = array("i", [0])
    fcntl.ioctl(fd, termios.FIONREAD, count)
    return count[0]


work = Path(sys.argv[2])
delay = float(sys.argv[3]) / 1000 if len(sys.argv) > 3 else 0.020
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
tty = os.open(shell.tty, os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
shell.write(race.OPEN + b"echo one")
unread = waiting(tty)
while waiting(tty):
    shell.pump(0.0002)
read = time.monotonic()
while time.monotonic() < read + delay:
    shell.pump(0.0002)
shell.write(b"\x03\r" + race.LATER + b"\r" + race.CLOSE)
os.close(tty)
shell.settle()
print("start read at the first check:", unread == 0)
print("later line ran:", race.ran(shell.out[begin:]))
shell.close()
