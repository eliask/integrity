"""Judge the owner's block one run at a time, with the frozen judge unchanged.
owner.py appends every run to target/reach/rows/human.jsonl, and judge.py pools all rows of a cell, so a unit
done in two runs would be scored as one cell of two trials. A run starts at each U01 row; a complete run has
all 17 units. This feeds judge.py a copy of the raw rows in which human.jsonl holds one complete run (by
default the last), so observed.tsv gets that run's U01 to U17 and every other cell as before, and prints each
run's units with the judge's own value for each.
    owner_runs.py [N]     N counts complete runs from 1"""
import json, os, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import judge

RAW = os.path.join(judge.ROOT, "target", "reach")


def runs():
    out = []
    for line in open(os.path.join(RAW, "rows", "human.jsonl")):
        row = json.loads(line)
        if row["cell"] == "U01" or not out:
            out.append([])
        out[-1].append(row)
    return out


def main():
    every = runs()
    complete = [r for r in every if [x["cell"] for x in r] == [f"U{k:02d}" for k in range(1, 18)]]
    chosen = complete[int(sys.argv[1]) - 1 if len(sys.argv) > 1 else -1]
    for rows in every:
        name = f"complete run {complete.index(rows) + 1}" if rows in complete else "incomplete run"
        print(f"{name}{' (judged into observed.tsv)' if rows is chosen else ''}:")
        for row in rows:
            value, ok = judge.op_value(row) if row["valid"] else ("invalid: " + row["why"], False)
            print(f"  {row['cell']}\t{'passes' if ok else 'fails '}\t{value}")
    with tempfile.TemporaryDirectory() as tmp:
        os.makedirs(os.path.join(tmp, "rows"))
        os.symlink(os.path.join(RAW, "trials"), os.path.join(tmp, "trials"))
        for name in os.listdir(os.path.join(RAW, "rows")):
            if name != "human.jsonl":
                os.symlink(os.path.join(RAW, "rows", name), os.path.join(tmp, "rows", name))
        with open(os.path.join(tmp, "rows", "human.jsonl"), "w") as f:
            f.writelines(json.dumps(row) + "\n" for row in chosen)
        sys.argv = ["judge.py", tmp]
        judge.main()


if __name__ == "__main__":
    main()
