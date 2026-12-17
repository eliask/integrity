"""Select the control rows from conformance rows: python -I controls.py ROWS.jsonl... > controls.jsonl

Keeps one row per control named in histories.CONTROLS (history, adapter, variant) and fails if any
control has no valid row. The events inside each row are the evidence."""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from histories import CONTROLS  # noqa: E402

found = {}
for path in sys.argv[1:]:
    for line in Path(path).read_text().splitlines():
        row = json.loads(line)
        if row["status"] in ("invalid", "n/a"):
            continue
        key = (row["case"][3:], row["entry"], row["observed"]["variant"])
        if key in CONTROLS and key not in found:
            found[key] = row
missing = set(CONTROLS) - set(found)
if missing:
    raise SystemExit(f"no valid row for controls: {sorted(missing)}")
for key in CONTROLS:
    print(json.dumps(found[key]))
