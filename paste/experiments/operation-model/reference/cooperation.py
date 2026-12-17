"""E5b cooperation cells: the reference operation over real terminal chains (route.py), in the guest.
    python3 cooperation.py OUTDIR FAMILY[,FAMILY...] [ROUTE,ROUTE...]
Families: carrier (do frames survive each hop, each direction), fallback (what the hop does to a bracketed
paste), history (the reference histories over the chain, in-band and sideband), old (an unchanged reader that
receives a frame), focus (can a session learn the focused pane from an unmodified multiplexer).
Rows go to OUTDIR/cells.jsonl, one JSON object per cell. The first hop is always real tmux, screen, zellij or
OpenSSH, unmodified; the application is the model's. route.py explains the routes."""
import json, os, subprocess, sys, time, traceback

import histories
from session import Session
from route import PtyLink, rawframe, test_body, frame, START, END

ROUTES = ["pty", "tmux", "tmux-pt", "screen", "zellij", "ssh", "ssh-e", "ssh+tmux", "tmux+ssh", "ssh+tmux-pt", "tmux-pt+ssh"]
KINDS = ["apc", "osc", "dcs"]
SENT = b"@@END@@"
OUT = None


def esc(b, n=96):
    s = "".join(chr(c) if 32 <= c < 127 and c != 92 else "\\x%02x" % c for c in b[:n])
    return s + ("..." if len(b) > n else "")


def emit(**row):
    row["t"] = round(time.time(), 1)
    with open(os.path.join(OUT, "cells.jsonl"), "a") as f:
        f.write(json.dumps(row) + "\n")
    print(row.get("family"), row.get("route"), row.get("carrier", ""), row.get("cell"), "->", row.get("result"), flush=True)


def spin(link, until, limit):
    """Pump the master until until() or limit seconds; the rig's only clock wait besides quiet()."""
    end = time.monotonic() + limit
    while time.monotonic() < end and not until():
        link.pump_fd(0.02)
        if link.closed:
            break
    return until()


def quiet(link, gap=0.6, limit=5.0):
    last, n, end = time.monotonic(), len(link.master_log), time.monotonic() + limit
    while time.monotonic() < min(end, last + gap):
        link.pump_fd(0.02)
        if len(link.master_log) != n:
            n, last = len(link.master_log), time.monotonic()


def raw_log(link):
    try:
        return open(link.chain.log, "rb").read()
    except OSError:
        return b""


def classify(found, expect, body):
    if expect in found:
        return "intact"
    for probe in (body[:24], body[len(body) // 2:len(body) // 2 + 24]):
        if probe and probe in found:
            i = found.find(probe)
            return "altered"
    return "absent"


# ---- carrier: frames through each hop, both directions
def carrier(route, kind):
    sizes = [64, 4096, 65536]
    link = PtyLink(route, {"kind": "editor"}, carrier=None, raw_log=True, extra=[f"--burst={kind}:{','.join(map(str, sizes))}"])
    if not link.up:
        return emit(family="carrier", route=route, carrier=kind, cell="start", result="chain did not start", detail=esc(bytes(link.master_log)))
    try:
        for z in sizes:
            link.write(rawframe(kind, test_body(z, f"down-{kind}-{z}")))
            spin(link, lambda: False, 0.15)
        link.write(SENT)
        spin(link, lambda: SENT in raw_log(link), 8)
        quiet(link)
        raw, up = raw_log(link), bytes(link.master_log)
        for z in sizes:
            b = test_body(z, f"down-{kind}-{z}")
            r = classify(raw, rawframe(kind, b), b)
            where = raw.find(b[:24])
            emit(family="carrier", route=route, carrier=kind, cell=f"down-{z}", result=r, size=z,
                 detail=esc(raw[max(0, where - 8):where + 8]) if r == "altered" else "")
        for z in sizes:
            b = test_body(z, f"up-{kind}-{z}")
            r = classify(up, rawframe(kind, b), b)
            where = up.find(b[:24])
            emit(family="carrier", route=route, carrier=kind, cell=f"up-{z}", result=r, size=z,
                 detail=esc(up[max(0, where - 8):where + 8]) if r == "altered" else "")
        if route.startswith("tmux") and kind == "apc":
            t = subprocess.run(["tmux", "-L", link.chain.tsock, "display-message", "-p", "#{pane_title}"], capture_output=True)
            emit(family="carrier", route=route, carrier=kind, cell="up-consumed-as-title", size=64,
                 result="yes" if test_body(64, "up-apc-64")[:24] in t.stdout else "no", detail=esc(t.stdout.strip(), 40))
    finally:
        link.close()


def announce(route):
    """Does an unknown private-mode set (ESC [ ? 7771 h) from the application reach the terminal, as 2004h does?"""
    link = PtyLink(route, {"kind": "editor"}, carrier=None, raw_log=True, extra=["--burst=mode:1"])
    try:
        spin(link, lambda: b"\x1b[?7771h" in link.master_log, 2.5)
        emit(family="announce", route=route, cell="mode-7771-reaches-terminal",
             result="yes" if b"\x1b[?7771h" in link.master_log else "no",
             detail="2004h reached the terminal: " + str(b"\x1b[?2004h" in link.master_log))
    finally:
        link.close()


# ---- fallback: what the hop does to a bracketed paste
CONTENT = {
    "plain": b"ab",
    "multiline": b"line1\nline2\nline3",
    "end-marker": b"x\x1b[201~y",
    "ctrl-c": b"a\x03b",
    "ssh-escape": b"a\r~.b",
    "utf8": "héllo ✓".encode(),
    "big-100k": (b"".join(b"line %06d the quick brown fox\n" % i for i in range(3400)))[:100000],
}


def fallback(route, name):
    content = CONTENT[name]
    link = PtyLink(route, {"kind": "editor"}, carrier=None, raw_log=True)
    if not link.up:
        return emit(family="fallback", route=route, cell=name, result="chain did not start")
    try:
        mode = spin(link, lambda: b"\x1b[?2004h" in link.master_log, 2.5)
        quiet(link, 0.3)
        link.write(START + content + END + SENT)
        spin(link, lambda: SENT in raw_log(link) or link.closed, 12 if len(content) > 1000 else 5)
        raw = raw_log(link)
        i = raw.find(SENT)
        got, exp = (raw[:i] if i >= 0 else raw), START + content + END
        if i < 0 and link.closed:
            r = "link-closed"
        elif got == exp:
            r = "intact"
        elif got == content:
            r = "markers-stripped"
        elif i < 0:
            r = "sentinel-missing"
        else:
            r = "altered"
        if r == "altered" or r == "sentinel-missing":
            k = next((n for n in range(min(len(got), len(exp))) if got[n] != exp[n]), min(len(got), len(exp)))
            detail = f"len {len(got)} of {len(exp)}; first difference at {k}: got {esc(got[k:k + 24])} want {esc(exp[k:k + 24])}"
        else:
            detail = f"{len(got)} bytes at the application" + ("; the content holds the end marker, so an in-band reader ends the paste early" if content.count(END) and r == "intact" else "")
        emit(family="fallback", route=route, cell=name, result=r, mode_seen=mode, detail=detail, size=len(content))
    finally:
        link.close()


# ---- history: the reference histories over a chain
def run_history(name, f, route, car, side, timeout):
    w = histories.World("sock", "message")
    w.s.close()
    w.s = Session(**({"max_out": 2, "max_content": 16} if name == "admission_bounds" else {}))
    orig = w.s.settle
    w.s.settle = lambda t=timeout: orig(t)
    made = []

    def app(kind, view, **opts):
        link = PtyLink(route, {"kind": kind, **opts}, carrier=car, side=side)
        made.append(link)
        ep = w.s.attach(view, kind, link)
        w.s.focus(view)
        w.s.settle()
        return ep
    w.app = app
    err, t0 = "", time.monotonic()
    try:
        f(w)
    except Exception:
        err = traceback.format_exc().strip().splitlines()[-1]
    finally:
        try:
            w.s.settle() if not err else None
        except Exception:
            err = err or "settle: " + traceback.format_exc().strip().splitlines()[-1]
        for l in made:
            l.close()
        w.s.close()
    failed = [lbl for _, lbl, ok in w.checks if not ok]
    emit(family="history", route=route, carrier="side" if side else car, cell=name,
         result="pass" if not failed and not err else "FAIL", checks=len(w.checks),
         detail=("; ".join(failed[:2]) + (" | " + err if err else ""))[:300], seconds=round(time.monotonic() - t0, 1),
         verdicts=histories.verdicts(w.checks))


def history(route, car, side, only=None):
    timeout = 3
    for name, f, routes in histories.HISTORIES:
        if "message" in routes and (not only or name in only):
            run_history(name, f, route, car, side, timeout)


def h_tilde(w):
    """The content that makes OpenSSH drop the connection when it is typed or pasted in band, sent as an operation."""
    ed = w.app("editor", "A")
    body = "a\r~.b\r~?c"
    op = w.paste(body)
    w.ck("fidelity", "newline, tilde, dot and tilde, question mark arrive as data and the connection stays up",
         op.status == "applied" and w.probe(ed)["text"] == body)


def tilde(route, car, side):
    run_history("ssh_escape_content", h_tilde, route, car, side, 3)


def downonly(route):
    """Frames reach the application but nothing comes back: what the application did, against what the session learned."""
    link = PtyLink(route, {"kind": "editor"}, carrier="apc")
    try:
        link.send({"t": "hello", "ep": "e1", "view": "A", "owner": "x"})
        got = []
        end = time.monotonic() + 0.5
        while time.monotonic() < end:
            got += link.pump_fd(0.02)
        for i, (c, ix) in enumerate([("ab", "e1:1"), ("cd", "e1:1"), ("zz", "e1:9")], 1):    # the session can only guess the interaction
            link.send({"t": "op", "ep": "e1", "seq": i, "op": f"op{i}", "ix": ix, "n": len(c), "c": c.encode()})
        end = time.monotonic() + 1.0
        while time.monotonic() < end:
            got += link.pump_fd(0.02)
        from link import dec
        sent = [dec(l) for l in open(os.path.join(link.work, "emit.log"), "rb").read().splitlines()] if os.path.exists(os.path.join(link.work, "emit.log")) else []
        res = [m["outcome"] for m in sent if m["t"] == "result"]
        emit(family="downonly", route=route, cell="ops-without-an-upstream", result=f"application results {res}; session received {len([m for m in got if m['t'] != 'pid'])} of {len([m for m in sent if m['t'] != 'pid'])} messages",
             detail="the session guessed interaction e1:1 from the first frame; it could not have learned it", applied=res.count("applied"), sent=len(sent), got=len(got))
    finally:
        link.close()


# ---- old: an unchanged reader that receives a frame
def old(route, receiver, kind):
    argv = {"bash": ["bash", "--norc", "--noprofile", "-i"], "cat": ["cat", "-v"]}[receiver]
    link = PtyLink(route, {}, carrier=None, override=argv, wait_ready=0)
    try:
        spin(link, lambda: False, 1.2)
        link.master_log.clear()
        hello = frame(kind, {"t": "hello", "ep": "e1", "view": "A", "owner": "x"})
        op = frame(kind, {"t": "op", "ep": "e1", "seq": 1, "op": "op1", "ix": "e1:1", "n": 10, "c": b"echo PASTED"})
        link.write(hello)
        spin(link, lambda: False, 0.4)
        link.write(op)
        spin(link, lambda: False, 0.4)
        link.write(b"\r")
        spin(link, lambda: False, 0.8)
        quiet(link, 0.5)
        m = bytes(link.master_log)
        # what the reader did with them: the frame text shows (echoed or edited in), or nothing reached it
        shown = b"om;" in m or b"7771;om;" in m
        notfound = b"command not found" in m or b"No such file" in m
        emit(family="old", route=route, carrier=kind, cell=receiver,
             result=("junk-ran-as-command" if notfound else "junk-visible" if shown else "nothing-visible"),
             detail=esc(m[-160:], 160))
    finally:
        link.close()


# ---- focus: a session asking an unmodified tmux which pane is displayed
def focus(trials=100):
    link = PtyLink("tmux", {"kind": "editor"}, carrier=None, raw_log=True)
    sock = link.chain.tsock
    try:
        subprocess.run(["tmux", "-L", sock, "split-window", "--", "sleep", "600"], check=True)
        spin(link, lambda: False, 0.5)
        ctl = subprocess.Popen(["tmux", "-L", sock, "-C", "attach"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        os.set_blocking(ctl.stdout.fileno(), True)

        def ask_ctl():
            ctl.stdin.write(b"display-message -p '#{pane_index}'\n")
            ctl.stdin.flush()
            lines = []
            while True:
                l = ctl.stdout.readline().strip()
                if l.startswith(b"%begin"):
                    lines = []
                elif l.startswith(b"%end"):
                    if lines:                   # the attach itself is answered with an empty block first
                        return int(lines[-1])
                elif l and not l.startswith(b"%"):
                    lines.append(l)

        def ask_cli():
            return int(subprocess.run(["tmux", "-L", sock, "display-message", "-p", "#{pane_index}"], capture_output=True).stdout)

        for name, ask in (("control-mode", ask_ctl), ("cli", ask_cli)):
            cur, stale, lat = ask_ctl(), 0, []
            for i in range(trials):
                link.write(b"\x02o")             # prefix, next pane: the user changes focus
                t = time.monotonic()
                got = ask()
                lat.append(time.monotonic() - t)
                link.pump_fd(0)
                cur = 1 - cur
                stale += got != cur
                if got != cur:                   # resynchronise on what tmux says
                    spin(link, lambda: False, 0.05)
                    cur = ask_ctl()
            emit(family="focus", route="tmux", cell=f"query-after-focus-key-{name}", trials=trials, stale=stale,
                 result=f"{stale} of {trials} queries issued right after the key returned the old pane",
                 detail=f"median query {sorted(lat)[len(lat) // 2] * 1000:.2f} ms, max {max(lat) * 1000:.2f} ms")
        ctl.kill()
    finally:
        link.close()


def main():
    global OUT
    OUT = sys.argv[1]
    os.makedirs(OUT, exist_ok=True)
    fams = sys.argv[2].split(",")
    routes = sys.argv[3].split(",") if len(sys.argv) > 3 else ROUTES
    only = sys.argv[4].split(",") if len(sys.argv) > 4 else None
    for fam in fams:
        if fam == "carrier":
            for r in routes:
                for k in KINDS:
                    carrier(r, k)
        elif fam == "tilde":
            for r in routes:
                tilde(r, "apc", False)
                tilde(r, None, True)
        elif fam == "downonly":
            for r in routes:
                downonly(r)
        elif fam == "announce":
            for r in routes:
                announce(r)
        elif fam == "fallback":
            for r in routes:
                for n in CONTENT:
                    fallback(r, n)
        elif fam == "history":
            for r in routes:
                history(r, "apc", False, only)
                history(r, None, True, only)
        elif fam == "old":
            for r in routes:
                for rc in ("bash", "cat"):
                    for k in KINDS:
                        old(r, rc, k)
        elif fam == "focus":
            focus()


if __name__ == "__main__":
    main()
