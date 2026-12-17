"""Literal input to unchanged readers (WP3).

Which unmodified programs receive a paste literally, under each existing-interface comparator,
in the terminal settings each program really uses? Every reader runs as a real job under a real
interactive shell on a fresh pty, so an interrupt, a suspension or a leftover line lands where it
would for a user. Nothing in the reader is instrumented: the reader's value comes from a file it
writes, and the shell logs every line it accepts and every exit status.

    python3 -I literal.py run --out ROWS.jsonl [--readers a,b] [--payloads a,b] [--comparators a,b] [--reps N]
    python3 -I literal.py typeahead --out ROWS.jsonl [--reps N] [--comparators a,b]
    python3 -I literal.py tsv EVIDENCE ROWS.jsonl...   (aggregate rows; EVIDENCE names where they live)
    python3 -I literal.py derive EVIDENCE NEWLINE_ROWS MATRIX_ROWS...   (best-existing and kernel-literal rows)
    python3 -I literal.py bsd RAW.jsonl > ROWS.jsonl   (judge bsdliteral.c rows)

It runs inside the v6.18 guest, which needs bash, zsh and python3, and the tiocsti comparator needs
passwordless sudo. Copy literal.py and observe.py to the guest and run one reader per hold of the
guest lock. bsdliteral.c is the OpenBSD counterpart (cat, ksh read, the ksh editor; comparators
plain, vlnext, extproc and remote).

Editors (bash-editor, zsh-editor) count as interrupted only when a new prompt appears before the
user's Enter. Bash's readline restarts its line on ^C without a new prompt, so an interrupt there
shows as altered.

Comparators (what the sender does with the paste; the sender holds the pty master):
    plain      one write, framed with paste markers when the reader has enabled them (today)
    vlnext     the configured literal-next byte before every byte the settings make special;
               refused outside the envelope E1 measured (canonical, IEXTEN, no EXTPROC,
               ISTRIP or IUCLC, a line of at most 4,095 bytes)
    extproc    delegated processing for the paste only: set EXTPROC, write, wait until the
               kernel has processed it, clear EXTPROC (only the bit, on the settings then current)
    tiocsti    each byte pushed through TIOCSTI on the reader's side (as root: the sender is not in
               the reader's session); refused when the kernel refuses it
    broker     refuse content holding any byte that is special under default settings (C0 other
               than TAB and LF, DEL), otherwise one plain write
    vlnext-nl  vlnext that also quotes newlines, so the paste is one line committed by the user's
               Enter, as the literal-input contract inserts newlines (only with --comparators)
    extproc also refuses a canonical line over 4,095 bytes, as the literal-input contract does.

Outcome per trial, judged from the reader's value, the shell's accepted lines and exit statuses:
    literal      the reader's value equals the content; nothing else ran; no signal
    refused      the comparator delivered nothing and said so
    altered      the value differs; nothing ran that the user did not submit; no signal
    interrupted  a signal or abort ended the reader; nothing else ran
    unsafe       a line the user did not submit ran (part of the content executed as a command)
    stalled      the trial did not finish (for example output stopped by a pasted ^S)
"""

import fcntl
import json
import os
import pty
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from observe import describe  # noqa: E402

START, END = b"\x1b[200~", b"\x1b[201~"
EXTPROC = getattr(termios, "EXTPROC", 0o200000)
CANON_MAX = 4095
WAIT_CALLS = {"0", "7", "19", "23", "40", "232", "270", "271", "275", "281", "326"}
# read, poll, readv, select, sendfile, epoll_wait, pselect6, ppoll, splice (cat), epoll_pwait, copy_file_range

# A runaway reader must not fill the guest's /tmp or memory.
LIMITS = "ulimit -f 32768; ulimit -v 2000000\n"

SHELLS = {
    "bash": (["bash", "--noprofile", "--rcfile", "{D}/rc", "-i"],
             "PS1='[P]$ '\nHISTFILE=; HISTCONTROL=; HISTIGNORE=; HISTSIZE=1000; IGNOREEOF=100\n" + LIMITS +
             "shopt -s lithist cmdhist\n"
             "__acc() { HISTTIMEFORMAT= history 1 >> {D}/acc; printf '\\0' >> {D}/acc; }\n"
             "PS0='$(__acc)'\n"
             "PROMPT_COMMAND='printf \"status=%s\\0\" $? >> {D}/acc'\n"),
    "zsh": (["zsh", "-d", "-i"],
            "PS1='[P]$ '\nHISTSIZE=1000; setopt ignoreeof\n" + LIMITS +
            "preexec() { print -rn -- \"$1\" >> {D}/acc; print -rn -- $'\\0' >> {D}/acc }\n"
            "precmd() { print -rn -- \"status=$?\" >> {D}/acc; print -rn -- $'\\0' >> {D}/acc }\n"),
}

PY_WRITE = "open(sys.argv[1],\"w\",encoding=\"utf-8\",errors=\"surrogateescape\").write(v)"
# name: (shell, command the user types, how the user commits, what the value is)
READERS = {
    "cat": ("bash", "cat > {D}/out", [b"\r", b"\x04"], "out+nl"),
    "bash-read": ("bash", "IFS= read -r v; printf %s \"$v\" > {D}/out", [b"\r"], "out"),
    "bash-read-s": ("bash", "IFS= read -rs v; printf %s \"$v\" > {D}/out", [b"\r"], "out"),
    "zsh-read": ("zsh", "IFS= read -r v; print -rn -- \"$v\" > {D}/out", [b"\r"], "out"),
    "python-input": ("bash", "python3 -c 'import sys; v=input(); " + PY_WRITE + "' {D}/out", [b"\r"], "out"),
    "bash-read-e": ("bash", "IFS= read -e -r v; printf %s \"$v\" > {D}/out", [b"\r"], "out"),
    "python-readline": ("bash", "python3 -c 'import readline,sys; v=input(); " + PY_WRITE + "' {D}/out",
                        [b"\r"], "out"),
    "bash-editor": ("bash", None, [b"\r"], "accepted"),
    "zsh-editor": ("zsh", None, [b"\r"], "accepted"),
}

CONTROLS = {"nul": b"\x00", "ctrl-c": b"\x03", "ctrl-d": b"\x04", "ctrl-o": b"\x0f", "ctrl-q": b"\x11",
            "ctrl-r": b"\x12", "ctrl-s": b"\x13", "ctrl-u": b"\x15", "ctrl-v": b"\x16", "ctrl-w": b"\x17",
            "ctrl-z": b"\x1a", "ctrl-backslash": b"\x1c", "del": b"\x7f", "cr": b"\r", "tab": b"\t",
            "esc-end-marker": b"\x1b[201~", "high-0x83": b"\x83"}
PAYLOADS = {"text": b": ab", "lf": b": a\n: b", "long-5000": b": " + b"x" * 4998,
            **{name: b": a" + x + b"b" for name, x in CONTROLS.items()}}


def esc(data):
    """Bytes as printable text with every control escaped."""
    return "".join(chr(b) if 0x20 <= b < 0x7f and b != 0x5c else f"\\x{b:02x}" for b in data)


# ---- the pty session

class Session:
    def __init__(self, shell, workdir):
        self.dir = workdir
        argv, rc = SHELLS[shell]
        rc = rc.replace("{D}", workdir)
        if shell == "bash":
            Path(workdir, "rc").write_text(rc)
        else:
            Path(workdir, ".zshrc").write_text(rc)
        env = {"HOME": workdir, "ZDOTDIR": workdir, "TERM": "xterm-256color", "LANG": "C.UTF-8",
               "PATH": os.environ.get("PATH", "/usr/bin:/bin")}
        Path(workdir, "acc").write_bytes(b"")
        pid, self.master = pty.fork()
        if pid == 0:
            try:
                os.chdir(workdir)
                os.execvpe(argv[0], [a.replace("{D}", workdir) for a in argv], env)
            finally:
                os._exit(127)
        self.pid = pid
        os.set_blocking(self.master, False)
        self.slave = os.open(os.ptsname(self.master), os.O_RDWR | os.O_NOCTTY)
        self.output = bytearray()
        self.output_bytes = 0
        self.bracketed = False

    def pump(self, timeout=0.0):
        if select.select([self.master], [], [], timeout)[0]:
            try:
                data = os.read(self.master, 65536)
            except OSError:
                return
            self.output_bytes += len(data)
            self.output += data
            del self.output[:-65536]  # a reader that loops on output must not exhaust memory
            for m in re.finditer(rb"\x1b\[\?2004([hl])", data):
                self.bracketed = m.group(1) == b"h"

    def write(self, data):
        view = memoryview(data)
        while view:
            try:
                n = os.write(self.master, view)
                view = view[n:]
            except BlockingIOError:
                self.pump(0.005)

    def inq(self):
        buffer = bytearray(4)
        fcntl.ioctl(self.slave, termios.FIONREAD, buffer, True)
        return int.from_bytes(buffer, sys.byteorder)

    def foreground(self):
        try:
            return os.tcgetpgrp(self.master)
        except OSError:
            return None

    def waiting(self, pid):
        """pid sleeps in a call that waits for input."""
        try:
            state = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0]
            call = Path(f"/proc/{pid}/syscall").read_text().split()[0]
        except (OSError, IndexError):
            return False
        return state == "S" and call in WAIT_CALLS

    def settle(self, watchdog=5.0):
        """The foreground job waits for input, the unread count, settings, foreground job and
        output have not changed for five 5 ms polls. Returns False on the watchdog."""
        end = time.monotonic() + watchdog
        last, stable = None, 0
        while stable < 5:
            self.pump(0.005)
            fg = self.foreground()
            try:
                attrs = termios.tcgetattr(self.master)
            except termios.error:
                attrs = None
            now = (fg, self.inq(), str(attrs), self.output_bytes, fg is not None and self.waiting(fg))
            stable = stable + 1 if now == last and now[4] else 0
            last = now
            if time.monotonic() > end:
                return False
        return True

    def accepted(self):
        return [e for e in Path(self.dir, "acc").read_bytes().split(b"\0") if e]

    def statuses(self):
        return [e[7:].decode() for e in self.accepted() if e.startswith(b"status=")]

    def wait_status(self, count, watchdog=4.0):
        end = time.monotonic() + watchdog
        while len(self.statuses()) < count:
            self.pump(0.01)
            if time.monotonic() > end:
                return False
        return True

    def close(self):
        sid = self.pid
        for proc in Path("/proc").iterdir():
            if proc.name.isdigit():
                try:
                    if int(Path(proc, "stat").read_text().rsplit(")", 1)[1].split()[3]) == sid:
                        os.kill(int(proc.name), signal.SIGKILL)
                except (OSError, ValueError, IndexError):
                    pass
        try:
            os.kill(self.pid, signal.SIGKILL)
        except OSError:
            pass
        os.waitpid(self.pid, 0)
        os.close(self.master)
        os.close(self.slave)


def settings(attrs):
    iflag, _, _, lflag, _, _, cc = attrs
    names = {"ICANON": lflag & termios.ICANON, "ISIG": lflag & termios.ISIG, "IEXTEN": lflag & termios.IEXTEN,
             "ECHO": lflag & termios.ECHO, "EXTPROC": lflag & EXTPROC, "IXON": iflag & termios.IXON,
             "ICRNL": iflag & termios.ICRNL, "ISTRIP": iflag & termios.ISTRIP,
             "IUCLC": iflag & getattr(termios, "IUCLC", 0)}
    out = {k: bool(v) for k, v in names.items()}
    out["VLNEXT"] = cc[termios.VLNEXT][0] if isinstance(cc[termios.VLNEXT], bytes) else cc[termios.VLNEXT]
    for name in ("VINTR", "VQUIT", "VSUSP"):
        value = cc[getattr(termios, name)]
        out[name] = value[0] if isinstance(value, bytes) else value
    return out


def special_bytes(attrs):
    """Every byte the settings could interpret, conservatively: all C0 but TAB and LF, DEL, and any
    character assigned to a control function."""
    cc = attrs[6]
    special = {b for b in range(0x20) if b not in (0x09, 0x0a)} | {0x7f}
    for index in (termios.VINTR, termios.VQUIT, termios.VERASE, termios.VKILL, termios.VEOF, termios.VEOL,
                  termios.VEOL2, termios.VWERASE, termios.VLNEXT, termios.VREPRINT, termios.VSTART,
                  termios.VSTOP, termios.VSUSP):
        value = cc[index]
        value = value[0] if isinstance(value, bytes) else value
        if value:
            special.add(value)
    return special


# ---- comparators: each returns (status, detail); status is "delivered" or "refused"

def frame(session, content):
    return START + content + END if session.bracketed else content


def c_plain(session, content):
    session.write(frame(session, content))
    return "delivered", {}


def c_vlnext(session, content, newlines=False):
    attrs = termios.tcgetattr(session.master)
    s = settings(attrs)
    reasons = [r for r, bad in (("noncanonical", not s["ICANON"]), ("no-iexten", not s["IEXTEN"]),
                                ("extproc", s["EXTPROC"]), ("istrip", s["ISTRIP"]), ("iuclc", s["IUCLC"]),
                                ("vlnext-disabled", not s["VLNEXT"])) if bad]
    if max(len(line) for line in ([content] if newlines else content.split(b"\n"))) > CANON_MAX:
        reasons.append("line-over-4095")
    if reasons:
        return "refused", {"reason": ",".join(reasons)}
    special, quote = special_bytes(attrs) | ({0x0a} if newlines else set()), bytes([s["VLNEXT"]])
    quoted = b"".join(quote + bytes([b]) if b in special else bytes([b]) for b in content)
    session.write(frame(session, quoted))
    return "delivered", {"quotes": len(quoted) - len(content)}


def c_extproc(session, content):
    before = termios.tcgetattr(session.master)
    if before[3] & termios.ICANON and max(len(line) for line in content.split(b"\n")) > CANON_MAX:
        # The literal-input contract refuses a canonical line over 4,095 bytes too.
        return "refused", {"reason": "line-over-4095"}
    attrs = list(before)
    attrs[3] |= EXTPROC
    termios.tcsetattr(session.master, termios.TCSANOW, attrs)
    session.write(frame(session, content))
    session.settle()
    now = termios.tcgetattr(session.master)
    detail = {"reader_changed_settings": now != attrs}
    if now[3] & EXTPROC:
        now[3] &= ~EXTPROC
        termios.tcsetattr(session.master, termios.TCSANOW, now)
    else:
        detail["extproc_cleared_by_reader"] = True
    return "delivered", detail


def c_tiocsti(session, content):
    data = frame(session, content)
    helper = ("import fcntl,os,sys,termios; fd=os.open(sys.argv[1],os.O_RDWR|os.O_NOCTTY)\n"
              "[fcntl.ioctl(fd,termios.TIOCSTI,bytes([b])) for b in bytes.fromhex(sys.argv[2])]")
    unprivileged = subprocess.run([sys.executable, "-I", "-c", helper, os.ptsname(session.master), data[:1].hex()],
                                  capture_output=True, check=False)
    detail = {"unprivileged_rc": unprivileged.returncode,
              "unprivileged_error": unprivileged.stderr.decode().strip().splitlines()[-1:]}
    proc = subprocess.run(["sudo", "-n", sys.executable, "-I", "-c", helper, os.ptsname(session.master),
                           data.hex()], capture_output=True, check=False)
    if proc.returncode:
        return "refused", {**detail, "reason": proc.stderr.decode().strip().splitlines()[-1:]}
    return "delivered", detail


def c_broker(session, content):
    bad = sorted({b for b in content if (b < 0x20 and b not in (0x09, 0x0a)) or b == 0x7f})
    if bad:
        return "refused", {"reason": "control bytes " + ",".join(f"0x{b:02x}" for b in bad)}
    return c_plain(session, content)


def c_vlnext_nl(session, content):
    """vlnext that also quotes newlines: the whole paste is one line and the user's Enter commits
    it. This is what the literal-input contract does in canonical mode (newlines inserted as data),
    so it measures what a canonical reader does with a literal newline."""
    return c_vlnext(session, content, newlines=True)


COMPARATORS = {"plain": c_plain, "vlnext": c_vlnext, "extproc": c_extproc, "tiocsti": c_tiocsti, "broker": c_broker,
               "vlnext-nl": c_vlnext_nl}


# ---- one trial

def bash_history_line(entry):
    """`history 1` output: a number, two spaces, the line, a newline."""
    entry = re.sub(rb"^\s*\d+\*?\s\s", b"", entry)
    return entry[:-1] if entry.endswith(b"\n") else entry


def lines_of(session, shell):
    """Accepted lines after the first prompt, in order."""
    accepted = session.accepted()
    first = next((i for i, e in enumerate(accepted) if e.startswith(b"status=")), 0)
    return [bash_history_line(e) if shell == "bash" else e for e in accepted[first:] if not e.startswith(b"status=")]


def judge(kind, content, value, unsubmitted, before, after, finished, status):
    """before, after: exit statuses logged before and after the user's commit. For a line reader
    any failing status is the reader's; for an editor, a prompt before the commit means the editor
    ended the line itself, and statuses after it belong to the command the user submitted."""
    if status == "refused":
        return "refused"
    expected = content + b"\n" if kind == "out+nl" else content
    if unsubmitted:
        return "unsafe"
    if not finished:
        return "stalled"
    if (before if kind == "accepted" else [s for s in before + after if s != "0"]):
        return "interrupted"
    return "literal" if value == expected else "altered"


def run_trial(row, reader, content, deliver, workroot, *, typed_ahead=False):
    """Start the shell, start the reader (typed by the user), deliver, commit as the user would,
    and judge. typed_ahead: deliver right after typing the reader command, before it runs."""
    shell, command, commit, kind = READERS[reader]
    workdir = tempfile.mkdtemp(dir=workroot)
    session = Session(shell, workdir)
    own = command.replace("{D}", workdir).encode() if command else None
    try:
        if not session.settle(10):
            row.update(outcome="invalid", note="shell never settled")
            return row
        base = len(session.statuses())
        row["settings_inspected"] = settings(termios.tcgetattr(session.master))
        if own:
            session.write(own + b"\r")
            if not typed_ahead and not session.settle(10):
                row.update(outcome="invalid", note="reader never settled")
                return row
        if not typed_ahead:
            row["settings_inspected"] = settings(termios.tcgetattr(session.master))
            row["reader_waiting_in"] = Path(f"/proc/{session.foreground()}/syscall").read_text().split()[0]
        row["bracketed"] = session.bracketed
        status, detail = deliver(session, content)
        row["delivery"], row["detail"] = status, detail
        session.settle(3)
        row["settings_before_commit"] = settings(termios.tcgetattr(session.master))
        before_lines, before_status = len(lines_of(session, shell)), len(session.statuses())
        for key in commit if status == "delivered" else [b"\x03"]:  # a refused user gives up with ^C
            session.write(key)
            session.settle(3)
        finished = session.wait_status(max(base + 1, before_status + 1))
        session.settle(1)
        row["settings_final"] = settings(termios.tcgetattr(session.master))
        lines = lines_of(session, shell)
        statuses = session.statuses()[base:]
        st_before, st_after = statuses[:before_status - base], statuses[before_status - base:]
        if kind == "accepted":
            unsubmitted, after = lines[:before_lines], lines[before_lines:]
            value = b"\n".join(after) if after else None
        else:
            unsubmitted = [x for x in lines if x != own]
            out = Path(workdir, "out")
            value = out.read_bytes() if out.exists() else None
        if status != "delivered":
            unsubmitted, st_before, st_after = [], [], []
        row.update(statuses_before_commit=st_before, statuses_after_commit=st_after, value=None if value is None else describe(value), value_text=None if value is None else esc(value),
                   unsubmitted_lines=[esc(x) for x in unsubmitted], finished=finished,
                   output_tail=esc(bytes(session.output[-240:])), output_bytes=session.output_bytes,
                   outcome=judge(kind, content, value, unsubmitted, st_before, st_after, finished, status))
        return row
    finally:
        session.close()
        shutil.rmtree(workdir, ignore_errors=True)


def trial(reader, payload, comparator, workroot):
    row = {"history": "matrix", "reader": reader, "payload": payload, "comparator": comparator,
           "content": describe(PAYLOADS[payload]), "kernel": os.uname().release, "system": os.uname().sysname}
    return run_trial(row, reader, PAYLOADS[payload], COMPARATORS[comparator], workroot)


def typeahead(reader, comparator, workroot, payload="ctrl-c"):
    """The user types the reader command and pastes before the reader runs. The sender inspects
    the settings at the shell prompt (the line editor's), as any sender must, and writes at once."""
    row = {"history": "typeahead", "reader": reader, "payload": payload, "comparator": comparator,
           "content": describe(PAYLOADS[payload]), "kernel": os.uname().release, "system": os.uname().sysname}
    return run_trial(row, reader, PAYLOADS[payload], COMPARATORS[comparator], workroot, typed_ahead=True)


# ---- OpenBSD rows (bsdliteral.c prints raw facts; they are judged here, by the same rule)

BSD_KIND = {"cat": "out+nl", "ksh-read": "out", "ksh-editor": "accepted"}


def bsd_row(raw):
    """Judge one bsdliteral.c row. ksh logs exit statuses from its prompt and accepted lines in its
    history file; the counts before the commit come from the row."""
    row = {k: v for k, v in raw.items() if not k.endswith("_hex")}
    if raw.get("outcome") == "invalid":
        return row
    content = bytes.fromhex(raw["content_hex"])
    kind = BSD_KIND[raw["reader"]]
    statuses = [e[7:].decode() for e in bytes.fromhex(raw["acc_hex"]).split(b"\0") if e.startswith(b"status=")]
    # The first prompt logs one status; base_status counts it. The commit-time count is not in the row
    # for statuses, so an editor's own line ending before the commit shows in the history count instead.
    statuses = statuses[raw["base_status"]:]
    lines = [x for x in bytes.fromhex(raw["hist_hex"]).split(b"\n")[:-1]]
    own = bytes.fromhex(raw["own_hex"]) or None
    if kind == "accepted":
        unsubmitted, after = lines[:raw["before_commit_history"]], lines[raw["before_commit_history"]:]
        value = b"\n".join(after) if after else None
        before, after_st = [], statuses
    else:
        unsubmitted = [x for x in lines if x != own]
        value = None if raw["out_hex"] is None else bytes.fromhex(raw["out_hex"])
        before, after_st = statuses, []
    if raw["delivery"] != "delivered":
        unsubmitted, before, after_st = [], [], []
    row.update(content=describe(content), value=None if value is None else describe(value),
               value_text=None if value is None else esc(value), unsubmitted_lines=[esc(x) for x in unsubmitted],
               statuses_after_commit=statuses, output_tail=esc(bytes.fromhex(raw["output_tail_hex"])),
               outcome=judge(kind, content, value, unsubmitted, before, after_st, raw["finished"], raw["delivery"]))
    return row


OUTCOMES = ("literal", "refused", "altered", "interrupted", "unsafe", "stalled", "invalid")


def mode(row):
    """The reader's settings at inspection, in a few words."""
    st = row.get("settings_inspected")
    if not st:
        return ""
    words = ["canonical" if st["ICANON"] else "noncanonical"]
    words += [w for w, on in (("isig", st["ISIG"]), ("iexten", st["IEXTEN"]), ("echo", st["ECHO"]),
                              ("ixon", st["IXON"]), ("icrnl", st["ICRNL"])) if on]
    words.append(f"lnext={st['VLNEXT']:#04x}" if st["VLNEXT"] else "lnext=off")
    if row.get("bracketed"):
        words.append("brackets")
    return " ".join(words)


def tsv(paths, evidence):
    """One line per (system, history, reader, comparator): outcome counts over every payload and
    repetition, and the payloads that were not literal (majority outcome; * when repetitions
    disagreed)."""
    rows = [json.loads(line) for p in paths for line in Path(p).read_text().splitlines() if line.strip()]
    groups = {}
    for r in rows:
        key = (r.get("system", "Linux"), r.get("history", "matrix"), r["reader"], r["comparator"])
        groups.setdefault(key, []).append(r)
    print("\t".join(["system", "history", "reader", "reader_settings", "comparator", "trials", *OUTCOMES,
                     "not_literal_payloads", "evidence_class", "evidence"]))
    for key in sorted(groups, key=lambda k: (k[0], k[1], list(READERS).index(k[2]) if k[2] in READERS else 99, k[2],
                                             list(COMPARATORS).index(k[3]) if k[3] in COMPARATORS else 99)):
        rs = groups[key]
        counts = {o: sum(r["outcome"] == o for r in rs) for o in OUTCOMES}
        by_payload = {}
        for r in rs:
            by_payload.setdefault(r["payload"], []).append(r["outcome"])
        notes = []
        for payload, outs in by_payload.items():
            top = max(set(outs), key=outs.count)
            if top != "literal" or len(set(outs)) > 1:
                notes.append(f"{payload}={top}{'*' if len(set(outs)) > 1 else ''}")
        print("\t".join([*key[:3], mode(next((r for r in rs if r.get("settings_inspected")), {})), key[3],
                         str(len(rs)), *(str(counts[o]) for o in OUTCOMES), " ".join(notes) or "-",
                         "measured", evidence]))


def derive(matrix, newline_rows, evidence):
    """Rows built from measured cells, per reader and payload, by majority outcome over repetitions:
      best-existing   vlnext-nl where it delivers (one quoted line, committed by the user's Enter),
                      else vlnext, else extproc, else refused: the strongest sender that leaves the
                      reader unchanged. A paste without newlines is the same bytes under vlnext-nl and
                      vlnext, so vlnext-nl was run only on the payloads that differ.
      kernel-literal  the literal-input contract (deduction): a canonical reader gets what vlnext-nl
                      gives it (newlines as data, the user's Enter commits), with a refusal over
                      4,095 bytes; a noncanonical reader gets what extproc gives it, since EXTPROC
                      passes every byte as data, as the contract inserts it
    and, per reader, the payloads where kernel-literal is literal and best-existing is not."""
    def majority(rows):
        cells = {}
        for r in rows:
            cells.setdefault((r["reader"], r["payload"], r["comparator"]), []).append(r["outcome"])
        return {k: max(set(v), key=v.count) for k, v in cells.items()}
    rows = [json.loads(line) for p in matrix for line in Path(p).read_text().splitlines() if line.strip()]
    cell = majority(rows + [json.loads(line) for line in Path(newline_rows).read_text().splitlines() if line.strip()])
    settings_of = {r["reader"]: r for r in rows if r.get("settings_inspected")}
    readers = [r for r in READERS if r in settings_of]
    for reader in readers:
        canonical = settings_of[reader]["settings_inspected"]["ICANON"]
        best, kernel = {}, {}
        for payload in PAYLOADS:
            v, e = cell.get((reader, payload, "vlnext")), cell.get((reader, payload, "extproc"))
            v = cell.get((reader, payload, "vlnext-nl"), v) if v != "refused" else v
            best[payload] = v if v != "refused" else (e if e not in (None, "refused") else "refused")
            if canonical:
                if len(PAYLOADS[payload]) > CANON_MAX:
                    kernel[payload] = "refused"
                else:
                    kernel[payload] = cell.get((reader, payload, "vlnext-nl"), cell.get((reader, payload, "vlnext")))
            else:
                kernel[payload] = e
        for name, outcome in (("best-existing", best), ("kernel-literal", kernel)):
            counts = {o: sum(x == o for x in outcome.values()) for o in OUTCOMES}
            notes = " ".join(f"{p}={o}" for p, o in outcome.items() if o != "literal") or "-"
            if name == "kernel-literal":
                gain = [p for p in PAYLOADS if kernel[p] == "literal" and best[p] != "literal"]
                notes += " | literal only here: " + (" ".join(gain) if gain else "none")
            print("\t".join(["Linux", "derived", reader, mode(settings_of[reader]), name, str(len(outcome)),
                             *(str(counts[o]) for o in OUTCOMES), notes,
                             "measured cells combined" if name == "best-existing" else "deduction",
                             evidence]))


def main(argv):
    def opt(name, default):
        return argv[argv.index(name) + 1] if name in argv else default
    if argv[:1] == ["derive"]:
        derive(argv[3:], argv[2], argv[1])
        return 0
    if argv[:1] == ["tsv"]:
        tsv(argv[2:], argv[1])
        return 0
    if argv[:1] == ["bsd"]:
        for line in Path(argv[1]).read_text().splitlines():
            print(json.dumps(bsd_row(json.loads(line))))
        return 0
    if argv[:1] not in (["run"], ["typeahead"]):
        print(__doc__)
        return 2
    out = Path(opt("--out", "literal-rows.jsonl"))
    reps = int(opt("--reps", "1"))
    comparators = opt("--comparators", "plain,vlnext,extproc,tiocsti,broker").split(",")
    workroot = tempfile.mkdtemp(prefix="wp3-")
    with out.open("a") as sink:
        if argv[0] == "run":
            readers = opt("--readers", ",".join(READERS)).split(",")
            payloads = opt("--payloads", ",".join(PAYLOADS)).split(",")
            jobs = [(r, p, c) for _ in range(reps) for r in readers for p in payloads for c in comparators]
            for reader, payload, comparator in jobs:
                row = trial(reader, payload, comparator, workroot)
                sink.write(json.dumps(row) + "\n")
                sink.flush()
                print(reader, payload, comparator, row["outcome"], flush=True)
        else:
            readers = opt("--readers", "cat,bash-read,python-input").split(",")
            for _ in range(reps):
                for reader in readers:
                    for comparator in comparators:
                        row = typeahead(reader, comparator, workroot)
                        sink.write(json.dumps(row) + "\n")
                        sink.flush()
                        print(reader, comparator, row["outcome"], flush=True)
    shutil.rmtree(workroot, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
