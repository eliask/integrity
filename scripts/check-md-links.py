"""Check repository text for private paths and Markdown for links, release references,
prose conventions and control characters.

Usage: uv run --offline --no-project python -I scripts/check-md-links.py
Checks include untracked files that .gitignore does not exclude.
The paste demo must match the bytes described in its instructions.
Prints one line per problem and exits 1 if any were found.
"""
import re
import subprocess
import sys
import unicodedata
from bisect import bisect_right
from hashlib import sha256
from pathlib import Path
from urllib.parse import unquote

root = Path(__file__).resolve().parent.parent

MARKDOWN = {".md", ".markdown"}
DEMO = "paste/try/demo.txt"
DEMO_SHA256 = "143c43d650e5667ab1c4bde2d9aebbc63af38c556a9a5158635dbb00d3f65924"
FENCE = re.compile(r"^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})(.*)")
LINK_SPACE = r"[ \t]*(?:\n[ \t]*)?"
INLINE = re.compile(
    rf"\[((?:[^\[\]\n]|\[[^\]\n]*\])*)\]\({LINK_SPACE}(<[^<>\n]*>|[^)\s<>]+)"
    rf"""(?:(?=[ \t\n]){LINK_SPACE}(?:"[^"\n]*"|'[^'\n]*'|\([^\n)]*\)))?{LINK_SPACE}\)"""
)
REFUSE = re.compile(r"\[((?:[^\[\]]|\[[^\]]*\])+)\]\[([^\]]*)\]")
REFDEF = re.compile(rf"^ {{0,3}}\[([^\]\n]+)\]:{LINK_SPACE}(<[^<>\n]*>|\S+)", re.MULTILINE)
CODE = re.compile(r"`+[^`]*`+")
HEADING = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")
LINE_ANCHOR = re.compile(r"L[0-9]+(?:-L[0-9]+)?")
CLAIM_START = re.compile(
    r"(?:^[ \t]*(?:>[ \t]*|(?:[-+*]|[0-9]+[.)]|#{1,6})[ \t]+)*"
    r"|[.!?][\"'”’)*_\]]*[ \t]+|(?<!\\)\|[ \t]*)\Z"
)
CLAIM_LABEL = re.compile(
    r"\*\*(?:Documented contract|Observed behaviour|Observed behavior|Observed|Inference|"
    r"Proposed requirement|Source inspection|Upstream statement|Reasoned)[.:]?\*\*[.:]?",
    re.IGNORECASE,
)
PROCESS_TAG = re.compile(r"\((?:run|source inspection|reasoned|inferred)\)", re.IGNORECASE)
# Provenance narrated in prose instead of carried by a link, the same failure as a claim label.
PROVENANCE = re.compile(
    r"\b(?:from|reading) the (?:[a-z]+ )?source:|\baccording to (?:its|their|the) (?:own )?(?:source|code)\b"
    r"|\(not (?:measured|tested|run) here\)",
    re.IGNORECASE,
)
# Surrogate escapes retain isolated C1 bytes without mistaking UTF-8 continuation bytes for controls.
CONTROL_OR_INVALID = re.compile(r"[\x00-\x08\x0b-\x1f\x7f-\x9f\udc80-\udcff]")
PRIVATE_PATH = re.compile(r"/(?:home|Users)/")
HEX_TOKEN = re.compile(r"\b[0-9a-fA-F]{7,40}\b")


def slug(text):
    text = re.sub(r"`", "", text)
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    out = []
    for ch in text.strip().lower():
        cat = unicodedata.category(ch)
        if ch in "-_" or cat[0] in "LN" or cat == "Mn":
            out.append(ch)
        elif ch == " ":
            out.append("-")
    return "".join(out)


def decode_lines(data):
    return data.decode("utf-8", errors="surrogateescape").split("\n")


def lines_outside_code(lines):
    fence = ""
    for number, line in enumerate(lines, 1):
        match = FENCE.match(line)
        if fence:
            if match and match[1].startswith(fence) and not match[2].strip():
                fence = ""
        elif match:
            fence = match[1]
        else:
            yield number, line


anchor_cache = {}


def anchors(path):
    if path not in anchor_cache:
        seen = {}
        found = set()
        for _, line in lines_outside_code(decode_lines(path.read_bytes())):
            match = HEADING.match(line)
            if not match:
                continue
            base = slug(match.group(2))
            count = seen.get(base, 0)
            found.add(base if count == 0 else f"{base}-{count}")
            seen[base] = count + 1
        anchor_cache[path] = found
    return anchor_cache[path]


def check_target(source, name, number, target, known_paths, problems):
    target = target.removeprefix("<").removesuffix(">")
    if target.startswith("//") or re.match(r"^[a-z][a-z0-9+.-]*:", target, re.I):
        return
    path_part, _, fragment = target.partition("#")
    path_part = unquote(path_part.partition("?")[0])
    fragment = unquote(fragment)
    resolved = (source.parent / path_part).resolve() if path_part else source
    where = f"{name}:{number}"
    try:
        relative = resolved.relative_to(root).as_posix()
    except ValueError:
        problems.append(f"{where}: {target}: leaves the repository")
        return
    if relative not in known_paths:
        problems.append(f"{where}: {target}: no such file in the repository")
        return
    if not fragment:
        return
    if resolved.suffix.lower() in MARKDOWN:
        if fragment not in anchors(resolved):
            problems.append(f"{where}: {target}: no heading anchor #{fragment}")
    else:
        if LINE_ANCHOR.fullmatch(fragment) and resolved.is_file():
            problems.append(f"{where}: {target}: line anchor on a repository file (name the item in the link text)")
        else:
            problems.append(f"{where}: {target}: unrecognised anchor")


def check_raw(name, lines, problems):
    for number, line in enumerate(lines, 1):
        for hit in CONTROL_OR_INVALID.finditer(line):
            value = ord(hit[0])
            if value >= 0xDCA0:
                rule = f"invalid UTF-8 byte 0x{value - 0xDC00:02X}"
            elif value < 0xDC80:
                rule = f"raw control character U+{value:04X}"
            else:
                rule = f"raw control byte 0x{value - 0xDC00:02X}"
            problems.append(f"{name}:{number}: {rule}")


def check_private_paths(name, lines, problems):
    if name == "scripts/test-check-paste-tables.py":
        return  # This file contains the private-path test inputs.
    for number, line in enumerate(lines, 1):
        if PRIVATE_PATH.search(unquote(line)):
            problems.append(f"{name}:{number}: private home directory path")


def _batch_resolve_commits(repository, tokens, commits):
    unknown = [token for token in dict.fromkeys(tokens) if token not in commits]
    if not unknown:
        return
    query = "".join(f"{token}^{{commit}}\n" for token in unknown).encode("ascii")
    result = subprocess.run(
        ["git", "-C", str(repository), "cat-file", "--batch-check=%(objecttype)"],
        input=query,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    )
    lines = result.stdout.decode("ascii", errors="replace").splitlines()
    if len(lines) != len(unknown):
        raise RuntimeError(f"git cat-file returned {len(lines)} lines for {len(unknown)} queries")
    for token, reply in zip(unknown, lines):
        commits[token] = reply.strip() == "commit"


def check_release_references(repository, name, lines, commits, problems):
    per_line = [list(dict.fromkeys(HEX_TOKEN.findall(line))) for line in lines]
    all_tokens = [token for tokens in per_line for token in tokens]
    _batch_resolve_commits(repository, all_tokens, commits)
    for number, tokens in enumerate(per_line, 1):
        for token in tokens:
            if commits[token]:
                problems.append(f"{name}:{number}: {token}: commit from this repository")


def check_markdown(path, name, lines, known_paths, problems):
    bare_lines = [""] * len(lines)
    for number, line in lines_outside_code(lines):
        bare_lines[number - 1] = CODE.sub(lambda m: "x" * len(m[0]), line)
    markdown = "\n".join(bare_lines)
    newlines = [match.start() for match in re.finditer("\n", markdown)]
    definitions = {}
    definition_lines = set()
    for match in REFDEF.finditer(markdown):
        number = bisect_right(newlines, match.start()) + 1
        check_target(path, name, number, match[2], known_paths, problems)
        definitions[match[1].lower()] = number
        definition_lines.add(number)
    for match in INLINE.finditer(markdown):
        number = bisect_right(newlines, match.start()) + 1
        if number not in definition_lines:
            check_target(path, name, number, match[2], known_paths, problems)
    uses = []
    for number, bare in enumerate(bare_lines, 1):
        if number in definition_lines:
            continue
        prose = INLINE.sub(r"\1", bare)
        for hit in CLAIM_LABEL.finditer(prose):
            if CLAIM_START.search(prose[:hit.start()]):
                problems.append(f"{name}:{number}: bold claim-kind label {hit[0]}")
        for hit in PROCESS_TAG.finditer(prose):
            problems.append(f"{name}:{number}: parenthetical process tag {hit[0]}")
        for hit in PROVENANCE.finditer(prose):
            problems.append(f"{name}:{number}: provenance narrated instead of linked: {hit[0]}")
        for match in REFUSE.finditer(bare):
            label = (match.group(2) or match.group(1)).lower()
            uses.append((number, label))
    for number, label in uses:
        if label not in definitions:
            problems.append(f"{name}:{number}: [{label}] has no definition")
    used = {label for _, label in uses}
    for label, number in definitions.items():
        if label not in used:
            problems.append(f"{name}:{number}: [{label}] defined but unused")


def check_file(name, known_paths, commits, problems):
    path = root / name
    markdown = path.suffix.lower() in MARKDOWN
    data = path.read_bytes()
    # Use NUL bytes to flag binary data. Markdown still gets its raw-byte checks.
    text = b"\0" not in data
    if not text and not markdown:
        return
    lines = decode_lines(data)
    if markdown:
        check_raw(name, lines, problems)
    if text:
        check_private_paths(name, lines, problems)
    if markdown:
        check_release_references(root, name, lines, commits, problems)
        check_markdown(path, name, lines, known_paths, problems)


def check_demo(repository, files, problems):
    if DEMO not in files or sha256((repository / DEMO).read_bytes()).hexdigest() != DEMO_SHA256:
        problems.append(f"{DEMO}: expected the documented demo bytes, including Ctrl+C")


def self_test():
    import tempfile

    def require(problems, needle, case):
        if not any(needle in item for item in problems):
            raise SystemExit(f"self-test: {case}: expected problem containing {needle!r}, got {problems!r}")

    p = []
    check_raw("ex.md", ["bad\x07line"], p)
    require(p, "raw control character U+0007", "raw control")

    p = []
    check_raw("ex.md", decode_lines(b"\xff"), p)
    require(p, "invalid UTF-8 byte 0xFF", "invalid UTF-8 byte")

    p = []
    check_private_paths("ex.md", ["/" + "home/alice/log.txt"], p)
    require(p, "private home directory path", "private home path")

    known = {"README.md", "Cargo.toml"}
    for target, needle, case in (
        ("../outside.md", "leaves the repository", "link leaves repo"),
        ("missing.md", "no such file in the repository", "missing file link"),
        ("README.md#no-such-heading", "no heading anchor #no-such-heading", "missing anchor"),
        ("Cargo.toml#L10", "line anchor on a repository file", "line anchor"),
    ):
        p = []
        check_target(root / "README.md", "README.md", 1, target, known, p)
        require(p, needle, case)

    p = []
    md_lines = [
        "**Observed:** x",
        "Measured (run).",
        "According to its source, ok.",
        "[a][missing]",
        "",
        "[unused]: README.md",
    ]
    check_markdown(root / "README.md", "ex.md", md_lines, known, p)
    require(p, "bold claim-kind label", "bold claim label")
    require(p, "parenthetical process tag", "process tag")
    require(p, "provenance narrated instead of linked", "narrated provenance")
    require(p, "[missing] has no definition", "missing refdef")
    require(p, "[unused] defined but unused", "unused refdef")

    with tempfile.TemporaryDirectory() as scratch:
        tmp = Path(scratch)
        demo = tmp / DEMO
        demo.parent.mkdir(parents=True)
        demo.write_bytes(b"wrong")
        p = []
        check_demo(tmp, {DEMO}, p)
        require(p, "expected the documented demo bytes", "tampered demo")

    head_sha = subprocess.check_output(
        ["git", "-C", str(root), "rev-parse", "HEAD"], text=True
    ).strip()
    blob_sha = subprocess.check_output(
        ["git", "-C", str(root), "rev-parse", "HEAD:README.md"], text=True
    ).strip()
    p = []
    check_release_references(root, "ex.md", [head_sha, head_sha[:7], blob_sha], {}, p)
    require(p, f"{head_sha}: commit from this repository", "full local commit hash")
    require(p, f"{head_sha[:7]}: commit from this repository", "short local commit hash")
    if any(blob_sha in item for item in p):
        raise SystemExit(f"self-test: blob hash should not be flagged as a commit: {p!r}")

    print("check-md-links.py self-test passed.")


def main(argv=None):
    args = [] if argv is None else argv
    if args == ["--self-test"]:
        self_test()
        return 0
    if args:
        print(__doc__, file=sys.stderr)
        return 2
    problems = []
    try:
        listing = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
            capture_output=True, check=True,
        ).stdout.decode()
        files = {name for name in listing.split("\0") if name and (root / name).is_file()}
        directories = {parent.as_posix() for name in files for parent in Path(name).parents}
        known_paths = files | directories
        check_demo(root, files, problems)

        commits = {}
        md_tokens = []
        for name in sorted(files):
            path = root / name
            if path.suffix.lower() in MARKDOWN:
                md_tokens.extend(HEX_TOKEN.findall(" ".join(decode_lines(path.read_bytes()))))
        _batch_resolve_commits(root, md_tokens, commits)
        # A symlinked page, such as a crate's copy of a license notice, is checked at its target,
        # where its relative links resolve.
        for name in sorted(files):
            if not (root / name).is_symlink():
                check_file(name, known_paths, commits, problems)
    except (OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"check-md-links: {error}")

    for problem in problems:
        print(problem)
    print(f"{len(problems)} problem(s)", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
