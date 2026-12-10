"""Time the shell's return to the foreground after a write to `head -n1`.

When a queue count above zero is visible, also time the queue's return to zero.
"""
import argparse, json, os, shutil, sys, tempfile, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from broker import Broker, now

def one(shell, tmp):
    b = Broker(shell, tmp).start()
    try:
        b.send(b"head -n1\n")
        while b.fg() == b.shell_pgrp: b.pump(0.001)
        time.sleep(0.05); b.pump(0); pg0 = b.fg()
        b.send(b"FIRST\n"); t0 = now(); t_seen = t_cons = t_fg = None
        while now() - t0 < 1:
            n = b.inq(); t = now()
            if n > 0 and t_seen is None: t_seen = t
            if t_seen and n == 0 and t_cons is None: t_cons = t
            if b.fg() != pg0: t_fg = now(); break
        r = lambda a, b: round((a - b) * 1e3, 3) if a and b else None
        return dict(shell=shell, ms_write_to_consumed=r(t_cons, t0), ms_write_to_fg_changed=r(t_fg, t0),
                    ms_consumed_to_fg_changed=r(t_fg, t_cons))
    finally:
        b.close()

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--runs", type=int, default=100); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    with open(a.out, "a") as f:
        for shell in ("bash", "zsh"):
            for r in range(a.runs):
                tmp = tempfile.mkdtemp(dir=os.environ["TMPDIR"])
                rec = one(shell, tmp); rec["run"] = r; shutil.rmtree(tmp, ignore_errors=True)
                f.write(json.dumps(rec) + "\n")
