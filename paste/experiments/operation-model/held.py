"""Held delivery of a paste to unchanged readers (WP3, the last open experiment).

A sender chooses its quoting from the reader's settings when it sends. E1 showed that the settings in
force when the kernel's input worker runs decide the meaning. Here the paste waits in a full queue
while the reader changes its settings, so the two can differ for as long as the hold lasts.

How a trial holds delivery (nothing in the reader is instrumented; reader and judge are literal.py's):
  1. The user types one line to a real interactive shell:
         PRE; read gate < fifo; CHANGE; READER
     PRE puts the terminal into the settings the sender will see; the shell then blocks opening the
     fifo, so nothing reads the tty. CHANGE is the reader side's own `stty`, run after the gate and
     before the reader reads. For the shell editors and readline readers the change is their own
     (the shell returns to its editor after the line).
  2. The controller writes one 4,095-byte filler line. The line discipline's input queue is then full
     (read_head - read_tail = 4,095), so whatever is written next waits unprocessed in the pty.
  3. The sender inspects the settings and sends the paste, as in the WP3 matrix (comparators from
     literal.py). It does not know that delivery is held.
  4. The controller opens the fifo. The reader changes its settings, then reads the filler (which
     frees the queue and lets the kernel process the paste, under the settings now in force) and
     then the paste. Line readers read the filler as a first, discarded read (the same program);
     cat's output starts with it, which the judge strips; a shell editor accepts it as a `:` command
     line, which the judge ignores.
  5. The user commits (Enter, ^D) and the trial is judged by literal.py's rule.

    python3 -I held.py run --out ROWS.jsonl [--readers a,b] [--transitions a,b] [--payloads a,b]
                           [--comparators a,b] [--release early|late] [--frame observed|expected] [--reps N]
    python3 -I held.py report ROWS.jsonl... [--primary] [--matrix MATRIX.jsonl NEWLINE.jsonl]   (counts for the notes)
    python3 -I held.py tsv EVIDENCE ROWS.jsonl...     (literal-comparison.tsv rows, one per cell group)
    python3 -I held.py derive EVIDENCE ROWS.jsonl... [--primary]  (best existing sender and the kernel-literal deduction)

Transitions: the reader's settings before and after the hold.
    noop           no change (the control; for a raw reader, raw before and after)
    icanon-off     canonical, then noncanonical: the shell returns to its line editor after a command
                   (natural: raw readers only)
    icanon-on      noncanonical, then canonical: a program that had the tty raw restores it
    iexten-off     IEXTEN on, then off
    isig-off       ISIG on, then off
    isig-on        ISIG off, then on
    extproc-reset  the reader saved its settings before the sender set EXTPROC, and restores them
                   (the shell's job-control restore) before it reads

Release: early opens the gate while the extproc sender still waits for the kernel to process the paste
(the sender then clears EXTPROC itself); late opens it after the sender has stopped waiting and cleared
EXTPROC, since a sender cannot know how long the hold lasts.

Framing: a sender frames a paste with bracketed-paste markers only for a reader that has enabled the
mode, and during the hold none has (the shell turned it off to run the line). observed sends the paste
unframed, so the shell editors and `read -e` take the controls as keys. expected frames it for those
readers anyway, as the WP3 matrix did, so the tty effect of the settings change shows without the
framing effect.
"""

import json
import os
import shutil
import sys
import tempfile
import termios
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import literal  # noqa: E402
from literal import (EXTPROC, OUTCOMES, PAYLOADS, READERS, Session, describe, esc, frame, judge,  # noqa: E402
                     lines_of, mode, settings, CANON_MAX)

FILL = 4095
FILLER = b": " + b"f" * (FILL - 3) + b"\n"
RAW = "stty -icanon -echo min 1 time 0"
CANONICAL = ("cat", "bash-read", "bash-read-s", "zsh-read", "python-input")
RAWREADERS = ("bash-read-e", "python-readline", "bash-editor", "zsh-editor")

# transition: (pre, change, readers). Raw readers run in the raw settings after their own preparation.
TRANSITIONS = {
    "noop": ({"canon": "", "raw": RAW}, 'stty "$(stty -g)"'),
    "icanon-off": ({"raw": ""}, ""),
    "icanon-on": ({"canon": RAW}, "stty icanon"),
    "iexten-off": ({"canon": "", "raw": RAW}, "stty -iexten"),
    "isig-off": ({"canon": "", "raw": RAW}, "stty -isig"),
    "isig-on": ({"canon": "stty -isig", "raw": RAW + " -isig"}, "stty isig"),
    "extproc-reset": ({"canon": 'S=$(stty -g)', "raw": RAW + '; S=$(stty -g)'}, 'stty "$S"'),
}

# Readers that read the filler as a discarded first read; cat and the editors read it as they are.
SKIP = {
    "bash-read": 'IFS= read -r _f; IFS= read -r v; printf %s "$v" > {D}/out',
    "bash-read-s": 'IFS= read -rs _f; IFS= read -rs v; printf %s "$v" > {D}/out',
    "zsh-read": 'IFS= read -r _f; IFS= read -r v; print -rn -- "$v" > {D}/out',
    "python-input": "python3 -c 'import sys; input(); v=input(); " + literal.PY_WRITE + "' {D}/out",
    "bash-read-e": 'IFS= read -e -r _f; IFS= read -e -r v; printf %s "$v" > {D}/out',
    "python-readline": "python3 -c 'import readline,sys; input(); v=input(); " + literal.PY_WRITE + "' {D}/out",
}


def cells(readers, transitions):
    for reader in readers:
        family = "canon" if reader in CANONICAL else "raw"
        for name in transitions:
            if family in TRANSITIONS[name][0]:
                yield reader, name


def typed_line(reader, transition, workdir):
    pres, change = TRANSITIONS[transition]
    family = "canon" if reader in CANONICAL else "raw"
    shell, command, commit, kind = READERS[reader]
    gate = f"IFS= read -r _g < {workdir}/gate"
    body = SKIP.get(reader, command)
    parts = [pres[family], gate, change, body]
    line = "; ".join(p.replace("{D}", workdir) for p in parts if p)
    return line.encode()


def gate_blocked(session, pid, watchdog=5.0):
    """The shell sleeps opening the fifo: no read of the tty is pending."""
    end = time.monotonic() + watchdog
    stable = 0
    while stable < 5:
        session.pump(0.005)
        try:
            state = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[0]
            call = Path(f"/proc/{pid}/syscall").read_text().split()[0]
        except (OSError, IndexError):
            return False
        stable = stable + 1 if state == "S" and call in ("2", "257") and session.foreground() == pid else 0
        if time.monotonic() > end:
            return False
    return True


def quiet(session, polls=10):
    """Observed state unchanged for `polls` 5 ms polls (nothing waits on a clock beyond the poll)."""
    last, stable = None, 0
    while stable < polls:
        session.pump(0.005)
        now = (session.inq(), session.output_bytes, str(termios.tcgetattr(session.master)))
        stable = stable + 1 if now == last else 0
        last = now


def open_gate(workdir):
    fd = os.open(f"{workdir}/gate", os.O_WRONLY)
    os.write(fd, b"\n")
    os.close(fd)


# ---- senders, split so the controller can open the gate between the write and the sender's wait

def send_plain(session, content):
    session.write(frame(session, content))
    return "delivered", {}, lambda w=0: None


def send_vlnext_nl(session, content):
    status, detail = literal.c_vlnext_nl(session, content)
    return status, detail, lambda w=0: None


def send_extproc(session, content):
    before = termios.tcgetattr(session.master)
    if before[3] & termios.ICANON and max(len(line) for line in content.split(b"\n")) > CANON_MAX:
        return "refused", {"reason": "line-over-4095"}, lambda w=0: None
    attrs = list(before)
    attrs[3] |= EXTPROC
    termios.tcsetattr(session.master, termios.TCSANOW, attrs)
    session.write(frame(session, content))
    detail = {}

    def finish(watchdog):
        """A sender waits until the kernel has processed the paste, then clears only its own bit."""
        detail["sender_saw_processed"] = session.settle(watchdog)
        now = termios.tcgetattr(session.master)
        detail["reader_changed_settings"] = now != attrs
        if now[3] & EXTPROC:
            now[3] &= ~EXTPROC
            termios.tcsetattr(session.master, termios.TCSANOW, now)
        else:
            detail["extproc_cleared_by_reader"] = True
    return "delivered", detail, finish


SENDERS = {"plain": send_plain, "vlnext-nl": send_vlnext_nl, "extproc": send_extproc}


def run_trial(row, reader, transition, content, sender, workroot, release, frame_as="observed"):
    shell, command, commit, kind = READERS[reader]
    workdir = tempfile.mkdtemp(dir=workroot)
    os.mkfifo(f"{workdir}/gate")
    session = Session(shell, workdir)
    line = typed_line(reader, transition, workdir)
    try:
        if not session.settle(10):
            row.update(outcome="invalid", note="shell never settled")
            return row
        base = len(session.statuses())
        row["typed"] = line.decode()
        session.write(line + b"\r")
        if not gate_blocked(session, session.pid):
            row.update(outcome="invalid", note="the shell never blocked at the gate")
            return row
        row["settings_inspected"] = settings(termios.tcgetattr(session.master))
        row["bracketed"] = session.bracketed
        if frame_as == "expected" and reader in BRACKETED:
            session.bracketed = True  # the sender frames for the mode the reader will have, not the one it sees
        row["framed"] = session.bracketed
        session.write(FILLER)
        quiet(session)
        row["queue_full"] = session.inq() >= FILL
        status, detail, finish = SENDERS[sender](session, content)
        row["delivery"], row["detail"] = status, detail
        quiet(session)
        row["queue_after_send"] = session.inq()
        if release == "late":
            finish(0.5)
        open_gate(workdir)
        if release == "early":
            finish(5)
        if not session.settle(5):
            row["note"] = "reader never settled after release"
        row["settings_before_commit"] = settings(termios.tcgetattr(session.master))
        setup = (line, FILLER[:-1])
        lines_b = lines_of(session, shell)
        n_before = len(session.statuses())
        for key in commit if status == "delivered" else [b"\x03"]:
            session.write(key)
            session.settle(3)
        finished = session.wait_status(max(base + 1, n_before + 1))
        session.settle(1)
        row["settings_final"] = settings(termios.tcgetattr(session.master))
        lines = lines_of(session, shell)
        statuses = session.statuses()[base:]
        # The typed line (and, for an editor, the filler) belong to the setup: their prompts log statuses
        # before the paste is read; line readers consume the filler themselves.
        n_setup = sum(x in setup for x in lines_b) if kind == "accepted" else 0
        st_before, st_after = statuses[n_setup:n_before - base], statuses[n_before - base:]
        if kind == "accepted":
            unsubmitted = [x for x in lines_b if x not in setup]
            after = [x for x in lines[len(lines_b):] if x not in setup]
            value = b"\n".join(after) if after else None
        else:
            unsubmitted = [x for x in lines if x != line]
            out = Path(workdir, "out")
            value = out.read_bytes() if out.exists() else None
            if reader == "cat" and value is not None and value.startswith(FILLER):
                value = value[len(FILLER):]
        if status != "delivered":
            unsubmitted, st_before, st_after = [], [], []
        row.update(statuses_before_commit=st_before, statuses_after_commit=st_after,
                   value=None if value is None else describe(value),
                   value_text=None if value is None else esc(value),
                   unsubmitted_lines=[esc(x) for x in unsubmitted], finished=finished,
                   output_tail=esc(bytes(session.output[-240:])), output_bytes=session.output_bytes,
                   outcome=judge(kind, content, value, unsubmitted, st_before, st_after, finished, status))
        return row
    finally:
        session.close()
        shutil.rmtree(workdir, ignore_errors=True)


BRACKETED = ("bash-read-e", "bash-editor", "zsh-editor")  # readers that enable bracketed paste when they read


def hist(variant, transition):
    return "held" + (f"-{variant}" if variant else "") + f"-{transition}"


def trial(reader, transition, payload, sender, workroot, release, frame_as):
    variant = "-".join(v for v in (("framed" if frame_as == "expected" else ""), ("late" if release == "late" else "")) if v)
    row = {"history": hist(variant, transition), "variant": variant, "transition": transition, "reader": reader, "payload": payload, "comparator": sender,
           "release": release, "content": describe(PAYLOADS[payload]), "kernel": os.uname().release,
           "system": os.uname().sysname}
    return run_trial(row, reader, transition, PAYLOADS[payload], sender, workroot, release, frame_as)


# ---- derived rows

def majority(rows, key):
    cell = {}
    for r in rows:
        cell.setdefault(key(r), []).append(r["outcome"])
    return {k: max(set(v), key=v.count) for k, v in cell.items()}


def derive(paths, evidence, primary=False):
    """Per reader and transition, over the payloads that fit one line:
      best-existing   the held-delivery cell under the strongest existing sender, chosen from the
                      settings the sender saw: vlnext-nl where it delivers, else extproc, else refused;
      kernel-literal  deduction: the bytes arrive as data whatever the reader changes, so the outcome is
                      what the best existing sender gets in the no-change control for the same reader
                      (the same bytes in the same hold; the reader's own interpretation is unchanged);
    and the payloads where the deduction is literal and best-existing is not."""
    rows = load(paths, primary)
    cell = majority(rows, lambda r: (r["reader"], r["history"], r["payload"], r["comparator"]))
    inspected = {}
    for r in rows:
        inspected.setdefault((r["reader"], r["history"]), r)
    payloads = [p for p in PAYLOADS if len(PAYLOADS[p]) <= CANON_MAX]

    def best(reader, history, payload):
        v = cell.get((reader, history, payload, "vlnext-nl"))
        e = cell.get((reader, history, payload, "extproc"))
        return v if v not in (None, "refused") else (e if e not in (None, "refused") else "refused")
    print("\t".join(["system", "history", "reader", "reader_settings", "comparator", "trials", *OUTCOMES,
                     "not_literal_payloads", "evidence_class", "evidence"]))
    for reader in READERS:
        for history in sorted({h for (r, h) in inspected if r == reader}):
            rep = inspected[(reader, history)]
            control = hist(rep.get("variant", ""), "noop")
            if (reader, control) not in inspected:
                continue
            outs = {"best-existing": {p: best(reader, history, p) for p in payloads},
                    "kernel-literal": {p: best(reader, control, p) for p in payloads}}
            for name, outcome in outs.items():
                counts = {o: sum(x == o for x in outcome.values()) for o in OUTCOMES}
                notes = " ".join(f"{p}={o}" for p, o in outcome.items() if o != "literal") or "-"
                if name == "kernel-literal":
                    gain = [p for p in payloads if outs["kernel-literal"][p] == "literal"
                            and outs["best-existing"][p] != "literal"]
                    notes += " | literal only here: " + (" ".join(gain) if gain else "none")
                print("\t".join([rep.get("system", "Linux"), history.replace("held", "held-derived", 1), reader,
                                 mode(rep), name, str(len(outcome)), *(str(counts[o]) for o in OUTCOMES), notes,
                                 "measured cells combined" if name == "best-existing" else "deduction",
                                 evidence]))


def load(paths, primary=False):
    """primary: the readers that enable bracketed paste are taken from the framed rows (the sender frames
    as the reader expects, as in the WP3 matrix); every other reader is taken as observed. Framed rows
    then carry the unframed history names."""
    rows = [json.loads(line) for p in paths for line in Path(p).read_text().splitlines() if line.strip()]
    for r in rows:  # the first rows were written before these fields existed
        r.setdefault("variant", "")
        r.setdefault("transition", r["history"].removeprefix("held-"))
    if not primary:
        return rows
    out = []
    for r in rows:
        if r["reader"] in BRACKETED:
            if r.get("variant") != "framed":
                continue
            r = {**r, "variant": "", "history": hist("", r["transition"])}
        elif r.get("variant"):
            continue
        out.append(r)
    return out


def report(paths, matrix_paths, primary=False):
    """Cell counts for the notes. A cell is (reader, transition, payload); its outcome is the majority
    over repetitions. Prints to stdout; nothing is written."""
    rows = load(paths, primary)
    reps = {}
    for r in rows:
        reps.setdefault((r["reader"], r["history"], r["payload"], r["comparator"]), []).append(r["outcome"])
    cell = {k: max(set(v), key=v.count) for k, v in reps.items()}
    unstable = sorted(k for k, v in reps.items() if len(set(v)) > 1)
    payloads = [p for p in PAYLOADS if len(PAYLOADS[p]) <= CANON_MAX]
    transitions = sorted({r["history"] for r in rows})
    variant_of = {r["history"]: r.get("variant", "") for r in rows}
    pairs = sorted({(r["reader"], r["history"]) for r in rows}, key=lambda x: (list(READERS).index(x[0]), x[1]))

    def sender(reader, history, payload, name):
        return cell.get((reader, history, payload, name))

    def best(reader, history, payload):
        v, e = sender(reader, history, payload, "vlnext-nl"), sender(reader, history, payload, "extproc")
        return v if v not in (None, "refused") else (e if e not in (None, "refused") else "refused")

    def broker(reader, history, payload):
        if any((b < 0x20 and b not in (9, 10)) or b == 0x7f for b in PAYLOADS[payload]):
            return "refused"
        return sender(reader, history, payload, "plain")
    print(f"rows {len(rows)}; cells {len(reps)}; trials per cell {sorted({len(v) for v in reps.values()})}; "
          f"cells whose repetitions disagree {len(unstable)}; invalid {sum(r['outcome'] == 'invalid' for r in rows)}")
    print(f"hold verified (queue full before and after the send): "
          f"{sum(r.get('queue_full') and r.get('queue_after_send', 0) >= FILL for r in rows)}/{len(rows)}")
    print()
    print("sender outcomes over (reader, payload) cells, per transition")
    senders = ["plain", "vlnext-nl", "extproc", "broker", "best-existing", "kernel-literal"]
    gains, safety = [], []
    for history in transitions:
        ps = [(r, h) for (r, h) in pairs if h == history]
        counts = {who: {o: 0 for o in OUTCOMES} for who in senders}
        for reader, _ in ps:
            for payload in payloads:
                outs = {"plain": sender(reader, history, payload, "plain"),
                        "vlnext-nl": sender(reader, history, payload, "vlnext-nl"),
                        "extproc": sender(reader, history, payload, "extproc"),
                        "broker": broker(reader, history, payload),
                        "best-existing": best(reader, history, payload),
                        "kernel-literal": best(reader, hist(variant_of[history], "noop"), payload)}
                for who, o in outs.items():
                    if o:
                        counts[who][o] += 1
                b, k = outs["best-existing"], outs["kernel-literal"]
                if k == "literal" and b != "literal":
                    gains.append((history, reader, payload, b, outs["vlnext-nl"], outs["extproc"]))
                if b in ("unsafe", "interrupted", "stalled") and k not in ("unsafe", "interrupted", "stalled"):
                    safety.append((history, reader, payload, b, k))
        print(history, "cells", len(ps) * len(payloads))
        for who in senders:
            print(f"   {who:<15}", " ".join(f"{o}={counts[who][o]}" for o in OUTCOMES[:-1]))
    print()
    print(f"cells where kernel literal (deduced) is literal and best-existing is not: {len(gains)}")
    for g in gains:
        print("  ", *g)
    neither = [g for g in gains if g[4] != "literal" and g[5] != "literal"]
    print(f"  of which neither VLNEXT nor EXTPROC is literal (the sender cannot get it by choosing the other): {len(neither)}")
    for g in neither:
        print("  ", *g)
    print(f"cells where best-existing is unsafe/interrupted/stalled and the deduced kernel outcome is not: {len(safety)}")
    for g in safety:
        print("  ", *g)
    if matrix_paths:
        mrows = load(matrix_paths)
        mcell = majority(mrows, lambda r: (r["reader"], r["payload"], r["comparator"]))
        agree = total = 0
        diffs = []
        for reader, history in pairs:
            if not history.endswith("-noop"):
                continue
            for payload in payloads:
                v = mcell.get((reader, payload, "vlnext-nl"), mcell.get((reader, payload, "vlnext")))
                e = mcell.get((reader, payload, "extproc"))
                m = v if v not in (None, "refused") else (e if e not in (None, "refused") else "refused")
                h = best(reader, history, payload)
                total += 1
                agree += m == h
                if m != h:
                    diffs.append((reader, payload, m, h))
        print()
        print(f"no-change control against the WP3 matrix (best existing sender): {agree}/{total} cells agree")
        for d in diffs:
            print("  ", *d)
    print()
    print("unstable cells:", len(unstable))
    for k in unstable[:60]:
        print("  ", *k, reps[k])


def main(argv):
    def opt(name, default):
        return argv[argv.index(name) + 1] if name in argv else default
    if argv[:1] == ["tsv"]:
        literal.tsv(argv[2:], argv[1])
        return 0
    primary = "--primary" in argv
    argv = [a for a in argv if a != "--primary"]
    if argv[:1] == ["report"]:
        split = argv.index("--matrix") if "--matrix" in argv else len(argv)
        report(argv[1:split], argv[split + 1:], primary)
        return 0
    if argv[:1] == ["derive"]:
        derive(argv[2:], argv[1], primary)
        return 0
    if argv[:1] != ["run"]:
        print(__doc__)
        return 2
    out = Path(opt("--out", "held-rows.jsonl"))
    reps = int(opt("--reps", "1"))
    release = opt("--release", "early")
    frame_as = opt("--frame", "observed")
    readers = opt("--readers", ",".join(READERS)).split(",")
    transitions = opt("--transitions", ",".join(TRANSITIONS)).split(",")
    payloads = opt("--payloads", ",".join(p for p in PAYLOADS if len(PAYLOADS[p]) <= CANON_MAX)).split(",")
    senders = opt("--comparators", ",".join(SENDERS)).split(",")
    workroot = tempfile.mkdtemp(prefix="held-")
    with out.open("a") as sink:
        for _ in range(reps):
            for reader, transition in cells(readers, transitions):
                for payload in payloads:
                    for sender in senders:
                        row = trial(reader, transition, payload, sender, workroot, release, frame_as)
                        sink.write(json.dumps(row) + "\n")
                        sink.flush()
                        print(reader, transition, payload, sender, row["outcome"], flush=True)
    shutil.rmtree(workroot, ignore_errors=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
