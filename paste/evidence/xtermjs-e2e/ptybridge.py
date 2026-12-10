# Relays an interactive Bash PTY and reports each input write on stderr.
# argv[1]: scratch HOME / working directory.
import errno
import os
import pty
import select
import signal
import sys
import termios

home = sys.argv[1]
env = {
    "HOME": home, "PATH": "/usr/bin:/bin", "TERM": "xterm-256color",
    "PS1": "PROMPT> ", "INPUTRC": "/dev/null", "HISTFILE": "/dev/null", "LANG": "C.UTF-8",
}
pid, fd = pty.fork()
if pid == 0:
    os.chdir(home)
    termios.tcsetwinsize(0, (24, 80))
    os.execve("/bin/bash", ["bash", "--norc", "--noprofile", "-i"], env)
try:
    while True:
        ready, _, _ = select.select([fd, 0], [], [])
        if fd in ready:
            try:
                data = os.read(fd, 4096)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                sys.exit("Bash closed the PTY")
            if not data:
                sys.exit("Bash closed the PTY")
            sys.stdout.buffer.write(data)
            sys.stdout.buffer.flush()
        if 0 in ready:
            data = os.read(0, 4096)
            if not data:
                break
            written = os.write(fd, data)
            print(f"wrote {written} bytes", file=sys.stderr, flush=True)
            if written != len(data):
                sys.exit("short PTY write")
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    os.waitpid(pid, 0)
    os.close(fd)
