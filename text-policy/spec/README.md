# text-policy specification

Use this specification to implement or check text-policy's versioned policy contract.

The crate is adopting this contract in stages before its first release. Until it does, the baseline file records what today's code does, and the gate checks both.

- The evaluation contract defines stages, refusal precedence, repair replay and field equivalences. [core-1.md](core-1.md)
- The document schema defines policy resolution, canonical JSON and digests. [policy-document-1.md](policy-document-1.md)
- The digest vectors contain canonical bytes and SHA-256 digests. The Python generator writes them, and the Node checker independently recomputes them. [vectors.json](vectors/vectors.json) · [make_vectors.py](vectors/make_vectors.py) · [verify_vectors.mjs](vectors/verify_vectors.mjs)
- The baseline records the pre-1.0 UTF-8 refusal, repair, equivalence and field maximum examples, including elementary repair ranges in original input bytes. [core-1-baseline.json](vectors/core-1-baseline.json)

## Run the vector tools

From the repository root, regenerate the digest vectors with Python and cross-check them offline with Node.js. The gate runs the Python generator and compares the output byte for byte with the checked-in JSON. The Node checker uses only built-in modules and the files in this checkout.

```sh
uv run --offline --no-project python -I text-policy/spec/vectors/make_vectors.py
node text-policy/spec/vectors/verify_vectors.mjs
```
