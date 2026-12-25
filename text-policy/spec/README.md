# text-policy specification

text-policy's permanent contract is three documents: the `tp1:` policy string, the `core@1` evaluation semantics and the edition manifest. Implement a reader, writer, evaluator or ledger verifier from them alone, and check it against the vectors below. The current implementation's caps and failure behaviour belong to this release, not to the contract, and its measured costs are evidence, not promises. [Guarantees, limits and measured costs](../docs/guarantees.md)

| Document | Defines |
| --- | --- |
| [Policy string 1](policy-string-1.md) | The `tp1:` string, the one stored spelling of a policy: grammar, canonical spelling, checksum, the reader's checks with their error kinds, precedence and byte ranges, unavailable definitions, and the short forms that people type. |
| [The `core@1` evaluation contract](core-1.md) | Admission of one field's text: stages, refusals, coordinate units, repair records, replay, NFC records, provenance, idempotence and the declared field equivalences. |
| [Edition manifest 1](edition-manifest-1.md) | What an edition ID pins and how its digest is computed, the edition registry, installation checks, unavailable editions, and support and retirement. |

## How the versions relate

Each identifier answers one question, and none substitutes for another: an edition is not a semantics version, and an ABI version says nothing about how to read an inspection result.

| Identifier | Identifies | Changes when |
| --- | --- | --- |
| `tp1` marker | The policy string grammar, together with `core@1` semantics and strict decoding | A new representation or semantics version needs a new marker. |
| `core@1` | The evaluation semantics every `tp1:` string selects | Never within `tp1`. |
| Edition ID and manifest digest | The Unicode, Emoji and CLDR data and algorithm revisions | Any data, algorithm revision or tailoring change gets a new edition. |
| Rule, pack and preset IDs, such as `invisibles@1` | One definition each, which the edition digest does not cover | A changed algorithm, parameter, fixed list or action gets a new ID. |
| `inspection-experimental-3` | The experimental inspection result: vocabulary, counting units and result shape | Any release can change it, with a new tag. |
| C ABI version 1.0 (`TP_ABI_VERSION_MAJOR`, `TP_ABI_VERSION_MINOR`) | How to call admission through the C library | The minor version, for an addition; the major version and the library name, for anything else. |
| Experimental tier 7 (`tp_experimental_v7_t`, from `tp_experimental_api(7)`) | How to call the experimental findings, inspection, review, cleaning, check and scalar names through the C library | A changed experimental call, request or finding layout: a new tier with its own table. |

A stored policy needs only its `tp1:` string, which names its edition and definitions. Inspection is outside this contract: it is experimental, and its format tag and tier change independently of everything above. [Stability tiers](../docs/guarantees.md#stability-tiers) · [C header](../../text-policy-ffi/include/text_policy.h)

## Supported editions

This release supports one edition, `u18.0.0-e18.0-cldr49-r1` (Unicode 18.0.0, Emoji 18.0, CLDR 49), with manifest digest `6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded`. [Edition registry](edition-manifest-1.md#edition-registry)

## Conformance vectors

The vectors are part of the specification. Run each one through your implementation and compare the results with the vector's.

- **[vectors.json](vectors/vectors.json)**: The edition manifest with its canonical bytes and digest, and the policy string vectors: valid strings with their components, invalid strings with their error kinds, short forms with their expansions, and invalid short forms. [Vectors](policy-string-1.md#vectors) gives their members.
- **[semantic-core-1.json](vectors/semantic-core-1.json)**: `core@1` admission across all five input forms, each under a pinned policy: a pass gives its accepted text, counts, ingress and repair records; a refusal its failing stage, ingress, every violation in order, the count per subject and, at the candidate or output stage, the refused text. Encoding refusals, several violations at once, declared equivalences and re-entry counterexamples are covered, and so are results that tables older than the edition's get wrong (the ids beginning `edition-`). The vectors hold values, as JSON; an implementation that compares the bytes of its record writes them as [the core specification](core-1.md#refusals) says, with the safety set escaped.

This implementation gives every semantic vector's result in Rust, and in Python and JavaScript through the C library, and a second verifier, written apart from the engine, replays every ledger. [conformance_vectors.rs](../tests/conformance_vectors.rs)

### Maintain the vectors

The source repository has two maintainer tools beside the vectors, which the release leaves out. `make_vectors.py` writes `vectors.json` from the pinned upstream files and its own copy of the catalogue, without reading the implementation. `verify_vectors.mjs` recomputes the edition digest and reads and writes every policy string in Node.js, with only built-in modules. The gate runs both and requires the generator's output to equal the checked-in file byte for byte. From the repository root:

```sh
uv run --offline --no-project python -I text-policy/spec/vectors/make_vectors.py
node text-policy/spec/vectors/verify_vectors.mjs
cargo test -p text-policy --locked --offline --test conformance_vectors
```
