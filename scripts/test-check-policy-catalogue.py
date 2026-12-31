"""Tests for scripts/check-policy-catalogue.py."""

import importlib.util
import shutil
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "check_policy_catalogue", ROOT / "scripts/check-policy-catalogue.py"
)
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)


class PolicyCatalogueTests(unittest.TestCase):
    def test_repo_catalogue_validates_and_generates_cleanly(self):
        outputs = MOD.validate_and_render(ROOT)
        self.assertEqual(len(outputs), 3)
        for path, _, generated in outputs:
            self.assertTrue(len(generated) > 100, f"expected content for {path}")

    def test_rejects_bad_anchor_repair_text_or_implementation_token(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            for rel in [
                "text-policy/catalogue.toml",
                "text-policy/src/ids.rs",
                "text-policy/src/policy.rs",
                "text-policy/src/profile/repertoire.rs",
                "text-policy/src/inspection/review.rs",
                "text-policy/docs/policies.md",
                "text-policy/src/generated_catalogue.rs",
                "text-policy-debugger/src/generated_catalogue.rs",
            ]:
                src = ROOT / rel
                dst = tmp_root / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                if src.is_file():
                    shutil.copy2(src, dst)
                else:
                    dst.write_text("", encoding="utf-8")

            toml_file = tmp_root / "text-policy/catalogue.toml"
            orig_toml = toml_file.read_text(encoding="utf-8")

            # 1. Broken doc anchor rejected
            toml_file.write_text(
                orig_toml.replace(
                    "text-policy/docs/policies.md#hidden-tag-payloads",
                    "text-policy/docs/policies.md#no-such-anchor",
                ),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "no heading anchor|anchor"):
                MOD.validate_and_render(tmp_root)

            def rejects(old, new, message):
                self.assertIn(old, orig_toml)
                toml_file.write_text(orig_toml.replace(old, new, 1), encoding="utf-8")
                with self.assertRaisesRegex(ValueError, message):
                    MOD.validate_and_render(tmp_root)

            # 2. Repair text must match whether the engine can repair the rule
            rejects('title = "Emoji"\n', 'title = "Emoji"\nrepair_effect = "removes them"\n', "supports_repair")
            rejects('repair_effect = "removes them"\n', "", "supports_repair")
            rejects('repair_effect = "removes them"', 'repair_effect = "Removes them."', "start lowercase")
            rejects('title = "Emoji"\n', 'title = "Emoji"\naction_labels = { off = "Off" }\n', "unknown keys")

            # 3. Every rule says what to do, and every reason, check, unit and review reason has its
            # entry, in order, as a sentence.
            rejects('next_step = "Remove the emoji, or describe it in words."\n', "", "next_step")
            rejects(
                'next_step = "Remove the emoji, or describe it in words."',
                'next_step = "remove the emoji"',
                "write a sentence",
            )
            rejects('id = "limit:max"', 'id = "limit:maximum"', "reasons: expected the IDs")
            rejects('id = "review:tab"\n', 'id = "review:tabs"\n', "review_reasons: expected the IDs")
            rejects('[[units]]\nid = "utf16"', '[[units]]\nid = "utf-16"', "units: expected the IDs")

            # 4. Labels shown side by side must read differently
            rejects(
                'title = "Control characters and line feeds"',
                'title = "All control characters"',
                "read the same",
            )
            rejects(
                'title = "Greek text"',
                'title = "Latin text"',
                "read the same",
            )
            rejects('short_label = "Greek text"', 'short_label = "Latin text"', "read the same")
            rejects('content_label = "Tabs"', 'content_label = "Control characters"', "repeats the title")
            rejects(
                'content_label = "Hidden tag text"',
                'content_label = "Control characters"',
                "rule content labels",
            )

            # 5. Disallowed @1 token in UI description rejected
            toml_file.write_text(
                orig_toml.replace(
                    'title = "Hidden paste characters"',
                    'title = "paste-debris@1"',
                ),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "disallowed implementation token"):
                MOD.validate_and_render(tmp_root)
            toml_file.write_text(orig_toml, encoding="utf-8")

            # 6. The field table lists exactly the rules the presets in policy.rs select
            policy_file = tmp_root / "text-policy/src/policy.rs"
            tag_payloads = "    (RuleId::TAG_PAYLOADS, Action::Reject),\n"
            self.assertIn(tag_payloads, policy_file.read_text(encoding="utf-8"))
            policy_file.write_text(
                policy_file.read_text(encoding="utf-8").replace(
                    tag_payloads,
                    "    (RuleId::EMOJI, Action::Reject),\n" + tag_payloads,
                    1,
                ),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "FIELD_TABLE_ORDER"):
                MOD.validate_and_render(tmp_root)

    def test_rejects_hardcoded_rule_titles_in_web_or_extension(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            for rel in [
                "text-policy/catalogue.toml",
                "text-policy/src/ids.rs",
                "text-policy/src/policy.rs",
                "text-policy/src/profile/repertoire.rs",
                "text-policy/src/inspection/review.rs",
                "text-policy/docs/policies.md",
                "text-policy/src/generated_catalogue.rs",
                "text-policy-debugger/src/generated_catalogue.rs",
            ]:
                src = ROOT / rel
                dst = tmp_root / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                if src.is_file():
                    shutil.copy2(src, dst)
                else:
                    dst.write_text("", encoding="utf-8")
            ui = tmp_root / "web/debugger/ui.mjs"
            ui.parent.mkdir(parents=True, exist_ok=True)
            ui.write_text('const t = "Direction overrides";\n', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Direction overrides"):
                MOD.validate_and_render(tmp_root)


class CoverageTests(unittest.TestCase):
    FILES = [
        "text-policy/catalogue.toml",
        "text-policy/coverage/dispositions.toml",
        "text-policy/coverage/u18.0r1/inventory.json",
        "text-policy/coverage/u18.0r1/audit.md",
    ]

    def copy(self, tmp_root):
        for rel in self.FILES:
            dst = tmp_root / rel
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / rel, dst)
        # Mechanisms cite test functions anywhere in the crate's Rust sources.
        for src in (ROOT / "text-policy").rglob("*.rs"):
            dst = tmp_root / src.relative_to(ROOT)
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst)

    def test_repo_dispositions_hold_against_the_inventory(self):
        (page, current, generated), = MOD.validate_coverage(ROOT)
        self.assertEqual(page.name, "audit.md")
        self.assertEqual(current, generated)

    def test_rejects_a_wrong_relation_and_an_uncovered_rule(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            self.copy(tmp_root)
            dispositions = tmp_root / "text-policy/coverage/dispositions.toml"
            text = dispositions.read_text(encoding="utf-8")
            exact = 'definition = "controls@1"\nrelation = "exact"'
            self.assertIn(exact, text)
            dispositions.write_text(text.replace(exact, exact.replace("exact", "subset")), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "relation is exact, not subset"):
                MOD.validate_coverage(tmp_root)
            dispositions.write_text(
                text.replace('definition = "private-use@1"', 'definition = "unassigned@1"'),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "private-use@1"):
                MOD.validate_coverage(tmp_root)

    def test_a_deferred_predicate_that_becomes_inspectable_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            self.copy(tmp_root)
            dispositions = tmp_root / "text-policy/coverage/dispositions.toml"
            text = dispositions.read_text(encoding="utf-8")
            dispositions.write_text(
                text.replace('predicate = "prop/Deprecated@1"', 'predicate = "prop/gc/Sk@1"'),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "now inspectable"):
                MOD.validate_coverage(tmp_root)




class ReservedNameTests(unittest.TestCase):
    def test_valid_catalogue_passes(self):
        MOD.check_definition_names({"prose@1"}, {"latin-text@1"}, {"emoji@1"}, ["review:emoji"], ["limit:max"])

    def test_rejects_reserved_and_colliding_names(self):
        bad_cases = [
            ({"prose@1"}, {"latin-text@1"}, {"u2212@1"}, ["review:a"], [], "scalar span"),
            ({"prose@1"}, {"latin-text@1"}, {"u0a@1"}, ["review:a"], [], "scalar span"),
            ({"prose@1"}, {"latin-text@1"}, {"bytes@1"}, ["review:a"], [], "reserved name"),
            ({"prose@1"}, {"latin-text@1"}, {"scalars@1"}, ["review:a"], [], "reserved name"),
            ({"prose@1"}, {"latin-text@1"}, {"utf16@1"}, ["review:a"], [], "reserved name"),
            ({"prose@1"}, {"latin-text@1"}, {"graphemes@1"}, ["review:a"], [], "reserved name"),
            ({"prose@1"}, {"latin-text@1"}, {"bom@1"}, ["review:a"], [], "reserved name"),
            ({"prose@1"}, {"latin-text@1"}, {"any@1"}, ["review:a"], [], "reserved name"),
            ({"prose@1"}, {"latin-text@1"}, {"tp2@1"}, ["review:a"], [], "policy marker"),
            ({"prose@1"}, {"latin-text@1"}, {"kind:foo@1"}, ["review:a"], [], "kind: prefix"),
            ({"prose@1"}, {"latin-text@1"}, {"emoji"}, ["review:a"], [], "exact name@N"),
            ({"prose@1"}, {"latin-text@1"}, {"emoji@0"}, ["review:a"], [], "exact name@N"),
            ({"prose@1"}, {"prose@1"}, {"emoji@1"}, ["review:a"], [], "presets and packs share"),
            ({"prose@1"}, {"latin-text@1"}, {"emoji@1"}, ["emoji@1"], [], "review: prefix"),
            ({"prose@1"}, {"latin-text@1"}, {"emoji@1"}, ["review:emoji"], ["emoji@1"], "rules and reasons share"),
        ]
        for presets, packs, rules, review_ids, reason_ids, pattern in bad_cases:
            with self.subTest(pattern=pattern, rules=rules, review_ids=review_ids):
                with self.assertRaisesRegex(ValueError, pattern):
                    MOD.check_definition_names(presets, packs, rules, review_ids, reason_ids)

if __name__ == "__main__":
    unittest.main()
