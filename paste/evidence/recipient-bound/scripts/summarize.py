"""Summarize trials JSONL into a table. uv run --offline --no-project python -I scripts/summarize.py results/trials.jsonl"""
import json, sys, collections
rows = [json.loads(l) for l in open(sys.argv[1])]
key = lambda r: (r["case"], r["shell"], r["mode"])
g = collections.defaultdict(list)
for r in rows: g[key(r)].append(r)
print("case | shell | mode | n | later lines reached shell | first line reached | aborted (reason) | complete+ordered | errors")
for k in sorted(g):
    rs = g[k]; n = len(rs)
    f = lambda name: sum(1 for r in rs if r.get(name))
    later = f("later_line_reached_shell") if k[0] in ("head-n1","read-exit","read-n1") or k[0].startswith("sleep") else "-"
    first = f("first_line_reached_shell") if k[0].startswith("sleep") or k[0]=="read-n1" else "-"
    ab = collections.Counter(r.get("paste", {}).get("aborted") for r in rs if r.get("paste", {}).get("aborted"))
    comp = f("complete_in_order") if k[0] in ("cat-all", "raw-reader") else "-"
    print(f"{k[0]} | {k[1]} | {k[2]} | {n} | {later} | {first} | {dict(ab) or '-'} | {comp} | {f('error')}")
