"""Dedicated representation: one typed property per kind, each with its own check and its own encoding."""
from term import DEFAULT


class Paste:
    key = "paste"
    check = staticmethod(lambda v: isinstance(v, bool))
    seq = staticmethod(lambda v: b"\x1b[?2004" + (b"h" if v else b"l"))


class Mouse:
    key = "mouse"
    check = staticmethod(lambda v: isinstance(v, bool))
    seq = staticmethod(lambda v: b"\x1b[?1000" + (b"h" if v else b"l") + b"\x1b[?1006" + (b"h" if v else b"l"))


class Focus:
    key = "focus"
    check = staticmethod(lambda v: isinstance(v, bool))
    seq = staticmethod(lambda v: b"\x1b[?1004" + (b"h" if v else b"l"))


class Kbd:
    key = "kbd"
    check = staticmethod(lambda v: isinstance(v, int) and 0 <= v < 32)
    seq = staticmethod(lambda v: b"\x1b[<99u" + (b"\x1b[>%du" % v if v else b""))


PROPS = [Paste, Mouse, Focus, Kbd]


def effective(req):
    by = {p.key: p for p in PROPS}
    for k, v in req.items():
        if k not in by or not by[k].check(v):
            raise ValueError(f"unsupported request {k}={v!r}")
    return {**DEFAULT, **req}


def apply(term, want):
    for p in PROPS:
        if term.eff()[p.key] != want[p.key]:
            term.feed(p.seq(want[p.key]))
