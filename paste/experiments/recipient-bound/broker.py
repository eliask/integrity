"""Standalone pty broker: owns a pty, runs an interactive shell with no rc files,
pastes either in one write (plain) or consumption-gated and recipient-bound (gated).

Linux-only pieces: wchan-based "parked reader" check (optional, off by default).
Use this copy for new trials. With TMPDIR set, run the small demo with
`uv run --offline --no-project --python '>=3.13' python -I broker.py bash`.
"""
import array, errno, fcntl, os, pty, re, select, signal, struct, sys, termios, time
from shlex import quote

BP_ON, BP_OFF = b"\x1b[?2004h", b"\x1b[?2004l"
PASTE_START, PASTE_END = b"\x1b[200~", b"\x1b[201~"
READ_WCHAN = {"n_tty_read", "wait_woken", "do_select", "do_sys_poll", "poll_schedule_timeout.constprop.0",
              "core_sys_select", "do_poll.constprop.0", "ep_poll"}

def now():
    return time.perf_counter()

class Broker:
    def __init__(self, shell, home, env_extra=None):
        self.shell = shell
        argv = {"bash": ["bash", "--norc", "--noprofile", "-i"], "zsh": ["zsh", "-o", "NO_GLOBAL_RCS", "-i"]}[shell]
        if shell == "zsh":
            # A relocated zsh can supply its module directory explicitly.
            mods = os.environ.get("PASTE_ZSH_MODULES")
            with open(os.path.join(home, ".zshenv"), "w") as f:
                if mods:
                    f.write(f"module_path=({quote(mods)})\n")
            with open(os.path.join(home, ".zshrc"), "w") as f:
                f.write("PROMPT='$ '\n")
        env = {"PATH": os.environ["PATH"], "HOME": home, "TERM": "xterm", "LC_ALL": "C.UTF-8",
               "PS1": "$ ", "HISTFILE": "/dev/null", "PROMPT": "$ "}
        env.update(env_extra or {})
        self.pid, self.master = pty.fork()
        if self.pid == 0:
            os.chdir(home)
            os.execvpe(argv[0], argv, env)
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 200, 0, 0))
        fl = fcntl.fcntl(self.master, fcntl.F_GETFL); fcntl.fcntl(self.master, fcntl.F_SETFL, fl | os.O_NONBLOCK)
        self.sfd = os.open(os.ptsname(self.master), os.O_RDWR | os.O_NOCTTY)   # slave by path, for FIONREAD / flush
        self.out = bytearray()
        self.bracketed = False       # the pane's current ?2004 state, as the multiplexer would track it
        self._mode_tail = b""
        self.shell_pgrp = None

    # ---- plumbing
    def pump(self, timeout=0.0):
        r = select.select([self.master], [], [], timeout)[0]
        n = 0
        while r:
            try:
                d = os.read(self.master, 65536)
            except BlockingIOError:
                break
            except OSError:
                break
            if not d: break
            n += len(d); self.out += d
            data = self._mode_tail + d
            on, off = data.rfind(BP_ON), data.rfind(BP_OFF)
            if on != off:
                self.bracketed = on > off
            # Keep enough bytes for a partial sequence, but never a complete one.
            self._mode_tail = data[-(len(BP_ON) - 1):]
            r = select.select([self.master], [], [], 0)[0]
        return n

    def wait_for(self, pat, timeout=5.0, since=0):
        end = now() + timeout
        rx = re.compile(pat if isinstance(pat, bytes) else pat.encode())
        while now() < end:
            if rx.search(self.out, since): return True
            self.pump(0.01)
        return bool(rx.search(self.out, since))

    def send(self, data):
        """Plain single write of data, pumping output while the queue is full."""
        mv = memoryview(data)
        while mv:
            try:
                n = os.write(self.master, mv); mv = mv[n:]
            except BlockingIOError:
                self.pump(0.001)

    def start(self):
        deadline = now() + 5
        while not (self.bracketed and b"$ " in self.out):
            remaining = deadline - now()
            if remaining <= 0:
                raise TimeoutError("shell did not show a prompt with bracketed paste enabled")
            self.pump(min(0.01, remaining))
        self.shell_pgrp = self.fg()
        return self

    def fg(self):
        return os.tcgetpgrp(self.master)

    def inq(self):
        b = array.array("i", [0]); fcntl.ioctl(self.sfd, termios.FIONREAD, b, True); return b[0]

    def parked(self, pg):
        """Linux only: some process in group pg sleeps in a tty/poll read wait (per /proc/<pid>/wchan)."""
        def check(pid):
            try:
                st = open(f"/proc/{pid}/stat").read()
                f = st[st.rindex(")") + 2:].split()
                if int(f[2]) != pg: return None          # left the group
                return f[0] == "S" and open(f"/proc/{pid}/wchan").read() in READ_WCHAN
            except (OSError, ValueError):
                return None
        cache = self._pids if getattr(self, "_pids_pg", None) == pg else set()
        live = set()
        for pid in cache:
            r = check(pid)
            if r is not None: live.add(pid)
            if r: return True
        live = set()
        for d in os.listdir("/proc"):
            if d.isdigit():
                r = check(d)
                if r is not None: live.add(d)
                if r: self._pids, self._pids_pg = live, pg; return True
        self._pids, self._pids_pg = live, pg
        return False

    def vcs(self, pg):
        """Linux only: {pid: voluntary context switches} for live processes of group pg. A reader that was woken by input,
        ran and blocked again has a higher count, even if it was back in its read wait before we looked."""
        out = {}
        for pid in list(getattr(self, "_pids", ())) if getattr(self, "_pids_pg", None) == pg else []:
            self._vcs_one(pid, pg, out)
        if not out:                       # nothing cached or all gone: rescan
            for d in os.listdir("/proc"):
                if d.isdigit(): self._vcs_one(d, pg, out)
            self._pids, self._pids_pg = set(out), pg
        return out

    @staticmethod
    def _vcs_one(pid, pg, out):
        try:
            st = open(f"/proc/{pid}/stat").read()
            if int(st[st.rindex(")") + 2:].split()[2]) != pg: return
            for line in open(f"/proc/{pid}/status"):
                if line.startswith("voluntary_ctxt_switches"):
                    out[pid] = int(line.split()[1]); return
        except (OSError, ValueError):
            pass

    def close(self):
        try: os.kill(self.pid, signal.SIGKILL)
        except OSError: pass
        try: os.waitpid(self.pid, 0)
        except OSError: pass
        os.close(self.master); os.close(self.sfd)

    # ---- paste
    def paste(self, text, mode="plain", timeout=0.5, settle=0.0, vis_wait=0.0005, parked=False, evidence=False, poll=0.0001):
        """Paste text (bytes). Returns a result dict describing what was written and dropped."""
        data = text if isinstance(text, bytes) else text.encode()
        bp = self.bracketed
        t0 = now()
        if not data:
            return {"mode": mode, "bracketed": bp, "pieces": 0, "sent_pieces": 0, "aborted": None, "dropped_bytes": 0,
                    "t_write": now() - t0}
        if mode == "plain":
            self.send((PASTE_START + data + PASTE_END) if bp else data)
            return {"mode": mode, "bracketed": bp, "pieces": 1, "sent_pieces": 1, "aborted": None, "dropped_bytes": 0,
                    "t_write": now() - t0}
        pieces = data.splitlines(keepends=True)
        if bp:
            pieces[0] = PASTE_START + pieces[0]; pieces[-1] = pieces[-1] + PASTE_END
        pg0 = self.fg()
        sent = 0; abort = None
        for i, piece in enumerate(pieces):
            last = i == len(pieces) - 1
            if parked and not self._wait_parked(pg0, timeout):
                abort = "not_parked_timeout" if self.fg() == pg0 else "group_changed"; break
            if self.fg() != pg0: abort = "group_changed"; break
            snap = self.vcs(pg0) if evidence else None
            self.send(piece); sent += 1
            r = self._wait_consumed(pg0, timeout, 0.0 if last else settle, vis_wait, poll, snap, last)
            if r != "ok":
                abort = r; break
        res = {"mode": mode, "bracketed": bp, "pieces": len(pieces), "sent_pieces": sent, "aborted": abort,
               "dropped_bytes": sum(len(p) for p in pieces[sent:]), "t_write": now() - t0}
        if abort:
            # discard what we queued but nobody read, and keep a hung bracketed paste closed only if the same reader lives
            res["flushed_unread_bytes"] = self.inq()
            termios.tcflush(self.sfd, termios.TCIFLUSH)
            res["dropped_lines"] = len(pieces) - sent
            if bp and abort in ("timeout", "not_parked_timeout") and self.fg() == pg0:
                self.send(PASTE_END)
        return res

    def _wait_parked(self, pg0, timeout):
        end = now() + timeout
        while now() < end:
            self.pump(0)
            if self.fg() != pg0: return False
            if self.parked(pg0) and self.inq() == 0: return True
            time.sleep(0.0005)
        return False

    def _wait_consumed(self, pg0, timeout, settle, vis_wait, poll, snap=None, last=False):
        t0 = now(); seen = False
        while True:
            self.pump(0)
            n = self.inq()
            if n > 0: seen = True
            elif seen: break
            elif snap is None:
                if now() - t0 >= vis_wait: break          # nothing seen for vis_wait: assume it was taken instantly
            else:                                          # evidence: some reader woke, ran and blocked again, and one is waiting now
                cur = self.vcs(pg0)
                if any(cur.get(p, 0) > v for p, v in snap.items()) and self.parked(pg0): break
            if self.fg() != pg0:
                # the last piece has nothing behind it: if the queue is empty it was taken, not dropped
                return "ok" if last and self.inq() == 0 else "group_changed"
            if now() - t0 > timeout: return "timeout"
            time.sleep(poll)
        end = now() + settle
        while now() < end:
            self.pump(0)
            if self.fg() != pg0: return "group_changed"
            time.sleep(poll)
        return "ok"

if __name__ == "__main__":
    from tempfile import TemporaryDirectory

    with TemporaryDirectory(dir=os.environ["TMPDIR"]) as home:
        b = Broker(sys.argv[1] if len(sys.argv) > 1 else "bash", home)
        try:
            b.start()
            print("fg pgrp at prompt:", b.fg(), "bracketed:", b.bracketed)
            print(b.paste("echo hello_$((40+2))\n", "gated"))
            b.wait_for(rb"hello_42", 2)
            print(b.out.decode(errors="replace"))
        finally:
            b.close()
