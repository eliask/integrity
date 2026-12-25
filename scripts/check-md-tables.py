"""Check that public Markdown tables render on GitHub without narrow strips or a cut-off edge, and that
no code span is cut.

Usage: uv run --offline --no-project python -I scripts/check-md-tables.py [FILE...]
Without arguments it checks every tracked Markdown file except the dated evidence records, where dense
tables of measured values may stay. Prints one line per offending table and exits 1 if any were found.

GitHub gives a table the width of its content column and shares it between the columns, so a table
of prose, code and links wraps into strips a few words wide, and a table with too many columns runs off
the page. The check lays a table out the way a browser does automatically: each column is as wide as its
longest cell if the table fits, and otherwise shares the space in proportion to how much it can shrink,
down to its longest word. It fails a table that cannot fit even with every column at its longest word,
or that wraps a cell onto more than MAX_LINES lines. The visible text of a cell is what a reader sees:
links count as their text and code spans without backticks.

A code span that does not close shows its backticks and runs into the following prose, so the check
also fails any line outside a code block with a backtick string that no string of the same length
closes, and any table cell with one: GitHub splits a row at every `|` not escaped as `\\|`, even
inside a code span, so a `|` in code cuts the span in two.
"""
import math
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

EVIDENCE = re.compile(r"(?:paste/evidence|text-policy/docs/evidence|text-policy/coverage|paste/experiments)/")
# GitHub's content column is 1012 pixels wide; a character of text or code is about 8 pixels, and a
# cell has 27 pixels of padding and border.
COLUMN = 1012
CHARACTER = 8
PADDING = 27
MAX_LINES = 3

FENCE = re.compile(r"^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})(.*)")
SEPARATOR = re.compile(r"^ {0,3}\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)*\|?[ \t]*$")
LINK = re.compile(r"!?\[([^\]]*)\](?:\([^)]*\)|\[[^\]]*\])")
TAG = re.compile(r"<[^>\n]+>")


def split_cells(line):
    line = line.strip()
    line = line.removeprefix("|")
    if line.endswith("|") and not line.endswith("\\|"):
        line = line[:-1]
    return re.split(r"(?<!\\)\|", line)


def visible(cell):
    """What a reader sees of a cell."""
    cell = LINK.sub(r"\1", cell)
    cell = TAG.sub("", cell)
    return cell.replace("`", "").replace("**", "").replace("\\|", "|").strip()


def unclosed_code(text):
    """The offset of the first backtick string in `text` that no later string of the same length
    closes, or None. A backslash escapes the character after it outside a code span."""
    i = 0
    while i < len(text):
        if text[i] == "\\":
            i += 2
        elif text[i] == "`":
            run = len(text[i:]) - len(text[i:].lstrip("`"))
            close = re.compile(f"(?<!`)`{{{run}}}(?!`)").search(text, i + run)
            if close is None:
                return i
            i = close.end()
        else:
            i += 1
    return None


def prose_lines(lines):
    """Yield (line number, line) for every line outside code fences."""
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


def tables(lines):
    """Yield (first line number, rows of raw cell text) for every table outside code fences."""
    fence = ""
    i = 0
    while i < len(lines):
        match = FENCE.match(lines[i])
        if fence:
            if match and match[1].startswith(fence) and not match[2].strip():
                fence = ""
        elif match:
            fence = match[1]
        elif "|" in lines[i] and i + 1 < len(lines) and SEPARATOR.match(lines[i + 1]):
            start, rows = i, [split_cells(lines[i])]
            i += 2
            while i < len(lines) and lines[i].strip() and "|" in lines[i]:
                rows.append(split_cells(lines[i]))
                i += 1
            yield start + 1, rows
            continue
        i += 1


def lines_needed(rows):
    """The most lines any cell wraps onto and the shortfall of space, laying the table out like a browser."""
    columns = max(len(row) for row in rows)
    cells = [[row[c] if c < len(row) else "" for row in rows] for c in range(columns)]
    longest = [max(map(len, column)) * CHARACTER + PADDING for column in cells]
    word = [max((len(w) for text in column for w in text.split()), default=0) * CHARACTER + PADDING
            for column in cells]
    if sum(longest) <= COLUMN:
        return 1, 0
    if sum(word) > COLUMN:
        return None, sum(word) - COLUMN
    share = (COLUMN - sum(word)) / (sum(longest) - sum(word))
    widths = [w + (m - w) * share - PADDING for w, m in zip(word, longest)]
    worst = max(math.ceil(len(text) * CHARACTER / max(width, 1))
                for column, width in zip(cells, widths) for text in column)
    return worst, 0


def problems(text):
    lines = text.split("\n")
    for number, line in prose_lines(lines):
        at = unclosed_code(line)
        if at is not None:
            yield number, f"a code span does not close: {line[at:at + 40]!r}"
    for number, raw in tables(lines):
        for index, row in enumerate(raw):
            cut = next((cell.strip() for cell in row if unclosed_code(cell) is not None), None)
            if cut is not None:
                # The separator line follows the header row.
                yield number + index + (index > 0), f"a `|` cuts a code span in this row; write it as `\\|`: {cut[:40]!r}"
        rows = [[visible(cell) for cell in row] for row in raw]
        worst, overflow = lines_needed(rows)
        if worst is None:
            yield number, f"table does not fit GitHub's width: too many or too wide columns: {overflow} pixels wider than GitHub's {COLUMN}-pixel column even with every cell wrapped at its longest word"
        elif worst > MAX_LINES:
            yield number, f"table does not fit GitHub's width: a cell wraps onto {worst} lines (limit {MAX_LINES})"


def tracked_markdown():
    names = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z", "*.md"],
                           check=True, capture_output=True, text=True).stdout.split("\0")
    return [name for name in names if name and not EVIDENCE.match(name)]


def main(argv):
    names = argv or tracked_markdown()
    found = 0
    for name in names:
        path = Path(name) if argv else ROOT / name
        for number, message in problems(path.read_text(encoding="utf-8")):
            print(f"{name}:{number}: {message}")
            found += 1
    if found:
        print(f"{found} problem(s): a table that does not fit GitHub's width needs a heading or a list with bold "
              "labels for per-item prose (the Writing rules in AGENTS.md); a cut code span needs its closing "
              "backticks.", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
