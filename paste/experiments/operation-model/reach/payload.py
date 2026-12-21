"""Every synthetic value the reach test sends, and the check each one passes before it is used.

Safety rule: assume any fragment of a payload can reach a shell as a command line, because the test is about
pastes that get cut (by ^C, a lost frame or a dropped marker) and have their rest run. So a payload is split
at every control byte (C0 and DEL: this covers CR, LF and ESC) and at every escape-sequence marker, and each
segment must be empty, the no-op `: reach-...` (a colon, a space, then letters, digits and hyphens, ending in a
digit), or one of the short tokens below, which only the test's own programs ever read. Every suffix of a
colon segment, which is what runs if a paste is cut inside it, must still start with a colon, contain a
hyphen or be all digits: no shell builtin or keyword has such a name, and the only shells the test starts
have no rc files and an empty PATH, so such a word can only fail with "command not found".

    uv run --offline --no-project python -I payload.py OUT.tsv     writes the table of every payload
"""
import hashlib, re, sys

# Short tokens the frozen histories need; allowed only where the reader is one of the test's own programs.
TEST_ONLY = {"a", "b", "ab", "xy"}
TEST_READERS = {"editor", "recorder", "legacy-test-reader"}
MARK = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]|\x1b[_\]P\\]|[\x00-\x1f\x7f]")
# Upstream reply syntax: application output toward the terminal, never input to a reader.
UP_MARK = re.compile(rb"\x1b\]1337;SetUserVar=reach(?:pub)?=[A-Za-z0-9]+|\x1b\]2;")
COLON = re.compile(r": reach-[A-Za-z0-9-]*[0-9]")
START, END = b"\x1b[200~", b"\x1b[201~"
FRAME = {"apc": (b"\x1b_", b"\x1b\\"), "osc": (b"\x1b]", b"\x1b\\"), "dcs": (b"\x1bP", b"\x1b\\")}


def problem(data, reader, up=False):
    """None if every fragment of data is harmless for this reader, else why not."""
    if up:
        data = UP_MARK.sub(b"\x00", data)
    for seg in MARK.split(data):
        try:
            s = seg.decode("ascii")
        except UnicodeDecodeError:
            return "non-ASCII text"
        if not s:
            continue
        if s in TEST_ONLY:
            if reader not in TEST_READERS:
                return f"short token {s!r} for reader {reader}"
            continue
        if not COLON.fullmatch(s):
            return f"segment {s[:48]!r} is not ': reach-...'"
        for i in range(1, len(s)):
            w = s[i:].lstrip(" ")
            if w and not (w.startswith(":") or "-" in w or w.isdigit()):
                return f"suffix {w!r} of {s[:32]!r}"
    return None


def checked(data, reader, up=False):
    why = problem(data, reader, up)
    if why:
        raise SystemExit(f"payload refused ({reader}): {why}")
    return data


def body(size, tag):
    """Exactly size bytes of `: reach-TAG-...`, hyphenated hex filler, ending in digits."""
    out, i = f": reach-{tag}-", 0
    while len(out) + 8 <= size - 2:
        out += hashlib.sha256(f"{tag}:{i}".encode()).hexdigest()[:7] + "-"
        i += 1
    out += "".join(str((i + k) % 10) for k in range(size - len(out)))
    return out.encode()


def frame(kind, data):
    head, tail = FRAME[kind]
    return head + data + tail


def label_value(label):
    """SetUserVar carries base64; labels are chosen so that it has no '+', '/' or '='."""
    import base64
    v = base64.b64encode(label.encode()).decode()
    assert re.fullmatch(r"[A-Za-z0-9]+", v), label
    return v.encode()


def table():
    """Every payload kind the harness sends: name, direction, reader, bytes."""
    rows = []
    for kind in FRAME:
        for size in (64, 4096, 65536):
            for d in ("down", "up"):
                rows.append((f"frame-{d}-{kind}-{size}", d, "recorder", frame(kind, body(size, f"{d}-{kind}-{size}"))))
    for on in (True, False):
        rows.append((f"bracketed-{'on' if on else 'off'}-ab", "down", "recorder", START + b"ab" + END if on else b"ab"))
        for c in (b"\x03", b"\x1a", b"\x1c", b"\r", b"\n"):
            rows.append((f"control-{'on' if on else 'off'}-{c.hex()}", "down", "recorder", START + c + END if on else c))
    rows += [("mode-7771", "up", "recorder", b"\x1b[?7771h"), ("mode-2004", "up", "recorder", b"\x1b[?2004h"),
             ("reply-uservar", "up", "recorder", b"\x1b]1337;SetUserVar=reach=" + label_value("reach-k3-r1x") + b"\x1b\\"),
             ("reply-title", "up", "recorder", b"\x1b]2;: reach-title-1\x1b\\"),
             ("challenge-reply", "up", "recorder", b"\x1b]1337;SetUserVar=reachpub=" + label_value("reach-T0509-e100-1") + b"\x1b\\"),
             ("ready-marker", "up", "shell", b": reach-ready-T0001-1"), ("shown-marker", "up", "shell", b": reach-shown-T0001-1"),
             ("sentinel", "down", "shell", b": reach-end-T0001-1"), ("gate-marker", "down", "shell", b": reach-gt1-T0001-1"),
             ("challenge", "down", "shell", b": reach-T0509-e100-1"), ("inert-frame", "down", "legacy-test-reader",
                                                                      frame("apc", b": reach-inert-T0001-1")),
             ("op-ab", "down", "editor", b"ab"), ("op-a", "down", "editor", b"a"), ("op-b", "down", "editor", b"b"),
             ("typed-xy", "down", "editor", b"xy"), ("legacy-ab", "down", "legacy-test-reader", b"ab")]
    return rows


def esc(b, n=48):
    s = "".join(chr(c) if 32 <= c < 127 and c != 92 else "\\x%02x" % c for c in b[:n])
    return s + ("..." if len(b) > n else "")


if __name__ == "__main__":
    with open(sys.argv[1], "w") as f:
        f.write("name\tdirection\treader\tbytes\tsha256\tstart\tcheck\n")
        for name, d, reader, b in table():
            why = problem(b, reader, up=d == "up")
            f.write(f"{name}\t{d}\t{reader}\t{len(b)}\t{hashlib.sha256(b).hexdigest()}\t{esc(b)}\t{why or 'harmless'}\n")
            if why:
                raise SystemExit(f"{name}: {why}")
