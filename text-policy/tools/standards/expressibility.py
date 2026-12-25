"""Evaluate exact PRECIS conformance and text-policy expressibility over all 1,112,064 UCD 18 scalars.

Calls the real text-policy engine through `text-policy-ffi/bindings/python` and
`target/release/libtext_policy_ffi.so`, comparing against `precis.py` (RFC 8264/8265/8266).
Also measures the contiguous code-point span count required to close each repertoire gap
under the adopted REPERTOIRE explicit `+ uXXXX..uYYYY` 64-span mechanism.

Run from the repository root (requires a checkout and built libtext_policy_ffi.so):
    uv run --offline --no-project python -I text-policy/tools/standards/expressibility.py \
        --lib target/release/libtext_policy_ffi.so \
        --binding text-policy-ffi/bindings/python \
        --out target/standards/expressibility.json
"""

import argparse
from collections import Counter
import json
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import precis  # noqa: E402
import ucd18   # noqa: E402
import uts39   # noqa: E402

EDITION = "u18.0.0-e18.0-cldr49-r1"


def count_spans(cps: list[int]) -> int:
    if not cps:
        return 0
    s = sorted(cps)
    spans = 1
    for a, b in zip(s, s[1:]):
        if b > a + 1:
            spans += 1
    return spans


def sample_cps(cps: list[int], limit: int = 8) -> list[str]:
    return [f"U+{cp:04X}" for cp in cps[:limit]]


def admit_scalar_set(policy, tp_opts, pass_outcome, cps: list[int]) -> dict[int, tuple[bool, str | None, str]]:
    """Admit every scalar in `cps` alone under `policy`.

    Uses a 256-scalar chunk fast path when an entire chunk passes unchanged, OR when every
    scalar in the chunk is unassigned/private-use/control and the single chunk refusal reports
    exactly `len(chunk)` violations of one rule. Falls back to per-scalar calls otherwise.
    """
    out: dict[int, tuple[bool, str | None, str]] = {}
    chunk_size = 256
    for start in range(0, len(cps), chunk_size):
        chunk = cps[start : start + chunk_size]
        joined = "".join(chr(c) for c in chunk)
        gcs = {ucd18.general_category(c) for c in chunk}
        if gcs == {"Cn"} or gcs == {"Co"}:
            r = policy.admit(joined, options=tp_opts)
            if r.outcome == pass_outcome and r.text == joined:
                for c in chunk:
                    out[c] = (True, chr(c), "")
                continue
            if r.outcome != pass_outcome and len(r.counts) == 1 and r.counts[0].get("count") == len(chunk):
                subj = r.counts[0].get("subject", {})
                rule = subj.get("rule", subj.get("kind", ""))
                for c in chunk:
                    out[c] = (False, None, rule)
                continue
        elif all(
            ucd18.general_category(c)[0] in ("L", "N", "P", "S")
            and not ucd18.has_core_prop(c, "Default_Ignorable_Code_Point")
            for c in chunk
        ):
            r = policy.admit(joined, options=tp_opts)
            if r.outcome == pass_outcome and r.text == joined:
                for c in chunk:
                    out[c] = (True, chr(c), "")
                continue
        for c in chunk:
            s = chr(c)
            r = policy.admit(s, options=tp_opts)
            if r.outcome == pass_outcome:
                out[c] = (True, r.text, "")
            else:
                rule = ""
                if r.counts:
                    subj = r.counts[0].get("subject", {})
                    rule = subj.get("rule", subj.get("kind", ""))
                out[c] = (False, None, rule)
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", required=True)
    ap.add_argument("--binding", required=True)
    ap.add_argument("--out", default="")
    args = ap.parse_args()

    sys.path.insert(0, str(Path(args.binding).resolve()))
    import text_policy as tp  # noqa: E402

    all_cps = [cp for cp in range(0x110000) if not (0xD800 <= cp <= 0xDFFF)]
    opts = tp.Options.for_max_input(4096, lib_path=args.lib)

    # Closest text-policy rule sets for PRECIS FreeformClass and IdentifierClass (no repairs).
    base_rules = {
        "bidi-controls@1": "reject",
        "controls@1": "reject",
        "direction-marks@1": "reject",
        "invisibles@1": "reject",
        "nonstandard-separators@1": "reject",
        "object-replacements@1": "reject",
        "private-use@1": "reject",
        "soft-hyphens@1": "reject",
        "tag-payloads@1": "reject",
        "unassigned@1": "reject",
        "word-joiners@1": "reject",
    }
    p_freeform = tp.Policy.build(edition=EDITION, repertoire="any", actions=base_rules, lib_path=args.lib)
    p_ident = tp.Policy.build(
        edition=EDITION,
        repertoire="any",
        actions={
            **base_rules,
            "blank@1": "reject",
            "blank-substitutes@1": "reject",
            "emoji@1": "reject",
            "styled-alphanumerics@1": "reject",
            "width-forms@1": "reject",
        },
        lib_path=args.lib,
    )
    p_label = tp.Policy.build(edition=EDITION, preset="label@1", repertoire="any", lib_path=args.lib)
    p_source = tp.Policy.build(edition=EDITION, preset="source@1", repertoire="any", lib_path=args.lib)

    # Also test FreeformClass with `blank-substitutes@1` (closest match to PRECIS? No, PRECIS allows U+2800/U+3164/U+1D159? Let's check!).
    print("Sweeping all 1,112,064 scalars through text-policy (base_rules)...")
    tp_ff = admit_scalar_set(p_freeform, opts, tp.Outcome.PASS, all_cps)
    print("Sweeping all 1,112,064 scalars through text-policy (p_ident)...")
    tp_id = admit_scalar_set(p_ident, opts, tp.Outcome.PASS, all_cps)
    print("Sweeping all 1,112,064 scalars through text-policy (label@1:any)...")
    tp_lab = admit_scalar_set(p_label, opts, tp.Outcome.PASS, all_cps)
    print("Sweeping all 1,112,064 scalars through text-policy (source@1:any)...")
    tp_src = admit_scalar_set(p_source, opts, tp.Outcome.PASS, all_cps)

    def compare_class(name: str, allowed_props: set[str], tp_res: dict) -> dict:
        tp_allow_precis_deny: list[int] = []
        tp_deny_precis_allow: list[int] = []
        tp_allow_reasons = Counter()
        tp_deny_rules = Counter()
        prop_breakdown = Counter()
        for cp in all_cps:
            prop = precis.derived_property(cp)
            pr_ok = prop in allowed_props
            tp_ok, _out, rule = tp_res[cp]
            if tp_ok and not pr_ok:
                tp_allow_precis_deny.append(cp)
                tp_allow_reasons[prop] += 1
                prop_breakdown[f"tp_allow_pr_{prop}"] += 1
            elif not tp_ok and pr_ok:
                tp_deny_precis_allow.append(cp)
                tp_deny_rules[rule] += 1
        # Break down tp_allow_precis_deny by RFC 8264 category.
        deny_by_cat = Counter()
        deny_cat_ex = {}
        for cp in tp_allow_precis_deny:
            gc = ucd18.general_category(cp)
            prop = precis.derived_property(cp)
            if prop == precis.CONTEXTJ:
                cat = "CONTEXTJ"
            elif prop == precis.CONTEXTO:
                cat = "CONTEXTO"
            elif ucd18.hangul_syllable_type(cp) in ("L", "V", "T"):
                cat = "OldHangulJamo"
            elif cp in (0x0640, 0x07FA, 0x302E, 0x302F, 0x3031, 0x3032, 0x3033, 0x3034, 0x3035, 0x303B):
                cat = "RFC5892-Exception-DISALLOWED"
            elif ucd18.nfkc(chr(cp)) != chr(cp) and name == "IdentifierClass":
                cat = "HasCompat"
            elif gc in ("Lt", "Nl", "No", "Me") and name == "IdentifierClass":
                cat = "OtherLetterDigits"
            elif gc == "Zs" and name == "IdentifierClass":
                cat = "Spaces"
            elif gc in ("Sm", "Sc", "Sk", "So") and name == "IdentifierClass":
                cat = "Symbols"
            elif gc in ("Pc", "Pd", "Ps", "Pe", "Pi", "Pf", "Po") and name == "IdentifierClass":
                cat = "Punctuation"
            elif ucd18.has_core_prop(cp, "Default_Ignorable_Code_Point"):
                cat = "DefaultIgnorable(exempt-in-tp)"
            else:
                cat = f"Other({prop}/{gc})"
            deny_by_cat[cat] += 1
            deny_cat_ex.setdefault(cat, []).append(cp)

        deny_spans = count_spans(tp_allow_precis_deny)
        allow_spans = count_spans(tp_deny_precis_allow)
        # Also count spans of PVALID(+FREE_PVAL) alone (if building an explicit allowlist!).
        allowlist = [cp for cp in all_cps if precis.derived_property(cp) in allowed_props]
        allowlist_spans = count_spans(allowlist)

        return {
            "name": name,
            "precis_allowed_scalars": len(allowlist),
            "precis_allowlist_spans": allowlist_spans,
            "tp_allow_precis_deny_count": len(tp_allow_precis_deny),
            "tp_allow_precis_deny_spans": deny_spans,
            "tp_allow_precis_deny_by_cat": {k: {"count": v, "examples": sample_cps(deny_cat_ex[k], 5)} for k, v in deny_by_cat.most_common()},
            "tp_deny_precis_allow_count": len(tp_deny_precis_allow),
            "tp_deny_precis_allow_spans": allow_spans,
            "tp_deny_precis_allow_rules": dict(tp_deny_rules.most_common()),
            "tp_deny_precis_allow_examples": sample_cps(tp_deny_precis_allow, 12),
        }

    res_ff = compare_class("FreeformClass", {precis.PVALID, precis.FREE_PVAL}, tp_ff)
    res_id = compare_class("IdentifierClass", {precis.PVALID}, tp_id)
    res_lab_ff = compare_class("FreeformClass-vs-label@1", {precis.PVALID, precis.FREE_PVAL}, tp_lab)
    res_src_ff = compare_class("FreeformClass-vs-source@1", {precis.PVALID, precis.FREE_PVAL}, tp_src)

    # Specifically check PRECIS FreeformClass vs text-policy blank substitutes (U+2800, U+3164, U+FFA0, U+1D159).
    blank_checks = {}
    for cp in (0x00A0, 0x1680, 0x2000, 0x202F, 0x205F, 0x3000, 0x2800, 0x3164, 0xFFA0, 0x1D159, 0x0600, 0x0640, 0x07FA, 0x303B, 0x00B7, 0x0375, 0x05F3, 0x30FB, 0x034F, 0x180E, 0x200B, 0x200C, 0x200D, 0x2060, 0xFE0F, 0x00AD, 0xFEFF):
        blank_checks[f"U+{cp:04X}"] = {
            "gc": ucd18.general_category(cp),
            "precis_derived": precis.derived_property(cp),
            "tp_freeform_closest": tp_ff[cp][0],
            "tp_freeform_rule": tp_ff[cp][2],
            "tp_label": tp_lab[cp][0],
            "tp_label_out": repr(tp_lab[cp][1]),
            "tp_label_rule": tp_lab[cp][2],
            "tp_source": tp_src[cp][0],
            "tp_source_rule": tp_src[cp][2],
        }

    # Count table size estimates for missing PRECIS / UTS #39 mechanisms.
    width_entries = sum(1 for cp in all_cps if ucd18.width_map(chr(cp)) != chr(cp))
    width_spans = count_spans([cp for cp in all_cps if ucd18.width_map(chr(cp)) != chr(cp)])
    lower_entries = sum(1 for cp in all_cps if ucd18.to_lowercase(chr(cp)) != chr(cp))
    zs_entries = [cp for cp in all_cps if ucd18.general_category(cp) == "Zs"]
    old_hangul = [cp for cp in all_cps if ucd18.hangul_syllable_type(cp) in ("L", "V", "T")]
    old_hangul_spans = count_spans(old_hangul)
    compat_entries = [cp for cp in all_cps if ucd18.nfkc(chr(cp)) != chr(cp)]
    uts39_allowed = len(ucd18.uts39_identifier_status())
    uts39_allowed_spans = count_spans(sorted(ucd18.uts39_identifier_status()))
    conf_stats = uts39.confusable_stats()

    # Check how many scalars have IdentifierStatus=Allowed vs text-policy base_rules.
    tp_allow_u39_deny = [cp for cp in all_cps if tp_ff[cp][0] and cp not in ucd18.uts39_identifier_status()]
    tp_deny_u39_allow = [cp for cp in all_cps if not tp_ff[cp][0] and cp in ucd18.uts39_identifier_status()]

    summary = {
        "edition": EDITION,
        "total_scalars": len(all_cps),
        "p_freeform_policy": p_freeform.policy_string,
        "p_ident_policy": p_ident.policy_string,
        "classes": {
            "FreeformClass": res_ff,
            "IdentifierClass": res_id,
            "FreeformClass_vs_label": res_lab_ff,
            "FreeformClass_vs_source": res_src_ff,
        },
        "uts39_profile": {
            "allowed_scalars": uts39_allowed,
            "allowed_spans": uts39_allowed_spans,
            "tp_allow_u39_deny": len(tp_allow_u39_deny),
            "tp_deny_u39_allow": len(tp_deny_u39_allow),
            "tp_deny_u39_allow_examples": sample_cps(tp_deny_u39_allow, 10),
        },
        "special_scalars": blank_checks,
        "mechanism_sizes": {
            "width_map_entries": width_entries,
            "width_map_spans": width_spans,
            "to_lowercase_entries": lower_entries,
            "zs_count": len(zs_entries),
            "zs_cps": sample_cps(zs_entries, 25),
            "old_hangul_jamo_count": len(old_hangul),
            "old_hangul_jamo_spans": old_hangul_spans,
            "has_compat_count": len(compat_entries),
            "confusables": conf_stats,
        },
    }

    for key in ("FreeformClass", "IdentifierClass", "FreeformClass_vs_label", "FreeformClass_vs_source"):
        c = summary["classes"][key]
        print(f"\n=== {key} ===")
        print(f"  PRECIS allowed scalars: {c['precis_allowed_scalars']} ({c['precis_allowlist_spans']} spans)")
        print(f"  tp allows, PRECIS denies: {c['tp_allow_precis_deny_count']} ({c['tp_allow_precis_deny_spans']} spans)")
        for k, v in c["tp_allow_precis_deny_by_cat"].items():
            print(f"    {k}: {v['count']} {v['examples']}")
        print(f"  tp denies, PRECIS allows: {c['tp_deny_precis_allow_count']} ({c['tp_deny_precis_allow_spans']} spans) rules={c['tp_deny_precis_allow_rules']} {c['tp_deny_precis_allow_examples']}")

    print("\n=== Mechanism sizes ===")
    print(json.dumps(summary["mechanism_sizes"], indent=2))
    print("\n=== UTS #39 IdentifierStatus ===")
    print(json.dumps(summary["uts39_profile"], indent=2))

    if args.out:
        Path(args.out).write_text(json.dumps(summary, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
