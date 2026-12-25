"""Check that a command in the packaged documentation that needs the repository says so.

Usage: uv run --offline --no-project python -I scripts/check-packaged-commands.py

The release packages ship the guides and the specification, not the tools. A fenced command
block that runs a script under `text-policy/tools/` fails from the packaged docs folder, so the
paragraph before it must say it needs a checkout.
"""
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PACKAGED = ["text-policy/README.md", "text-policy/docs", "text-policy-ffi/README.md"]
REPOSITORY_ONLY = re.compile(r"\btext-policy/tools/")
FENCE = re.compile(r"^\s*(`{3,}|~{3,})")


def files():
    out = subprocess.run(
        ["git", "ls-files", "-z", "--", *PACKAGED], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout
    return [ROOT / path for path in out.split("\0") if path.endswith(".md")]


def problems(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    open_at = None
    for i, line in enumerate(lines):
        if FENCE.match(line):
            if open_at is None:
                open_at = i
            else:
                block = lines[open_at + 1 : i]
                if any(REPOSITORY_ONLY.search(row) for row in block):
                    before = open_at - 1
                    while before >= 0 and not lines[before].strip():
                        before -= 1
                    paragraph = []
                    while before >= 0 and lines[before].strip():
                        paragraph.append(lines[before])
                        before -= 1
                    if "checkout" not in " ".join(paragraph):
                        yield f"{path.relative_to(ROOT)}:{open_at + 1}: runs a tool the packages lack, and the text before it does not say it needs a checkout"
                open_at = None


def main():
    found = [problem for path in files() for problem in problems(path)]
    print("\n".join(found))
    return 1 if found else 0


sys.exit(main())
