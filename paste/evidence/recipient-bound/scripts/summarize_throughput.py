"""Median/min/max seconds per cell. uv run --offline --no-project python -I scripts/summarize_throughput.py results/throughput.jsonl"""
import json, sys, collections, statistics as st
g = collections.defaultdict(list)
for l in open(sys.argv[1]):
    r = json.loads(l); g[(r["shell"], r["target"], r["mode"], r["lines"])].append(r["seconds"])
print("shell | reader | mode | lines | median s | min-max s | n")
for k, v in g.items():
    print(f"{k[0]} | {k[1]} | {k[2]} | {k[3]} | {st.median(v):.3f} | {min(v):.3f}-{max(v):.3f} | {len(v)}")
