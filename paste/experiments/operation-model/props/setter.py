"""A program that sets the four display preferences. "careful" restores them when suspended and reasserts them,
then paints, when continued. "naive" sets them once and restores them only at a normal exit or SIGTERM.
Neither can run anything on SIGKILL or SIGSTOP."""
import os, signal, sys, time

def tag(b):
    """With "id" the request names its writer: ESC _ E4 ; pgrp ; sequence ESC \\"""
    return b"\033_E4;%d;" % os.getpgrp() + b + b"\033\\" if "id" in sys.argv else b


ON = tag(b"\033[?1000h\033[?1006h\033[?1004h\033[?2004h\033[>1u")
OFF = tag(b"\033[?1000l\033[?1006l\033[?1004l\033[?2004l\033[<u")


def out(b):
    os.write(1, b)


def tstp(*_):
    out(OFF)
    signal.signal(signal.SIGTSTP, signal.SIG_DFL)
    os.kill(os.getpid(), signal.SIGTSTP)           # stops here; continues below after SIGCONT
    signal.signal(signal.SIGTSTP, tstp)
    out(ON + b"\033[2JSETTER-FRAME\r\n")


def stop(*_):
    out(OFF)
    sys.exit(0)


if "naive" in sys.argv:
    signal.signal(signal.SIGCONT, lambda *_: out(b"\033[2JSETTER-FRAME\r\n"))   # repaints, asserts nothing
else:
    signal.signal(signal.SIGTSTP, tstp)
signal.signal(signal.SIGTERM, stop)
out(ON + b"SETTER-READY\r\n")
while True:
    time.sleep(0.2)
