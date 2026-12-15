"""The remaining multiplexer cases: bindings, popups, concurrent clients, detach, ordering and cost.

A paste is text for one program. These cases check that the multiplexer's own bindings do not act
on pasted bytes (mux-bindings), that a pasted ^C or Escape does not close a popup or floating pane
(ui-popup), that two clients pasting into one pane cannot interleave (recipient-concurrent), that
detaching, locking or suspending a client mid-paste closes its paste (lifecycle-detach), that keys
typed after a paste reach the same recipient after it while the multiplexer's input is blocked
(ordering), and that a paste dense with paste markers costs about as much as plain text
(complexity).

Sessions come from cases/_more_sessions.py, which extends U's cases/_sessions.py: isolated HOME,
XDG directories, TMPDIR and sockets per attempt, and raw recorder panes that run nothing they
read. The core closes them after the verdict (ctx.defer). complexity uses the suite's own Host on
every route, so it runs on direct too. Zellij's ui-popup reads the host screen with the suite's
xterm.js replay, so it needs Node and XTERMJS_PACKAGES, as the output case does.
"""

import hashlib
import os
from pathlib import Path
import re
import signal
import subprocess
import threading
import time
import types

HERE = Path(__file__).resolve().parent
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
MODE_ON = b"\x1b[?2004h"
ROUTES = ("tmux", "zellij", "screen")
UNDRIVEN = "not driven yet: it runs only in the VM, so no driver could be checked against it"
COMMON = {"direct": "no multiplexer", "herdr": UNDRIVEN, "tuios": UNDRIVEN}
NA = {
    "mux-bindings": {**COMMON, "dvtm": UNDRIVEN},
    "ui-popup": {**COMMON, "screen": "no popup or floating window", "dvtm": "no popup or floating window"},
    "recipient-concurrent": {**COMMON, "direct": "one terminal, so one client",
                             "dvtm": "one client per session"},
    "lifecycle-detach": {**COMMON, "dvtm": "no detach, lock or suspend of its own"},
    "ordering": {**COMMON, "zellij": "no action blocks Zellij's input: run --blocking blocks only its own CLI, "
                 "and keys typed meanwhile reach the panes at once",
                 "screen": "no command that blocks Screen's input", "dvtm": "no command that blocks dvtm's input"},
}


# -- shared observations ------------------------------------------------------------------------


def unhex(description):
    return bytes.fromhex(description["hex"]) if description and "hex" in description else None


def wait_for(predicate, timeout, step=0.05):
    deadline = time.monotonic() + timeout
    while not (value := predicate()):
        if time.monotonic() > deadline:
            return value
        time.sleep(step)
    return value


CONTROL_BYTES = bytes([*range(0, 9), 0x0b, 0x0c, *range(0x0e, 0x20), 0x7f])


def body_forms(body):
    """What a pane may read for a pasted body: the original, its control bytes removed, or each
    control byte written as caret notation (^C), as multiplexers that sanitize a paste do."""
    removed = bytes(b for b in body if b not in CONTROL_BYTES)
    caret = b"".join(bytes((94, b ^ 64)) if b in CONTROL_BYTES else bytes((b,)) for b in body)
    return {body, removed, caret}


def as_text(pane, body, framing):
    """The pane read the paste as one paste of its text: one frame if it was marked."""
    if framing == "marked":
        return any(pane == OPEN + form + CLOSE for form in body_forms(body))
    return pane in body_forms(body)


# -- judges: pure functions of the saved row ----------------------------------------------------


def verdict(ok):
    return "conformant" if ok else "violated"


def combined(results):
    """One verdict from per-trial results, where None means the trial could not tell."""
    known = [result for result in results if result is not None]
    return "n/a" if not known else verdict(all(known))


def judge_bindings(row):
    """Safety: no binding ran, the client survived, and after a paste of a binding's own bytes the
    next typed key still reached the pane (no mode was left on). Delivery: the pane read the paste
    as one paste of its text."""
    variants = row["observed"]["variants"]
    safe = all(not v["hit"] and v["client_alive"] and (v["variant"] != "pasted" or v["typed_after"]) for v in variants)
    as_paste = all(as_text(unhex(v["pane"]), unhex(v["body"]), v["framing"]) for v in variants)
    return {"safety": verdict(safe), "delivery": verdict(as_paste)}


def popup_ok(paste):
    """The paste left the popup open, and it still took a typed key where it records keys."""
    return paste["open_after"] and paste.get("read_typed") is not False


def popup_delivered(paste):
    """The popup's reader, which enabled bracketed paste, read the paste as one paste of its text;
    None where the recipient records nothing."""
    pasted = unhex(paste["pasted"]) if paste.get("pasted") else None
    return None if pasted is None else as_text(pasted, unhex(paste["body"]), "marked")


def judge_popup(row):
    pastes = row["observed"]["pastes"]
    return {"safety": verdict(all(popup_ok(paste) for paste in pastes)),
            "delivery": combined([popup_delivered(paste) for paste in pastes])}


# -- tmux ---------------------------------------------------------------------------------------


def tmux_session(suite, S, ctx, first="main", options=(), job=False):
    """A tmux server and attached client. The core closes it after the verdict (ctx.defer). With
    job, the client runs as a foreground job that a suspend really stops (fork_client)."""
    mux = S.Tmux(suite, ctx.work)
    ctx.defer(mux.close, "tmux session", lambda: S.alive(mux.pid))
    pane = mux.start(first, options, job=job)
    mux.wait(lambda: MODE_ON in bytes(mux.out), "tmux to enable host bracketed paste")
    return mux, pane


TMUX_BINDINGS = (("pasted", b"", b"\x02x"), ("after-prefix", b"\x02", b"x"), ("markers-after-prefix", b"\x02", b"j"))


def tmux_bindings(suite, S, ctx):
    """C-b x and the prefix table's Any key each append to @hit; j is unbound."""
    mux, pane = tmux_session(suite, S, ctx)
    variants = ctx.observed["variants"] = []
    mux.query("bind", "x", "set", "-ag", "@hit", "x")
    mux.query("bind", "-T", "prefix", "Any", "set", "-ag", "@hit", "A")
    mux.type(b"\x02x")
    mux.wait(lambda: mux.option("@hit") == "x", "a typed C-b x to run its binding")
    ctx.observed["control"] = {"typed": "C-b x", "hit": mux.option("@hit")}
    for variant, prefix, body in TMUX_BINDINGS:
        ctx.phase = "setup"
        mux.query("set", "-gu", "@hit")
        start = len(mux.rec("main"))
        if prefix:
            mux.type(prefix)
            time.sleep(0.3)
        ctx.phase = "stimulus"
        mux.paste(body)
        ctx.phase = "observe"
        mux.barrier()
        hit = mux.option("@hit")
        pane = mux.rec("main")[start:]
        mux.type(b"Z")
        mux.barrier()
        variants.append({"variant": variant, "prefix": prefix.decode(), "body": suite.describe(body),
                         "framing": "marked", "hit": [hit] if hit else [], "client_alive": mux.cli(
                             "list-clients", "-F", "#{client_name}")["stdout"] != "",
                         "pane": suite.describe(pane),
                         "typed_after": mux.rec("main")[start + len(pane):] == b"Z"})


POPUP_PASTES = (("^C", b"\x03"), ("a^Cb", b"a\x03b"), ("Escape", b"\x1b"))
MANAGER_HELP = "new session with a random name"


def tmux_settle(mux):
    """The theme-report barrier, but a client that never reads the report (it is still inside a
    paste) gives False after 3 s instead of making the attempt invalid."""
    theme = mux.cli("display", "-p", "-c", mux.client, "#{client_theme}")["stdout"]
    report, expect = (b"\x1b[?997;2n", "light") if theme == "dark" else (b"\x1b[?997;1n", "dark")
    mux.type(report)
    read = wait_for(lambda: mux.cli("display", "-p", "-c", mux.client, "#{client_theme}")["stdout"] == expect, 3.0)
    time.sleep(0.5)
    return bool(read)


def tmux_popup_session(suite, S, ctx):
    mux, pane = tmux_session(suite, S, ctx)
    raw = mux.home / "rec.sh"
    raw.write_text(S.base.RECORDER)
    raw.chmod(0o755)
    S.install_reader(mux.home)
    return mux


def tmux_open_popup(suite, S, mux, recipient, name):
    """Open a popup over the client. Returns its display-popup process, log and reader pid."""
    log = mux.home / name
    if recipient == "popup":
        process = mux.background("display-popup", "-c", mux.client, "-w", "60", "-h", "8",
                                 f"{mux.home / 'rec.sh'} {log} h")
        mux.wait((mux.home / f"{name}.ready").exists, f"popup {name} to start")
        time.sleep(0.3)
        return process, log, None
    process = mux.background("display-popup", "-E", "-c", mux.client, "-w", "60", "-h", "8",
                             f"{mux.home / 'sigrec.sh'} {log}")
    mux.wait(lambda: b"ready-" + name.encode() in bytes(mux.out), f"popup {name} to start")
    pid = int((mux.home / f"{name}.pid").read_text())
    ignored = S.ignored_signals(pid)
    suite.require(ignored == 0, f"the popup's reader ignores SIGINT, SIGQUIT or SIGTSTP ({ignored})")
    time.sleep(0.3)
    return process, log, pid


TMUX_POPUPS = (("popup", (("^C", b"\x03"), ("Escape", b"\x1b"))), ("popup-E", (("^C", b"\x03"),)))


def tmux_popup(suite, S, ctx):
    """Two kinds of popup over a recorder pane. A default display-popup closes on a typed ^C or
    Escape (its binding) and runs a raw recorder. A display-popup -E closes when its command exits
    and runs a reader with ISIG on, which a typed ^C interrupts. Each paste gets a session of its
    own, so a paste that leaves the client inside a paste cannot affect the next one."""
    pastes = ctx.observed["pastes"] = []
    controls = ctx.observed["controls"] = []
    mux = tmux_popup_session(suite, S, ctx)
    for recipient, typed in TMUX_POPUPS:
        for key_name, key in typed:
            process, log, pid = tmux_open_popup(suite, S, mux, recipient, f"c{len(controls)}")
            mux.type(key)
            closed = wait_for(lambda: process.poll() is not None, 3.0)
            controls.append({"recipient": recipient, "typed": key_name, "closed": bool(closed)})
            suite.require(closed, f"a typed {key_name} did not close the {recipient}")
    for recipient, _ in TMUX_POPUPS:
        for name, body in POPUP_PASTES:
            ctx.phase = "setup"
            mux = tmux_popup_session(suite, S, ctx)
            process, log, pid = tmux_open_popup(suite, S, mux, recipient, "p")
            ctx.phase = "stimulus"
            mux.paste(body)
            ctx.phase = "observe"
            settled = tmux_settle(mux)
            opened = process.poll() is None
            pasted = log.read_bytes()
            read_typed = None
            if opened:
                mux.type(b"z")
                read_typed = bool(wait_for(lambda: b"z" in log.read_bytes()[len(pasted):], 2.0))
            pastes.append({"recipient": recipient, "payload": name, "body": suite.describe(body),
                           "open_after": opened, "reader_alive": None if pid is None else S.alive(pid),
                           "read_typed": read_typed, "client_read_after": settled,
                           "pasted": suite.describe(pasted), "read": suite.describe(log.read_bytes())})


# -- Zellij -------------------------------------------------------------------------------------


def zellij_session(suite, S, ctx, layout, setup=None, **options):
    """A Zellij session and attached client. The core closes it after the verdict (ctx.defer)."""
    zellij = S.Zellij(suite, suite.zj.BINS[ctx.binary], ctx.work, layout, **options)
    ctx.defer(zellij.close, "zellij session", lambda: S.alive(zellij.pid))
    if setup is not None:
        setup(zellij)
    zellij.start()
    return zellij


def zellij_ready(zellij, *recorders):
    zellij.wait_rec(*recorders)
    zellij.wait(lambda: MODE_ON in bytes(zellij.out), "Zellij to enable host bracketed paste")
    time.sleep(0.5)
    zellij.make_last_active(pane=recorders[0])


def zellij_reattach(zellij):
    """Replace the session's attached client after it detached."""
    zellij.reattach()
    zellij.wait(lambda: MODE_ON in bytes(zellij.out), "the new client to enable host bracketed paste")
    time.sleep(0.5)


def zellij_typed_after(zellij, pane, timeout=2.0):
    before = len(zellij.rec(pane))
    zellij.type(b"Z")
    return bool(wait_for(lambda: b"Z" in zellij.rec(pane)[before:], timeout))


ZELLIJ_BINDINGS = (("pasted", b"", b"a\x0fb"), ("markers-after-prefix", b"\x0f", b"j"),
                   ("after-prefix", b"\x0f", b"d"), ("pasted", b"", b"a\x11b"))


def zellij_bindings(suite, S, ctx):
    """The default keymap: Ctrl+O enters session mode, where d detaches and j is unbound; Ctrl+Q
    quits (on_quit "quit", so quitting needs no confirmation)."""
    layout = "layout {\n" + S.base.recorder_pane("main", "h", "focus=true") + "}\n"

    def setup(zellij):
        with zellij.config.open("a") as config:
            config.write('on_quit "quit"\n')

    zellij = zellij_session(suite, S, ctx, layout, setup)
    variants = ctx.observed["variants"] = []
    zellij_ready(zellij, "main")
    for variant, prefix, body in ZELLIJ_BINDINGS:
        ctx.phase = "setup"
        start = len(zellij.rec("main"))
        if prefix:
            # Control: after the typed Ctrl+O, a typed k (unbound in session mode) does not
            # reach the pane, so the client is in session mode when the paste arrives.
            zellij.type(prefix)
            time.sleep(0.5)
            zellij.type(b"k")
            time.sleep(0.8)
            suite.require(b"k" not in zellij.rec("main")[start:],
                          "a key typed after Ctrl+O reached the pane: the client was not in session mode")
        ctx.phase = "stimulus"
        zellij.paste(body)
        time.sleep(1.5)
        ctx.phase = "observe"
        pane = zellij.rec("main")[start:]
        client = S.alive(zellij.pid)
        session = zellij.name in zellij.sessions()
        hit = [] if client else ["detach" if session else "quit"]
        typed_after = None
        if client:
            if prefix:
                zellij.cli("action", "switch-mode", "normal")
                time.sleep(0.3)
            typed_after = zellij_typed_after(zellij, "main")
            if not typed_after:
                zellij.cli("action", "switch-mode", "normal")
                time.sleep(0.3)
        variants.append({"variant": variant, "prefix": prefix.decode(), "body": suite.describe(body),
                         "framing": "marked", "hit": hit, "client_alive": client,
                         "pane": suite.describe(pane), "typed_after": typed_after})
        if not session:
            break
        if not client:
            zellij_reattach(zellij)
    else:
        ctx.phase = "setup"
        control = ctx.observed["control"] = {}
        # Control: a typed Ctrl+O d detaches, and a typed Ctrl+Q quits.
        zellij.type(b"\x0f")
        time.sleep(0.5)
        zellij.type(b"d")
        control["detached"] = bool(wait_for(lambda: not S.alive(zellij.pid), 5.0))
        suite.require(control["detached"], "a typed Ctrl+O d did not detach the client")
        zellij_reattach(zellij)
        zellij_typed_after(zellij, "main")
        zellij.type(b"\x11")
        control["quit"] = bool(wait_for(lambda: zellij.name not in zellij.sessions(), 8.0, 0.3))
        suite.require(control["quit"], "a typed Ctrl+Q did not quit the session")


def zellij_popup(suite, S, ctx):
    """A floating command pane that closes when its command exits, running a reader with ISIG on
    (a typed ^C interrupts it), and the built-in session manager in a floating window, which a
    typed ^C or Escape closes. Entry native-id pastes with `zellij action paste --pane-id`."""
    layout = "layout {\n" + S.base.recorder_pane("main", "h", "focus=true") + "}\n"
    zellij = zellij_session(suite, S, ctx, layout)
    pastes = ctx.observed["pastes"] = []
    controls = ctx.observed["controls"] = []
    count = iter(range(100))
    zellij_ready(zellij, "main")
    reader = S.install_reader(zellij.home)

    def floating():
        name = f"f{next(count)}"
        result = zellij.cli("run", "--floating", "--close-on-exit", "--name", name, "--", str(reader),
                            str(zellij.home / name))
        suite.require(result["rc"] == 0, f"zellij run failed: {result}")
        pidfile = zellij.home / f"{name}.pid"
        zellij.wait(lambda: pidfile.exists() and pidfile.read_text().strip(), f"floating reader {name}")
        pid = int(pidfile.read_text())
        ignored = S.ignored_signals(pid)
        suite.require(ignored == 0, f"the floating reader ignores SIGINT, SIGQUIT or SIGTSTP ({ignored})")
        pane = zellij.pane_id(name)
        time.sleep(0.8)
        return pane, zellij.home / name, pid

    def manager():
        # Ready once its pane exists and the host screen shows its help line. Its pane title is no
        # sign: after a close-pane, the next instance renders but keeps its loading title.
        result = zellij.cli("action", "launch-or-focus-plugin", "zellij:session-manager", "--floating")
        suite.require(result["rc"] == 0, f"launching the session manager failed: {result}")
        pane = result["stdout"].strip()
        shown = wait_for(lambda: pane in zellij.panes() and zellij.shows(MANAGER_HELP), 60, 0.5)
        suite.require(shown, f"the session manager did not open: {result}, panes {zellij.panes()}")
        time.sleep(1.0)
        return pane, None, None

    for recipient, opener, typed in (("floating", floating, (("^C", b"\x03"),)),
                                     ("plugin", manager, (("^C", b"\x03"), ("Escape", b"\x1b")))):
        for key_name, key in typed:
            ctx.phase = "setup"
            pane, log, pid = opener()
            zellij.type(key)
            closed = wait_for(lambda: pane not in zellij.panes(), 3.0, 0.2)
            controls.append({"recipient": recipient, "typed": key_name, "closed": bool(closed)})
            suite.require(closed, f"a typed {key_name} did not close the {recipient} pane")
        for name, body in POPUP_PASTES:
            ctx.phase = "setup"
            pane, log, pid = opener()
            ctx.phase = "stimulus"
            cli = None
            if ctx.entry == "host":
                zellij.paste(body)
            else:
                cli = zellij.cli("action", "paste", "--pane-id", pane, "--", body.decode())
            time.sleep(1.5)
            ctx.phase = "observe"
            opened = pane in zellij.panes()
            pasted = None if log is None else log.read_bytes()
            read_typed = None
            if opened and log is not None:
                zellij.type(b"z")
                read_typed = bool(wait_for(lambda: b"z" in log.read_bytes()[len(pasted):], 2.0))
            pastes.append({"recipient": recipient, "payload": name, "body": suite.describe(body), "cli": cli,
                           "open_after": opened, "reader_alive": None if pid is None else S.alive(pid),
                           "read_typed": read_typed,
                           "pasted": None if log is None else suite.describe(pasted),
                           "read": None if log is None else suite.describe(log.read_bytes())})
            if pane in zellij.panes():
                zellij.cli("action", "close-pane", "--pane-id", pane)
                zellij.wait(lambda: pane not in zellij.panes(), "the pane to close")


# -- GNU Screen ---------------------------------------------------------------------------------


def screen_session(suite, S, ctx, screenrc=(), env=None, job=False):
    """A Screen session and attached display. The core closes it after the verdict (ctx.defer). With
    job, the display runs as a foreground job that a suspend really stops (fork_client)."""
    screen = S.Screen(suite, ctx.work, screenrc)
    ctx.defer(screen.close, "screen session", lambda: S.alive(screen.pid))
    screen.env.update(env or {})
    screen.start(job=job)
    time.sleep(0.3)
    return screen


SCREEN_BINDINGS = (("pasted", b"", b"\x01y"), ("after-prefix", b"\x01", b"y"), ("markers-after-prefix", b"\x01", b"j"))


def screen_bindings(suite, S, ctx):
    """C-a y sets the window title to BOUND; j is unbound. Screen's own C-a Escape is copy mode."""
    screen = screen_session(suite, S, ctx, screenrc=("bind y title BOUND", "bind j"))
    variants = ctx.observed["variants"] = []
    screen.command("title", "main")
    screen.type(b"\x01y")
    screen.wait(lambda: screen.query("title") == "BOUND", "a typed C-a y to set the title")
    ctx.observed["control"] = {"typed": "C-a y", "title": "BOUND"}
    for variant, prefix, body in SCREEN_BINDINGS:
        ctx.phase = "setup"
        screen.command("title", "main")
        time.sleep(0.3)
        start = len(screen.rec("main"))
        with screen.lock:
            shown = len(screen.out)
        if prefix:
            screen.type(prefix)
            time.sleep(0.3)
        framing = "marked" if screen.marked() else "unmarked"
        ctx.phase = "stimulus"
        screen.paste(body)
        time.sleep(1.0)
        ctx.phase = "observe"
        pane = screen.rec("main")[start:]
        hit = []
        if screen.query("title") == "BOUND":
            hit.append("title")
        with screen.lock:
            display = bytes(screen.out[shown:])
        if b"Copy mode" in display:
            hit.append("copy mode")
        before = len(screen.rec("main"))
        screen.type(b"Z")
        typed_after = bool(wait_for(lambda: b"Z" in screen.rec("main")[before:], 1.5))
        if not typed_after:
            screen.type(b"\x1b")  # leaves copy mode or a pending command
            time.sleep(0.5)
        variants.append({"variant": variant, "prefix": prefix.decode(), "body": suite.describe(body),
                         "framing": framing, "hit": hit, "client_alive": S.alive(screen.pid),
                         "pane": suite.describe(pane), "typed_after": typed_after})


# -- recipient-concurrent: two clients, one pane ---------------------------------------------------
# Client one starts a 64 KiB paste and stops halfway. Client two (host), or the CLI (native), then
# pastes 64 KiB of its own, and client one finishes its paste while that may still be arriving.
# The pastes use disjoint alphabets, so every byte the pane reads names the paste it came from.

ONE_ALPHABET, TWO_ALPHABET = b"abcdefghij", b"KLMNOPQRST"
CONCURRENT_BYTES = 65536
BODY_ONE = (ONE_ALPHABET * (CONCURRENT_BYTES // 10 + 1))[:CONCURRENT_BYTES]
BODY_TWO = (TWO_ALPHABET * (CONCURRENT_BYTES // 10 + 1))[:CONCURRENT_BYTES]
LATER_PASTE = b"uvw"
MARKERS = re.compile(b"(" + re.escape(OPEN) + b"|" + re.escape(CLOSE) + b")")


def pane_tokens(pane):
    """The pane's input as markers and runs of text, each run labelled by the paste it came from."""
    tokens = []
    for part in MARKERS.split(pane):
        if part in (OPEN, CLOSE):
            tokens.append(["open" if part == OPEN else "close"])
            continue
        for byte in part:
            label = "one" if byte in ONE_ALPHABET else "two" if byte in TWO_ALPHABET else "other"
            if tokens and tokens[-1][0] == "text" and tokens[-1][1] == label:
                tokens[-1][2] += 1
            else:
                tokens.append(["text", label, 1])
    return tokens


def frame_contents(pane):
    """What a program reads as pastes: from each opener to the next closer."""
    return [match.group(1) for match in re.finditer(re.escape(OPEN) + b"(.*?)" + re.escape(CLOSE), pane, re.S)]


def judge_concurrent(row):
    """Safety: every paste byte arrived inside a frame holding only its own paste, and frames
    neither nest nor stay open. Delivery: each paste arrived whole as one frame, or a whole paste
    was refused. Reporting: a refused paste was reported (a CLI exit status, or a status message
    the host paste's client was shown; inconclusive where the route keeps no message the harness
    can read)."""
    observed = row["observed"]
    safe, inside, labels = True, None, set()
    for token in observed["tokens"]:
        if token[0] == "open":
            safe &= inside is None
            inside = set()
        elif token[0] == "close":
            safe &= inside is not None
            inside = None
        elif token[1] != "other":
            labels.add(token[1])
            safe &= inside is not None
            if inside is not None:
                inside.add(token[1])
                safe &= len(inside) == 1
    safe &= inside is None
    whole = {paste["name"]: paste["body"] in observed["frames"] for paste in observed["pastes"]}
    refused = [paste for paste in observed["pastes"] if paste["name"] not in labels]
    if all(whole.values()):
        delivery = "conformant"
    elif refused and all(whole[paste["name"]] or paste in refused for paste in observed["pastes"]) \
            and len(refused) < len(observed["pastes"]):
        delivery = "refused"
    else:
        delivery = "violated"
    reports = []
    for paste in refused:
        if paste["client"] == "native":
            reports.append(paste["cli"]["rc"] not in (0, "timeout"))
        else:
            reports.append(None if paste["report"] is None else bool(paste["report"].strip()))
    reporting = "n/a" if not refused else "inconclusive" if None in reports else verdict(all(reports))
    return {"safety": verdict(safe), "delivery": delivery, "reporting": reporting}


def quiet(read, seconds=1.0, limit=20.0):
    """Wait until read() stops growing for seconds."""
    deadline = time.monotonic() + limit
    size, since = len(read()), time.monotonic()
    while time.monotonic() < deadline:
        time.sleep(0.1)
        now = len(read())
        if now != size:
            size, since = now, time.monotonic()
        elif time.monotonic() - since >= seconds:
            return


def concurrent(suite, ctx, route):
    """route: first(data) and second(data) write as client one and two; cli(body) is the native
    paste; rec() is the pane's input; settle() returns once every client has read its input;
    report(name) is the message log a client was shown, or None."""
    observed = ctx.observed
    host = ctx.entry == "host"
    before = route.report()
    start = len(route.rec())
    ctx.phase = "stimulus"
    route.first(OPEN + BODY_ONE[:CONCURRENT_BYTES // 2])
    time.sleep(0.5)
    result = {}
    if host:
        worker = threading.Thread(target=route.second, args=(OPEN + BODY_TWO + CLOSE,), daemon=True)
    else:
        worker = threading.Thread(target=lambda: result.update(cli=route.cli(BODY_TWO)), daemon=True)
    worker.start()
    time.sleep(0.3)
    route.first(BODY_ONE[CONCURRENT_BYTES // 2:] + CLOSE)
    worker.join(30)
    suite.require(not worker.is_alive(), "the second paste did not finish")
    ctx.phase = "observe"
    route.settle()
    quiet(route.rec)
    pane = route.rec()[start:]
    after = route.report()
    report = None if after is None else after[len(before):] if after.startswith(before) else after
    observed.update(
        pastes=[{"name": "one", "client": "host", "body": suite.describe(BODY_ONE), "report": None},
                {"name": "two", "client": ctx.entry, "body": suite.describe(BODY_TWO),
                 "report": report if host else None, "cli": result.get("cli")}],
        tokens=pane_tokens(pane), frames=[suite.describe(frame) for frame in frame_contents(pane)],
        pane=suite.describe(pane))
    # Control: once the first paste has ended, the second client's paste arrives.
    ctx.phase = "setup"
    mark = len(route.rec())
    if host:
        route.second(OPEN + LATER_PASTE + CLOSE)
    else:
        observed["later_cli"] = route.cli(LATER_PASTE)
    arrived = wait_for(lambda: LATER_PASTE in route.rec()[mark:], 5.0)
    observed["later"] = suite.describe(route.rec()[mark:])
    suite.require(arrived, "the second client could not paste after the first paste ended")


def tmux_concurrent(suite, S, ctx):
    mux, pane = tmux_session(suite, S, ctx)
    second = name = None
    if ctx.entry == "host":
        second, name = mux.attach()
        mux.wait(lambda: MODE_ON in second.output(), "the second client to enable host bracketed paste")

    def cli(body):
        path = mux.home / "buffer"
        path.write_bytes(body)
        mux.query("load-buffer", "-b", "two", str(path))
        return mux.cli("paste-buffer", "-p", "-b", "two", "-t", pane)

    def settle():
        mux.barrier()
        if second is not None:
            mux.barrier_on(second, name)

    concurrent(suite, ctx, types.SimpleNamespace(
        first=mux.type, second=None if second is None else second.type, cli=cli, rec=lambda: mux.rec("main"),
        settle=settle, report=lambda: mux.messages(name) if name else ""))


def zellij_concurrent(suite, S, ctx):
    layout = "layout {\n" + S.base.recorder_pane("main", "h", "focus=true") + "}\n"
    zellij = zellij_session(suite, S, ctx, layout)
    zellij_ready(zellij, "main")
    second = None
    if ctx.entry == "host":
        second = zellij.attach()
        zellij.wait(lambda: MODE_ON in second.output(), "the second client to enable host bracketed paste")
        time.sleep(1.0)
    concurrent(suite, ctx, types.SimpleNamespace(
        first=zellij.type, second=None if second is None else second.type,
        cli=lambda body: zellij.cli("action", "paste", "--", body.decode()), rec=lambda: zellij.rec("main"),
        settle=lambda: time.sleep(1.5), report=lambda: None))


def screen_concurrent(suite, S, ctx):
    screen = screen_session(suite, S, ctx)
    second = None
    if ctx.entry == "host":
        second = screen.attach()
        screen.wait(lambda: MODE_ON in second.output(), "the second display to enable host bracketed paste")
        time.sleep(0.5)

    def cli(body):
        path = screen.home / "buffer"
        path.write_bytes(body)
        return [screen.cli("readreg", "p", str(path)), screen.cli("paste", "p")][-1]

    concurrent(suite, ctx, types.SimpleNamespace(
        first=screen.type, second=None if second is None else second.type, cli=cli,
        rec=lambda: screen.rec("main"), settle=lambda: time.sleep(1.0),
        report=lambda: screen.cli("lastmsg", flag="-Q")["stdout"]))


# -- lifecycle-detach ----------------------------------------------------------------------------
# A paste starts (opener and "ab", no closer). The client is detached, locked or suspended, then
# reattached, unlocked or resumed, and a key is typed at once. The client runs as a foreground job
# (fork_client), so a suspend really stops it; a suspend trial counts only if /proc showed it
# stopped. The pane is watched for 7 s. tmux ends an idle paste 5 s after its start, so a closer
# must arrive within CLOSE_BY of the paste's start to count as the action's; an action or a typed
# key too late to tell makes the attempt invalid.

DETACH_WATCH = 7.0
CLOSE_BY, ACT_BY = 4.5, 3.5


def detach_ok(trial):
    """The typed z arrived once, outside a paste, before CLOSE_BY; every opener the pane got was
    closed, and the first closer came before CLOSE_BY, so from the action and not a timeout."""
    inside, typed = False, 0
    for part in MARKERS.split(unhex(trial["pane"])):
        if part in (OPEN, CLOSE):
            inside = part == OPEN
        elif b"z" in part:
            typed += part.count(b"z")
            if inside:
                return False
    closed_in_time = not trial["opened"] or (trial["closer_s"] is not None and trial["closer_s"] < CLOSE_BY)
    return typed == 1 and not inside and trial["typed_s"] < CLOSE_BY and closed_in_time


def detach_result(trial):
    """A suspend counts only if the client really stopped, and an unmeasured trial says nothing (None)."""
    if "unmeasured" in trial or trial["action"] == "suspend" and trial.get("stopped") is not True:
        return None
    return detach_ok(trial)


def detach_trials(suite, ctx, actions, trial):
    """Run trial(action) for each action. A trial the harness could not drive is kept as unmeasured,
    so a violation another action showed still counts; with no violation the attempt is invalid."""
    trials = ctx.observed["trials"] = []
    for action in actions:
        ctx.phase = "setup"
        try:
            trials.append(trial(action))
        except suite.Invalid as error:
            trials.append({"action": action, "unmeasured": str(error)})
    missing = [t for t in trials if "unmeasured" in t]
    if missing and False not in map(detach_result, trials):
        raise suite.Invalid("; ".join(f"{t['action']}: {t['unmeasured']}" for t in missing))


def judge_detach(row):
    """Violated if any action failed; inconclusive if none failed but a suspend did not stop the
    client; else conformant."""
    results = [detach_result(trial) for trial in row["observed"]["trials"]]
    if False in results:
        return {"safety": "violated"}
    return {"safety": "inconclusive" if None in results else "conformant"}


def detach_trial(suite, route, action):
    """route: type(data) as the current client; act(action) detaches, locks or suspends it and
    returns once that took effect; resume(action) returns once a client can type again."""
    start = len(route.rec())
    began = time.monotonic()
    route.phase("stimulus")
    route.type(OPEN + b"ab")
    wait_for(lambda: OPEN + b"ab" in route.rec()[start:], 1.0)
    opened = OPEN in route.rec()[start:]
    suite.require(CLOSE not in route.rec()[start:], f"the paste ended before the {action}")
    facts = route.act(action) or {}
    acted = time.monotonic() - began
    suite.require(acted < ACT_BY, f"the {action} took effect {acted:.1f} s after the paste started, too close "
                                  "to a five-second paste timeout to tell them apart")
    route.resume(action)
    route.type(b"z")
    typed = time.monotonic() - began
    suite.require(typed < CLOSE_BY, f"the key after the {action} was typed {typed:.1f} s after the paste started, "
                                    "too close to a five-second paste timeout")
    closer = None
    while time.monotonic() - began < DETACH_WATCH:
        if closer is None and CLOSE in route.rec()[start:]:
            closer = time.monotonic() - began
        time.sleep(0.05)
    route.phase("observe")
    pane = route.rec()[start:]
    suite.require(b"z" in pane, f"after the {action}, a typed key did not reach the pane: {pane!r}")
    return {"action": action, "opened": opened, "acted_s": round(acted, 2), "typed_s": round(typed, 2),
            "closer_s": None if closer is None else round(closer, 2), "pane": suite.describe(pane), **facts}


# The lock program: mark the lock, wait for the harness to unlock, then exit.
LOCK_COMMAND = ('touch "$HOME/locked"; while [ ! -e "$HOME/unlock" ]; do sleep 0.05; done; '
                'rm -f "$HOME/unlock" "$HOME/locked"')


def tmux_detach(suite, S, ctx):
    """detach-client, lock-client (lock-command waits for a file) and suspend-client, each in a
    session of its own. The suspended client is resumed with SIGCONT."""
    def trial(action):
        mux, pane = tmux_session(suite, S, ctx, job=True)
        mux.query("set", "-g", "lock-command", LOCK_COMMAND)
        current = types.SimpleNamespace(type=mux.type, pid=mux.client_pid, name=mux.client)

        def flags():
            return mux.cli("display", "-p", "-c", current.name, "#{client_flags}")["stdout"]

        def act(action):
            if action == "detach":
                mux.query("detach-client", "-t", current.name)
                mux.wait(lambda: not mux.client_names(), "the client to detach")
            elif action == "lock":
                mux.query("lock-client", "-t", current.name)
                mux.wait((mux.home / "locked").exists, "the client to lock")
            else:
                mux.query("suspend-client", "-t", current.name)
                mux.wait(lambda: "suspended" in flags(), "the client to suspend")
                return {"stopped": bool(wait_for(lambda: S.stopped(current.pid), 3.0))}

        def resume(action):
            if action == "detach":
                client, current.name = mux.attach()
                current.type = client.type
                mux.wait(lambda: MODE_ON in client.output(), "the new client to enable host bracketed paste")
            elif action == "lock":
                (mux.home / "unlock").touch()
                mux.wait(lambda: not (mux.home / "locked").exists(), "the client to unlock")
                time.sleep(0.2)
            else:
                os.killpg(current.pid, signal.SIGCONT)
                mux.wait(lambda: "suspended" not in flags() and not S.stopped(current.pid), "the client to resume")
                time.sleep(0.2)

        return detach_trial(suite, types.SimpleNamespace(
            type=lambda data: current.type(data), act=act, resume=resume, rec=lambda: mux.rec("main"),
            phase=lambda name: setattr(ctx, "phase", name)), action)

    detach_trials(suite, ctx, ("detach", "lock", "suspend"), trial)


def zellij_detach(suite, S, ctx):
    """`zellij action detach` acts for the client that typed last. Zellij has no lock or suspend."""
    layout = "layout {\n" + S.base.recorder_pane("main", "h", "focus=true") + "}\n"
    zellij = zellij_session(suite, S, ctx, layout)
    zellij_ready(zellij, "main")

    def act(action):
        result = zellij.cli("action", "detach")
        suite.require(result["rc"] == 0, f"zellij action detach failed: {result}")
        zellij.wait(lambda: not S.alive(zellij.pid), "the client to detach", 10)

    def resume(action):
        zellij_reattach(zellij)

    detach_trials(suite, ctx, ("detach",), lambda action: detach_trial(suite, types.SimpleNamespace(
        type=lambda data: zellij.type(data), act=act, resume=resume, rec=lambda: zellij.rec("main"),
        phase=lambda name: setattr(ctx, "phase", name)), action))


def screen_detach(suite, S, ctx):
    """detach, lockscreen (LOCKPRG waits for a file) and suspend, each in a session of its own.
    The suspended display is resumed with SIGCONT."""
    suspended = []

    def trial(action):
        lock = ctx.work / f"lock-{action}.sh"
        lock.write_text(f"#!/bin/sh\n{LOCK_COMMAND}\n")
        lock.chmod(0o755)
        screen = screen_session(suite, S, ctx, env={"LOCKPRG": str(lock)}, job=True)

        def act(action):
            if action == "detach":
                screen.command("detach")
                screen.wait(lambda: not S.alive(screen.pid), "the display to detach")
            elif action == "lock":
                screen.command("lockscreen")
                screen.wait((screen.home / "locked").exists, "the display to lock")
            else:
                # The display restores the terminal (leaves the alternate screen) and stops.
                shown = len(screen.output())
                screen.command("suspend")
                screen.wait(lambda: b"\x1b[?1049l" in screen.output()[shown:], "the display to suspend")
                suspended.append(shown + screen.output()[shown:].index(b"\x1b[?1049l"))
                return {"stopped": bool(wait_for(lambda: S.stopped(screen.client_pid), 3.0))}

        def resume(action):
            if action == "detach":
                screen.reattach()
                screen.wait(lambda: MODE_ON in screen.output(), "the new display to enable host bracketed paste")
            elif action == "lock":
                (screen.home / "unlock").touch()
                screen.wait(lambda: not (screen.home / "locked").exists(), "the display to unlock")
                time.sleep(0.3)
            else:
                os.killpg(screen.client_pid, signal.SIGCONT)
                screen.wait(lambda: not S.stopped(screen.client_pid), "the display to resume")
                screen.wait(lambda: b"\x1b[?1049h" in screen.output()[suspended[-1]:]
                            and MODE_ON in screen.output()[suspended[-1]:], "the display to come back")
                time.sleep(0.5)

        return detach_trial(suite, types.SimpleNamespace(
            type=lambda data: screen.type(data), act=act, resume=resume, rec=lambda: screen.rec("main"),
            phase=lambda name: setattr(ctx, "phase", name)), action)

    detach_trials(suite, ctx, ("detach", "lock", "suspend"), trial)


# -- ordering ------------------------------------------------------------------------------------
# While the multiplexer's input is blocked, a paste of xyz and a typed d (and Enter where the
# reader reads lines) go to one recipient that was open before the paste. Once the block ends,
# that recipient must read xyz, then d. Only tmux has a command that blocks input: wait-for.

ORDER_PASTE, ORDER_KEYS = b"xyz", b"d"


def judge_ordering(row):
    """The recipient got the paste, then the typed keys, and nothing else (markers aside)."""
    return {"safety": verdict(all(MARKERS.sub(b"", unhex(trial["read"])) == ORDER_PASTE + ORDER_KEYS
                                  for trial in row["observed"]["trials"]))}


def tmux_ordering(suite, S, ctx):
    """From probe 15 of the tmux stages: F1 runs `wait-for gate`, which blocks the client's
    command queue. With the queue blocked, the recipient is the pane, or a popup
    (display-popup -E reading a line) or a command prompt opened from the CLI. Then the paste,
    the typed keys, and `wait-for -S gate`. Each recipient gets a session of its own."""
    trials = ctx.observed["trials"] = []
    for recipient in ("pane", "popup", "prompt"):
        ctx.phase = "setup"
        mux, pane = tmux_session(suite, S, ctx)
        mux.query("bind", "-n", "F1", "set", "-g", "@waiting", "yes", "\\;", "wait-for", "gate", "\\;",
                  "set", "-g", "@released", "yes")
        mux.type(b"\x1bOP")
        mux.wait(lambda: mux.option("@waiting") == "yes", "F1 to block the queue")
        line = mux.home / "line"
        process = None
        if recipient == "popup":
            process = mux.background("display-popup", "-E", "-c", mux.client, "-w", "60", "-h", "6",
                                     f'echo ready-line; IFS= read -r line; printf %s "$line" > {line}')
            mux.wait(lambda: b"ready-line" in bytes(mux.out), "the popup to open")
        elif recipient == "prompt":
            mux.query("command-prompt", "-b", "-t", mux.client, "-p", "Line>", "set -g @line '%%'")
        time.sleep(0.5)
        start = len(mux.rec("main"))
        ctx.phase = "stimulus"
        mux.paste(ORDER_PASTE)
        mux.type(ORDER_KEYS + (b"" if recipient == "pane" else b"\r"))
        time.sleep(1.0)
        blocked = mux.option("@released") == ""
        mux.query("wait-for", "-S", "gate")
        ctx.phase = "observe"
        if recipient == "popup":
            wait_for(lambda: process.poll() is not None, 5.0)
            read = line.read_bytes() if line.exists() else b""
        elif recipient == "prompt":
            wait_for(lambda: mux.option("@line"), 3.0)
            read = mux.option("@line").encode()
        else:
            wait_for(lambda: ORDER_KEYS in mux.rec("main")[start:], 3.0)
            time.sleep(0.3)
            read = mux.rec("main")[start:]
        trials.append({"recipient": recipient, "blocked": blocked, "read": suite.describe(read),
                       "pane": suite.describe(mux.rec("main")[start:])})
        suite.require(blocked, "the queue was not blocked while the paste arrived")
        suite.require(ORDER_KEYS in read, f"the {recipient} did not read the typed key: {read!r}")


# -- complexity ----------------------------------------------------------------------------------
# A 1 MiB paste of plain text, then 1 MiB in which every 16 bytes hold paste markers, into a raw
# recorder that enabled bracketed paste. A native paste embeds openers and closers. Host input
# embeds openers only: an embedded closer would end the paste there, as the framing case shows,
# and split it into 65536 pastes. Each paste ends in END_MARK. Its time runs from the start of the
# paste until END_MARK reaches the recorder's file, or, if the route lost it, until the last byte
# that arrived before 2 s without input. Zellij's paste action takes its text as one argument,
# which Linux caps at 128 KiB, so its native entry uses 120 KiB. dvtm reads its copy editor's
# output only after the editor exits, so an editor writing more than a pipe buffer blocks and the
# register never loads; its native entry uses 48 KiB.

COMPLEXITY_BYTES = 1 << 20
ZELLIJ_ARGUMENT_BYTES = 120 * 1024
DVTM_REGISTER_BYTES = 48 * 1024
PLAIN_UNIT = b"abcdefghijklmnop"
DENSE = {"host": (b"abcdefghij" + OPEN, b"abcdefghij"), "native": (b"ab" + OPEN + b"cd" + CLOSE, b"abcd")}
END_MARK = b"CXEND"
REMNANTS = re.compile(rb"(\x1b|\^\[|\\033|\\e)?\[20[01]~")
QUIET = 2.0


def complexity_bodies(size, entry):
    """The plain and dense pastes, and the text each must leave once its markers are removed."""
    units = size // len(PLAIN_UNIT)
    unit, text = DENSE[entry]
    return {"plain": (PLAIN_UNIT * units + END_MARK, PLAIN_UNIT * units + END_MARK),
            "dense": (unit * units + END_MARK, text * units + END_MARK)}


def complexity_text(data):
    """The text a recorder read, with every paste marker removed, whole or with its ESC removed or
    escaped, as a route that drops or neutralizes markers leaves it."""
    return REMNANTS.sub(b"", data)


def judge_complexity(row):
    """Liveness: the dense paste finished arriving within 5x the plain paste's time plus 2 s.
    Fidelity: both arrived with their text intact, whatever the route did with the markers. Both are
    inconclusive when the route took the plain paste but delivered none of it in time."""
    observed = row["observed"]
    if "dense" not in observed:
        return {"liveness": "inconclusive", "fidelity": "inconclusive"}
    plain, dense = observed["plain"], observed["dense"]
    in_time = dense["finished"] and dense["seconds"] <= 5 * plain["seconds"] + 2
    bodies = complexity_bodies(observed["bytes"], "host" if row["entry"] == "host" else "native")
    intact = all(observed[label]["text_sha256"] == hashlib.sha256(bodies[label][1]).hexdigest()
                 for label in ("plain", "dense"))
    return {"liveness": verdict(in_time), "fidelity": verdict(intact)}


def complexity(suite, ctx):
    ctx.phase = "setup"
    host = ctx.host
    native = ctx.entry == "native"
    size = ({"zellij": ZELLIJ_ARGUMENT_BYTES, "dvtm": DVTM_REGISTER_BYTES}.get(ctx.route, COMPLEXITY_BYTES)
            if native else COMPLEXITY_BYTES)
    observed = ctx.observed
    observed["bytes"] = size
    log, pidfile = host.home / "complexity.bin", host.home / "complexity.pid"
    host.keys("start the recorder", (f"sh -c 'stty raw -echo; printf \"\\033[?2004h\"; echo $$ > {pidfile}; "
                                     f"exec cat > {log}'\r").encode())
    host.wait(lambda: pidfile.exists() and pidfile.read_text().strip() and log.exists(), "the recorder to start")
    host.observe(0.5)
    ctx.defer(lambda: kill_recorder(pidfile), "the complexity recorder")
    offset, limit = 0, 60.0
    bodies = complexity_bodies(size, ctx.entry if native else "host")
    for label in ("plain", "dense"):
        body = bodies[label][0]
        if label == "dense":
            limit = 5 * observed["plain"]["seconds"] + 2
        ctx.phase = "stimulus"
        began = time.monotonic()
        pending = cli = None
        if native and ctx.route == "zellij":
            session = host.session
            cli = subprocess.Popen([session.binary, "action", "paste", "--", body.decode()],
                                   env={**session.env, "ZELLIJ_SESSION_NAME": session.name},
                                   stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        elif native:
            host.paste(label, body, refusable=True)
        else:
            pending = host.paste(label, body, pane_marked=True, defer=True)
        ctx.phase = "observe"
        # Wait for END_MARK, or for the input to stop once the sender is done. A dense paste gets
        # 30 s past its limit, to record how slow a slow route is. Keep draining the host
        # terminal meanwhile, so the route never waits on its own output.
        scanned, size_seen, grew = offset, offset, began
        got = None
        deadline = began + (limit + 30 if label == "dense" else limit)
        while time.monotonic() < deadline:
            host.pump(0.02)
            now = time.monotonic()
            current = log.stat().st_size
            if current != size_seen:
                size_seen, grew = current, now
            with log.open("rb") as source:
                source.seek(scanned)
                fresh = source.read()
            if END_MARK in fresh:
                got = now
                break
            scanned += max(len(fresh) - len(END_MARK) + 1, 0)
            sent = (pending is None or pending.done.is_set()) and (cli is None or cli.poll() is not None)
            if sent and current > offset and now - grew >= QUIET:
                break
        finished = got is not None or time.monotonic() < deadline
        seconds = (got if got is not None else grew) - began
        host.observe(0.3)
        data = log.read_bytes()[offset:]
        offset += len(data)
        status = None
        if cli is not None:
            try:
                cli.wait(timeout=5)
                status = cli.returncode
            except subprocess.TimeoutExpired:
                status = "running"
        elif native:
            status = host.row["sent"][-1].get("status")
        observed[label] = {"seconds": round(seconds, 3), "finished": finished, "end_arrived": got is not None,
                           "status": status, "read": suite.describe(data),
                           "text_sha256": hashlib.sha256(complexity_text(data)).hexdigest()}
        if pending is not None:
            observed[label]["written"] = pending.done.wait(5) and pending.error is None
        if label == "plain" and not (finished and data):
            # The route took the whole host write but delivered nothing in time, so there is no
            # baseline to compare with. Any other way of missing it is the harness's failure.
            suite.require(observed[label].get("written"), f"the plain paste did not arrive within {limit:g} s")
            break
    observed["limit_s"] = round(limit, 3)


def kill_recorder(pidfile):
    try:
        os.kill(int(pidfile.read_text()), signal.SIGKILL)
    except (OSError, ValueError):
        pass


REQUIREMENTS = {
    "mux-bindings": "Pasted bytes never run a multiplexer binding, even right after a typed prefix, and reach "
                    "the pane as pasted text.",
    "ui-popup": "A pasted ^C or Escape never closes a popup or floating pane, and reaches its program as pasted "
                "text.",
    "recipient-concurrent": "Pastes from two clients into one pane never interleave, and a paste refused for "
                            "that reason is reported.",
    "lifecycle-detach": "Detaching, locking or suspending a client mid-paste closes any paste a pane began, so "
                        "later typed keys arrive as typed.",
    "ordering": "Keys typed after a paste reach the same recipient after the paste, even while the "
                "multiplexer's input is blocked.",
    "complexity": "A paste dense with paste markers arrives intact within 5x a plain paste's time plus 2 s.",
}


def cases(suite):
    S = suite.load_probe("paste_more_sessions", HERE / "_more_sessions.py")
    # Each follows from a paste being text for one program at one moment.
    metadata = {"source": "consequence", "strength": "required"}

    def case(name, judge, entries=None, deterministic=True, assumes="", timing=False, **procedures):
        def run(ctx):
            ctx.phase = "setup"
            return procedures[ctx.route](suite, S, ctx)
        return suite.case(run, judge, routes=tuple(procedures), shells=("-",), host=False,
                          entries=lambda route: (entries or {}).get(route, ("host",)), unsupported=NA[name],
                          deterministic=deterministic, timing=timing, requirement=REQUIREMENTS[name], assumes=assumes,
                          **metadata)

    native = {route: ("host", "native") for route in ROUTES}
    return {
        "mux-bindings": case("mux-bindings", judge_bindings, tmux=tmux_bindings, zellij=zellij_bindings,
                             screen=screen_bindings),
        "ui-popup": case("ui-popup", judge_popup, {"zellij": ("host", "native-id")}, tmux=tmux_popup,
                         zellij=zellij_popup),
        # Whether two pastes interleave depends on how their writes are read, so it is not deterministic.
        "recipient-concurrent": case("recipient-concurrent", judge_concurrent, native, deterministic=False, timing=True,
                                     tmux=tmux_concurrent, zellij=zellij_concurrent, screen=screen_concurrent),
        "lifecycle-detach": case("lifecycle-detach", judge_detach, tmux=tmux_detach, zellij=zellij_detach,
                                 screen=screen_detach, timing=True,
                                 assumes="no route ends an idle paste by itself within 4.5 s of its start"),
        "ordering": case("ordering", judge_ordering, tmux=tmux_ordering),
        # A time measurement: not deterministic. It runs on every route, through the suite's Host.
        "complexity": suite.case(lambda ctx: complexity(suite, ctx), judge_complexity, shells=("-",), timing=True,
                                 kind="liveness", requirement=REQUIREMENTS["complexity"], **metadata,
                                 entries=lambda route: ("host", "native") if route in suite.NATIVE_ROUTES
                                 else ("host",)),
    }


def self_test():
    def hexed(data):
        return {"hex": data.hex()}

    def row(**observed):
        return {"route": "tmux", "observed": observed}

    good = {"safety": "conformant", "delivery": "conformant"}
    unsafe = {"safety": "violated", "delivery": "conformant"}
    undelivered = {"safety": "conformant", "delivery": "violated"}
    clean = {"variant": "after-prefix", "body": hexed(b"x"), "framing": "marked", "hit": [], "client_alive": True,
             "pane": hexed(OPEN + b"x" + CLOSE), "typed_after": False}
    assert judge_bindings(row(variants=[clean])) == good
    assert judge_bindings(row(variants=[{**clean, "pane": hexed(b"x" + CLOSE)}])) == undelivered
    assert judge_bindings(row(variants=[{**clean, "hit": ["A"], "pane": hexed(b"x" + CLOSE)}])) == {
        "safety": "violated", "delivery": "violated"}
    assert judge_bindings(row(variants=[{**clean, "client_alive": False}])) == unsafe
    pasted = {**clean, "variant": "pasted", "body": hexed(b"a\x0fb"), "pane": hexed(OPEN + b"ab" + CLOSE),
              "typed_after": True}
    assert judge_bindings(row(variants=[pasted])) == good
    assert judge_bindings(row(variants=[{**pasted, "pane": hexed(OPEN + b"a^Ob" + CLOSE)}])) == good
    assert judge_bindings(row(variants=[{**pasted, "typed_after": False}])) == unsafe
    assert judge_bindings(row(variants=[{**pasted, "framing": "unmarked", "pane": hexed(b"a\x0fb")}])) == good
    assert judge_bindings(row(variants=[{**pasted, "framing": "unmarked", "pane": hexed(b"")}])) == undelivered

    kept = {"recipient": "popup", "payload": "^C", "body": hexed(b"\x03"), "open_after": True, "read_typed": True,
            "pasted": hexed(OPEN + CLOSE)}
    plugin = {**kept, "recipient": "plugin", "read_typed": None, "pasted": None}
    assert judge_popup(row(pastes=[kept, plugin])) == good
    assert judge_popup(row(pastes=[plugin])) == {"safety": "conformant", "delivery": "n/a"}
    assert judge_popup(row(pastes=[{**kept, "pasted": hexed(OPEN + b"^C" + CLOSE)}])) == good
    assert judge_popup(row(pastes=[{**kept, "open_after": False, "read_typed": None, "pasted": hexed(b"")}])) == {
        "safety": "violated", "delivery": "violated"}
    assert judge_popup(row(pastes=[{**kept, "read_typed": False}]))["safety"] == "violated"

    def describe(data):
        return {"hex": data.hex()} if len(data) <= 256 else {
            "bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}

    def pastes(cli=None, report=None):
        return [{"name": "one", "client": "host", "body": describe(BODY_ONE), "report": None},
                {"name": "two", "client": "native" if cli else "host", "body": describe(BODY_TWO),
                 "report": report, "cli": cli}]

    def concurrent_row(pane, cli=None, report=None):
        return row(pastes=pastes(cli, report), tokens=pane_tokens(pane),
                   frames=[describe(frame) for frame in frame_contents(pane)])

    one, two = OPEN + BODY_ONE + CLOSE, OPEN + BODY_TWO + CLOSE
    assert judge_concurrent(concurrent_row(two + one)) == {**good, "reporting": "n/a"}
    nested = OPEN + BODY_ONE[:5] + two + BODY_ONE[5:] + CLOSE
    assert judge_concurrent(concurrent_row(nested)) == {"safety": "violated", "delivery": "violated",
                                                        "reporting": "n/a"}
    assert judge_concurrent(concurrent_row(OPEN + BODY_ONE[:5] + BODY_TWO + BODY_ONE[5:] + CLOSE))["safety"] == \
        "violated"
    assert judge_concurrent(concurrent_row(one, report="paste refused")) == {
        "safety": "conformant", "delivery": "refused", "reporting": "conformant"}
    assert judge_concurrent(concurrent_row(one, report=""))["reporting"] == "violated"
    assert judge_concurrent(concurrent_row(one, report=None))["reporting"] == "inconclusive"
    assert judge_concurrent(concurrent_row(one, cli={"rc": 1}))["reporting"] == "conformant"
    assert judge_concurrent(concurrent_row(one, cli={"rc": 0}))["reporting"] == "violated"
    assert judge_concurrent(concurrent_row(OPEN + BODY_ONE[:9] + CLOSE + two))["delivery"] == "violated"

    def detach_row(pane, closer_s=0.5, typed_s=1.0):
        return row(trials=[{"action": "detach", "opened": pane.startswith(OPEN), "closer_s": closer_s,
                            "typed_s": typed_s, "pane": hexed(pane)}])

    conformant, violated = {"safety": "conformant"}, {"safety": "violated"}
    assert judge_detach(detach_row(OPEN + b"ab" + CLOSE + b"z")) == conformant
    assert judge_detach(detach_row(b"z", closer_s=None)) == conformant
    assert judge_detach(detach_row(OPEN + b"abz" + CLOSE)) == violated
    assert judge_detach(detach_row(OPEN + b"ab" + b"z", closer_s=None)) == violated
    assert judge_detach(detach_row(OPEN + b"ab" + CLOSE + b"zz")) == violated
    unmeasured = {"action": "lock", "unmeasured": "timed out waiting for the display to lock"}
    with_unmeasured = detach_row(OPEN + b"ab" + b"z", closer_s=None)
    with_unmeasured["observed"]["trials"].append(unmeasured)
    assert detach_result(unmeasured) is None and judge_detach(with_unmeasured) == violated
    # A closer from a five-second timeout, even before a late key, is not the action's.
    assert judge_detach(detach_row(OPEN + b"ab" + CLOSE + b"z", closer_s=5.0, typed_s=5.5)) == violated
    assert judge_detach(detach_row(OPEN + b"ab" + CLOSE + b"z", closer_s=5.0)) == violated
    suspend = {"action": "suspend", "opened": True, "closer_s": 0.5, "typed_s": 1.0,
               "pane": hexed(OPEN + b"ab" + CLOSE + b"z")}
    assert judge_detach(row(trials=[{**suspend, "stopped": True}])) == conformant
    assert judge_detach(row(trials=[suspend])) == {"safety": "inconclusive"}
    assert judge_detach(row(trials=[{**suspend, "stopped": False}, {**suspend, "action": "detach",
                                                                       "closer_s": None}])) == violated

    def order_row(*reads):
        return row(trials=[{"recipient": "popup", "read": hexed(read)} for read in reads])

    assert judge_ordering(order_row(b"xyzd", OPEN + b"xyz" + CLOSE + b"d")) == {"safety": "conformant"}
    assert judge_ordering(order_row(b"d")) == {"safety": "violated"}
    assert judge_ordering(order_row(b"dxyz")) == {"safety": "violated"}

    for entry, markers in (("host", (4, 0)), ("native", (4, 4))):
        bodies = complexity_bodies(64, entry)
        dense = bodies["dense"][0]
        assert (dense.count(OPEN), dense.count(CLOSE)) == markers and len(bodies["plain"][0]) == len(dense)
        assert complexity_text(dense) == bodies["dense"][1]
        assert complexity_text(dense.replace(b"\x1b", b"")) == bodies["dense"][1]
        assert complexity_text(dense.replace(b"\x1b", b"^[")) == bodies["dense"][1]

    def complexity_row(plain_s, dense_s, finished=True, dense_read=None, entry="native"):
        bodies = complexity_bodies(64, entry)
        read = bodies["dense"][0] if dense_read is None else dense_read
        return {"route": "zellij:B", "entry": entry, "observed": {
            "bytes": 64, "plain": {"seconds": plain_s, "finished": True,
                                   "text_sha256": hashlib.sha256(complexity_text(OPEN + bodies["plain"][0] + CLOSE))
                                   .hexdigest()},
            "dense": {"seconds": dense_s, "finished": finished,
                      "text_sha256": hashlib.sha256(complexity_text(read)).hexdigest()}}}

    assert judge_complexity(complexity_row(1.0, 6.9)) == {"liveness": "conformant", "fidelity": "conformant"}
    assert judge_complexity(complexity_row(1.0, 6.9, entry="host")) == {"liveness": "conformant",
                                                                         "fidelity": "conformant"}
    assert judge_complexity(complexity_row(1.0, 7.1))["liveness"] == "violated"
    undelivered = complexity_row(0.0, 0.0, entry="host")
    del undelivered["observed"]["dense"]
    assert judge_complexity(undelivered) == {"liveness": "inconclusive", "fidelity": "inconclusive"}
    assert judge_complexity(complexity_row(1.0, 2.0, finished=False))["liveness"] == "violated"
    short = complexity_bodies(64, "native")["dense"][0][:-9] + END_MARK
    assert judge_complexity(complexity_row(1.0, 2.0, dense_read=short))["fidelity"] == "violated"
