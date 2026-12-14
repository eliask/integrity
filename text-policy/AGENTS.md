# Working on text-policy

- Cite upstream rules with pinned links and keep the crate free of copied upstream code, data, or tests that carry incompatible licenses or drift from pinned specifications. [Policy specification](spec/README.md) · [Unicode inputs](tools/README.md)
- Preserve the original bytes during inspection and checks so every finding can point to its source. [`inspect_input` and `Profile::evaluate` in lib.rs](src/lib.rs) · [`lossless_recovery_and_budgets_at_every_input_boundary` in conformance.rs](tests/conformance.rs)
- Charge the caller's budgets before doing work or growing scratch so a partial scan cannot be mistaken for a pass. Keep the verdict independent of the retained-finding limit. [`scan` in scan.rs](src/scan.rs)
- Keep core inspection and policies single-field and platform-free, and handle destination-specific rules at the adapter boundary so ordinary inspection accepts all valid UTF-8. [Inspector commands](docs/inspector.md) · [CLI fixtures](tests/fixtures/inspector)
- Assign a new policy or edit ID when its accepted spellings, match boundaries, counts or output change so callers can keep the behavior they selected. [Policy IDs](docs/policies.md) · [Adapter boundaries](docs/destinations.md#preset-ids) · [Unicode inputs](tools/README.md)
