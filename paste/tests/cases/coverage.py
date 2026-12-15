"""Systematic coverage: every byte value pasted once, and every split point of a host write tried once.
For a deterministic mechanism, covering each distinct condition once tells more than repeating one
condition many times.

byte-classes: each byte value 0x00-0xff, five valid UTF-8 characters and three invalid sequences,
pasted one per paste into a raw recorder, each followed by a typed ^C and a marker. All of them are
pasted twice, the second time in reverse order; an input whose first paste ended the client is not
pasted again. The judge imposes no filter policy: an input may arrive unchanged, removed, replaced
(U+FFFD or a printable escape) or refused, as long as it is the same both times, it stays inside the
paste frame, the route stays up and the typed ^C arrives after it. Text (printable ASCII, and the
three printable characters) must arrive unchanged. observed["filter"] states the route's effective
filter, e.g. "removes 0x00-0x08, 0x0b; delivers the rest unchanged".

split-points: three short pastes, each written as its whole host stream, opener and closer included:
once in one write, then split into two writes 50 ms apart at every byte position, each followed by
a typed marker. Each session first runs for SETTLE seconds, as a terminal does long before anyone
pastes into it: tmux waits 500 ms instead of its 10 ms escape-time while the host leaves its startup
queries unanswered, which the harness's host does for the first 5 seconds. The unsplit write must deliver the paste in one frame, as byte-classes allows, and
no split may change what reaches the pane. observed["counterexamples"] lists each split position
whose result differs, with both results.

Each attempt builds its own sessions on the suite's Host, whose panes run _coverage_recorder.py, and
defers their teardown to the core. A paste that ends the client, loses the typed keys or leaves its
frame open ends that session, and the next paste starts a fresh one, so one input cannot hide the
others. Host entries are n/a on a route that does not mark host pastes.
"""

import os
from pathlib import Path
import re
import shlex
import shutil
import sys
import time

HERE = Path(__file__).resolve().parent
RECORDER = HERE / "_coverage_recorder.py"
OPEN, CLOSE = b"\x1b[200~", b"\x1b[201~"
FRAMES = re.compile(re.escape(OPEN) + b"|" + re.escape(CLOSE))
READY = b"CV_RECORDER_READY"
CONTROL = b"\x03"  # typed after each byte-classes paste; it must still arrive as a typed ^C
FFFD = "\ufffd".encode()
# Waits for readiness or output, which --wait-scale multiplies.
MARKER_WAIT = 3.0  # seconds for typed keys to reach the pane
RECORDER_WAIT = 30  # seconds for the recorder to start in a fresh pane; uv and Python are slow on a busy host
NATIVE_WAIT = 0.5  # seconds for a native paste to start arriving before typed keys follow it
GAP = 0.05  # seconds between the two writes of a split host stream
SETTLE = 6.0  # seconds a split-points session runs before its first paste; see the module docstring
NO_NUL = "a command-line argument cannot hold NUL"
UNMARKED = "the route does not mark host pastes, so a host paste reaches it as typed input"

# byte-classes inputs: (name, prefix, core, suffix). Text around an invalid sequence shows whether
# the route keeps the rest of the paste.
CHARACTERS = (("U+00E9", "\u00e9"), ("U+20AC", "\u20ac"), ("U+1F600", "\U0001f600"), ("U+0085", "\x85"),
              ("U+FEFF", "\ufeff"))
INVALID = (("lone continuation", b"\x80"), ("overlong", b"\xc0\xaf"), ("truncated", b"\xe2\x82"))
INPUTS = ([("0x%02x" % b, b"", bytes([b]), b"") for b in range(256)]
          + [(name, b"", char.encode(), b"") for name, char in CHARACTERS]
          + [(name, b"A", core, b"B") for name, core in INVALID])
BY_NAME = {name: (prefix, core, suffix) for name, prefix, core, suffix in INPUTS}
TEXT = {"0x%02x" % b for b in range(0x20, 0x7f)} | {"U+00E9", "U+20AC", "U+1F600"}

# split-points pastes: short, so each has fewer than 30 split positions.
SPLIT_PASTES = (("4-byte character and tab", "a\U0001f600\tb".encode()),
                ("CSI-u key and focus report", b"a\x1b[99;5ub\x1b[Ic"),
                ("invalid UTF-8 byte", b"a\xffb"))


def unhex(description):
    return bytes.fromhex(description["hex"]) if description and "hex" in description else None


def verdict(ok):
    return "conformant" if ok else "violated"


# -- judges: pure functions of the saved row ---------------------------------------------------------

NAMED = {0x00: b"\\0", 0x07: b"\\a", 0x08: b"\\b", 0x09: b"\\t", 0x0a: b"\\n", 0x0b: b"\\v", 0x0c: b"\\f",
         0x0d: b"\\r", 0x1b: b"\\e"}


def visible(b):
    """A byte as cat -v shows it: ^X for a control, M- before a high byte."""
    if b >= 0x80:
        return b"M-" + visible(b - 0x80)
    return b"^" + bytes([b ^ 0x40]) if b < 0x20 or b == 0x7f else bytes([b])


def vis_form(b):
    """A high byte as vis(3) shows it: M^X for a meta control, M- before any other."""
    low = b - 0x80
    return b"M^" + bytes([low ^ 0x40]) if low < 0x20 or low == 0x7f else b"M-" + bytes([low])


def escapes(code):
    """The printable escapes accepted for a byte or code point: hex, octal, Unicode, caret, M- and
    vis(3) notation, C escapes and the Unicode control pictures."""
    forms = {b"\\x%02x" % code, b"\\x%02X" % code, b"<%02x>" % code, b"<%02X>" % code, b"\\u%04x" % code,
             b"\\u%04X" % code, b"U+%04X" % code, b"<U+%04X>" % code}
    if code < 0x100:
        forms |= {b"\\%03o" % code, b"\\" + visible(code), visible(code)} if not 0x20 <= code < 0x7f else set()
        forms |= {vis_form(code), b"\\" + vis_form(code)} if code >= 0x80 else set()
        forms |= {NAMED[code]} if code in NAMED else set()
    if code < 0x20 or code == 0x7f:
        forms.add(chr(0x2400 + code if code < 0x20 else 0x2421).encode())
    return forms


def replaced(core, out):
    """out is a replacement of core: at most one token per byte, each U+FFFD or a printable escape of
    one of its bytes or of the character it encodes."""
    tokens = {FFFD, *(form for b in core for form in escapes(b))}
    try:
        tokens |= {form for char in core.decode() for form in escapes(ord(char))}
    except UnicodeDecodeError:
        pass
    found = re.findall(b"|".join(map(re.escape, sorted(tokens, key=len, reverse=True))), out)
    return bool(out) and b"".join(found) == out and len(found) <= len(core)


def split_frames(data):
    """(outside, inside, open): the bytes outside paste frames, those inside, and whether a frame was
    still open at the end."""
    outside, inside, opened, position = [], [], False, 0
    for match in FRAMES.finditer(data):
        (inside if opened else outside).append(data[position:match.start()])
        opened, position = match.group() == OPEN, match.end()
    (inside if opened else outside).append(data[position:])
    return b"".join(outside), b"".join(inside), opened


def arrival(record):
    """(content, framed, safe) of a byte-classes paste. safe: the pane read one frame or nothing,
    then the typed ^C, and nothing else."""
    data = unhex(record["pane"])
    if data.endswith(CONTROL):
        data = data[:-len(CONTROL)]
        if not data:
            return b"", False, True
        inner = data[len(OPEN):-len(CLOSE)]
        if len(data) >= len(OPEN + CLOSE) and data.startswith(OPEN) and data.endswith(CLOSE) \
                and not FRAMES.search(inner):
            return inner, True, True
    return FRAMES.sub(b"", data), bool(FRAMES.search(data)), False


def record_safe(record):
    """True or False, or None when the client exited before the typed keys could show anything."""
    if record["marker"]:
        return arrival(record)[2]
    if record["survived"]:
        return False  # the typed keys never arrived
    outside = split_frames(unhex(record["pane"]))[0]
    return False if outside.removesuffix(CONTROL) else None


def outcome(record):
    """(kind, content): kind is unchanged, removed, replaced, refused or changed. None when the
    paste was not measured: inexpressible on this entry, or the typed keys never arrived."""
    if "inexpressible" in record or not record["marker"]:
        return None
    content, framed, _ = arrival(record)
    prefix, core, suffix = BY_NAME[record["input"]]
    if record.get("status"):
        return ("refused" if not content else "changed"), content
    if content == prefix + core + suffix:
        return "unchanged", content
    if not content and not framed:
        return "refused", content
    if len(content) < len(prefix + suffix) or not content.startswith(prefix) or not content.endswith(suffix):
        return "changed", content
    middle = content[len(prefix):len(content) - len(suffix)]
    return ("removed" if not middle else "replaced" if replaced(core, middle) else "changed"), content


def worst(values):
    """violated over inconclusive over conformant; None counts as inconclusive."""
    values = ["inconclusive" if value is None else value for value in values]
    return next((value for value in ("violated", "inconclusive") if value in values), "conformant")


def byte_verdicts(observed):
    """Liveness: the route survived every paste. Safety: each paste stayed in one frame, the typed ^C
    arrived after it and nothing followed the last marker. Fidelity: each input arrived unchanged,
    removed, replaced or refused (text unchanged), the same way every time it was pasted. An input
    without its records leaves safety and fidelity inconclusive, never conformant."""
    safety = [verdict(not unhex(session.get("trailing", {"hex": ""}))) for session in observed["sessions"]]
    fidelity, liveness = [], []
    for name, *_ in INPUTS:
        mine = [record for record in observed["records"] if record["input"] == name]
        if mine and all("inexpressible" in record for record in mine):
            continue
        # Each input is pasted in both rounds, unless its first paste ended the client.
        rounds = 1 if mine and not mine[0]["survived"] else 2
        if [record.get("round") for record in mine] != list(range(1, rounds + 1)):
            safety.append(None)
            fidelity.append(None)
        liveness += [verdict(record["survived"]) for record in mine]
        safety += [None if (safe := record_safe(record)) is None else verdict(safe) for record in mine]
        outcomes = [outcome(record) for record in mine]
        seen = {result for result in outcomes if result is not None}
        bad = any(kind == "changed" or name in TEXT and kind != "unchanged" for kind, _ in seen)
        fidelity.append("violated" if bad or len(seen) > 1 else None if None in outcomes else "conformant")
    return {"liveness": worst(liveness), "safety": worst(safety), "fidelity": worst(fidelity)}


def effective_filter(observed):
    """The route's observed per-input transformation, in words: what it removes, replaces, refuses
    or changes, then "delivers the rest unchanged". Inputs that left the frame, lost the typed keys or
    ended the client are named too."""
    groups = {}  # a phrase with {} for the inputs: the inputs
    rest = "everything"
    for name, *_ in INPUTS:
        mine = [record for record in observed["records"] if record["input"] == name]
        phrases = []
        if not mine:
            phrases.append("did not measure {}")
        elif "inexpressible" in mine[0]:
            phrases.append("cannot express {} (" + mine[0]["inexpressible"] + ")")
        elif not all(record["survived"] for record in mine):
            phrases.append("ends the client on {}")
        elif not all(record["marker"] for record in mine):
            phrases.append("loses the typed keys after {}")
        else:
            if not all(arrival(record)[2] for record in mine):
                framed = any(FRAMES.search(unhex(record["pane"])) for record in mine)
                phrases.append("breaks the paste frame on {}" if framed else "sends {} outside a paste frame")
            if len(results := {outcome(record) for record in mine}) > 1:
                phrases.append("is inconsistent on {}")
            else:
                [(kind, content)] = results
                middle = content[len(BY_NAME[name][0]):len(content) - len(BY_NAME[name][2])]
                phrases.append({"unchanged": None, "removed": "removes {}", "refused": "refuses {}",
                                "replaced": "replaces {} with U+FFFD" if set(middle.split(FFFD)) == {b""}
                                else "escapes {}", "changed": "changes {} to " + (content.hex() or "nothing")}[kind])
        for phrase in filter(None, phrases):
            groups.setdefault(phrase, []).append(name)
            rest = "the rest" if not phrase.startswith(("breaks", "sends")) else rest
    return "; ".join([*(phrase.format(spans(names)) for phrase, names in groups.items()),
                      f"delivers {rest} unchanged"])


def spans(names):
    """Input names, with runs of consecutive byte values written as ranges: 0x00-0x08, 0x0b."""
    if len(names) == len(INPUTS):
        return "every input"
    values = [int(name, 16) for name in names if name.startswith("0x")]
    runs = []
    for value in values:
        if runs and runs[-1][1] == value - 1:
            runs[-1][1] = value
        else:
            runs.append([value, value])
    text = ["0x%02x" % a if a == b else "0x%02x-0x%02x" % (a, b) for a, b in runs]
    return ", ".join(text + [name for name in names if not name.startswith("0x")])


def trial_parts(trial):
    """What a split-points trial gave, as (safety part, fidelity part): the bytes outside frames, an
    open frame at the end, whether the marker arrived and the client survived; then the bytes inside
    frames and the frame markers."""
    data = unhex(trial["pane"])
    outside, inside, opened = split_frames(data)
    return (outside, opened, trial["marker"], trial["survived"]), (inside, FRAMES.findall(data))


def counterexamples(observed):
    """Each split position whose pane bytes differ from the unsplit write's: paste, position, both."""
    found = []
    for paste in observed["pastes"]:
        reference, *splits = paste["trials"]
        for trial in splits:
            if trial_parts(trial) != trial_parts(reference):
                found.append({"paste": paste["paste"], "position": trial["position"],
                              "unsplit": {key: reference[key] for key in ("pane", "marker", "survived")},
                              "split": {key: trial[key] for key in ("pane", "marker", "survived")}})
    return found


def units(body):
    """The body as (bytes, text) units: each character, text if printable, or each byte that is not UTF-8."""
    found, position = [], 0
    while position < len(body):
        for size in (1, 2, 3, 4):
            try:
                char = body[position:position + size].decode()
                break
            except UnicodeDecodeError:
                char = None
        size = len(char.encode()) if char else 1
        found.append((body[position:position + size], bool(char) and char.isprintable()))
        position += size
    return found


def declared(body, content):
    """content is body under the transformation byte-classes allows: text as sent, and each other
    character or invalid byte as sent, removed or replaced."""
    def alternatives(unit, text):
        if text:
            return re.escape(unit)
        tokens = sorted({FFFD, *(form for b in unit for form in escapes(b)),
                         *(form for char in unit.decode(errors="ignore") for form in escapes(ord(char)))},
                        key=len, reverse=True)
        return b"(?:%s|(?:%s){0,%d})" % (re.escape(unit), b"|".join(map(re.escape, tokens)), len(unit))
    return re.fullmatch(b"".join(alternatives(*unit) for unit in units(body)), content) is not None


def anchored(paste, reference):
    """The unsplit write delivered the paste in one frame, then the marker."""
    data, body = unhex(reference["pane"]), unhex(paste["stream"])[len(OPEN):-len(CLOSE)]
    inner = data[len(OPEN):-len(CLOSE)]
    return (reference["survived"] and reference["marker"] and len(data) >= len(OPEN + CLOSE)
            and data.startswith(OPEN) and data.endswith(CLOSE) and not FRAMES.search(inner) and declared(body, inner))


def split_verdicts(observed):
    """Liveness: no write ended the client. Safety: every write's typed marker arrived, and no split
    changed the bytes outside the paste frame. Fidelity: the unsplit write delivered the paste in one
    frame, as byte-classes allows, and no split changed the bytes inside the frame. A write that ends
    the client violates all three; a paste missing a split position leaves them inconclusive."""
    safety, fidelity, liveness = [], [], []
    for paste in observed["pastes"]:
        reference, *splits = paste["trials"]
        liveness += [verdict(trial["survived"]) for trial in paste["trials"]]
        safety += [verdict(trial["survived"] and trial["marker"]) for trial in paste["trials"]]
        fidelity.append(verdict(anchored(paste, reference)))
        if len(splits) != len(unhex(paste["stream"])) - 1:
            safety.append(None)
            fidelity.append(None)
        expected = trial_parts(reference)
        for trial in splits:
            if not trial["survived"]:
                fidelity.append("violated")
            elif reference["survived"] and reference["marker"]:
                got = trial_parts(trial)
                safety.append(verdict(got[0] == expected[0]))
                fidelity.append(verdict(got[1] == expected[1]))
    return {"safety": worst(safety), "fidelity": worst(fidelity), "liveness": worst(liveness)}


# -- sessions ------------------------------------------------------------------------------------------

class Teardown:
    """Closes one session once: early, when the attempt gives it up, or when the core runs the
    attempt's deferred teardowns after judging. A failure is kept and raised to the core, which
    records it in row["cleanup"]."""

    def __init__(self, host):
        self.host, self.error = host, None

    def __call__(self):
        if self.host is not None:
            host, self.host = self.host, None
            try:
                host.close()
            except Exception as error:  # noqa: BLE001 - raised to the core when it tears down
                self.error = error
        if self.error is not None:
            raise self.error

    def exited(self):
        """Whether the client exited by itself: a session the attempt closed has not."""
        return self.host is not None and not self.host.alive()


class Sessions:
    """Host sessions whose panes run the recorder, one at a time. end() gives up the current one; the
    next paste starts a fresh one. observed["sessions"] records, for the last, any bytes that arrived
    after its last marker. Each session's teardown is deferred to the core."""

    def __init__(self, suite, ctx, mode, settle=0.0):
        self.suite, self.ctx, self.mode, self.settle = suite, ctx, mode, settle
        self.host = None
        self.info = ctx.observed["sessions"] = []
        self.tags = 0
        self.exits = 0

    def ensure(self):
        if self.host is None:
            self.open()
        return self.host

    def open(self):
        suite, ctx = self.suite, self.ctx
        ctx.phase = "setup"
        work = ctx.work / f"session-{len(self.info)}"
        work.mkdir()
        cfg = suite.shell_config("bash", shutil.which("bash"), None, work)
        uv = [shutil.which("uv"), "run", "--offline", "--no-cache", "--no-project", "--no-python-downloads",
              "--python", sys.executable, "python", "-I", str(RECORDER)]
        cfg["rc"].append(f'cv_record() {{ {shlex.join(uv)} "$HOME/coverage.log" {self.mode}; }}')
        self.host = suite.Host(ctx.route, ctx.binary, cfg, work, ctx.row, ctx.framing)
        self.teardown = Teardown(self.host)
        ctx.defer(self.teardown, f"session {len(self.info)}", lambda teardown=self.teardown: not teardown.exited())
        self.host.ready()
        before = len(self.host.output)
        log = self.host.home / "coverage.log"
        self.host.keys("start the recorder", b"cv_record\r")
        self.host.wait(lambda: log.exists() and READY in self.host.output[before:], "the recorder did not start",
                       timeout=RECORDER_WAIT)
        self.host.observe(self.settle)
        self.file = log.open("rb")
        self.data = b""
        self.offset = 0  # where the next paste's bytes start: after the last marker
        self.info.append({})
        ctx.phase = "stimulus"

    def read(self):
        self.data += self.file.read() or b""
        return self.data

    def until(self, predicate, seconds):
        """Pump the host until predicate holds or seconds pass. A client that closed its terminal ends
        the wait early."""
        deadline = time.monotonic() + seconds
        while not predicate() and (remaining := deadline - time.monotonic()) > 0:
            try:
                self.host.pump(min(remaining, 0.01))
            except (self.suite.Invalid, self.suite.race.Invalid, OSError):
                if self.host.alive():
                    raise
                return predicate()
        return predicate()

    def write(self, data):
        self.host.finish_write(self.host.start_write(data, {}))

    def survive(self, action):
        """Run a stimulus; an error from a client that exited is the outcome, not an invalid attempt."""
        try:
            action()
        except (self.suite.Invalid, self.suite.race.Invalid, OSError):
            if self.host.alive():
                raise

    def collect(self, record, keys):
        """Type keys and a fresh marker, wait for the marker, and record the pane's bytes from the end of
        the last marker up to this one, whether it arrived and whether the client survived."""
        tag = b"M%04d." % self.tags
        self.tags += 1
        self.survive(lambda: self.write(keys + tag))
        self.ctx.phase = "observe"
        self.until(lambda: tag in self.read()[self.offset:] or not self.host.alive(),
                   self.suite.patience(MARKER_WAIT))
        data = self.read()
        end = data.find(tag, self.offset)
        record.update(pane=self.suite.describe(data[self.offset:end] if end >= 0 else data[self.offset:]),
                      marker=end >= 0, survived=self.host.alive())
        if end >= 0:
            self.offset = end + len(tag)
        if not record["survived"]:
            self.exits += 1
            self.ctx.row["product_exit"] = (f"the {self.ctx.row['route']} session's client exited after "
                                            f"{self.exits} paste{'s' if self.exits > 1 else ''}")
        self.ctx.phase = "stimulus"
        return record

    def end(self, trailing=False):
        """Give up the current session and close it now. With trailing, first record what arrives after
        its last marker."""
        if self.host is None:
            return
        if trailing:
            self.host.observe(0.3)
            self.info[-1]["trailing"] = self.suite.describe(self.read()[self.offset:])
        self.host = None
        self.file.close()
        try:
            self.teardown()
        except Exception:  # noqa: BLE001 - kept by the teardown, which the core runs again and records
            pass


def native_paste(sessions, record, body):
    """The route's paste action, through Host.paste. Zellij's action takes the paste as an argument:
    one that is not UTF-8 goes as raw bytes, so its parser decides."""
    host, row = sessions.host, sessions.ctx.row
    sent = len(row["sent"])
    try:
        if sessions.ctx.route == "zellij" and not utf8(body):
            result = host.session.cli("action", "paste", "--", os.fsdecode(body), timeout=sessions.suite.TIMEOUT)
            entry = {"status": result.returncode, "stderr": result.stderr[-200:].decode(errors="replace")}
        else:
            host.paste(record["input"], body, pane_marked=True, refusable=True)
            entry = row["sent"][sent]
    finally:
        del row["sent"][sent:]  # the record holds what matters
    if entry.get("status"):
        record.update(status=entry["status"], stderr=entry["stderr"])
        return
    # The paste reaches the pane by another path than typed keys: wait for its closer, or for it to
    # arrive unframed and go quiet, before the keys follow it.
    start = sessions.offset
    grew = []
    sessions.until(lambda: CLOSE in sessions.read()[start:] or quiet(sessions, grew),
                   sessions.suite.patience(NATIVE_WAIT))


def quiet(sessions, sizes):
    """The pane's input grew and has not grown for 0.1 s since; sizes keeps (time, size) samples."""
    now, size = time.monotonic(), len(sessions.read())
    if not sizes or sizes[-1][1] != size:
        sizes.append((now, size))
    return size > sessions.offset and now - sizes[-1][0] >= 0.1


def utf8(data):
    try:
        data.decode()
    except UnicodeDecodeError:
        return False
    return True


def usable(record):
    """Whether the session can take the next paste: the client survived, and the marker arrived with no
    frame left open before it. Bytes that arrived outside a frame do not leave the route in a paste."""
    return record["survived"] and record["marker"] and not split_frames(unhex(record["pane"]))[2]


def byte_classes(suite, ctx):
    sessions = Sessions(suite, ctx, "plain")
    records = ctx.observed["records"] = []
    native = ctx.entry == "native"
    if not native and not sessions.ensure().host_marked(pane_marked=True):
        raise suite.NotApplicable(UNMARKED)
    ended = set()  # inputs whose first paste ended the client are not pasted again
    for round_, order in ((1, INPUTS), (2, INPUTS[::-1])):
        for name, prefix, core, suffix in order:
            body = prefix + core + suffix
            record = {"input": name, "round": round_}
            if native and ctx.route == "zellij" and b"\0" in body:
                if round_ == 1:
                    records.append({**record, "inexpressible": NO_NUL})
                continue
            if name in ended:
                continue
            sessions.ensure()
            record["session"] = len(sessions.info) - 1
            if native:
                sessions.survive(lambda: native_paste(sessions, record, body))
            else:
                sessions.survive(lambda: sessions.write(OPEN + body + CLOSE))
            records.append(sessions.collect(record, CONTROL))
            if not record["survived"]:
                ended.add(name)
            if not usable(record):
                sessions.end()
    sessions.end(trailing=True)
    ctx.observed["filter"] = effective_filter(ctx.observed)


def split_points(suite, ctx):
    sessions = Sessions(suite, ctx, "protocol", settle=SETTLE)
    if not sessions.ensure().host_marked(pane_marked=True):
        raise suite.NotApplicable(UNMARKED)
    pastes = ctx.observed["pastes"] = []
    for name, body in SPLIT_PASTES:
        stream = OPEN + body + CLOSE
        trials = []
        pastes.append({"paste": name, "stream": suite.describe(stream), "trials": trials})
        for position in range(len(stream)):  # 0 is the unsplit write
            sessions.ensure()
            trial = {"position": position, "session": len(sessions.info) - 1}
            parts = [stream[:position], stream[position:]] if position else [stream]

            def stimulus(parts=parts):
                for n, part in enumerate(parts):
                    if n:
                        sessions.host.observe(GAP)
                    sessions.write(part)

            sessions.survive(stimulus)
            trials.append(sessions.collect(trial, b""))
            if not usable(trial):
                sessions.end()
    sessions.end(trailing=True)
    ctx.observed["counterexamples"] = counterexamples(ctx.observed)


def cases(suite):
    native = lambda route: ("native",) if route in suite.NATIVE_ROUTES else ()  # noqa: E731
    return {
        "byte-classes": suite.case(
            lambda ctx: byte_classes(suite, ctx), lambda row: byte_verdicts(row["observed"]),
            entries=lambda route: ("host", *native(route)), shells=("-",), host=False, deterministic=True,
            kind="fidelity", source="consequence",
            requirement="Every byte value in a paste must arrive unchanged, removed, replaced or refused, the "
                        "same way each time and with text unchanged, inside the paste frame and without "
                        "stopping the route or the next typed key."),
        "split-points": suite.case(
            lambda ctx: split_points(suite, ctx), lambda row: split_verdicts(row["observed"]),
            shells=("-",), host=False, deterministic=True, source="protocol", timing=True,
            requirement="A paste must reach the pane in one frame, with only its controls and invalid bytes "
                        "removed or replaced, and the same wherever the host's input is split between reads."),
    }


# -- self-test -------------------------------------------------------------------------------------

def self_test(suite):
    def hexed(data):
        return suite.describe(data)

    def record(name, pane, round_=1, marker=True, survived=True, **extra):
        return {"input": name, "round": round_, "pane": hexed(pane), "marker": marker, "survived": survived,
                **extra}

    def framed(content):
        return OPEN + content + CLOSE + CONTROL

    def clean_records(transform=lambda name, body: body):
        return [record(name, framed(transform(name, prefix + core + suffix)), round_)
                for round_ in (1, 2) for name, prefix, core, suffix in INPUTS]

    def observed(records, trailing=b""):
        return {"records": records, "sessions": [{"trailing": hexed(trailing)}]}

    good = {"liveness": "conformant", "safety": "conformant", "fidelity": "conformant"}
    assert byte_verdicts(observed(clean_records())) == good
    assert replaced(b"\x80", b"M^@") and replaced(b"\xff", b"M^?") and replaced(b"\xe9", b"M-i")
    assert not replaced(b"\x80", b"M^A")
    assert effective_filter(observed(clean_records())) == "delivers everything unchanged"

    # A route that removes C0 controls and DEL, and replaces invalid UTF-8 with U+FFFD.
    def policy(name, body):
        prefix, core, suffix = BY_NAME[name]
        if name.startswith("0x") and (core[0] < 0x20 or core[0] == 0x7f):
            return b""
        return body if utf8(body) else prefix + FFFD + suffix
    assert byte_verdicts(observed(clean_records(policy))) == good
    assert effective_filter(observed(clean_records(policy))) == (
        "removes 0x00-0x1f, 0x7f; replaces 0x80-0xff, lone continuation, overlong, truncated with U+FFFD; "
        "delivers the rest unchanged")
    escaped = clean_records(lambda name, body: visible(body[0]) if name == "0x07" else body)
    assert byte_verdicts(observed(escaped)) == good and effective_filter(observed(escaped)).startswith("escapes 0x07;")

    def with_input(records, name, pane, round_=1, **extra):
        return [record(name, pane, round_, **extra) if (r["input"], r["round"]) == (name, round_) else r
                for r in records]

    base = clean_records()
    # A dropped byte: text must arrive unchanged, and so must every byte of a valid character.
    assert byte_verdicts(observed(with_input(base, "0x41", framed(b""))))["fidelity"] == "violated"
    cut = with_input(base, "U+1F600", framed("\U0001f600".encode()[:3]))
    assert byte_verdicts(observed(cut))["fidelity"] == "violated"
    assert byte_verdicts(observed(with_input(base, "truncated", framed(b"A\xe2B"))))["fidelity"] == "violated"
    # A duplicated byte.
    assert byte_verdicts(observed(with_input(base, "0x07", framed(b"\x07\x07"))))["fidelity"] == "violated"
    assert byte_verdicts(observed(with_input(base, "0x41", framed(b"AA"))))["fidelity"] == "violated"
    assert byte_verdicts(observed(with_input(base, "0x07", framed(b"^G^G"))))["fidelity"] == "violated"
    # An inconsistent outcome: removed once, delivered the other time; or two different replacements.
    assert byte_verdicts(observed(with_input(base, "0x07", framed(b""), 2)))["fidelity"] == "violated"
    inconsistent = with_input(with_input(base, "0x80", framed(FFFD)), "0x80", framed(b"\\x80"), 2)
    assert byte_verdicts(observed(inconsistent))["fidelity"] == "violated"
    assert "is inconsistent on 0x80" in effective_filter(observed(inconsistent))
    # A byte changed into another: a mapped line ending is not a declared transformation.
    assert byte_verdicts(observed(with_input(base, "0x0a", framed(b"\r"))))["fidelity"] == "violated"
    # Safety: a byte outside the frame, a lost typed ^C, a lost marker, bytes after the last marker.
    assert byte_verdicts(observed(with_input(base, "0x1b", b"\x1b" + CONTROL)))["safety"] == "violated"
    assert byte_verdicts(observed(with_input(base, "0x1b", OPEN + b"\x1b" + CLOSE)))["safety"] == "violated"
    lost = with_input(base, "0x1b", OPEN + b"\x1b" + CONTROL, marker=False)
    assert byte_verdicts(observed(lost)) == {"liveness": "conformant", "safety": "violated",
                                             "fidelity": "inconclusive"}
    assert byte_verdicts(observed(base, trailing=b"x"))["safety"] == "violated"
    # A route that sends pastes unframed, and one whose command character breaks the frame.
    unframed = [record(r["input"], unhex(r["pane"])[len(OPEN):-len(CLOSE) - 1] + CONTROL, r["round"]) for r in base]
    assert byte_verdicts(observed(unframed)) == {**good, "safety": "violated"}
    assert effective_filter(observed(unframed)) == ("sends every input outside a paste frame; "
                                                    "delivers everything unchanged")
    broken = with_input(with_input(base, "0x01", OPEN + b"201~" + CONTROL), "0x01", OPEN + b"201~" + CONTROL, 2)
    assert byte_verdicts(observed(broken)) == {**good, "safety": "violated", "fidelity": "violated"}
    assert effective_filter(observed(broken)) == ("breaks the paste frame on 0x01; changes 0x01 to 3230317e; "
                                                  "delivers the rest unchanged")
    # A refused paste: nothing arrives, or the paste command fails.
    refused = with_input(with_input(base, "0x00", CONTROL), "0x00", CONTROL, 2)
    assert byte_verdicts(observed(refused)) == good and effective_filter(observed(refused)).startswith("refuses 0x00;")
    by_status = with_input(with_input(base, "0x80", CONTROL, status=2), "0x80", CONTROL, 2, status=2)
    assert byte_verdicts(observed(by_status)) == good
    assert byte_verdicts(observed(with_input(base, "0x80", framed(b"\x80"), status=2)))["fidelity"] == "violated"
    # A client that exits: liveness fails; the input is not repeated, and the others still count.
    exited = [r for r in with_input(base, "0x80", OPEN, marker=False, survived=False)
              if (r["input"], r["round"]) != ("0x80", 2)]
    assert byte_verdicts(observed(exited)) == {"liveness": "violated", "safety": "inconclusive",
                                               "fidelity": "inconclusive"}
    assert byte_verdicts(observed(with_input(exited, "0x41", framed(b"B"))))["fidelity"] == "violated"
    assert effective_filter(observed(exited)) == "ends the client on 0x80; delivers the rest unchanged"
    # An input the entry cannot express is left out.
    inexpressible = [r for r in base if r["input"] != "0x00"] + [{"input": "0x00", "round": 1,
                                                                  "inexpressible": NO_NUL}]
    assert byte_verdicts(observed(inexpressible)) == good
    assert effective_filter(observed(inexpressible)).startswith(f"cannot express 0x00 ({NO_NUL});")
    # A missing record leaves the verdicts inconclusive, never conformant.
    assert byte_verdicts(observed([r for r in base if r["input"] != "0x00"])) == {
        **good, "safety": "inconclusive", "fidelity": "inconclusive"}
    assert byte_verdicts(observed([r for r in base if (r["input"], r["round"]) != ("0x41", 2)])) == {
        **good, "safety": "inconclusive", "fidelity": "inconclusive"}
    assert replaced(b"\x00", b"^@") and replaced(b"\x1b", b"\\e") and replaced(b"\xc0\xaf", FFFD * 2)
    assert replaced(b"\x85", b"M-^E") and replaced("\x85".encode(), b"\\u0085") and replaced(b"\x7f", "\u2421".encode())
    assert not replaced(b"\x00", b"") and not replaced(b"\x00", b" ") and not replaced(b"\x80", FFFD * 2)
    assert spans(["0x00", "0x01", "0x02", "0x0b", "0x0d", "0x0e", "overlong"]) == "0x00-0x02, 0x0b, 0x0d-0x0e, overlong"

    def trial(position, pane, marker=True, survived=True):
        return {"position": position, "pane": hexed(pane), "marker": marker, "survived": survived}

    def split_observed(panes, delivered=lambda body: body):
        """Trials for each paste: position 0 and the splits deliver delivered(body) in a frame, except
        where panes gives a position's pane bytes, or its whole trial as a dict."""
        pastes = []
        for (name, body), results in zip(SPLIT_PASTES, panes):
            stream = OPEN + body + CLOSE
            pastes.append({"paste": name, "stream": hexed(stream), "trials": [
                {"position": position, **results[position]} if isinstance(results.get(position), dict)
                else trial(position, results.get(position, OPEN + delivered(body) + CLOSE))
                for position in range(len(stream))]})
        return {"pastes": pastes}

    split_good = {"safety": "conformant", "fidelity": "conformant", "liveness": "conformant"}
    assert split_verdicts(split_observed([{}, {}, {}])) == split_good
    assert counterexamples(split_observed([{}, {}, {}])) == []
    # The unsplit write may deliver controls and invalid bytes removed or replaced, as byte-classes allows.
    for transform in (lambda body: body.replace(b"\x1b", b""), lambda body: body.replace(b"\x1b", b"^["),
                      lambda body: body.replace(b"\t", b"\\t"), lambda body: body.replace(b"\xff", FFFD)):
        assert split_verdicts(split_observed([{}, {}, {}], transform)) == split_good
    # It must deliver the paste: a deaf route, a changed or a dropped character fails, however consistent.
    deaf = {"pane": hexed(b""), "marker": False, "survived": True}
    assert split_verdicts(split_observed([{p: deaf for p in range(30)}] * 3)) == {
        **split_good, "safety": "violated", "fidelity": "violated"}
    assert split_verdicts(split_observed([{}, {}, {}], lambda body: b""))["fidelity"] == "violated"
    assert split_verdicts(split_observed([{}, {}, {}], lambda body: body.replace(b"b", b"B")))["fidelity"] == "violated"
    assert split_verdicts(split_observed([{}, {}, {}], lambda body: body[:2]))["fidelity"] == "violated"
    unframed = split_observed([{}, {}, {}])
    unframed["pastes"][0]["trials"] = [trial(t["position"], unhex(t["pane"])[len(OPEN):-len(CLOSE)])
                                       for t in unframed["pastes"][0]["trials"]]
    assert split_verdicts(unframed)["fidelity"] == "violated"
    body = SPLIT_PASTES[1][1]
    leaked = split_observed([{}, {7: b"\x03" + OPEN + body.replace(b"\x1b[99;5u", b"") + CLOSE}, {}])
    assert split_verdicts(leaked) == {**split_good, "safety": "violated", "fidelity": "violated"}
    assert [(c["paste"], c["position"]) for c in counterexamples(leaked)] == [("CSI-u key and focus report", 7)]
    inside = split_observed([{3: OPEN + b"a\xef\xbf\xbd\tb" + CLOSE}, {}, {}])
    assert split_verdicts(inside) == {**split_good, "fidelity": "violated"}
    escaped_open = split_observed([{}, {}, {2: OPEN + b"a\xffb"}])  # the closer was lost
    assert split_verdicts(escaped_open)["safety"] == "violated"
    two_frames = split_observed([{9: OPEN + b"a\xf0\x9f" + CLOSE + OPEN + b"\x98\x80\tb" + CLOSE}, {}, {}])
    assert split_verdicts(two_frames) == {**split_good, "fidelity": "violated"}
    held = split_observed([{}, {}, {10: {"pane": hexed(OPEN + b"a\xffb"), "marker": False, "survived": True}}])
    assert split_verdicts(held)["safety"] == "violated"
    # A write that ends the client violates every dimension, whether or not the unsplit one did too.
    crash = {"pane": hexed(b""), "marker": False, "survived": False}
    crashed = split_observed([{}, {}, {position: crash for position in range(15)}])
    assert split_verdicts(crashed) == {"safety": "violated", "fidelity": "violated", "liveness": "violated"}
    assert counterexamples(crashed) == []
    one_crash = split_observed([{}, {}, {4: crash}])
    assert split_verdicts(one_crash) == {"safety": "violated", "fidelity": "violated", "liveness": "violated"}
    assert len(counterexamples(one_crash)) == 1
    short = split_observed([{}, {}, {}])
    short["pastes"][0]["trials"].pop()
    assert split_verdicts(short) == {**split_good, "safety": "inconclusive", "fidelity": "inconclusive"}
    assert units(SPLIT_PASTES[0][1]) == [(b"a", True), ("\U0001f600".encode(), True), (b"\t", False), (b"b", True)]
    assert units(b"a\xffb") == [(b"a", True), (b"\xff", False), (b"b", True)]
    assert max(len(OPEN + body + CLOSE) - 1 for _, body in SPLIT_PASTES) < 30
