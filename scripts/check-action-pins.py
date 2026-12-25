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
import tempfile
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


def check_files(files: list[Path], *, offline: bool = False, resolve_tag=tag_commits) -> list[str]:
    errors: list[str] = []
    for path in files:
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            where = f"{path.relative_to(ROOT) if path.is_relative_to(ROOT) else path}:{number}"
            if line.lstrip().startswith("#"):
                continue  # commented examples, such as `@COMMIT` placeholders
            match = PINNED.match(line)
            if match:
                if not offline:
                    repo, sha, tag = match.groups()
                    commits = resolve_tag(repo, tag)
                    if sha not in commits:
                        found = ", ".join(sorted(commits)) or "no such tag"
                        errors.append(f"{where}: {repo}@{sha} is not {tag} ({found})")
                continue
            uses = USES.match(line)
            if uses and not uses.group(1).startswith(("./", "docker://")):
                errors.append(f"{where}: {uses.group(1)} is not pinned as OWNER/REPO@SHA # TAG")
    return errors


def self_test() -> None:
    sha_a = "a" * 40
    sha_b = "b" * 40

    def stub_resolve(repo: str, tag: str) -> set[str]:
        return {sha_a} if (repo, tag) == ("actions/checkout", "v7.0.1") else set()

    with tempfile.TemporaryDirectory() as scratch:
        work = Path(scratch)
        good = work / "good.yml"
        good.write_text(f"      - uses: actions/checkout@{sha_a} # v7.0.1\n", encoding="utf-8")
        if errs := check_files([good], resolve_tag=stub_resolve):
            raise SystemExit(f"self-test: valid pin failed: {errs!r}")

        wrong = work / "wrong.yml"
        wrong.write_text(f"      - uses: actions/checkout@{sha_b} # v7.0.1\n", encoding="utf-8")
        errs = check_files([wrong], resolve_tag=stub_resolve)
        if not any("is not v7.0.1" in e for e in errs):
            raise SystemExit(f"self-test: wrong SHA: expected 'is not v7.0.1', got {errs!r}")

        unpinned = work / "unpinned.yml"
        unpinned.write_text("      - uses: actions/checkout@v7\n", encoding="utf-8")
        errs = check_files([unpinned], resolve_tag=stub_resolve)
        if not any("is not pinned as OWNER/REPO@SHA # TAG" in e for e in errs):
            raise SystemExit(f"self-test: unpinned action: expected pin error, got {errs!r}")

        ignored = work / "ignored.yml"
        ignored.write_text(
            "      - uses: ./.github/workflows/ci.yml\n"
            "      - uses: docker://alpine\n"
            "      # uses: bad/unpinned@v1\n",
            encoding="utf-8",
        )
        if errs := check_files([ignored], resolve_tag=stub_resolve):
            raise SystemExit(f"self-test: local/docker/commented lines failed: {errs!r}")

    print("check-action-pins.py self-test passed.")


def main() -> int:
    args = sys.argv[1:]
    if args == ["--self-test"]:
        self_test()
        return 0
    offline = False
    if args[:1] == ["--offline"]:
        offline = True
        args = args[1:]
    files = [Path(arg) for arg in args] or tracked_yaml()
    errors = check_files(files, offline=offline)
    for error in errors:
        print(error)
    if errors:
        print(f"{len(errors)} action pin(s) wrong")
        return 1
    if offline:
        print("every action pin is formatted as OWNER/REPO@SHA # TAG (offline)")
    else:
        print("every action pin is the commit its tag names")
    return 0


if __name__ == "__main__":
    sys.exit(main())
