"""Print the results table from the saved recipient-transition trials."""

import json
from collections import defaultdict
from pathlib import Path


RESULTS = Path(__file__).resolve().parents[1] / "results"
MODES = ("plain", "gated", "gated+5ms", "gated+20ms", "gated+parked", "gated+proc")
OUTCOMES = (
    ("head-n1", "later_line_reached_shell", "After `head -n1`, line 2 or 3 ran"),
    ("read-exit", "later_line_reached_shell", "After Bash `read` then exit, line 2 or 3 ran"),
    ("sleep0.3", "first_line_reached_shell", "After `sleep 0.3`, line 1 ran"),
    ("sleep0.3", "later_line_reached_shell", "After `sleep 0.3`, line 2 or 3 ran"),
    ("sleep1.2", "any_line_reached_shell", "After `sleep 1.2`, any line ran"),
    ("read-n1", "first_line_reached_shell", "After Bash `read -n1` then exit, the rest of line 1 ran"),
    ("read-n1", "later_line_reached_shell", "After Bash `read -n1` then exit, line 2 or 3 ran"),
    ("raw-reader", "complete_in_order", "Raw-mode reader got all bytes in order"),
    ("cat-all", "complete_in_order", "`cat` got all bytes in order"),
)


def main():
    groups = defaultdict(list)
    for name in ("trials.jsonl", "trials-exit-race-60.jsonl"):
        with (RESULTS / name).open() as records:
            for line in records:
                row = json.loads(line)
                if "error" in row or row["pane_fg_is_shell"]:
                    raise ValueError(f"Invalid trial in {name}: {row}")
                groups[row["case"], row["mode"], row["shell"]].append(row)

    print("| Outcome | " + " | ".join(MODES) + " |")
    print("| --- | " + " | ".join("---" for _ in MODES) + " |")
    for case, field, label in OUTCOMES:
        cells = []
        for mode in MODES:
            counts = []
            for shell in ("bash", "zsh"):
                trials = groups[case, mode, shell]
                if not trials:
                    raise ValueError(f"Missing trials for {case}, {mode}, {shell}")
                counts.append(f"{sum(trial[field] for trial in trials)}/{len(trials)}")
            cells.append(" · ".join(counts))
        print(f"| {label} | " + " | ".join(cells) + " |")


if __name__ == "__main__":
    main()
