"""Verify the single-source policy catalogue and the coverage dispositions, and regenerate docs
tables, the library's catalogue text, the debugger's catalogue examples and the coverage audit
tables."""

import argparse
import json
import re
import sys
import tomllib
import unicodedata
from difflib import unified_diff
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
CATALOGUE_TOML = ROOT / "text-policy/catalogue.toml"
POLICIES_MD = ROOT / "text-policy/docs/policies.md"
RUST_IDS = ROOT / "text-policy/src/ids.rs"
RUST_PACKS = ROOT / "text-policy/src/profile/repertoire.rs"
LIBRARY_RS = "text-policy/src/generated_catalogue.rs"
DEBUGGER_RS = "text-policy-debugger/src/generated_catalogue.rs"
REVIEW_RS = "text-policy/src/inspection/review.rs"
COMMAND = "uv run --offline --no-project python -I scripts/check-policy-catalogue.py"

TABLE_MARKER = re.compile(
    r"(<!-- BEGIN TABLE: ([a-z-]+) -->\n).*?(\n<!-- END TABLE: \2 -->)",
    re.S,
)
FENCE = re.compile(r"^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})(.*)")
HEADING = re.compile(r"^(#{1,6})\s+(.*?)\s*#*\s*$")
BANNED_UI_RE = re.compile(
    r"\b(?:worker|epoch|snapshot|LRU|preflight)\b|\brun-\d+|@\d+\b|\(absent\)",
    re.I,
)

# Keys a rule entry may have; a stale or misspelled key fails instead of being ignored.
RULE_KEYS = {
    "id",
    "title",
    "content_label",
    "summary",
    "next_step",
    "noun",
    "found",
    "description",
    "repair_effect",
    "docs_data",
    "doc_target",
    "examples",
    "location",
    "witness",
    "witness_span",
}
# Keys every rule entry and the repertoire need: the catalogue table's Location column and its
# example, which text-policy/tests/catalogue_locations.rs checks against the engine.
LOCATION_KEYS = ("location", "witness", "witness_span")
WITNESS_ESCAPE = re.compile(r'\\u\{([0-9A-F]{4,6})\}|\\([nrt"\\])')
# The repertoire is a field parameter rather than a rule in the field lists, so the catalogue
# states its action in the field table.
REPERTOIRE_DOC_KEYS = (RULE_KEYS - {"next_step", "noun", "found"}) | {"docs_field_action"}

# The reasons that are not a rule, each `kind:member` as the record spells it; the library maps every
# reason, resource and check it reports to one of these, so a missing entry fails its build.
REASON_IDS = [
    "repertoire:outside_repertoire",
    # A finding's explanation for an emoji outside the packs.
    "repertoire:emoji",
    "repertoire:unsupported_spelling",
    "repertoire:invalid_mark_sequence",
    "repertoire:ideographic_space_context",
    "repair_conflict:still_matches",
    "repair_conflict:changes_grapheme_segmentation",
    # The explanation of that conflict for a character a line-end trim would attach to another.
    "repair_conflict:attached_after_whitespace",
    "limit:max",
    "limit:min",
    "invalid_encoding:invalid_utf8",
    "invalid_encoding:unpaired_high_surrogate",
    "invalid_encoding:unpaired_low_surrogate",
    "invalid_encoding:odd_utf16_byte_length",
    "resource:input",
    "resource:output",
    "resource:storage",
    # A finding's explanation for a rule's match of U+FEFF at the start of the input.
    "signature:byte_order_mark",
    # And for its match of U+FEFF anywhere else, inside the text.
    "signature:byte_order_mark_inside_text",
    # And for a control rule's match of a C1 control (U+0080..=U+009F).
    "match:c1_control",
    # A finding's explanation for invisibles's two contextual match kinds.
    "match:mark_after_joiner",
    "match:repeated_word_break",
    # And for the joiners and zero-width spaces of spellings whose purpose is unresolved.
    "match:virama_joiner_pair",
    "match:chillu_non_joiner",
    "match:virama_zero_width_space",
    "match:ol_chiki_non_joiner",
    "match:sinhala_vowel_sign_non_joiner",
]
# Checks in the order admission runs them, and units in the order of a policy string's limits.
CHECK_IDS = ["repairs", "rules", "normalization", "limits"]
UNIT_IDS = ["bytes", "scalars", "utf16", "graphemes"]
SECTION_KEYS = {
    "reasons": {"id", "explanation", "next_step", "noun", "found"},
    "review_reasons": {"id", "explanation", "next_step", "noun", "found"},
    "checks": {"id", "title", "explanation"},
    "units": {"id", "title", "explanation"},
}

# Row order of the "Field profiles" table in policies.md: every rule some field selects, and the
# repertoire. The actions come from the field rule lists in policy.rs.
FIELD_TABLE_ORDER = [
    "cr",
    "soft-hyphens",
    "paste-debris",
    "word-joiners",
    "space-variants",
    "ideographic-space",
    "hyphen-variants",
    "apostrophe-variants",
    "latin-ligatures",
    "non-nfc",
    "repertoire",
    "direction-overrides",
    "direction-isolates",
    "direction-embeddings",
    "direction-marks",
    "invisibles",
    "controls-except-tab-lf",
    "controls-except-lf",
    "source-controls",
    "tag-payloads",
    "private-use",
    "unassigned",
    "object-replacements",
    "replacement-characters",
    "nonstandard-separators",
    "detached-marks",
    "excessive-marks",
    "blank",
    "blank-substitutes",
    "line-end-whitespace",
    "outer-whitespace",
    "line-breaks",
    "repeated-spaces",
    "styled-alphanumerics",
    "mixed-script-words",
]
# How the field table names each field when only some fields select a rule.
FIELD_TABLE_SCOPE = {"prose": "prose", "label": "labels", "source": "source text"}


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


def md_anchors(path: Path) -> set[str]:
    seen = {}
    found = set()
    fence = ""
    for line in path.read_text(encoding="utf-8").splitlines():
        m_fence = FENCE.match(line)
        if fence:
            if m_fence and m_fence[1].startswith(fence) and not m_fence[2].strip():
                fence = ""
            continue
        if m_fence:
            fence = m_fence[1]
            continue
        m_head = HEADING.match(line)
        if not m_head:
            continue
        base = slug(m_head.group(2))
        cnt = seen.get(base, 0)
        found.add(base if cnt == 0 else f"{base}-{cnt}")
        seen[base] = cnt + 1
    return found


def parse_id_match_map(src: str, enum_name: str) -> dict[str, str]:
    """Read `<enum_name>::Variant => "id@N"` from `pub const fn as_str` (not `family`)."""
    as_str = src.split("pub const fn as_str", 1)[1].split("\n    }", 1)[0]
    return dict(re.findall(rf'{enum_name}::(\w+)\s*=>\s*"([^"\n]+)"', as_str))


def parse_rust_presets(policy_src: str) -> list[str]:
    if "impl PresetId {" not in policy_src:
        raise ValueError("missing PresetId impl in policy.rs")
    impl_block = policy_src.split("impl PresetId {", 1)[1]
    block = impl_block.split("pub const ALL: &'static [Self] = &[", 1)[1].split("];", 1)[0]
    consts = re.findall(r"Self::(\w+)", block)
    matches = parse_id_match_map(impl_block, "PresetIdInner")
    const_map = dict(
        re.findall(r"pub const (\w+): Self = Self\(PresetIdInner::(\w+)\);", impl_block)
    )
    return [matches[const_map[c]] for c in consts]


def parse_rust_preset_consts(policy_src: str) -> dict[str, str]:
    """Map each exact preset ID (e.g. "prose@1") to its Rust constant name (e.g. "PROSE")."""
    impl_block = policy_src.split("impl PresetId {", 1)[1]
    matches = parse_id_match_map(impl_block, "PresetIdInner")
    const_map = dict(
        re.findall(r"pub const (\w+): Self = Self\(PresetIdInner::(\w+)\);", impl_block)
    )
    return {matches[inner]: const for const, inner in const_map.items()}


def parse_rust_packs(packs_src: str) -> list[str]:
    impl_block = packs_src.split("impl PackId {", 1)[1]
    block = impl_block.split("pub const ALL: &'static [Self] = &[", 1)[1].split("];", 1)[0]
    consts = re.findall(r"Self::(\w+)", block)
    matches = parse_id_match_map(impl_block, "PackIdInner")
    const_map = dict(
        re.findall(r"pub const (\w+): Self = Self\(PackIdInner::(\w+)\);", impl_block)
    )
    return [matches[const_map[c]] for c in consts]


def parse_rust_rules(ids_src: str) -> dict[str, dict]:
    block = ids_src.split("pub const ALL: &'static [Self] = &[", 1)[1].split("];", 1)[0]
    consts = re.findall(r"Self::(\w+)", block)
    const_map = dict(
        re.findall(r"pub const (\w+): Self = Self\(RuleIdInner::(\w+)\);", ids_src)
    )
    desc_re = re.compile(
        r'RuleIdInner::(\w+)\s*=>\s*&RuleDescriptor\s*\{\s*'
        r'id:\s*"([^"\n]+)",[^}]*?'
        r'repair_priority:\s*(Some|None)\b',
        re.S,
    )
    by_inner = {}
    for m in desc_re.finditer(ids_src):
        inner, rule_id, repair = m.groups()
        by_inner[inner] = {"id": rule_id, "supports_repair": repair == "Some"}
    ordered = {}
    for c in consts:
        meta = by_inner[const_map[c]]
        ordered[meta["id"]] = meta
    return ordered


def parse_rust_field_rules(policy_src: str, ids_src: str) -> dict[str, dict[str, str]]:
    """Each preset's rules and actions ("reject" or "repair"), from the preset rule lists in policy.rs."""
    preset_ids = parse_id_match_map(policy_src.split("impl PresetId {", 1)[1], "PresetIdInner")
    rule_ids = dict(re.findall(r'RuleIdInner::(\w+)\s*=>\s*&RuleDescriptor\s*\{\s*id:\s*"([^"\n]+)"', ids_src))
    rule_consts = {
        const: rule_ids[inner]
        for const, inner in re.findall(r"pub const (\w+): Self = Self\(RuleIdInner::(\w+)\);", ids_src)
    }
    lists = dict(re.findall(r"const (\w+): &\[\(RuleId, Action\)\] = &\[(.*?)\];", policy_src, re.S))
    fields = {}
    for inner, list_name in re.findall(r"PresetIdInner::(\w+) => (\w+_RULES),", policy_src):
        entries = re.findall(r"\(RuleId::(\w+), Action::(Reject|Repair)\)", lists[list_name])
        if not entries:
            raise ValueError(f"policy.rs: no rule entries in {list_name}")
        fields[preset_ids[inner]] = {rule_consts[rule]: action.lower() for rule, action in entries}
    if set(fields) != set(preset_ids.values()):
        raise ValueError(f"policy.rs: rule lists for {sorted(fields)}, presets are {sorted(preset_ids.values())}")
    return fields



# Reserved names that no rule, pack or preset may take (bare or as the family name before @N).
RESERVED_NAMES = frozenset({"any", "bytes", "scalars", "utf16", "graphemes", "bom"})
DEF_ID_RE = re.compile(r"^[a-z][a-z0-9]*(?:-[a-z0-9]+)*@[1-9][0-9]*$")
SCALAR_LIKE_RE = re.compile(r"^u[0-9a-f]+$")
TP_VERSION_RE = re.compile(r"^tp[0-9]+$")


def family_name(ident: str) -> str:
    return ident.split("@", 1)[0]


def check_definition_names(presets: set[str], packs: set[str], rules: set[str], review_ids: list[str], reason_ids: list[str]) -> None:
    """Enforce the policy-string naming invariants across presets, packs, rules, and review reasons."""
    preset_families = set()
    pack_families = set()
    for kind, ids, families in (
        ("preset", presets, preset_families),
        ("pack", packs, pack_families),
        ("rule", rules, set()),
    ):
        for ident in sorted(ids):
            if ":" in ident:
                raise ValueError(f"{kind} {ident!r} must not contain a kind: prefix")
            if not DEF_ID_RE.fullmatch(ident):
                raise ValueError(f"{kind} {ident!r} must be exact name@N with N >= 1")
            base = family_name(ident)
            if base in RESERVED_NAMES:
                raise ValueError(f"{kind} {ident!r} uses reserved name {base!r}")
            if SCALAR_LIKE_RE.fullmatch(base):
                raise ValueError(f"{kind} {ident!r} collides with scalar span syntax")
            if TP_VERSION_RE.fullmatch(base):
                raise ValueError(f"{kind} {ident!r} collides with policy marker tpN")
            families.add(base)
    overlap = sorted(preset_families & pack_families)
    if overlap:
        raise ValueError(f"presets and packs share names: {overlap}")
    for rid in review_ids:
        if not rid.startswith("review:"):
            raise ValueError(f"review reason {rid!r} must carry the review: prefix")
    for label, a, b in (
        ("rules and reasons", rules, set(reason_ids)),
        ("rules and review reasons", rules, set(review_ids)),
        ("reasons and review reasons", set(reason_ids), set(review_ids)),
    ):
        shared = sorted(a & b)
        if shared:
            raise ValueError(f"{label} share IDs: {shared}")


def check_plain_ui_text(val: str, ctx: str, *, allow_empty: bool = False) -> str:
    if not isinstance(val, str):
        raise ValueError(f"{ctx}: expected string")
    if not allow_empty and not val.strip():
        raise ValueError(f"{ctx}: must be nonempty")
    if any(ch in "|\u2028\u2029" or unicodedata.category(ch) in {"Cc", "Cf", "Cs"} for ch in val):
        raise ValueError(f"{ctx}: contains raw control or pipe character: {val!r}")
    if m := BANNED_UI_RE.search(val):
        raise ValueError(f"{ctx}: contains disallowed implementation token {m[0]!r}: {val!r}")
    return val


# Words readers skim past when they tell two labels apart.
FILLER_WORDS = {"a", "all", "an", "other", "the"}


def reader_key(label: str) -> tuple[str, ...]:
    """What a reader tells a label apart by: its words, without parentheticals or filler words."""
    words = re.findall(r"[^\W_]+", re.sub(r"\([^)]*\)", " ", label.lower()))
    return tuple(word for word in words if word not in FILLER_WORDS)


def check_distinct(labels: dict[str, str], ctx: str) -> None:
    """Labels shown side by side must read differently, not just differ as strings."""
    seen: dict[tuple[str, ...], str] = {}
    for item_id, label in labels.items():
        key = reader_key(label)
        if key in seen:
            raise ValueError(
                f"{ctx}: {seen[key]} {labels[seen[key]]!r} and {item_id} {label!r} read the same; "
                "make them differ in more than filler words or a parenthetical"
            )
        seen[key] = item_id


def check_doc_target(target: str, ctx: str, root: Path) -> None:
    if not isinstance(target, str) or "#" not in target:
        raise ValueError(f"{ctx}: doc_target must be 'path#anchor' (got {target!r})")
    rel_path, _, anchor = target.partition("#")
    doc_path = (root / rel_path).resolve()
    if not doc_path.is_file():
        raise ValueError(f"{ctx}: doc_target file does not exist: {rel_path}")
    if anchor not in md_anchors(doc_path):
        raise ValueError(f"{ctx}: doc_target heading anchor #{anchor} missing in {rel_path}")


def validate_examples(examples, ctx: str, *, expected_rule_or_rep: str | None = None) -> None:
    if not isinstance(examples, list) or not examples:
        raise ValueError(f"{ctx}: examples must be a nonempty list")
    kinds = {ex.get("kind") for ex in examples}
    if not {"positive", "negative"}.issubset(kinds):
        raise ValueError(f"{ctx}: must provide at least one positive and one negative example")
    seen_ids = set()
    for ex in examples:
        ex_id = ex.get("id", "")
        if not ex_id or ex_id in seen_ids:
            raise ValueError(f"{ctx}: duplicate or empty example id {ex_id!r}")
        seen_ids.add(ex_id)
        check_plain_ui_text(ex.get("label", ""), f"{ctx}.{ex_id}.label")
        check_plain_ui_text(ex.get("note", ""), f"{ctx}.{ex_id}.note")
        text_val = ex.get("text")
        if not isinstance(text_val, str):
            raise ValueError(f"{ctx}.{ex_id}.text must be a string")
        verdict = ex.get("expect_verdict")
        if verdict not in {"pass", "refuse"}:
            raise ValueError(f"{ctx}.{ex_id}: invalid expect_verdict {verdict!r}")
        if verdict == "pass" and not isinstance(ex.get("expect_accepted"), str):
            raise ValueError(f"{ctx}.{ex_id}: pass example requires expect_accepted")
        if verdict == "refuse":
            if ex.get("expect_refusal") not in {"rule", "min-limit-not-met", "max-limit-exceeded"}:
                raise ValueError(f"{ctx}.{ex_id}: refuse example requires valid expect_refusal")
            span = ex.get("expect_span")
            if not (isinstance(span, list) and len(span) == 2 and all(isinstance(x, int) and x >= 0 for x in span) and span[0] <= span[1]):
                raise ValueError(f"{ctx}.{ex_id}: refuse example requires valid [start, end] expect_span")
            if ex.get("expect_refusal") == "rule":
                rule_id = ex.get("expect_rule")
                if not isinstance(rule_id, str) or not rule_id:
                    raise ValueError(f"{ctx}.{ex_id}: rule refusal requires expect_rule")
                if expected_rule_or_rep and expected_rule_or_rep == "repertoire":
                    if rule_id != "repertoire":
                        raise ValueError(f"{ctx}.{ex_id}: pack negative example should test repertoire")


def unescape_witness(shown: str, ctx: str) -> str:
    """The text a witness spells with Rust string escapes: printable ASCII, `\\u{XXXX}` with
    uppercase hex, `\\n`, `\\r`, `\\t`, `\\"` and `\\\\`."""
    if not all(" " <= ch <= "~" for ch in shown):
        raise ValueError(f"{ctx}: spell the witness in printable ASCII with escapes: {shown!r}")
    out, at = [], 0
    for m in WITNESS_ESCAPE.finditer(shown):
        if "\\" in shown[at : m.start()] or '"' in shown[at : m.start()]:
            raise ValueError(f"{ctx}: unknown escape or bare quote in {shown!r}")
        out.append(shown[at : m.start()])
        out.append(chr(int(m.group(1), 16)) if m.group(1) else {"n": "\n", "r": "\r", "t": "\t"}.get(m.group(2), m.group(2)))
        at = m.end()
    if "\\" in shown[at:] or '"' in shown[at:]:
        raise ValueError(f"{ctx}: unknown escape or bare quote in {shown!r}")
    out.append(shown[at:])
    return "".join(out)


def check_location(r: dict, ctx: str) -> None:
    """The Location column's text and its example: a range inside the witness, on scalar edges."""
    for key in LOCATION_KEYS:
        if key not in r:
            raise ValueError(f"{ctx}: missing {key}")
    location = r["location"]
    if not isinstance(location, str) or not location.strip() or location.endswith(".") or "|" in location:
        raise ValueError(f"{ctx}.location: a nonempty phrase without a final period or pipe")
    text = unescape_witness(r["witness"], f"{ctx}.witness").encode("utf-8")
    span = r["witness_span"]
    if not (isinstance(span, list) and len(span) == 2 and all(isinstance(x, int) for x in span)):
        raise ValueError(f"{ctx}.witness_span must be [start, end]")
    start, end = span
    if not 0 <= start < end <= len(text):
        raise ValueError(f"{ctx}.witness_span {span} is not a nonempty range of {len(text)} bytes")
    for edge in span:
        if edge < len(text) and text[edge] & 0xC0 == 0x80:
            raise ValueError(f"{ctx}.witness_span {span} splits a scalar")


def rust_str(val: str) -> str:
    out = ['"']
    for ch in val:
        cp = ord(ch)
        if ch == '"':
            out.append('\\"')
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif 0x20 <= cp <= 0x7E:
            out.append(ch)
        else:
            out.append(f"\\u{{{cp:04X}}}")
    out.append('"')
    return "".join(out)


def rust_opt_str(val) -> str:
    return f"Some({rust_str(val)})" if val is not None else "None"


def parse_rust_review_reasons(review_src: str) -> list[str]:
    """The review reason IDs in rank order, from the `reasons!` table in review.rs."""
    block = review_src.split("reasons! {", 1)[1].split("\n}", 1)[0]
    ids = re.findall(r'^\s*\w+ => \w+, "(review:[a-z0-9-]+)", "[^"]+";$', block, re.M)
    if not ids:
        raise ValueError("review.rs: no reasons in the reasons! table")
    return ids


def check_sentence(val, ctx: str) -> str:
    """Explanations and next steps are sentences a person reads: capitalized, ending in a period."""
    text = check_plain_ui_text(val, ctx)
    if not text[0].isupper() or not text.endswith("."):
        raise ValueError(f"{ctx}: write a sentence that starts with a capital and ends with a period: {text!r}")
    return text


def check_phrase(val, ctx: str) -> str:
    """Nouns and "found" phrases go inside a sentence: lowercase first word, no final period."""
    text = check_plain_ui_text(val, ctx)
    if not text[0].islower() or text.endswith("."):
        raise ValueError(f"{ctx}: write a phrase that starts in lowercase and has no final period: {text!r}")
    return text


def validate_sections(data: dict, review_ids: list[str]) -> None:
    """The reasons, checks, units and review reasons: exactly the expected IDs, in order, with text."""
    expected = {
        "reasons": REASON_IDS,
        "review_reasons": review_ids,
        "checks": CHECK_IDS,
        "units": UNIT_IDS,
    }
    for section, ids in expected.items():
        entries = data.get(section, [])
        found = [entry.get("id") for entry in entries]
        if found != ids:
            raise ValueError(f"{section}: expected the IDs {ids} in this order, found {found}")
        for entry in entries:
            ctx = f"{section}.{entry['id']}"
            if set(entry) != SECTION_KEYS[section]:
                raise ValueError(f"{ctx}: expected the keys {sorted(SECTION_KEYS[section])}, found {sorted(entry)}")
            for key in sorted(SECTION_KEYS[section] - {"id"}):
                if key == "title":
                    check_plain_ui_text(entry[key], f"{ctx}.{key}")
                elif key in ("noun", "found"):
                    check_phrase(entry[key], f"{ctx}.{key}")
                else:
                    check_sentence(entry[key], f"{ctx}.{key}")


def field_action(rid: str, field_rules: dict[str, dict[str, str]]) -> str:
    """The field table's action for a rule: "Refuses" or "Repairs", scoped to the fields that select
    it when not all do, and one scoped action per action when fields select it differently."""
    actions = {
        family_name(field): rules[rid]
        for field, rules in field_rules.items()
        if rid in rules
    }
    if len(set(actions.values())) == 1 and len(actions) == len(field_rules):
        return {"reject": "Refuses", "repair": "Repairs"}[next(iter(actions.values()))]
    parts = []
    for action, word in (("repair", "Repairs"), ("reject", "refuses")):
        fields = sorted((f for f, a in actions.items() if a == action), key=list(FIELD_TABLE_SCOPE).index)
        if fields:
            parts.append(f"{word}, {' and '.join(FIELD_TABLE_SCOPE[f] for f in fields)} only")
    text = "; ".join(parts)
    return text[0].upper() + text[1:]


def render_policies_tables(data: dict, field_rules: dict[str, dict[str, str]]) -> tuple[str, str]:
    repertoire_doc = data["repertoire_doc"]
    rules_by_family = {family_name(r["id"]): r for r in data["rules"]}
    field_rules_bare = {
        family_name(field): {family_name(rid): action for rid, action in rules.items()}
        for field, rules in field_rules.items()
    }
    selected = {rid for rules in field_rules_bare.values() for rid in rules}
    if set(FIELD_TABLE_ORDER) != selected | {"repertoire"} or len(FIELD_TABLE_ORDER) != len(set(FIELD_TABLE_ORDER)):
        raise ValueError(
            "FIELD_TABLE_ORDER must list each rule a field selects once, and the repertoire: "
            f"missing {sorted(selected - set(FIELD_TABLE_ORDER))}, "
            f"not in a field {sorted(set(FIELD_TABLE_ORDER) - selected - {'repertoire'})}"
        )

    # Prose per rule does not fit the cells of a GitHub table, so each rule is a list entry.
    # Human tables in policies.md show bare family names.
    field_rows = []
    for rid in FIELD_TABLE_ORDER:
        if rid == "repertoire":
            entry = repertoire_doc
            action = entry["docs_field_action"]
        else:
            entry = rules_by_family[rid]
            action = field_action(rid, field_rules_bare)
        stops = entry["summary"]
        if action.startswith("Repairs"):  # a rule some field repairs
            stops += f" Repair {entry['repair_effect']}."
        field_rows.append(f"- **`{rid}`** ({action}): {stops}")

    fp_rows = []
    for r in [*data["rules"], repertoire_doc]:
        effect = r.get("repair_effect", "")
        start, end = r["witness_span"]
        location = f"{r['location']}. For example, `\"{r['witness']}\"` at `[{start},{end})`."
        fp_rows.append(f"- **`{family_name(r['id'])}`**: {r['description']}\n  - **Location.** {location}")
        if effect:
            fp_rows.append(f"  - **Repair.** {effect[:1].upper() + effect[1:]}")
        if r["docs_data"]:
            fp_rows.append(f"  - **Data.** {r['docs_data']}")

    return "\n".join(field_rows), "\n".join(fp_rows)


def render_library_catalogue(
    data: dict,
    rule_order: list[str],
    preset_order: list[str],
    pack_order: list[str],
    preset_consts: dict[str, str],
) -> str:
    """The library's catalogue text, in the order of `RuleId::ALL`, `PresetId::ALL`, `PackId::ALL`,
    the review reasons, the checks and the units, so text-policy/src/catalogue.rs indexes it."""
    rules = {r["id"]: r for r in data["rules"]}
    fields = {f["id"]: f for f in data["fields"]}
    packs = {p["id"]: p for p in data["packs"]}
    lines = [
        "// GENERATED BY scripts/check-policy-catalogue.py FROM text-policy/catalogue.toml.",
        "// DO NOT EDIT BY HAND.",
        "",
        "use crate::PresetId;",
        "use crate::catalogue::{CheckText, Explanation, PackText, PresetText, RuleText, UnitText};",
        "",
        "/// In `RuleId::ALL` order.",
        f"pub(crate) static RULES: [RuleText; {len(rule_order)}] = [",
    ]
    for rid in rule_order:
        r = rules[rid]
        lines.extend([
            "    RuleText {",
            f"        id: {rust_str(rid)},",
            f"        title: {rust_str(r['title'])},",
            f"        summary: {rust_str(r['summary'])},",
            f"        description: {rust_str(r['description'])},",
            f"        content_label: {rust_opt_str(r.get('content_label'))},",
            f"        repair_effect: {rust_opt_str(r.get('repair_effect'))},",
            f"        next_step: {rust_str(r['next_step'])},",
            f"        noun: {rust_str(r['noun'])},",
            f"        found: {rust_str(r['found'])},",
            "    },",
        ])
    lines.extend(["];", "", "/// In `PresetId::ALL` order.", f"pub(crate) static PRESETS: [PresetText; {len(preset_order)}] = ["])
    for fid in preset_order:
        f = fields[fid]
        const = preset_consts[fid]
        lines.extend([
            "    PresetText {",
            f"        id: {rust_str(fid)},",
            f"        title: {rust_str(f['title'])},",
            f"        summary: {rust_str(f['summary'])},",
            f"        description: {rust_str(f['description'])},",
            f"        bom: PresetId::{const}.bom(),",
            f"        rules: PresetId::{const}.expansion(),",
            "    },",
        ])
    lines.extend(["];", "", "/// In `PackId::ALL` order.", f"pub(crate) static PACKS: [PackText; {len(pack_order)}] = ["])
    for pid in pack_order:
        p = packs[pid]
        lines.extend([
            "    PackText {",
            f"        id: {rust_str(pid)},",
            f"        title: {rust_str(p['title'])},",
            f"        short_label: {rust_str(p['short_label'])},",
            f"        summary: {rust_str(p['summary'])},",
            f"        description: {rust_str(p['description'])},",
            "    },",
        ])
    lines.append("];")

    def explanations(name: str, doc: str, entries: list[dict]) -> None:
        lines.extend(["", f"/// {doc}", f"pub(crate) static {name}: [Explanation; {len(entries)}] = ["])
        for entry in entries:
            lines.extend([
                "    Explanation {",
                f"        id: {rust_str(entry['id'])},",
                f"        explanation: {rust_str(entry['explanation'])},",
                f"        next_step: {rust_str(entry['next_step'])},",
                f"        noun: {rust_str(entry['noun'])},",
                f"        found: {rust_str(entry['found'])},",
                "    },",
            ])
        lines.append("];")

    explanations("REASONS", "The reasons that are not a rule; each index has a name below.", data["reasons"])
    lines.append("")
    for index, entry in enumerate(data["reasons"]):
        name = re.sub(r"[^A-Z0-9]+", "_", entry["id"].upper())
        lines.append(f"pub(crate) const {name}: usize = {index};")
    explanations("REVIEW_REASONS", "In `review::Reason::ALL` order.", data["review_reasons"])

    def titled(name: str, doc: str, kind: str, entries: list[dict]) -> None:
        lines.extend(["", f"/// {doc}", f"pub(crate) static {name}: [{kind}; {len(entries)}] = ["])
        for entry in entries:
            lines.extend([
                f"    {kind} {{",
                f"        id: {rust_str(entry['id'])},",
                f"        title: {rust_str(entry['title'])},",
                f"        explanation: {rust_str(entry['explanation'])},",
                "    },",
            ])
        lines.append("];")

    titled("CHECKS", "In `Check::ALL` order.", "CheckText", data["checks"])
    titled("UNITS", "In the order of a policy string's limits.", "UnitText", data["units"])
    lines.append("")
    return "\n".join(lines)


def render_debugger_examples(data: dict) -> str:
    """The debugger's executable examples and documentation links; their text is the library's."""
    lines = [
        "// GENERATED BY scripts/check-policy-catalogue.py FROM text-policy/catalogue.toml.",
        "// DO NOT EDIT BY HAND.",
        "",
        "#[allow(dead_code)]",
        "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
        "pub struct ExampleDoc {",
        "    pub id: &'static str,",
        "    pub label: &'static str,",
        "    pub kind: &'static str,",
        "    pub action: Option<&'static str>,",
        "    pub extra_repairs: &'static [&'static str],",
        "    pub min_bytes: Option<u64>,",
        "    pub text: &'static str,",
        "    pub expect_verdict: &'static str,",
        "    pub expect_accepted: Option<&'static str>,",
        "    pub expect_refusal: Option<&'static str>,",
        "    pub expect_rule: Option<&'static str>,",
        "    pub expect_span: Option<[usize; 2]>,",
        "    pub note: &'static str,",
        "}",
        "",
        "/// A preset, pack or rule's documentation link and examples.",
        "#[allow(dead_code)]",
        "#[derive(Clone, Copy, Debug, Eq, PartialEq)]",
        "pub struct EntryDoc {",
        "    pub id: &'static str,",
        "    pub doc_target: &'static str,",
        "    pub examples: &'static [ExampleDoc],",
        "}",
        "",
    ]

    def emit_examples(examples: list[dict]) -> list[str]:
        out = ["&["]
        for ex in examples:
            extra_repairs = ", ".join(rust_str(r) for r in ex.get("extra_repairs", []))
            min_bytes = f"Some({ex['min_bytes']})" if "min_bytes" in ex else "None"
            span = (
                f"Some([{ex['expect_span'][0]}, {ex['expect_span'][1]}])"
                if "expect_span" in ex
                else "None"
            )
            acc_single = f"                expect_accepted: {rust_opt_str(ex.get('expect_accepted'))},"
            if ex.get("expect_accepted") is not None and len(acc_single) > 100:
                acc_lines = [
                    "                expect_accepted: Some(",
                    f"                    {rust_str(ex['expect_accepted'])},",
                    "                ),",
                ]
            else:
                acc_lines = [acc_single]
            out.extend([
                "            ExampleDoc {",
                f"                id: {rust_str(ex['id'])},",
                f"                label: {rust_str(ex['label'])},",
                f"                kind: {rust_str(ex['kind'])},",
                f"                action: {rust_opt_str(ex.get('action'))},",
                f"                extra_repairs: &[{extra_repairs}],",
                f"                min_bytes: {min_bytes},",
                f"                text: {rust_str(ex['text'])},",
                f"                expect_verdict: {rust_str(ex['expect_verdict'])},",
                *acc_lines,
                f"                expect_refusal: {rust_opt_str(ex.get('expect_refusal'))},",
                f"                expect_rule: {rust_opt_str(ex.get('expect_rule'))},",
                f"                expect_span: {span},",
                f"                note: {rust_str(ex['note'])},",
                "            },",
            ])
        out.append("        ],")
        return out

    for name, section in (("FIELD", "fields"), ("PACK", "packs"), ("RULE", "rules")):
        lines.append(f"pub static CATALOGUE_{name}_DOCS: &[EntryDoc] = &[")
        for entry in data[section]:
            ex_lines = emit_examples(entry["examples"])
            lines.extend([
                "    EntryDoc {",
                f"        id: {rust_str(entry['id'])},",
                f"        doc_target: {rust_str(entry['doc_target'])},",
                f"        examples: {ex_lines[0]}",
                *ex_lines[1:],
                "    },",
            ])
        lines.extend(["];", ""])
    lines.extend([
        "/// The documentation link and examples of a preset, pack or rule.",
        "pub fn entry_doc(id: &str) -> Option<&'static EntryDoc> {",
        "    [",
        "        CATALOGUE_FIELD_DOCS,",
        "        CATALOGUE_PACK_DOCS,",
        "        CATALOGUE_RULE_DOCS,",
        "    ]",
        "    .into_iter()",
        "    .flatten()",
        "    .find(|item| item.id == id)",
        "}",
        "",
    ])
    return "\n".join(lines)


# The browser extension and the debugger take every rule title from the catalogue, so a renamed
# rule cannot leave a stale title in their pages. Tests and harness fixtures assert what a page
# shows and may quote titles; comments may name them.
TITLE_FREE_DIRS = ("web", "browser-extension")
TITLE_FREE_SKIP = {"tests", "harness", "node_modules", "dist"}


def check_no_hardcoded_rule_titles(root: Path, rules: list) -> None:
    """Refuse a rule title of two or more words written into extension or debugger source.
    One-word titles such as Emoji also name the thing itself, so they are left to review."""
    titles = sorted({r["title"] for r in rules if " " in r["title"]}, key=len, reverse=True)
    found = []
    for top in TITLE_FREE_DIRS:
        for path in sorted((root / top).rglob("*")):
            rel = path.relative_to(root)
            if not path.is_file() or path.suffix not in (".mjs", ".js", ".html"):
                continue
            if TITLE_FREE_SKIP & set(rel.parts) or "generated" in path.name:
                continue
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                code = line.strip()
                if code.startswith(("//", "*", "/*")):
                    continue
                for title in titles:
                    if title in code:
                        found.append(f"{rel}:{number}: rule title {title!r}")
    if found:
        raise ValueError(
            "rule titles written into extension or debugger source; take them from the catalogue:\n"
            + "\n".join(found)
        )


def validate_and_render(root: Path = ROOT):
    toml_path = root / "text-policy/catalogue.toml"
    ids_src = (root / "text-policy/src/ids.rs").read_text(encoding="utf-8")
    packs_src = (root / "text-policy/src/profile/repertoire.rs").read_text(encoding="utf-8")
    policy_src = (root / "text-policy/src/policy.rs").read_text(encoding="utf-8")
    policies_src = (root / "text-policy/docs/policies.md").read_text(encoding="utf-8")

    with toml_path.open("rb") as f:
        data = tomllib.load(f)

    preset_order = parse_rust_presets(policy_src)
    pack_order = parse_rust_packs(packs_src)
    rust_fields = set(preset_order)
    rust_packs = set(pack_order)
    rust_rules = parse_rust_rules(ids_src)
    review_ids = parse_rust_review_reasons((root / REVIEW_RS).read_text(encoding="utf-8"))

    fields_by_id = {f["id"]: f for f in data.get("fields", [])}
    packs_by_id = {p["id"]: p for p in data.get("packs", [])}
    rules_by_id = {r["id"]: r for r in data.get("rules", [])}
    check_no_hardcoded_rule_titles(root, data.get("rules", []))

    if set(fields_by_id) != rust_fields:
        raise ValueError(f"fields mismatch: toml={sorted(fields_by_id)} vs rust={sorted(rust_fields)}")
    if set(packs_by_id) != rust_packs:
        raise ValueError(f"packs mismatch: toml={sorted(packs_by_id)} vs rust={sorted(rust_packs)}")
    if set(rules_by_id) != set(rust_rules):
        raise ValueError(f"rules mismatch: toml={sorted(rules_by_id)} vs rust={sorted(rust_rules)}")

    validate_sections(data, review_ids)
    check_definition_names(rust_fields, rust_packs, set(rust_rules), review_ids, REASON_IDS)

    for fid, f in fields_by_id.items():
        check_plain_ui_text(f.get("title", ""), f"fields.{fid}.title")
        check_plain_ui_text(f.get("summary", ""), f"fields.{fid}.summary")
        check_plain_ui_text(f.get("description", ""), f"fields.{fid}.description")
        check_doc_target(f.get("doc_target", ""), f"fields.{fid}", root)
        validate_examples(f.get("examples"), f"fields.{fid}")

    for pid, p in packs_by_id.items():
        check_plain_ui_text(p.get("title", ""), f"packs.{pid}.title")
        check_plain_ui_text(p.get("short_label", ""), f"packs.{pid}.short_label")
        check_plain_ui_text(p.get("summary", ""), f"packs.{pid}.summary")
        check_plain_ui_text(p.get("description", ""), f"packs.{pid}.description")
        check_doc_target(p.get("doc_target", ""), f"packs.{pid}", root)
        validate_examples(p.get("examples"), f"packs.{pid}", expected_rule_or_rep="repertoire")

    repertoire_doc = data.get("repertoire_doc", {})
    check_plain_ui_text(repertoire_doc.get("summary", ""), "repertoire_doc.summary")
    for rid, r, keys in [
        *((rid, r, RULE_KEYS) for rid, r in rules_by_id.items()),
        ("repertoire", repertoire_doc, REPERTOIRE_DOC_KEYS),
    ]:
        if unknown := set(r) - keys:
            raise ValueError(f"rules.{rid}: unknown keys {sorted(unknown)}")
        check_location(r, f"rules.{rid}")
    for rid, r in rules_by_id.items():
        meta = rust_rules[rid]
        check_plain_ui_text(r.get("title", ""), f"rules.{rid}.title")
        check_plain_ui_text(r.get("summary", ""), f"rules.{rid}.summary")
        check_sentence(r.get("next_step", ""), f"rules.{rid}.next_step")
        check_phrase(r.get("noun", ""), f"rules.{rid}.noun")
        check_phrase(r.get("found", ""), f"rules.{rid}.found")
        check_plain_ui_text(r.get("description", ""), f"rules.{rid}.description")
        check_plain_ui_text(r.get("docs_data", ""), f"rules.{rid}.docs_data")
        check_doc_target(r.get("doc_target", ""), f"rules.{rid}", root)
        if meta["supports_repair"] != ("repair_effect" in r):
            raise ValueError(
                f"rules.{rid}: repair_effect must be present exactly when ids.rs supports_repair "
                f"(supports_repair={meta['supports_repair']})"
            )
        if "repair_effect" in r:
            effect = check_plain_ui_text(r["repair_effect"], f"rules.{rid}.repair_effect")
            if not effect[0].islower() or effect.endswith("."):
                raise ValueError(
                    f"rules.{rid}.repair_effect must complete \"Repair ...\": "
                    f"start lowercase, no final period (got {effect!r})"
                )
        if "content_label" in r:
            label = check_plain_ui_text(r["content_label"], f"rules.{rid}.content_label")
            if reader_key(label) == reader_key(r["title"]):
                raise ValueError(f"rules.{rid}.content_label repeats the title; leave it out")
        validate_examples(r.get("examples"), f"rules.{rid}")

    check_distinct({fid: f["title"] for fid, f in fields_by_id.items()}, "field titles")
    for key in ("title", "short_label"):
        check_distinct({pid: p[key] for pid, p in packs_by_id.items()}, f"pack {key}s")
    check_distinct(
        {**{rid: r["title"] for rid, r in rules_by_id.items()}, "repertoire": repertoire_doc["title"]},
        "rule titles",
    )
    check_distinct(
        {rid: r.get("content_label", r["title"]) for rid, r in rules_by_id.items()},
        "rule content labels",
    )

    field_table, fp_table = render_policies_tables(data, parse_rust_field_rules(policy_src, ids_src))
    tables = {"field-rules": field_table, "first-principles-rules": fp_table}
    found_markers = []

    def replace_table(m):
        name = m.group(2)
        found_markers.append(name)
        if name not in tables:
            raise ValueError(f"unexpected generated table marker in policies.md: {name}")
        return m.group(1) + tables[name] + m.group(3)

    new_policies = TABLE_MARKER.sub(replace_table, policies_src)
    if set(found_markers) != set(tables):
        raise ValueError(f"policies.md table markers mismatch: found={found_markers}")

    def current(rel: str) -> str:
        path = root / rel
        return path.read_text(encoding="utf-8") if path.is_file() else ""

    library = render_library_catalogue(
        data, list(rust_rules), preset_order, pack_order, parse_rust_preset_consts(policy_src)
    )
    examples = render_debugger_examples(data)
    return (
        (root / "text-policy/docs/policies.md", policies_src, new_policies),
        (root / LIBRARY_RS, current(LIBRARY_RS), library),
        (root / DEBUGGER_RS, current(DEBUGGER_RS), examples),
    )


# ---------------------------------------------------------------------------
# Coverage dispositions (text-policy/coverage)
# ---------------------------------------------------------------------------

COVERAGE = "text-policy/coverage"
SCALAR_VALUES = 0x110000 - 0x800
RELATIONS = {"exact", "subset", "superset", "overlap", "disjoint"}
DISPOSITION_KINDS = {"rule", "repertoire", "described", "unrestricted", "deferred"}
DISPOSITION_KEYS = {
    "predicate", "kind", "definition", "relation", "mechanism", "scope", "reason", "missing", "note",
}
MECHANISM_KEYS = {"id", "status", "facts", "tests", "missing", "note"}
MECHANISM_STATUSES = {"exercised", "matches only", "deferred"}
RUST_FN = re.compile(r"\bfn ([a-z0-9_]+)\s*\(")


def matches_predicate(pattern: str, ident: str) -> bool:
    if pattern.endswith("*"):
        return ident.startswith(pattern[:-1])
    return ident == pattern


def relation_of(predicate: int, singleton: int, both: int) -> str:
    """The predicate population relative to a rule's singleton population."""
    if both == 0:
        return "disjoint"
    if both == predicate == singleton:
        return "exact"
    if both == predicate:
        return "subset"
    if both == singleton:
        return "superset"
    return "overlap"


def rust_test_names(root: Path) -> set[str]:
    names = set()
    for path in (root / "text-policy").rglob("*.rs"):
        names.update(RUST_FN.findall(path.read_text(encoding="utf-8")))
    return names


def number(n: int) -> str:
    return f"{n:,}"


def load_inventory(path: Path):
    inventory = json.loads(path.read_text(encoding="utf-8"))
    features = {entry["id"]: entry for entry in inventory["features"]}
    classes = {entry["id"]: entry for entry in inventory["classes"]}
    if len(features) != len(inventory["features"]) or len(classes) != len(inventory["classes"]):
        raise ValueError(f"{path}: duplicate population IDs")
    if inventory["scalars"] != SCALAR_VALUES:
        raise ValueError(f"{path}: {inventory['scalars']} scalars, expected {SCALAR_VALUES}")
    for prefix in ("prop/gc/", "script/sc/"):
        total = sum(e["scalars"] for i, e in features.items() if i.startswith(prefix))
        if total != SCALAR_VALUES:
            raise ValueError(f"{path}: {prefix} populations sum to {total}")
    return inventory, features, classes


def class_aliases(features: dict, classes: dict) -> dict[str, str]:
    """Each class's feature with the same population, found by fingerprint."""
    by_print = {}
    for ident, entry in features.items():
        if "population" not in entry:
            by_print.setdefault(entry["fingerprint"], ident)
    return {
        cid: by_print[c["fingerprint"]] for cid, c in classes.items() if c["fingerprint"] in by_print
    }


def predicate_overlap(predicate: str, definition_id: str, features, classes, aliases, ctx):
    """Scalars in both the predicate population and the singleton population of definition_id."""
    singleton = features.get(definition_id)
    if singleton is None or singleton.get("population") != "singleton":
        raise ValueError(f"{ctx}: no singleton population {definition_id}")
    if predicate == definition_id:
        return singleton["scalars"], singleton
    if predicate.startswith("prop/gc/") and predicate in features:
        code = predicate.removeprefix("prop/gc/").split("@", 1)[0]
        return singleton["by_category"].get(code, 0), singleton
    class_id = predicate if predicate in classes else {v: k for k, v in aliases.items()}.get(predicate)
    if class_id is None:
        raise ValueError(f"{ctx}: cannot relate {predicate} to a singleton population")
    return singleton["by_class"].get(class_id, 0), singleton


def validate_coverage(root: Path = ROOT):
    """Check dispositions and mechanisms against each edition's inventory; render its summary."""
    with (root / "text-policy/catalogue.toml").open("rb") as f:
        catalogue = tomllib.load(f)
    rules = {r["id"] for r in catalogue["rules"]}
    with (root / COVERAGE / "dispositions.toml").open("rb") as f:
        data = tomllib.load(f)
    dispositions = data.get("disposition", [])
    mechanisms = {}
    tests = rust_test_names(root)
    for m in data.get("mechanism", []):
        ctx = f"mechanism {m.get('id')}"
        if unknown := set(m) - MECHANISM_KEYS:
            raise ValueError(f"{ctx}: unknown keys {sorted(unknown)}")
        if m["id"] in mechanisms:
            raise ValueError(f"{ctx}: repeated")
        if m.get("status") not in MECHANISM_STATUSES:
            raise ValueError(f"{ctx}: status must be one of {sorted(MECHANISM_STATUSES)}")
        if m["status"] == "deferred":
            if not m.get("missing") or m.get("tests") or m.get("facts"):
                raise ValueError(f"{ctx}: a deferred mechanism names what is missing and nothing else")
        elif not m.get("tests") or not m.get("facts"):
            raise ValueError(f"{ctx}: needs tests and facts")
        for name in m.get("tests", []):
            if name not in tests:
                raise ValueError(f"{ctx}: no test function {name} under text-policy/")
        mechanisms[m["id"]] = m

    for d in dispositions:
        ctx = f"disposition {d.get('predicate')} {d.get('kind')} {d.get('definition', '')}".rstrip()
        if unknown := set(d) - DISPOSITION_KEYS:
            raise ValueError(f"{ctx}: unknown keys {sorted(unknown)}")
        kind = d.get("kind")
        if kind not in DISPOSITION_KINDS:
            raise ValueError(f"{ctx}: kind must be one of {sorted(DISPOSITION_KINDS)}")
        if "mechanism" in d and d["mechanism"] not in mechanisms:
            raise ValueError(f"{ctx}: unknown mechanism {d['mechanism']}")
        if kind == "rule":
            if d.get("definition") not in rules:
                raise ValueError(f"{ctx}: definition must be a catalogue rule")
            if d.get("relation") == "conditional":
                if "mechanism" not in d:
                    raise ValueError(f"{ctx}: a conditional relation names its mechanism")
            elif d.get("relation") not in RELATIONS:
                raise ValueError(f"{ctx}: relation must be conditional or one of {sorted(RELATIONS)}")
        elif "definition" in d or "relation" in d:
            raise ValueError(f"{ctx}: only a rule disposition has a definition and relation")
        if kind in {"described", "unrestricted", "repertoire", "deferred"} and not d.get("reason"):
            raise ValueError(f"{ctx}: give the reason")
        if kind == "deferred" and not d.get("missing"):
            raise ValueError(f"{ctx}: name what is missing")
        if kind == "unrestricted" and not d.get("scope"):
            raise ValueError(f"{ctx}: name the scope in which it is unrestricted")
    defined = {d["definition"] for d in dispositions if d["kind"] == "rule"}
    if missing := sorted(rules - defined):
        raise ValueError(f"rules without a disposition: {missing}")

    outputs = []
    for path in sorted((root / COVERAGE).glob("*/inventory.json")):
        inventory, features, classes = load_inventory(path)
        populations = {**features, **classes}
        aliases = class_aliases(features, classes)
        ctx = str(path.relative_to(root))
        cn = features["prop/gc/Cn@1"]["scalars"]
        nonchar = features["prop/Noncharacter_Code_Point@1"]["scalars"]
        if classes["class/Unassigned"]["scalars"] + nonchar != cn:
            raise ValueError(f"{ctx}: Class::Unassigned plus noncharacters must equal Cn")
        for m in mechanisms.values():
            for fact in m.get("facts", []):
                if fact not in features:
                    raise ValueError(f"{ctx}: mechanism {m['id']} names unknown fact {fact}")
        rows = []
        for d in dispositions:
            dctx = f"{ctx}: {d['predicate']} {d['kind']} {d.get('definition', '')}".rstrip()
            matched = [i for i in populations if matches_predicate(d["predicate"], i)]
            if d["kind"] == "deferred":
                if matched:
                    raise ValueError(f"{dctx}: now inspectable; review and replace the deferral")
                rows.append((d, "", "deferred"))
                continue
            if not matched:
                raise ValueError(f"{dctx}: matches no population")
            size = (
                number(populations[d["predicate"]]["scalars"])
                if d["predicate"] in populations
                else f"{len(matched)} populations"
            )
            shown = d.get("relation", d["kind"])
            if d["kind"] == "rule" and d["relation"] != "conditional":
                if d["predicate"] not in populations:
                    raise ValueError(f"{dctx}: a relation needs a single population")
                both, singleton = predicate_overlap(
                    d["predicate"], f"rule/{d['definition']}", features, classes, aliases, dctx
                )
                actual = relation_of(populations[d["predicate"]]["scalars"], singleton["scalars"], both)
                if actual != d["relation"]:
                    raise ValueError(f"{dctx}: relation is {actual}, not {d['relation']}")
            rows.append((d, size, shown))
        # A rule's own population is covered by the dispositions that name the rule.
        uncovered = [
            i for i in populations
            if i.removeprefix("rule/") not in defined
            and not any(
                matches_predicate(d["predicate"], i) for d in dispositions if d["kind"] != "deferred"
            )
        ]
        if uncovered:
            raise ValueError(f"{ctx}: populations without a disposition: {uncovered}")
        page = path.parent / "audit.md"
        current = page.read_text(encoding="utf-8") if page.is_file() else ""
        tables = {
            "coverage-totals": render_coverage_totals(inventory, features, classes),
            "coverage-classes": render_coverage_classes(classes, aliases),
            "coverage-singletons": render_coverage_singletons(features),
            "coverage-dispositions": render_coverage_dispositions(rows),
            "coverage-deferred": render_coverage_deferred(rows),
            "coverage-mechanisms": render_coverage_mechanisms(mechanisms),
        }
        found = []

        def replace(match):
            found.append(match.group(2))
            if match.group(2) not in tables:
                raise ValueError(f"{page}: unexpected table marker {match.group(2)}")
            return match.group(1) + tables[match.group(2)] + match.group(3)

        expected = TABLE_MARKER.sub(replace, current)
        if set(found) != set(tables):
            raise ValueError(f"{page}: table markers mismatch: found {found}")
        outputs.append((page, current, expected))
    if not outputs:
        raise ValueError(f"no inventory.json under {COVERAGE}")
    return tuple(outputs)


def render_coverage_totals(inventory, features, classes) -> str:
    gc = {i: e for i, e in features.items() if i.startswith("prop/gc/")}
    sc = {i: e for i, e in features.items() if i.startswith("script/sc/")}
    scx = {i: e for i, e in features.items() if i.startswith("script/scx/")}
    cn = features["prop/gc/Cn@1"]["scalars"]
    rows = [
        ("Scalar values", number(inventory["scalars"])),
        ("Assigned (General_Category other than Cn)", number(inventory["scalars"] - cn)),
        ("Unassigned (Cn), matched by `unassigned`", number(cn)),
        ("Noncharacters, part of Cn", number(features["prop/Noncharacter_Code_Point@1"]["scalars"])),
        ("`Class::Unassigned`: Cn without noncharacters", number(classes["class/Unassigned"]["scalars"])),
        ("Private use (Co)", number(features["prop/gc/Co@1"]["scalars"])),
        ("Format (Cf)", number(features["prop/gc/Cf@1"]["scalars"])),
        ("Default_Ignorable_Code_Point", number(features["prop/Default_Ignorable_Code_Point@1"]["scalars"])),
        (
            "General_Category values with scalars",
            f"{sum(1 for e in gc.values() if e['scalars'])} of {len(gc)}",
        ),
        ("Raw Script values with scalars", f"{sum(1 for e in sc.values() if e['scalars'])} of {len(sc)}"),
        ("Script_Extensions memberships", number(sum(e["scalars"] for e in scx.values()))),
    ]
    out = ["| Population | Scalars |", "| --- | ---: |"]
    out += [f"| {name} | {value} |" for name, value in rows]
    return "\n".join(out)


def render_coverage_classes(classes, aliases) -> str:
    out = ["| Class | Name | Scalars | Same population as |", "| --- | --- | ---: | --- |"]
    for cid, c in classes.items():
        same = f"`{aliases[cid]}`" if cid in aliases else "none"
        out.append(f"| `{cid}` | {c['name']} | {number(c['scalars'])} | {same} |")
    return "\n".join(out)


def render_coverage_dispositions(rows) -> str:
    out = [
        "| Predicate | Scalars | Kind | Rule | Relation | Note |",
        "| --- | ---: | --- | --- | --- | --- |",
    ]
    for d, size, shown in rows:
        if d["kind"] == "deferred":
            continue
        rule = f"`{d['definition']}`" if "definition" in d else ""
        relation = shown if d["kind"] == "rule" else ""
        if "mechanism" in d:
            link = f"[{d['mechanism']}](#mechanisms)"
            relation = f"{relation}: {link}" if relation else link
        note = d.get("note") or d.get("reason") or ""
        if d["kind"] == "unrestricted":
            note = f"{note} Scope: {d['scope']}."
        out.append(f"| `{d['predicate']}` | {size} | {d['kind']} | {rule} | {relation} | {note} |")
    return "\n".join(out)


def render_coverage_deferred(rows) -> str:
    out = ["| Predicate | Needs | Why |", "| --- | --- | --- |"]
    for d, _, _ in rows:
        if d["kind"] == "deferred":
            out.append(f"| `{d['predicate']}` | {d['missing']} | {d['reason']} |")
    return "\n".join(out)


def render_coverage_singletons(features) -> str:
    """What each rule, pack and exemption matches when a scalar is the whole text."""
    out = ["| Feature | Scalars alone | Ranges | Largest categories |", "| --- | ---: | ---: | --- |"]
    for ident, entry in features.items():
        if entry.get("population") != "singleton":
            continue
        top = sorted(entry["by_category"].items(), key=lambda kv: (-kv[1], kv[0]))[:4]
        categories = ", ".join(f"{code} {number(n)}" for code, n in top)
        out.append(
            f"| `{ident}` | {number(entry['scalars'])} | {number(entry['ranges'])} | {categories} |"
        )
    return "\n".join(out)


def render_coverage_mechanisms(mechanisms) -> str:
    out = ["| Mechanism | Status | Facts | Evidence or need |", "| --- | --- | --- | --- |"]
    for m in mechanisms.values():
        facts = ", ".join(f"`{f}`" for f in m.get("facts", []))
        evidence = m["missing"] if m["status"] == "deferred" else ", ".join(
            f"`{t}`" for t in m["tests"]
        )
        if m.get("note"):
            evidence = f"{evidence}. {m['note']}"
        out.append(f"| {m['id']} | {m['status']} | {facts} | {evidence} |")
    return "\n".join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=f"Regenerate with {COMMAND} --write.")
    parser.add_argument("--write", action="store_true", help="regenerate Markdown tables and Rust module")
    args = parser.parse_args()

    outputs = (*validate_and_render(ROOT), *validate_coverage(ROOT))
    diffs = []
    for path, current, expected in outputs:
        if current == expected:
            continue
        if args.write:
            path.write_text(expected, encoding="utf-8")
        else:
            diffs.extend(
                unified_diff(
                    current.splitlines(True),
                    expected.splitlines(True),
                    fromfile=str(path.relative_to(ROOT)),
                    tofile=f"{path.relative_to(ROOT)} (generated)",
                )
            )

    if diffs and not args.write:
        sys.stdout.writelines(diffs)
        sys.exit(f"Policy catalogue outputs differ. Run `{COMMAND} --write` to regenerate.")


if __name__ == "__main__":
    main()
