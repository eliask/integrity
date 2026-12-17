"""Build e5-cooperation.tsv from the cell files that run-e5b.sh copied back.
    uv run --offline --no-project python e5b_rows.py CELLDIR OUT.tsv
CELLDIR holds one subdirectory per run (carrier1, zcarrier, newroutes, fallback, zfallback, announce, old, zold,
history2, tilde, tilde2, downonly2, focus2). Cell rows are summarised per route; the synthesis rows at the end are
deduction from them and say so in the evidence column."""
import collections, json, os, sys

D, OUT = sys.argv[1], sys.argv[2]
COLS = ["id", "part", "route", "carrier", "cell", "trials", "result", "detail", "must_change", "evidence"]
rows = []


def load(*names):
    out = []
    for n in names:
        p = os.path.join(D, n, "cells.jsonl")
        if os.path.exists(p):
            out += [json.loads(l) for l in open(p)]
    return out


def add(part, route, carrier, cell, trials, result, detail, must, ev):
    rows.append(dict(id=f"E5B-{len(rows) + 1:03}", part=part, route=route, carrier=carrier, cell=cell, trials=trials,
                     result=result, detail=detail, must_change=must, evidence=ev))


def esc(s):
    return s.replace("\t", " ").replace("\n", " ")


# ---- carrier: frames through each hop
car = [r for r in load("carrier1") if r["route"] != "zellij"] + load("zcarrier", "newroutes")
car = [r for r in car if r["family"] == "carrier" and r["cell"] != "start"]
groups = collections.OrderedDict()
for r in car:
    if r["cell"].startswith(("down-", "up-")) and r["cell"] != "up-consumed-as-title":
        groups.setdefault((r["route"], r["carrier"], r["cell"].split("-")[0]), []).append((r["size"], r["result"]))
NEED = {("tmux", "up"): "tmux option allow-passthrough on (existing, default off) and the application wrapping frames in DCS tmux;",
        ("screen", "up"): "Screen source (no passthrough for application frames)", ("screen", "down"): "Screen source (large frames altered)",
        ("zellij", "up"): "Zellij source (pane output frames are dropped; no passthrough option)",
        ("zellij", "down"): "Zellij client (only APC passes; OSC dropped, DCS altered)"}
for (route, kind, d), v in groups.items():
    res = "intact" if all(x == "intact" for _, x in v) else "; ".join(f"{x} at {s}" for s, x in v if x != "intact")
    base = route.replace("-pt", "")
    need = "none: the route carries it unchanged"
    if res != "intact":
        need = next((NEED[(k, d)] for k in ("zellij", "screen", "tmux") if base.startswith(k) or k in base and (k, d) in NEED), "see detail")
        if "tmux" in base and d == "up":
            need = NEED[("tmux", "up")]
    add("carrier", route, kind, f"{d}stream frame, sizes 64 4096 65536", 3, res,
        "frames between the session's terminal side and the application", need, "measured")

# ---- announce
for r in load("announce"):
    add("announce", r["route"], "mode", "application announces itself with an unknown private mode (ESC [ ? 7771 h)", 1, r["result"],
        r["detail"], "none" if r["result"] == "yes" else "the multiplexer would have to forward an unknown private mode", "measured")

# ---- fallback
fb = [r for r in load("fallback") if r["route"] != "zellij"] + load("zfallback")
for r in fb:
    must = "none" if r["result"] == "intact" else ("ssh client escape character (-e none) or no in-band content" if r["result"] == "link-closed" else "see detail")
    add("fallback", r["route"], "bracketed paste", r["cell"], 1, r["result"], esc(r["detail"]), must, "measured")

# ---- history
H = collections.defaultdict(list)
for r in load("history2", "newroutes"):
    if r["family"] == "history":
        H[(r["route"], r["carrier"])].append(r)
for (route, car_), v in H.items():
    p = [r for r in v if r["result"] == "pass"]
    bad = sorted({r["detail"][:40] for r in v if r["result"] != "pass"})
    add("history", route, car_, "26 reference histories (paste, cancel, expiry, stream extent, retry, resume)", len(v),
        f"{len(p)} of {len(v)} pass", esc("; ".join(bad)) if bad else "",
        "none" if len(p) == len(v) else "the first message the application sends back (publish) never reaches the session, so no history starts",
        "measured")
for r in load("tilde", "tilde2"):
    add("history", r["route"], r["carrier"], "operation whose content is CR ~ . CR ~ ?", 1, r["result"], esc(r["detail"]),
        "none" if r["result"] == "pass" else "the application's replies do not reach the session", "measured")

# ---- downonly
for r in load("downonly2"):
    add("downonly", r["route"], "apc", "three operations sent, no reply path assumed", 3, r["result"], r["detail"],
        "none" if r["got"] else "an upstream path", "measured")

# ---- old receivers
old = [r for r in load("old") if r["route"] != "zellij"] + load("zold")
by = collections.OrderedDict()
for r in old:
    by.setdefault((r["route"], r["cell"]), {})[r["carrier"]] = r["result"]
for (route, rc), d in by.items():
    kinds = " ".join(f"{k}={v}" for k, v in d.items())
    reached = [k for k, v in d.items() if v != "nothing-visible"]
    add("old-receiver", route, "apc osc dcs", f"unchanged {rc} receives a hello frame, an operation frame, then Enter", 3, kinds,
        "frame text reached the reader's input in " + (",".join(reached) or "no kind"), "n/a: the reader cannot be upgraded", "measured")

# ---- focus
for r in load("focus2"):
    add("focus", "tmux", "-", r["cell"], r["trials"], r["result"], r["detail"], "a multiplexer-side barrier or notification", "measured")

# ---- synthesis (deduction from the rows above)
S = "deduction from the cells above"
add("minimum-set", "pty ssh", "in-band", "guarantee: content as data, one operation one edit, order, effect-time refusal of a wrong interaction",
    "", "session + application", "frames cross ssh unchanged; the ~ escape reads in-band paste but not frames", "none beyond session and application", "measured (history, tilde, downonly)")
add("minimum-set", "tmux", "in-band", "same, receiving side only (no reply path)", "", "session + application",
    "downonly: application applied 2 and refused the stale one, the session learned nothing; frames reach the pane tmux treats as active, as keys",
    "none in tmux", "measured (downonly) and source-established (tty-keys.c: unknown sequences become keys for the active pane)")
add("minimum-set", "tmux", "in-band", "all 26 histories: reporting, cancel, retry, expiry, interaction identity (the session must hear publish)", "",
    "session + application + tmux allow-passthrough on + application wraps replies in DCS tmux", "no tmux code; one tmux option and about 2 lines in the application library",
    "tmux option (default off) and a $TMUX test in the application", "measured (tmux-pt 26/26, tmux 0/26)")
add("minimum-set", "tmux screen zellij", "sideband", "all 26 histories", "", "session + application + a socket reachable from the pane",
    "nothing in the multiplexer is read or changed; binding of socket to view is by construction in this rig", "reachability of the session's socket from the pane",
    "measured (26/26 on each); binding by construction is a rig property, see focus rows")
add("minimum-set", "zellij screen", "in-band", "all 26 histories", "", "session + application + the multiplexer's code",
    "Zellij: frames from pane output dropped; Screen: downstream intact to 4 KB and altered at 64 KB, upstream altered at every size", "multiplexer source", "measured (0/26 each)")
add("minimum-set", "ssh+tmux tmux+ssh", "in-band", "all 26 histories", "", "session + application + allow-passthrough on in the tmux hop",
    "ssh adds nothing; with passthrough 26/26 in both orders. With tmux outside, ssh does not carry $TMUX to the remote application, so the application cannot know to wrap (this rig told it by argument)",
    "tmux option; a way to tell the remote application", "measured (new routes) and deduction (TMUX not forwarded)")
add("first-benefit", "ssh", "in-band", "pasted CR ~ . ends the OpenSSH connection in band; as an operation it does not", "",
    "session + one application", "fallback ssh-escape: link-closed on ssh, ssh+tmux, tmux+ssh; operation content CR~. applied on all routes that carry frames",
    "none in ssh", "measured")
add("first-benefit", "local direct or multiplexed", "either", "which component must change before any user sees an improvement", "",
    "two components of different projects: the terminal or session that sends the operation and one application that receives it",
    "neither alone helps: a sender alone puts junk into every unchanged reader (old-receiver rows), a receiver alone is never sent an operation",
    "no multiplexer or ssh code", S)
add("last-upgrade", "any", "in-band", "what must have changed before the bracketed-paste fallback can go", "",
    "every reader that can receive a paste, including cat, shells without the library, scripts and remote hosts",
    "the fallback marker parser stays while any one such reader remains; the cooperating-application fallback parser is 38 lines in the rig (Legacy)",
    "unchanged readers cannot be upgraded by the intermediaries or the session", S)
add("last-upgrade", "closed stack", "sideband", "own terminal, own multiplexer, own editor and shell", "",
    "the last application that reads pastes", "multiplexers and ssh need no change under sideband; in band the last upgrade is the multiplexer's reply path (Zellij, Screen code; tmux config)",
    "an application, not an intermediary, under sideband", S)
add("intermediary-change", "tmux", "in-band", "what an operation-aware tmux would need beyond the passthrough option", "",
    "routing of a frame to the pane named in it instead of the active pane, and a reply path without the option",
    "reference model's session routing is 57+95+42 lines of Python (reference-size.tsv); existing tmux passthrough is about 13 lines in input_dcs_dispatch; estimate 150-300 lines of C",
    "tmux", "deduction under assumptions (sizes by analogy, not built)")
add("intermediary-change", "zellij", "in-band", "forward pane output frames to the client terminal", "",
    "a client-bound frame type next to the existing kitty APC interception (terminal_pane.rs, grid.rs handle_kitty_apc) and a client stdout write",
    "estimate 50-150 lines of Rust", "Zellij", "deduction under assumptions (not built)")
add("intermediary-change", "ssh", "in-band or sideband", "nothing in code", "", "none for frames; for sideband the user's ssh configuration needs RemoteForward to a unix socket (OpenSSH forwards stream sockets only, so the record framing is the 4-byte length prefix)",
    "configuration, not code", "ssh user config", "measured (ssh -R in 6 routes, all 26 histories each) and source-established (OpenSSH 10.6 channels.c connects forwarded unix sockets as SOCK_STREAM)")
add("intermediary-change", "screen", "in-band", "not sized", "", "Screen alters 64 KB frames downstream and every upstream frame", "source not read for this package", "Screen", "open")

with open(sys.argv[2], "w") as f:
    f.write("\t".join(COLS) + "\n")
    for r in rows:
        f.write("\t".join(esc(str(r[c])) for c in COLS) + "\n")
print(len(rows), "rows")
