"""E5a: run every history of the reference model with each capability removed on its own, and in pairs.
    uv run --offline --no-project python e5a.py [rawdir] [summary.tsv]
Raw per-run rows go to rawdir/results.tsv (one row per ablation, history, mode, route); the summary has one row per
ablation and history that is not unchanged, one row per capability, and the pairs that mask each other."""
import csv, itertools, os, sys
import histories

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.normpath(os.path.join(HERE, "..", "..", "..", ".."))
CAPS = ["boundaries", "lifetime", "validation", "completion"]
SINGLES = CAPS + ["lifetime-endpoint", "lifetime-admission", "completion-claim"]
PAIRS = [list(p) for p in itertools.combinations(CAPS, 2)] + [["lifetime-endpoint", "validation"], ["lifetime-admission", "validation"]]
DIMS = histories.DIMS


def table(path):
    with open(path) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def e7_rows():
    """E7 mechanisms whose disappearance or migration in R rests on a capability, by the reason R gives (deduction)."""
    rows = table(os.path.join(ROOT, "notes_internal", "kernel-tty", "reference-responsibilities.tsv"))
    rules = {
        "boundaries": lambda r: r["r_counterpart"] == "Op.n plus message framing (link.py)" or r["r_counterpart"] == "ordered inbox, control messages"
        or (r["r_counterpart"] == "Session.paste" and ("submits an operation" in r["reason"] or "No timing heuristic" in r["reason"])),
        "lifetime": lambda r: r["r_counterpart"] == "Session.retire" or (r["r_counterpart"] == "none (gap in the model)" and r["mechanism"] == "flush or drain"),
        "validation": lambda r: r["r_counterpart"] == "effect-time validation",
        "lifetime+validation": lambda r: r["r_counterpart"] == "Endpoint publication; effect-time validation (apps.effect)",
        "completion": lambda r: r["r_counterpart"] == "op.acknowledged status/evidence",
    }
    out = {}
    for cap, f in rules.items():
        sel = [r for r in rows if f(r)]
        mech = {}
        for r in sel:
            mech[r["mechanism"]] = mech.get(r["mechanism"], 0) + 1
        out[cap] = (len(sel), sum(int(r["lines"]) for r in sel), "; ".join(f"{k} {v}" for k, v in sorted(mech.items(), key=lambda kv: -kv[1])))
    return out


def violated(rows):
    """{history: {dim: runs}} over rows with a violated dimension, and the failed checks."""
    out = {}
    for r in rows:
        for d in DIMS:
            if r[d] == "violated":
                out.setdefault(r["history"], {}).setdefault(d, 0)
                out[r["history"]][d] += 1
    return out


def main(raw, summary):
    planned = {}
    base = histories.run(os.path.join(raw, "none"), (), planned)
    assert all(r["result"] == "pass" for r in base), [r for r in base if r["result"] != "pass"]
    allrows, by = list(base), {"none": base}
    for ab in SINGLES + ["+".join(sorted(p)) for p in PAIRS]:
        rows = histories.run(os.path.join(raw, ab), ab.split("+"), planned)
        bad = [r for r in rows if r["result"] == "ERROR"]
        assert not bad, bad[:2]
        by[ab] = rows
        allrows += rows
    os.makedirs(raw, exist_ok=True)
    cols = list(allrows[0])
    with open(os.path.join(raw, "results.tsv"), "w") as f:
        f.write("\t".join(cols) + "\n")
        for r in allrows:
            f.write("\t".join(str(r[c]) for c in cols) + "\n")

    out = []

    def add(**kv):
        out.append(kv)

    names = [h for h, _, _ in histories.HISTORIES]
    for ab in SINGLES:
        rows = by[ab]
        for h in names:
            hr = [r for r in rows if r["history"] == h]
            if not hr:
                continue
            bad = [r for r in hr if r["result"] != "pass"]
            if not bad:
                continue
            dims = sorted({d for r in bad for d in DIMS if r[d] == "violated"}, key=DIMS.index)
            inc = sorted({d for r in bad for d in DIMS if r[d] == "inconclusive"}, key=DIMS.index)
            checks = sorted({c for r in bad for c in r["failed"].split("; ")})
            routes = sorted({f"{r['mode']}/{r['route']}" for r in bad})
            add(row_kind="history", ablation=ab, history=h, runs=f"{len(bad)}/{len(hr)}", judgments_violated=",".join(dims),
                inconclusive=",".join(inc), failed_checks=" | ".join(checks),
                note="" if len(bad) == len(hr) else "only " + ",".join(routes), evidence="measured")
        unchanged = sorted({r["history"] for r in rows} - {r["history"] for r in rows if r["result"] != "pass"})
        add(row_kind="unchanged", ablation=ab, history=",".join(unchanged), runs=f"{len(unchanged)}/{len({r['history'] for r in rows})} histories",
            note="histories whose every run is unchanged", evidence="measured")

    single_v = {ab: violated(by[ab]) for ab in SINGLES}
    for pair in PAIRS:
        ab = "+".join(sorted(pair))
        pv = violated(by[ab])
        for h, dd in sorted(pv.items()):
            own = {d for p in pair for d in single_v.get(p, {}).get(h, {})}
            new = sorted(set(dd) - own, key=DIMS.index)
            if new:
                add(row_kind="masked", ablation=ab, history=h, judgments_violated=",".join(new),
                    note="each alone leaves these judgments conformant; removing both breaks them", evidence="measured")

    e7 = e7_rows()
    cap = {
        "boundaries": dict(
            e7=e7["boundaries"], covered_by="none for grouping, cancel scope, atomic validity and prefix extent; identity plus count at the session recovers completion and extent (n acknowledgements per paste)",
            comp="marker parsing (28 rows, 818 lines) and delimiter timeouts (11 rows, 330 lines) to restore the unit in-band; bracketed-paste mode tracking per layer (50 rows, 1,730 lines); a data-versus-key mark per element or control-byte sanitising (47 rows, 1,474 lines); no E7 row groups undo, so grouping would rest on timing",
            necessary="yes", note="needs per-element data marking to stay safe; direct route has the unit by construction"),
        "lifetime": dict(
            e7=e7["lifetime"], covered_by="validation covers a successor receiving the predecessor's pending operations and the session's stale-interaction check; nothing covers typed keys that outlive their recipient, owner state that outlives its owner, or the report of an exit with no successor",
            comp="flush or drain on exit and foreground change (14 rows, 767 lines: tcflush, TCSAFLUSH at a secret prompt); crash-cleanup of modes and preferences (state resend 12 rows, 250 lines); foreground and recipient checks per layer (8 rows, 319 lines)",
            necessary="yes", note="its session-side stale-interaction check (lifetime-admission) is not necessary: validation at effect covers every history"),
        "validation": dict(
            e7=e7["validation"], covered_by="lifetime covers a recipient that exited or was replaced (endpoint-bound operations); it cannot cover an interaction change inside a living recipient, nor invalid content",
            comp="per-context paste detection copies in the application (readline, zsh); sentinel and echo probes to learn whether the application is still at the same prompt (in-band query 42 rows, 2,060 lines, of which only the part about the current prompt); a confirmation step (5 rows, 222 lines)",
            necessary="yes", note="the shared rows are R's 'endpoint publication; effect-time validation': a paste goes to the live endpoint of the displayed interaction, which accepts or refuses it (mostly 2004 mode tracking, 20 of 26)"),
        "completion": dict(
            e7=e7["completion"], covered_by="nothing: the session cannot learn extent, refusal or cancel outcome from receipts; the application's own events are not available to a session",
            comp="timeouts that guess the end of activity (11 rows, 330 lines); probes with sentinels and reading terminal settings to infer that the application finished; a bounded wait before releasing a snapshot",
            necessary="yes", note="also what bounds outstanding work, releases a direct-route snapshot and decides retry"),
    }
    for c, d in cap.items():
        sv = single_v[c]
        dims = {}
        for h, dd in sv.items():
            for k in dd:
                dims.setdefault(k, []).append(h)
        add(row_kind="capability", ablation=c, history=" ; ".join(f"{k}: {','.join(v)}" for k, v in sorted(dims.items(), key=lambda kv: DIMS.index(kv[0]))),
            judgments_violated=",".join(sorted(dims, key=DIMS.index)), e7_rows=f"{d['e7'][0]} (+{e7['lifetime+validation'][0]} shared with {'validation' if c == 'lifetime' else 'lifetime'})" if c in ("lifetime", "validation") else d["e7"][0],
            e7_lines=f"{d['e7'][1]} (+{e7['lifetime+validation'][1]} shared)" if c in ("lifetime", "validation") else d["e7"][1], e7_mechanisms=d["comp"],
            covered_by=d["covered_by"], necessary=d["necessary"], note=d["note"] + "; E7 mechanisms by R's stated reason: " + d["e7"][2],
            evidence="measured (judgments); deduction (E7 rows, compensation)")
    fields = ["row_kind", "ablation", "history", "runs", "judgments_violated", "inconclusive", "failed_checks", "e7_rows", "e7_lines",
              "e7_mechanisms", "covered_by", "necessary", "note", "evidence"]
    with open(summary, "w") as f:
        f.write("\t".join(fields) + "\n")
        for r in out:
            f.write("\t".join(str(r.get(k, "")) for k in fields) + "\n")
    print(f"{len(allrows)} runs, {len(out)} summary rows -> {summary}")


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "target", "e5a"),
         sys.argv[2] if len(sys.argv) > 2 else os.path.join(ROOT, "notes_internal", "kernel-tty", "e5-capabilities.tsv"))
