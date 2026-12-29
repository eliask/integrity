"""Fill in each field's pinned policy in fields.json from its short form.

The adapters take only pinned `tp1:` strings, so a short form is expanded once, here, under the
newest edition the inspector installs, and the pinned string is what every adapter reads.

    uv run --offline --no-project python -I examples/integrations/fields/make_fields.py target/release/text-inspect
    uv run --offline --no-project python -I examples/integrations/fields/make_fields.py --check target/release/text-inspect

`--check` exits 1 when a pinned string differs from what its short form gives.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

FIELDS = Path(__file__).resolve().parent / "fields.json"


def pinned(inspector: str, short: str) -> str:
    done = subprocess.run(
        [inspector, "--print-policy-string", "--policy-string", short],
        check=True,
        capture_output=True,
        text=True,
    )
    return done.stdout.strip()


def main(argv: list[str]) -> int:
    check = argv[:1] == ["--check"]
    if check:
        argv = argv[1:]
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    table = json.loads(FIELDS.read_text(encoding="utf-8"))
    stale = []
    for field in table["fields"]:
        if "short" not in field:
            continue  # checked by the application's own grammar, not by a policy
        expanded = pinned(argv[0], field["short"])
        if field.get("pinned") != expanded:
            stale.append(field["name"])
            field["pinned"] = expanded
    if check:
        for name in stale:
            print(f"fields.json: {name}: pinned string differs from its short form", file=sys.stderr)
        return 1 if stale else 0
    FIELDS.write_text(json.dumps(table, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
