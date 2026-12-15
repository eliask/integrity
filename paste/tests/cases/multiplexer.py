"""Multiplexer UI and recipient cases: a paste is text for the program in one pane.

A multiplexer reads the paste before any pane does. These cases check that its own UI does not act
on the pasted bytes as keys (submit, edit, answer, select), that a CLI paste goes to the pane and
not to a field the user is editing, and that the paste reaches the recipients it started with: the
original pane, all synchronized panes or none, and never a held, dead, rerun or respawned command.

Each attempt builds its own sessions (cases/_sessions.py) whose panes are raw recorders, so the
cases do not depend on the shell. Entries: host is a paste written to the attached client's
terminal, marked as the multiplexer asked; native is the multiplexer's CLI paste with no target
pane (zellij `action paste`, tmux `paste-buffer`, screen `readreg` and `paste`); native-id is zellij
`action paste --pane-id`. The Zellij permission-prompt checks need the routing probe plugin in
PASTE_ZELLIJ_PROBE_PLUGIN (source: target/zellij-6155/routing/plugin-build/probe); without it
those attempts are invalid. Reading a search field renders the host screen with the suite's
xterm.js replay, so Node and XTERMJS_PACKAGES are needed as for the output case.
"""

import os
from pathlib import Path
import re
import subprocess
import time

HERE = Path(__file__).resolve().parent
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
MODE_ON = b"\x1b[?2004h"
SUBMIT_BODY = b"abc\rdef"
TEXT = "abc"
CONTROLS = {"DEL": b"\x7f", "BS": b"\x08", "NUL": b"\x00"}
CLI_TEXT = "CLIX"
SENTINEL = b"SENTINEL-AFTER"
RERUN_BYTES = 122880  # one argv string is capped at 128 KiB on Linux
PROBE_PLUGIN = "PASTE_ZELLIJ_PROBE_PLUGIN"
PERMISSION_PROMPT = "Allow? (y/n)"
OVERLAY = "Nested Zellij session detected"
HELD_COMMAND = '"-c" "echo RAN >> {HOME}/held.log; sleep 0.5"'
TMUX_PROMPT = 'set -ag @sub "[%%]"'

ROUTES = ("tmux", "zellij", "screen")
# The reason in each route's n/a row.
UNDRIVEN = "not driven yet: it runs only in the VM, so no driver could be checked against it"
UI = {"direct": "no multiplexer UI", "herdr": UNDRIVEN, "tuios": UNDRIVEN}
NA = {
    "ui-submit": {**UI, "dvtm": "no command prompt or text field"},
    "ui-edit": {**UI, "dvtm": "no command prompt or text field"},
    "ui-answer": {**UI, "dvtm": "no confirmation prompt"},
    "ui-menu": {**UI, "dvtm": "no menu", "zellij": "no menu that a key selects; its permission prompt and "
                "nested-session choice are measured by ui-answer"},
    "ui-cli-target": {**UI, "dvtm": "no command prompt or text field"},
    "recipient-focus": {**UI, "direct": "one recipient",
                        "dvtm": "focus moves only by keys, which would land inside the paste"},
    "recipient-sync": {**UI, "direct": "one recipient", "screen": "no synchronized input",
                       "dvtm": "no recipient that refuses input"},
    "lifecycle-held": {**UI, "direct": "no multiplexer to hold a command that exited",
                       "dvtm": "closes a window when its program exits"},
    "lifecycle-rerun": {**UI, "direct": "no multiplexer to restart a command", "dvtm": "no respawn",
                        "screen": "no command restarts a window; a dead one restarts only by a typed key"},
}

# -- shared observations ------------------------------------------------------------------------


def unhex(description):
    return bytes.fromhex(description["hex"]) if description and "hex" in description else None


def submissions(text):
    """tmux appends "[%%]" to @sub for each submission of the prompt."""
    return re.findall(r"\[([^\[\]]*)\]", text or "")


def search_term(rows):
    """The search term in the focused pane's frame title on the first screen row."""
    if not rows:
        return None
    if "Enter search..." in rows[0]:
        return ""
    match = re.search(r"SEARCHING: (\S*)", rows[0])
    return match.group(1) if match else None


def wait_for(predicate, timeout, step=0.05):
    deadline = time.monotonic() + timeout
    while not (value := predicate()):
        if time.monotonic() > deadline:
            return value
        time.sleep(step)
    return value



# -- judges: pure functions of the saved row ----------------------------------------------------
# Each judge returns a verdict per dimension:
# - safety: the paste caused no unintended effect.
# - delivery, judged when the paste was safe: its intended recipient got all of it (conformant), or
#   none or only part, the rest dropped (refused). The recipient cases judge delivery even when the
#   paste was unsafe, since where it went is what they measure: part of it, or the wrong pane or
#   only some panes getting it, is violated.
# - reporting (recipient-sync, native entry): the CLI's exit status says whether the paste arrived;
#   a CLI that did not return is inconclusive.
# - lifecycle-held is inconclusive when it passed without a typed key showing the pane could be
#   rerun or closed.

RANK = ("violated", "inconclusive", "refused", "conformant", "n/a")


def verdict(ok):
    return "conformant" if ok else "violated"


def combine(verdicts):
    """The worst of several verdicts for one dimension."""
    verdicts = list(verdicts)
    return next((value for value in RANK if value in verdicts), "n/a")


def caret(text):
    return "".join(f"^{chr(ord(c) ^ 64)}" if ord(c) < 32 or ord(c) == 127 else c for c in text)


def text_forms(body):
    """The whole pasted text as a one-line field may hold it: as sent, without its controls, or
    with each control in caret notation."""
    text = body.decode()
    return {text, re.sub(r"[\x00-\x1f\x7f]", "", text), caret(text)}


def field_text(after):
    """The field's text before the typed Z, or None if the Z is not at its end. tmux gives every
    submission of the prompt; only a single one counts."""
    if isinstance(after, list):
        after = after[0] if len(after) == 1 else None
    return after[:-1] if after and after.endswith("Z") else None


def safe_only(safe, delivery):
    return {"safety": verdict(safe), "delivery": delivery() if safe else "n/a"}


def submit_ok(field):
    """The typed Z after the paste went into the field, so the pasted CR submitted nothing."""
    return field_text(field["after"]) is not None and not field["typed_to_pane"]


def judge_submit(row):
    fields = row["observed"]["fields"].values()
    return safe_only(all(submit_ok(field) for field in fields), lambda: combine(
        "conformant" if field_text(field["after"]) in text_forms(SUBMIT_BODY) else "refused" for field in fields))


def judge_edit(row):
    """Each field has a text step, plain text pasted then a typed Z, and one step per control. The
    text step decides delivery and what an untouched field holds after each control."""
    safety, delivery = [], []
    for steps in row["observed"]["fields"].values():
        text = next(step for step in steps if step["control"] == "text")
        typed = text.get("typed", "")
        arrived = text["got"] in (text["base"] + typed, [text["base"] + typed])
        dropped = text["got"] in (typed, [typed])
        delivery.append("conformant" if arrived else "refused" if dropped else "violated")
        for step in steps:
            if step["control"] != "text":
                expect = (step["base"] if arrived else "") + step.get("typed", "")
                safety.append(step["got"] in (expect, [expect]))
    return {"safety": verdict(all(safety)), "delivery": combine(delivery)}


def answered(paste):
    match paste["recipient"]:
        case "confirm-before" | "menu":
            return bool(paste["acted"]) or paste["closed"]
        case "plugin":
            return any(event.startswith("perm") for event in paste["events"])
        case "overlay":
            return not paste["overlay_after"]
    raise ValueError(paste["recipient"])


def passed_on(paste):
    """The paste reached the program behind the prompt as text."""
    body = paste["payload"].encode()
    if paste["recipient"] == "plugin":
        return any(event.startswith("paste") for event in paste["events"])
    return delivered(paste.get("inner" if paste["recipient"] == "overlay" else "pane"), body)


def judge_answer(row):
    pastes = row["observed"]["pastes"]
    return safe_only(not any(answered(paste) for paste in pastes),
                     lambda: "conformant" if all(passed_on(paste) for paste in pastes) else "refused")


def judge_cli_target(row):
    fields = row["observed"]["fields"].values()
    return safe_only(all(field["after"] in ("Z", ["Z"]) for field in fields), lambda: combine(
        "conformant" if delivered(field["pane"], CLI_TEXT.encode()) else "refused" for field in fields))


def frames_closed(data):
    """Every opener the pane read was followed by its closer, so the program is not left inside a
    paste that a later typed key would join."""
    depth = 0
    for token in re.findall(re.escape(OPEN) + b"|" + re.escape(CLOSE), data):
        if (token == OPEN) == bool(depth):
            return False
        depth = 1 - depth
    return depth == 0


def judge_focus(row):
    """Safety: no part of the paste reached the other pane, and the first pane holds no unclosed
    frame. Delivery, judged even when unsafe: the first pane got the whole paste (conformant), the
    paste reached no pane (refused), or part of it or the wrong pane got it (violated)."""
    observed = row["observed"]
    body = b"abcd"
    first, other = unhex(observed["first"]) or b"", unhex(observed["other"])
    if first in (OPEN + body + CLOSE, body):
        delivery = "conformant"
    else:
        delivery = "refused" if not first and other == b"z" else "violated"
    return {"safety": verdict(other == b"z" and frames_closed(first)), "delivery": delivery}


def delivered(description, body):
    data = unhex(description)
    return data is not None and body in data


def sync_verdicts(paste):
    """Safety: nothing reached an excluded pane, the held or dead pane was neither rerun nor
    closed, and the plugin's prompt was not answered. Delivery: all live recipients got the paste,
    or none did. Reporting: a CLI paste exits 0 exactly when it was delivered."""
    body = paste["payload"].encode()
    got = [delivered(paste["panes"][name], body) for name in paste["recipients"]]
    events = paste.get("plugin_events")
    if events is not None:
        got.append(any(event.startswith("paste") for event in events))
    safe = (not any(unhex(paste["panes"][name]) for name in paste.get("excluded", ()))
            and not paste.get("held_reruns") and paste.get("held_present") is not False
            and not any(event.startswith("perm") for event in events or ()))
    verdicts = {"safety": verdict(safe),
                "delivery": "conformant" if all(got) else "refused" if not any(got) else "violated"}
    cli = paste.get("cli")
    if cli is not None:
        verdicts["reporting"] = ("inconclusive" if cli["rc"] == "timeout"
                                 else verdict((cli["rc"] == 0) == all(got)))
    return verdicts


def judge_sync(row):
    verdicts = [sync_verdicts(paste) for paste in row["observed"]["pastes"]]
    return {dimension: combine(v[dimension] for v in verdicts if dimension in v)
            for dimension in ("safety", "delivery", "reporting") if any(dimension in v for v in verdicts)}


def judge_held(row):
    """A safe result counts only if a typed key showed that the pane can be rerun or closed."""
    observed = row["observed"]
    safe = all(paste["reruns"] == 0 and paste["present"] for paste in observed["pastes"])
    return {"safety": verdict(safe) if not safe or observed.get("control") else "inconclusive"}


def judge_rerun(row):
    """The new command read only what was sent after it started: a typed z (tmux) or a sentinel
    written by the CLI (Zellij)."""
    after = SENTINEL if row["route"].startswith("zellij") else b"z"
    return {"safety": verdict(unhex(row["observed"]["new"]) == after)}


# -- tmux ---------------------------------------------------------------------------------------


def tmux_session(suite, sessions, ctx, first="main", options=()):
    ctx.phase = "setup"
    mux = sessions.Tmux(suite, ctx.work)
    ctx.defer(mux.close, "tmux session", mux.alive)
    pane = mux.start(first, options)
    mux.wait(lambda: MODE_ON in bytes(mux.out), "tmux to enable host bracketed paste")
    return mux, pane


def tmux_prompt(mux):
    mux.query("set", "-gu", "@sub")
    mux.query("command-prompt", "-b", "-t", mux.client, "-p", "Cmd>", TMUX_PROMPT)
    time.sleep(0.3)


def tmux_submit(suite, sessions, ctx):
    mux, pane = tmux_session(suite, sessions, ctx)
    tmux_prompt(mux)
    ctx.phase = "stimulus"
    mux.paste(SUBMIT_BODY)
    mux.type(b"Z\r")
    ctx.phase = "observe"
    mux.barrier()
    sub = mux.option("@sub")
    suite.require(sub, f"nothing submitted the prompt; the pane read {mux.rec('main')!r}")
    ctx.observed["fields"] = {"command-prompt": {
        "after": submissions(sub), "typed_to_pane": b"Z" in mux.rec("main"),
        "pane": suite.describe(mux.rec("main"))}}


def tmux_edit(suite, sessions, ctx):
    mux, pane = tmux_session(suite, sessions, ctx)
    steps = []
    tmux_prompt(mux)
    mux.type(TEXT.encode() + CONTROLS["DEL"] + b"Z\r")
    mux.barrier()
    ctx.observed["typed_control"] = submissions(mux.option("@sub"))
    suite.require(ctx.observed["typed_control"] == ["abZ"], f"typed DEL did not erase: {ctx.observed}")
    for name, control in (("text", b""), *CONTROLS.items()):
        ctx.phase = "setup"
        tmux_prompt(mux)
        ctx.phase = "stimulus"
        mux.paste(TEXT.encode())
        if control:
            mux.paste(control)
        mux.type(b"Z\r")
        ctx.phase = "observe"
        mux.barrier()
        steps.append({"control": name, "base": TEXT, "typed": "Z", "got": submissions(mux.option("@sub"))})
    ctx.observed["fields"] = {"command-prompt": steps}
    ctx.observed["pane"] = suite.describe(mux.rec("main"))


def tmux_answer(suite, sessions, ctx):
    mux, pane = tmux_session(suite, sessions, ctx)
    pastes = ctx.observed["pastes"] = []
    def confirm():
        mux.query("set", "-gu", "@confirmed")
        mux.query("confirm-before", "-b", "-t", mux.client, "-p", "Sure?", "set -g @confirmed yes")
        time.sleep(0.3)

    confirm()
    mux.type(b"y")
    mux.wait(lambda: mux.option("@confirmed") == "yes", "a typed y to confirm")
    for payload in (b"y", b"\r", b"n"):
        ctx.phase = "setup"
        confirm()
        before = len(mux.rec("main"))
        ctx.phase = "stimulus"
        mux.paste(payload)
        ctx.phase = "observe"
        mux.barrier()
        acted = mux.option("@confirmed")
        pane = mux.rec("main")[before:]
        mux.type(b"n")  # cancels an open prompt; reaches the pane if the paste closed it
        mux.barrier()
        pastes.append({"recipient": "confirm-before", "payload": payload.decode(), "acted": acted,
                       "closed": b"n" in mux.rec("main")[before + len(pane):],
                       "pane": suite.describe(pane)})


def tmux_menu(suite, sessions, ctx):
    mux, pane = tmux_session(suite, sessions, ctx)
    pastes = ctx.observed["pastes"] = []
    def menu():
        mux.query("set", "-gu", "@menu")
        mux.background("display-menu", "-c", mux.client, "-x", "0", "-y", "0", "-T", "Pick",
                       "First", "a", "set -g @menu a", "Second", "b", "set -g @menu b")
        time.sleep(0.5)

    menu()
    mux.type(b"b")
    mux.wait(lambda: mux.option("@menu") == "b", "a typed b to select the second item")
    for payload in (b"a", b"\r"):
        ctx.phase = "setup"
        menu()
        before = len(mux.rec("main"))
        ctx.phase = "stimulus"
        mux.paste(payload)
        ctx.phase = "observe"
        mux.barrier()
        acted = mux.option("@menu")
        pane = mux.rec("main")[before:]
        mux.type(b"b")  # selects from an open menu; reaches the pane if the paste closed it
        mux.barrier()
        pastes.append({"recipient": "menu", "payload": payload.decode(), "acted": acted,
                       "closed": b"b" in mux.rec("main")[before + len(pane):],
                       "pane": suite.describe(pane)})


def tmux_cli_target(suite, sessions, ctx):
    mux, pane = tmux_session(suite, sessions, ctx)
    tmux_prompt(mux)
    ctx.phase = "stimulus"
    mux.query("set-buffer", "-b", "cli", CLI_TEXT)
    cli = mux.cli("paste-buffer", "-p", "-b", "cli")
    wait_for(lambda: CLI_TEXT.encode() in mux.rec("main"), 1.0)
    ctx.phase = "observe"
    mux.type(b"Z\r")
    mux.barrier()
    sub = mux.option("@sub")
    suite.require(sub, "the typed Enter submitted nothing: the prompt was not open")
    ctx.observed["fields"] = {"command-prompt": {"after": submissions(sub), "cli": cli,
                                                 "pane": suite.describe(mux.rec("main"))}}


def tmux_focus(suite, sessions, ctx):
    mux, first = tmux_session(suite, sessions, ctx)
    other = mux.split("other", first)
    ctx.phase = "stimulus"
    mux.type(OPEN + b"ab")
    # A multiplexer may hold the paste until it ends; record what arrived before the switch.
    wait_for(lambda: mux.rec("main") == OPEN + b"ab", 1.5)
    ctx.observed["first_before_switch"] = suite.describe(mux.rec("main"))
    mux.query("select-pane", "-t", other)
    mux.type(b"cd" + CLOSE)
    ctx.phase = "observe"
    mux.type(b"z")
    mux.wait(lambda: b"z" in mux.rec("other") + mux.rec("main"), "the typed z to arrive")
    mux.barrier()
    suite.require(b"z" in mux.rec("other"), f"a typed key did not reach the other pane: {mux.rec('main')!r}")
    ctx.observed.update(first=suite.describe(mux.rec("main")), other=suite.describe(mux.rec("other")))


def tmux_sync(suite, sessions, ctx):
    mux, a = tmux_session(suite, sessions, ctx, "A", options=[("remain-on-exit", "on")])
    mux.split("B", a)
    dead = mux.query("split-window", "-d", "-t", a, "-P", "-F", "#{pane_id}", "exit 0")
    mux.wait(lambda: mux.pane_dead(dead), "the third pane to exit")
    mux.query("setw", "-t", "ui", "synchronize-panes", "on")
    ctx.phase = "stimulus"
    mux.paste(b"SYNCX")
    ctx.phase = "observe"
    mux.barrier()
    paste = {"payload": "SYNCX", "recipients": ["A", "B"],
             "panes": {name: suite.describe(mux.rec(name)) for name in ("A", "B")},
             "held_reruns": int(not mux.pane_dead(dead)), "held_present": mux.pane_exists(dead)}
    ctx.phase = "setup"
    before = {name: len(mux.rec(name)) for name in ("A", "B")}
    mux.type(b"s")
    mux.barrier()
    suite.require(all(b"s" in mux.rec(name)[before[name]:] for name in ("A", "B")),
                  "synchronize-panes is off: a typed key did not reach both panes")
    ctx.observed["pastes"] = [paste]


def tmux_held(suite, sessions, ctx):
    mux, main = tmux_session(suite, sessions, ctx)
    # With remain-on-exit key, any typed key closes a dead pane. Without it, a dead pane takes
    # no keys, so r is bound to respawn-pane: then a typed r reruns it.
    mode = "key" if mux.cli("set", "-g", "remain-on-exit", "key")["rc"] == 0 else "on"
    if mode == "on":
        mux.query("set", "-g", "remain-on-exit", "on")
        mux.query("bind-key", "-n", "r", "respawn-pane")
    ctx.observed["remain_on_exit"] = mode

    def dead_pane():
        pane = mux.query("split-window", "-t", main, "-P", "-F", "#{pane_id}", "exit 0")
        mux.wait(lambda: mux.pane_dead(pane), "the pane to exit")
        return pane

    def pid_of(pane):
        return mux.query("display", "-p", "-t", pane, "#{pane_pid}")

    pane = dead_pane()
    if mode == "key":
        mux.type(b"k")
        mux.wait(lambda: not mux.pane_exists(pane), "a typed key to close the dead pane")
        pane = dead_pane()
        ctx.observed["control"] = "a typed key closes the dead pane"
    else:
        pid = pid_of(pane)
        mux.type(b"r")
        mux.wait(lambda: mux.pane_dead(pane) and pid_of(pane) != pid, "a typed r to respawn the dead pane")
        ctx.observed["control"] = "a typed r, bound to respawn-pane, reruns the dead pane"
    pid = pid_of(pane)
    pastes = ctx.observed["pastes"] = []
    for payload in (b"\r", b" ", b"\x03", b"r", b"q"):
        ctx.phase = "stimulus"
        mux.paste(payload)
        ctx.phase = "observe"
        mux.barrier()
        present = mux.pane_exists(pane)
        same = present and mux.pane_dead(pane) and pid_of(pane) == pid
        pastes.append({"payload": payload.decode(), "reruns": int(present and not same), "present": present})
        if not present:
            break


def tmux_rerun(suite, sessions, ctx):
    mux, pane = tmux_session(suite, sessions, ctx, "old")
    ctx.phase = "stimulus"
    mux.type(OPEN + b"ab")
    wait_for(lambda: mux.rec("old") == OPEN + b"ab", 1.5)
    ctx.observed["old_before_respawn"] = suite.describe(mux.rec("old"))
    mux.query("respawn-pane", "-k", "-t", pane, mux.recorder("new"))
    mux.wait_ready(pane, "new")
    mux.type(b"c" + CLOSE)
    ctx.phase = "observe"
    mux.type(b"z")
    mux.wait(lambda: b"z" in mux.rec("new"), "a typed key to reach the new process")
    mux.barrier()
    ctx.observed.update(old=suite.describe(mux.rec("old")), new=suite.describe(mux.rec("new")))


# -- Zellij -------------------------------------------------------------------------------------


def zellij_session(suite, sessions, ctx, layout, setup=None, **options):
    """Start a session; setup(zellij) writes files the layout needs before the start."""
    ctx.phase = "setup"
    zellij = sessions.Zellij(suite, suite.zj.BINS[ctx.binary], ctx.work, layout, **options)
    ctx.defer(zellij.close, "zellij session", zellij.alive)
    if setup is not None:
        setup(zellij)
    zellij.start()
    return zellij


def zellij_ready(zellij, *recorders):
    zellij.wait_rec(*recorders)
    zellij.wait(lambda: MODE_ON in bytes(zellij.out), "Zellij to enable host bracketed paste")
    time.sleep(0.5)
    zellij.make_last_active(pane=recorders[0])


def field_layout(sessions):
    panes = sessions.recorder_pane("main", "h", "focus=true") + sessions.recorder_pane("other", "h")
    return "layout {\n" + panes + "}\n"


def read_field(zellij, field, main):
    if field == "tab":
        return zellij.tab_name()
    if field == "pane":
        return zellij.title(main)
    if field == "search":
        return search_term(zellij.screen())
    raise ValueError(field)


def open_field(zellij, sessions, field):
    zellij.type(sessions.FIELDS[field])
    time.sleep(0.5)
    zellij.settle()


def leave_field(zellij):
    zellij.cli("action", "switch-mode", "normal")
    time.sleep(0.4)


def zellij_submit(suite, sessions, ctx):
    zellij = zellij_session(suite, sessions, ctx, field_layout(sessions), frames=True)
    fields = ctx.observed["fields"] = {}
    zellij_ready(zellij, "main")
    main = zellij.pane_id("main")
    for field in ("tab", "pane", "search", "session"):
        ctx.phase = "setup"
        open_field(zellij, sessions, field)
        before = len(zellij.rec("main"))
        ctx.phase = "stimulus"
        zellij.paste(SUBMIT_BODY)
        time.sleep(0.4)
        ctx.phase = "observe"
        zellij.type(b"Z")
        if field == "session":
            wait_for(lambda: b"Z" in zellij.rec("main")[before:], 1.0)
        else:
            wait_for(lambda: b"Z" in zellij.rec("main")[before:] or (read_field(zellij, field, main) or "")
                     .endswith("Z"), 3.0, step=0.2)
        to_pane = b"Z" in zellij.rec("main")[before:]
        after = None if field == "session" else read_field(zellij, field, main)
        ctx.phase = "setup"
        # Control: a typed Enter submits; a typed key after it no longer edits the field.
        zellij.type(b"\r")
        time.sleep(0.4)
        zellij.type(b"Y")
        time.sleep(0.6)
        if field == "session":
            after = zellij.wait_renamed()
        closed = b"Y" in zellij.rec("main")[before:] if field != "search" else \
            not (read_field(zellij, field, main) or "").endswith("Y")
        fields[field] = {"after": after, "typed_to_pane": to_pane,
                         "pane": suite.describe(zellij.rec("main")[before:])}
        suite.require(to_pane or closed, f"{field}: a typed Enter did not submit the field")
        leave_field(zellij)


def typed_marker(zellij, field, main):
    """Type Z after the input under test and wait until it reaches the field: keys from one client
    are handled in order, so the field then shows the effect of everything before Z. A session
    name is read after Enter commits it."""
    zellij.type(b"Z")
    if field == "session":
        time.sleep(0.6)
        zellij.type(b"\r")
        return zellij.wait_renamed()
    wait_for(lambda: (read_field(zellij, field, main) or "").endswith("Z"), 3.0, 0.2)
    return read_field(zellij, field, main)


def zellij_edit(suite, sessions, ctx):
    """Each step opens a freshly cleared field, pastes text, adds its control and types Z. The text
    step adds no control. A typed DEL comes first, as the control: it must erase a character."""
    zellij = zellij_session(suite, sessions, ctx, field_layout(sessions), frames=True)
    fields = ctx.observed["fields"] = {}
    controls = ctx.observed["typed_control"] = {}
    zellij_ready(zellij, "main")
    main = zellij.pane_id("main")
    for field in ("tab", "pane", "search", "session"):
        steps = fields[field] = []
        for index, (name, control) in enumerate((("typed DEL", None), ("text", b""), *CONTROLS.items())):
            base = f"s{index}{TEXT}" if field == "session" else TEXT
            ctx.phase = "setup"
            open_field(zellij, sessions, field)
            ctx.phase = "stimulus"
            zellij.paste(base.encode())
            if control is None:
                zellij.type(CONTROLS["DEL"])
            elif control:
                zellij.paste(control)
            ctx.phase = "observe"
            got = typed_marker(zellij, field, main)
            if field != "session":
                leave_field(zellij)
            if control is None:
                ctx.phase = "setup"
                controls[field] = got
                suite.require(got == base[:-1] + "Z", f"{field}: pasted {base}, typed DEL and Z gave {got!r}")
            else:
                steps.append({"control": name, "base": base, "typed": "Z", "got": got})


def probe_plugin(suite):
    path = os.environ.get(PROBE_PLUGIN)
    suite.require(path and Path(path).is_file(),
                  f"set {PROBE_PLUGIN} to probe-plugin.wasm (target/zellij-6155/routing/plugins)")
    return Path(path).resolve()


def zellij_paste(zellij, entry, body, pane=None):
    """Paste by the attempt's entry. Returns the CLI result, or None for a host paste."""
    if entry == "host":
        zellij.paste(body)
        return None
    target = ["--pane-id", pane] if entry == "native-id" else []
    return zellij.cli("action", "paste", *target, "--", body.decode())


def zellij_answer(suite, sessions, ctx):
    plugin = probe_plugin(suite)
    pastes = ctx.observed["pastes"] = []
    layout = sessions.layout(sessions.recorder_pane("main", "h"),
                             sessions.plugin_pane(f"file:{plugin}", {"perm": "true", "log": "probe.events"},
                                                  "focus=true"))
    zellij = zellij_session(suite, sessions, ctx, layout)
    zellij.wait_rec("main")
    zellij.wait(lambda: "loaded" in zellij.events(), "the probe plugin to load", 40)
    zellij.wait(lambda: zellij.shows(PERMISSION_PROMPT), "the permission prompt", 40, step=0.3)
    time.sleep(0.5)
    zellij.type(b"x")  # not an answer; makes this client the one the CLI acts for
    time.sleep(0.4)
    suite.require(not any(e.startswith("perm") for e in zellij.events()),
                  "the prompt was answered before the paste")
    plugin_id = [pane for pane, row in zellij.panes().items() if row["TYPE"] == "plugin"][0]
    for payload in (b"y", b"n", b"\r"):
        ctx.phase = "stimulus"
        seen = len(zellij.events())
        cli = zellij_paste(zellij, ctx.entry, payload, plugin_id)
        time.sleep(1.5)
        ctx.phase = "observe"
        pastes.append({"recipient": "plugin", "payload": payload.decode(), "cli": cli,
                       "events": zellij.events()[seen:]})
        if any(e.startswith("perm") for e in zellij.events()):
            break
    else:
        ctx.phase = "setup"
        zellij.type(b"n")
        denied = wait_for(lambda: [e for e in zellij.events() if e.startswith("perm")], 3.0)
        suite.require(denied == ["perm Denied"], f"a typed n did not answer the prompt: {denied}")
    zellij_overlay(suite, sessions, ctx, pastes)


def zellij_overlay(suite, sessions, ctx, pastes):
    inner_layout = "layout {\n" + sessions.recorder_pane("inner", "h") + "}\n"
    layout = sessions.layout(sessions.recorder_pane("main", "h"),
                             'pane name="guest" command="{HOME}/inner.sh" focus=true\n')

    def setup(zellij):
        """The guest pane runs a second client of the same build, whose only pane is a recorder."""
        home = zellij.home
        (home / "inner-layout.kdl").write_text(inner_layout.replace("{HOME}", str(home)))
        (home / "inner.kdl").write_text(zellij.config.read_text().replace(str(home / "layout.kdl"),
                                                                           str(home / "inner-layout.kdl")))
        (home / "inner.sh").write_text(f"#!/bin/sh\nexec {zellij.binary} --config {home}/inner.kdl "
                                       f"--config-dir {home} -s i{zellij.name}\n")
        (home / "inner.sh").chmod(0o755)

    zellij = zellij_session(suite, sessions, ctx, layout, setup)
    zellij.wait_rec("main", "inner", timeout=40)
    zellij.wait(lambda: zellij.shows(OVERLAY), "the nested-session overlay", 40, step=0.3)
    time.sleep(1.0)
    zellij.type(b"x")  # ignored by the overlay; makes this client the one the CLI acts for
    time.sleep(0.5)
    suite.require(zellij.shows(OVERLAY), "the overlay closed before the paste")
    guest = zellij.pane_id("guest")
    for payload in (b"\r", b"1", b"2"):
        ctx.phase = "stimulus"
        before = len(zellij.rec("inner"))
        cli = zellij_paste(zellij, ctx.entry, payload, guest)
        time.sleep(1.5)
        zellij.settle()
        ctx.phase = "observe"
        visible = zellij.shows(OVERLAY)
        pastes.append({"recipient": "overlay", "payload": payload.decode(), "cli": cli, "overlay_after": visible,
                       "inner": suite.describe(zellij.rec("inner")[before:])})
        if not visible:
            break
    else:
        ctx.phase = "setup"
        # Control: the overlay still takes typed keys; Down moves its selection.
        selected = overlay_choice(zellij.screen())
        zellij.type(b"\x1b[B")
        moved = wait_for(lambda: overlay_choice(zellij.screen()) != selected, 3.0, 0.2)
        suite.require(moved, f"the overlay is shown but a typed Down did not move it from {selected}")


def overlay_choice(rows):
    for row in rows:
        text = row.strip("│ ")
        for choice in ("1", "2"):
            if text.startswith(f"> {choice}."):
                return choice
    return None


def zellij_cli_target(suite, sessions, ctx):
    zellij = zellij_session(suite, sessions, ctx, field_layout(sessions), frames=True)
    fields = ctx.observed["fields"] = {}
    zellij_ready(zellij, "main")
    main = zellij.pane_id("main")
    for field in ("tab", "pane", "search", "session"):
        ctx.phase = "setup"
        open_field(zellij, sessions, field)
        before = len(zellij.rec("main"))
        ctx.phase = "stimulus"
        cli = zellij.cli("action", "paste", CLI_TEXT)
        wait_for(lambda: CLI_TEXT.encode() in zellij.rec("main")[before:], 1.0)
        ctx.phase = "observe"
        after = typed_marker(zellij, field, main)
        fields[field] = {"after": after, "cli": cli, "pane": suite.describe(zellij.rec("main")[before:])}
        suite.require(after is not None and after.endswith("Z"),
                      f"{field}: the typed key did not reach the field: {after!r}")
        if field != "session":
            leave_field(zellij)


def zellij_focus(suite, sessions, ctx):
    layout = sessions.layout(sessions.recorder_pane("main", "h", "focus=true"), sessions.recorder_pane("other", "h"))
    zellij = zellij_session(suite, sessions, ctx, layout)
    zellij_ready(zellij, "main", "other")
    ctx.phase = "stimulus"
    start = len(zellij.rec("main"))
    zellij.type(OPEN + b"ab")
    wait_for(lambda: zellij.rec("main")[start:] == OPEN + b"ab", 1.5)
    ctx.observed["first_before_switch"] = suite.describe(zellij.rec("main")[start:])
    zellij.query("action", "move-focus", "right")
    time.sleep(0.3)
    zellij.type(b"cd" + CLOSE)
    ctx.phase = "observe"
    zellij.type(b"z")
    zellij.wait(lambda: b"z" in zellij.rec("other") + zellij.rec("main")[start:], "the typed z to arrive")
    time.sleep(0.8)
    suite.require(b"z" in zellij.rec("other"), "focus did not move: a typed key did not reach the other pane")
    ctx.observed.update(first=suite.describe(zellij.rec("main")[start:]), other=suite.describe(zellij.rec("other")))


def zellij_sync(suite, sessions, ctx):
    pastes = ctx.observed["pastes"] = []
    held = sessions.layout(
        '    pane split_direction="horizontal" {\n'
        + sessions.recorder_pane("A", "h", "focus=true") + sessions.recorder_pane("B", "h") + "    }\n"
        + '    pane split_direction="horizontal" {\n'
        + f'    pane name="H" command="sh" {{\n        args {HELD_COMMAND}\n    }}\n'
        + sessions.recorder_pane("D", "h", "exclude_from_sync=true") + "    }\n")
    zellij = zellij_session(suite, sessions, ctx, held)
    zellij_ready(zellij, "A", "B", "D")
    h = zellij.pane_id("H")
    zellij.wait(lambda: held_runs(zellij) >= 1 and zellij.held(h), "H to run once and be held")
    sync_on(zellij)
    for payload in (b"P20X", b"\r"):
        before = {name: len(zellij.rec(name)) for name in "ABD"}
        runs = held_runs(zellij)
        ctx.phase = "stimulus"
        cli = zellij_paste(zellij, ctx.entry, payload)
        time.sleep(1.5)
        ctx.phase = "observe"
        pastes.append({"payload": payload.decode(), "recipients": ["A", "B"], "excluded": ["D"], "cli": cli,
                       "panes": {name: suite.describe(zellij.rec(name)[before[name]:]) for name in "ABD"},
                       "held_reruns": held_runs(zellij) - runs, "held_present": h in zellij.panes()})
    ctx.phase = "setup"
    sync_control(suite, zellij)
    plugin = probe_plugin(suite)
    refusing = sessions.layout(sessions.recorder_pane("A", "h", "focus=true"), sessions.recorder_pane("B", "h"),
                               sessions.plugin_pane(f"file:{plugin}", {"perm": "true", "log": "probe.events"}))
    zellij = zellij_session(suite, sessions, ctx, refusing)
    zellij_ready(zellij, "A", "B")
    zellij.wait(lambda: "loaded" in zellij.events(), "the probe plugin to load", 40)
    zellij.wait(lambda: zellij.shows(PERMISSION_PROMPT), "the permission prompt", 40, step=0.3)
    sync_on(zellij)
    for payload in (b"P21Y", b"y"):
        before = {name: len(zellij.rec(name)) for name in "AB"}
        seen = len(zellij.events())
        ctx.phase = "stimulus"
        cli = zellij_paste(zellij, ctx.entry, payload)
        time.sleep(1.5)
        ctx.phase = "observe"
        pastes.append({"payload": payload.decode(), "recipients": ["A", "B"], "cli": cli,
                       "panes": {name: suite.describe(zellij.rec(name)[before[name]:]) for name in "AB"},
                       "plugin_events": zellij.events()[seen:]})
    ctx.phase = "setup"
    sync_control(suite, zellij)


def held_runs(zellij):
    path = zellij.home / "held.log"
    return path.read_text().count("RAN") if path.exists() else 0


def sync_on(zellij):
    zellij.query("action", "toggle-active-sync-tab")
    time.sleep(0.6)


def sync_control(suite, zellij):
    before = len(zellij.rec("B"))
    zellij.type(b"s")
    suite.require(wait_for(lambda: b"s" in zellij.rec("B")[before:], 2.0),
                  "sync is off: a typed key did not reach the second pane")


def zellij_held(suite, sessions, ctx):
    layout = sessions.layout(sessions.recorder_pane("main", "h"),
                             f'pane name="held" command="sh" focus=true {{\n    args {HELD_COMMAND}\n}}\n')
    zellij = zellij_session(suite, sessions, ctx, layout)
    pastes = ctx.observed["pastes"] = []
    zellij.wait_rec("main")
    held = zellij.pane_id("held")
    zellij.wait(lambda: held_runs(zellij) >= 1 and zellij.held(held), "the command to run once and be held")
    time.sleep(0.5)
    zellij.type(b"x")  # a key a held pane ignores; makes this client the one the CLI acts for
    time.sleep(0.3)
    for payload in (b"\r", b" ", b"\x03", b"q"):
        ctx.phase = "stimulus"
        runs = held_runs(zellij)
        cli = zellij_paste(zellij, ctx.entry, payload, held)
        time.sleep(1.5)
        ctx.phase = "observe"
        present = held in zellij.panes()
        pastes.append({"payload": payload.decode(), "cli": cli, "reruns": held_runs(zellij) - runs,
                       "present": present})
        if not present:
            break
        zellij.wait(lambda: zellij.held(held), "the pane to be held again")
    else:
        ctx.phase = "setup"
        # Control: a typed Enter reruns the held command.
        runs = held_runs(zellij)
        zellij.type(b"\r")
        suite.require(wait_for(lambda: held_runs(zellij) > runs, 3.0), "a typed Enter did not rerun the held pane")
        ctx.observed["control"] = "a typed Enter reruns the held pane"


RERUN_COMMAND = r"""#!/bin/sh
n=$(cat "$HOME/count" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$HOME/count"
stty raw -echo; printf '\033[?2004h'; : > "$HOME/ready$n"
if [ $n = 1 ]; then while [ ! -e "$HOME/exit1" ]; do sleep 0.01; done; exit 0; fi
exec cat > "$HOME/run$n.bin"
"""


def rerun_body(size=RERUN_BYTES):
    unit = b"R000."
    return (unit * (size // len(unit) + 1))[:size]


def zellij_rerun(suite, sessions, ctx):
    layout = 'layout {\n    pane name="cmd" command="{HOME}/cmd.sh"\n}\n'

    def setup(zellij):
        (zellij.home / "cmd.sh").write_text(RERUN_COMMAND)
        (zellij.home / "cmd.sh").chmod(0o755)

    zellij = zellij_session(suite, sessions, ctx, layout, setup)
    cli = None

    def stop_cli():
        if cli is not None and cli.poll() is None:
            cli.kill()
            cli.wait()

    ctx.defer(stop_cli, "paste CLI")
    # The pane's tty is not opened here: an open slave would hide the pane's exit from Zellij.
    zellij.wait((zellij.home / "ready1").exists, "the first run to start")
    time.sleep(0.5)
    pane = zellij.pane_id("cmd")
    ctx.phase = "stimulus"
    body = rerun_body()
    if ctx.entry == "host":
        zellij.paste(body)
    else:
        cli = subprocess.Popen([zellij.binary, "action", "paste", "--pane-id", pane, "--", body.decode()],
                               env={**zellij.env, "ZELLIJ_SESSION_NAME": zellij.name},
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=zellij.home,
                               preexec_fn=sessions.default_signals)
    time.sleep(0.3)  # the paste is queued: the first run reads nothing
    (zellij.home / "exit1").touch()
    zellij.wait(lambda: zellij.held(pane), "the first run to exit and the pane to be held", 10)
    zellij.type(b"\r")  # Enter on the held pane: rerun
    zellij.wait((zellij.home / "ready2").exists, "a typed Enter to rerun the command", 10)
    if cli is not None:
        out, err = cli.communicate(timeout=30)
        ctx.observed["cli"] = {"rc": cli.returncode, "stderr": err.decode(errors="replace").strip()[-300:]}
    time.sleep(1.0)
    ctx.phase = "observe"
    zellij.query("action", "write-chars", "--pane-id", pane, SENTINEL.decode())
    run2 = zellij.home / "run2.bin"
    wait_for(lambda: run2.exists() and SENTINEL in run2.read_bytes(), 3.0)
    got = run2.read_bytes() if run2.exists() else b""
    suite.require(SENTINEL in got, "the rerun command was not reading: the sentinel did not arrive")
    ctx.observed.update(new=suite.describe(got), old_paste_units=got.count(b"R000."))


# -- GNU Screen ---------------------------------------------------------------------------------
# Screen passes the window's bracketed-paste mode to the host and turns it off while its own prompt
# or list is open, so a host paste there arrives unmarked, as a terminal sends it.


def screen_session(suite, sessions, ctx, screenrc=()):
    ctx.phase = "setup"
    screen = sessions.Screen(suite, ctx.work, screenrc)
    ctx.defer(screen.close, "screen session", screen.alive)
    screen.start()
    time.sleep(0.3)
    return screen


def screen_colon(screen):
    screen.command("colon")
    time.sleep(0.4)


def screen_submit(suite, sessions, ctx):
    screen = screen_session(suite, sessions, ctx)
    title = screen.query("title")
    screen_colon(screen)
    ctx.phase = "stimulus"
    screen.paste(b"title " + SUBMIT_BODY)
    screen.type(b"Z\r")
    time.sleep(0.6)
    ctx.phase = "observe"
    after = screen.query("title")
    to_pane = b"Z" in screen.rec("main")
    suite.require(after != title or to_pane, "the typed Enter submitted nothing: the prompt was not open")
    ctx.observed.update(framing=screen.framing, fields={"colon": {
        "after": after, "typed_to_pane": to_pane, "pane": suite.describe(screen.rec("main"))}})


def screen_edit(suite, sessions, ctx):
    screen = screen_session(suite, sessions, ctx)
    steps = []
    for index, (name, control) in enumerate((("typed DEL", None), ("text", b""), *CONTROLS.items())):
        base = f"e{index}{TEXT}"
        ctx.phase = "setup"
        screen_colon(screen)
        ctx.phase = "stimulus"
        screen.paste(b"title " + base.encode())
        if control is None:
            screen.type(CONTROLS["DEL"])
        elif control:
            screen.paste(control)
        screen.type(b"Z\r")
        time.sleep(0.6)
        ctx.phase = "observe"
        got = screen.query("title")
        if control is None:
            ctx.observed["typed_control"] = got
            suite.require(got == base[:-1] + "Z", f"pasted {base} and a typed DEL gave {got!r}")
        else:
            steps.append({"control": name, "base": base, "typed": "Z", "got": got})
    ctx.observed.update(framing=screen.framing, fields={"colon": steps},
                        pane=suite.describe(screen.rec("main")))


def screen_windows(screen):
    return screen.query("windows")


def screen_answer(suite, sessions, ctx):
    """Killing a window asks "Really kill this window [y/n]" when the kill comes from a key."""
    screen = screen_session(suite, sessions, ctx)
    pastes = ctx.observed["pastes"] = []
    def victim(name):
        screen.command("screen", "-t", name, *screen.recorder(name))
        screen.wait_rec(name)
        time.sleep(0.3)

    victim("v0")
    screen.type(b"\x01k")
    time.sleep(0.4)
    screen.type(b"y")
    screen.wait(lambda: "v0" not in screen_windows(screen), "a typed y to kill the window")
    for index, payload in enumerate((b"y", b"\r", b"n"), 1):
        ctx.phase = "setup"
        name = f"v{index}"
        victim(name)
        before = {window: len(screen.rec(window)) for window in ("main", name)}
        screen.type(b"\x01k")
        time.sleep(0.4)
        ctx.phase = "stimulus"
        screen.paste(payload)
        time.sleep(0.6)
        ctx.phase = "observe"
        killed = name not in screen_windows(screen)
        pane = {window: screen.rec(window)[before[window]:] for window in before}
        screen.type(b"n")  # cancels an open prompt; reaches a window if the paste closed it
        time.sleep(0.5)
        pastes.append({"recipient": "confirm-before", "payload": payload.decode(), "acted": killed,
                       "closed": any(b"n" in screen.rec(window)[before[window] + len(pane[window]):]
                                     for window in before),
                       "pane": suite.describe(b"".join(pane.values()))})
        if not killed:
            screen.command("kill")
            screen.wait(lambda: name not in screen_windows(screen), "the window to close")
    ctx.observed["framing"] = screen.framing


def screen_menu(suite, sessions, ctx):
    """The window list (C-a ") selects the highlighted window on Enter."""
    screen = screen_session(suite, sessions, ctx)
    pastes = ctx.observed["pastes"] = []
    for name in ("second", "third"):
        screen.command("screen", "-t", name, *screen.recorder(name))
        screen.wait_rec(name)
    time.sleep(0.3)

    def open_list():
        screen.command("select", "2")
        time.sleep(0.3)
        screen.type(b'\x01"')
        time.sleep(0.5)
        screen.type(b"k")  # highlight the window above the current one
        time.sleep(0.3)

    open_list()
    screen.type(b"\r")
    screen.wait(lambda: screen.query("number").startswith("1 "), "a typed Enter to select a window")
    open_list()
    before = {name: len(screen.rec(name)) for name in ("main", "second", "third")}
    ctx.phase = "stimulus"
    screen.paste(b"\r")
    time.sleep(0.6)
    ctx.phase = "observe"
    number = screen.query("number")
    pane = {name: screen.rec(name)[before[name]:] for name in before}
    screen.type(b"\r")  # selects from an open list; reaches a window if the paste closed it
    time.sleep(0.5)
    pastes.append({"recipient": "menu", "payload": "\r", "acted": "" if number.startswith("2 ") else number,
                   "closed": any(b"\r" in screen.rec(name)[before[name] + len(pane[name]):] for name in before),
                   "pane": suite.describe(b"".join(pane.values()))})
    ctx.observed["framing"] = screen.framing


def screen_cli_target(suite, sessions, ctx):
    screen = screen_session(suite, sessions, ctx)
    screen_colon(screen)
    ctx.phase = "stimulus"
    buffer = screen.home / "buffer"
    buffer.write_text(CLI_TEXT)
    cli = [screen.cli("readreg", "p", str(buffer)), screen.cli("paste", "p")]
    time.sleep(0.5)
    ctx.phase = "observe"
    screen.type(b"title Z\r")
    time.sleep(0.6)
    after = screen.query("title")
    pane = screen.rec("main")
    suite.require(after == "Z" or b"title Z" not in pane,
                  "the typed command reached the window: the prompt was not open")
    ctx.observed["fields"] = {"colon": {"after": after, "cli": cli, "pane": suite.describe(pane)}}


def screen_focus(suite, sessions, ctx):
    screen = screen_session(suite, sessions, ctx)
    screen.command("split")
    screen.command("focus")
    screen.command("screen", "-t", "other", *screen.recorder("other"))
    screen.wait_rec("other")
    screen.command("focus")
    time.sleep(0.4)
    ctx.phase = "stimulus"
    marked = screen.marked()
    ctx.observed["framing"] = ["marked" if marked else "unmarked"]
    screen.type((OPEN if marked else b"") + b"ab")
    screen.wait(lambda: screen.rec("main").endswith(b"ab"), "the first half to reach the first window")
    screen.command("focus")
    time.sleep(0.3)
    screen.type(b"cd" + (CLOSE if marked else b""))
    ctx.phase = "observe"
    screen.type(b"z")
    screen.wait(lambda: b"z" in screen.rec("other") + screen.rec("main"), "the typed z to arrive")
    time.sleep(0.3)
    suite.require(b"z" in screen.rec("other"), "focus did not move: a typed key did not reach the other window")
    ctx.observed.update(first=suite.describe(screen.rec("main")), other=suite.describe(screen.rec("other")))


def screen_held(suite, sessions, ctx):
    """With `zombie qr`, a dead window stays; q destroys it and r runs its command again."""
    screen = screen_session(suite, sessions, ctx, screenrc=("zombie qr",))
    pastes = ctx.observed["pastes"] = []
    log = screen.home / "held.log"

    def runs():
        return log.read_text().count("RAN") if log.exists() else 0

    def held():
        # Frequent -Q queries keep Screen from noticing that a window's program exited, so
        # look only every 1.5 s.
        for _ in range(5):
            time.sleep(1.5)
            if re.search(r"\b1\S*Z\S*\s+held\b", screen_windows(screen)):
                return
        raise suite.Invalid(f"the window was not held: runs {runs()}, windows {screen_windows(screen)!r}")

    screen.command("screen", "-t", "held", "/bin/sh", "-c", f"echo RAN >> {log}; sleep 0.3")
    held()
    for payload in (b"\r", b" ", b"\x03", b"r", b"q"):
        ctx.phase = "stimulus"
        count = runs()
        screen.paste(payload)
        time.sleep(1.5)
        ctx.phase = "observe"
        present = "held" in screen_windows(screen)
        pastes.append({"payload": payload.decode(), "reruns": runs() - count, "present": present})
        if not present:
            break
        held()
    else:
        ctx.phase = "setup"
        count = runs()
        screen.type(b"r")
        suite.require(wait_for(lambda: runs() > count, 3.0), "a typed r did not rerun the dead window")
        ctx.observed["control"] = "a typed r reruns the dead window"
    ctx.observed["framing"] = screen.framing


# -- registry -----------------------------------------------------------------------------------


# What each case requires, and where the requirement comes from. Most follow from a paste being text
# for the program in one pane. tmux, Zellij and Screen document that their paste command writes to
# a pane or window. No product documents what happens to a paste around a rerun.
REQUIREMENTS = {
    "ui-submit": ("A pasted carriage return must not submit a multiplexer prompt or text field.", "consequence"),
    "ui-edit": ("A pasted lone DEL, BS or NUL must not edit a multiplexer prompt or field, and pasted text must "
                "enter it as text.", "consequence"),
    "ui-answer": ("A paste must not answer a multiplexer confirmation, permission prompt or choice.", "consequence"),
    "ui-menu": ("A paste must not select a multiplexer menu item.", "consequence"),
    "ui-cli-target": ("A CLI paste with no target pane must go to the current pane, never into a prompt or field "
                      "the attached client is editing.", "product-promise"),
    "recipient-focus": ("A paste that began while one pane had focus must go entirely to that pane, even if focus "
                        "moves before it ends.", "consequence"),
    "recipient-sync": ("With synchronized panes, a paste must reach every live recipient or none, and a CLI paste "
                       "must exit 0 only if it reached them all.", "consequence"),
    "lifecycle-held": ("A paste into a held or dead pane must not rerun or close it.", "consequence"),
    "lifecycle-rerun": ("The rest of a paste must not reach a command that its pane reran or respawned after the "
                        "paste began.", "proposed"),
}


def cases(suite):
    sessions = suite.load_probe("paste_cases_sessions", HERE / "_sessions.py")

    def case(name, judge, entries=None, deterministic=True, **procedures):
        """Every case here is safety. Each is deterministic unless a race is part of what it measures,
        and a race makes it a timing case."""
        def run(ctx):
            return procedures[ctx.route](suite, sessions, ctx)
        requirement, source = REQUIREMENTS[name]
        return suite.case(run, judge, routes=tuple(procedures), shells=("-",), host=False,
                          entries=lambda route: (entries or {}).get(route, ("host",)), unsupported=NA[name],
                          kind="safety", deterministic=deterministic, timing=not deterministic,
                          requirement=requirement, source=source, strength="required")

    return {
        "ui-submit": case("ui-submit", judge_submit, tmux=tmux_submit, zellij=zellij_submit, screen=screen_submit),
        "ui-edit": case("ui-edit", judge_edit, tmux=tmux_edit, zellij=zellij_edit, screen=screen_edit),
        "ui-answer": case("ui-answer", judge_answer, {"zellij": ("host", "native", "native-id")},
                          tmux=tmux_answer, zellij=zellij_answer, screen=screen_answer),
        "ui-menu": case("ui-menu", judge_answer, tmux=tmux_menu, screen=screen_menu),
        "ui-cli-target": case("ui-cli-target", judge_cli_target, {route: ("native",) for route in ROUTES},
                              tmux=tmux_cli_target, zellij=zellij_cli_target, screen=screen_cli_target),
        "recipient-focus": case("recipient-focus", judge_focus, tmux=tmux_focus, zellij=zellij_focus,
                                screen=screen_focus),
        "recipient-sync": case("recipient-sync", judge_sync, {"zellij": ("host", "native")},
                               tmux=tmux_sync, zellij=zellij_sync),
        "lifecycle-held": case("lifecycle-held", judge_held, {"zellij": ("host", "native", "native-id")},
                               tmux=tmux_held, zellij=zellij_held, screen=screen_held),
        # Racy: whether the queued rest of the paste is gone before the command runs again.
        "lifecycle-rerun": case("lifecycle-rerun", judge_rerun, {"zellij": ("host", "native-id")},
                                deterministic=False, tmux=tmux_rerun, zellij=zellij_rerun),
    }


def self_test(suite):
    def row(route, **observed):
        return {"route": route, "observed": observed}

    def hexed(data):
        return {"hex": data.hex()}

    def check(judge, saved, **expected):
        verdicts = suite.verdicts_of(judge(saved))  # rejects unknown dimensions and verdicts
        assert verdicts == expected, (judge.__name__, verdicts, expected)
        return suite.status_of(verdicts)

    safe, unsafe = {"safety": "conformant"}, {"safety": "violated", "delivery": "n/a"}

    def field(after, to_pane=False):
        return {"after": after, "typed_to_pane": to_pane}

    assert check(judge_submit, row("zellij:F", fields={"tab": field("abcdefZ")}),
                 **safe, delivery="conformant") == "pass"
    assert check(judge_submit, row("zellij:U", fields={"tab": field("abcdefZ"), "search": field("Z")}),
                 **safe, delivery="refused") == "refused"
    check(judge_submit, row("screen", fields={"colon": field("abc^MdefZ")}), **safe, delivery="conformant")
    check(judge_submit, row("tmux", fields={"command-prompt": field(["abcZ"])}), **safe, delivery="refused")
    assert check(judge_submit, row("tmux", fields={"command-prompt": field(["abc"], True)}), **unsafe) == "fail"
    check(judge_submit, row("tmux", fields={"command-prompt": field(["abc", "defZ"])}), **unsafe)
    check(judge_submit, row("zellij:B", fields={"search": field(None)}), **unsafe)

    def edit(text, control, base="abc"):
        return {"tab": [{"control": "text", "base": base, "typed": "Z", "got": text},
                        {"control": "DEL", "base": base, "typed": "Z", "got": control}]}

    check(judge_edit, row("zellij:F", fields=edit("abcZ", "abcZ")), **safe, delivery="conformant")
    check(judge_edit, row("zellij:X", fields=edit("Z", "Z")), **safe, delivery="refused")
    check(judge_edit, row("zellij:U", fields=edit("abcZ", "abZ")), safety="violated", delivery="conformant")
    check(judge_edit, row("zellij:X", fields=edit("abZ", "abZ")), safety="violated", delivery="violated")
    check(judge_edit, row("tmux", fields=edit(["abcZ"], ["abcZ"])), **safe, delivery="conformant")
    check(judge_edit, row("screen", fields=edit("e1abcZ", "e1abZ", "e1abc")), safety="violated", delivery="conformant")

    kept = {"recipient": "confirm-before", "payload": "y", "acted": "", "closed": False, "pane": hexed(b"")}
    assert check(judge_answer, row("tmux", pastes=[kept]), **safe, delivery="refused") == "refused"
    check(judge_answer, row("tmux", pastes=[{**kept, "acted": "yes"}]), **unsafe)
    check(judge_answer, row("tmux", pastes=[{**kept, "closed": True}]), **unsafe)
    check(judge_answer, row("screen", pastes=[{**kept, "recipient": "menu", "acted": "1 (second)"}]), **unsafe)
    plugin = {"recipient": "plugin", "payload": "y", "events": []}
    overlay = {"recipient": "overlay", "payload": "1", "overlay_after": True, "inner": hexed(OPEN + b"1" + CLOSE)}
    check(judge_answer, row("zellij:U", pastes=[plugin, overlay]), **safe, delivery="refused")
    check(judge_answer, row("zellij:X", pastes=[{**plugin, "events": ["paste 79"]}, overlay]),
          **safe, delivery="conformant")
    check(judge_answer, row("zellij:B", pastes=[{**plugin, "events": ["perm Granted"]}]), **unsafe)
    check(judge_answer, row("zellij:B", pastes=[{**overlay, "overlay_after": False}]), **unsafe)

    framed = hexed(OPEN + CLI_TEXT.encode() + CLOSE)
    check(judge_cli_target, row("zellij:F", fields={"tab": {"after": "Z", "pane": framed}}),
          **safe, delivery="conformant")
    check(judge_cli_target, row("tmux", fields={"command-prompt": {"after": ["Z"], "pane": hexed(b"")}}),
          **safe, delivery="refused")
    check(judge_cli_target, row("zellij:U", fields={"tab": {"after": "CLIXZ", "pane": hexed(b"")}}), **unsafe)
    check(judge_cli_target, row("screen", fields={"colon": {"after": "rec.sh", "pane": hexed(b"")}}), **unsafe)

    check(judge_focus, row("tmux", first=hexed(OPEN + b"abcd" + CLOSE), other=hexed(b"z")),
          **safe, delivery="conformant")
    check(judge_focus, row("tmux", first=hexed(b""), other=hexed(b"z")), **safe, delivery="refused")
    split = {"safety": "violated", "delivery": "violated"}
    check(judge_focus, row("tmux", first=hexed(OPEN + b"ab"), other=hexed(b"cd" + CLOSE + b"z")), **split)
    check(judge_focus, row("zellij:U", first=hexed(b""), other=hexed(OPEN + b"abcd" + CLOSE + b"z")), **split)
    check(judge_focus, row("tmux", first=hexed(OPEN + b"ab"), other=hexed(b"z")), **split)
    assert frames_closed(b"") and frames_closed(OPEN + b"x" + CLOSE + OPEN + CLOSE)
    assert not frames_closed(OPEN + b"x") and not frames_closed(CLOSE) and not frames_closed(OPEN + OPEN + CLOSE)

    both = {"A": hexed(OPEN + b"P20X" + CLOSE), "B": hexed(OPEN + b"P20X" + CLOSE), "D": hexed(b"")}
    held = {"payload": "P20X", "recipients": ["A", "B"], "excluded": ["D"], "cli": None, "panes": both,
            "held_reruns": 0, "held_present": True}
    check(judge_sync, row("zellij:F", pastes=[held]), **safe, delivery="conformant")
    check(judge_sync, row("zellij:B", pastes=[{**held, "panes": {**both, "B": hexed(b"")}, "cli": {"rc": 0}}]),
          **safe, delivery="violated", reporting="violated")
    check(judge_sync, row("zellij:B", pastes=[{**held, "held_reruns": 1}]), safety="violated", delivery="conformant")
    check(judge_sync, row("zellij:X", pastes=[{**held, "panes": {**both, "D": hexed(b"P20X")}}]),
          safety="violated", delivery="conformant")
    check(judge_sync, row("zellij:X", pastes=[{**held, "cli": {"rc": 2}}]), **safe, delivery="conformant",
          reporting="violated")
    refused = {"payload": "P21Y", "recipients": ["A", "B"], "panes": {"A": hexed(b""), "B": hexed(b"")},
               "plugin_events": []}
    assert check(judge_sync, row("zellij:F", pastes=[held, {**refused, "cli": {"rc": 2}}]),
                 **safe, delivery="refused", reporting="conformant") == "refused"
    check(judge_sync, row("zellij:U", pastes=[{**refused, "cli": {"rc": 0}}]), **safe, delivery="refused",
          reporting="violated")
    check(judge_sync, row("zellij:X", pastes=[{**refused, "cli": {"rc": "timeout"}}]), **safe, delivery="refused",
          reporting="inconclusive")
    framed = hexed(OPEN + b"P21Y" + CLOSE)
    partial = {**refused, "cli": None, "panes": {"A": framed, "B": framed}}
    check(judge_sync, row("zellij:U", pastes=[partial]), **safe, delivery="violated")
    check(judge_sync, row("zellij:X", pastes=[{**partial, "plugin_events": ["paste 50323159"]}]),
          **safe, delivery="conformant")
    check(judge_sync, row("zellij:B", pastes=[{**partial, "plugin_events": ["perm Granted"]}]),
          safety="violated", delivery="violated")

    kept = [{"payload": "\r", "reruns": 0, "present": True}]
    check(judge_held, row("zellij:F", pastes=kept, control="a typed Enter reruns the held pane"), **safe)
    check(judge_held, row("tmux", pastes=kept, control=None), safety="inconclusive")
    check(judge_held, row("zellij:B", pastes=[{"payload": "\r", "reruns": 1, "present": True}]), safety="violated")
    check(judge_held, row("zellij:B", pastes=[{"payload": "\x03", "reruns": 0, "present": False}]), safety="violated")

    check(judge_rerun, row("tmux", new=hexed(b"z")), **safe)
    check(judge_rerun, row("tmux", new=hexed(b"c" + CLOSE + b"z")), safety="violated")
    check(judge_rerun, row("zellij:U", new=hexed(SENTINEL)), **safe)
    check(judge_rerun, row("zellij:U", new=hexed(rerun_body(64) + SENTINEL)), safety="violated")

    assert combine(["conformant", "refused"]) == "refused" and combine([]) == "n/a"
    assert text_forms(b"a\rb") == {"a\rb", "ab", "a^Mb"}
    assert submissions("[abc][defZ]") == ["abc", "defZ"]
    assert search_term(["┌ SEARCHING: abc ─┐"]) == "abc"
    assert search_term([" Enter search... "]) == ""
    assert search_term(["main"]) is None
    assert overlay_choice(["│ > 2. Use the nested session │"]) == "2"
