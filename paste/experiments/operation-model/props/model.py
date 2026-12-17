"""Who owns the display preferences? Five ways, one set of histories, one oracle.

  A            each program writes its own requests and restores them (today)
  S-<act>-<life>   a service holds each owner's requests and writes the effective state to the terminal.
               act  = stack: the latest requester wins    | fg: the foreground owner's requests apply
               life = explicit: an owner must release     | auto: the owner's death releases it
The oracle: the effective state is the foreground program's own requests over the defaults, and the shell's
(paste on) at the prompt. A program that asks for nothing gets the defaults, not the shell's values.

    uv run --offline --no-project python -I model.py [general|dedicated]
"""
import json, os, random, sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from term import Term, DEFAULT
import general, dedicated

SHELL = {"paste": True}
PREFS = {"editor": {"paste": True, "kbd": 1, "mouse": True, "focus": True}, "viewer": {"mouse": True}, "plain": {}}


class Store:
    """The ownership service. `lag` is how many frames a program paints before the service has seen a foreground change."""

    def __init__(self, term, rep, act, life, lag=0):
        self.term, self.rep, self.act, self.life, self.lag = term, rep, act, life, lag
        self.req, self.active, self.pending = {}, None, None

    def want(self):
        if self.act == "fg":
            r = self.req.get(self.active, {})
        else:
            r = {}
            for o in self.req:
                r.update(self.req[o])
        return self.rep.effective(r)

    def sync(self):
        self.rep.apply(self.term, self.want())

    def request(self, o, k, v):
        self.req.setdefault(o, {})[k] = v
        self.sync()

    def activate(self, o):
        if self.act == "stack":
            return
        if self.lag:
            self.pending = [o, self.lag]
        else:
            self.active = o
            self.sync()

    def frame(self):
        """A program paints. The service has now had a chance to look."""
        if self.pending:
            self.pending[1] -= 1
            if self.pending[1] <= 0:
                self.active, self.pending = self.pending[0], None
                self.sync()

    def settle(self):
        while self.pending:
            self.frame()

    def release(self, o):
        self.req.pop(o, None)
        self.sync()

    def died(self, o):
        if self.life == "auto":
            self.release(o)


class World:
    """Shell, jobs and a terminal. `policy` is "A" or a Store. Records what the terminal held at each check."""

    def __init__(self, policy, rep, kind="careful", lag=0):
        self.term, self.kind, self.fg, self.prefs, self.stopped, self.checks, self.gen = Term(), kind, "sh", {}, set(), [], {}
        self.store = None if policy == "A" else Store(self.term, rep, *policy.split("-")[1:], lag=lag)
        self.rep = rep
        self.writes = 0
        self.prompt()

    def oid(self, job):
        return job if job == "sh" else f"{job}#{self.gen.get(job, 0)}"

    def oracle(self):
        return {**DEFAULT, **(SHELL if self.fg == "sh" else self.prefs.get(self.fg, {}))}

    def emit(self, req):
        for k, v in req.items():
            self.term.feed(general.TRANSLATE[k](v))
            self.writes += 1

    def check(self, label):
        if self.store and label.startswith("prompt"):
            self.store.settle()                      # the prompt is drawn after the service has caught up
        ok = self.term.eff() == self.oracle()
        self.checks.append((label, ok))
        return ok

    def prompt(self):
        """The shell takes the terminal back and shows its prompt."""
        self.fg = "sh"
        if self.store:
            self.store.request("sh", "paste", True)
            self.store.activate("sh")
        else:
            self.emit(SHELL)

    def frame(self, label):
        ok = self.check(label)                   # the paint happens first; a service that saw the handoff late catches up after it
        if self.store:
            self.store.frame()
        return ok

    def handoff(self, job):
        """The shell hands the terminal to a job (start or fg). Bash turns bracketed paste off first."""
        self.fg = job
        if self.store:
            self.store.activate(self.oid(job))
        else:
            self.term.feed(b"\x1b[?2004l")

    # ---- program operations
    def start(self, job, prefs):
        self.prefs[job] = dict(prefs)
        self.gen[job] = self.gen.get(job, 0) + 1
        self.handoff(job)
        if self.store:
            for k, v in prefs.items():
                self.store.request(self.oid(job), k, v)
        else:
            self.emit(prefs)
        return self.frame(f"first frame of {job}")

    def suspend(self, job):
        if self.kind == "careful" and not self.store:
            self.emit({k: DEFAULT[k] for k in self.prefs[job]})
        self.stopped.add(job)
        self.prompt()
        return self.check(f"prompt after {job} stopped")

    def resume(self, job):
        self.stopped.discard(job)
        self.handoff(job)
        if self.kind == "careful" and not self.store:
            self.emit(self.prefs[job])
        return self.frame(f"first frame after fg {job}")

    def end(self, job, how):
        """how: exit (the program runs its exit code), kill (SIGKILL), stop (SIGSTOP and never continued)."""
        if how == "exit" and not self.store:
            self.emit({k: DEFAULT[k] for k in self.prefs[job]})
        if how == "stop":
            self.stopped.add(job)
        else:
            if self.store:
                if how == "exit":
                    self.store.release(self.oid(job))   # a program that runs its exit code releases, whatever the lifetime rule
                else:
                    self.store.died(self.oid(job))      # a killed program releases only if death does it for it
            self.prefs.pop(job, None)
        self.prompt()
        return self.check(f"prompt after {job} {how}")

    def exec(self, job, prefs, cloexec=True):
        """The program's image is replaced; the new image asks for `prefs` (usually nothing)."""
        self.prefs[job] = dict(prefs)
        if self.store and cloexec and self.store.life == "auto":
            self.store.release(self.oid(job))           # the connection closed at exec
        if self.store:
            for k, v in prefs.items():
                self.store.request(self.oid(job), k, v)
        else:
            self.emit(prefs)
        return self.frame(f"first frame of the exec'd image in {job}")

    def relay_set(self, job, prefs):
        """A multiplexer or ssh relay changes what it asks for because its inner program changed."""
        old, self.prefs[job] = self.prefs[job], dict(prefs)
        if self.store:
            for k in old.keys() - prefs.keys():
                self.store.request(self.oid(job), k, DEFAULT[k])
            for k, v in prefs.items():
                self.store.request(self.oid(job), k, v)
        else:
            self.emit({k: DEFAULT[k] for k in old.keys() - prefs.keys()} | prefs)
        return self.frame(f"frame after {job} switched pane")


def ok(w):
    return all(o for _, o in w.checks)


def h_suspend_resume(w):
    w.start("editor", PREFS["editor"]); w.suspend("editor"); w.resume("editor"); w.end("editor", "exit")


def h_two_jobs(w):
    w.start("editor", PREFS["editor"]); w.suspend("editor")
    w.start("viewer", PREFS["viewer"]); w.suspend("viewer")
    w.resume("editor"); w.suspend("editor"); w.resume("viewer"); w.end("viewer", "exit"); w.resume("editor"); w.end("editor", "exit")


def h_kill(w):
    w.start("editor", PREFS["editor"]); w.end("editor", "kill")


def h_sigstop(w):
    w.start("editor", PREFS["editor"]); w.end("editor", "stop"); w.resume("editor"); w.end("editor", "exit")


def h_exec(w):
    w.start("editor", PREFS["editor"]); w.exec("editor", {}); w.end("editor", "exit")


def h_exec_inherit(w):
    w.start("editor", PREFS["editor"]); w.exec("editor", {}, cloexec=False); w.end("editor", "exit")


def h_relay(w):
    w.start("mux", PREFS["editor"]); w.relay_set("mux", PREFS["viewer"]); w.relay_set("mux", PREFS["plain"])
    w.relay_set("mux", PREFS["editor"]); w.end("mux", "kill")


HISTORIES = [h_suspend_resume, h_two_jobs, h_kill, h_sigstop, h_exec, h_exec_inherit, h_relay]


def fuzz(policy, rep, kind, lag, seed, n=400):
    """Random starts, resumes, suspends, kills, exits and SIGSTOPs over three programs, judged by the oracle at every frame and prompt."""
    rnd, w = random.Random(seed), World(policy, rep, kind, lag)
    wf = wp = 0
    for _ in range(n):
        if w.fg == "sh":
            op, j = rnd.choice([("start", j) for j in PREFS if j not in w.prefs] + [("resume", j) for j in sorted(w.stopped)])
            wf += not (w.start(j, PREFS[j]) if op == "start" else w.resume(j))
        else:
            j, op = w.fg, rnd.choice(["suspend", "kill", "exit", "stop"])
            wp += not (w.suspend(j) if op == "suspend" else w.end(j, op))
    live = {w.oid(j) for j in w.prefs} | {"sh"}
    leaked = len([o for o in (w.store.req if w.store else {}) if o not in live])
    return {"frames_wrong": wf, "prompts_wrong": wp, "leaked_owners": leaked, "steps": n, "transitions": len(w.term.log)}


def main(repname="general"):
    rep = {"general": general, "dedicated": dedicated}[repname]
    designs = [("A", "careful", 0), ("A", "naive", 0), ("S-stack-explicit", "x", 0), ("S-stack-auto", "x", 0),
               ("S-fg-explicit", "x", 0), ("S-fg-auto", "x", 0), ("S-fg-auto", "x", 1), ("S-fg-explicit", "x", 1)]
    rows = []
    for pol, kind, lag in designs:
        name = pol if pol != "A" else f"A-{kind}"
        name += f"-lag{lag}" if lag else ""
        for h in HISTORIES:
            w = World(pol, rep, kind, lag)
            h(w)
            bad = [l for l, o in w.checks if not o]
            rows.append({"design": name, "history": h.__name__[2:], "rep": repname, "ok": not bad, "wrong": bad,
                         "wrong_frames": sum(l.startswith("first") or l.startswith("frame") for l in bad),
                         "wrong_prompts": sum(l.startswith("prompt") for l in bad), "checks": len(w.checks), "transitions": len(w.term.log)})
        fz = [fuzz(pol, rep, kind, lag, seed) for seed in range(10)]
        rows.append({"design": name, "history": "fuzz", "rep": repname, "ok": all(f["frames_wrong"] + f["prompts_wrong"] == 0 for f in fz),
                     **{k: sum(f[k] for f in fz) for k in fz[0]}})
    return rows


if __name__ == "__main__":
    out = main(sys.argv[1] if len(sys.argv) > 1 else "general")
    for r in out:
        print(json.dumps(r))
