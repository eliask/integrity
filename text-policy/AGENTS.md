# Working on text-policy

- Preserve the original bytes during inspection and checks so every finding can point to its source. [`inspect` and `check` in lib.rs](src/lib.rs) · [`lossless_recovery_and_budgets_at_every_input_boundary` in conformance.rs](tests/conformance.rs)
- Charge the caller's budgets before doing work or growing scratch so a partial scan cannot be mistaken for a pass. Keep the verdict independent of the retained-finding limit. [`scan` in scan.rs](src/scan.rs)
- Give each destination one default and keep its rules at the destination boundary so ordinary inspection accepts all valid UTF-8. [Inspector commands](docs/inspector.md) · [CLI fixtures](tests/fixtures/inspector)
- Assign a new policy or edit ID when its accepted spellings, match boundaries or output change so callers can keep the behavior they selected. [Policy IDs](docs/policies.md) · [Unicode inputs](tools/README.md)
