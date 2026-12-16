# Check text from C, Python, and WebAssembly

Build `text-policy-ffi` to enforce `core@1` policies from C11, zero-dependency Python `ctypes`, and standalone WebAssembly (`wasm32-unknown-unknown`) without runtime dependencies. All workspace crates remain pre-release (`0.1.0`, `publish = false`), so ABI version `1` and binding surfaces stay open to review before a `1.0` freeze. [C11 header](include/text_policy.h) · [Rust policy specification](../text-policy/spec/README.md)

## Build targets

Build the native shared/static library for C11 and Python, or the standalone WebAssembly module for JavaScript:

```sh
cargo build -p text-policy-ffi --locked --offline
cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked --offline
```

Each Unicode edition the library can install is a Cargo feature; `edition-u18` is on by default. A build that pins one edition enables only that feature (`--no-default-features --features edition-u18`) and carries no other edition's data, as the browser extension does. [Extension build](../scripts/build-extension.py)

## C11 quick start

Compile a schema-1 policy JSON document once, size a `tp_budget_t` from your configured maximum input length (never an untrusted input's length), evaluate UTF-8 bytes or native UTF-16 code units, and free both handles when done:

```c
#include "text_policy.h"
#include <string.h>

const char *doc =
    "{\"schema\":1,\"edition\":\"u18.0.0-e18.0-cldr49-r1\","
    "\"field\":\"label@1\",\"repertoire\":{\"mode\":\"unrestricted\"}}";

TpPolicy *policy = NULL;
uint8_t err_buf[256];
size_t err_len = 0;
if (tp_policy_compile((const uint8_t *)doc, strlen(doc), &policy, err_buf, sizeof(err_buf), &err_len) == TP_STATUS_OK) {
    tp_budget_t budget = {0};
    tp_budget_for_max_input(4096, &budget);

    const uint8_t *in = (const uint8_t *)"  Café de Paris  ";
    TpEvaluation *eval = NULL;
    if (tp_evaluate_bytes(policy, TP_ENCODING_UTF8, in, strlen((const char *)in), &budget, NULL, &eval) == TP_STATUS_OK) {
        if (tp_evaluation_outcome(eval) == TP_OUTCOME_PASS) {
            const uint8_t *out = NULL;
            size_t out_len = 0;
            tp_evaluation_accepted_utf8(eval, &out, &out_len);
        }
        tp_evaluation_free(eval);
    }
    tp_policy_free(policy);
}
```

To compile a policy string instead, pass a `tp1:` string or a short policy such as `label@1:any` to `tp_policy_compile_string`, which takes the same arguments. A short policy resolves to the newest edition the library installs. `tp_policy_string` borrows the pinned `tp1:` string of any compiled policy, so store that rather than a short policy. [Policy string specification](../text-policy/spec/policy-string-1.md)

Link `target/debug/libtext_policy_ffi.so` (or `.a`) with `-std=c11 -Itext-policy-ffi/include`, or in C++17 (`std::unique_ptr` RAII handles) with `-std=c++17 -Itext-policy-ffi/include`. [C11 smoke test](tests/c_smoke.c) · [C++17 smoke test](tests/cpp_smoke.cpp)

## Python (`ctypes`) quick start

The pure-stdlib Python wrapper discovers `TEXT_POLICY_LIB` or `target/{debug,release}/libtext_policy_ffi.{so,dylib,dll}` and passes Python `str` inputs via native UTF-16 code units (`surrogatepass`) so lone surrogates fail with exact `utf16-units` offsets instead of silent `U+FFFD` replacement:

```python
import text_policy as tp

budget = tp.Budget.for_max_input(4096)
with tp.Policy.compile(
    {"schema": 1, "edition": "u18.0.0-e18.0-cldr49-r1", "field": "label@1", "repertoire": {"mode": "unrestricted"}}
) as policy:
    with policy.evaluate("  Café de Paris  ", budget) as ev:
        if ev.outcome == tp.OUTCOME_PASS:
            accepted = ev.accepted
```

`tp.Policy.compile_string("label@1:any")` compiles a policy string, and `policy.policy_string` returns the pinned `tp1:` string.

Pass `bytes` or `bytearray` with `encoding="utf-8" | "utf-16-le" | "utf-16-be" | "utf-16-native"` when checking raw wire encodings or embedded NUL bytes. [Python binding](bindings/python/text_policy.py) · [Python tests](bindings/python/test_text_policy.py)

## JavaScript and WebAssembly quick start

The ES module instantiates `text_policy_ffi.wasm` directly via `WebAssembly.instantiate` with zero external packages and copies JS `string` UTF-16 code units (`charCodeAt`) directly into WASM memory so lone surrogates stay intact:

```js
import { OUTCOME_PASS, loadTextPolicy } from "./bindings/js/text-policy.mjs";

const tp = await loadTextPolicy();
const budget = tp.Budget.forMaxInput(4096);
const policy = tp.Policy.compile({
  schema: 1,
  edition: "u18.0.0-e18.0-cldr49-r1",
  field: "label@1",
  repertoire: { mode: "unrestricted" },
});
try {
  const ev = policy.evaluate("  Café de Paris  ", budget);
  try {
    if (ev.outcome === OUTCOME_PASS) {
      const accepted = ev.accepted;
    }
  } finally {
    ev.dispose();
  }
} finally {
  policy.dispose();
}
```

`tp.Policy.compileString("label@1:any")` compiles a policy string, and `policy.policyString()` returns the pinned `tp1:` string.

Serve the repository root locally (for example, `uv run --offline --no-project python -I -m http.server 8000`) and open `/text-policy-ffi/bindings/js/demo.html` to try the offline browser demo against the compiled WASM module. [JS/WASM binding](bindings/js/text-policy.mjs) · [JS/WASM tests](bindings/js/test.mjs) · [Offline browser demo](bindings/js/demo.html)

## Read findings and scripts

A report's `findings_state` and `observations_state` say whether each list is `complete`, `truncated` at the report options' cap (with `omitted_findings` or `omitted_observations` counting the rest), `incomplete` because a budget ran out, or `omitted` because it was not requested. Treat anything but `complete` as a partial list. Each finding and observation with a single character gives its Unicode `name`, such as `NO-BREAK SPACE` or `RIGHT-TO-LEFT OVERRIDE`.

`tp_scripts_utf16` and `tp_scripts_bytes` (`tp.scripts` in Python and JavaScript) count the scripts a text uses, from the `Script_Extensions` data of the edition the caller names and within a budget. An edition the library does not install gives `TP_STATUS_UNSUPPORTED`; `tp_editions_json` lists the installed ones. Each scalar counts once, under its whole value: the Arabic comma counts under the seven scripts that share it, never under each. Common, Inherited and Unknown scalars, such as ASCII digits and spaces, are not counted. [C11 header](include/text_policy.h) · [`scripts_present` in scripts.rs](../text-policy/src/scripts.rs)

## ABI invariants

- **Zero-enum fail-closed design:** All status, outcome, encoding, exhaustion and refusal discriminants are fixed-width `uint32_t` constants. Zero values fail closed (`TP_OUTCOME_INVALID = 0`, and a zeroed `tp_budget_t` returns `TP_OUTCOME_INCOMPLETE` with `TP_EXHAUSTION_INPUT_BYTES` for any non-empty input, matching Rust's `Budget::zero()`, while `""` requires zero input bytes and zero work).
- **Thread safety:** `TpPolicy` is immutable after compilation and safe to share across threads (`Send + Sync`) until freed after all readers finish. `TpEvaluation` is a single-owner read-only handle; do not share it across threads without external synchronization or free it concurrently with accessors.
- **Lifetimes:** Caller input buffers passed to `tp_evaluate_bytes` and `tp_evaluate_utf16` are only borrowed for the duration of the call, because `TpEvaluation` owns its decoded and accepted buffers independently of both the input buffer and `TpPolicy`. Borrowed slices from `tp_policy_canonical_json`, `tp_policy_digest_hex` and `tp_policy_string` stay valid until `tp_policy_free`, and `tp_evaluation_accepted_utf8` stays valid until `tp_evaluation_free`.
- **WASM linear memory (`memory.grow`):** `tp_wasm_alloc` returns an 8-byte aligned pointer (or a valid non-null 8-byte aligned sentinel for `size == 0`) and `NULL` on failure. Any `tp_wasm_alloc`, `tp_policy_compile`, `tp_evaluate_*`, or JSON call can grow linear memory and detach prior `ArrayBuffer` views, so WASM hosts must re-acquire `Uint8Array`, `Uint16Array`, and `DataView` from `memory.buffer` after every call. [Rust FFI implementation](src/lib.rs) · [FFI ABI tests](tests/ffi_abi.rs)
