"""Real programs on a real pty, with a terminal-side tracker (term.Term) reading what the program writes.
Policy "raw" is today: the tracker sees every byte, each program restores what it set. Policy "ownerd" is a
userspace service for unchanged programs: it sits where the terminal emulator reads the pty master, takes
mode requests out of the byte stream, attributes each to the foreground process group at read time, and
writes the effective state to the tracker when the foreground changes. Both are judged by the same
checkpoints: the tracker's state at the shell prompt and at the first painted byte after a change.

    uv run --offline --no-project python -I real.py OUT.jsonl [scenario ...]
"""
import json, os, pty, re, select, signal, sys, time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from term import Term, DEFAULT

SEQ = {"paste": (b"\x1b[?2004h", b"\x1b[?2004l"), "focus": (b"\x1b[?1004h", b"\x1b[?1004l"),
       "mouse": (b"\x1b[?1000h\x1b[?1006h", b"\x1b[?1000l\x1b[?1006l"), "kbd": (b"\x1b[>1u", b"\x1b[<u")}
MODE = re.compile(rb"\x1b\[(\?[0-9;]*[hl]|[>=<][0-9;]*u)")
TAGGED = re.compile(rb"\x1b_E4;(\d+);(.*?)\x1b\\", re.S)       # a request that names its own writer: ESC _ E4 ; pgrp ; sequence ESC \\


class Ownerd:
    """Observed ownership. Requests are parsed from the pty output; the owner is the foreground group at read time."""

    def __init__(self, fd, shell_pgrp, term):
        self.fd, self.base, self.term, self.reqs, self.cur, self.errs = fd, shell_pgrp, term, {}, None, 0
        self.tagged = set()

    def attribute(self, pg, seq):
        t = Term()
        t.modes, t.kstack = set(self.reqs.get(pg, {}).get("modes", ())), list(self.reqs.get(pg, {}).get("kst", ()))
        t.feed(seq)
        self.reqs[pg] = {"modes": set(t.modes), "kst": list(t.kstack)}

    def effective(self, pg):
        t = Term()
        for g in ([self.base] if pg == self.base else [self.base, pg]):
            r = self.reqs.get(g)
            if r:
                t.modes |= r["modes"] if g == self.base else set()
                if g != self.base:
                    t.modes = set(r["modes"])
                    t.kstack = list(r["kst"])
                else:
                    t.kstack = list(r["kst"])
        return t

    def sync(self, pg):
        """Write whatever makes the tracker equal the effective state of the foreground group."""
        want = self.effective(pg)
        for m in sorted(want.modes - self.term.modes):
            self.term.feed(b"\x1b[?%dh" % m)
        for m in sorted(self.term.modes - want.modes):
            self.term.feed(b"\x1b[?%dl" % m)
        if self.term.kstack != want.kstack:
            self.term.feed(b"\x1b[<%du" % len(self.term.kstack))
            for f in want.kstack:
                self.term.feed(b"\x1b[>%du" % f)
        self.cur = pg

    def reap(self):
        for pg in [g for g in self.reqs if g != self.base]:
            try:
                os.killpg(pg, 0)
            except ProcessLookupError:
                del self.reqs[pg]

    def feed(self, data):
        """Take a chunk read from the master and pass it on, with mode requests turned into state."""
        self.reap()
        pg = os.tcgetpgrp(self.fd)
        if pg != self.cur:
            self.sync(pg)
        pos = 0
        for m in re.finditer(TAGGED.pattern + rb"|" + MODE.pattern, data, re.S):
            self.term.feed(data[pos:m.start()])
            if m.group(1):                                  # tagged: the writer says who it is
                self.tagged.add(int(m.group(1)))
                self.attribute(int(m.group(1)), m.group(2))
                self.sync(pg)
            elif pg not in self.tagged:                    # untagged: the foreground group at read time, unless that group speaks tagged
                self.attribute(pg, m.group(0))
                self.sync(pg)
            pos = m.end()
        self.term.feed(data[pos:])


class Pty:
    def __init__(self, policy="raw", env=None, lag=0.0):
        self.lag = lag
        self.term, self.policy, self.text, self.t0 = Term(), policy, b"", time.monotonic()
        e = {"TERM": "xterm-256color", "PS1": "SH$ ", "HOME": os.environ["HOME"], "PATH": os.environ["PATH"], "INPUTRC": "/dev/null",
             "LANG": "C.UTF-8", **(env or {})}
        pid, fd = pty.fork()
        if pid == 0:
            os.execvpe("bash", ["bash", "--norc", "--noprofile", "-i"], e)
        self.pid, self.fd = pid, fd
        self.svc = Ownerd(fd, pid, self.term) if policy == "ownerd" else None
        self.sink, self.arm, self.armbuf = self.svc.feed if self.svc else self.term.feed, None, b""
        import fcntl, struct, termios
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, 100, 0, 0))

    def pump(self, timeout):
        r, _, _ = select.select([self.fd], [], [], timeout)
        if not r:
            return False
        try:
            d = os.read(self.fd, 65536)
        except OSError:
            return False
        self.text += d
        if self.svc and self.lag:
            time.sleep(self.lag)                    # a busy reader: the foreground group is read this long after the bytes arrived
        if self.arm:                                # split the stream where the shell has finished announcing the job
            m = re.search(self.arm, self.armbuf + d)
            if m:
                k = m.end() - len(self.armbuf)
                self.sink(d[:k])
                self.term.mark("first")
                self.sink(d[k:])
                self.arm = None
                return True
            self.armbuf = (self.armbuf + d)[-512:]
        self.sink(d)
        return True

    def send(self, b):
        os.write(self.fd, b)

    def expect(self, pat, timeout=10):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            m = re.search(pat, self.text)
            if m:
                self.text = self.text[m.end():]
                return True
            self.pump(0.05)
        raise TimeoutError(pat)

    def quiet(self, dt=0.3):
        while self.pump(dt):
            pass

    def fgpg(self):
        return os.tcgetpgrp(self.fd)

    def job(self, timeout=10):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            pg = self.fgpg()
            if pg != self.pid:
                return pg
            self.pump(0.02)
        raise TimeoutError("no job")

    def close(self):
        try:
            os.killpg(self.fgpg(), signal.SIGKILL)
        except OSError:
            pass
        for s in (signal.SIGKILL,):
            try:
                os.kill(self.pid, s)
            except OSError:
                pass
        try:
            os.waitpid(self.pid, 0)
        except OSError:
            pass


def diff(got, want):
    return sorted(k for k in DEFAULT if got[k] != want[k])


class Run:
    def __init__(self, policy, scenario, prog, lag=0.0):
        self.policy, self.scenario, self.prog, self.rows = policy, scenario, prog, []
        self.p = Pty(policy, lag=lag)

    def chk(self, label, want, got=None, **extra):
        got = got or self.p.term.eff()
        self.rows.append({"policy": self.policy, "scenario": self.scenario, "prog": self.prog, "checkpoint": label, "got": got,
                          "want": want, "wrong": diff(got, want), "ok": got == want, **extra})
        return got == want

    def first_paint(self, label, want, since=None):
        """State at the first painted byte after mark(); and how many output bytes passed before the state was right."""
        t = self.p.term
        off, st = t.marks.get(label, (None, None))
        ok_at = next((o for o, s in t.log if o >= (since or 0) and s == want), None) if st != want else off
        return off, st, (None if ok_at is None or off is None else max(0, ok_at - off))

    def start_shell(self):
        self.p.expect(rb"SH\$ ")
        self.p.quiet()
        self.s0 = self.p.term.eff()
        return self.s0

    def launch(self, cmd, ready, solo_quiet=0.5):
        self.p.send(cmd.encode() + b"\r")
        self.p.expect(ready)
        self.p.quiet(solo_quiet)
        self.sapp = self.p.term.eff()
        self.jobpg = self.p.job()
        return self.sapp

    def to_prompt(self):
        self.p.expect(rb"SH\$ ")
        self.p.quiet()

    def resume(self, job, cmd=b"fg\r"):
        """fg, and the state at the first painted byte after the shell has printed the job's command line."""
        self.p.arm, self.p.armbuf = re.escape(job.encode()) + rb"\r\n", b""
        self.p.send(cmd)
        self.p.expect(re.escape(job.encode()) + rb"\r\n")
        self.p.quiet(0.8)
        assert "first" in self.p.term.marks, "no paint after the job line"


PROGS = {
    "vim": ("vim -u NONE -N -n -c 'set mouse=a ttymouse=sgr' /tmp/e4-vim.txt", rb"\x1b\[\d+;1H~"),
    "less": ("less /tmp/e4-vim.txt", rb"e4-vim|\(END\)|:"),
    "careful": ("python3 -I setter.py", rb"SETTER-READY"),
    "naive": ("python3 -I setter.py naive", rb"SETTER-READY"),
    "naive-id": ("python3 -I setter.py naive id", rb"SETTER-READY"),
}
QUIT = {"vim": b":q!\r", "less": b"q"}
SSH = "ssh -tt -i ~/.ssh/e4key -o IdentitiesOnly=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR localhost "
VIM = PROGS["vim"][0]


def sc_suspend_resume(r):
    s0 = r.start_shell()
    sapp = r.launch(*PROGS[r.prog])
    job = PROGS[r.prog][0]
    r.chk("steady state while running (baseline for the program)", sapp)
    os.killpg(r.jobpg, signal.SIGTSTP)
    r.to_prompt()
    r.chk("shell prompt after suspend", s0)
    r.resume(job)
    r.chk("first painted byte after fg", sapp, got=r.p.term.marks["first"][1])
    r.rows[-1]["bytes_until_right"] = r.first_paint("first", sapp)[2]
    r.chk("settled after fg", sapp)


def sc_kill9(r):
    s0 = r.start_shell()
    sapp = r.launch(*PROGS[r.prog])
    os.killpg(r.jobpg, signal.SIGKILL)
    r.to_prompt()
    r.chk("shell prompt after the program was killed", s0)


def sc_sigstop(r):
    s0 = r.start_shell()
    sapp = r.launch(*PROGS[r.prog])
    os.killpg(r.jobpg, signal.SIGSTOP)
    r.to_prompt()
    r.chk("shell prompt after SIGSTOP (program could not run a handler)", s0)


def sc_exit(r):
    s0 = r.start_shell()
    r.launch(*PROGS[r.prog])
    os.killpg(r.jobpg, signal.SIGTERM)
    r.to_prompt()
    r.chk("shell prompt after SIGTERM", s0)


def sc_exec(r):
    s0 = r.start_shell()
    r.p.send(b"bash -c 'printf \"\\033[?1000h\\033[?1006h\\033[?1004h\"; exec cat'\r")
    r.p.quiet(0.5)
    r.chk("the exec'd program (cat) sets nothing; its own preference is the default", DEFAULT | {"paste": False})
    os.killpg(r.p.job(), signal.SIGINT)
    r.to_prompt()
    r.chk("shell prompt after the exec'd program ended", s0)


def sc_two_jobs(r):
    s0 = r.start_shell()
    a = r.launch("vim -u NONE -N -n -c 'set mouse=a ttymouse=sgr' /tmp/e4-vim.txt", PROGS["vim"][1])
    os.killpg(r.jobpg, signal.SIGTSTP)
    r.to_prompt()
    r.p.send(b"vim -u NONE -N -n -c 'set mouse=' /tmp/e4-vim2.txt\r")
    r.p.expect(PROGS["vim"][1])
    r.p.quiet(0.5)
    b = r.p.term.eff()
    r.chk("second vim running (mouse off) while the first is stopped", b)
    os.killpg(r.p.job(), signal.SIGTSTP)
    r.to_prompt()
    r.chk("prompt with two stopped jobs", s0)
    r.resume("vim -u NONE -N -n -c 'set mouse=a ttymouse=sgr' /tmp/e4-vim.txt", b"fg %1\r")
    r.chk("first painted byte after fg %1 (first vim, mouse on)", a, got=r.p.term.marks["first"][1])
    os.killpg(r.p.fgpg(), signal.SIGTSTP)
    r.to_prompt()
    r.p.term.marks.pop("first")
    r.resume("vim -u NONE -N -n -c 'set mouse=' /tmp/e4-vim2.txt", b"fg %2\r")
    r.chk("first painted byte after fg %2 (second vim, mouse off)", b, got=r.p.term.marks["first"][1])


def remote_session():
    """The sshd-session process whose child is the vim this harness started."""
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                cmd = open(f"/proc/{d}/cmdline", "rb").read().replace(b"\0", b" ")
                if b"/tmp/e4-vim.txt" in cmd and cmd.startswith(b"vim"):
                    ppid = int(open(f"/proc/{d}/stat").read().rsplit(")", 1)[1].split()[1])
                    if open(f"/proc/{ppid}/cmdline", "rb").read().startswith(b"sshd-session"):
                        return ppid
            except OSError:
                pass
    raise LookupError("no remote session")


def sc_quit(r):
    s0 = r.start_shell()
    r.launch(*PROGS[r.prog])
    if r.prog in QUIT:
        r.p.send(QUIT[r.prog])
    else:
        os.killpg(r.jobpg, signal.SIGTERM)
    r.to_prompt()
    r.chk("shell prompt after a normal quit", s0)


def sc_bg_write(r):
    s0 = r.start_shell()
    r.p.send(b"(sleep 0.3; printf '\\033[?1000h\\033[?1006h') &\r")
    r.p.expect(rb"\[1\] \d+")
    r.p.quiet(1.0)
    r.chk("prompt after a background job wrote a mouse request (it was not the foreground job)", s0)


def sc_rapid(r, n=12):
    s0 = r.start_shell()
    sapp = r.launch(*PROGS[r.prog])
    job, bad_prompt, bad_first = PROGS[r.prog][0], 0, 0
    for _ in range(n):
        os.killpg(r.jobpg, signal.SIGTSTP)
        r.p.expect(rb"SH\$ ")
        r.p.quiet(0.15)
        bad_prompt += r.p.term.eff() != s0
        r.p.term.marks.pop("first", None)
        r.p.arm, r.p.armbuf = re.escape(job.encode()) + rb"\r\n", b""
        r.p.send(b"fg\r")
        r.p.expect(re.escape(job.encode()) + rb"\r\n")
        r.p.quiet(0.4)
        bad_first += r.p.term.marks.get("first", (0, None))[1] != sapp
    r.rows.append({"policy": r.policy, "scenario": "rapid", "prog": r.prog, "checkpoint": f"{n} suspend/resume cycles, 0.15 s apart",
                   "cycles": n, "wrong_at_prompt": bad_prompt, "wrong_first_paint": bad_first, "ok": bad_prompt == 0 and bad_first == 0})


def sc_attribution(r, n=30):
    """A program that writes a request and stops. The tracker should end at the shell's state each time."""
    s0 = r.start_shell()
    r.p.send(b"python3 -I flip.py" + (b" id" if r.prog == "flip-id" else b"") + b"\r")
    r.p.expect(rb"Stopped")
    r.to_prompt()
    wrong = 0
    for _ in range(n):
        r.p.send(b"fg\r")
        r.p.expect(rb"Stopped")
        r.to_prompt()
        wrong += r.p.term.eff() != s0
    r.rows.append({"policy": r.policy, "scenario": "attribution", "prog": f"{r.prog} lag={r.p.lag}", "checkpoint": f"{n} resumes of a program that writes a request and stops",
                   "cycles": n, "wrong_at_prompt": wrong, "lag_s": r.p.lag, "ok": wrong == 0})


def sc_tmux(r):
    s0 = r.start_shell()
    os.system("tmux -L e4 kill-server 2>/dev/null")
    os.system("printf 'set -g mouse on\\nset -g focus-events on\\n' > /tmp/e4-tmux.conf")
    r.launch(f"tmux -L e4 -f /tmp/e4-tmux.conf new-session -s e4 \"{VIM}\"", rb"\[e4\]")
    r.chk("tmux with vim inside: what the outer terminal holds while running", r.sapp)
    if r.scenario == "tmux_kill9":
        os.killpg(r.jobpg, signal.SIGKILL)
        r.to_prompt()
        r.chk("prompt after the tmux client was killed", s0)
    else:
        r.p.send(b"\x02d")
        r.to_prompt()
        r.chk("prompt after detaching tmux", s0)
    os.system("tmux -L e4 kill-server 2>/dev/null")


def sc_ssh(r):
    s0 = r.start_shell()
    r.launch(SSH + '"' + VIM + '"', PROGS["vim"][1])
    if r.scenario == "ssh_kill9":
        os.killpg(r.jobpg, signal.SIGKILL)
    elif r.scenario == "ssh_drop":
        os.kill(remote_session(), signal.SIGKILL)       # only the sshd session that carries our own vim
    else:
        r.p.send(b":q!\r")
    r.to_prompt()
    r.chk({"ssh_kill9": "prompt after the local ssh client was killed", "ssh_drop": "prompt after the remote session was killed (connection dropped)",
           "ssh_quit": "prompt after a normal quit of the remote vim"}[r.scenario], s0)


SCEN = {"suspend_resume": sc_suspend_resume, "kill9": sc_kill9, "sigstop": sc_sigstop, "exit": sc_exit, "exec": sc_exec,
        "two_jobs": sc_two_jobs,
        "quit": sc_quit, "bg_write": sc_bg_write, "rapid": sc_rapid, "attribution": sc_attribution, "tmux_kill9": sc_tmux, "tmux_detach": sc_tmux,
        "ssh_kill9": sc_ssh, "ssh_drop": sc_ssh, "ssh_quit": sc_ssh}
SOLO = {"attribution", "exec", "two_jobs", "bg_write", "tmux_kill9", "tmux_detach", "ssh_kill9", "ssh_drop", "ssh_quit"}


def main(out, only=()):
    rows = []
    for policy in ("raw", "ownerd"):
        for sc, fn in SCEN.items():
            if only and sc not in only:
                continue
            for prog, lag in ([("flip", l) for l in (0, 0.001, 0.005, 0.02)] + [("flip-id", l) for l in (0, 0.02)] if sc == "attribution" else
                              [(p, 0) for p in (["vim"] if sc in SOLO else list(PROGS))]):
                if os.environ.get("ONLY_PROG") and prog != os.environ["ONLY_PROG"]:
                    continue
                if (sc == "attribution" and policy == "raw" and lag) or (prog.endswith("-id") and policy == "raw"):
                    continue
                for _ in range(int(os.environ.get("REPEAT", "1"))):
                    r = Run(policy, sc, prog, lag)
                    try:
                        fn(r)
                    except Exception as e:
                        r.rows.append({"policy": policy, "scenario": sc, "prog": prog, "checkpoint": "error", "error": repr(e), "ok": None})
                    finally:
                        r.p.close()
                    rows += r.rows
                    for x in r.rows:
                        print(policy, sc, prog, x["checkpoint"], "OK" if x["ok"] else ("ERR " + x.get("error", "") if x["ok"] is None else "WRONG " + (",".join(x["wrong"]) if "wrong" in x else str(x.get("wrong_at_prompt")) + "/" + str(x.get("cycles")))), flush=True)
    with open(out, "w") as f:
        for x in rows:
            f.write(json.dumps(x) + "\n")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
