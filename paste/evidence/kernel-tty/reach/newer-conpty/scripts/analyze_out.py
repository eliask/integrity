# Classifies each output-direction trial: did the frame come out of the pseudoconsole unchanged?
import sys, os, re
d, fr = sys.argv[1], sys.argv[2]
def esc(b): return "".join(chr(c) if 32 <= c < 127 else "\\x%02x" % c for c in b)
hosts = sys.argv[3:]
print("host\tframe\twrite\tframe-bytes\tout-bytes\tverdict\tdetail")
for h in hosts:
    for f in "apc-64 apc-4096 apc-65536 dcs-64 dcs-4096 dcs-65536 osc-64 osc-4096 osc-65536 uservar title".split():
        want = open(f"{fr}/{f}.bin", "rb").read()
        for c in ("0", "4096"):
            got = open(f"{d}/{h}.{f}.{c}.out", "rb").read()
            n = got.count(want)
            body = want[2:-2]
            if n >= 1:
                v, det = "intact", f"{n}x exact frame"
                if n == 1:
                    extra = len(got) - len(want)
                    det += f"; {extra} other bytes"
            elif body[:40] in got:
                i = got.find(body[:40]); v = "altered"; det = "body present, frame not exact; out starts " + esc(got[max(0,i-8):i+12])
            else:
                v, det = "absent", "out: " + esc(got[:60])
            print(f"{h}\t{f}\t{'whole' if c=='0' else '4096'}\t{len(want)}\t{len(got)}\t{v}\t{det}")
