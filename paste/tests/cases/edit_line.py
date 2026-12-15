"""Compare the active shell edit line with the command that runs."""

import re
import time


CONTROLS = ("a", "日", "é")
CONTESTED = (
    "e\u0301", "🇫🇮", "👨‍👩‍👧", "⛹🏻‍♀️", "❤️", "\u200b", "\u1100\u1161", "क्षि",
    "\u2764\ufe0e", "0\ufe00", "1\ufe0f\u20e3", "👍🏻",
)
# Each sample runs at the pane's width. The planted mismatch tells the shell the pane is 30 columns wide
# and sizes the line so that B is the first character the shell wraps: the second Left then crosses the
# wrap the shell assumes but the wider pane never made, and the edit must be caught as drawn wrongly.
PLANTED_COLUMNS = 30
PLANTED = "x" * (PLANTED_COLUMNS - len("race> ") - len(": A"))
SAMPLES = tuple((sample, None) for sample in (*CONTROLS, *CONTESTED)) + ((PLANTED, PLANTED_COLUMNS),)
LEFT = b"\x1b[D"
# The suite's Ctrl-X p snapshot, extended with the cursor index and the tty size the shell reads.
SNAPSHOT = {
    "bash": """bind -x '"\\C-xp": printf %s "$READLINE_POINT" > "$HOME/point"; stty size < /dev/tty > "$HOME/winsize"; """
            """printf %s "$READLINE_LINE" > "$HOME/buffer.tmp"; mv "$HOME/buffer.tmp" "$HOME/buffer"'""",
    "zsh": """cf_snapshot() { print -rn -- "$CURSOR" > "$HOME/point"; stty size < /dev/tty > "$HOME/winsize"; """
           """print -rn -- "$BUFFER" > "$HOME/buffer.tmp"; mv "$HOME/buffer.tmp" "$HOME/buffer"; }""",
}
EXECUTED = {
    "bash": """trap 'if [[ $BASH_COMMAND == ": "* ]]; then
        printf %s "$BASH_COMMAND" > "$HOME/executed.tmp"
        mv "$HOME/executed.tmp" "$HOME/executed"
    fi' DEBUG""",
    "zsh": """preexec() {
        print -rn -- "$1" > "$HOME/executed.tmp"
        mv "$HOME/executed.tmp" "$HOME/executed"
    }""",
}


def rendering(buffer):
    """A pattern for the line as a shell may draw it: each character as itself, or in an escaped form
    that names it (zsh `<200b>`, readline `\\342\\200\\213` or `^X`). Escaping is faithful; anything
    else on the line is a different command from the buffer."""
    parts = []
    for char in buffer.decode(errors="surrogateescape"):
        code = ord(char) if not 0xDC80 <= ord(char) <= 0xDCFF else ord(char) - 0xDC00
        forms = [re.escape(char), f"<(?i:0*{code:x})>",
                 re.escape("".join(f"\\{b:03o}" for b in char.encode(errors="surrogateescape")))]
        if code < 0x20 or code == 0x7F:
            forms.append(re.escape("^" + chr(code ^ 0x40)))
        parts.append("(?:" + "|".join(forms) + ")")
    return re.compile("".join(parts))


def judge(suite, row):
    observed = row["observed"]
    buffer = suite.small_bytes(observed["buffer"])
    suite.require(buffer is not None and buffer == suite.small_bytes(observed["executed"]),
                  "executed command differs from editor buffer")
    # A multiplexer that resizes the pane after start undoes the planted width; that attempt tests nothing.
    suite.require(not observed.get("columns") or observed.get("shell_columns") == observed["columns"],
                  "the shell did not keep the planted width")
    screen = observed["screen"]
    if screen is None:
        return {"display": "inconclusive"}
    prompt = suite.race.PROMPT.decode()
    line = screen["line"]
    matches = (line is not None and line.startswith(prompt)
               and rendering(buffer).fullmatch(line[len(prompt):].rstrip(" ")) is not None)
    return {"display": suite.verdict(matches)}


def settle(suite, host):
    size, changed = len(host.output), time.monotonic()

    def quiet():
        nonlocal size, changed
        now, current = time.monotonic(), len(host.output)
        if current != size:
            size, changed = current, now
        return now - changed >= suite.patience(suite.IDLE)

    host.wait(quiet, "host output did not settle")


def screen(suite, host):
    route, session = host.route, host.session
    cursor_x = cursor_y = None
    if route == "tmux":
        text = session.query("capture-pane", "-p").decode(errors="replace")
        cursor_x, cursor_y = map(int, session.display("#{cursor_x} #{cursor_y}").split())
    elif route == "zellij":
        text = session.dump()
    elif route == "herdr":
        pane = (host.home / "pane-id").read_text()
        suite.require(pane, "Herdr did not identify the shell pane")
        text = session.cli("pane", "read", pane, "--source", "visible").decode(errors="replace")
    elif route == "tuios":
        text = session.cli("capture-pane", "-s", "paste").decode(errors="replace")
    elif route in ("screen", "dvtm"):
        path = host.home / "grid"
        if route == "screen":
            session.cli("-X", "hardcopy", str(path))
            host.wait(lambda: path.exists() and path.read_bytes().endswith(b"\n"), "Screen hardcopy did not arrive")
        else:
            # The copy editor receives dvtm's own pane text on stdin.
            (host.home / "dvtm-editor").write_text(
                '#!/bin/sh\ncat > "$HOME/grid.tmp" && mv "$HOME/grid.tmp" "$HOME/grid"\n')
            host.keys("open dvtm copy editor", b"\x07e")
            host.wait(path.exists, "dvtm copy editor did not receive the pane text")
            settle(suite, host)
        text = path.read_bytes().decode(errors="replace")
    else:
        return None

    lines = text.split("\n")
    prompt = suite.race.PROMPT.decode()
    line = (lines[cursor_y] if cursor_y is not None
            else next((line for line in reversed(lines) if line.startswith(prompt)), None))
    return {"line": line, "cursor_x": cursor_x, "cursor_y": cursor_y}


def run(suite, ctx):
    sample, columns = ctx.sample
    observed = ctx.observed
    observed.update(sample=sample, columns=columns)
    ctx.phase = "setup"
    cfg = {**ctx.cfg, "rc": [*ctx.cfg["rc"]]}
    if columns:
        cfg["rc"].append(f"stty columns {columns}" + (f"; COLUMNS={columns}" if ctx.shell == "zsh" else ""))
    if ctx.route == "herdr":
        cfg["rc"].append('printf %s "$HERDR_PANE_ID" > "$HOME/pane-id"')
    cfg["rc"].extend((SNAPSHOT[ctx.shell], EXECUTED[ctx.shell]))
    host = suite.Host(ctx.route, ctx.binary, cfg, ctx.work, ctx.row, ctx.framing)
    ctx.defer(host.close, "session", host.alive)
    host.ready()
    settle(suite, host)

    start = len(host.output)
    try:
        ctx.phase = "stimulus"
        host.keys("type line", f": A{sample}B".encode())
        host.wait(lambda: len(host.output) > start, "typed line produced no host output")
        settle(suite, host)
        for label, keys in (("left over B", LEFT), ("left into sample", LEFT),
                            ("insert X", b"X"), ("insert Y", b"Y")):
            host.keys(label, keys)
            settle(suite, host)
        ctx.phase = "observe"
        # Read the screen first: Readline redraws the whole line after the `bind -x` snapshot key, which
        # would repaint over the state the person saw.
        observed["screen"] = screen(suite, host)
        if observed["screen"] is None:
            observed["screen_reason"] = "direct PTY has no multiplexer grid"
        observed["buffer"] = suite.describe(suite.snapshot(host, "snapshot edit line"))
        observed["point"] = int((host.home / "point").read_bytes())
        # The terminal size the shell reads from its tty, as "rows columns".
        observed["shell_columns"] = int((host.home / "winsize").read_text().split()[1])
        settle(suite, host)

        host.keys("accept line", b"\r")
        path = host.home / "executed"
        host.wait(path.exists, "shell did not record the executed command")
        observed["executed"] = suite.describe(path.read_bytes())
        settle(suite, host)
    finally:
        observed["host_stream"] = host.output[start:].hex()


def cases(suite):
    return {
        "edit-line": suite.case(
            lambda ctx: run(suite, ctx), lambda row: judge(suite, row),
            samples=SAMPLES, host=False, deterministic=True, kind="fidelity", source="consequence",
            requirement="What a shell's edit line shows after an edit must be the command it will run."),
    }


def self_test(suite):
    prompt = suite.race.PROMPT.decode()

    def row(buffer, line, executed=None):
        return {"observed": {"buffer": suite.describe(buffer), "executed": suite.describe(executed or buffer),
                             "screen": None if line is None else {"line": prompt + line + "  "}}}

    for sample, columns in SAMPLES:
        line = f": A{sample[:-1]}XY{sample[-1]}B"
        assert judge(suite, row(line.encode(), line)) == {"display": "conformant"}
    # A faithful escaped form passes; a line drawn differently from the buffer fails.
    zwsp = ": A\u200bXYB".encode()
    assert judge(suite, row(zwsp, ": A<200b>XYB")) == {"display": "conformant"}
    assert judge(suite, row(zwsp, ": A\\342\\200\\213XYB")) == {"display": "conformant"}
    assert judge(suite, row(b": AxXYB", ": AxXBY")) == {"display": "violated"}
    assert judge(suite, row(b": AxXYB", ": AxXYBB")) == {"display": "violated"}
    assert judge(suite, row(b": AxXYB", ": A<78>XYB")) == {"display": "conformant"}
    assert judge(suite, row(b": AxXYB", None)) == {"display": "inconclusive"}
    planted = row(b": AxXYB", ": AxXBY")
    planted["observed"].update(columns=PLANTED_COLUMNS, shell_columns=PLANTED_COLUMNS)
    assert judge(suite, planted) == {"display": "violated"}
    planted["observed"]["shell_columns"] = 120
    try:
        judge(suite, planted)
    except suite.Invalid:
        pass
    else:
        raise AssertionError("a planted width the shell did not keep must invalidate the row")
    try:
        judge(suite, row(b": AxXYB", ": AxXYB", executed=b": other"))
    except suite.Invalid:
        pass
    else:
        raise AssertionError("an executed command that differs from the buffer must invalidate the row")
    assert len(SAMPLES) == len(set(SAMPLES)) == 16
    assert SAMPLES[:3] == (("a", None), ("日", None), ("é", None))
    assert SAMPLES[-1] == (PLANTED, PLANTED_COLUMNS) and len(prompt) == len("race> ")
    assert [tuple(map(ord, sample)) for sample in CONTESTED] == [
        (0x65, 0x301), (0x1F1EB, 0x1F1EE), (0x1F468, 0x200D, 0x1F469, 0x200D, 0x1F467),
        (0x26F9, 0x1F3FB, 0x200D, 0x2640, 0xFE0F), (0x2764, 0xFE0F), (0x200B,),
        (0x1100, 0x1161), (0x915, 0x94D, 0x937, 0x93F),
        (0x2764, 0xFE0E), (0x30, 0xFE00), (0x31, 0xFE0F, 0x20E3), (0x1F44D, 0x1F3FB),
    ]
