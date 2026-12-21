"""Pick the frozen calibration subset for the held-variant campaign and write calibration-held.tsv.

    uv run --offline --no-project python -I calibration_subset.py

The first campaign's calibration cells (prereg/trials.tsv, arm calibration-stock, 1,820 cells with the existing senders
plain, extproc and vlnext-nl, none of which uses the new ioctl) are grouped by queue level (the ordinary matrix and the
five held levels) and sender: the 13 groups that exist. From each group, 12 cells are drawn without replacement by random.Random(20261221)
over the group's rows in file order: 156 cells, three trials each, on stock and on the held variant. The output lists each
cell under both arms, calibration-stock and calibration-held.
"""

import csv
import random
from collections import OrderedDict
from pathlib import Path

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parents[2] / "evidence" / "kernel-tty" / "prereg" / "trials.tsv"
SEED, PER_GROUP = 20261221, 12


def main():
    with SOURCE.open(newline="") as f:
        rows = [r for r in csv.DictReader(f, delimiter="\t") if r["arm"] == "calibration-stock"]
        header = list(rows[0])
    groups = OrderedDict()
    for r in rows:
        groups.setdefault((r["queue"], r["sender"]), []).append(r)
    rng = random.Random(SEED)
    chosen = []
    for key, rs in groups.items():
        chosen += rng.sample(rs, PER_GROUP)
    with (HERE / "calibration-held.tsv").open("w", newline="") as f:
        w = csv.DictWriter(f, header, delimiter="\t", lineterminator="\n")
        w.writeheader()
        for arm in ("calibration-stock", "calibration-held"):
            for r in chosen:
                w.writerow({**r, "arm": arm, "prediction": "outcome identical on stock and held kernels"})
    print(f"{len(groups)} groups, {len(chosen)} cells, {3 * len(chosen)} trials per kernel; readers "
          f"{sorted({r['reader'] for r in chosen})}")


if __name__ == "__main__":
    main()
