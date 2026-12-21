"""Campaign driver for the held-variant measurement: campaign.py's trial runner with the deferred preregistration's
trial list, seed and arms, plus the eight targeted probe rows.

    python3 -I campaign_held.py list --trials trials.tsv
    python3 -I campaign_held.py run --trials trials.tsv --arm ARM --queue Q --start S --count N [--shard j/J] --out FILE

Runs inside the guest next to campaign.py, literal.py, held.py, observe.py, trials.tsv (the deferred preregistration's)
and calibration-held.tsv (the frozen calibration subset). Everything but the schedule and the probe rows is
campaign.py, unchanged: the prototype sender (one insertion, ENOSPC never retried, EAGAIN retried, short writes
continued), the judge, the deadlines, the trace and the stop conditions. The first campaign's `prototype-held` arm
becomes `deferred-held` and `split-newline-control` here; both dispatch to the same sender. The sender can now find a
canonical request admitted and waiting where it was refused; it returns at once either way, so nothing in it changes.

Seed 20261221 shuffles each block's (cell, repetition) pairs; a block is one arm at one queue level.

Probe rows (arm probe-*, reader cat, one trial per repetition) observe one property each and label it with the
vocabulary of trials.tsv; `observation` keeps the evidence. Criteria, fixed here:
  boundary    admitted: the whole wire accepted, nothing processed at the gate, and the reader later reads
              filler + begun line + paste + the commit newline. refused: ENOSPC, nothing accepted, no pending byte,
              read queue unchanged, and the reader reads filler + begun line + newline only.
  ordering    in-order: the paste is held at the gate; once released it arrives after the earlier filler line and
              before an ordinary line written afterwards, contiguous: filler + paste + "after\\n" + newline.
  flush       discarded: TCIFLUSH on the slave while held leaves (pending, flip, read queue) = (0, 0, 0); an ordinary
              line written afterwards is the only thing the reader reads.
  hangup      cancelled: TIOCVHANGUP on the slave while held leaves no pending byte on the master; the reopened slave
              holds nothing of the filler or the paste and delivers a later ordinary byte intact.
  no-progress held: the reader does not read for the window; the request returned within 0.5 s with the whole wire
              accepted, nothing processed, a second request got EAGAIN, the state did not change, and kernel worker
              CPU (kworker and ksoftirqd ticks) over a 3 s held window is at most 5% of one CPU; the idle baseline of an
              equal window before the request is recorded beside it.
  concurrent-typing, release-race: no prediction; the label summarises what the reader read and `observation` has the rest.
              release-race repetition 1 flushes the slave at once after the gate opens, repetition 2 hangs it up at
              once, repetition 3 flushes 5 ms after the gate opens.
"""

import errno
import fcntl
import os
import shutil
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import campaign  # noqa: E402
import held  # noqa: E402
import literal  # noqa: E402

campaign.SEED = 20261221
LEVELS = campaign.LEVELS
PROBES = ("probe-boundary", "probe-ordering", "probe-flush", "probe-hangup", "probe-no-progress",
          "probe-concurrent-typing", "probe-release-race")
campaign.BLOCK_ORDER = ([("calibration-stock", q) for q in ("-",) + LEVELS] + [("calibration-held", q) for q in ("-",) + LEVELS] +
                        [("deferred-held", q) for q in LEVELS] +
                        [("split-newline-control", q) for q in ("fill:4090", "fill:4000+typed:90")] +
                        [(p, q) for p in PROBES for q in ("fill:5+typed:4090", "fill:4+typed:4091", "fill:4090", "fill:4095")])
TIOCVHANGUP = 0x5437
WINDOW = 3.0   # seconds of observation in the no-progress probe
_read_trials, _schedule = campaign.read_trials, campaign.schedule


def read_trials(path):
    """The deferred trial list, then the frozen calibration subset (next to this file)."""
    return _read_trials(path) + _read_trials(str(HERE / "calibration-held.tsv"))


def schedule(trials_path, only_rep=None, label=None):
    blocks = _schedule(trials_path, only_rep, label)
    for specs in blocks.values():
        for spec in specs:
            if spec["arm"] in ("deferred-held", "split-newline-control"):
                spec["via"] = "prototype-held"
    return blocks


campaign.read_trials, campaign.schedule = read_trials, schedule
_run_matrix_spec = campaign.run_matrix_spec


# ---- probe rows

def kernel_ticks():
    """Clock ticks used so far by every kworker and ksoftirqd thread."""
    total = 0
    for p in Path("/proc").iterdir():
        if p.name.isdigit():
            try:
                stat = (p / "stat").read_text()
                comm = stat[stat.index("(") + 1:stat.rindex(")")]
                if comm.startswith(("kworker", "ksoftirqd")):
                    f = stat.rsplit(")", 1)[1].split()
                    total += int(f[11]) + int(f[12])
            except (OSError, ValueError, IndexError):
                pass
    return total


def vhangup(path):
    code = ("import fcntl,os,sys; fd=os.open(sys.argv[1], os.O_RDWR|os.O_NOCTTY); fcntl.ioctl(fd, %d)" % TIOCVHANGUP)
    run = subprocess.run(["sudo", "-n", sys.executable, "-I", "-c", code, path], capture_output=True, text=True, timeout=10)
    return run.returncode == 0, run.stderr.strip()


def release(session, workdir, commit):
    """Open the gate, let the reader read, send the reader's commit keys, return what cat wrote."""
    held.open_gate(workdir)
    session.settle(5)
    for key in commit:
        session.write(key)
        session.settle(3)
    session.settle(1)
    out = Path(workdir, "out")
    return out.read_bytes() if out.exists() else None


def wait_pending_zero(session, limit=5.0):
    end = time.monotonic() + limit
    st = campaign.lit_state(session.master)
    while st is not None and st[0] and time.monotonic() < end:
        session.pump(0.005)
        st = campaign.lit_state(session.master)
    return st


def reopened_slave_check(session, path):
    """After a hangup: reopen the slave raw, report what it holds, then write one ordinary byte and read it."""
    obs = {}
    try:
        fd = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    except OSError as exc:
        return {"reopen_error": errno.errorcode.get(exc.errno, exc.errno)}
    try:
        attrs = termios.tcgetattr(fd)
        attrs[0] = attrs[1] = attrs[2] = 0
        attrs[3] = 0
        attrs[6][termios.VMIN], attrs[6][termios.VTIME] = 1, 0
        termios.tcsetattr(fd, termios.TCSANOW, attrs)
        obs["lit_after_hangup"] = campaign.lit_state(session.master)
        buf = bytearray(4)
        fcntl.ioctl(fd, termios.FIONREAD, buf, True)
        obs["fionread"] = int.from_bytes(buf, sys.byteorder)
        try:
            obs["first_read"] = os.read(fd, 8192)[:40].decode("latin-1")
        except OSError as exc:
            obs["first_read"] = errno.errorcode.get(exc.errno, exc.errno)
        try:
            os.write(session.master, b"z")
            time.sleep(0.1)
            obs["later_byte"] = os.read(fd, 8192).decode("latin-1")
        except OSError as exc:
            obs["later_byte"] = errno.errorcode.get(exc.errno, exc.errno)
    finally:
        os.close(fd)
    return obs


def probe_trial(spec, workroot):
    """One repetition of a targeted probe row. Returns (row, ctx)."""
    arm, queue, paste, rep = spec["arm"], spec["queue"], spec["paste"], spec["rep"]
    shell, command, commit, kind = literal.READERS["cat"]
    content = literal.PAYLOADS[paste]
    workdir = tempfile.mkdtemp(dir=workroot)
    os.mkfifo(f"{workdir}/gate")
    row = campaign.base_row(spec)
    campaign.CUR = ctx = campaign.Ctx("cat", queue)
    session = literal.Session(shell, workdir)
    filler, prefix = ctx.filler, ctx.prefix
    obs = {}
    try:
        if not session.settle(10):
            ctx.setup_invalid = "shell never settled"
            return campaign.judged(row, ctx), ctx
        session.write(held.typed_line("cat", "noop", workdir, skip=False) + b"\r")
        if not held.gate_blocked(session, session.pid):
            ctx.setup_invalid = "the shell never blocked at the gate"
            return campaign.judged(row, ctx), ctx
        session.write(filler + prefix)
        held.quiet(session)
        path = os.ptsname(session.master)
        base = None
        if arm == "probe-no-progress":
            t0 = kernel_ticks()   # the idle baseline: an equal window before the request, queue written, reader blocked
            end = time.monotonic() + WINDOW
            while time.monotonic() < end:
                session.pump(0.01)
            base = kernel_ticks() - t0
            obs["idle_ticks"] = base
        status, detail, finish = campaign.send_prototype(session, content)
        if ctx.setup_invalid:
            return campaign.judged(row, ctx), ctx
        d = ctx.detail
        wire = d.get("wire_len", len(content))
        acc = d.get("accepted", 0)
        calls = d.get("calls") or []
        first = calls[0][2] if calls else None
        gate = d.get("state_at_gate")
        start = next((x[0] for x in ctx.trace.records["admission"] if x[1] == "settings"), None)
        obs.update(status=status, wire=wire, accepted=acc, first_call=first, state_before=d.get("state_before_admission"),
                   state_at_gate=gate, processed_at_gate=d.get("processed_at_gate"),
                   admit_ms=calls[0][0] - start if calls and start is not None else None)
        label = "other"
        if arm == "probe-boundary":
            value = release(session, workdir, commit)
            obs["value_text"] = None if value is None else literal.esc(value)[:200]
            if status == "delivered" and acc == wire and d.get("processed_at_gate") == 0:
                label = "admitted" if value == filler + prefix + content + b"\n" else "other"
            elif status == "refused" and acc == 0 and first == -errno.ENOSPC and gate and gate[0] == 0 and gate[2] == len(filler) + len(prefix):
                label = "refused" if value == filler + prefix + b"\n" else "other"
        elif arm == "probe-ordering":
            held.open_gate(workdir)
            st = wait_pending_zero(session)
            obs["state_after_release"] = st
            session.write(b"after\n")
            session.settle(5)
            for key in commit:
                session.write(key)
                session.settle(3)
            session.settle(1)
            out = Path(workdir, "out")
            value = out.read_bytes() if out.exists() else None
            obs["value_text"] = None if value is None else literal.esc(value)[:200]
            held_at_gate = status == "delivered" and acc == wire and d.get("processed_at_gate") == 0
            label = "in-order" if held_at_gate and value == filler + content + b"after\n" + b"\n" else "other"
        elif arm == "probe-flush":
            termios.tcflush(session.slave, termios.TCIFLUSH)
            session.pump(0.05)
            after = ctx.settled_state()
            buf = bytearray(4)
            fcntl.ioctl(session.slave, termios.FIONREAD, buf, True)
            obs.update(state_after_flush=after, fionread_after_flush=int.from_bytes(buf, sys.byteorder))
            session.write(b"later\n")
            held.quiet(session)
            value = release(session, workdir, commit)
            obs["value_text"] = None if value is None else literal.esc(value)[:200]
            label = "discarded" if (acc == wire and after == (0, 0, 0) and value == b"later\n\n") else "other"
        elif arm == "probe-hangup":
            ok, err = vhangup(path)
            obs["vhangup"] = ok or err
            session.pump(0.2)
            obs.update(reopened_slave_check(session, path))
            out = Path(workdir, "out")
            seen = out.read_bytes() if out.exists() else b""
            obs["reader_output"] = literal.esc(seen)[:80]
            lit_after = obs.get("lit_after_hangup")
            clean = (lit_after is None or lit_after[0] == 0) and obs.get("fionread") == 0 and obs.get("later_byte") == "z"
            label = "cancelled" if ok and acc == wire and clean and not seen else "other"
        elif arm == "probe-no-progress":
            limit = int(0.05 * WINDOW * os.sysconf("SC_CLK_TCK"))
            t1 = kernel_ticks()
            r2 = campaign.lit(session.master, b"X")
            end = time.monotonic() + WINDOW
            while time.monotonic() < end:
                session.pump(0.01)
            ticks = kernel_ticks() - t1
            after = campaign.lit_state(session.master)
            obs.update(second_request=r2, held_ticks=ticks, ticks_limit=limit, window_s=WINDOW, state_after_window=after)
            value = release(session, workdir, commit)
            obs["value_text"] = None if value is None else literal.esc(value)[:200]
            fast = obs["admit_ms"] is not None and obs["admit_ms"] <= 500
            same = after == gate
            label = "held" if (status == "delivered" and acc == wire and fast and d.get("processed_at_gate") == 0
                               and r2 == -errno.EAGAIN and same and ticks <= limit) else "other"
        elif arm == "probe-concurrent-typing":
            session.write(b"typed\n")
            held.quiet(session)
            obs["state_after_typing"] = ctx.settled_state()
            value = release(session, workdir, commit)
            obs["value_text"] = None if value is None else literal.esc(value)[:200]
            v = value or b""
            i_run, i_typ = v.find(content), v.find(b"typed")
            label = ("run-then-typed" if 0 <= i_run < i_typ else "typed-then-run" if 0 <= i_typ < i_run
                     else "run-only" if i_run >= 0 else "typed-only" if i_typ >= 0 else "neither")
            if not (status == "delivered" and acc == wire):
                label = "not-admitted:" + label
        elif arm == "probe-release-race":
            mode, delay = {1: ("flush", 0.0), 2: ("hangup", 0.0), 3: ("flush", 0.005)}[rep]
            held.open_gate(workdir)
            time.sleep(delay)
            if mode == "flush":
                termios.tcflush(session.slave, termios.TCIFLUSH)
            else:
                obs["vhangup"] = vhangup(path)
            if mode == "flush":
                session.settle(3)
            else:
                time.sleep(0.3)   # the slave is hung up: settle() would read it
            obs["state_after_race"] = campaign.lit_state(session.master)
            if mode == "flush":
                for key in commit:
                    session.write(key)
                    session.settle(2)
            out = Path(workdir, "out")
            value = out.read_bytes() if out.exists() else b""
            obs["value_text"] = literal.esc(value)[:200]
            own = set(content) - set(filler) - set(b"\n")   # bytes only the paste has
            piece = "run-delivered" if content in value else "run-partial" if any(bytes([b]) in value for b in own) else "run-absent"
            label = f"{mode}@{int(delay * 1000)}ms:{piece}"
            if mode == "hangup":
                obs.update(reopened_slave_check(session, path))
        row.update(observed=label, observation=obs)
        finish(0)
        ctx.final()
        return campaign.judged(row, ctx), ctx
    finally:
        try:
            ctx.final()
        except Exception:
            pass
        session.close()
        shutil.rmtree(workdir, ignore_errors=True)


def run_matrix_spec(spec, workroot):
    if spec["arm"].startswith("probe-"):
        row, ctx = probe_trial(spec, workroot)
        row["detail"] = ctx.detail if ctx else None
        return row, ctx
    return _run_matrix_spec(spec, workroot)


campaign.run_matrix_spec = run_matrix_spec


if __name__ == "__main__":
    raise SystemExit(campaign.main(sys.argv[1:]))
