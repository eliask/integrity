"""Check that every pinned GitHub Action is the commit its version comment names.

A workflow pins each action as `uses: OWNER/REPO@SHA # TAG`. A SHA that no tag resolves to
fails only when the workflow runs, and a dispatch-only workflow may not run for months, so this
asks the action's repository, with `git ls-remote`, which commit TAG is. It needs the network,
so CI runs it and the offline gate does not.

Usage: check-action-pins.py [FILE ...]   (default: the tracked workflow and example YAML files)
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PINNED = re.compile(r"^\s*-?\s*uses:\s*([\w.-]+/[\w.-]+)(?:/[^@\s]*)?@([0-9a-f]{40})\s*#\s*(\S+)\s*$")
USES = re.compile(r"^\s*-?\s*uses:\s*(\S+)")


def tracked_yaml() -> list[Path]:
    out = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "-z", "--", ".github/workflows", "examples"],
        check=True, capture_output=True, text=True,
    ).stdout
    return [ROOT / name for name in out.split("\0") if name.endswith((".yml", ".yaml"))]


def tag_commits(repo: str, tag: str) -> set[str]:
    """The commits TAG names in REPO: a lightweight tag's own SHA, an annotated tag's peeled one."""
    out = subprocess.run(
        ["git", "ls-remote", f"https://github.com/{repo}", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"],
        check=True, capture_output=True, text=True,
    ).stdout
    lines = [line.split("\t") for line in out.splitlines() if line]
    peeled = {sha for sha, ref in lines if ref.endswith("^{}")}
    return peeled or {sha for sha, _ in lines}


def main() -> int:
    files = [Path(arg) for arg in sys.argv[1:]] or tracked_yaml()
    failures = 0
    for path in files:
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            where = f"{path.relative_to(ROOT) if path.is_relative_to(ROOT) else path}:{number}"
            if line.lstrip().startswith("#"):
                continue  # commented examples, such as `@COMMIT` placeholders
            match = PINNED.match(line)
            if match:
                repo, sha, tag = match.groups()
                commits = tag_commits(repo, tag)
                if sha not in commits:
                    found = ", ".join(sorted(commits)) or "no such tag"
                    print(f"{where}: {repo}@{sha} is not {tag} ({found})")
                    failures += 1
                continue
            uses = USES.match(line)
            if uses and not uses.group(1).startswith(("./", "docker://")):
                print(f"{where}: {uses.group(1)} is not pinned as OWNER/REPO@SHA # TAG")
                failures += 1
    if failures:
        print(f"{failures} action pin(s) wrong")
        return 1
    print("every action pin is the commit its tag names")
    return 0


if __name__ == "__main__":
    sys.exit(main())
