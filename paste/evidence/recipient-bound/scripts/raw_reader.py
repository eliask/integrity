"""Small full-screen-style reader: raw mode, bracketed-paste mode on, no echo, stores every byte it gets.
Exits once the bracketed-paste end marker has arrived, or after 3 s idle."""
import os, select, sys, termios, time, tty

out_path = sys.argv[1]
stop = b"\x1b[201~"   # bracketed-paste end marker
fd = 0
old = termios.tcgetattr(fd)
tty.setraw(fd)
os.write(1, b"\x1b[?2004hRAW_READY")
got = b""; last = time.time()
try:
    while time.time() - last < 3 and stop not in got:
        if select.select([fd], [], [], 0.2)[0]:
            d = os.read(fd, 4096)
            if not d: break
            got += d; last = time.time()
finally:
    termios.tcsetattr(fd, termios.TCSADRAIN, old)
    os.write(1, b"\x1b[?2004l")
    with open(out_path, "wb") as f: f.write(got)
