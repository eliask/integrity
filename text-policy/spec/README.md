# text-policy specification

Use this specification to implement or check text-policy's versioned policy contract.

The crate is adopting this contract in stages before its first release. Until it does, the baseline file records what today's code does, and the gate checks both.

- The evaluation contract defines stages, refusal precedence, repair replay and field equivalences. [core-1.md](core-1.md)
- The policy string defines the `tp1:` string, the one spelling of a policy, for shell arguments, URL fragments and storage, and the short forms that the inspector and debugger links also accept. [policy-string-1.md](policy-string-1.md)
- The edition manifest defines what an edition ID pins and how its digest is computed. [edition-manifest-1.md](edition-manifest-1.md)
- The vectors contain the edition manifest with its canonical bytes and digest, and the policy string vectors. The Python generator writes them, and the Node checker independently recomputes the digest and reads and writes every policy string. [vectors.json](vectors/vectors.json) · [make_vectors.py](vectors/make_vectors.py) · [verify_vectors.mjs](vectors/verify_vectors.mjs)
- The baseline records the pre-1.0 UTF-8 refusal, repair, equivalence and field maximum examples, including elementary repair ranges in original input bytes. [core-1-baseline.json](vectors/core-1-baseline.json)
- The semantic conformance suite specifies `core@1` admission vectors across all five ingress forms, each under a pinned policy string: a pass gives its accepted text and the accepted record with its coalesced repairs, and a refusal its refusal record, with the stage that failed, every violation at that stage in order, the count of each subject and the refused text at the candidate or output stage. Encoding refusals, refusals with several violations, declared equivalences and re-entry counterexamples are covered. [semantic-core-1.json](vectors/semantic-core-1.json)
- The Rust conformance runner executes the semantic suite through the public `text-policy` APIs (`Policy::parse` and `Policy::admit`), compares the records the shared writers produce with each expectation, and replays each pass's repairs with an independent verifier in the test tree. [conformance_vectors.rs](../tests/conformance_vectors.rs) · [replay.rs](../tests/support/replay.rs)

## Run the vector tools

From the repository root, regenerate the vectors with Python, cross-check them offline with Node.js and run the semantic conformance suite with Cargo. The gate runs the Python generator, compares its output byte for byte with the checked-in JSON, and runs the Node checker. The Node checker uses only built-in modules and the files in this checkout.

```sh
uv run --offline --no-project python -I text-policy/spec/vectors/make_vectors.py
node text-policy/spec/vectors/verify_vectors.mjs
cargo test -p text-policy --locked --offline --test conformance_vectors
```
