"""Check that a command in the packaged documentation that needs the repository says so.

Usage: uv run --offline --no-project python -I scripts/check-packaged-commands.py

The release packages ship the guides and the specification, not the tools. A fenced command
block that runs a script under `text-policy/tools/` fails from the packaged docs folder, so the
paragraph before it must say it needs a checkout.
"""
import re
import subprocess
import sys
import tempfile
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
    label = path.relative_to(ROOT) if path.is_relative_to(ROOT) else path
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
                        yield f"{label}:{open_at + 1}: runs a tool the packages lack, and the text before it does not say it needs a checkout"
                open_at = None


def self_test():
    with tempfile.TemporaryDirectory() as scratch:
        bad = Path(scratch) / "bad.md"
        bad.write_text(
            "Run the generator:\n\n```sh\npython text-policy/tools/generate_policy.py\n```\n",
            encoding="utf-8",
        )
        found = list(problems(bad))
        if len(found) != 1 or "does not say it needs a checkout" not in found[0]:
            raise SystemExit(f"self-test: bad.md: expected checkout complaint, got {found!r}")
        good = Path(scratch) / "good.md"
        good.write_text(
            "From a repository checkout, run:\n\n```sh\npython text-policy/tools/generate_policy.py\n```\n",
            encoding="utf-8",
        )
        ok = list(problems(good))
        if ok:
            raise SystemExit(f"self-test: good.md: expected no problems, got {ok!r}")
    print("check-packaged-commands.py self-test passed.")


def main():
    if sys.argv[1:] == ["--self-test"]:
        self_test()
        return 0
    if sys.argv[1:]:
        print(__doc__, file=sys.stderr)
        return 2
    found = [problem for path in files() for problem in problems(path)]
    print("\n".join(found))
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
