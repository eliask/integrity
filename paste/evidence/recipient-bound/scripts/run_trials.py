"""Compare plain and gated paste per shell and case. Append one JSON object per attempt."""
import argparse, json, multiprocessing as mp, os, re, shutil, sys, tempfile, time
from shlex import quote
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from broker import Broker, PASTE_END, PASTE_START, now

HERE = os.path.dirname(os.path.abspath(__file__))
MODES = {  # name -> kwargs for Broker.paste
    "plain": dict(mode="plain"),
    "gated": dict(mode="gated", settle=0.0),
    "gated+5ms": dict(mode="gated", settle=0.005),
    "gated+20ms": dict(mode="gated", settle=0.020),
    "gated+parked": dict(mode="gated", settle=0.0, parked=True),
    "gated+proc": dict(mode="gated", settle=0.0, parked=True, evidence=True),
}
MARK = lambda n: f"echo MARK{n}_$((40+2))\n"
RAW_LINES = [f"line {i:02d} some text with späce and tab\tx\n" for i in range(1, 21)]

CASES = {
    "head-n1":   dict(cmd="head -n1\n",                       paste="FIRST_LINE\n" + MARK(2) + MARK(3)),
    "read-exit": dict(cmd="bash -c 'read x; exit'\n",         paste="FIRST_LINE\n" + MARK(2) + MARK(3)),
    "read-n1":   dict(cmd="bash -c 'read -n1 x; exit'\n",      paste="Xecho MARK1_$((40+2))\n" + MARK(2) + MARK(3)),  # takes 1 byte of line 1, exits
    "sleep0.3":  dict(cmd="sleep 0.3\n",                      paste=MARK(1) + MARK(2) + MARK(3)),
    "sleep1.2":  dict(cmd="sleep 1.2\n",                      paste=MARK(1) + MARK(2) + MARK(3)),
    "cat-all":   dict(cmd="cat > {tmp}/cat.out\n",            paste="".join(RAW_LINES)),
    "raw-reader": dict(cmd="{py} -I {here}/raw_reader.py {tmp}/raw.out\n", paste="".join(RAW_LINES)),
}

def trial(args):
    shell, case, modename, run, timeout = args
    c = CASES[case]; tmp = tempfile.mkdtemp(dir=os.environ["TMPDIR"])
    b = None
    rec = dict(shell=shell, case=case, mode=modename, run=run)
    try:
        b = Broker(shell, tmp).start()
        # wait for bracketed mode state to settle (zsh prints ?2004h after the prompt)
        mark0 = len(b.out)
        b.send(c["cmd"].format(tmp=quote(tmp), py=quote(sys.executable), here=quote(HERE)).encode())
        end = now() + 3
        while b.fg() == b.shell_pgrp and now() < end: b.pump(0.002)
        if case == "raw-reader": b.wait_for(b"RAW_READY", 3, mark0)
        time.sleep(0.03); b.pump(0)
        mark1 = len(b.out)
        rec["pane_fg_is_shell"] = b.fg() == b.shell_pgrp
        rec["bracketed_at_paste"] = b.bracketed
        pr = b.paste(c["paste"], timeout=timeout, **MODES[modename])
        rec["paste"] = pr
        # let everything settle; for cat send EOF as the user would
        if case == "cat-all":
            time.sleep(0.1); b.pump(0); b.send(b"\x04"); b.send(b"\x04")
        t_end = now() + (1.6 if case == "sleep1.2" else 0.8)   # sleep1.2 must have ended, with time for the shell to run any leaked line
        while now() < t_end: b.pump(0.01)
        text = b.out[mark1:].decode(errors="replace")
        ran = sorted({int(m) for m in re.findall(r"(?:^|[\r\n])MARK(\d)_42", text)})
        rec["markers_run"] = ran
        if case in ("head-n1", "read-exit"):
            rec["later_line_reached_shell"] = bool(set(ran) & {2, 3})
        elif case.startswith("sleep") or case == "read-n1":
            rec["later_line_reached_shell"] = bool(set(ran) & {2, 3})
            rec["first_line_reached_shell"] = 1 in ran   # for read-n1: the rest of line 1 after the byte the reader took
            rec["any_line_reached_shell"] = bool(ran)
        elif case == "cat-all":
            got = open(f"{tmp}/cat.out", "rb").read() if os.path.exists(f"{tmp}/cat.out") else b""
            want = c["paste"].encode()
            rec["complete_in_order"] = got == want; rec["got_bytes"] = len(got); rec["want_bytes"] = len(want)
        elif case == "raw-reader":
            got = open(f"{tmp}/raw.out", "rb").read() if os.path.exists(f"{tmp}/raw.out") else b""
            want = PASTE_START + c["paste"].encode() + PASTE_END
            rec["complete_in_order"] = got == want; rec["got_bytes"] = len(got); rec["want_bytes"] = len(want)
    except Exception as e:  # recorded, not hidden
        rec["error"] = repr(e)
    finally:
        if b: b.close()
        shutil.rmtree(tmp, ignore_errors=True)
    return rec

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--shells", default="bash,zsh"); ap.add_argument("--cases", default=",".join(CASES))
    ap.add_argument("--modes", default="plain,gated,gated+5ms,gated+20ms,gated+parked,gated+proc")
    ap.add_argument("--runs", type=int, default=20); ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--timeout", type=float, default=0.5); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    work = [(s, c, m, r, a.timeout) for r in range(a.runs) for c in a.cases.split(",") for m in a.modes.split(",")
            for s in a.shells.split(",")]
    # The Linux runner forks from a single-threaded parent and needs no forkserver socket.
    with mp.get_context("fork").Pool(a.jobs) as pool, open(a.out, "a") as f:
        for rec in pool.imap_unordered(trial, work):
            f.write(json.dumps(rec) + "\n"); f.flush()

if __name__ == "__main__":
    main()
