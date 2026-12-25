"""Parity comparison: label@1, prose@1, review mixed-script vs PRECIS and UTS #39,
plus RFC 5892 CONTEXTJ vs text-policy joiner contexts (invisibles@1 + paste-debris@1).

Corpora (read-only):
1. FLORES-200 dev (all 204 varieties = 203,388 sentences).
2. Public repository corpus: deterministic identifier-like and value-like strings extracted
   from `/corpora/repo-corpus/clones/` (read-only `git show`).
3. Test battery: all 411 cases in `text-policy/tools/battery/cases.json`
   (193 samples, 155 names, 63 Japanese items).

Run from the repository root (requires a checkout and built libtext_policy_ffi.so):
    uv run --offline --no-project python -I text-policy/tools/standards/parity.py \
        --lib target/release/libtext_policy_ffi.so \
        --binding text-policy-ffi/bindings/python \
        --out target/standards/parity.json
"""

import argparse
from collections import Counter, defaultdict
import glob
import json
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import precis  # noqa: E402
import ucd18   # noqa: E402
import uts39   # noqa: E402

ROOT = Path(__file__).resolve().parents[3]
FLORES_DEV = Path("/corpora/flores-200/flores200_dataset/dev")
REPO_CLONES = Path("/corpora/repo-corpus/clones")
BATTERY = ROOT / "text-policy/tools/battery/cases.json"
EDITION = "u18.0.0-e18.0-cldr49-r1"


def esc(s: str) -> str:
    return "".join(c if 0x20 <= ord(c) <= 0x7E else f"U+{ord(c):04X}" for c in s)


def load_battery() -> list[tuple[str, str, str]]:
    """Return (group, id, text) for every valid UTF-8 item in cases.json."""
    data = json.loads(BATTERY.read_text(encoding="utf-8"))
    items = []
    for section in ("samples", "names", "japanese"):
        for entry in data[section]:
            if "bytes" in entry:
                raw = bytes.fromhex(entry["bytes"])
                try:
                    text = raw.decode("utf-8")
                except UnicodeDecodeError:
                    continue
            elif entry.get("text"):
                text = "".join(chr(int(cp[2:], 16)) for cp in entry["text"].split(" "))
            else:
                text = ""
            items.append((section, entry["id"], text))
    return items


def load_repo_values() -> list[tuple[str, str, str]]:
    """Deterministically extract ~2,000 real strings (labels/values/identifiers) from repo-corpus clones."""
    repos = [
        ("mozilla-l10n_firefox-l10n.git", (".ftl", ".properties")),
        ("unicode-org_cldr.git", (".xml",)),
        ("LibreOffice_translations.git", (".po",)),
        ("nextcloud_server.git", (".json",)),
        ("wikimedia_mediawiki.git", (".json",)),
        ("keymanapp_keyboards.git", (".kmn", ".kpj")),
        ("silnrsi_sldr.git", (".xml",)),
        ("Ezhil-Language-Foundation_open-tamil.git", (".py",)),
    ]
    out = []
    seen = set()
    str_re = re.compile(r'msgstr\s+"([^"]{2,80})"|^\s*[a-zA-Z0-9._-]+\s*=\s*([^\n]{2,80})$|"([^"]{2,80})"', re.M)
    for rname, exts in repos:
        gdir = REPO_CLONES / rname
        if not gdir.exists():
            continue
        tag = rname.split("_")[-1].replace(".git", "")
        try:
            paths = subprocess.check_output(
                ["git", "-C", str(gdir), "ls-tree", "-r", "--name-only", "HEAD"],
                text=True, stderr=subprocess.DEVNULL,
            ).splitlines()
        except subprocess.CalledProcessError:
            continue
        cands = [p for p in paths if p.endswith(exts) and "test" not in p.lower()]
        if not cands:
            continue
        step = max(1, len(cands) // 15)
        added = 0
        for p in cands[::step][:15]:
            try:
                raw = subprocess.check_output(["git", "-C", str(gdir), "show", f"HEAD:{p}"], stderr=subprocess.DEVNULL)
            except subprocess.CalledProcessError:
                continue
            try:
                text = raw.decode("utf-8")
            except UnicodeDecodeError:
                continue
            for m in str_re.finditer(text):
                val = (m.group(1) or m.group(2) or m.group(3) or "").strip()
                if not val or val in seen or len(val) > 80:
                    continue
                if any(c in val for c in ("{", "}", "<", ">", "\\n", "\\t")):
                    continue
                seen.add(val)
                out.append((tag, f"{tag}_{added:04d}", val))
                added += 1
                if added >= 250:
                    break
            if added >= 250:
                break
    return out


def first_rule(refused) -> str:
    if not refused.counts:
        return "unknown"
    subj = refused.counts[0].get("subject", {})
    return subj.get("rule", subj.get("kind", "unknown"))


def has_mixed_script_review(rev) -> bool:
    return any(r.get("reason") == "mixed-script-word" for r in rev.reasons)


def classify_joiner_contextj(text: str, i: int) -> tuple[bool, str]:
    cp = ord(text[i])
    ok, _ = precis.check_contextj(text, i)
    prev = text[i - 1] if i > 0 else None
    nxt = text[i + 1] if i + 1 < len(text) else None
    p_ccc = ucd18.combining_class(ord(prev)) if prev else -1
    if cp == 0x200C:
        if p_ccc == 9:
            if nxt is None or nxt.isspace() or ucd18.general_category(ord(nxt))[0] == "P":
                return True, "virama+ZWNJ+boundary"
            if nxt == "\u200D":
                return True, "virama+ZWNJ+ZWJ"
            if ucd18.general_category(ord(nxt))[0] == "M":
                return True, "virama+ZWNJ+mark"
            return True, "virama+ZWNJ+letter"
        if prev and ucd18.joining_type(ord(prev)) in ("R", "U") and nxt and ucd18.joining_type(ord(nxt)) in ("D", "L", "R"):
            return False, "non-dual-prev+ZWNJ+letter"
        if ok:
            return True, "joining-D/L+ZWNJ+R/D"
        if prev and ucd18.script(ord(prev)) == "Ol_Chiki":
            return False, "ol-chiki+ZWNJ"
        if prev and ucd18.script(ord(prev)) == "Sinhala":
            return False, "sinhala-vowel+ZWNJ"
        if prev and 0x0D7A <= ord(prev) <= 0x0D7F:
            return False, "chillu+ZWNJ"
        if prev and 0x06F0 <= ord(prev) <= 0x06F9:
            return False, "persian-digit+ZWNJ"
        if prev == "\u200D":
            return False, "ZWJ+ZWNJ"
        if nxt is None or nxt.isspace() or ucd18.general_category(ord(nxt))[0] == "P":
            return False, "other+ZWNJ+boundary"
        return False, "other-invalid-ZWNJ"
    else:  # U+200D
        if p_ccc == 9:
            if nxt is None or nxt.isspace() or ucd18.general_category(ord(nxt))[0] == "P":
                return True, "virama+ZWJ+boundary"
            return True, "virama+ZWJ+non-boundary"
        if nxt and ucd18.combining_class(ord(nxt)) == 9:
            return False, "letter+ZWJ+virama"
        if prev == "\u05BD" or nxt == "\u05BD":
            return False, "hebrew-meteg-ZWJ"
        if prev == "\u0905" and nxt == "\u0945":
            return False, "marathi-A+ZWJ+candraE"
        if prev and ucd18.script(ord(prev)) == "Arabic":
            return False, "arabic-ZWJ"
        if (prev and ord(prev) >= 0x2000) or (nxt and ord(nxt) >= 0x2000):
            return False, "emoji-or-symbol-ZWJ"
        return False, "other-invalid-ZWJ"


def analyze_corpus(
    label: str,
    rows: list[tuple[str, str, str]],
    p_label,
    p_prose,
    p_source,
    tp_opts,
    tp,
    check_joiners: bool = False,
) -> dict:
    total = len(rows)
    # Counters: (tp_outcome, std_outcome, reason)
    lab_vs_nn = Counter()
    lab_vs_nn_ex = {}
    lab_vs_ff = Counter()
    lab_vs_ff_ex = {}
    prose_vs_ff = Counter()
    prose_vs_ff_ex = {}
    lab_vs_u39 = Counter()
    lab_vs_u39_ex = {}
    ms_vs_rl = Counter()
    ms_vs_rl_ex = {}
    joiner_cmp = Counter()
    joiner_ex = {}

    for grp, iid, text in rows:
        # Run text-policy admission.
        rl = p_label.admit(text, options=tp_opts)
        rp = p_prose.admit(text, options=tp_opts)
        l_ok = rl.outcome == tp.Outcome.PASS
        p_ok = rp.outcome == tp.Outcome.PASS
        l_rule = "" if l_ok else first_rule(rl)
        p_rule = "" if p_ok else first_rule(rp)

        # Run PRECIS Nickname & FreeformClass.
        nn = precis.nickname_enforce(text)
        ff = precis.freeform_class(text)

        # Run UTS #39.
        u_ok, u_cp = uts39.is_identifier_allowed(text)
        u_rl = uts39.restriction_level(text)

        # label@1 vs PRECIS Nickname
        if l_ok != nn.accepted:
            key = f"label_only:{l_rule or 'ok'}|nn:{nn.reason}" if l_ok else f"nn_only:{l_rule}"
            lab_vs_nn[key] += 1
            if key not in lab_vs_nn_ex:
                lab_vs_nn_ex[key] = (iid, grp, esc(text)[:90], nn.reason, l_rule)
        else:
            lab_vs_nn["agree_accept" if l_ok else "agree_refuse"] += 1

        # label@1 vs PRECIS FreeformClass
        if l_ok != ff.accepted:
            key = f"label_only:{ff.reason}" if l_ok else f"ff_only:{l_rule}"
            lab_vs_ff[key] += 1
            if key not in lab_vs_ff_ex:
                lab_vs_ff_ex[key] = (iid, grp, esc(text)[:90], ff.reason, l_rule)
        else:
            lab_vs_ff["agree_accept" if l_ok else "agree_refuse"] += 1

        # prose@1 vs PRECIS FreeformClass
        if p_ok != ff.accepted:
            key = f"prose_only:{ff.reason}" if p_ok else f"ff_only:{p_rule}"
            prose_vs_ff[key] += 1
            if key not in prose_vs_ff_ex:
                prose_vs_ff_ex[key] = (iid, grp, esc(text)[:90], ff.reason, p_rule)
        else:
            prose_vs_ff["agree_accept" if p_ok else "agree_refuse"] += 1

        # label@1 vs UTS #39 IdentifierStatus (note: sentences contain spaces/punct so mostly Unrestricted).
        if l_ok != u_ok:
            key = "label_only" if l_ok else "u39_only"
            lab_vs_u39[key] += 1
            if key not in lab_vs_u39_ex:
                lab_vs_u39_ex[key] = (iid, grp, esc(text)[:90], f"U+{u_cp:04X}" if u_cp is not None else "", l_rule)
        else:
            lab_vs_u39["agree_accept" if l_ok else "agree_refuse"] += 1

        # Mixed-script-words@1 (via label@1 or review) vs UTS #39 RestrictionLevel (only on texts with Allowed chars or comparing mixed-script).
        l_ms = (not l_ok and l_rule == "mixed-script-words@1")
        if label != "flores" or l_ms or u_rl in ("Moderately Restrictive", "Minimally Restrictive"):
            key = f"ms={int(l_ms)}|rl={u_rl}"
            ms_vs_rl[key] += 1
            if key not in ms_vs_rl_ex:
                ms_vs_rl_ex[key] = (iid, grp, esc(text)[:90], l_rule)
        else:
            ms_vs_rl["agree_non_mixed"] += 1

        # RFC 5892 CONTEXTJ vs text-policy joiner contexts (prose@1 and source@1).
        if check_joiners and ("\u200C" in text or "\u200D" in text):
            rs = p_source.admit(text, options=tp_opts)
            s_inv_spans = set()
            if rs.outcome != tp.Outcome.PASS:
                for v in rs.violations:
                    loc = v.get("location", {})
                    if v.get("reason", {}).get("rule") == "invisibles@1":
                        sp = loc.get("span")
                        if isinstance(sp, list) and len(sp) == 2:
                            s_inv_spans.add((sp[0], sp[1]))
            pro_del = set()
            if rp.outcome == tp.Outcome.PASS:
                for rep in rp.repairs:
                    if rep.get("rule") == "paste-debris@1":
                        src = rep.get("source", {})
                        sp = src.get("span") if src.get("kind") == "exact" else None
                        if isinstance(sp, list) and len(sp) == 2:
                            pro_del.add((sp[0], sp[1]))
            pro_inv = set()
            if rp.outcome != tp.Outcome.PASS:
                for v in rp.violations:
                    if v.get("reason", {}).get("rule") == "invisibles@1":
                        sp = v.get("location", {}).get("span")
                        if isinstance(sp, list) and len(sp) == 2:
                            pro_inv.add((sp[0], sp[1]))
            b_idx = 0
            for i, ch in enumerate(text):
                blen = len(ch.encode("utf-8"))
                use_idx = i if (rs.outcome != tp.Outcome.PASS and rs.ingress.get("offset_unit") == "code_points") else b_idx
                if ch in ("\u200C", "\u200D"):
                    cj_ok, cj_cat = classify_joiner_contextj(text, i)
                    tp_src_ok = not any(st <= use_idx < en for st, en in s_inv_spans)
                    tp_state = "src_refuse" if not tp_src_ok else "src_pass"
                    if rp.outcome == tp.Outcome.PASS:
                        tp_state += "+prose_delete" if any(a <= i < b for a, b in pro_del) else "+prose_keep"
                    elif any(a <= i < b for a, b in pro_inv):
                        tp_state += "+prose_refuse(invisibles@1)"
                    else:
                        tp_state += "+prose_refuse(other)"
                    jkey = f"U+{ord(ch):04X}|ctxj={int(cj_ok)}|{cj_cat}|{tp_state}"
                    joiner_cmp[jkey] += 1
                    if jkey not in joiner_ex:
                        lo, hi = max(0, i - 3), min(len(text), i + 4)
                        joiner_ex[jkey] = (iid, grp, esc(text[lo:hi]))
                b_idx += blen

    # For battery and repo values, also run review() on every item to compare review's mixed-script-word directly!
    rev_ms_vs_rl = Counter()
    rev_ms_vs_rl_ex = {}
    if label != "flores":
        for grp, iid, text in rows:
            rev = tp.review(EDITION, text, tp_opts, medium="string", lib_path=tp._lib_path)
            rms = has_mixed_script_review(rev)
            u_rl = uts39.restriction_level(text)
            key = f"rev_ms={int(rms)}|rl={u_rl}"
            rev_ms_vs_rl[key] += 1
            if key not in rev_ms_vs_rl_ex:
                rev_ms_vs_rl_ex[key] = (iid, grp, esc(text)[:90])

    return {
        "label": label,
        "total": total,
        "label_vs_nickname": dict(lab_vs_nn.most_common()),
        "label_vs_nickname_ex": lab_vs_nn_ex,
        "label_vs_freeform": dict(lab_vs_ff.most_common()),
        "label_vs_freeform_ex": lab_vs_ff_ex,
        "prose_vs_freeform": dict(prose_vs_ff.most_common()),
        "prose_vs_freeform_ex": prose_vs_ff_ex,
        "label_vs_u39_allowed": dict(lab_vs_u39.most_common()),
        "label_vs_u39_allowed_ex": lab_vs_u39_ex,
        "mixed_script_vs_rl": dict(ms_vs_rl.most_common()),
        "mixed_script_vs_rl_ex": ms_vs_rl_ex,
        "review_mixed_script_vs_rl": dict(rev_ms_vs_rl.most_common()),
        "review_mixed_script_vs_rl_ex": rev_ms_vs_rl_ex,
        "joiner_contextj_vs_tp": dict(joiner_cmp.most_common()),
        "joiner_contextj_vs_tp_ex": joiner_ex,
    }


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lib", required=True)
    ap.add_argument("--binding", required=True)
    ap.add_argument("--out", default="")
    args = ap.parse_args()

    sys.path.insert(0, str(Path(args.binding).resolve()))
    import text_policy as tp  # noqa: E402

    opts = tp.Options.for_max_input(65536, lib_path=args.lib)
    p_label = tp.Policy.build(edition=EDITION, preset="label@1", repertoire="any", lib_path=args.lib)
    p_prose = tp.Policy.build(edition=EDITION, preset="prose@1", repertoire="any", lib_path=args.lib)
    p_source = tp.Policy.build(edition=EDITION, preset="source@1", repertoire="any", lib_path=args.lib)

    tp._lib_path = args.lib

    # 1. Battery
    bat_rows = load_battery()
    print(f"Running battery ({len(bat_rows)} cases)...")
    res_bat = analyze_corpus("battery", bat_rows, p_label, p_prose, p_source, opts, tp, check_joiners=True)

    # 2. Repo values sample
    repo_rows = load_repo_values()
    print(f"Running repo values sample ({len(repo_rows)} values)...")
    res_repo = analyze_corpus("repo-values", repo_rows, p_label, p_prose, p_source, opts, tp, check_joiners=True)

    # 3. FLORES-200 dev (all 204 varieties)
    flores_rows = []
    for fp in sorted(glob.glob(str(FLORES_DEV / "*.dev"))):
        variety = Path(fp).stem
        for idx, line in enumerate(Path(fp).read_text(encoding="utf-8").split("\n"), 1):
            if idx == 998 and line == "":
                continue
            if line or idx <= 997:
                flores_rows.append((variety, f"{variety}/{idx:04d}", line))
    print(f"Running FLORES-200 dev ({len(flores_rows)} sentences)...")
    res_flores = analyze_corpus("flores", flores_rows, p_label, p_prose, p_source, opts, tp, check_joiners=True)

    out = {"battery": res_bat, "repo": res_repo, "flores": res_flores}
    for name in ("battery", "repo", "flores"):
        r = out[name]
        print(f"\n================ {name} (n={r['total']}) ================")
        for sec in ("label_vs_nickname", "label_vs_freeform", "prose_vs_freeform", "label_vs_u39_allowed", "mixed_script_vs_rl", "review_mixed_script_vs_rl"):
            if r[sec]:
                print(f"  {sec}: {r[sec]}")
        if r["joiner_contextj_vs_tp"]:
            print(f"  joiner_contextj_vs_tp ({sum(r['joiner_contextj_vs_tp'].values())} total):")
            for k, v in list(r["joiner_contextj_vs_tp"].items())[:25]:
                print(f"    {v:6d}  {k}  ex={r['joiner_contextj_vs_tp_ex'][k]}")

    if args.out:
        Path(args.out).write_text(json.dumps(out, indent=2, ensure_ascii=True) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
