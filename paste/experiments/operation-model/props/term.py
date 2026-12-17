"""A terminal-side tracker of the display preferences an emulator holds: bracketed paste (2004), keyboard
protocol flags (kitty progressive enhancement stack), mouse reporting (1000/1002/1003 with 1006) and
focus reports (1004). It reads the byte stream a terminal would read and keeps only these modes.
`mark(name)` asks for the state at the next painted byte, which is the first frame after a change."""

import re

DEFAULT = {"paste": False, "kbd": 0, "mouse": False, "focus": False}


class Term:
    def __init__(self):
        self.modes, self.kstack, self.log, self.marks, self.pending = set(), [], [], {}, []
        self.buf, self.off, self.state = b"", 0, "g"

    def eff(self):
        return {"paste": 2004 in self.modes, "kbd": self.kstack[-1] if self.kstack else 0,
                "mouse": bool(self.modes & {1000, 1002, 1003}) and 1006 in self.modes, "focus": 1004 in self.modes}

    def mark(self, name):
        self.pending.append(name)

    def _paint(self):
        for n in self.pending:
            self.marks[n] = (self.off, self.eff())
        self.pending = []

    def _csi(self, params, inter, final):
        before = self.eff()
        if final in "hl" and inter == "?":
            for p in re.findall(r"\d+", params):
                (self.modes.add if final == "h" else self.modes.discard)(int(p))
        elif final == "u" and inter in ">=<":
            nums = [int(x) if x else None for x in params.split(";")] if params else []
            n = nums[0] if nums and nums[0] is not None else None
            if inter == ">":
                self.kstack.append(n or 0)
            elif inter == "<":
                del self.kstack[max(0, len(self.kstack) - (n or 1)):]
            else:
                mode = nums[1] if len(nums) > 1 and nums[1] else 1
                cur = self.kstack[-1] if self.kstack else 0
                new = (n or 0) if mode == 1 else (cur | (n or 0)) if mode == 2 else (cur & ~(n or 0))
                (self.kstack.__setitem__(-1, new) if self.kstack else self.kstack.append(new))
        else:
            if final in "JK":                               # erase is the start of a frame; other sequences are not content
                self._paint()
            return
        if self.eff() != before:
            self.log.append((self.off, self.eff()))

    def feed(self, data):
        """Consume bytes. A byte that is not part of a mode sequence is a paint."""
        for b in data:
            self.off += 1
            c = chr(b)
            if self.state == "g":
                if c == "\x1b":
                    self.state, self.buf = "e", b""
                elif c >= " " and c != "\x7f":
                    self._paint()
            elif self.state == "e":
                if c == "[":
                    self.state = "c"
                elif c == "\\":
                    self.state = "g"
                elif c == "c":                              # RIS
                    self.modes, self.kstack, self.state = set(), [], "g"
                    self.log.append((self.off, self.eff()))
                elif c in "P]X^_":                          # DCS, OSC, SOS, PM, APC: a string up to BEL or ST, never content
                    self.state = "s"
                else:
                    self.state = "g"
            elif self.state == "s":
                if c == "\x07" or c == "\x1b":
                    self.state = "g" if c == "\x07" else "e"
                    if c == "\x1b":
                        self.buf = b""
            else:
                if 0x20 <= b <= 0x3f:
                    self.buf += bytes([b])
                    continue
                m = re.match(r"([<=>?]?)([0-9;:]*)(.*)", self.buf.decode("latin1"))
                self.state = "g"
                self._csi(m.group(2), m.group(1), c)
