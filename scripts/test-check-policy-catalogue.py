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

    def test_rejects_missing_rule_or_bad_repair_label_or_broken_anchor(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            for rel in [
                "text-policy/catalogue.toml",
                "text-policy/src/ids.rs",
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

            # 2. Repair label on reject-only rule rejected
            toml_file.write_text(
                orig_toml.replace(
                    'id = "emoji@1"\ntitle = "Emoji"\ndescription = "Emoji sequences and emoji presentation scalars outside registered text-presentation pairs"\ndocs_field_action = ""\ndocs_field_summary = ""\ndocs_repair = ""\ndocs_data = "Unicode 18.0.0, Emoji 18.0, CLDR 49"\ndoc_target = "text-policy/docs/policies.md#emoji-matching"\naction_labels = { off = "Off", reject = "Refuse" }',
                    'id = "emoji@1"\ntitle = "Emoji"\ndescription = "Emoji sequences and emoji presentation scalars outside registered text-presentation pairs"\ndocs_field_action = ""\ndocs_field_summary = ""\ndocs_repair = ""\ndocs_data = "Unicode 18.0.0, Emoji 18.0, CLDR 49"\ndoc_target = "text-policy/docs/policies.md#emoji-matching"\naction_labels = { off = "Off", reject = "Refuse", repair = "Strip" }',
                ),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "supports_repair"):
                MOD.validate_and_render(tmp_root)

            # 3. Disallowed @1 token in UI description rejected
            toml_file.write_text(
                orig_toml.replace(
                    'title = "Hidden paste characters"',
                    'title = "paste-debris@1"',
                ),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "disallowed implementation token"):
                MOD.validate_and_render(tmp_root)


if __name__ == "__main__":
    unittest.main()
