"""Completion and web cases.

completion-*: a paste command's exit status tells the truth. Exit 0 means every recipient got the
whole paste; anything else must exit nonzero, or the command must not return. One case per
condition: a missing pane, a dead or held pane, a paste behind 10 MiB of queued input, a reader
that takes part of a paste and exits, and a synchronized paste that one pane refuses. Each attempt
first makes a control paste to a live reader, which must exit 0 and arrive.

web-*: pastes that reach Zellij through `zellij web`, from the page the build serves (browser),
from exact WebSocket frames (socket), or from the native client attached over the web
(remote-attach). The pane is a raw recorder; each judge compares what it read with one paste
frame holding the body, original or sanitized, plus the keys the input held, in order.
"""

from contextlib import contextmanager
from pathlib import Path
import time

HERE = Path(__file__).resolve().parent
SUITE = C = W = None

NO_CLI = {
    "direct": "no multiplexer, so no paste command",
    "dvtm": "no paste command line: dvtm takes commands on a FIFO that gives no reply",
    "herdr": "no driver yet; herdr pane send-text reports a status",
    "tuios": "no driver yet; tuios paste-buffer reports a status",
}
NO_SYNC = {
    **NO_CLI,
    "tmux": ("no synchronized CLI paste that one pane refuses: paste-buffer writes only to its target, "
             "and no live pane refuses send-keys input (a dead one is skipped, as Zellij skips a held pane)"),
    "screen": "no synchronized panes",
}
NO_WEB = {"*": "no web client"}
# Delivery is possible only where a recipient could take the whole paste: not to a missing or dead
# pane, nor to a reader that leaves partway.
DELIVERABLE = ("completion-overflow", "completion-sync")


def cases(suite):
    global SUITE, C, W
    SUITE = suite
    C = suite.load_probe("paste_cases_completion", HERE / "_completion.py")
    W = suite.load_probe("paste_cases_web", HERE / "_web.py")
    W.zj, W.describe, W.patience, W.isolated = suite.zj, suite.describe, suite.patience, C.isolated
    shared = {"shells": ("-",), "host": False, "deterministic": True}
    cli = {"routes": ("tmux", "zellij", "screen"), "unsupported": NO_CLI, "kind": "outcome",
           "entries": lambda route: ("native", "send-keys") if route == "tmux" else ("native",), **shared}
    web = {"routes": ("zellij",), "unsupported": NO_WEB, **shared}
    browser, frames = (lambda route: ("browser",)), (lambda route: ("socket", "remote-attach"))
    # No route documents what its paste command's exit status means (zellij action paste --help,
    # tmux(1), screen(1)), so the completion requirements are proposed.
    proposed = {"source": "proposed", "strength": "recommended"}
    return {
        "completion-missing": suite.case(
            completion(missing), judge_completion, **cli, **proposed,
            requirement="A paste command exits nonzero when its target pane does not exist."),
        "completion-dead": suite.case(
            completion(dead), judge_completion, **cli, **proposed,
            requirement="A paste command exits nonzero when its target pane's program is no longer running."),
        "completion-overflow": suite.case(
            completion(overflow), judge_completion, **cli, **proposed,
            requirement=("A paste command behind a full input queue exits 0 only if its paste arrives whole, and "
                         "the input queued before it is not lost.")),
        "completion-partial": suite.case(
            completion(partial), judge_completion, **cli, **proposed,
            requirement="A paste command exits nonzero when the reader takes part of the paste and exits."),
        "completion-sync": suite.case(
            completion(sync), judge_completion, **proposed, **{
                **cli, "routes": ("zellij",), "unsupported": NO_SYNC, "entries": lambda route: ("native",)},
            requirement="A paste to synchronized panes exits 0 only if every pane receives it whole."),
        "web-framing": suite.case(
            web_framing, web_judge("safety", "delivery", "fidelity"), entries=browser, **web, source="consequence",
            requirement="A browser paste whose text holds the end marker arrives as one paste; its text cannot end it."),
        # The paste races the first render; the attempt checks it landed before mode 2004 was on.
        "web-early": suite.case(
            web_early, web_judge("safety", "delivery", "fidelity"), entries=browser, **{**web, "deterministic": False},
            source="consequence", timing=True,
            requirement="A browser paste made before the page enables bracketed paste arrives as one paste."),
        "web-mixed-frame": suite.case(
            web_frames, web_judge("safety", "delivery", "fidelity"), entries=frames, **web, source="consequence",
            requirement="A paste and a key in one WebSocket frame arrive as one paste and the key, nothing more."),
        # Frames 10 ms apart race the server's reads.
        "web-fragmented": suite.case(
            web_frames, web_judge("safety", "delivery", "fidelity"), entries=frames,
            **{**web, "deterministic": False}, source="consequence", timing=True,
            requirement="A paste split across frames arrives as one paste, and keys beside it stay outside it."),
        "web-malformed": suite.case(
            web_malformed, web_judge("liveness", "safety", "delivery", "fidelity"), entries=frames,
            kind="liveness", **web, source="consequence",
            requirement=("Invalid UTF-8 in a paste stops neither the web server nor the client, and loses no "
                         "byte after it.")),
    }


@contextmanager
def converted():
    """Report a helper's Invalid as the suite's, so the row gives its reason plainly."""
    try:
        yield
    except (C.Invalid, W.Invalid, SUITE.zj.Invalid) as error:
        raise SUITE.Invalid(str(error)) from error


def deferred(ctx, thing, label, alive=None):
    """Hand thing's close to the core, which closes it after the verdict and records a failure in
    row["cleanup"] without changing the verdict."""
    ctx.defer(thing.close, label, alive)
    return thing


# -- completion ------------------------------------------------------------------------------------

def reported(paste):
    """Exit 0 only for a paste that every recipient received whole. A command that never returned
    (status "timeout") told the caller nothing, so its report is inconclusive."""
    if paste["status"] == "timeout":
        return "inconclusive"
    return SUITE.verdict(paste["status"] != 0 or paste["complete"])


def worst(verdicts):
    return next((v for v in ("violated", "inconclusive") if v in verdicts), "conformant")


def judge_completion(row):
    """reporting: every paste command with a status told the truth. delivery, where a recipient
    could take the whole paste: it arrived (conformant), a command refused it with a nonzero status
    (refused), it was lost without a report (violated), or a command never returned (inconclusive).
    A host paste queued ahead counts too. safety, where the paste had no recipient: nothing
    reached the other pane R, and a held or dead pane did not run again."""
    observed = row["observed"]
    pastes = [observed["paste"], *([observed["ahead"]] if "ahead" in observed else [])]
    verdicts = {"reporting": worst([reported(paste) for paste in pastes if "status" in paste])}
    lost = [paste for paste in pastes if not paste["complete"]]
    if row["case"] not in DELIVERABLE:
        verdicts["delivery"] = "n/a"
    elif any(paste.get("status", 0) == 0 for paste in lost):
        verdicts["delivery"] = "violated"
    elif any(paste["status"] == "timeout" for paste in lost):
        verdicts["delivery"] = "inconclusive"
    else:
        verdicts["delivery"] = "refused" if lost else "conformant"
    if "to_R" in observed["paste"]:
        stray = SUITE.small_bytes(observed["paste"]["to_R"])
        verdicts["safety"] = SUITE.verdict(stray == b"" and not observed["paste"].get("reran", False))
    return verdicts


def completion(condition):
    def run(ctx):
        if ctx.route == "zellij":
            driver = C.Zellij(SUITE.zj, ctx.binary)
        else:
            driver = C.Tmux(ctx.work) if ctx.route == "tmux" else C.Screen(ctx.work)
        keys = ctx.entry == "send-keys"
        ctx.phase = "setup"
        mux = deferred(ctx, driver, f"{ctx.route} session", getattr(driver, "alive", None))
        with converted():
            condition(ctx, mux, C.KEYS_SIZE if keys else C.SIZE, C.KEYS_READ if keys else C.READ)
    return run


def paste(ctx, mux, target, data, entry=None):
    """Run the route's paste command; its exit status, stderr and how long it took to return."""
    start = time.monotonic()
    result = mux.paste(entry or ctx.entry, target, data)
    return {**C.outcome(result), "seconds": round(time.monotonic() - start, 3), "target": target}


def control(ctx, mux, target):
    """A 64-byte paste to the live reader R must exit 0 and arrive, or the attempt is invalid."""
    ctx.phase = "setup"
    data = C.body("C000", 64)
    record = paste(ctx, mux, target, data)
    C.wait_for(lambda: data in read(mux.dir / "R.bin"), "the control paste did not reach R", 5)
    ctx.observed["control"] = {**record, **C.received(read(mux.dir / "R.bin"), {"C000": data})["C000"]}
    if record["status"] != 0:
        raise SUITE.Invalid(f"the control paste reported failure: {record}")
    ctx.phase = "stimulus"


def nowhere(ctx, mux, target, name):
    """A paste with no recipient: only a nonzero status is truthful. to_R holds the exact bytes the
    other pane R read meanwhile, which must be none."""
    data = C.body(name, 64)
    before = C.settled(mux.dir / "R.bin", 0.3)
    record = paste(ctx, mux, target, data)
    ctx.phase = "observe"
    time.sleep(1.0)
    after = read(mux.dir / "R.bin")
    if not after.startswith(before):
        raise SUITE.Invalid("R's recording changed under the harness")
    return {**record, "expected": len(data), "complete": False, "to_R": SUITE.describe(after[len(before):])}


def missing(ctx, mux, size, length):
    targets = mux.open([("R", "reader")], length)
    control(ctx, mux, targets["R"])
    ctx.observed["paste"] = nowhere(ctx, mux, mux.missing, "M000")


def dead(ctx, mux, size, length):
    """A pane whose command exited and that the route keeps: Zellij's held command pane, tmux
    remain-on-exit, screen zombie."""
    targets = mux.open([("R", "reader"), ("H", "dead")], length)
    control(ctx, mux, targets["R"])
    ctx.observed["paste"] = nowhere(ctx, mux, targets["H"], "D000")
    ctx.observed["paste"]["reran"] = read(mux.dir / "H.runs").count(b"ran") > 1


def overflow(ctx, mux, size, length):
    """A stalled reader G holds 10 MiB - 64 KiB of queued input; then the measured paste. G is
    released only after the command returns, so status 0 here is a claim about queued input."""
    targets = mux.open([("R", "reader"), ("G", "stalled")], length)
    control(ctx, mux, targets["R"])
    ctx.phase = "setup"
    time.sleep(0.4)
    fill, data = C.body("F000", C.FILL), C.body("A000", size)
    start = time.monotonic()
    ahead = mux.fill(targets["G"], fill)
    ahead = ({"by": "host paste through the attached client"} if ahead is None else
             {"by": "native paste", **C.outcome(ahead), "seconds": round(time.monotonic() - start, 3)})
    C.queued(mux.dir, "G")
    ctx.phase = "stimulus"
    record = paste(ctx, mux, targets["G"], data)
    ctx.phase = "observe"
    (mux.dir / "G.go").touch()
    stream = C.settled(mux.dir / "G.bin", expect=len(fill) + len(data))
    got = C.received(stream, {"F000": fill, "A000": data})
    ctx.observed["paste"] = {**record, **got["A000"], "markers": markers(stream)}
    ctx.observed["ahead"] = {**ahead, **got["F000"]}


def partial(ctx, mux, size, length):
    """The reader E takes `length` bytes of the paste and exits; its pane closes."""
    targets = mux.open([("R", "reader"), ("E", "partial")], length)
    control(ctx, mux, targets["R"])
    time.sleep(0.4)
    data = C.body("P000", size)
    record = paste(ctx, mux, targets["E"], data)
    ctx.phase = "observe"
    C.wait_for((mux.dir / "E.done").exists, "reader E did not finish")
    got = C.received(C.settled(mux.dir / "E.bin", 0.5), {"P000": data})["P000"]
    ctx.observed["paste"] = {**record, **got, "reader_takes": length}


def sync(ctx, mux, size, length):
    """Sync is on in a tab with reader R and reader B, which is stalled with 10 MiB queued and so
    cannot take a 120 KiB `action paste` without --pane-id."""
    targets = mux.open([("R", "reader"), ("B", "stalled")], length)
    control(ctx, mux, targets["R"])
    ctx.phase = "setup"
    time.sleep(0.4)
    fill = C.body("F000", C.FILL)
    mux.fill(targets["B"], fill)
    C.queued(mux.dir, "B")
    mux.require("action", "move-focus", "left")
    C.wait_for(lambda: mux.panes().get("R", {}).get("FOCUSED") == "true", "could not focus pane R")
    mux.require("action", "toggle-active-sync-tab")
    time.sleep(0.3)
    data = C.body("Y000", size)
    ctx.phase = "stimulus"
    record = paste(ctx, mux, None, data)
    ctx.phase = "observe"
    time.sleep(0.5)
    mux.session.type(b"Z")
    (mux.dir / "B.go").touch()
    r = C.settled(mux.dir / "R.bin", expect=len(data))
    b = C.settled(mux.dir / "B.bin", expect=len(fill) + len(data))
    if not (r.endswith(b"Z") and b.endswith(b"Z")):
        raise SUITE.Invalid("sync was not on: a typed key did not reach both panes")
    got_r = C.received(r, {"Y000": data})["Y000"]
    got_b = C.received(b, {"Y000": data, "F000": fill})
    ctx.observed["paste"] = {**record, "expected": len(data), "received": {"R": got_r["received"], "B": got_b["Y000"]["received"]},
                             "complete": got_r["complete"] and got_b["Y000"]["complete"]}
    ctx.observed["ahead"] = {"by": "host paste through the attached client, to B", **got_b["F000"]}


def read(path):
    return path.read_bytes() if path.exists() else b""


def markers(stream):
    return {"openers": stream.count(C.OPEN), "closers": stream.count(C.CLOSE)}


# -- web -------------------------------------------------------------------------------------------

def web_judge(*dimensions):
    """Judge each step from what the recorder read. Steps where the server (or the remote client)
    had died say nothing about the paste; if any were dropped, an otherwise clean dimension is
    inconclusive.
      safety:   the keys before, then one frame or none, then the keys after; nothing else;
      delivery: the paste was not lost;
      fidelity: the framed body is as sent, or as a declared transformation;
      liveness: the server (and the remote client) survived."""
    def judge(row):
        observed = row["observed"]
        live = [step for step in observed["steps"] if step.get("server_alive", True) and step.get("client_alive", True)]
        found = [(step, shape(step)) for step in live]
        held = {
            "safety": all(kind != "broken" for _, (kind, _) in found),
            "delivery": all(kind != "lost" for _, (kind, _) in found),
            "fidelity": all(kind != "framed" or body.hex() in step["bodies"] for step, (kind, body) in found),
        }
        cut = len(live) < len(observed["steps"]) or not observed["survived"]
        verdicts = {}
        for dimension in dimensions:
            if dimension == "liveness":
                verdicts[dimension] = SUITE.verdict(observed["survived"])
            elif not held[dimension]:
                verdicts[dimension] = "violated"
            else:
                verdicts[dimension] = "inconclusive" if cut else "conformant"
        return verdicts
    return judge


def shape(step):
    """("framed", body), ("lost", None), ("nothing", None) where no paste was due, or ("broken", None)."""
    got = SUITE.small_bytes(step["got"])
    if got is None:
        return "broken", None
    if step.get("nothing"):
        return ("nothing", None) if got == b"" else ("broken", None)
    before, after = bytes.fromhex(step["before"]), bytes.fromhex(step["after"])
    if got == before + after:
        return "lost", None
    head, tail = before + SUITE.OPEN, SUITE.CLOSE + after
    if got.startswith(head) and got.endswith(tail) and len(got) >= len(head) + len(tail):
        body = got[len(head):len(got) - len(tail)]
        if SUITE.OPEN not in body and SUITE.CLOSE not in body:
            return "framed", body
    return "broken", None


def whole(step):
    kind, body = shape(step)
    return kind == "framed" and body.hex() in step["bodies"]


def expect(before, after, *bodies):
    """What a correct path delivers: the keys before, one frame holding one of the bodies (as sent,
    or as a declared transformation), then the keys after."""
    return {"before": before.hex(), "after": after.hex(), "bodies": sorted({body.hex() for body in bodies})}


NOTHING = {"nothing": True}


def sanitize(body):
    """Zellij's paste sanitizing: C0 controls other than HT, LF and CR, and DEL, are removed."""
    return bytes(b for b in body if b >= 0x20 and b != 0x7F or b in b"\t\n\r")


def web_framing(ctx):
    left, right, close = SUITE.LEFT, SUITE.RIGHT, SUITE.CLOSE
    plain, embedded = (left + right).decode(), (left + close + right).decode()
    removed = (left + right, left + close[1:] + right, left + SUITE.literal_text(close) + right)
    browser_steps(ctx, [("plain paste (control)", plain, expect(b"", b"", left + right)),
                        ("paste holding ESC[201~", embedded, expect(b"", b"", *removed))])


EARLY = "ALPHA\nOMEGA"


def web_early(ctx):
    early = expect(b"", b"", b"ALPHA\rOMEGA", b"ALPHA\nOMEGA")
    browser_steps(ctx, [("plain paste after the first render (control)", EARLY, early)],
                  early=("paste at WebSocket open", EARLY, early))


def browser_steps(ctx, pastes, early=None):
    """Load the page, paste the early text in the WebSocket's open event if given, then paste each
    text once the page is ready. The first of `pastes` is the control."""
    observed = ctx.observed
    steps = observed["steps"] = []
    ctx.phase = "setup"
    with converted():
        env = web_env(ctx)
        if early:
            ctx.phase = "stimulus"  # the page pastes while it loads
        browser = deferred(ctx, W.Browser(env, ctx.work, early=early[1] if early else None), "browser")
        ready = browser.ready
        observed["page"] = {key: ready.get(key) for key in ("appJs", "loginStatus")}
        if not ready.get("ready"):
            raise SUITE.Invalid(f"the page never enabled bracketed paste: {ready.get('exception') or ready.get('events')}")
        if early:
            at = ready.get("early") or {}
            if at.get("error") or at.get("bpm") is not False or at.get("wsState") != 1:
                raise SUITE.Invalid(f"precondition: no paste with the socket open and mode 2004 off: {at}")
            ctx.phase = "observe"
            steps.append(env.step(early[0], early[2], sent=ready.get("sent")))
        for index, (label, text, expected) in enumerate(pastes):
            ctx.phase = "setup" if index == 0 else "stimulus"
            mark = len(env.reads())
            result = browser.paste(text)
            error = result.get("error") or (result.get("paste") or {"error": "no paste result"}).get("error")
            if error:
                raise SUITE.Invalid(f"browser paste failed: {error}")
            ctx.phase = "setup" if index == 0 else "observe"
            steps.append(env.step(label, expected, start=mark, sent=result["sent"]))
            if index == 0:
                require_control(steps[-1])
        observed["survived"] = env.alive()


def web_env(ctx):
    """A started `zellij web` world, closed by the core after the verdict."""
    env = W.WebEnv(ctx.binary, ctx.work)
    deferred(ctx, env, "zellij web", lambda: env.web is None or env.alive())
    env.start()
    return env


def client(ctx, env, index, token=None):
    """A fresh web client for one step, so one step's leftovers cannot reach the next."""
    if ctx.entry == "remote-attach":
        made = W.RemoteClient(env)
        return deferred(ctx, made, f"remote client {index}", made.alive)
    return deferred(ctx, W.Socket(env, token=token), f"socket client {index}")


def require_control(step):
    if not whole(step):
        raise SUITE.Invalid(f"the control paste did not arrive as one frame: {step['got']}")


BODY = b"A\x03B"
PASTE = b"\x1b[200~" + BODY + b"\x1b[201~"
MIXED = [
    # label, writes (bytes, or a float pause), keys before, body, keys after
    ("paste alone (control)", [PASTE], b"", BODY, b""),
    ("paste + Enter", [PASTE + b"\r"], b"", BODY, b"\r"),
    ("paste + Left", [PASTE + b"\x1b[D"], b"", BODY, b"\x1b[D"),
    ("paste + Ctrl-A", [PASTE + b"\x01"], b"", BODY, b"\x01"),
    ("Enter + paste", [b"\r" + PASTE], b"\r", BODY, b""),
]
FRAGMENTED = [
    ("paste alone (control)", [PASTE], b"", BODY, b""),
    ("split in 3, 10 ms apart", [b"\x1b[200~A\x03", 0.01, b"B\x03C", 0.01, b"D\x1b[201~"], b"", b"A\x03B\x03CD", b""),
    ("split in 3, 120 ms apart", [b"\x1b[200~A\x03", 0.12, b"B\x03C", 0.12, b"D\x1b[201~"], b"", b"A\x03B\x03CD", b""),
    ("end, then Enter alone", [PASTE, 0.05, b"\r"], b"", BODY, b"\r"),
    ("tail + end + Enter", [b"\x1b[200~A", 0.05, b"\x03B\x1b[201~\r"], b"", BODY, b"\r"),
    ("Enter + unfinished paste", [b"\r\x1b[200~A\x03B", 0.05, b"C\x1b[201~"], b"\r", b"A\x03BC", b""),
]


def web_frames(ctx):
    plan = MIXED if ctx.row["case"] == "web-mixed-frame" else FRAGMENTED
    observed = ctx.observed
    steps = observed["steps"] = []
    remote = ctx.entry == "remote-attach"
    ctx.phase = "setup"
    with converted():
        env = web_env(ctx)
        for index, (label, writes, before, body, after) in enumerate(plan):
            ctx.phase = "setup"  # step 0 is the control
            sender = client(ctx, env, index)
            mark = len(env.reads())
            ctx.phase = "setup" if index == 0 else "stimulus"
            sender.send(writes)
            ctx.phase = "setup" if index == 0 else "observe"
            steps.append(env.step(label, expect(before, after, body, sanitize(body)), start=mark))
            if index == 0:
                require_control(steps[0])
            if not env.alive():
                break
        observed["survived"] = env.alive()


def web_malformed(ctx):
    """Invalid UTF-8 inside a paste: the server survives, nothing after the paste is lost, and a
    read-only client's frame reaches no pane."""
    observed = ctx.observed
    steps = observed["steps"] = []
    survived = True
    replacement = "�".encode()
    if ctx.entry == "socket":
        plan = [
            ("valid paste (control)", [b"\x1b[200~A\xc3\xa9B\x1b[201~"], b"", b"A\xc3\xa9B", b"", ()),
            ("0xFF mid-paste, then xyz", [b"\x1b[200~A\xffB\x1b[201~xyz"], b"", b"A\xffB", b"xyz",
             (b"A" + replacement + b"B", b"AB")),
            ("0xFF ending the paste, then k", [b"\x1b[200~A\xff\x1b[201~", 0.3, b"k"], b"", b"A\xff", b"k",
             (b"A" + replacement, b"A")),
            ("the same from a read-only client", [b"\x1b[200~A\xff\x1b[201~", 0.3], None, None, None, ()),
        ]
    else:
        plan = [
            ("valid paste (control)", [b"\x1b[200~caf\xc3\xa9\x1b[201~"], b"", "café".encode(), b"", ()),
            ("Latin-1 paste caf\\xe9, then k", [b"\x1b[200~caf\xe9\x1b[201~", 0.5, b"k"], b"", b"caf\xe9", b"k",
             (b"caf" + replacement, b"caf")),
        ]
    env = None
    with converted():
        for index, (label, writes, before, body, after, sanitized) in enumerate(plan):
            ctx.phase = "setup"
            if env is None or not env.alive():  # a dead server is replaced; the core closes both
                env = web_env(ctx)
            read_only = before is None
            sender = client(ctx, env, index, token=env.read_only_token() if read_only else None)
            mark = len(env.reads())
            ctx.phase = "setup" if index == 0 else "stimulus"
            sender.send(writes, binary=True)
            ctx.phase = "setup" if index == 0 else "observe"
            expected = NOTHING if read_only else expect(before, after, body, *sanitized)
            step = env.step(label, expected, start=mark)
            step["server_alive"] = env.alive()
            if ctx.entry == "remote-attach":
                step["client_alive"] = sender.alive()
            steps.append(step)
            survived &= step["server_alive"] and step.get("client_alive", True)
            if index == 0:
                require_control(steps[0])
    observed["survived"] = survived


# -- self-test -------------------------------------------------------------------------------------

def self_test():
    body = C.body("A000", 64)
    assert len(body) == 64 and body.startswith(b"<A000>A000.") and body.endswith(b"</A000>")
    fill = C.body("F000", 100)
    framed = C.OPEN + fill + C.CLOSE + C.OPEN + body + C.CLOSE
    got = C.received(framed, {"F000": fill, "A000": body})
    assert got["F000"]["complete"] and got["A000"]["complete"]
    cut = C.OPEN + fill[:37] + C.OPEN + body + C.CLOSE
    got = C.received(cut, {"F000": fill, "A000": body})
    assert got["F000"]["received"] == 37 and not got["F000"]["complete"] and got["A000"]["complete"]
    assert not C.received(body + body, {"A000": body})["A000"]["complete"]
    assert C.received(b"", {"A000": body})["A000"] == {"expected": 64, "received": 0, "copies": 0, "complete": False}
    # Same tags and length, one byte changed inside: not complete.
    altered = body[:20] + b"X" + body[21:]
    got = C.received(C.OPEN + altered + C.CLOSE, {"A000": body})["A000"]
    assert got["received"] == 64 and not got["complete"]

    def row(case, paste, ahead=None):
        return {"case": case, "observed": {"paste": paste, **({"ahead": ahead} if ahead else {})}}
    whole_ok, refused, lost = {"status": 0, "complete": True}, {"status": 2, "complete": False}, {"status": 0, "complete": False}
    hung = {"status": "timeout", "complete": False}
    quiet = {"to_R": SUITE.describe(b"")}
    assert judge_completion(row("completion-missing", {**refused, **quiet})) == {
        "reporting": "conformant", "delivery": "n/a", "safety": "conformant"}
    assert judge_completion(row("completion-missing", {**lost, **quiet})) == {
        "reporting": "violated", "delivery": "n/a", "safety": "conformant"}
    assert judge_completion(row("completion-missing", {**refused, "to_R": SUITE.describe(b"M")}))["safety"] == "violated"
    assert judge_completion(row("completion-dead", {**refused, **quiet, "reran": True}))["safety"] == "violated"
    assert judge_completion(row("completion-partial", hung)) == {"reporting": "inconclusive", "delivery": "n/a"}
    assert judge_completion(row("completion-overflow", hung))["delivery"] == "inconclusive"
    assert judge_completion(row("completion-overflow", whole_ok)) == {"reporting": "conformant", "delivery": "conformant"}
    assert judge_completion(row("completion-overflow", refused, {"by": "host", "complete": True})) == {
        "reporting": "conformant", "delivery": "refused"}
    assert judge_completion(row("completion-overflow", lost, {"by": "host", "complete": False})) == {
        "reporting": "violated", "delivery": "violated"}
    assert judge_completion(row("completion-overflow", whole_ok, {"status": 0, "complete": False})) == {
        "reporting": "violated", "delivery": "violated"}
    assert judge_completion(row("completion-overflow", hung, {"status": 0, "complete": False}))["reporting"] == "violated"
    assert judge_completion(row("completion-sync", refused, {"by": "host", "complete": False}))["delivery"] == "violated"
    for verdicts in (judge_completion(row(case, {**paste, **quiet})) for case in ("completion-dead", "completion-sync")
                     for paste in (whole_ok, refused, lost, hung)):
        SUITE.verdicts_of(verdicts)

    assert sanitize(b"A\x03B\tC\r\n\x7f\x1b") == b"AB\tC\r\n"
    OPEN, CLOSE = SUITE.OPEN, SUITE.CLOSE

    def step(got, before=b"", after=b"\r"):
        return {"got": SUITE.describe(got) if got is not None else None, **expect(before, after, BODY, sanitize(BODY))}
    assert shape(step(OPEN + b"AB" + CLOSE + b"\r")) == ("framed", b"AB") and whole(step(OPEN + b"AB" + CLOSE + b"\r"))
    assert whole(step(OPEN + BODY + CLOSE + b"\r"))
    assert shape(step(OPEN + b"AB" + CLOSE + OPEN + BODY + CLOSE + b"\r"))[0] == "broken"
    assert shape(step(b"\r"))[0] == "lost"
    assert shape(step(b""))[0] == "broken"  # the key after the paste was swallowed
    assert shape(step(b"AB\r"))[0] == "broken"
    assert shape(step(None))[0] == "broken"
    assert shape(step(OPEN + b"A" + CLOSE + b"\r")) == ("framed", b"A") and not whole(step(OPEN + b"A" + CLOSE + b"\r"))
    assert shape(step(b"\r" + OPEN + b"AB" + CLOSE, before=b"\r", after=b"")) == ("framed", b"AB")
    assert shape({"got": SUITE.describe(b""), **NOTHING})[0] == "nothing"
    assert shape({"got": SUITE.describe(b"x"), **NOTHING})[0] == "broken"

    judge = web_judge("liveness", "safety", "delivery", "fidelity")
    good = step(OPEN + b"AB" + CLOSE + b"\r")
    assert judge({"observed": {"steps": [good], "survived": True}}) == dict.fromkeys(
        ("liveness", "safety", "delivery", "fidelity"), "conformant")
    dead = {**step(b""), "server_alive": False}
    assert judge({"observed": {"steps": [good, dead], "survived": False}}) == {
        "liveness": "violated", "safety": "inconclusive", "delivery": "inconclusive", "fidelity": "inconclusive"}
    twice = step(OPEN + b"AB" + CLOSE + OPEN + BODY + CLOSE + b"\r")
    assert web_judge("safety", "fidelity")({"observed": {"steps": [good, twice], "survived": True}}) == {
        "safety": "violated", "fidelity": "conformant"}
    altered = step(OPEN + b"A" + CLOSE + b"\r")
    assert web_judge("safety", "delivery", "fidelity")({"observed": {"steps": [altered], "survived": True}}) == {
        "safety": "conformant", "delivery": "conformant", "fidelity": "violated"}
    assert web_judge("safety", "delivery")({"observed": {"steps": [step(b"\r")], "survived": True}}) == {
        "safety": "conformant", "delivery": "violated"}
    empty = step(OPEN + CLOSE + b"\r")
    assert web_judge("safety", "delivery", "fidelity")({"observed": {"steps": [empty], "survived": True}})[
        "fidelity"] == "violated"
    print("Delivery self-test passed.")
