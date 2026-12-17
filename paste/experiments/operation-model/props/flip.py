"""Stops itself, and each time it is continued writes a mouse request first and stops again. It never restores.
The request belongs to this program; at the shell prompt that follows it is nobody's."""
import os, signal, sys
while True:
    os.kill(os.getpid(), signal.SIGSTOP)
    req = b"\033[?1000h\033[?1006h"
    os.write(1, b"\033_E4;%d;" % os.getpgrp() + req + b"\033\\" if "id" in sys.argv else req)
