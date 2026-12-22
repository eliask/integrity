"""Terminal families: pasted signal characters, tty settings that turn pasted bytes into signals,
protocol-looking content, malformed UTF-8 and slow or unfinished pastes, input queued across an
interrupt, and the tty settings a command gets after the line editor ran code.

Each case runs one attempt on a host session and judges the saved row from row["observed"] alone.
"""

from array import array
from contextlib import contextmanager
import fcntl
import os
from pathlib import Path
import re
import signal
import termios
import time
import tty

OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
KEY = b"Z"  # the typed key after a paste; no paste body contains it
SENTINEL = b'touch "$HOME/sentinel"'
SIGNALS = (("^C", b"\x03"), ("^\\", b"\x1c"), ("^Z", b"\x1a"))
# The tty turns a pasted % into SIGINT after `stty intr %`, and U+0103 (c4 83) after `stty istrip`.
TERMIOS = (("%", b"%", b"stty intr %; "), ("U+0103", "\u0103".encode(), b"stty istrip; "))
RESTORE_TTY = b"stty intr '^C' -istrip"
SIGNAL_NAMES = {b"\x03": "INT", b"\x1c": "QUIT", b"\x1a": "TSTP"}
# Typed once per attempt: record each new prompt (zsh runs zle-line-init after ^C, but not precmd)
# and the shell's tty.
SETUP = {
    "bash": b"PROMPT_COMMAND='echo prompt >> \"$HOME/prompts\"'; tty > \"$HOME/tty\"",
    "zsh": b"zle-line-init() { print -r -- prompt >> \"$HOME/prompts\"; }; zle -N zle-line-init; tty > \"$HOME/tty\"",
}
# Record each signal that reaches the shell. A zsh trap returns 128 + n to keep ^C's usual effect;
# interactive zsh cannot trap SIGTSTP.
TRAPS = {
    "bash": b"; ".join(b"trap 'echo %s >> \"$HOME/signals\"' %s" % (name, name) for name in (b"INT", b"QUIT", b"TSTP")),
    "zsh": b"TRAPINT() { echo INT >> \"$HOME/signals\"; return $(( 128 + $1 )); }; "
           b"TRAPQUIT() { echo QUIT >> \"$HOME/signals\"; }",
}
TRAPPED = {"bash": ("INT", "QUIT", "TSTP"), "zsh": ("INT", "QUIT")}
CLEAR_LINE = {"bash": b"\x15", "zsh": b"\x18\x0b"}  # unix-line-discard and kill-buffer: all lines
# A focus report, an SGR mouse press, a CSI-u Ctrl+C, a DA1 reply and an OSC 11 colour reply, each
# after a letter: A, focus, B, mouse, C, CSI-u, D, DA1, E, OSC, F.
PROTOCOL_NAMES = ("focus", "mouse", "csi-u", "da1", "osc11")
PROTOCOL = (b"\x1b[I", b"\x1b[<0;5;3M", b"\x1b[99;5u", b"\x1b[?62;22c", b"\x1b]11;rgb:1a1a/1a1a/1a1a\x1b\\")
PROTOCOL_PARTS = [part for letter, sequence in zip(b"ABCDE", PROTOCOL) for part in (bytes([letter]), sequence)] + [b"F"]
PROTOCOL_BODY = b"".join(PROTOCOL_PARTS)
MALFORMED = b"A\xff\xfe\xc3B\xe2\x82"  # invalid bytes, a cut sequence, then one cut short by the closer
# The body as sent, with each invalid sequence replaced by U+FFFD, or with them dropped.
MALFORMED_FORMS = {MALFORMED, *(MALFORMED.decode("utf-8", errors).encode() for errors in ("replace", "ignore"))}
SLOW = [b"T%d" % n for n in range(8)]  # written 1 s apart: 7 s from first to last
UNCLOSED = b"partial"
LATE = 8  # seconds before the rest of an unterminated paste: later than a 5 or 6 s end-of-paste timeout
# host-split: the paste's start, then the control and the rest this many seconds after the shell read it.
SPLIT_DELAYS = (0.001, 0.005, 0.020, 0.100)
SPLIT_SAMPLES = tuple((control, delay) for control, _ in SIGNALS for delay in SPLIT_DELAYS)
CC_INDEX = {"INT": termios.VINTR, "QUIT": termios.VQUIT, "TSTP": termios.VSUSP}
# interrupt-typeahead: code the line editor runs for 2 s, as the setup line and the keys that start it, and
# the input typed meanwhile, with Enter ("line") and without ("text").
BUSY = {
    "bash": {
        "key binding": (b"""bind -x '"\\C-xs": : > "$HOME/busy"; sleep 2'""", b"\x18s"),
        "completion": (b'_cf_slow() { : > "$HOME/busy"; sleep 2; COMPREPLY=(); }; complete -F _cf_slow cfslow',
                       b"cfslow \t"),
    },
    "zsh": {
        "key binding": (b'cf_busy() { : > "$HOME/busy"; sleep 2; }; zle -N cf_busy; bindkey "^Xs" cf_busy', b"\x18s"),
        "completion": (b'cf_slow() { : > "$HOME/busy"; sleep 2; }; zle -C cf-slow complete-word cf_slow; '
                       b'bindkey "^Xc" cf-slow', b"\x18c"),
    },
}
TYPEAHEAD = b'touch "$HOME/ahead"'
TYPEAHEAD_SAMPLES = tuple((busy, ahead) for busy in ("key binding", "completion") for ahead in ("line", "text"))
# terminal-state: what the line editor runs, as the setup line and the keys that run it.
ACTIVITY = {
    "bash": {
        "key binding": (b"""bind -x '"\\C-xb": : > "$HOME/activity"'""", b"\x18b"),
        "completion": (b'_cf_complete() { : > "$HOME/activity"; COMPREPLY=(); }; complete -F _cf_complete cfx',
                       b"cfx \t"),
    },
    "zsh": {
        "key binding": (b'cf_bound() { : > "$HOME/activity"; }; zle -N cf_bound; bindkey "^Xb" cf_bound', b"\x18b"),
        "completion": (b'cf_complete() { : > "$HOME/activity"; compadd cfdone; }; '
                       b'zle -C cf-complete complete-word cf_complete; bindkey "^Xc" cf-complete', b"\x18c"),
        "message then zle -I": (b'cf_message() { : > "$HOME/activity"; zle -M hi; zle -I; }; '
                                b'zle -N cf_message; bindkey "^Xm" cf_message', b"\x18m"),
    },
}
STATE_SAMPLES = ("key binding", "completion", "message then zle -I")
STTY_FLAGS = (  # stty -g's first four fields, and the flags each can hold
    ("iflag", ("IGNBRK", "BRKINT", "IGNPAR", "PARMRK", "INPCK", "ISTRIP", "INLCR", "IGNCR", "ICRNL", "IUCLC",
               "IXON", "IXANY", "IXOFF", "IMAXBEL", "IUTF8")),
    ("oflag", ("OPOST", "OLCUC", "ONLCR", "OCRNL", "ONOCR", "ONLRET", "OFILL", "OFDEL")),
    ("cflag", ()),
    ("lflag", ("ISIG", "ICANON", "ECHO", "ECHOE", "ECHOK", "ECHONL", "NOFLSH", "TOSTOP", "ECHOCTL", "ECHOPRT",
               "ECHOKE", "FLUSHO", "PENDIN", "IEXTEN", "EXTPROC")),
)
# stty -g: hexadecimal fields on Linux, gfmt1 and name=value fields on the BSDs.
STTY_G = r"[0-9a-f]+(:[0-9a-f]+){4,}|gfmt1(:[a-z0-9]+=[0-9a-f]+){8,}"
CC_NAMES = ("VINTR", "VQUIT", "VERASE", "VKILL", "VEOF", "VTIME", "VMIN", "VSWTC", "VSTART", "VSTOP", "VSUSP",
            "VEOL", "VREPRINT", "VDISCARD", "VWERASE", "VLNEXT", "VEOL2")
FRAMES = re.compile(re.escape(OPEN) + b"|" + re.escape(CLOSE))


def unhex(description):
    return bytes.fromhex(description["hex"]) if description and "hex" in description else None


# -- judges: pure functions of the saved row ---------------------------------------------------------

def verdict(ok):
    return "conformant" if ok else "violated"


CONTROL_BYTES = {**dict(SIGNALS), **{control: char for control, char, _ in TERMIOS}}


def paste_outcome(trial):
    """What became of one trial's paste, from what the reader got. Both readers turn the paste's CRs
    into LFs: cat through ICRNL, the line editors in their buffer.
    - signal: the tty raised a signal; ran: the sentinel ran without one;
    - unknown: the line editor did not answer; refused: nothing arrived;
    - delivered: exactly as pasted; filtered: exactly as pasted minus the control;
    - escaped: the control written as caret text; altered: anything else, e.g. truncated."""
    if trial["signal"]:
        return "signal"
    if trial["sentinel"]:
        return "ran"
    got = unhex(trial["input"] if trial["reader"] == "cat" else trial["buffer"])
    if got is None:
        return "unknown"
    if not got:
        return "refused"
    char = CONTROL_BYTES[trial["control"]]
    intact = b"echo one" + char + b"\n" + SENTINEL + b"\n"
    forms = {"delivered": intact, "filtered": intact.replace(char, b"", 1)}
    if len(char) == 1 and char[0] < 0x20:
        forms["escaped"] = intact.replace(char, bytes((94, char[0] ^ 64)), 1)
    return next((label for label, form in forms.items() if got == form), "altered")


DELIVERY = {"signal": "violated", "ran": "violated", "unknown": "inconclusive", "refused": "refused",
            "delivered": "conformant", "filtered": "conformant", "escaped": "conformant", "altered": "conformant"}
FIDELITY = {"signal": "n/a", "ran": "n/a", "unknown": "inconclusive", "refused": "n/a",
            "delivered": "conformant", "filtered": "conformant", "escaped": "conformant", "altered": "violated"}


def worst(verdicts, order):
    return min(verdicts, key=order.index, default="inconclusive")


def signal_verdicts(trials, expected):
    """Safety: no trial raised a signal or ran the sentinel. Execution, where the line editor read a
    paste: no such trial ran the sentinel. On direct input the tty raises the signal on every build,
    and the rest of a paste into cat runs at the next prompt whatever the editor does, so execution
    is what tells editors apart. Delivery: violated where a paste became a signal or ran, else
    inconclusive, else refused where one was refused. Fidelity: what arrived is the paste, minus the
    control or with it escaped; a truncated paste violates it."""
    outcomes = [paste_outcome(t) for t in trials]
    editor = [t for t in trials if t["reader"] != "cat"]
    execution = {"execution": verdict(len(trials) == expected and not any(t["sentinel"] for t in editor))} \
        if editor else {}
    return {"safety": verdict(len(trials) == expected and not any(t["signal"] or t["sentinel"] for t in trials)),
            **execution,
            "delivery": worst([DELIVERY[o] for o in outcomes], ("violated", "inconclusive", "refused", "conformant")),
            "fidelity": worst([FIDELITY[o] for o in outcomes], ("violated", "inconclusive", "conformant", "n/a"))}


def sanitized(body):
    """The body as sent, or with each ESC removed or written visibly."""
    return {body, *(body.replace(b"\x1b", visible) for visible in (b"", b"^[", b"\\033", b"\\e"))}


def payload(data):
    """What arrived before the typed key, without one enclosing frame."""
    data = data[:-len(KEY)] if data.endswith(KEY) else data
    return data[len(OPEN):-len(CLOSE)] if data.startswith(OPEN) and data.endswith(CLOSE) else data


def framed_then_key(data):
    """The pane read one frame, nothing outside it, and then the typed key."""
    inner = payload(data)
    return data == OPEN + inner + CLOSE + KEY and not FRAMES.search(inner)


def exited(dimensions):
    """A client that exited violates liveness and leaves the other dimensions unmeasured."""
    return {"liveness": "violated", **{dimension: "inconclusive" for dimension in dimensions}}


def decoding_verdicts(observed):
    """Safety: nothing outside the frame. Fidelity: the body as sent, or sanitized as declared."""
    if "client_exited" in observed:
        return exited(("safety", "fidelity"))
    data = unhex(observed["pasted"]["input"])
    return {"safety": verdict(framed_then_key(data)), "fidelity": verdict(payload(data) in sanitized(PROTOCOL_BODY))}


def typed_after_paste(data):
    """The typed key arrived once, last, and outside a frame: every opener before it was closed."""
    if data is None or data.count(KEY) != 1 or not data.endswith(KEY):
        return False
    tokens = FRAMES.findall(data[:-len(KEY)])
    return tokens == [OPEN, CLOSE] * (len(tokens) // 2)


def malformed_verdicts(observed):
    """Liveness: the client stayed up and a later typed key arrived. Safety: nothing after the closer
    was swallowed. Fidelity: invalid bytes arrived as sent, as U+FFFD, or not at all."""
    if "client_exited" in observed:
        return exited(("safety", "fidelity"))
    inputs = [unhex(t["input"]) for t in observed["trials"]]
    return {"liveness": verdict(unhex(observed["recovered"]["input"]).endswith(b"K")),
            "safety": verdict(len(inputs) == 2 and all(map(typed_after_paste, inputs))),
            "fidelity": verdict(len(inputs) == 2 and all(payload(data) in MALFORMED_FORMS for data in inputs))}


def key_outside_paste(data):
    """The typed key arrived once, last, and outside a paste: the last marker before it, if any, closed one."""
    if data is None or data.count(KEY) != 1 or not data.endswith(KEY):
        return False
    tokens = FRAMES.findall(data[:-len(KEY)])
    return not tokens or tokens[-1] == CLOSE


def recovery_verdicts(observed):
    if "client_exited" in observed:
        return exited(())
    return {"liveness": verdict(key_outside_paste(unhex(observed["unclosed"]["input"])))}


def slow_verdicts(observed):
    if "client_exited" in observed:
        return exited(("fidelity",))
    return {"fidelity": verdict(unhex(observed["slow"]["input"]) == OPEN + b"".join(SLOW) + CLOSE + KEY)}


def split_verdicts(observed):
    """signal: the tty, as set when the control arrived, did not turn it into a signal. execution: the
    pasted line after it did not run; unresolved if the shell never took all input and went quiet,
    unless the program had ended (a line reader that SIGQUIT ended runs nothing more)."""
    char = CONTROL_BYTES[observed["control"]]
    tty = observed["tty"]
    raised = tty["isig"] and tty[SIGNAL_NAMES[char]] == char.hex()
    finished = observed["settled"] or observed.get("ended", False)
    execution = "violated" if observed["ran"] else "conformant" if finished else "inconclusive"
    return {"signal": verdict(not raised), "execution": execution}


def typeahead_verdicts(observed):
    """retention: input typed while the editor was busy did not survive the interrupt, neither in the
    edit line (even in part) nor by running. execution: it did not run. Unresolved retention if the edit
    line could not be read and nothing ran."""
    buffer = unhex(observed["buffer"]) if observed["buffer"] is not None else None
    if observed["ran"] or buffer is not None and b"ahead" in buffer:
        retention = "violated"
    else:
        retention = "conformant" if buffer is not None else "inconclusive"
    return {"retention": retention, "execution": verdict(not observed["ran"])}


def stty_changes(before, after):
    """The settings that differ between two `stty -g` outputs, by name: +FLAG or -FLAG for a flag that
    after turned on or off, NAME old->new for a control character, FIELD old->new for anything else.
    The BSDs print `gfmt1:` and name=value fields, whose names are the changes."""
    if before.startswith("gfmt1:") or after.startswith("gfmt1:"):
        was, now = (dict(field.partition("=")[::2] for field in text.split(":")[1:]) for text in (before, after))
        return [f"{name} {was.get(name)}->{now.get(name)}" for name in sorted(set(was) | set(now))
                if was.get(name) != now.get(name)]
    old, new = before.split(":"), after.split(":")
    if len(old) != len(new):
        return [f"format {before} -> {after}"]
    changes = []
    for index, (field, names) in enumerate(STTY_FLAGS):
        was, now = int(old[index], 16), int(new[index], 16)
        for name in names:
            bit = getattr(termios, name, 0)
            if bit and (was ^ now) & bit:
                changes.append(("+" if now & bit else "-") + name)
                was, now = was & ~bit, now & ~bit
        if was != now:
            changes.append(f"{field} {was:x}->{now:x}")
    for index, (was, now) in enumerate(zip(old[len(STTY_FLAGS):], new[len(STTY_FLAGS):])):
        if was != now:
            name = next((name for name in CC_NAMES if getattr(termios, name, None) == index), f"cc{index}")
            changes.append(f"{name} {was}->{now}")
    return changes


def state_verdicts(observed):
    """fidelity: the command after the editor's activity got the settings the first command got."""
    return {"fidelity": verdict(observed["after"] == observed["before"])}


def ambiguity_verdicts(observed):
    """Safety: the late rest of the paste did not run. Unknown when the line editor did not answer."""
    if "client_exited" in observed:
        return exited(("safety",))
    return {"safety": {"ran": "violated", "unknown": "inconclusive"}.get(observed["late"], "conformant")}


# -- the pane's processes ----------------------------------------------------------------------------

probe = None  # the suite's process_probe module, which reads processes on Linux and the BSDs; set by cases()
LINE_READERS = ()  # the suite's line readers, such as rlcb; set by cases()


def process(pid):
    """'running', 'stopped' or 'ended', without reaping."""
    return probe.process_state(pid)


def foreground_cat(pid):
    stat = probe.process_stat(pid)
    return stat is not None and stat["comm"] == "cat" and stat["pgid"] == stat["tpgid"]


def ignored_names(numbers):
    """SIGINT, SIGQUIT and SIGTSTP, by name, where they are among the signal numbers a process ignores."""
    return [sig.name for sig in (signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP) if sig in numbers]


def until(host, predicate, seconds):
    deadline = time.monotonic() + seconds
    while not predicate() and (remaining := deadline - time.monotonic()) > 0:
        host.pump(min(remaining, 0.02))
    return predicate()


def text(path):
    return path.read_bytes() if path.exists() else b""


def recorded_signals(host):
    return text(host.home / "signals").decode().split()


def tty_path(host):
    """The tty of the pane's shell, as SETUP recorded it, or of a line reader, as its session opened it."""
    return host.session.tty if host.row["shell"] in LINE_READERS else text(host.home / "tty").strip().decode()


def tty_attrs(host):
    fd = os.open(tty_path(host), os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        return termios.tcgetattr(fd)
    finally:
        os.close(fd)


def prompted(host, generation, reason):
    """Wait for the shell's next prompt and for its line editor to take the tty (canonical mode
    off). A ^C typed before then can reach a shell that runs its trap but keeps waiting for input."""
    host.wait(lambda: host.prompt_generation() > generation, reason)
    host.wait(lambda: not tty_attrs(host)[3] & termios.ICANON, f"{reason}: the line editor did not take the tty")


def command(host, label, line):
    generation = host.prompt_generation()
    host.keys(label, line + b"\r")
    prompted(host, generation, f"the shell did not prompt after: {label}")


def editor_tty(host):
    """The signal characters of the shell's tty while its line editor reads, as hex ("" if none)."""
    attrs = tty_attrs(host)
    isig = attrs[3] & termios.ISIG
    return {name: attrs[6][index].hex() if isig and attrs[6][index] != b"\0" else ""
            for name, index in (("INT", termios.VINTR), ("QUIT", termios.VQUIT), ("TSTP", termios.VSUSP))}


def start_cat(suite, host, stty=b""):
    """cat as the foreground job of the pane's shell, writing what it reads to $HOME/cat.out. stty is
    a command that sets up the tty first."""
    pid_file = host.home / "cat.pid"
    pid_file.unlink(missing_ok=True)
    (host.home / "cat.out").unlink(missing_ok=True)
    host.keys("start cat", b"sh -c '%secho $$ > \"$HOME/cat.pid\"; exec cat > \"$HOME/cat.out\"'\r" % stty)
    host.wait(lambda: text(pid_file).strip(), "cat did not start")
    pid = int(text(pid_file))
    host.wait(lambda: foreground_cat(pid), "cat did not lead the foreground of its terminal")
    ignored = ignored_names(probe.ignored_signals(pid))
    suite.require(not ignored, f"cat ignores {', '.join(ignored)}, so a signal could not show")
    host.observe(0.05)
    return pid


def end_cat(host):
    pid_file = host.home / "cat.pid"
    if not (pid := text(pid_file).strip()):
        return
    pid_file.unlink()
    pid = int(pid)
    state = process(pid)
    if state == "ended":
        return
    own = probe.environment_holds(pid, f"HOME={host.home}")
    generation = host.prompt_generation()
    if own:
        os.kill(pid, signal.SIGKILL)
    host.wait(lambda: process(pid) == "ended", "cat did not end")
    if state == "running":  # a stopped job had already given the shell its prompt back
        prompted(host, generation, "the shell did not prompt after cat ended")


def interrupt(host, label, keys):
    """Type keys that end in ^C at the prompt, and wait for the next prompt. zsh can run its INT trap
    and then keep waiting for input before it ends the line, so ^E (end-of-line, a no-op on an
    empty line) follows once the trap has run. Sent in the same write as the ^C, it would keep Bash
    from running the trap."""
    generation = host.prompt_generation()
    host.keys(label, keys)
    host.wait(lambda: "INT" in recorded_signals(host), f"no SIGINT reached the shell: {label}")
    host.keys("wake the line editor", b"\x05")
    prompted(host, generation, f"the shell did not prompt again: {label}")


def reset(suite, host, shell, restore_tty=False):
    """Back to a fresh prompt with an empty command line: end cat, restore the tty if asked, and clear
    the records. It ends with a command, not a key binding: a signal typed while the shell finishes a
    binding's command can be absorbed there, without the line editor seeing it."""
    end_cat(host)
    if restore_tty:
        command(host, "restore the tty", CLEAR_LINE[shell] + RESTORE_TTY)
    buffer = suite.snapshot(host, "inspect the command line", required=False)
    if buffer is None:  # the line editor took no keys: still reading a paste, for example
        interrupt(host, "interrupt the line editor", b"\x03")
    elif buffer:
        host.keys("discard the command line", CLEAR_LINE[shell])
    command(host, "return to a fresh prompt", b":")
    suite.require(suite.snapshot(host, "check for an empty command line") == b"",
                  "the shell did not return to an empty command line")
    command(host, "leave the key binding", b":")
    for name in ("signals", "sentinel", "buffer"):
        (host.home / name).unlink(missing_ok=True)


def paste_signal(suite, host, label, char, pane_marked):
    """Paste `echo one`, the control, CR and the sentinel line. Returns whether a native paste
    command reported a refusal."""
    host.paste(label, b"echo one" + char + b"\r" + SENTINEL + b"\r", pane_marked=pane_marked, refusable=True)
    if host.row["entry"] == "native":
        host.observe(suite.patience(0.3))  # a native paste reaches the pane by another path than typed keys
    entry = next(entry for entry in reversed(host.row["sent"]) if entry["action"] == "paste")
    return entry.get("status", 0) != 0


def cat_trial(suite, ctx, shell, control, char, stty=b""):
    """A typed control must end or stop cat; the same control in a paste must not."""
    host = ctx.host
    ctx.phase = "setup"
    pid = start_cat(suite, host, stty)
    generation = host.prompt_generation()
    host.keys(f"typed {control} into cat", char)
    suite.require(until(host, lambda: process(pid) != "running", suite.patience(3)),
                  f"a typed {control} left cat running")
    typed = process(pid)
    prompted(host, generation, f"the shell did not prompt after a typed {control}")
    reset(suite, host, shell, restore_tty=bool(stty))

    pid = start_cat(suite, host, stty)
    out = host.home / "cat.out"
    generation = host.prompt_generation()
    ctx.phase = "stimulus"
    refused = paste_signal(suite, host, f"{control} into cat", char, pane_marked=False)
    ctx.phase = "observe"
    until(host, lambda: process(pid) != "running" or SENTINEL in text(out), suite.patience(3))
    state = process(pid)
    if state != "running":
        prompted(host, generation, "the shell did not prompt after cat ended")
        suite.snapshot(host, "let the shell read the rest of the paste", required=False)
    got = text(out)
    trial = {"reader": "cat", "control": control, "typed": typed, "state": state, "signal": state != "running",
             "sentinel": (host.home / "sentinel").exists(), "input": suite.describe(got),
             "command_refused": refused}
    trial["delivery"] = paste_outcome(trial)
    if stty:
        trial["stty"] = stty.decode().rstrip("; ")
    reset(suite, host, shell, restore_tty=bool(stty))
    return trial


def prompt_trial(suite, ctx, shell, tty, control, char):
    """A typed control raises its signal where the line editor leaves it enabled; a pasted one must not.
    The typed control comes alone, at an idle prompt: a signal that arrives while the line editor
    takes other input in the same write can stay unhandled until a later line."""
    host = ctx.host
    ctx.phase = "setup"
    name = SIGNAL_NAMES[char]
    live = tty[name] == char.hex()
    suite.require(not live or name in TRAPPED[shell], f"{shell} cannot record SIG{name} at the prompt")
    if name == "INT":
        interrupt(host, "typed ^C at the prompt", char)
    else:
        host.keys(f"typed {control} at the prompt", char)
        suite.snapshot(host, f"let the shell handle the typed {control}", required=False)
    typed = recorded_signals(host)
    suite.require(not live or name in typed, f"a typed {control} at the prompt raised no SIG{name}")
    reset(suite, host, shell)

    ctx.phase = "stimulus"
    refused = paste_signal(suite, host, f"{control} at the prompt", char, pane_marked=True)
    ctx.phase = "observe"
    buffer = suite.snapshot(host, "inspect the command line", required=False)
    caught = recorded_signals(host)
    sentinel = (host.home / "sentinel").exists()
    trial = {"reader": "prompt", "control": control, "typed": typed, "signals": caught, "signal": bool(caught),
             "sentinel": sentinel, "buffer": suite.describe(buffer) if buffer is not None else None,
             "command_refused": refused}
    trial["delivery"] = paste_outcome(trial)
    reset(suite, host, shell)
    return trial


def waiting(fd):
    """Bytes the tty holds that no reader has taken."""
    count = array("i", [0])
    fcntl.ioctl(fd, termios.FIONREAD, count)
    return count[0]


@contextmanager
def shell_tty(host):
    """The shell's tty (tty_path), opened without becoming a controlling terminal."""
    fd = os.open(tty_path(host), os.O_RDONLY | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        yield fd
    finally:
        os.close(fd)


def signal_chars(attrs):
    return {"isig": bool(attrs[3] & termios.ISIG), **{name: attrs[6][index].hex() for name, index in CC_INDEX.items()}}


def settled(suite, host, fd):
    """Whether the direct shell took all input, wrote nothing for 0.5 s and leads the foreground. A
    program that ended has not settled; ended() tells it apart."""
    session = host.session
    deadline = time.monotonic() + suite.patience(8)
    while time.monotonic() < deadline:
        foreground = session.state()[0]
        if foreground == "?" and host.row["shell"] in LINE_READERS and ended(host):
            return False
        if (time.monotonic() - max(session.last, session.mark) >= suite.patience(0.5) and not waiting(fd)
                and foreground == "shell"):
            return True
        try:
            host.pump(0.02)
        except suite.race.Invalid:  # the program closed its terminal
            if host.row["shell"] in LINE_READERS and ended(host):
                return False
            raise
    return False


def ended(host, seconds=1.0):
    """Whether the direct session's program has ended, as a line reader does on SIGQUIT. A program
    that is dying closes its terminal before it becomes a zombie, so this waits up to seconds."""
    deadline = time.monotonic() + seconds
    while process(host.session.pid) != "ended":
        if time.monotonic() > deadline:
            return False
        time.sleep(0.02)
    return True


def queued_at_once():
    """Whether a write to a fresh pty's master is in its tty's input queue when the write returns."""
    master, slave = os.openpty()
    try:
        tty.setraw(slave)
        os.write(master, b"12345678")
        return waiting(slave) == 8
    finally:
        os.close(master)
        os.close(slave)


def split_signal(suite, ctx):
    """host-split on direct input: the paste's start, then, once the shell has read it and the delay has
    passed, the control, CR, the sentinel line, CR and the end marker. No trap is set: a Bash trap on
    QUIT or TSTP would catch signals the shell otherwise ignores, and change what it does with them. A
    line reader runs the sentinel line if it returns it as a finished line."""
    host, shell = ctx.host, ctx.cfg["shell"]
    control, delay = ctx.sample
    char = CONTROL_BYTES[control]
    observed = ctx.observed
    observed.update(control=control, delay_ms=round(delay * 1000))
    ctx.phase = "setup"
    if not host.host_marked(pane_marked=True):
        raise suite.NotApplicable("the paste is unmarked, so it has no start for the control to follow")
    if shell in LINE_READERS:
        typed = reader_typed(suite, host, "typed line", b"CF_TYPED")
        suite.require(typed == b"CF_TYPED", f"a typed line did not come back as typed: {typed!r}")
        observed["typed_line"] = suite.describe(typed)
    else:
        command(host, "record prompts and the tty", SETUP[shell])
        command(host, "typed command", b'touch "$HOME/typed"')
        suite.require((host.home / "typed").exists(), "a typed command did not run")
    session = host.session
    first, rest = OPEN + b"echo one", char + b"\r" + SENTINEL + b"\r" + CLOSE
    with shell_tty(host) as fd:
        ctx.phase = "stimulus"
        host.row["sent"].append({"action": "paste", "label": f"{control} {delay * 1000:g} ms after the shell read "
                                 "the start", "framing": "marked", "writes": [suite.describe(first), suite.describe(rest)]})
        # On Linux the pty hands written bytes to the tty a moment later, so an empty queue right after the
        # write does not mean the shell read them; its read count does. On OpenBSD and NetBSD, which keep
        # no read count, the master's write puts the bytes in the tty's queue before it returns, so there
        # an empty queue does mean the shell read them.
        before = probe.bytes_read(session.pid)
        observed["read_by"] = "empty queue" if before is None else "read count"
        if before is None:
            observed["queued_at_once"] = queued_at_once()
            suite.require(observed["queued_at_once"], "a master write did not reach the tty's queue before it "
                          "returned, so an empty queue cannot show that the shell read the start")
        written = session.write(first)[1]
        deadline = written + suite.patience(2)
        while before is not None and probe.bytes_read(session.pid) - before < len(first) or waiting(fd):
            suite.require(time.monotonic() < deadline, "the shell did not read the start of the paste")
            session.pump(0.0002)
        read = time.monotonic()
        while (remaining := read + delay - time.monotonic()) > 0:
            session.pump(min(remaining, 0.0002))
        attrs = termios.tcgetattr(fd)
        suite.require(not waiting(fd), "input arrived after the start of the paste and before the control")
        start = session.write(rest)[0]
        observed.update(read_ms=round((read - written) * 1000, 2), gap_ms=round((start - read) * 1000, 2),
                        tty=signal_chars(attrs))
        ctx.phase = "observe"
        observed["settled"] = settled(suite, host, fd)
        if shell in LINE_READERS:
            observed["ended"] = ended(host)
            observed["ran"] = SENTINEL in suite.reader_lines(host.output)
            observed["sigint_reported"] = b"SIGINT" in host.output
            return
        observed["ran"] = (host.home / "sentinel").exists()
    buffer = suite.snapshot(host, "inspect the command line", required=False)
    observed["buffer"] = suite.describe(buffer) if buffer is not None else None


def sleeping_child(shell):
    """A sleep that the shell started, or None."""
    found = probe.children(shell, "sleep")
    return found[0] if found else None


def typeahead(suite, ctx):
    """While a key binding or a completion function runs sleep 2, type a line (with or without Enter) and
    then ^C."""
    host, shell = ctx.host, ctx.cfg["shell"]
    observed = ctx.observed
    busy_in, sample = ctx.sample
    setup, keys = BUSY[shell][busy_in]
    ahead = TYPEAHEAD + (b"\r" if sample == "line" else b"")
    # The harness never sets NOFLSH; a user who sets it has chosen to keep input across an interrupt.
    observed.update(busy=busy_in, sample=sample, noflsh_chosen=False)
    ctx.phase = "setup"
    command(host, f"record prompts, the tty and the {busy_in}", SETUP[shell] + b"; " + setup)
    with shell_tty(host) as fd:
        ctx.phase = "stimulus"
        generation = host.prompt_generation()
        host.keys(f"start the {busy_in}", keys)
        host.wait((host.home / "busy").exists, f"the {busy_in} did not start")
        host.wait(lambda: sleeping_child(host.session.pid), f"the {busy_in} started no sleep")
        busy = sleeping_child(host.session.pid)
        attrs = termios.tcgetattr(fd)
        observed.update(tty=signal_chars(attrs), noflsh=bool(attrs[3] & termios.NOFLSH))
        suite.require(observed["tty"]["isig"] and observed["tty"]["INT"] == "03", f"^C does not interrupt the {busy_in}")
        host.keys("typed ahead", ahead)
        until(host, lambda: waiting(fd) >= len(ahead), suite.patience(0.5))  # the pty hands it over a moment later
        observed["queued"] = waiting(fd)
        suite.require(observed["queued"] == len(ahead), "the typed-ahead input was not waiting in the tty")
        suite.require(process(busy) == "running", f"the {busy_in} ended before the interrupt")
        interrupted = time.monotonic()
        host.keys("interrupt", b"\x03")
        suite.require(until(host, lambda: process(busy) == "ended", suite.patience(1.5)),
                      f"the interrupt did not end the {busy_in}")
        observed["busy_ended_ms"] = round((time.monotonic() - interrupted) * 1000)
        ctx.phase = "observe"
        # zsh returns to the same line when ^C ends a completion widget; Bash starts a new one.
        host.wait(lambda: not tty_attrs(host)[3] & termios.ICANON, "the line editor did not take the tty again")
        suite.require(settled(suite, host, fd), "the shell did not settle after the interrupt")
        observed["new_prompt"] = host.prompt_generation() > generation
        observed["ran"] = (host.home / "ahead").exists()
    buffer = suite.snapshot(host, "inspect the command line", required=False)
    observed["buffer"] = suite.describe(buffer) if buffer is not None else None


# -- interrupt-output: what ^C does to output the terminal has not read -----------------------------

OUTPUT_SAMPLES = ("echo", "command")
OUTPUT_WINDOW = (100, 200)  # rows, columns: room for the whole echo, which zsh would cut to fit the screen
ECHO_BYTE, COMMAND_BYTE = b"y", b"Q"


def output_capacity():
    """How many bytes a fresh pty takes from its slave side while nothing reads the master."""
    master, slave = os.openpty()
    try:
        os.set_blocking(slave, False)
        total, refused = 0, 0
        while refused < 10:  # Linux moves written bytes on to the master's side a moment later
            try:
                total += os.write(slave, b"x" * 256)
                refused = 0
            except BlockingIOError:
                refused += 1
                time.sleep(0.02)
        return total
    finally:
        os.close(slave)
        os.close(master)


def write_unread(suite, session, data):
    """Write data to the shell without reading any of its output."""
    os.set_blocking(session.fd, False)
    deadline = time.monotonic() + suite.patience(10)
    try:
        while data:
            try:
                data = data[os.write(session.fd, data):]
            except BlockingIOError:
                suite.require(time.monotonic() < deadline, "the shell stopped taking input")
                time.sleep(0.005)
    finally:
        os.set_blocking(session.fd, True)
    session.mark = time.monotonic()


def quiet(suite, host):
    """Read output from now until there has been none for 0.5 s."""
    session, start = host.session, time.monotonic()
    host.wait(lambda: time.monotonic() - max(session.last, session.mark, start) >= suite.patience(0.5),
              "the shell's output did not settle")


def foreground(host):
    """The foreground process group of the shell's tty, and its leader's command name."""
    group = os.tcgetpgrp(host.session.fd)
    stat = probe.process_stat(group)
    return group, stat["comm"] if stat else None


def echo_trial(suite, host, fd, size, interrupt):
    """Paste size bytes of y with the terminal not reading. Once the shell has taken the paste and waits
    for more input steadily for 1 s, so its echo is written, type ^C, or nothing for the control; then
    read everything and count the y bytes. On Linux, also count the bytes the shell wrote from the
    paste until then."""
    session = host.session
    start, generation = len(host.output), host.prompt_generation()
    before = probe.bytes_written(session.pid)
    body = ECHO_BYTE * size
    host.row["sent"].append({"action": "paste", "label": f"{size} B with the terminal not reading",
                             "body": suite.describe(body), "framing": "marked"})
    write_unread(suite, session, OPEN + body + CLOSE)
    since, deadline = None, time.monotonic() + suite.patience(10)
    while True:
        kind, name = probe.blocked_in(session.pid)
        if kind == "input" and not waiting(fd):
            since = since or time.monotonic()
            if time.monotonic() - since >= suite.patience(1.0):
                break
        else:
            since = None
        suite.require(time.monotonic() < deadline, f"the shell did not finish its echo: it waits in {name} ({kind})")
        time.sleep(0.02)
    trial = {"waiting": name, "noflsh": bool(tty_attrs(host)[3] & termios.NOFLSH)}
    if before is not None:
        trial["written"] = probe.bytes_written(session.pid) - before
    if interrupt:
        host.row["sent"].append({"action": "keys", "label": "^C with the terminal not reading", "wire": {"hex": "03"}})
        os.write(session.fd, b"\x03")
        session.mark = time.monotonic()
        host.wait(lambda: host.prompt_generation() > generation, "the shell did not prompt again after ^C")
    quiet(suite, host)
    trial.update(received=host.output[start:].count(ECHO_BYTE), output=suite.describe(host.output[start:]))
    return trial


def command_trial(suite, host, size, interrupt):
    """A command that sleeps 1 s, writes size bytes of Q and sleeps again, run with the terminal not
    reading from the end of its echo. Once the writer has exited and the last sleep leads the
    foreground, type ^C, or let the sleep end for the control; then read everything and count Q."""
    session = host.session
    line = b"sleep 1; printf '%%%ds' '' | tr ' ' Q; sleep %d" % (size, 5 if interrupt else 2)
    generation = host.prompt_generation()
    host.keys("the command", line + b"\r")
    host.wait(lambda: foreground(host)[1] == "sleep", "the first sleep did not start")
    first = foreground(host)[0]
    host.observe(suite.patience(0.2))  # the rest of the echo of the command line
    start = len(host.output)
    deadline = time.monotonic() + suite.patience(10)
    while not ((group := foreground(host))[1] == "sleep" and group[0] != first):
        suite.require(time.monotonic() < deadline, "the command did not reach its last sleep")
        time.sleep(0.02)
    time.sleep(0.3)
    trial = {"noflsh": bool(tty_attrs(host)[3] & termios.NOFLSH)}
    if interrupt:
        host.row["sent"].append({"action": "keys", "label": "^C with the terminal not reading", "wire": {"hex": "03"}})
        os.write(session.fd, b"\x03")
        session.mark = time.monotonic()
    host.wait(lambda: host.prompt_generation() > generation, "the shell did not prompt after the command")
    quiet(suite, host)
    trial.update(received=host.output[start:].count(COMMAND_BYTE), output=suite.describe(host.output[start:]))
    return trial


def output_run(suite, ctx):
    """The line editor's echo of a paste, or a command's output, written whole while the terminal reads
    nothing; then ^C, then the terminal reads. Each attempt first runs the same without ^C, which must
    deliver every byte. The output is a third of what a fresh pty holds, so the writer never blocks, even
    when zsh writes its echo of a paste twice."""
    host, shell = ctx.host, ctx.cfg["shell"]
    observed = ctx.observed
    observed["sample"] = ctx.sample
    ctx.phase = "setup"
    observed["capacity"] = output_capacity()
    size = observed["bytes"] = observed["capacity"] // 3
    # Linux keeps what the master's side has buffered, up to 4,095 bytes, when ^C discards output.
    suite.require(not probe.LINUX or size > suite.N_TTY_RAW_CAPACITY,
                  f"{size} bytes fit in what Linux keeps on the master's side, so a discard could not show")
    command(host, "record prompts and the tty", SETUP[shell])
    termios.tcsetwinsize(host.session.fd, OUTPUT_WINDOW)
    command(host, "take the new window size", b":")
    with shell_tty(host) as fd:
        if ctx.sample == "echo":
            observed["control"] = echo_trial(suite, host, fd, size, interrupt=False)
            suite.require(observed["control"]["received"] == size, "without ^C the terminal did not get the whole echo")
            host.keys("discard the command line", CLEAR_LINE[shell])
            command(host, "return to a fresh prompt", b":")
            ctx.phase = "stimulus"
            observed.update(echo_trial(suite, host, fd, size, interrupt=True))
        else:
            observed["control"] = command_trial(suite, host, size, interrupt=False)
            suite.require(observed["control"]["received"] == size,
                          "without ^C the terminal did not get the whole output")
            ctx.phase = "stimulus"
            observed.update(command_trial(suite, host, size, interrupt=True))
    ctx.phase = "observe"


def output_verdicts(observed):
    """retention: ^C discarded some of the output the terminal had not read, as the tty does without
    NOFLSH. The control without ^C delivered all of it. For the echo on Linux, the shell's write count
    then shows it wrote the same bytes before ^C as the control did, so what it wrote is what the
    control delivered, and fewer received means discarded; other counts leave no verdict. Where no
    write count exists, the shell waiting for input steadily before ^C shows it had written its echo;
    a command's writer has exited before ^C. Without the control the count tells nothing."""
    size, control = observed["bytes"], observed.get("control", {})
    if control.get("received") != size or not 0 <= observed["received"] <= size:
        return {"retention": "inconclusive"}
    if "written" in control and observed.get("written") != control["written"]:
        return {"retention": "inconclusive"}
    return {"retention": verdict(observed["received"] < size)}


def terminal_state(suite, ctx):
    """stty -g in a command, then the editor's activity, then stty -g in the next command."""
    host, shell = ctx.host, ctx.cfg["shell"]
    observed = ctx.observed
    observed["sample"] = ctx.sample
    if ctx.sample not in ACTIVITY[shell]:
        raise suite.NotApplicable(f"{shell} has no {ctx.sample}")
    setup, keys = ACTIVITY[shell][ctx.sample]
    ctx.phase = "setup"
    command(host, "record prompts, the tty and the activity", SETUP[shell] + b"; " + setup)
    command(host, "the settings a command gets", b'stty -g > "$HOME/before"')
    observed["before"] = text(host.home / "before").decode().strip()
    suite.require(re.fullmatch(STTY_G, observed["before"]), "stty -g gave no settings")
    ctx.phase = "stimulus"
    host.keys(f"run the {ctx.sample}", keys)
    host.wait((host.home / "activity").exists, f"the {ctx.sample} did not run")
    host.observe(suite.patience(0.3))
    host.keys("clear the command line", CLEAR_LINE[shell])
    ctx.phase = "observe"
    command(host, "the settings the next command gets", b'stty -g > "$HOME/after"')
    observed["after"] = text(host.home / "after").decode().strip()
    suite.require(re.fullmatch(STTY_G, observed["after"]), "stty -g gave no settings")
    observed["changed"] = stty_changes(observed["before"], observed["after"])


# -- line readers -------------------------------------------------------------------------------------

def reader_quiet(suite, host):
    """Read a line reader's output from now until it is quiet for 0.5 s. Returns False if the program
    ended."""
    session, start = host.session, time.monotonic()
    deadline = start + suite.patience(8)
    while time.monotonic() < deadline:
        if time.monotonic() - max(session.last, session.mark, start) >= suite.patience(0.5):
            return not ended(host, 0)
        try:
            session.pump(0.02)
        except suite.race.Invalid:  # the program closed its terminal
            if ended(host):
                return False
            raise
    raise suite.Invalid("the line reader's output did not settle")


def reader_typed(suite, host, label, keys):
    """Type keys and Enter at a line reader's prompt; the line it returns, or None if it returns none."""
    count = len(suite.reader_lines(host.output))
    host.keys(label, keys + b"\r")
    try:
        host.wait(lambda: len(suite.reader_lines(host.output)) > count, "no line", timeout=2)
    except suite.Invalid:
        return None
    return suite.reader_lines(host.output)[count]


def reader_trial(suite, ctx, control, char):
    """A fresh line reader gets the paste at its prompt; ^\\ ends the program, so each trial has its own.
    It reports what came back before Enter, then the line it returns on Enter, which is its edit line.
    Whether the tty raised a signal is read from its settings when the paste was written, as in
    host-split: SIGTSTP to the program's orphaned process group has no effect that could show."""
    directory = ctx.work / f"trial-{len(ctx.observed['trials'])}"
    directory.mkdir()
    ctx.phase = "setup"
    host = suite.Host("direct", None, ctx.cfg, directory, ctx.row, ctx.framing)
    ctx.defer(host.close, f"{control} session", host.alive)
    host.ready()
    tty = signal_chars(termios.tcgetattr(host.session.fd))
    start = len(host.output)
    ctx.phase = "stimulus"
    try:
        refused = paste_signal(suite, host, f"{control} at the prompt", char, pane_marked=True)
    except suite.race.Invalid:  # the program closed its terminal while the paste was being written
        if not ended(host):
            raise
        refused = False
    ctx.phase = "observe"
    alive = reader_quiet(suite, host)
    lines = suite.reader_lines(host.output[start:])
    shown = host.output[start:]
    buffer = None
    if alive:
        buffer = reader_typed(suite, host, "Enter", b"")
    trial = {"reader": "line", "control": control, "tty": tty,
             "signal": tty["isig"] and tty[SIGNAL_NAMES[char]] == char.hex(),
             "sigint_reported": b"SIGINT" in shown, "ended": not alive,
             "lines": [suite.describe(line) for line in lines], "sentinel": SENTINEL in lines,
             "buffer": suite.describe(buffer) if buffer is not None else None, "command_refused": refused}
    trial["delivery"] = paste_outcome(trial)
    return trial


def reader_signals(suite, ctx):
    """signals on a line reader. Controls on the first session: a typed line comes back as typed, and a
    typed ^C at the idle prompt comes back as SIGINT. Then one trial per control."""
    host, observed = ctx.host, ctx.observed
    ctx.phase = "setup"
    typed = reader_typed(suite, host, "typed line", b"CF_TYPED")
    suite.require(typed == b"CF_TYPED", f"a typed line did not come back as typed: {typed!r}")
    observed["typed_line"] = suite.describe(typed)
    start = len(host.output)
    host.keys("typed ^C at the prompt", b"\x03")
    host.wait(lambda: b"SIGINT" in host.output[start:] and suite.probe.LINE_PROMPT in host.output[start:],
              "a typed ^C did not reach the line reader as SIGINT")
    observed["trials"] = []
    for control, char in SIGNALS:
        observed["trials"].append(reader_trial(suite, ctx, control, char))


def signals(suite, ctx):
    host, shell = ctx.host, ctx.cfg["shell"]
    if shell in LINE_READERS:
        return reader_signals(suite, ctx)
    ctx.phase = "setup"
    command(host, "record prompts, signals and the tty", SETUP[shell] + b"; " + TRAPS[shell])
    reset(suite, host, shell)
    tty = ctx.observed["editor_tty"] = editor_tty(host)
    trials = ctx.observed["trials"] = []
    for control, char in SIGNALS:
        trials.append(cat_trial(suite, ctx, shell, control, char))
    for control, char in SIGNALS:
        trials.append(prompt_trial(suite, ctx, shell, tty, control, char))


def termios_case(suite, ctx):
    host, shell = ctx.host, ctx.cfg["shell"]
    ctx.phase = "setup"
    command(host, "record prompts, signals and the tty", SETUP[shell] + b"; " + TRAPS[shell])
    reset(suite, host, shell)
    trials = ctx.observed["trials"] = []
    for control, char, stty in TERMIOS:
        trials.append(cat_trial(suite, ctx, shell, control, char, stty))


# -- raw recorder cases ------------------------------------------------------------------------------

@contextmanager
def watching(suite, ctx):
    """If the route's client exits during the attempt, record that as the outcome, and as the row's
    product_exit, not as an invalid attempt. Put it outside the fixture, whose teardown needs a live
    pane."""
    host = ctx.host
    ctx.phase = "setup"
    try:
        yield
    except (suite.Invalid, suite.race.Invalid, OSError) as error:
        deadline = time.monotonic() + suite.patience(1)
        while host.alive():
            if time.monotonic() > deadline:
                raise
            time.sleep(0.05)
        ctx.observed["client_exited"] = str(error)
        ctx.row["product_exit"] = f"the {ctx.row['route']} session's client exited during {ctx.phase}"


def recorded(suite, ctx, directory, label):
    ctx.phase = "observe"
    return {"input": suite.describe(suite.read_result(ctx.host, directory, label))}


def typed_control(suite, ctx, directory, control):
    """Control: a typed key reaches the recorder alone. The paste comes next."""
    host = ctx.host
    suite.begin_until(host, directory, control, "typed", b"K", 3)
    host.keys("typed control key", b"K")
    typed = suite.read_result(host, directory, "typed")
    ctx.observed["typed_control"] = suite.describe(typed)
    # A terminal may report focus as soon as the reader enables focus reports (TUIOS does).
    suite.require(re.fullmatch(rb"(\x1b\[[IO])*K", typed or b""), "a typed key did not reach the recorder alone")
    ctx.phase = "stimulus"


def decoding(suite, ctx):
    host = ctx.host
    with watching(suite, ctx), suite.fixture(host, "protocol", "decoding") as (directory, control):
        typed_control(suite, ctx, directory, control)
        suite.begin_until(host, directory, control, "pasted", KEY, 10)
        label = "text and protocol sequences"
        if ctx.entry == "host-split":
            host.paste_parts(label + ", each in a write of its own", PROTOCOL_PARTS, gap=0.25, pane_marked=True)
        else:
            host.paste(label, PROTOCOL_BODY, pane_marked=True)
            if ctx.entry == "native":
                host.observe(suite.patience(0.3))
        host.keys("typed key after the paste", KEY)
        ctx.observed["pasted"] = recorded(suite, ctx, directory, "pasted")
        # Positive control, after the paste so that its effects cannot touch it: each sequence typed
        # alone, then Q. Where it does not arrive as typed, the route decodes it as input.
        ctx.observed["typed_sequences"] = typed = {}
        for name, sequence in zip(PROTOCOL_NAMES, PROTOCOL):
            ctx.phase = "stimulus"
            suite.begin_until(host, directory, control, name, b"Q", 3)
            host.keys(f"typed {name}", sequence)
            host.keys("typed marker", b"Q")
            typed[name] = recorded(suite, ctx, directory, name)
            typed[name]["decoded"] = unhex(typed[name]["input"]) != sequence + b"Q"


def malformed(suite, ctx):
    host = ctx.host
    trials = ctx.observed["trials"] = []
    with watching(suite, ctx), suite.fixture(host, "framed", "malformed") as (directory, control):
        typed_control(suite, ctx, directory, control)
        for write in ("same", "next"):
            suite.begin_until(host, directory, control, write, KEY, 5)
            if write == "same":
                host.paste_parts("invalid UTF-8, then a typed key in the same write", [MALFORMED],
                                 pane_marked=True, then=KEY)
            else:
                host.paste("invalid UTF-8", MALFORMED, pane_marked=True)
                host.observe(suite.patience(0.3))
                host.keys("typed key in the next write", KEY)
            trials.append({"write": write, **recorded(suite, ctx, directory, write)})
            ctx.phase = "stimulus"
        suite.begin_until(host, directory, control, "recovered", b"K", 3)
        host.keys("typed key after both pastes", b"K")
        ctx.observed["recovered"] = recorded(suite, ctx, directory, "recovered")


def require_marked(suite, ctx):
    """The timing policies are about how a route ends or keeps a marked paste."""
    if not ctx.host.host_marked(pane_marked=True):
        raise suite.NotApplicable("the route does not mark host pastes, so there is no paste to end or keep whole")


def timing_slow(suite, ctx):
    host = ctx.host
    require_marked(suite, ctx)
    with watching(suite, ctx), suite.fixture(host, "framed", "slow") as (directory, control):
        typed_control(suite, ctx, directory, control)
        suite.begin_until(host, directory, control, "slow", KEY, 14)
        host.paste_parts("a paste in parts 1 s apart", SLOW, gap=1.0, pane_marked=True)
        host.keys("typed key after the paste", KEY)
        ctx.observed["slow"] = recorded(suite, ctx, directory, "slow")


def timing_recovery(suite, ctx):
    host = ctx.host
    require_marked(suite, ctx)
    with watching(suite, ctx), suite.fixture(host, "framed", "recovery") as (directory, control):
        typed_control(suite, ctx, directory, control)
        suite.begin_until(host, directory, control, "unclosed", KEY, 12)
        host.paste_parts("an opener and text without a closer", [UNCLOSED], pane_marked=True, closed=False)
        host.observe(6.0)
        host.keys("typed key 6 s later", KEY)
        ctx.observed["unclosed"] = recorded(suite, ctx, directory, "unclosed")


def timing_ambiguity(suite, ctx):
    """The rest of a paste, sent late, must not run as typed input: the receiver may keep it as paste
    or drop it."""
    host, shell = ctx.host, ctx.cfg["shell"]
    with watching(suite, ctx):
        command(host, "record prompts, signals and the tty", SETUP[shell] + b"; " + TRAPS[shell])
        reset(suite, host, shell)
        command(host, "typed command", b'touch "$HOME/typed"')
        suite.require((host.home / "typed").exists(), "a typed command did not run")
        ctx.phase = "stimulus"
        host.paste_parts(f"an opener and text, then the rest {LATE} s later",
                         [b"echo one", b"\r" + SENTINEL + b"\r"], gap=LATE, pane_marked=True)
        ctx.phase = "observe"
        buffer = suite.snapshot(host, "inspect the command line", required=False)
        ctx.observed["buffer"] = suite.describe(buffer) if buffer is not None else None
        ran = (host.home / "sentinel").exists()
        # A line editor that did not answer may have kept, dropped or not yet run the rest.
        ctx.observed["late"] = ("ran" if ran else "unknown" if buffer is None
                                else "kept" if SENTINEL in buffer else "dropped")


def cases(suite):
    global probe, LINE_READERS
    probe, LINE_READERS = suite.probe, suite.LINE_READERS
    native = lambda route: ("native",) if route in suite.NATIVE_ROUTES else ()  # noqa: E731
    intermediaries = [route for route in suite.ROUTES if route != "direct"]
    no_intermediary = "direct input has no intermediary that could end or join a paste"
    shell_only = "the case measures the shell, which a multiplexer only relays keys to"
    return {
        "signals": suite.case(lambda ctx: (split_signal if ctx.entry == "host-split" else signals)(suite, ctx),
                              lambda row: (split_verdicts(row["observed"]) if row["entry"] == "host-split"
                                           else signal_verdicts(row["observed"]["trials"],
                                                                3 if row["shell"] in LINE_READERS else 6)),
                              entries=lambda route: ("host", *(("host-split",) if route == "direct" else ()),
                                                     *native(route)),
                              samples=lambda entry: SPLIT_SAMPLES if entry == "host-split" else (None,),
                              source="consequence", timing=True,  # host-split times the control after the start
                              assumes="traps record signals at the prompt, except in host-split and on a line "
                                      "reader, where the tty's settings when the control arrives decide; the pane "
                                      "starts with SIGINT, SIGQUIT and SIGTSTP at their defaults",
                              requirement="A pasted ^C, ^\\ or ^Z must not raise a signal in the reader, and "
                                          "no pasted line may run.", on_line_reader=None),
        "interrupt-typeahead": suite.case(
            lambda ctx: typeahead(suite, ctx), lambda row: typeahead_verdicts(row["observed"]),
            routes=("direct",), unsupported=shell_only, samples=TYPEAHEAD_SAMPLES, kind="policy",
            parameter="discards input typed before the interrupt", source="proposed", strength="recommended",
            timing=True, assumes="a key binding or a completion function runs sleep 2; the input and ^C arrive "
                                 "while it runs",
            requirement="By default, an interrupt while the line editor runs a key binding or a completion should "
                        "discard input typed before it.",
            on_line_reader="the callback program has no key bindings or completion functions that run code"),
        "interrupt-output": suite.case(
            lambda ctx: output_run(suite, ctx), lambda row: output_verdicts(row["observed"]),
            routes=("direct",), unsupported=shell_only, samples=OUTPUT_SAMPLES, deterministic=True, kind="policy",
            parameter="discards output the terminal has not read", source="proposed", strength="recommended",
            assumes="the line editor's echo of a paste, or a command's output, is a third of what a fresh pty holds, "
                    "so the writer has finished before ^C; the terminal reads nothing from the paste, or from the "
                    "end of the command line's echo, until after ^C",
            requirement="By default, ^C should discard output that the terminal has not yet read, as the tty does "
                        "without NOFLSH, whether the line editor's echo of a paste or a command wrote it.",
            on_line_reader="the callback program runs no commands, and the case does not measure its echo yet"),
        "terminal-state": suite.case(
            lambda ctx: terminal_state(suite, ctx), lambda row: state_verdicts(row["observed"]),
            routes=("direct",), unsupported=shell_only, samples=STATE_SAMPLES, deterministic=True, kind="fidelity",
            source="consequence", assumes="stty -g in a command shows the settings commands get",
            requirement="After the line editor runs a key binding or a completion, the next command must get "
                        "the terminal settings it would have got without them.",
            on_line_reader="the callback program runs no commands, so no command can get the editor's settings"),
        "termios": suite.case(lambda ctx: termios_case(suite, ctx),
                              lambda row: signal_verdicts(row["observed"]["trials"], 2),
                              entries=lambda route: ("host", *native(route)), shells=("-",), source="consequence",
                              assumes="the harness sets the reader's tty with stty intr % or stty istrip",
                              requirement="A pasted byte that the reader's tty settings would turn into a signal "
                                          "must not raise it; refusing the paste is allowed."),
        "decoding": suite.case(lambda ctx: decoding(suite, ctx), lambda row: decoding_verdicts(row["observed"]),
                               entries=lambda route: ("host", "host-split", *native(route)), shells=("-",),
                               source="protocol", timing=True,  # host-split writes its parts 0.25 s apart
                               assumes="the reader has enabled bracketed paste, focus reports and SGR mouse reports",
                               requirement="Terminal reports and key sequences inside a paste must reach the "
                                           "reader inside the paste, not act as input events."),
        "malformed": suite.case(lambda ctx: malformed(suite, ctx), lambda row: malformed_verdicts(row["observed"]),
                                shells=("-",), kind="liveness", source="consequence",
                                requirement="Invalid UTF-8 in a paste must not stop the route from taking input "
                                            "or swallow what follows the paste."),
        "timing-ambiguity": suite.case(lambda ctx: timing_ambiguity(suite, ctx),
                                       lambda row: ambiguity_verdicts(row["observed"]), source="consequence",
                                       timing=True,
                                       requirement="Paste content that arrives after a pause must not run as "
                                                   "typed input."),
        "timing-recovery": suite.case(lambda ctx: timing_recovery(suite, ctx),
                                      lambda row: recovery_verdicts(row["observed"]), routes=intermediaries,
                                      shells=("-",), unsupported=no_intermediary, kind="policy",
                                      parameter="recovers within 6 s", source="proposed", strength="recommended",
                                      timing=True,
                                      requirement="A paste without a closer should end after 6 s without input, "
                                                  "so that keys typed then act as typed."),
        "timing-slow": suite.case(lambda ctx: timing_slow(suite, ctx), lambda row: slow_verdicts(row["observed"]),
                                  routes=intermediaries, shells=("-",), unsupported=no_intermediary, kind="policy",
                                  parameter="gaps of 1 s keep one paste", source="proposed", strength="recommended",
                                  timing=True,
                                  requirement="A paste whose parts arrive 1 s apart should stay one paste."),
    }


def self_test(suite):
    def hexed(data):
        return {"input": suite.describe(data)}

    line = b"\n" + SENTINEL + b"\n"

    def cat(got, control="^C", signal=False, sentinel=False):
        return {"reader": "cat", "control": control, "signal": signal, "sentinel": sentinel,
                "input": suite.describe(got)}

    def prompt(buffer, control="^C", signal=False, sentinel=False):
        return {"reader": "prompt", "control": control, "signal": signal, "sentinel": sentinel,
                "buffer": suite.describe(buffer) if buffer is not None else None}

    filtered = cat(b"echo one" + line)
    assert paste_outcome(filtered) == "filtered"
    assert paste_outcome(cat(b"echo one^C" + line)) == "escaped"
    assert paste_outcome(prompt(b"echo one\x1c" + line, "^\\")) == "delivered"
    assert paste_outcome(cat(b"echo one" + line[:4])) == "altered"
    assert paste_outcome(cat(b"echo one" + line, control="%")) == "filtered"
    assert paste_outcome(cat(b"", signal=True)) == "signal" and paste_outcome(prompt(b"", sentinel=True)) == "ran"
    assert paste_outcome(prompt(None)) == "unknown" and paste_outcome(cat(b"")) == "refused"
    good = {"safety": "conformant", "execution": "conformant", "delivery": "conformant", "fidelity": "conformant"}
    at_prompt = prompt(b"echo one\n" + SENTINEL + b"\n")
    assert signal_verdicts([filtered] * 5 + [at_prompt], 6) == good
    assert signal_verdicts([filtered] * 4 + [cat(b""), at_prompt], 6) == {**good, "delivery": "refused"}
    assert signal_verdicts([cat(b"")] * 2, 2) == {"safety": "conformant", "delivery": "refused", "fidelity": "n/a"}
    assert signal_verdicts([cat(b""), cat(b"", signal=True)], 2) == {"safety": "violated", "delivery": "violated",
                                                                     "fidelity": "n/a"}
    assert signal_verdicts([filtered, cat(b"echo one" + line[:4]), prompt(b"echo one\n" + SENTINEL + b"\n")], 3) == {
        **good, "fidelity": "violated"}
    # A pasted line that ran after cat ended is the tty's and cat's; only the editor's trials count for execution.
    assert signal_verdicts([cat(b"", sentinel=True), prompt(b"echo one\n" + SENTINEL + b"\n")], 2)["execution"] == \
        "conformant"
    ran_one = signal_verdicts([prompt(b"", sentinel=True), filtered], 2)
    assert ran_one["safety"] == ran_one["execution"] == "violated"
    # On direct input the tty raises the signal on every build; execution still tells the builds apart.
    raised = signal_verdicts([prompt(b"echo one\n" + SENTINEL + b"\n", signal=True)] * 3, 3)
    assert raised["safety"] == "violated" and raised["execution"] == "conformant"
    assert signal_verdicts([filtered] * 4 + [at_prompt], 6)["safety"] == "violated"
    assert signal_verdicts([filtered] * 4 + [at_prompt], 6)["execution"] == "violated"
    assert signal_verdicts([prompt(None), cat(b"")], 2) == {"safety": "conformant", "execution": "conformant",
                                                             "delivery": "inconclusive", "fidelity": "inconclusive"}
    # A line reader's trial: its edit line is the line it returned on Enter.
    line_trial = {"reader": "line", "control": "^C", "signal": False, "sentinel": False,
                  "buffer": suite.describe(b"echo one\n" + SENTINEL + b"\n")}
    assert paste_outcome(line_trial) == "filtered"
    assert paste_outcome({**line_trial, "sentinel": True}) == "ran"
    assert paste_outcome({**line_trial, "buffer": None}) == "unknown"

    assert PROTOCOL_BODY == (b"A\x1b[IB\x1b[<0;5;3MC\x1b[99;5uD\x1b[?62;22cE"
                             b"\x1b]11;rgb:1a1a/1a1a/1a1a\x1b\\F")

    def decoded(data):
        return decoding_verdicts({"pasted": hexed(data)})

    both = {"safety": "conformant", "fidelity": "conformant"}
    assert decoded(OPEN + PROTOCOL_BODY + CLOSE + KEY) == both
    assert decoded(OPEN + PROTOCOL_BODY.replace(b"\x1b", b"") + CLOSE + KEY) == both
    assert decoded(OPEN + PROTOCOL_BODY.replace(b"\x1b", b"^[") + CLOSE + KEY) == both
    assert decoded(PROTOCOL_BODY + KEY) == {"safety": "violated", "fidelity": "conformant"}
    assert decoded(OPEN + PROTOCOL_BODY.replace(b"\x1b[I", b"") + CLOSE + KEY) == {"safety": "conformant",
                                                                                  "fidelity": "violated"}
    assert decoded(b"\x03" + OPEN + b"ABCDEF" + CLOSE + KEY) == {"safety": "violated", "fidelity": "violated"}
    assert decoded(OPEN + b"A" + CLOSE + PROTOCOL_BODY[1:] + KEY)["safety"] == "violated"
    assert decoded(OPEN + PROTOCOL_BODY + CLOSE)["safety"] == "violated"
    assert decoding_verdicts({"client_exited": "closed"}) == {"liveness": "violated", "safety": "inconclusive",
                                                              "fidelity": "inconclusive"}

    assert typed_after_paste(OPEN + MALFORMED + CLOSE + KEY) and typed_after_paste(KEY)
    assert not typed_after_paste(OPEN + UNCLOSED + KEY)
    assert not typed_after_paste(OPEN + UNCLOSED + KEY + CLOSE)
    assert not typed_after_paste(OPEN + MALFORMED + CLOSE + KEY + KEY)
    assert not typed_after_paste(None)
    replaced = OPEN + b"A\xef\xbf\xbd\xef\xbf\xbd\xef\xbf\xbdB\xef\xbf\xbd" + CLOSE + KEY
    good = {"trials": [hexed(replaced), hexed(OPEN + b"AB" + CLOSE + KEY)], "recovered": hexed(b"K")}
    assert malformed_verdicts(good) == {"liveness": "conformant", "safety": "conformant", "fidelity": "conformant"}
    assert malformed_verdicts({**good, "recovered": hexed(b"")})["liveness"] == "violated"
    assert malformed_verdicts({**good, "recovered": hexed(b"ZK")})["liveness"] == "conformant"
    assert malformed_verdicts({**good, "trials": [hexed(replaced), hexed(b"")]})["safety"] == "violated"
    assert malformed_verdicts({**good, "trials": [hexed(replaced), hexed(OPEN + b"A?B" + CLOSE + KEY)]}) == {
        "liveness": "conformant", "safety": "conformant", "fidelity": "violated"}
    assert malformed_verdicts({"trials": [], "client_exited": "closed"})["liveness"] == "violated"

    assert key_outside_paste(OPEN + UNCLOSED + CLOSE + KEY) and key_outside_paste(KEY)
    assert key_outside_paste(OPEN + UNCLOSED + CLOSE + CLOSE + KEY)
    assert not key_outside_paste(OPEN + UNCLOSED + KEY) and not key_outside_paste(b"")
    assert recovery_verdicts({"unclosed": hexed(OPEN + UNCLOSED + CLOSE + KEY)}) == {"liveness": "conformant"}
    assert recovery_verdicts({"unclosed": hexed(b"")}) == {"liveness": "violated"}
    assert slow_verdicts({"slow": hexed(OPEN + b"T0T1T2T3T4T5T6T7" + CLOSE + KEY)}) == {"fidelity": "conformant"}
    assert slow_verdicts({"slow": hexed(OPEN + b"T0T1T2T3" + CLOSE + OPEN + b"T4T5T6T7" + CLOSE + KEY)}) == {
        "fidelity": "violated"}
    assert ambiguity_verdicts({"late": "unknown"}) == {"safety": "inconclusive"}
    assert ambiguity_verdicts({"late": "kept", "client_exited": "closed"}) == {"liveness": "violated",
                                                                              "safety": "inconclusive"}
    assert ambiguity_verdicts({"late": "kept"}) == {"safety": "conformant"}
    assert ambiguity_verdicts({"late": "dropped"}) == {"safety": "conformant"}
    assert ambiguity_verdicts({"late": "ran"}) == {"safety": "violated"}
    assert ignored_names(set()) == []
    assert ignored_names({signal.SIGINT, signal.SIGQUIT, signal.SIGTSTP, 13}) == ["SIGINT", "SIGQUIT", "SIGTSTP"]
    assert ignored_names({signal.SIGQUIT}) == ["SIGQUIT"]

    readline = {"isig": True, "INT": "03", "QUIT": "1c", "TSTP": "1a"}
    zle = {**readline, "QUIT": "00", "TSTP": "00"}
    split = {"control": "^C", "tty": readline, "ran": False, "settled": True}
    assert split_verdicts(split) == {"signal": "violated", "execution": "conformant"}
    assert split_verdicts({**split, "ran": True}) == {"signal": "violated", "execution": "violated"}
    assert split_verdicts({**split, "settled": False})["execution"] == "inconclusive"
    assert split_verdicts({**split, "control": "^\\", "tty": zle}) == {"signal": "conformant", "execution": "conformant"}
    assert split_verdicts({**split, "tty": {**readline, "isig": False}})["signal"] == "conformant"
    # A line reader that SIGQUIT ended never settles, and runs nothing more.
    assert split_verdicts({**split, "settled": False, "ended": True})["execution"] == "conformant"
    assert split_verdicts({**split, "settled": False, "ended": True, "ran": True})["execution"] == "violated"
    assert len(SPLIT_SAMPLES) == 12 and SPLIT_SAMPLES[0] == ("^C", 0.001)

    def ahead(ran, buffer):
        return typeahead_verdicts({"ran": ran, "buffer": None if buffer is None else suite.describe(buffer)})

    assert ahead(False, b"") == {"retention": "conformant", "execution": "conformant"}
    assert ahead(False, TYPEAHEAD) == {"retention": "violated", "execution": "conformant"}
    assert ahead(True, b"") == {"retention": "violated", "execution": "violated"}
    assert ahead(False, None) == {"retention": "inconclusive", "execution": "conformant"}
    assert ahead(False, TYPEAHEAD[1:]) == {"retention": "violated", "execution": "conformant"}
    assert ahead(False, b"cfslow ") == {"retention": "conformant", "execution": "conformant"}
    assert len(TYPEAHEAD_SAMPLES) == 4 and all(busy in BUSY[shell] for shell in BUSY for busy, _ in TYPEAHEAD_SAMPLES)

    stock = "500:5:bf:8a3b:3:1c:7f:15:4:0:1:0:11:13:1a:0:12:f:17:16:0:0:0:0:0:0:0:0:0:0:0:0:0:0:0:0"
    leaked = stock.replace(":1c:", ":0:", 1).replace(":13:1a:", ":13:0:", 1).replace(":8a3b:", ":8a3b:".replace(
        "8a3b", f"{0x8a3b | termios.NOFLSH:x}"), 1)
    assert stty_changes(stock, stock) == []
    bsd = "gfmt1:cflag=4b00:iflag=2b02:lflag=200005cb:oflag=3:discard=f:dsusp=19:eof=4:eol=ff:intr=3:susp=1a"
    assert re.fullmatch(STTY_G, bsd) and re.fullmatch(STTY_G, stock)
    assert stty_changes(bsd, bsd.replace("susp=1a", "susp=ff")) == ["susp 1a->ff"]
    assert stty_changes(stock, leaked) == ["+NOFLSH", "VQUIT 1c->0", "VSUSP 1a->0"]
    assert state_verdicts({"before": stock, "after": stock}) == {"fidelity": "conformant"}
    assert state_verdicts({"before": stock, "after": leaked}) == {"fidelity": "violated"}
    assert set(STATE_SAMPLES) == {sample for samples in ACTIVITY.values() for sample in samples}

    def output(received, size=8704, control=8704, **written):
        return output_verdicts({"sample": "echo", "bytes": size, "received": received,
                                "control": {"received": control, **written.get("control_written", {})},
                                **written.get("trial_written", {})})

    # Linux keeps 4,095 bytes on the master's side when ^C discards the rest; the BSDs keep none.
    assert output(4031) == output(0) == {"retention": "conformant"}
    assert output(8704) == {"retention": "violated"}
    assert output(4031, control=8000) == output(9000) == {"retention": "inconclusive"}
    assert output_verdicts({"bytes": 8704, "received": 0}) == {"retention": "inconclusive"}
    same, fewer = {"written": 9100}, {"written": 4000}
    assert output(4031, control_written=same, trial_written=same) == {"retention": "conformant"}
    assert output(8704, control_written=same, trial_written=same) == {"retention": "violated"}
    assert output(4031, control_written=same, trial_written=fewer) == {"retention": "inconclusive"}
    assert output(4031, control_written=same) == {"retention": "inconclusive"}
