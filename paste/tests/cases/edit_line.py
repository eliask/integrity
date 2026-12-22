"""Compare the active shell edit line with the command that runs: after an edit (edit-line), after an
interrupt (interrupt-residue), for the line endings of a paste, in the edit line (edit-line-endings)
and in what Enter then runs (edit-line-endings-run), and for text typed while a command runs
(command-typeahead). On a line reader, the line it returns on Enter is the command that runs."""

import os
import pty
import re
import select
import shutil
import sys
import termios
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


# -- interrupt-residue ---------------------------------------------------------------------------------

RESIDUE = "echo CF_RESIDUE"
BASELINE = "echo CF_BASELINE"
# Record each new prompt, and the command that runs for a line holding CF_: Bash's DEBUG trap gives the
# simple command the parser produced, zsh's preexec the line it accepted.
RESIDUE_RC = {
    "bash": ["""PROMPT_COMMAND='echo prompt >> "$HOME/prompts"'""",
             """trap 'if [[ $BASH_COMMAND == *CF_* ]]; then printf %s "$BASH_COMMAND" > "$HOME/executed.tmp"
                 mv "$HOME/executed.tmp" "$HOME/executed"; fi' DEBUG"""],
    "zsh": ["""precmd() { print -r -- prompt >> "$HOME/prompts"; }""",
            """preexec() { [[ $1 == *CF_* ]] || return 0; print -rn -- "$1" > "$HOME/executed.tmp"
                mv "$HOME/executed.tmp" "$HOME/executed"; }"""],
}
CSI = re.compile(r"\x1b\[([?>]?)([0-9;]*)([@-~])")
STRING = re.compile(r"\x1b[]P][^\x07\x1b]*(?:\x07|\x1b\\)")  # an OSC or DCS string


def render(stream, rows=24, columns=80):
    """The screen a VT100 shows after stream, as rows of text and the cursor (column, row). It knows text,
    CR, LF, BS, tab, BEL, cursor movement, erasing, inserting and deleting characters, SGR, OSC and DCS
    strings, keypad modes, private modes and the device-attribute and version queries zsh master sends,
    which is what Bash and zsh write at a prompt. Any other control makes it return None rather than
    guess. Each character takes one column."""
    grid = [[" "] * columns for _ in range(rows)]
    x = y = 0
    wrap = False  # the last column was written: the next character goes to the next row
    text = stream.decode("utf-8", errors="replace")

    def down():
        nonlocal y
        if y == rows - 1:
            grid.pop(0)
            grid.append([" "] * columns)
        else:
            y += 1

    i = 0
    while i < len(text):
        char = text[i]
        if char == "\x1b":
            if match := CSI.match(text, i):
                private, params, final = match.groups()
                if final == "c" or (private, final) == (">", "q"):  # DA and XTVERSION queries draw nothing
                    i = match.end()
                    continue
                numbers = [int(n) if n else 0 for n in params.split(";")] if params else []
                n = max(numbers[0], 1) if numbers else 1
                wrap = False
                if private:
                    if final not in "hl":
                        return None
                elif final == "C":
                    x = min(x + n, columns - 1)
                elif final == "D":
                    x = max(x - n, 0)
                elif final == "A":
                    y = max(y - n, 0)
                elif final == "B":
                    y = min(y + n, rows - 1)
                elif final == "G":
                    x = min(n, columns) - 1
                elif final in "Hf":
                    y, x = min(n, rows) - 1, min(max(numbers[1], 1) if len(numbers) > 1 else 1, columns) - 1
                elif final == "K":
                    mode = numbers[0] if numbers else 0
                    start, end = {0: (x, columns), 1: (0, x + 1), 2: (0, columns)}.get(mode, (None, None))
                    if start is None:
                        return None
                    grid[y][start:end] = [" "] * (end - start)
                elif final == "J":
                    mode = numbers[0] if numbers else 0
                    if mode != 0:
                        return None
                    grid[y][x:] = [" "] * (columns - x)
                    for row in grid[y + 1:]:
                        row[:] = [" "] * columns
                elif final == "P":
                    grid[y][x:] = grid[y][x + n:] + [" "] * min(n, columns - x)
                elif final == "@":
                    grid[y][x:] = ([" "] * n + grid[y][x:])[:columns - x]
                elif final != "m":
                    return None
                i = match.end()
                continue
            if match := STRING.match(text, i):
                i = match.end()
                continue
            if text[i + 1:i + 2] in ("=", ">"):
                i += 2
                continue
            return None
        if char == "\r":
            x, wrap = 0, False
        elif char == "\n":
            down()
            wrap = False
        elif char == "\b":
            x, wrap = max(x - 1, 0), False
        elif char == "\t":
            x = min((x // 8 + 1) * 8, columns - 1)
        elif char == "\x07":
            pass
        elif ord(char) < 0x20 or char == "\x7f":
            return None
        else:
            if wrap:
                x, wrap = 0, False
                down()
            grid[y][x] = char
            if x == columns - 1:
                wrap = True
            else:
                x += 1
        i += 1
    return {"rows": ["".join(row).rstrip(" ") for row in grid], "cursor": [x, y]}


def shown_line(suite, host):
    """The edit line on a direct pty's screen: the text after the prompt on the cursor's row."""
    screen = render(host.output)
    suite.require(screen is not None, "the shell wrote a control the screen reader does not know")
    line = screen["rows"][screen["cursor"][1]]
    prompt = host.session.prompt_bytes.decode()
    suite.require(line.startswith(prompt), f"the cursor's row does not start with the prompt: {line!r}")
    return line[len(prompt):]


def enter_line(suite, host, label, keys):
    """Type keys in one write, read the edit line from the screen, press Enter, and return what was
    shown and the command that ran for it (None if none ran)."""
    executed = host.home / "executed"
    executed.unlink(missing_ok=True)
    host.keys(label, keys)
    settle(suite, host)
    shown = shown_line(suite, host)
    generation = host.prompt_generation()
    host.keys("accept line", b"\r")
    host.wait(lambda: host.prompt_generation() > generation, "the shell did not prompt again after Enter")
    settle(suite, host)
    return {"shown": shown, "executed": executed.read_text() if executed.exists() else None}


def reader_enter_line(suite, host, label, keys):
    """enter_line for a line reader: what it showed, and the line it returned on Enter."""
    host.keys(label, keys)
    settle(suite, host)
    shown = shown_line(suite, host)
    count = len(suite.reader_lines(host.output))
    host.keys("accept line", b"\r")
    host.wait(lambda: len(suite.reader_lines(host.output)) > count, "the line reader returned no line after Enter")
    settle(suite, host)
    return {"shown": shown, "executed": suite.reader_lines(host.output)[count].decode(errors="replace")}


def residue_run(suite, ctx):
    observed = ctx.observed
    ctx.phase = "setup"
    reader = ctx.shell in suite.LINE_READERS
    cfg = ctx.cfg if reader else {**ctx.cfg, "rc": [*ctx.cfg["rc"], *RESIDUE_RC[ctx.shell]]}
    enter = reader_enter_line if reader else enter_line
    host = suite.Host(ctx.route, ctx.binary, cfg, ctx.work, ctx.row, ctx.framing)
    ctx.defer(host.close, "session", host.alive)
    host.ready()
    settle(suite, host)
    # The interrupt: the editor's tty turns ^C into SIGINT.
    attrs = termios.tcgetattr(host.session.fd)
    observed["tty"] = {"isig": bool(attrs[3] & termios.ISIG), "INT": attrs[6][termios.VINTR].hex()}
    suite.require(observed["tty"] == {"isig": True, "INT": "03"}, "^C does not raise SIGINT at the prompt")
    # The observations: a typed line is shown and runs as typed.
    observed["baseline"] = enter(suite, host, "typed line", BASELINE.encode())
    suite.require(observed["baseline"] == {"shown": BASELINE, "executed": BASELINE},
                  "a typed line was not shown or did not run as typed")
    ctx.phase = "stimulus"
    observed["intended"] = RESIDUE
    observed.update(enter(suite, host, "^C, then a line, in one write", b"\x03" + RESIDUE.encode()))
    ctx.phase = "observe"


def residue_verdicts(observed):
    """fidelity: the edit line holds the text typed after ^C, intact; an empty line is a legitimate
    discard or a loss, so inconclusive. execution: Enter ran what the edit line showed."""
    shown, executed = observed["shown"], observed["executed"]
    fidelity = "conformant" if shown == observed["intended"] else "inconclusive" if shown == "" else "violated"
    return {"fidelity": fidelity, "execution": "conformant" if (executed or "") == shown else "violated"}


# -- command-typeahead ----------------------------------------------------------------------------------

AHEAD = "echo CF_AHEAD"
# The samples: text typed while `sleep 1` runs, without Enter or with it, and the planted failure, a
# prompt hook that reads and drops whatever input is waiting when the prompt comes.
AHEAD_SAMPLES = ("text", "line", "planted")
DISCARD_HOOK = {
    "bash": """PROMPT_COMMAND="$PROMPT_COMMAND; while read -r -s -t 0.05 -n 1 cf_drop < /dev/tty; do :; done\"""",
    "zsh": """cf_discard() { while read -s -t 0.05 -k 1 cf_drop < /dev/tty; do :; done; }; precmd_functions+=(cf_discard)""",
}


def ahead_run(suite, ctx):
    """While `sleep 1` runs, type a line, without Enter or with it; when the next prompt comes, read the
    edit line, and press Enter if the text had none."""
    sample, observed = ctx.sample, ctx.observed
    observed["sample"] = sample
    ctx.phase = "setup"
    rc = [*ctx.cfg["rc"], *RESIDUE_RC[ctx.shell], SNAPSHOT[ctx.shell]]
    if sample == "planted":
        rc.append(DISCARD_HOOK[ctx.shell])
    host = suite.Host(ctx.route, ctx.binary, {**ctx.cfg, "rc": rc}, ctx.work, ctx.row, ctx.framing)
    ctx.defer(host.close, "session", host.alive)
    host.ready()
    settle(suite, host)
    observed["baseline"] = enter_line(suite, host, "typed line", BASELINE.encode())
    suite.require(observed["baseline"] == {"shown": BASELINE, "executed": BASELINE},
                  "a typed line was not shown or did not run as typed")
    executed = host.home / "executed"
    executed.unlink()
    ctx.phase = "stimulus"
    generation = host.prompt_generation()
    host.keys("run sleep 1", b"sleep 1\r")
    host.wait(lambda: host.session.state()[0] == "sleep", "sleep did not take the terminal")
    host.keys("typed while sleep runs", AHEAD.encode() + (b"\r" if sample == "line" else b""))
    suite.require(host.session.state()[0] == "sleep", "sleep ended before the typing")
    host.wait(lambda: host.prompt_generation() > generation, "the shell did not prompt after sleep")
    if sample == "line":  # each prompt adds a line "prompt" to the record
        host.wait(lambda: host.prompt_generation() >= generation + 2 * len(b"prompt\n"),
                  "the shell did not prompt after the typed line")
    settle(suite, host)
    ctx.phase = "observe"
    observed["ran"] = executed.read_text() if executed.exists() else None
    buffer = suite.snapshot(host, "snapshot the edit line", required=False)
    suite.require(buffer is not None, "the line editor did not report its buffer")
    observed["buffer"] = buffer.decode(errors="replace")
    observed["on_enter"] = None
    if sample != "line":
        generation = host.prompt_generation()
        host.keys("accept line", b"\r")
        host.wait(lambda: host.prompt_generation() > generation, "the shell did not prompt again after Enter")
        settle(suite, host)
        observed["on_enter"] = executed.read_text() if executed.exists() else None


def ahead_verdicts(observed):
    """retention: the typed text reached the next prompt intact, in the edit line, or for a line typed
    with Enter, as the command that ran. execution: it ran only on Enter: text without Enter did not
    run before Enter and ran on it; a line with Enter ran and left the edit line empty."""
    if observed["sample"] == "line":
        return {"retention": suite_verdict(observed["ran"] == AHEAD),
                "execution": suite_verdict(observed["ran"] == AHEAD and observed["buffer"] == "")}
    return {"retention": suite_verdict(observed["buffer"] == AHEAD),
            "execution": suite_verdict(observed["ran"] is None and observed["on_enter"] == AHEAD)}


def suite_verdict(ok):
    return "conformant" if ok else "violated"


# -- edit-line-endings ----------------------------------------------------------------------------------

ENDINGS = {"CR": b": A\r: B\r: C", "LF": b": A\n: B\n: C", "CRLF": b": A\r\n: B\r\n: C",
           "mixed": b": A\r: B\n: C\r\n: D"}
LINE_ENDING = re.compile(rb"\r\n|\r|\n")
INPUT_MAPPING = ("ICRNL", "INLCR", "IGNCR")


def direct_delivery(suite, ctx, body):
    """What a direct pty's tty receives for a marked paste of body: the suite's raw reader, started on a
    pty of its own with no shell, reads it. A line reader cannot start that reader on its own pty."""
    directory = ctx.work / "delivery"
    directory.mkdir()
    os.mkfifo(directory / "control")
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.execv(sys.executable, [sys.executable, "-I", suite.__file__, "--reader", "framed", str(directory),
                                      f"{suite.patience(suite.IDLE):g}"])
        finally:
            os._exit(127)
    control = os.open(directory / "control", os.O_RDWR | os.O_NONBLOCK)

    def until(path, reason):
        deadline = time.monotonic() + suite.patience(suite.TIMEOUT)
        while not path.exists():
            suite.require(time.monotonic() < deadline, reason)
            if select.select([fd], [], [], 0.02)[0]:
                os.read(fd, 65536)
    try:
        until(directory / "ready", "the raw reader did not start")
        os.write(control, b"read delivered\n")
        until(directory / "delivered.reading", "the raw reader did not start reading")
        ctx.row["sent"].append({"action": "paste", "label": "to a raw reader on a pty of its own",
                                "body": suite.describe(body), "framing": "marked"})
        os.write(fd, suite.OPEN + body + suite.CLOSE)
        until(directory / "delivered", "the raw reader did not report its input")
        return (directory / "delivered").read_bytes()
    finally:
        os.write(control, b"quit\n")
        os.close(control)
        os.close(fd)
        deadline = time.monotonic() + 2
        while not os.waitpid(pid, os.WNOHANG)[0]:
            if time.monotonic() > deadline:
                os.kill(pid, 9)
                os.waitpid(pid, 0)
                break
            time.sleep(0.01)


def endings_run(suite, ctx):
    host, observed = ctx.host, ctx.observed
    body = ENDINGS[ctx.sample]
    observed["sample"] = ctx.sample
    ctx.phase = "setup"
    if ctx.shell in suite.LINE_READERS:
        observed["delivered"] = suite.describe(direct_delivery(suite, ctx, body))
        start = len(host.output)
        ctx.phase = "stimulus"
        host.paste("to the line reader", body, pane_marked=True)
        settle(suite, host)
        ctx.phase = "observe"
        observed["early_lines"] = [suite.describe(line) for line in suite.reader_lines(host.output[start:])]
        count = len(suite.reader_lines(host.output))
        host.keys("accept line", b"\r")
        host.wait(lambda: len(suite.reader_lines(host.output)) > count, "the line reader returned no line after Enter")
        observed["buffer"] = suite.describe(suite.reader_lines(host.output)[count])
        return
    # What reaches the pane's tty: the same paste to a raw reader.
    with suite.fixture(host, "framed", "endings") as (directory, control):
        ctx.phase = "stimulus"
        host.paste("to a raw reader", body, pane_marked=True)
        ctx.phase = "observe"
        observed["delivered"] = suite.describe(suite.collect(host, directory, control, "delivered"))
    ctx.phase = "setup"
    suite.require(suite.snapshot(host, "check for an empty command line") == b"", "the command line was not empty")
    if host.route == "direct":
        # The line endings the editor reads: it sets the tty's input mapping itself (zsh swaps CR and LF).
        iflag = termios.tcgetattr(host.session.fd)[0]
        observed["editor_mapping"] = [name for name in INPUT_MAPPING if iflag & getattr(termios, name)]
    ctx.phase = "stimulus"
    host.paste("to the line editor", body, pane_marked=True)
    ctx.phase = "observe"
    buffer = suite.snapshot(host, "snapshot the edit line", required=False)
    suite.require(buffer is not None, "the line editor did not report its buffer")
    observed["buffer"] = suite.describe(buffer)


def endings_verdicts(suite, observed):
    """fidelity: the buffer holds the paste with each CR, LF or CRLF as one LF. Inconclusive when the
    pane's tty did not receive the paste as sent. The editor's own tty mapping counts as the editor's."""
    body = ENDINGS[observed["sample"]]
    delivered = suite.small_bytes(observed["delivered"])
    if delivered is not None and delivered.startswith(suite.OPEN) and delivered.endswith(suite.CLOSE):
        delivered = delivered[len(suite.OPEN):-len(suite.CLOSE)]
    if delivered != body:
        return {"fidelity": "inconclusive"}
    return {"fidelity": suite.verdict(suite.small_bytes(observed["buffer"]) == LINE_ENDING.sub(b"\n", body))}


# -- edit-line-endings-run ------------------------------------------------------------------------------

# Each sample's lines, pasted with one of the forms below between them; then Enter. cf_run records each
# call's arguments and standard input. Each sample's first argument tags the command.
RUN_SAMPLES = {
    "continuation": (b"cf_run 1 \\", b"cf_run 2"),
    "here-document": (b"cf_run 3 <<'CF_END'", b"one", b"two", b"CF_END"),
    "string": (b"cf_run 4 'one", b"two'"),
}
# How a clipboard CR LF reaches the shell: unchanged from kitty, foot, and Alacritty and WezTerm on X11 in
# bracketed paste; CR CR from xterm, st and urxvt; one CR from most others, as most terminals send an LF.
RUN_FORMS = {"CR LF": b"\r\n", "CR CR": b"\r\r", "CR": b"\r"}
# What one line break per line ending makes: the commands that run, by tag, and each call's arguments
# and standard input (None when it is the terminal).
RUN_INTENDED = {
    "continuation": {"commands": ["1"], "calls": [{"argv": ["1", "cf_run", "2"], "stdin": None}]},
    "here-document": {"commands": ["3"], "calls": [{"argv": ["3"], "stdin": "one\ntwo\n"}]},
    "string": {"commands": ["4"], "calls": [{"argv": ["4", "one\ntwo"], "stdin": None}]},
}
RUN_CASE_SAMPLES = tuple((sample, form) for sample in RUN_SAMPLES for form in RUN_FORMS)
# The command observation is the shell's DEBUG trap, which runs before each command: Bash names it in
# BASH_COMMAND, zsh in ZSH_DEBUG_CMD. Both shells record each new prompt.
CF_RUN = ("""cf_calls=0; cf_run() { local d="$HOME/calls/$((++cf_calls))"; mkdir -p "$d"; """
          """printf '%s\\0' "$@" > "$d/argv"; if [ ! -t 0 ]; then cat > "$d/stdin"; fi; }""")
RUN_RC = {
    "bash": ["""PROMPT_COMMAND='echo prompt >> "$HOME/prompts"'""", CF_RUN,
             """trap 'if [[ $BASH_COMMAND == "cf_run "* ]]; then printf "%s\\0" "$BASH_COMMAND" >> "$HOME/commands"; fi' DEBUG"""],
    "zsh": ["""precmd() { print -r -- prompt >> "$HOME/prompts"; }""", CF_RUN,
            """trap 'if [[ $ZSH_DEBUG_CMD == "cf_run "* ]]; then printf "%s\\0" "$ZSH_DEBUG_CMD" >> "$HOME/commands"; fi' DEBUG"""],
}


def recorded_run(suite, host):
    """The commands the DEBUG trap saw, and each cf_run call's arguments and standard input."""
    commands = host.home / "commands"
    directory = host.home / "calls"
    calls = []
    for number in sorted(int(path.name) for path in directory.iterdir()) if directory.exists() else ():
        call = directory / str(number)
        stdin = call / "stdin"
        calls.append({"argv": [suite.describe(arg) for arg in (call / "argv").read_bytes().split(b"\0")[:-1]],
                      "stdin": suite.describe(stdin.read_bytes()) if stdin.exists() else None})
    return {"commands": [suite.describe(command) for command in
                         (commands.read_bytes().split(b"\0")[:-1] if commands.exists() else ())],
            "calls": calls}


def run_line(suite, host, label, keys, paste=False):
    """Clear the records, deliver keys (or paste them), read the edit line, press Enter and wait for the
    next prompt; return the edit line and what ran."""
    (host.home / "commands").unlink(missing_ok=True)
    shutil.rmtree(host.home / "calls", ignore_errors=True)
    if paste:
        host.paste(label, keys, pane_marked=True)
    else:
        host.keys(label, keys)
    settle(suite, host)
    buffer = suite.snapshot(host, "snapshot the edit line", required=False)
    suite.require(buffer is not None, "the line editor did not report its buffer")
    generation = host.prompt_generation()
    host.keys("accept line", b"\r")
    host.wait(lambda: host.prompt_generation() > generation, "the shell did not prompt again after Enter")
    settle(suite, host)
    return {"buffer": suite.describe(buffer), **recorded_run(suite, host)}


def endings_run_run(suite, ctx):
    sample, form = ctx.sample
    observed = ctx.observed
    observed.update(sample=sample, form=form)
    ctx.phase = "setup"
    cfg = {**ctx.cfg, "rc": [*ctx.cfg["rc"], *RUN_RC[ctx.shell]]}
    host = suite.Host(ctx.route, ctx.binary, cfg, ctx.work, ctx.row, ctx.framing)
    ctx.defer(host.close, "session", host.alive)
    host.ready()
    settle(suite, host)
    # The observations: a typed command is recorded once, with its arguments.
    observed["baseline"] = run_line(suite, host, "typed command", b"cf_run 0")
    suite.require(observed["baseline"] == {"buffer": suite.describe(b"cf_run 0"),
                                           "commands": [suite.describe(b"cf_run 0")],
                                           "calls": [{"argv": [suite.describe(b"0")], "stdin": None}]},
                  "a typed command was not recorded once, as typed")
    # The line endings the editor reads: it sets the tty's input mapping itself (zsh swaps CR and LF).
    iflag = termios.tcgetattr(host.session.fd)[0]
    observed["editor_mapping"] = [name for name in INPUT_MAPPING if iflag & getattr(termios, name)]
    ctx.phase = "stimulus"
    body = RUN_FORMS[form].join(RUN_SAMPLES[sample])
    observed.update(run_line(suite, host, f"{sample}, {form}", body, paste=True))
    ctx.phase = "observe"


def endings_run_verdicts(suite, observed):
    """execution: the commands that ran, by tag, are those of one line break per line ending. fidelity:
    the calls received the arguments and standard input of one line break per line ending. Each command
    the DEBUG trap saw must have made the next call, with its tag."""
    intended = RUN_INTENDED[observed["sample"]]
    commands = [suite.small_bytes(command).decode(errors="replace") for command in observed["commands"]]
    tags = [command.split()[1] if len(command.split()) > 1 else "" for command in commands]
    calls = [{"argv": [suite.small_bytes(arg).decode(errors="surrogateescape") for arg in call["argv"]],
              "stdin": None if call["stdin"] is None else suite.small_bytes(call["stdin"]).decode(errors="surrogateescape")}
             for call in observed["calls"]]
    suite.require(tags == [call["argv"][0] if call["argv"] else None for call in calls],
                  "the commands the DEBUG trap saw do not match the calls made")
    return {"execution": suite.verdict(tags == intended["commands"]),
            "fidelity": suite.verdict(calls == intended["calls"])}


def cases(suite):
    shell_only = "the case measures the shell's line editor, which a multiplexer only relays keys to"
    reader_runs_nothing = "the callback program runs no commands, so Enter has nothing to run"
    return {
        "command-typeahead": suite.case(
            lambda ctx: ahead_run(suite, ctx), lambda row: ahead_verdicts(row["observed"]),
            routes=("direct",), unsupported=shell_only, host=False, samples=AHEAD_SAMPLES, deterministic=True,
            kind="fidelity", source="user-requirement", strength="recommended",
            assumes="the text is typed while `sleep 1` runs and the command then ends normally; the planted sample "
                    "adds a prompt hook that drops waiting input, so it must fail",
            requirement="Text typed while a command runs should reach the next prompt intact and run only "
                        "when Enter is pressed.",
            on_line_reader="the callback program runs no commands, so nothing can be typed ahead of one"),
        "edit-line": suite.case(
            lambda ctx: run(suite, ctx), lambda row: judge(suite, row),
            samples=SAMPLES, host=False, deterministic=True, kind="fidelity", source="consequence",
            requirement="What a shell's edit line shows after an edit must be the command it will run."),
        "interrupt-residue": suite.case(
            lambda ctx: residue_run(suite, ctx), lambda row: residue_verdicts(row["observed"]),
            routes=("direct",), unsupported=shell_only, host=False, kind="fidelity", source="consequence",
            assumes="the edit line is read from the screen, since a key binding that reports the buffer runs "
                    "shell code, and Bash 5.3 then acts on the pending interrupt and discards the line",
            requirement="Text typed after an interrupt must enter the edit line intact, and Enter must run the "
                        "line the editor holds.", on_line_reader=None),
        "edit-line-endings": suite.case(
            lambda ctx: endings_run(suite, ctx), lambda row: endings_verdicts(suite, row["observed"]),
            samples=tuple(ENDINGS), deterministic=True, kind="fidelity", source="proposed", strength="recommended",
            assumes="the line editor enables bracketed paste (Bash: enable-bracketed-paste on)",
            requirement="Each CR, LF or CRLF line ending in a paste should enter the edit buffer as one line "
                        "break.", on_line_reader=None),
        "edit-line-endings-run": suite.case(
            lambda ctx: endings_run_run(suite, ctx), lambda row: endings_run_verdicts(suite, row["observed"]),
            routes=("direct",), unsupported=shell_only, host=False, samples=RUN_CASE_SAMPLES, deterministic=True,
            kind="fidelity", source="proposed", strength="recommended",
            assumes="the line editor enables bracketed paste (Bash: enable-bracketed-paste on); each form is a "
                    "clipboard line ending as a terminal sends it, CR CR being what xterm, st and urxvt send for "
                    "CR LF",
            requirement="When Enter runs a pasted continuation, here-document or quoted string, the commands "
                        "that run and the text they receive should be those of one line break per clipboard "
                        "line ending.", on_line_reader=reader_runs_nothing),
    }


def self_test(suite):
    prompt = suite.race.PROMPT.decode()
    residue_self_test(suite)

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


def residue_self_test(suite):
    # The two Bash transcripts on the Readline evidence page: 5.3 redraws over the old prompt, devel
    # starts a new line.
    stock = b"race> ^C\x1b[?2004l\r\x1b[?2004h\x1b[C\x1b[C\x1b[C\x1b[C\x1b[C\x1b[Cecho CF_RESIDUE"
    assert render(stock)["rows"][0] == "race> echo CF_RESIDUE" and render(stock)["cursor"] == [21, 0]
    devel = b"race> ^C\x1b[?2004l\r\x1b[?2004h\x1b[?2004l\r\r\n\x1b[?2004hrace> cho CF_RESIDUE"
    assert render(devel)["rows"][:2] == ["race> ^C", "race> cho CF_RESIDUE"]
    # zsh's PROMPT_SP: a reverse-video % and spaces that wrap only if output was left on the line.
    sp = b"\x1b[1m\x1b[7m%\x1b[27m\x1b[1m\x1b[0m" + b" " * 79 + b"\r \r\x1b[0m\x1b[27m\x1b[24m\x1b[Jrace> \x1b[K"
    assert render(sp) == {"rows": ["race>"] + [""] * 23, "cursor": [6, 0]}
    assert render(b"abc\x1b[2D\x1b[P") == {"rows": ["ac"] + [""] * 23, "cursor": [1, 0]}
    assert render(b"ac\x1b[D\x1b[@b")["rows"][0] == "abc"
    assert render(b"\x1b]0;title\x07x\x1b=\x1b>")["rows"][0] == "x"
    # zsh master's startup queries: colours, XTGETTCAP, XTVERSION and DA1.
    queries = b"\x1b]11;?\x1b\\\x1bP+q524742\x1b\\\x1b[>0q\x1b[c  \rrace> "
    assert render(queries) == {"rows": ["race>"] + [""] * 23, "cursor": [6, 0]}
    assert render(b"a\x1b[4h") is None and render(b"a\x0e") is None and render(b"a\x1bc") is None
    assert render(b"\n" * 30 + b"last")["rows"][-1] == "last"
    intact = {"intended": RESIDUE, "shown": RESIDUE, "executed": RESIDUE}
    assert residue_verdicts(intact) == {"fidelity": "conformant", "execution": "conformant"}
    assert residue_verdicts({**intact, "executed": "cho CF_RESIDUE"}) == {"fidelity": "conformant",
                                                                         "execution": "violated"}
    lost = {**intact, "shown": "cho CF_RESIDUE", "executed": "cho CF_RESIDUE"}
    assert residue_verdicts(lost) == {"fidelity": "violated", "execution": "conformant"}
    assert residue_verdicts({**intact, "shown": "", "executed": None}) == {"fidelity": "inconclusive",
                                                                          "execution": "conformant"}
    assert residue_verdicts({**intact, "executed": None})["execution"] == "violated"

    text = {"sample": "text", "ran": None, "buffer": AHEAD, "on_enter": AHEAD}
    both = {"retention": "conformant", "execution": "conformant"}
    assert ahead_verdicts(text) == both
    assert ahead_verdicts({**text, "sample": "planted", "buffer": "", "on_enter": None}) == {
        "retention": "violated", "execution": "violated"}
    assert ahead_verdicts({**text, "buffer": AHEAD[1:], "on_enter": AHEAD[1:]}) == {
        "retention": "violated", "execution": "violated"}
    assert ahead_verdicts({**text, "ran": AHEAD})["execution"] == "violated"
    line = {"sample": "line", "ran": AHEAD, "buffer": "", "on_enter": None}
    assert ahead_verdicts(line) == both
    assert ahead_verdicts({**line, "ran": None, "buffer": AHEAD}) == {"retention": "violated", "execution": "violated"}

    def endings(sample, delivered, buffer, mapping=()):
        return endings_verdicts(suite, {"sample": sample, "delivered": suite.describe(delivered),
                                        "buffer": suite.describe(buffer), "editor_mapping": list(mapping)})

    framed = suite.OPEN + ENDINGS["CRLF"] + suite.CLOSE
    assert endings("CRLF", framed, b": A\n: B\n: C") == {"fidelity": "conformant"}
    assert endings("CRLF", ENDINGS["CRLF"], b": A\n\n: B\n\n: C") == {"fidelity": "violated"}
    assert endings("mixed", ENDINGS["mixed"], b": A\n: B\n: C\n: D") == {"fidelity": "conformant"}
    assert endings("CR", ENDINGS["LF"], b": A\n: B\n: C") == {"fidelity": "inconclusive"}
    assert endings("CRLF", ENDINGS["CRLF"], b": A\n\n: B\n\n: C", ["ICRNL", "INLCR"]) == {"fidelity": "violated"}

    def ran(sample, commands, calls):
        return endings_run_verdicts(suite, {
            "sample": sample, "commands": [suite.describe(command) for command in commands],
            "calls": [{"argv": [suite.describe(arg) for arg in argv],
                       "stdin": None if stdin is None else suite.describe(stdin)} for argv, stdin in calls]})

    both = {"execution": "conformant", "fidelity": "conformant"}
    assert RUN_FORMS["CR CR"].join(RUN_SAMPLES["string"]) == b"cf_run 4 'one\r\rtwo'" and len(RUN_CASE_SAMPLES) == 9
    # The control, one line break per ending, passes. The doubled form ends a continuation at the blank
    # line, so its second line runs on its own, and adds blank lines to a here-document or a string.
    assert ran("continuation", [b"cf_run 1 cf_run 2"], [([b"1", b"cf_run", b"2"], None)]) == both
    assert ran("continuation", [b"cf_run 1", b"cf_run 2"], [([b"1"], None), ([b"2"], None)]) == {
        "execution": "violated", "fidelity": "violated"}
    assert ran("here-document", [b"cf_run 3 <<'CF_END'"], [([b"3"], b"one\ntwo\n")]) == both
    assert ran("here-document", [b"cf_run 3 <<'CF_END'"], [([b"3"], b"\none\n\ntwo\n\n")]) == {
        "execution": "conformant", "fidelity": "violated"}
    assert ran("string", [b"cf_run 4 'one\ntwo'"], [([b"4", b"one\ntwo"], None)]) == both
    assert ran("string", [b"cf_run 4 'one\n\ntwo'"], [([b"4", b"one\n\ntwo"], None)]) == {
        "execution": "conformant", "fidelity": "violated"}
    assert ran("string", [], []) == {"execution": "violated", "fidelity": "violated"}
    try:
        ran("string", [b"cf_run 4 'one\ntwo'"], [])
    except suite.Invalid:
        pass
    else:
        raise AssertionError("a command the DEBUG trap saw without its call must invalidate the row")
