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
        self.assertEqual(len(outputs), 2)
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
                "text-policy/docs/policies.md",
                "integrity-debugger-wasm/src/generated_catalogue.rs",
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

            # 3. Labels shown side by side must read differently
            rejects(
                'title = "Control characters and line feeds"',
                'title = "All control characters"',
                "read the same",
            )
            rejects(
                'title = "Greek writing system (limited)"',
                'title = "Latin writing system (limited)"',
                "read the same",
            )
            rejects('short_label = "Greek (limited)"', 'short_label = "Latin"', "read the same")
            rejects('content_label = "Tabs"', 'content_label = "Control characters"', "repeats the title")
            rejects(
                'content_label = "Hidden tag text"',
                'content_label = "Control characters"',
                "rule content labels",
            )

            # 4. Disallowed @1 token in UI description rejected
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

            # 5. The field table lists exactly the rules the fields in policy.rs select
            policy_file = tmp_root / "text-policy/src/policy.rs"
            tag_payloads = "    RuleEntry::new(RuleId::TAG_PAYLOADS_V1, RuleAction::Reject),\n"
            self.assertIn(tag_payloads, policy_file.read_text(encoding="utf-8"))
            policy_file.write_text(
                policy_file.read_text(encoding="utf-8").replace(
                    tag_payloads,
                    "    RuleEntry::new(RuleId::EMOJI_V1, RuleAction::Reject),\n" + tag_payloads,
                    1,
                ),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "FIELD_TABLE_ORDER"):
                MOD.validate_and_render(tmp_root)


class CoverageTests(unittest.TestCase):
    FILES = [
        "text-policy/catalogue.toml",
        "text-policy/coverage/dispositions.toml",
        "text-policy/coverage/u18.0.0-e18.0-cldr49-r1/inventory.json",
        "text-policy/coverage/u18.0.0-e18.0-cldr49-r1/audit.md",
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


if __name__ == "__main__":
    unittest.main()
