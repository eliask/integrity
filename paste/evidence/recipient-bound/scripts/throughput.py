"""Time the paste call and any wait for readable bytes on the slave to drain."""
import argparse, json, os, shutil, sys, tempfile, time
from shlex import join, quote
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from broker import Broker, now
from run_trials import MODES, HERE

def one(shell, target, mode, nlines, tmp):
    text = "".join(f"line {i:04d} " + "x" * 50 + "\n" for i in range(nlines))
    b = Broker(shell, tmp).start()
    try:
        if target == "raw-reader":
            command = join([sys.executable, "-I", f"{HERE}/raw_reader.py", f"{tmp}/raw.out"])
            b.send(f"{command}\n".encode()); b.wait_for(b"RAW_READY", 3)
        elif target == "cat":
            output = quote(f"{tmp}/cat.out")
            b.send(f"cat > {output}\n".encode())
            end = now() + 3
            while b.fg() == b.shell_pgrp and now() < end: b.pump(0.002)
        time.sleep(0.05); b.pump(0)
        t0 = now()
        r = b.paste(text, timeout=2.0, **MODES[mode])
        while b.inq() > 0 and now() - t0 < 30: b.pump(0.0005)
        t = now() - t0
        return dict(shell=shell, target=target, mode=mode, lines=nlines, seconds=round(t, 4), aborted=r["aborted"],
                    sent_pieces=r["sent_pieces"], pieces=r["pieces"])
    finally:
        b.close()

if __name__ == "__main__":
    ap = argparse.ArgumentParser(); ap.add_argument("--reps", type=int, default=5); ap.add_argument("--out", required=True)
    a = ap.parse_args()
    combos = [("bash", "raw-reader"), ("bash", "cat"), ("bash", "prompt"), ("zsh", "prompt")]
    with open(a.out, "a") as f:
        for shell, target in combos:
            for mode in ("plain", "gated", "gated+5ms", "gated+parked", "gated+proc"):
                for n in (100, 1000):
                    for rep in range(a.reps):
                        tmp = tempfile.mkdtemp(dir=os.environ["TMPDIR"])
                        try:
                            rec = one(shell, target, mode, n, tmp); rec["rep"] = rep
                        except Exception as e:
                            rec = dict(shell=shell, target=target, mode=mode, lines=n, rep=rep, error=repr(e))
                        shutil.rmtree(tmp, ignore_errors=True)
                        f.write(json.dumps(rec) + "\n"); f.flush()
