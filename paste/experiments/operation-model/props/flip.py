"""Stops itself, and each time it is continued writes a mouse request first and stops again. It never restores.
The request belongs to this program; at the shell prompt that follows it is nobody's."""
import os, signal
while True:
    os.kill(os.getpid(), signal.SIGSTOP)
    os.write(1, b"\033[?1000h\033[?1006h")
