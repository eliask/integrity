"""The pane host: what runs in each test pane in place of a shell. It starts the test's programs one after
another on its own tty, so each trial gets a fresh program without a new pane.
    host.py CTL
Each connection to the Unix socket CTL carries one JSON command and gets one JSON reply:
  {"run": ARGV, "pre": HEX}  return the input nobody read since the last program ("late"), write HEX to the
                             tty (a clear, a legacy label), start ARGV on the tty; reply {"pid", "late"}
  {"wait": SECONDS}          reply {"exit": CODE}, or {"exit": null} if the program still runs
  {"kill": SIGNAL}           signal the program's process group
  {"quit": true}             end the host, which closes the pane
Each program runs in its own process group, made the tty's foreground group as a shell would, so a wrapper
such as uv and the interpreter it starts are signalled together and never outlive their trial."""
import json, os, select, signal, socket, sys, time, tty

tty.setraw(0)
signal.signal(signal.SIGTTOU, signal.SIG_IGN)
srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(sys.argv[1])
srv.listen(4)
child = None


def drain():
    got = b""
    while select.select([0], [], [], 0)[0]:
        d = os.read(0, 1 << 16)
        if not d:
            break
        got += d
    return got


def foreground(pgrp):
    try:
        os.tcsetpgrp(0, pgrp)
    except OSError:
        pass


def kill(sig):
    try:
        os.killpg(child, sig)
    except OSError:
        pass


def reap(timeout):
    global child
    end = time.monotonic() + timeout
    while child:
        pid, status = os.waitpid(child, os.WNOHANG)
        if pid:
            kill(signal.SIGKILL)
            child = None
            foreground(os.getpgrp())
            return os.waitstatus_to_exitcode(status)
        if time.monotonic() > end:
            return None
        time.sleep(0.02)
    return None


while True:
    c, _ = srv.accept()
    cmd = json.loads(c.makefile("rb").readline())
    if "run" in cmd:
        if child:
            kill(signal.SIGKILL)
            reap(2)
        late = drain()
        os.write(1, bytes.fromhex(cmd.get("pre", "")))
        child = os.fork()
        if child == 0:
            try:
                srv.close()
                os.setpgid(0, 0)
                foreground(os.getpid())
                signal.signal(signal.SIGTTOU, signal.SIG_DFL)
                os.execvp(cmd["run"][0], cmd["run"])
            finally:
                os._exit(127)
        try:
            os.setpgid(child, child)
        except OSError:
            pass
        foreground(child)
        reply = {"pid": child, "late": late.hex()}
    elif "wait" in cmd:
        reply = {"exit": reap(cmd["wait"])}
    elif "kill" in cmd:
        if child:
            kill(cmd["kill"])
        reply = {"ok": True}
    else:
        c.sendall(b'{"ok": true}\n')
        if child:
            kill(signal.SIGKILL)
        sys.exit(0)
    c.sendall(json.dumps(reply).encode() + b"\n")
    c.close()
