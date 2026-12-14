# Platform limits and adapter boundaries

Core `core@1` policies in `text-policy` are single-field and platform-free. They do not bundle built-in destination presets, weighted character counters, URL parsers, or multi-field orchestration. [Policy specification](../spec/README.md) · [Rust API guide](design.md)

## Expressible ordinary limits

When a receiving system limits length in UTF-8 bytes, Unicode scalars, UTF-16 code units, or extended grapheme clusters, set those inclusive bounds directly via `PolicyBuilder::min_limit` and `PolicyBuilder::max_limit`, `Profile::limit`, or the `limits` object in a schema-1 policy document.

| Need | Core configuration | Notes |
| --- | --- | --- |
| Byte, scalar, UTF-16, or grapheme bounds | `PolicyBuilder::min_limit` / `max_limit` | Measured on final output `y`. |
| Multiline body text with pack guard | `FieldId::PROSE_V1` with `PackSet` | Repairs CR and line-end whitespace; checks repertoire before NFC. |
| Compact single-line labels | `FieldId::LABEL_V1` with `PackSet` | Trims outer whitespace, normalizes spaces/hyphens, rejects line breaks and repeated spaces. |
| Rich-text span preservation | `AdmissionRequirements::new().with_require_edit_map(true)` | Projects original spans with `EditMap::project_span`; refuses ambiguous or deleted spans. |

## Adapter-specific checks

Platform rules that go beyond single-field `core@1` semantics—such as weighted URL/emoji counting, combining a body with a separate warning field, serializing tag lists, or enforcing platform-specific character filters—belong in an outer adapter layer around `text-policy`. Adapters compose `Execution::register_source`, `Profile::apply_in` or `Profile::apply_into_with_requirements`, `Execution::charge_input_bytes`, `Execution::charge_output_bytes`, and `EditMap::project_span`. [Project spans and share an execution](design.md#project-spans-and-share-an-execution-across-fields) · [Adapter seam tests](../tests/adapter_seam.rs) · [Ingress guard demo](../examples/ingress_guard_demo.rs)

## Preset IDs

Built-in destination presets (`Profile::named`, `--dest`, and `target hn`) are retired from `text-policy` and `text-inspect`. When an outer adapter envelope versions a destination-specific contract, it uses its own envelope and dated adapter identifiers (such as `name@YYYY-MM`, with `-rN` for intra-month revisions) outside the core schema-1 policy document. [Policy document schema](../spec/policy-document-1.md)
