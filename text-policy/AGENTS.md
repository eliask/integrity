# Working on text-policy

- Cite upstream rules with pinned links and compare against upstream only in the offline runner, never in CI or the gate. Copy no upstream code, data or tests into the repository, because several sources are copyleft and copies go stale. Runtime tables a preset cannot work without are the exception and keep their notice. [Offline runner](tools/conformance) · [X tables](src/profile/x/data.rs)
- Preserve the original bytes during inspection and checks so every finding can point to its source. [`inspect` and `check` in lib.rs](src/lib.rs) · [`lossless_recovery_and_budgets_at_every_input_boundary` in conformance.rs](tests/conformance.rs)
- Charge the caller's budgets before doing work or growing scratch so a partial scan cannot be mistaken for a pass. Keep the verdict independent of the retained-finding limit. [`scan` in scan.rs](src/scan.rs)
- Give each destination one default and keep its rules at the destination boundary so ordinary inspection accepts all valid UTF-8. [Inspector commands](docs/inspector.md) · [CLI fixtures](tests/fixtures/inspector)
- Assign a new policy, edit or preset ID when its accepted spellings, match boundaries, counts or output change so callers can keep the behavior they selected. [Policy IDs](docs/policies.md) · [Preset IDs](docs/destinations.md#preset-ids) · [Unicode inputs](tools/README.md)
