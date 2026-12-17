"""Build notes_internal/kernel-tty/e4-properties.tsv from the guest runs (real.py rows pulled to a directory),
the model (model.py), the launcher survey (rendezvous.txt) and the E7 inventory.

    uv run --offline --no-project python -I report.py RUNDIR OUT.tsv E7.tsv [GITREV_BEFORE GITREV_AFTER]
"""
import csv, glob, json, os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import model

COLS = ["id", "part", "subject", "design", "history", "program", "checkpoint", "outcome", "detail", "evidence_class", "source"]
DESIGN = {"raw": "application restoration", "ownerd": "observing service (unchanged programs)"}
GUEST = "linux618 guest, kernel 6.18.0, bash 5.x, vim 9.1, tmux, OpenSSH, real.py"


def real_rows(rundir):
    groups = {}
    for f in sorted(glob.glob(os.path.join(rundir, "b*.jsonl"))):
        for line in open(f):
            r = json.loads(line)
            groups.setdefault((r["policy"], r["scenario"], r["prog"], r["checkpoint"]), []).append(r)
    for (policy, scenario, prog, checkpoint), rs in groups.items():
        n, bad = len(rs), [r for r in rs if r["ok"] is not True]
        if scenario in ("rapid", "attribution"):
            cyc = sum(r["cycles"] for r in rs)
            detail = f"{sum(r['wrong_at_prompt'] for r in rs)}/{cyc} wrong at prompt" + (f", {sum(r['wrong_first_paint'] for r in rs)}/{cyc} wrong first paint" if "wrong_first_paint" in rs[0] else "")
            outcome = "ok" if not bad else "wrong"
            part = "real " + scenario
        else:
            invalid = [r for r in rs if r["ok"] is None]
            wrong = [r for r in rs if r["ok"] is False]
            outcome = "ok" if not wrong and not invalid else ("wrong" if wrong and len(wrong) == n else f"wrong {len(wrong)}/{n}")
            props = sorted({p for r in wrong for p in r["wrong"]})
            detail = ",".join(props) + (f"; {len(invalid)} invalid" if invalid else "")
            ub = [r["bytes_until_right"] for r in rs if r.get("bytes_until_right")]
            if ub:
                detail += f" right after {max(ub)} bytes"
            part = "real " + ("first frame" if "first" in checkpoint else "state at prompt")
        yield {"part": part, "design": DESIGN[policy], "history": scenario, "program": prog, "checkpoint": checkpoint, "outcome": outcome,
               "detail": detail + (f" (n={n})" if n > 1 and scenario not in ("rapid", "attribution") else ""), "evidence_class": "measured", "source": GUEST}


def model_rows():
    for rep in ("general", "dedicated"):
        for r in model.main(rep):
            if r["history"] == "fuzz":
                detail = f"{r['steps']} steps: {r['frames_wrong']} wrong first frames, {r['prompts_wrong']} wrong prompts, {r['leaked_owners']} leaked owners, {r['transitions']} state changes"
            else:
                detail = f"{r['wrong_frames']} wrong frames, {r['wrong_prompts']} wrong prompts of {r['checks']} checks"
            yield {"part": "model fuzz" if r["history"] == "fuzz" else "model history", "subject": "model", "design": f"{r['design']} ({rep})", "history": r["history"],
                   "program": "modelled programs", "checkpoint": "", "outcome": "ok" if r["ok"] else "wrong", "detail": detail,
                   "evidence_class": "measured", "source": "props/model.py; programs are modelled, not real"}


def e7_rows(path):
    rows = [r for r in csv.reader(open(path), delimiter="\t")][1:]
    for prop, key in (("bracketed paste", ("2004", "bracketed")), ("focus reports", ("1004", "focus")), ("keyboard protocol", ("kitty", "keyboard"))):
        hit = [r for r in rows if r[3] == "mode tracking" and any(k in r[7].lower() for k in key)]
        comps = sorted({r[0] for r in hit})
        yield {"part": "cost of one more property", "subject": "source", "design": "application restoration", "history": "mode tracking in E7",
               "program": prop, "checkpoint": "", "outcome": f"{len(hit)} rows, {sum(int(r[5]) for r in hit)} lines, {len(comps)} components",
               "detail": ", ".join(comps), "evidence_class": "source-established", "source": "compensation-inventory.tsv, mechanism = mode tracking, description names the property"}


def diff_rows(a, b):
    for f in ("general.py", "dedicated.py", "model.py"):
        out = subprocess.run(["git", "diff", "--numstat", a, b, "--", os.path.join(HERE, f)], capture_output=True, text=True).stdout.split()
        if out:
            yield {"part": "cost of one more property", "subject": "model", "design": {"general.py": "general representation (service)", "dedicated.py": "dedicated representation (service)",
                                                                                       "model.py": "histories and test programs"}[f], "history": "add focus reports as a fourth property",
                   "program": "", "checkpoint": "", "outcome": f"+{out[0]} -{out[1]} lines", "detail": f"{f}, commit {b[:7]} against {a[:7]}",
                   "evidence_class": "measured", "source": "git numstat of the commit that added the property after the first three ran"}


# claims that read across the rows; each names the rows it rests on
CLAIMS = [
    ("restoration", "application restoration", "Restoration by the program itself is correct only where its code runs: suspend and resume of vim and of the careful program, normal quit, tmux (the state is restored after its client is killed, 9/9; the cause is presumably its server writing the cleanup, which was not checked), and 12/12 rapid cycles for vim, less and the careful program.",
     "measured", "real first frame / state at prompt rows, design = application restoration"),
    ("restoration", "application restoration", "It is wrong where the owner's code cannot run or does not exist: SIGKILL, SIGSTOP, ssh client killed, ssh connection dropped (vim leaves mouse and focus reporting on), SIGTERM of vim (mouse left on), exec into a program that asks for nothing, and every program without suspend and resume handlers (the naive program loses bracketed paste at fg, 12/12 cycles; it also leaves all four properties on at the prompt while stopped).",
     "measured", "same rows"),
    ("observing service", "observing service (unchanged programs)", "A service on the output path (where the emulator reads the master) that takes mode requests out of the stream, attributes them to the foreground group at read time and applies the foreground group's requests on a handoff is right at the first painted byte and at the prompt for every restoration failure above except exec and the naive program's paste at fg (next claim), and removes the stale state after SIGKILL, SIGSTOP, SIGTERM and ssh drops.",
     "measured", "real rows, design = observing service"),
    ("observing service", "observing service (unchanged programs)", "Its remaining failures are attribution failures: the foreground group at read time is not always the writer. The shell's own hand-off sequence (bash writes 2004l before it gives the terminal to the job) is attributed to the job, which is consistent with the measured result that a program that sets paste once and never reasserts loses it at every fg (12/12 first paints wrong, 0/12 wrong at the prompt); a program that writes a request and stops itself is misattributed to the shell 30/30 times at read lag 0, 1, 5 and 20 ms; a background job's request lands on the foreground owner.",
     "measured", "real rapid, attribution, bg_write rows"),
    ("self-identifying requests", "observing service with self-identifying requests", "If the program names itself in the request (ESC _ E4 ; pgrp ; sequence ESC \\) and untagged sequences from a tagged group are ignored, attribution is exact: 0/30 wrong at prompt for the stopping program at 0 and 20 ms lag, 0/12 for the naive program, and the shell's unchanged hand-off no longer matters. The change is in the program (one wrapper per request), not in the kernel.",
     "measured", "real rows naive-id, flip-id"),
    ("activation and lifetime", "cooperating service, model", "Among cooperating-client designs only foreground activation with automatic lifetime is correct on all seven histories and on 4,000 random handoffs, stops, kills and exits, except a connection inherited across exec. Stack activation (latest requester wins) is wrong at the prompt after a suspend and keeps the shell's paste on under a program that asks for nothing, whatever the lifetime rule. Explicit lifetime under foreground activation is as correct as automatic but leaks one entry per crashed owner (314 over the fuzz runs) and keeps an exec'd image's requests. Closing the connection at exec (automatic lifetime) removes the exec failure.",
     "measured", "model history and fuzz rows"),
    ("first frame", "cooperating service, model", "A service that learns of the handoff one painted frame late gets its first frames wrong (1,998 in the fuzz runs against 0 with activation before the frame). First-frame correctness needs the service to act before the program's first output, which an output-path service does by reading the foreground group before forwarding the chunk, and a kernel store would do at tcsetpgrp.",
     "measured (model); deduction for the kernel case", "model rows lag1; real first frame rows"),
    ("fourth property", "all", "Adding focus reports after the first three ran: general representation +1 line, dedicated representation +7 lines -1, test programs +1 line; results unchanged. Application restoration needs the property in every program: four emitting sites per program in the model (start, suspend, resume, exit), and E7 counts the existing mode-tracking code per property across components (bracketed paste 25 rows in 16 components, keyboard protocol 18 rows in 11, focus 5 rows in 5). The service's own size is 42 lines (ownership store) plus 58 (output-path observer), once per emulator or multiplexer that hosts it, not per program.",
     "measured (model lines); source-established (E7)", "cost of one more property rows"),
    ("representation", "dedicated vs general", "No history distinguished the dedicated from the general representation: identical results on every row. What differs is the amount of code per added property in the service and, for a kernel store, what must be fixed in an interface once it ships (one operation per property against one operation and a key registry); that last point is not measured.",
     "measured (equal results); deduction (interface cost)", "model history rows, both representations"),
    ("finding the service", "userspace service named by an environment variable", "An inherited name finds the service from a direct child and setsid only; sudo, env -i, ssh with or without a pty, systemd-run and a private mount namespace lose it (2 of 9 launchers keep it). The terminal descriptor the program already holds is present in all eight launchers that give it a terminal.",
     "measured", "finding the service rows"),
    ("kernel-only", "kernel placement", "Two things only the kernel supplies: the writer's identity for each output chunk (needed only for unchanged programs that write and lose the foreground within the service's read latency; the tagged request removes the need for changed ones), and the tty descriptor as the one name that exists in every launcher (needed only if the cooperating client cannot use an in-band tagged request).",
     "deduction under assumptions", "attribution rows; finding the service rows"),
    ("kernel-only", "kernel placement", "A kernel property store does not give unchanged programs correct ownership: their requests are in-band escape sequences and the kernel would have to parse them. Every emulator and multiplexer still has to read the effective state and apply it.",
     "deduction under assumptions", "terminal requests are in-band in every measured program"),
    ("unnecessary if", "kernel store", "A kernel property store is unnecessary if an output-path service with tagged requests from cooperating programs and a hand-off fix in the three shells (readline, zsh, fish) gives correct first frames through multiplexer and ssh routes under the read latency of a real emulator under load. Measured here: no real program among vim, less, tmux and ssh writes a request and loses the foreground without restoring within the read latency. Not measured: a real emulator under load, a multiplexer between the program and the service, key input between handoff and first frame.",
     "open", "attribution rows; open items"),
    ("open", "all", "Not run: a real GUI emulator as the master reader under load; the service inside a multiplexer with panes; nested multiplexer with ssh (only each alone); kitty keyboard stack per screen (alternate screen) in the tracker; DECRQM query replies (no program queries 2004 before setting it, so restoring to the previous value instead of the default is untested); kill -CONT without fg; zsh; OpenBSD (no Python guest; the properties are not kernel-specific).",
     "open", ""),
]


def main(rundir, out, e7, a=None, b=None):
    rows = [r for r in real_rows(rundir) if not r["checkpoint"].startswith("steady state")] + list(model_rows()) + list(e7_rows(e7))
    rows += [{"part": "claim: " + k, "subject": "analysis", "design": d, "history": "", "program": "", "checkpoint": "", "outcome": "", "detail": t,
              "evidence_class": e, "source": src} for k, d, t, e, src in CLAIMS]
    if a:
        rows += list(diff_rows(a, b))
    rendezvous = os.path.join(rundir, "rendezvous.txt")
    for line in open(rendezvous):
        name, rest = line[:34].strip(), line[34:].strip()
        rows.append({"part": "finding the service", "subject": "real", "design": "userspace service named by an environment variable", "history": "launcher: " + name,
                     "program": "bash -c", "checkpoint": "", "outcome": "name kept" if "env=kept" in rest else "name lost", "detail": rest,
                     "evidence_class": "measured", "source": GUEST + "; rendezvous.sh"})
    rows.sort(key=lambda r: not r["part"].startswith("claim"))
    with open(out, "w", newline="") as f:
        w = csv.DictWriter(f, COLS, delimiter="\t", lineterminator="\n")
        w.writeheader()
        for i, r in enumerate(rows, 1):
            w.writerow({"id": f"E4-{i:03d}", "subject": "real", **r})
    print(len(rows), "rows")


if __name__ == "__main__":
    main(*sys.argv[1:])
