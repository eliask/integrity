"""Fetch verified upstream inputs, then compare without writing to any service."""
import argparse
import ast
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from types import SimpleNamespace
from urllib.request import urlopen


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
TARGET = ROOT / "target"
X_VECTOR_TEST = ("cargo", "test", "--offline", "--locked", "-p", "text-policy", "--lib")
RAW = "https://raw.githubusercontent.com"
TWITTER = "twitter/twitter-text/65e7e00da383fb77f5ab7fe3c0dc26b724e14035"
ATP = "bluesky-social/atproto-interop-tests/056e5741bb330757205d6b16db5266fffcae937b"
BSKY = "bluesky-social/bsky/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a"
MASTODON = "mastodon/mastodon/653bf4a2b1fdd1933390c74d5f1b84ab5b2e567b"
DISCOURSE = "discourse/discourse/d452f325649fb2daae49cdc103180b10a3bd0f14"
ZULIP = "zulip/zulip/3bd23e7c55d85c36b6c018be8766410cc20a6521"
WIKI = "wikimedia/mediawiki/63da3569472b40c3be833d392b7ce1843a5cbf62"
TELEGRAM = "tdlib/telegram-bot-api/5df614c91dab8662cfbb24a501ec89949fdcfebb"
TDLIB = "tdlib/td/f10611ee1f03f91ddae8185483a1ccfd3d664668"
GITHUB = "github/rest-api-description/601d38e6d1ede5c41c063b66321f0fc997f75c3d"
GOOGLE = "googleapis/google-api-go-client/f1f1623ae591f34adc95b3f6879f26b44baf761f"
GEMS = "https://rubygems.org/gems"


def command(*args, **kwargs):
    return subprocess.run(args, cwd=ROOT, check=True, **kwargs)


def verify(data, expected, label):
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError(f"{label}: unexpected SHA-256")


def build_facets(scratch):
    debug = TARGET / "debug"
    exe = scratch / "facets"
    command("rustc", "--edition=2024", HERE / "facets.rs", "-L", f"dependency={debug / 'deps'}",
            "--extern", f"text_policy={debug / 'libtext_policy.rlib'}", "-o", exe)
    return exe


class Run:
    def __init__(self, scratch):
        self.scratch = scratch
        self.binary = TARGET / "debug/text-inspect"
        self.total = 0
        self.disagreements = 0

    def fetch(self, url, sha):
        path = self.scratch / url.rsplit("/", 1)[-1]
        with urlopen(url, timeout=30) as response:
            path.write_bytes(response.read())
        verify(path.read_bytes(), sha, url)
        return path

    def raw(self, repo, path, sha):
        return self.fetch(f"{RAW}/{repo}/{path}", sha)

    def cli(self, preset, text, *flags):
        if not re.fullmatch(r"[a-z0-9-]+@\d{4}-\d{2}", preset):
            raise ValueError(f"expected a dated preset ID, got {preset!r}")
        result = subprocess.run(
            [self.binary, "--json", "--dest", preset, "--input-bytes", "524288", *flags],
            input=text.encode(), capture_output=True, check=False,
        )
        if result.returncode not in (0, 1):
            raise RuntimeError(result.stderr.decode() or result.stdout.decode())
        report = json.loads(result.stdout)
        if report["preset"] != preset:
            raise ValueError(f"expected report for {preset}, got {report['preset']}")
        return report

    def compare(self, name, actual, expected):
        self.total += 1
        if actual != expected:
            self.disagreements += 1
            print(f"  {name}: got {actual!r}, upstream expects {expected!r}", flush=True)

    def ruby(self, kind, cases=None, includes=()):
        return json.loads(command(
            "ruby", *includes, HERE / "oracle.rb", kind, self.scratch,
            input=json.dumps(cases), text=True, stdout=subprocess.PIPE,
        ).stdout)


def x(run):
    run.raw(TWITTER, "conformance/validate.yml", "29fa1be663676f3d0bb0a67f393b32c15d92c5dd10db9be401bf7708d7c5b703")
    run.raw(TWITTER, "conformance/extract.yml", "2b4f65d43462eb9785785eb94b633d1eccf920d5047fa17d98a45ea219851c71")
    weights, urls = run.ruby("x")
    for row in weights:
        result = run.cli("x-post@2026-12", row["text"])
        expected = row["expected"]
        run.compare(row["description"], (result["destination_length"]["count"], result["status"] == "pass"),
                    (expected["weightedLength"], expected["valid"]))

    def span(field):
        if isinstance(field, str):
            return field.encode().hex()
        start, end = field["indices"]
        return f"{start}:{end}:{field['url'].encode().hex()}"

    lines = [row["text"].encode().hex() + "\t" + ",".join(map(span, row["expected"])) for row in urls]
    path = run.scratch / "x-urls.tsv"
    path.write_text("\n".join(lines) + "\n")
    env = os.environ | {"TEXT_POLICY_X_VECTORS": str(path)}
    report = subprocess.run(
        [*X_VECTOR_TEST, "twitter_text_url_vectors", "--", "--ignored", "--nocapture"],
        cwd=ROOT, env=env, text=True, capture_output=True, check=False,
    )
    if report.returncode:
        print(report.stdout, report.stderr, end="")
    counts = re.search(r"twitter-text URL vectors: (\d+) cases, (\d+) disagreements", report.stdout)
    if not counts or int(counts[1]) != len(urls):
        raise RuntimeError("X URL vectors did not run")
    run.total += int(counts[1])
    run.disagreements += int(counts[2])


def bluesky(run):
    schema = run.raw(BSKY, "lexicons/app/bsky/feed/post.json", "383935b9d8425c7a4be904da95e6ab5e94ceb5d07e073c0eb8f7d39213525ce4")
    record = run.raw(ATP, "lexicon/catalog/record.json", "d9513607eab8ca8d205f87ce3c9dffac363c8d3fec839c064f4d52a362f30b9a")
    good = run.raw(ATP, "lexicon/record-data-valid.json", "f8f700e93244c818cdeb87ee5f550fe7627c400f64adb85777e697407f66e0d5")
    bad = run.raw(ATP, "lexicon/record-data-invalid.json", "993f4ac90ae00c5feeef2a58a9d9734ebb7fd61e5a0ca595db1ecce52b499d2f")
    sdk = run.raw(BSKY, "packages/sdk/tests/rich-text.test.ts", "b00ab5fb966ee1fb9463d760638492a8b55253fb4c06d6ea9d34e7a7431bee90")
    post = json.loads(schema.read_bytes())["defs"]["main"]["record"]["properties"]["text"]
    props = json.loads(record.read_bytes())["defs"]["main"]["record"]["properties"]
    records = {row["name"]: row["data"] for path in (good, bad) for row in json.loads(path.read_bytes())}
    for key, limit, field, invalid in (
        ("lenString", "maxLength", "bytes", "string too long"),
        ("graphemeString", "maxGraphemes", "graphemes", "string too long (graphemes)"),
    ):
        for name in ("full", invalid):
            result = run.cli("bluesky-post@2026-12", records[name][key])
            actual = result["output_counts"][field] <= props[key][limit]
            run.compare(f"{key} {name}", actual, name == "full")
    for unit, atom in (("maxLength", "👨\u200d👩\u200d👧\u200d👧"), ("maxGraphemes", "e\u0301")):
        size = len(atom.encode()) if unit == "maxLength" else 1
        for extra in (0, 1):
            result = run.cli("bluesky-post@2026-12", atom * (post[unit] // size + extra))
            run.compare(f"{unit} plus {extra}", result["status"] == "pass", not extra)

    blocks = re.split(r"\n  it\('", sdk.read_text())
    lines = []
    for block in blocks:
        if block.startswith(("converts entities to facets correctly", "converts entity utf16 indices to facet utf8 indices")):
            text = re.search(r"text: '([^']*)'", block)[1]
            ranges = re.findall(r"byteStart: (\d+), byteEnd: (\d+)", block)
            lines.append(text + "\t" + ",".join(":".join(pair) for pair in ranges))
    if len(lines) != 2 or any(line.endswith("\t") for line in lines):
        raise RuntimeError("Bluesky facet vectors did not resolve")
    exe = build_facets(run.scratch)
    outcomes = command(exe, input="\n".join(lines) + "\n", text=True, stdout=subprocess.PIPE).stdout
    for i, outcome in enumerate(outcomes.splitlines(), 1):
        run.compare(f"SDK facet case {i}", outcome, "true")
    if len(outcomes.splitlines()) != len(lines):
        raise RuntimeError("Bluesky facet vectors did not run")


def mastodon(run):
    version = run.raw(MASTODON, ".ruby-version", "5e6d0de69c342ec48070e2bdd9c68fe4c7ae9d59a01d1e3d5ddbff022da32828").read_text().strip()
    ruby = command("ruby", "-e", "print RUBY_VERSION", text=True, stdout=subprocess.PIPE).stdout
    if ruby != version:
        raise ValueError(f"Mastodon comparison requires Ruby {version}, found {ruby}")
    for path, digest in (
        ("app/validators/status_length_validator.rb", "fd36566641a75b56bf33a9e33a6c28ef5e08f4ee2a62da1b068c924d4a6ef0bf"),
        ("app/lib/extractor.rb", "3c73027441cce8000a93f0d56ded3a296bdc9f82345ce37dc7d793fe8ab35ffe"),
        ("app/models/account.rb", "626271be083c4a042af55278f1a4a0952e0e6d11d9a2f6fc737607d8b6700d86"),
        ("app/services/post_status_service.rb", "3f61d6c6d5fb174b0cc1d61f9dedf89ea645cfbd8b394e551bb82d8db0b9387e"),
    ):
        run.raw(MASTODON, path, digest)
    includes = []
    for name, digest in (
        ("uts58-0.2.6", "8546e6cc8b7977c2a796a295109f1827e0ab61d157590877a3b9d9e6c44d78d4"),
        ("public_suffix-7.1.0", "065ce917c650e71ed3b79f29f950cc64bcec8bf360baf664e0d850a8f3d79db9"),
        ("simpleidn-0.3.0", "12ca730bed2f3db04d11e9bfd1bca3e11fb37f55b21eb2e9793fb5814bf54d03"),
    ):
        gem = run.fetch(f"{GEMS}/{name}.gem", digest)
        command("gem", "unpack", gem, "--target", run.scratch, stdout=subprocess.DEVNULL)
        includes.append(f"-I{run.scratch}/{name}/lib")
    long_url = "https://example.com/" + "a" * 482
    w500 = "w" * 500
    cases = [
        ("empty", "", "", False),
        ("500 clusters", "é" * 500, "", False),
        ("501 clusters", "e\u0301" * 501, "", False),
        ("combined overflow", "a" * 496, "hello", False),
        ("cross-field combining mark", "\u0301", "a" * 500, False),
        ("warning URL has ordinary weight", "https://example.com/abc", "", True),
        ("warning 501 clusters", "é" * 501, "", True),
        ("trim both fields", " \r a\t", " \tb\r ", False),
        ("body URL at the boundary", "a" * 476 + " https://example.com/path?q=1", "", False),
        ("body URL over the boundary", "a" * 477 + " https://example.com/path?q=1", "", False),
        ("bare domain", "example.com/abc", "", False),
        ("remote mention", "@a-name@example.com", "", False),
        ("unresolved remote mention", "@alice@invalid", "", False),
        ("connector before mention at the limit", "a" * 495 + "\u203f@a@invalid", "", False),
        ("combining mark before mention at the limit", "a" * 495 + "\u05b0@a@invalid", "", False),
        ("non-ASCII punctuation before mention at the limit", "a" * 495 + "—@a@invalid", "", False),
        ("overlong mention domain", "@alice@" + "a" * 254, "", False),
        ("excessively long URL", "https://example.com/" + "a" * 4100, "", False),
        ("international HTTP host", "https://例子.中国/说明", "", False),
        ("scheme after CJK text", "資料http://example.com/notes", "", False),
        ("bare public suffix", "https://co.uk/example", "", False),
        ("bare public suffix near the limit", "a" * 477 + " https://co.uk/example", "", False),
        ("punycode TLD", "https://xn--e1afmkfd.xn--p1ai/path", "", False),
        ("unbalanced path opener", "https://example.com/(unfinished", "", False),
        ("Unicode 18 combining mark", "א\u05c8" * 251, "", True),
        ("Unicode 17 pictographic range", "\U0001f7f1\u200d😀", "", True),
        ("promoted warning URL", "", long_url, False),
        ("quote keeps warning separate", "", long_url, False, True),
        ("NUL body suppresses promotion before strip", "\0", long_url, False),
        ("Unicode blank body promotes warning", "\u2003", w500, False),
        ("Unicode blank body promotes warning URL", "\u2003", long_url, False),
        ("Unicode blank quote body counts as empty", "\u2003", w500, False, True),
        ("Unicode blank warning counts in its own field", "", "\u2003", False),
    ]
    graphemes = run.fetch(
        "https://www.unicode.org/Public/17.0.0/ucd/auxiliary/GraphemeBreakTest.txt",
        "e2d134d2c52919bace503ebb6a551c1855fe1a1faec18478c78fff254a1793ec",
    )
    for i, line in enumerate(graphemes.read_text().splitlines(), 1):
        tokens = line.partition("#")[0].split()
        if tokens:
            text = "".join(chr(int(cp, 16)) for cp in tokens[1::2])
            # Keep Ruby's strip from removing edge scalars before segmentation.
            cases.append((f"Unicode 17 grapheme test line {i}", f"|{text}|", "", True))
    expected = run.ruby("mastodon", [case[1:] for case in cases], includes)
    for (name, body, warning, warning_only, *quote), reference in zip(cases, expected, strict=True):
        if warning_only:
            result = run.cli("mastodon-content-warning@2026-12", body)
        else:
            flags = ("--mastodon-quote",) if quote else ()
            result = run.cli("mastodon-status@2026-12", body, "--content-warning", warning, *flags)
        run.compare(name, [result["destination_length"]["count"], result["status"] == "pass"], reference)


def discourse(run):
    run.raw(DISCOURSE, "config/site_settings.yml", "093dd3306b6ccca19efd45b21b961d5966b19f0ba7b54933524f0d23909dd02d")
    run.raw(DISCOURSE, "lib/validators/topic_title_length_validator.rb", "cde6628b07e5bf599264bef474cadb390a9f84129a40460b2d9f059b00c08491")
    run.raw(DISCOURSE, "lib/validators/stripped_length_validator.rb", "c54c0291aaf73d67d8b918adf24892ea34c56c6a304f0323c65d716fb87c5251")
    cases = [
        (preset, text)
        for preset, lower, upper in (
            ("discourse-topic-title@2026-12", 15, 255), ("discourse-pm-title@2026-12", 2, 255),
            ("discourse-first-post@2026-12", 20, 32_000), ("discourse-reply@2026-12", 20, 32_000),
            ("discourse-pm-body@2026-12", 10, 32_000),
        )
        for text in ("😀" * (lower - 1), "😀" * lower, "a" * upper, "a" * (upper + 1))
    ]
    cases += [("discourse-first-post@2026-12", text) for text in (
        "a" * 18 + "... ,,,", "a" * 18 + ":wave::skin:",
        "a" * 19 + "<!--hidden-->", "a" * 18 + "<!--\nkept-->", "a" * 19 + " \n",
        "<!--x--> " + "a" * 15 + ":hello:", "<!--x-->  é:abc:", "\u00a0" * 20,
    )]
    for (preset, text), expected in zip(cases, run.ruby("discourse", cases), strict=True):
        run.compare(f"{preset}, {len(text)} scalars", run.cli(preset, text)["status"] == "pass", expected)


def zulip(run):
    def load(path, names, context):
        module = ast.parse(path.read_text())
        module.body = [node for node in module.body if (
            getattr(node, "name", None) in names or isinstance(node, ast.Assign)
            and any(isinstance(target, ast.Name) and target.id in names for target in node.targets)
        )]
        exec(compile(module, str(path), "exec"), context)

    message = run.raw(ZULIP, "zerver/lib/message.py", "e886c8ba62e93c2104e196330d4b3ae6a3fb52aec3e8e2a14cc884992c2c44ed")
    strings = run.raw(ZULIP, "zerver/lib/string_validation.py", "d42ddda2db079d61e4a4a0e02897671e05d4317aeb85981ff8290f6223438c22")
    settings = run.raw(ZULIP, "zproject/default_settings.py", "36808d4e63e271c0e5263f0935a54aa4e96e0e48df11ac9c80b12c720a15db09")
    constants = run.raw(ZULIP, "zerver/models/constants.py", "af66595b3a672f45a1a32ffd3f164ffa735fe19a46807525773d56a1d3ae9a9e")
    import unicodedata
    context = {"JsonableError": ValueError, "_": str, "unicodedata": unicodedata}
    load(settings, {"MAX_MESSAGE_LENGTH"}, context)
    load(constants, {"MAX_TOPIC_NAME_LENGTH"}, context)
    context["settings"] = SimpleNamespace(MAX_MESSAGE_LENGTH=context["MAX_MESSAGE_LENGTH"])
    load(message, {"TOPIC_TRUNCATION_MESSAGE", "truncate_content", "normalize_body", "truncate_topic"}, context)
    load(strings, {"unicode_non_chars", "is_character_printable", "check_string_is_printable", "check_stream_topic"}, context)
    for text in ("", " \u001c", "a\0b", "\n😀\r ", "😀" * 10_000, "a" * 10_001, "a" * 9999 + "😀 ",
                 "note\n[message truncated]"):
        try:
            expected = context["normalize_body"](text) == text.rstrip().lstrip("\n")
        except ValueError:
            expected = False
        run.compare(f"message with {len(text)} scalars", run.cli("zulip-message@2026-12", text)["status"] == "pass", expected)
    for text in ("", "   a  ", "😀" * 60, " " + "😀" * 61, "a\u007fb", "a\ufdd0b", "\tu\t", "a" * 60 + "   b"):
        topic = text.strip()
        try:
            context["check_stream_topic"](topic)
            expected = context["truncate_topic"](topic) == topic
        except ValueError:
            expected = False
        run.compare(f"topic with {len(text)} scalars", run.cli("zulip-topic@2026-12", text)["status"] == "pass", expected)


def mediawiki(run):
    vectors = run.raw(WIKI, "tests/phpunit/includes/Title/TitleParserTest.php",
                      "13480f66f08049b3b18837587a64c8d0244bfc0dbfc0e2f2ef73ae8742495664").read_text()
    boundaries = re.findall(r"'(25[56]) chars long' => \[\s*(new TitleValue|null).*?NS_MAIN, str_repeat\( 'A', (\d+) \)", vectors, re.S)
    bad = vectors.split("// Bad characters forbidden regardless of wgLegalTitleChars", 1)[1]
    bad = bad.split("// Namespace prefix without actual title", 1)[0]
    invalid = re.findall(r"^\s*\[ '([^']*)' \],$", bad, re.M)
    invalid = [key for key in invalid if not key.startswith("Talk:")]
    if len(boundaries) != 2 or len(invalid) != 21:
        raise RuntimeError("MediaWiki local-key vectors did not resolve")
    for label, valid, size in boundaries:
        run.compare(label, run.cli("mediawiki-title@2026-12", "A" * int(size))["status"] == "pass", valid != "null")
    for key in invalid:
        run.compare(key, run.cli("mediawiki-title@2026-12", key)["status"] == "pass", False)
    canonical = re.search(r"'User:::1', NS_MAIN, 'de',\s+new TitleValue\( NS_USER, '([^']+)'", vectors)[1]
    run.compare("normalized IPv6 user key", run.cli("mediawiki-title@2026-12", canonical)["status"] == "pass", True)


def telegram(run):
    source = run.raw(TELEGRAM, "telegram-bot-api/Client.cpp", "e9f7549116ac31fdfe7a66d49265aa482133c24309aea9aa088c7aa820f27cd6").read_text()
    entities = run.raw(TDLIB, "td/telegram/MessageEntity.cpp", "4938d5cf8ad18e7d859bb5b634d49511a85c1670a394bfc66bc2ee1be9cf7a9d").read_text()
    content = run.raw(TDLIB, "td/telegram/MessageContent.cpp", "44b928f05fad26b835aceb0907db4b4f13fc138485b3fce58e845b90470af6fc").read_text()
    options = run.raw(TDLIB, "td/telegram/OptionManager.cpp", "f59baeb8680c72819ea5e2aa35f3688db88aa9c83cdce809249ce63c129e5c8f").read_text()
    if ("entities, allow_empty, allow_empty && is_bot," not in entities
            or "extract_input_caption(input_message_content), is_bot, true," not in content
            or 'utf8_length(caption.text)) > G()->get_option_integer("message_caption_length_max")' not in content):
        raise ValueError("TDLib bot caption cleanup or length rule did not match")
    byte_limit = 1 << int(re.search(r"text.size\(\) > \(1 << (\d+)\)", source)[1])
    for preset, field, low in (
        ("telegram-message@2026-12", "message_text_length_max", 1),
        ("telegram-caption@2026-12", "message_caption_length_max", 0),
    ):
        high = int(re.search(rf'set_default_integer_option\("{field}", (\d+)\);', options)[1])
        for size in (0, 1, high, high + 1):
            result = run.cli(preset, "😀" * size)
            run.compare(f"{preset} {size} scalars", result["status"] == "pass", low <= size <= high)
        for size in (byte_limit, byte_limit + 1):
            result = run.cli(preset, "a" + "\r" * (size - 1))
            run.compare(f"{preset} {size} raw bytes", result["status"] == "pass", size <= byte_limit)
        for size in (high, high + 1):
            # TDLib keeps nonbreaking spaces in bot captions and refuses all-blank messages.
            count = size if low == 0 else 0
            result = run.cli(preset, "\u00a0" * size)
            run.compare(f"{preset} {size} nonbreaking spaces",
                        (result["destination_length"]["count"], result["status"] == "pass"),
                        (count, low <= count <= high))


def youtube(run):
    discovery = run.raw(GOOGLE, "youtube/v3/youtube-api.json",
                        "d05235eb712772be68f461427e20187074ebc5b16b6d62aa6b395aff792e647e")
    snippet = json.loads(discovery.read_bytes())["schemas"]["VideoSnippet"]["properties"]
    title = int(re.search(r"maximum length of (\d+) characters", snippet["title"]["description"])[1])
    tags = int(re.search(r"maximum total length of (\d+) characters", snippet["tags"]["description"])[1])
    tag_max = int(re.search(r"tags longer than (\d+) characters", snippet["tags"]["description"])[1])
    for extra in (0, 1):
        run.compare(f"title plus {extra}",
                    run.cli("youtube-title@2026-12", "A" * (title + extra))["status"] == "pass", not extra)
    # The upload contract's byte limit is checked in CI. The snapshot specifies characters.
    for field, preset in (("title", "youtube-title@2026-12"), ("description", "youtube-description@2026-12")):
        for c in "<>":
            if f"`{c}`" not in snippet[field]["description"]:
                raise RuntimeError("YouTube angle-bracket requirement changed")
            run.compare(f"{field} {c}", run.cli(preset, "a" + c + "b")["status"] == "pass", False)
    for tag_list in (
        ["night sky", "stars"], ["aa", "bb"], [str(i) + "x" * 98 for i in range(5)],
        ["night sky", "stars", "mars"], ["dup", "dup"], ["a", "bb"], ["é"], ["a" * (tag_max + 1)],
    ):
        expected = len(",".join(f'"{tag}"' if " " in tag else tag for tag in tag_list))
        retained = len(set(tag_list)) == len(tag_list) and all(
            len(tag) <= tag_max and not (len(tag) == 1 and ord(tag) <= 0xFF) for tag in tag_list
        )
        result = run.cli("youtube-tags@2026-12", "\n".join(tag_list))
        run.compare("tag list", (result["destination_length"]["count"], result["status"] == "pass"),
                    (expected, expected <= tags and retained))


def github(run):
    path = run.raw(GITHUB, "descriptions/api.github.com/api.github.com.json",
                   "2416877efde6bf2f16ef36f90bc1694feb9c30c524255f1d75e42c90746f6ff5")
    paths = json.loads(path.read_bytes())["paths"]
    for preset, method, endpoint, field, schema_only in (
        ("github-issue-title@2026-12", "post", "/issues", "title", False),
        ("github-issue-body@2026-12", "post", "/issues", "body", False),
        ("github-issue-edit-body@2026-12", "patch", "/issues/{issue_number}", "body", True),
        ("github-pr-title@2026-12", "post", "/pulls", "title", True),
        ("github-pr-body@2026-12", "post", "/pulls", "body", False),
        ("github-comment@2026-12", "post", "/issues/{issue_number}/comments", "body", True),
        ("github-review-comment@2026-12", "post", "/pulls/{pull_number}/comments", "body", True),
    ):
        schema = paths["/repos/{owner}/{repo}" + endpoint][method]["requestBody"]["content"]["application/json"]["schema"]
        prop = schema["properties"][field]
        accepts_string = prop.get("type") == "string" or {"type": "string"} in prop.get("oneOf", [])
        cases = {"ordinary text": "A new draft"}
        if schema_only:
            if {"minLength", "maxLength", "pattern"} & prop.keys():
                raise ValueError(f"{preset}: the schema constrains strings")
            cases.update({"empty text": "", "whitespace only": " "})
        for label, text in cases.items():
            run.compare(f"{preset} {label}", run.cli(preset, text)["status"] == "pass", accepts_string)


def main():
    checks = (mastodon, discourse, zulip, mediawiki, telegram, youtube, github, x, bluesky)
    parser = argparse.ArgumentParser(description=__doc__)
    names = {check.__name__ for check in checks}
    parser.add_argument("site", nargs="*", help="one of " + ", ".join(sorted(names)))
    parser.add_argument("--build-only", action="store_true", help="compile Rust helpers offline without comparing")
    args = parser.parse_args()
    selected = set(args.site) or names
    if unknown := selected - names:
        parser.error("unknown destination " + ", ".join(sorted(unknown)))
    TARGET.mkdir(exist_ok=True)
    env = os.environ | {"CARGO_TARGET_DIR": str(TARGET)}
    command("cargo", "build", "--locked", "--offline", "-p", "text-policy", "--lib", "--bin", "text-inspect", env=env)
    if args.build_only:
        if "bluesky" in selected:
            with tempfile.TemporaryDirectory(prefix="preset-conformance.", dir=TARGET) as scratch:
                build_facets(Path(scratch))
        if "x" in selected:
            # x-vectors.rs uses the crate's private URL extractor as a unit test.
            command(*X_VECTOR_TEST, "--no-run", env=env)
        return 0
    failed = False
    for check in checks:
        if check.__name__ not in selected:
            continue
        with tempfile.TemporaryDirectory(prefix="preset-conformance.", dir=TARGET) as scratch:
            run = Run(Path(scratch))
            try:
                check(run)
            except (OSError, RuntimeError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
                print(f"{check.__name__}: {error}", flush=True)
                failed = True
            print(f"{check.__name__}: {run.total} cases, {run.disagreements} disagreements", flush=True)
            failed |= run.disagreements != 0
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
