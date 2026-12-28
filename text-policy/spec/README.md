# text-policy specification

text-policy's permanent contract is three documents: the `tp1:` policy string, the `core` evaluation semantics and the edition manifest. Implement a reader, writer, evaluator or ledger verifier (a checker for repair records) from them alone, and check it against the vectors below. The current implementation's caps and failure behaviour belong to this release, not to the contract, and its measured costs are evidence, not promises. [Guarantees, limits and measured costs](../docs/guarantees.md)

- **[Policy string 1](policy-string-1.md):** the `tp1:` string, the one stored spelling of a policy (grammar, canonical spelling, checksum, reader checks with error kinds, precedence and byte ranges, unavailable definitions, and short forms people type).
- **[The `core@1` evaluation contract](core-1.md):** admission of one field's text (stages, refusals, coordinate units, repair records, replay, NFC records, provenance, idempotence and declared field equivalences).
- **[Edition manifest 1](edition-manifest-1.md):** what an edition ID pins and how its digest is computed, the edition registry, installation checks, unavailable editions, and support and retirement.

## How the versions relate

Each identifier answers one question, and none substitutes for another: an edition is not a semantics version, and an ABI (application binary interface) version says nothing about how to read an inspection result.

- **`tp1` marker:** identifies the policy string grammar, together with `core@1` semantics and strict decoding; changes when a new representation or semantics version needs a new marker.
- **`core@1`:** identifies the evaluation semantics every `tp1:` string selects; never changes within `tp1`.
- **Edition ID and manifest digest:** identifies the Unicode, Emoji and CLDR (Common Locale Data Repository) data and algorithm revisions; any data, algorithm revision or tailoring change gets a new edition.
- **Rule, pack and preset IDs (such as `invisibles@1` or `invisibles@2` when stored, or bare `invisibles` when typed):** identify one definition each, which the edition digest does not cover; a changed algorithm, parameter, fixed list or action gets a new ID.
- **`inspection-experimental-3`:** identifies the experimental inspection result (vocabulary, counting units and result shape); any release can change it, with a new tag.
- **C ABI version 1.0 (`TP_ABI_VERSION_MAJOR`, `TP_ABI_VERSION_MINOR`):** identifies how to call admission through the C library; the minor version changes for an addition, and the major version and library name change for anything else.
- **Experimental tier 7 (`tp_experimental_v7_t`, from `tp_experimental_api(7)`):** identifies how to call experimental findings, inspection, review, cleaning, check, scalar names and batch admission through the C library; a changed experimental call, request or finding layout gets a new tier with its own table.

A stored policy needs only its `tp1:` string, which names its edition and definitions. Inspection is outside this contract: it is experimental, and its format tag and tier change independently of everything above. [Stability tiers](../docs/guarantees.md#stability-tiers) · [C header](../../text-policy-ffi/include/text_policy.h)

## Supported editions

This release supports one edition, `u18.0r1` (Unicode 18.0.0, Emoji 18.0, CLDR 49), with manifest digest `89a772f732d54cee75484d0534adf822bf7bac1f7a8fbeddde61163a6c9f86de`. [Edition registry](edition-manifest-1.md#edition-registry)

## Conformance vectors

The vectors are part of the specification. Run each one through your implementation and compare the results with the vector's.

- **[vectors.json](vectors/vectors.json)**: The edition manifest with its canonical bytes and digest, and the policy string vectors: valid strings with their components, invalid strings with their error kinds, short forms with their expansions, and invalid short forms. [Vectors](policy-string-1.md#vectors) gives their members.
- **[semantic-core-1.json](vectors/semantic-core-1.json)**: `core@1` admission across all five input forms, each under a pinned policy: a pass gives its accepted text, counts, ingress and repair records; a refusal its failing stage, ingress, every violation in order, the count per subject and, at the candidate or output stage, the refused text. Encoding refusals, several violations at once, declared equivalences and re-entry counterexamples are covered, and so are results that tables older than the edition's get wrong (the ids beginning `edition-`). The vectors hold values, as JSON; an implementation that compares the bytes of its record writes them as [the core specification](core-1.md#refusals) says, with the safety set escaped.

This implementation reproduces every semantic vector in Rust, and in Python and JavaScript through the C library; a second verifier, written apart from the engine, replays every ledger. [conformance_vectors.rs](../tests/conformance_vectors.rs)

### Maintain the vectors

Two maintainer tools in the source repository (not in the release packages) accompany the vectors. `make_vectors.py` writes `vectors.json` from the pinned upstream files and its own copy of the catalogue, without reading the implementation. `verify_vectors.mjs` recomputes the edition digest and reads and writes every policy string in Node.js, with only built-in modules. The gate runs both and requires the generator's output to equal the checked-in file byte for byte. From the repository root:

```sh
uv run --offline --no-project python -I text-policy/spec/vectors/make_vectors.py
node text-policy/spec/vectors/verify_vectors.mjs
cargo test -p text-policy --locked --offline --test conformance_vectors
```
