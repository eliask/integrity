"""Print the local contexts of retained spans for review, with every non-ASCII scalar escaped.

The spans come from `text-inspect facts --results`; this script only slices the original text
at those byte offsets. It never prints raw corpus text, because real text can hold controls and
bidirectional characters that corrupt a terminal.

    uv run --offline --no-project python -I text-policy/tools/corpus/review.py \\
        --results target/corpus/results/flores.results.jsonl \\
        --samples target/corpus/flores200/prepared/multilingual-1.jsonl \\
        --feature rule/invisibles@1 --stratum pes_Arab
"""

import argparse
import json
import sys

CONTEXT = 12


def escape(text):
    """Printable ASCII stays; a backslash is doubled; every other scalar becomes <XXXX>."""
    out = []
    for ch in text:
        cp = ord(ch)
        if ch == "\\":
            out.append("\\\\")
        elif 0x20 <= cp < 0x7F:
            out.append(ch)
        else:
            out.append("<%04X>" % cp)
    return "".join(out)


def load_texts(paths, wanted):
    texts = {}
    for path in paths:
        with open(path, encoding="utf-8") as file:
            for line in file:
                record = json.loads(line)
                if record["id"] in wanted:
                    texts[record["id"]] = record["text"]
    return texts


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--results", required=True, nargs="+")
    parser.add_argument("--samples", required=True, nargs="+")
    parser.add_argument("--feature", required=True, help="feature ID, or a prefix ending in '/'")
    parser.add_argument("--stratum")
    parser.add_argument("--limit", type=int, default=40)
    args = parser.parse_args()

    def selected(feature):
        if args.feature.endswith("/"):
            return feature.startswith(args.feature)
        return feature == args.feature

    hits = []
    for path in args.results:
        with open(path, encoding="utf-8") as file:
            for line in file:
                result = json.loads(line)
                if args.stratum and result.get("stratum") != args.stratum:
                    continue
                for feature, start, end in result.get("spans", []):
                    if selected(feature):
                        hits.append((result["id"], feature, start, end))
    texts = load_texts(args.samples, {hit[0] for hit in hits})
    for sample, feature, start, end in hits[: args.limit]:
        data = texts[sample].encode("utf-8")
        before = data[:start].decode("utf-8")[-CONTEXT:]
        span = data[start:end].decode("utf-8")
        after = data[end:].decode("utf-8")[:CONTEXT]
        print(f"{sample} {feature} {start}..{end}")
        print(f"  {escape(before)} [[{escape(span)}]] {escape(after)}")
    if len(hits) > args.limit:
        print(f"... {len(hits) - args.limit} more", file=sys.stderr)


if __name__ == "__main__":
    main()
