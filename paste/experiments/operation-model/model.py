"""The instrumented editor and the streaming reader. Pure state: every effect is reported through
emit(ev, **fields) and nothing here touches a file descriptor."""

import hashlib

from observe import describe


class Editor:
    """A line editor whose edits are atomic and undoable, with the undo grouping observable.

    insert() commits one edit as one undo group, so a paste of "ab" is one step and two pastes of
    "a" and "b" are two. apply() is the point of effect: it validates the operation's interaction
    and then inserts, unless validate is False (the control that shows what validation prevents).
    submit() is the irreversible action on the line, and clears the undo history with the line.
    """

    def __init__(self, emit, recipient, interaction="i0", validate=True):
        self.emit, self.recipient, self.interaction, self.validate = emit, recipient, interaction, validate
        self.buffer, self.groups, self.edits = bytearray(), [], 0

    def rules(self, **extra):
        return {"recipient": self.recipient, "interaction": self.interaction, "validate": self.validate, **extra}

    def insert(self, data, *, op=None, key=None):
        self.edits += 1
        group = f"g{self.edits}"
        self.buffer += data
        self.groups.append((group, len(data)))
        self.emit("edit.committed", edit=f"e{self.edits}", group=group, extent=len(data), data=describe(data),
                  interaction=self.interaction, op=op, key=key)
        return group

    def apply(self, op, interaction, data, rules):
        """Apply a paste operation if it still applies. Returns True when it committed."""
        if self.validate and interaction != self.interaction:
            self.emit("op.refused", op=op, reason="interaction-changed", rules=rules)
            return False
        edit = f"e{self.edits + 1}"
        self.insert(data, op=op)
        self.emit("op.applied", op=op, edit=edit, extent=len(data), recipient=self.recipient,
                  interaction=self.interaction, rules=rules)
        return True

    def undo(self):
        if not self.groups:
            self.emit("edit.undone", group=None, extent_removed=0)
            return 0
        group, extent = self.groups.pop()
        del self.buffer[len(self.buffer) - extent:]
        self.emit("edit.undone", group=group, extent_removed=extent)
        return extent

    def submit(self, *, op=None):
        self.emit("line.submitted", text=describe(bytes(self.buffer)), interaction=self.interaction, op=op)
        self.buffer.clear()
        self.groups.clear()

    def abort_line(self):
        extent = len(self.buffer)
        self.buffer.clear()
        self.groups.clear()
        return extent

    def new_interaction(self, name, reason):
        self.interaction = name
        self.buffer.clear()
        self.groups.clear()
        self.emit("interaction.changed", interaction=name, reason=reason, recipient=self.recipient)


class StreamReader:
    """A reader that takes content as a stream and reports its accepted prefix. It accepts at most
    `limit` bytes of an operation and then closes it with reason "limit"; a longer operation is partial."""

    def __init__(self, emit, recipient, limit):
        self.emit, self.recipient, self.limit = emit, recipient, limit
        self.taken = {}

    def offer(self, op, data, *, last=False):
        """Accept as much of data as the limit allows. Returns the number of bytes accepted."""
        have = self.taken.setdefault(op, bytearray())
        room = max(self.limit - len(have), 0)
        accepted = data[:room]
        have += accepted
        self.emit("stream.accepted", op=op, prefix=len(have), recipient=self.recipient)
        if len(accepted) < len(data):
            self.close(op, "limit")
        elif last:
            self.close(op, "complete")
        return len(accepted)

    def close(self, op, reason):
        have = self.taken.setdefault(op, bytearray())
        self.emit("stream.closed", op=op, extent=len(have), reason=reason, recipient=self.recipient,
                  data=describe(bytes(have)), sha256=hashlib.sha256(bytes(have)).hexdigest())
