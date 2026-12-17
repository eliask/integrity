"""General representation: a request is a key and a value; one table says how a value becomes terminal state."""
from term import DEFAULT

TRANSLATE = {
    "paste": lambda v: b"\x1b[?2004" + (b"h" if v else b"l"),
    "mouse": lambda v: b"\x1b[?1000" + (b"h" if v else b"l") + b"\x1b[?1006" + (b"h" if v else b"l"),
    "focus": lambda v: b"\x1b[?1004" + (b"h" if v else b"l"),
    "kbd": lambda v: b"\x1b[<99u" + (b"\x1b[>%du" % v if v else b""),
}


def effective(req):
    return {**DEFAULT, **{k: v for k, v in req.items() if k in TRANSLATE}}


def apply(term, want):
    for k, v in want.items():
        if term.eff()[k] != v:
            term.feed(TRANSLATE[k](v))
