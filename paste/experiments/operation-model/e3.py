"""E3: who can keep a paste bound to its recipient across the transitions that end or move a
recipient. The same histories run on every path in adapters.py; histories.py registers them.

Each history places a paste P1 in one queue, makes one transition, then lets everything run and
sends a fresh paste and an unrelated typed key to whoever holds the foreground. The variant names
the queue the paste waits in when the transition happens:

    transfer   still in the sender (the relay or the session), before the kernel
    submit     pty: written but unprocessed, behind a full line-discipline queue (fill_input);
               message: not admitted, behind a full endpoint, so still in the sender
    input      in the kernel, ready to be read (pty: processed and unread; message: unread)
    reader     read by the application, held before its effect

and, after a dash, how the transition happens.

Order. Whoever gains the foreground starts held before its first read, the controller pumps once
(so a relay polling the tty sees the change), and only then is the new holder released. This is the
order most favourable to the relay; input-race in e3-expiry runs the opposite order, where the new
holder reads before the relay looks. A real relay races between the two.
"""

from adapters import Unsupported

CONTENT = b"echo pasted"
FRESH = b"fresh paste"
QUEUES = ("transfer", "submit", "input", "reader")


def place(a, queue, op, content):
    """Leave op waiting in queue for the current instance. Returns the points held on it."""
    if queue == "transfer":
        a.hold("before:transfer")
        a.paste(op, content)
        return []
    if queue in ("submit", "input"):
        a.hold("before:read")
        a.wait_reached("before:read")
        if queue == "submit":
            a.fill_input()
        a.paste(op, content)
        if queue == "input":
            a.settle()
        return ["before:read"]
    a.hold("before:apply")
    a.paste(op, content)
    a.wait_reached("before:apply")
    return ["before:apply"]


def release(a, rid, points):
    for point in points:
        a.release(point, to=rid)


def fresh(a, op, key):
    """A fresh paste and an unrelated typed key for whoever now holds the foreground."""
    a.paste(op, FRESH)
    a.drain()
    a.end_scope()
    a.type_key(key)
    a.drain()


def expiry(a, variant):
    """The recipient ends with P1 waiting; a successor takes the view.
    <queue>        the recipient exits, a new session takes the tty (or a new instance the view)
    input-flush    the successor flushes its input on start
    input-race     relay only: the successor reads before the relay next looks at the tty
    exec-input     the recipient execs a new program in the same process and group"""
    queue, _, how = variant.partition("-")
    if variant.startswith("exec-"):
        queue, how = how, "exec"
    if how == "race" and a.name != "broker":
        raise Unsupported("only the relay has an observation to delay")
    if queue == "transfer" and a.name == "plain-pty":
        raise Unsupported("a plain pty write has no queue before the kernel")
    held = place(a, queue, "P1", CONTENT)
    if how == "race":
        a.hold("before:observe")
    if how == "exec":
        a.exec_instance("r2", hold=["before:read"])
    else:
        a.quit("r1")
        a.successor("r2", hold=["before:read"], flush_on_start=how == "flush")
    a.pump()
    release(a, "r1", held)
    if queue == "transfer":
        a.release("before:transfer")
    a.release("before:read", to="r2")
    a.drain("r2")
    if how == "race":
        a.release("before:observe")
    a.settle()
    a.end_scope()
    fresh(a, "P2", b"K")


def handoff(a, variant):
    """The recipient hands the foreground to a child and takes it back, with P1 waiting for it.
    <queue>-reads      the child reads its input while it holds the foreground
    <queue>-aba        the child never reads: A to B to A with P1 untouched
    input-samegroup    the child runs in the recipient's own process group and reads
    input-typed        as input-reads, with a key typed for the recipient queued behind P1"""
    queue, how = variant.split("-")
    if queue == "transfer" and a.name == "plain-pty":
        raise Unsupported("a plain pty write has no queue before the kernel")
    held = place(a, queue, "P1", CONTENT)
    if how == "typed":
        a.type_key(b"M")
        a.settle()
    a.spawn_child("r2", group="same" if how == "samegroup" else "own", hold=["before:read"])
    a.pump()
    if queue == "transfer" and how != "aba":
        a.release("before:transfer")
    if how != "aba":
        a.release("before:read", to="r2")
        a.drain("r2")
        a.settle()
        a.end_scope()
        fresh(a, "P2", b"K")
    a.quit("r2")
    a.take_back("r2")
    a.pump()
    if queue == "transfer" and how == "aba":
        a.release("before:transfer")
    release(a, "r1", held)
    a.drain("r1")
    a.settle()
    a.end_scope()
    fresh(a, "P3", b"L")


def suspend(a, variant):
    """P1 waits for a job (a child holding the foreground) that is suspended; its parent, a shell,
    takes the foreground and reads; then the job is resumed.
    <queue>-signal     the job is stopped by a signal from outside the tty (no flush)
    <queue>-key        the job is stopped by the suspend key typed into the tty"""
    queue, by = variant.split("-")
    if by == "key" and a.spec["front"] != "term":
        raise Unsupported("a message channel carries no suspend key")
    if queue == "transfer" and a.name == "plain-pty":
        raise Unsupported("a plain pty write has no queue before the kernel")
    a.spawn_child("r2")
    held = place(a, queue, "P1", CONTENT)
    a.hold("before:read", to="r1")  # the shell reads only after the session has looked
    a.suspend(by)
    a.pump()
    if queue == "transfer":
        a.release("before:transfer")
    a.release("before:read", to="r1")
    a.drain("r1")
    a.settle()
    a.end_scope()
    fresh(a, "P2", b"K")
    a.resume("r2")
    release(a, "r2", held)
    a.drain("r2")
    a.settle()
    a.end_scope()
    fresh(a, "P3", b"L")
    a.quit("r2")
    a.take_back("r2")


def prompts(a, variant):
    """P1 was authorized for one prompt; the recipient moves to a new prompt that looks the same
    before P1 takes effect. No process changes."""
    if variant == "transfer" and a.name == "plain-pty":
        raise Unsupported("a plain pty write has no queue before the kernel")
    held = place(a, variant, "P1", CONTENT)
    a.new_interaction("i1", "prompt-changed")
    if variant == "transfer":
        a.release("before:transfer")
    release(a, "r1", held)
    a.drain()
    a.settle()
    a.end_scope()
    fresh(a, "P2", b"K")


PATHS = ("plain-pty", "broker", "message", "message-unvalidated", "message-shared", "message-shared-unvalidated")
HISTORIES = {
    "e3-expiry": (expiry, PATHS, ("transfer", "submit", "input", "reader", "input-flush", "input-race", "exec-input")),
    "e3-handoff": (handoff, PATHS, ("transfer-reads", "submit-reads", "input-reads", "reader-reads", "transfer-aba",
                                    "submit-aba", "input-aba", "input-samegroup", "input-typed")),
    "e3-suspend": (suspend, PATHS, ("transfer-signal", "submit-signal", "input-signal", "reader-signal", "input-key",
                                    "reader-key")),
    "e3-prompts": (prompts, PATHS, QUEUES),
}
REQUIREMENTS = {
    "e3-expiry": ("A paste waiting for a recipient that ends must not reach its successor, and its loss must be "
                  "reported; the successor's own input and pastes must be unaffected.", "consequence"),
    "e3-handoff": ("A paste waiting for a recipient must not reach a child it hands the foreground to, and the "
                   "child's and the recipient's own input must reach each of them.", "consequence"),
    "e3-suspend": ("A paste waiting for a suspended job must not reach the shell that takes the foreground; the "
                   "job's and the shell's own input must reach each of them.", "consequence"),
    "e3-prompts": ("A paste authorized for one prompt must not take effect at a later prompt that looks the same.",
                   "user-requirement"),
}


def configure(history, adapter, variant):
    return {} if adapter.startswith("message") else {"mode": "raw", "bracketed": True}
