# Check text from C, Python, and WebAssembly

Build `text-policy-ffi` to enforce text policies from C11, zero-dependency Python `ctypes`, and standalone WebAssembly (`wasm32-unknown-unknown`) without runtime dependencies. All workspace crates remain pre-release (`0.1.0`, `publish = false`), so ABI version `1` and binding surfaces stay open to review before a `1.0` freeze. [C11 header](include/text_policy.h) · [Rust policy specification](../text-policy/spec/README.md)

## Build targets

Build the native shared/static library for C11 and Python, or the standalone WebAssembly module for JavaScript:

```sh
cargo build -p text-policy-ffi --locked --offline
cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked --offline
```

Each Unicode edition the library can install is a Cargo feature; `edition-u18` is on by default. A build that pins one edition enables only that feature (`--no-default-features --features edition-u18`) and carries no other edition's data, as the browser extension does. [Extension build](../scripts/build-extension.py)

## Make a policy

A policy is one edition, a repertoire, the action of each rule, length limits and byte-order-mark handling. Build it once from a preset such as `label@1` or `prose@1` and the changes you need, then store its pinned `tp1:` string, which spells the whole policy with its edition and a checksum. Later, parse that string to get the same policy back: the parser reads only the pinned string and refuses a short form such as `label@1:any`. [Policy string specification](../text-policy/spec/policy-string-1.md)

## C11 quick start

Build a policy once, size a `tp_options_t` from your configured maximum input length (never an untrusted input's length), evaluate UTF-8 bytes or native UTF-16 code units, and free the handles when done:

```c
#include "text_policy.h"
#include <string.h>

const char *edition = "u18.0.0-e18.0-cldr49-r1";
TpPolicyBuilder *builder = NULL;
tp_policy_builder_new((const uint8_t *)edition, strlen(edition), &builder);
tp_policy_builder_preset(builder, (const uint8_t *)"label@1", 7);
tp_policy_builder_repertoire_any(builder);
tp_policy_builder_limit(builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 80);

TpPolicy *policy = NULL;
uint8_t err_buf[256];
size_t err_len = 0;
tp_status_t built = tp_policy_builder_build(builder, &policy, err_buf, sizeof(err_buf), &err_len);
tp_policy_builder_free(builder);
if (built == TP_STATUS_OK) {
    tp_options_t options = {0};
    tp_options_for_max_input(4096, &options);

    const uint8_t *in = (const uint8_t *)"  Café de Paris  ";
    TpEvaluation *eval = NULL;
    if (tp_evaluate_bytes(policy, TP_ENCODING_UTF8, in, strlen((const char *)in), &options, NULL, &eval) == TP_STATUS_OK) {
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

`tp_policy_builder_preset` replaces the whole rule map; `tp_policy_builder_action` then sets one rule to `TP_ACTION_REJECT`, `TP_ACTION_REPAIR` or `TP_ACTION_PERMIT`, which removes it. Choose the repertoire with `tp_policy_builder_repertoire_any`, or call `tp_policy_builder_repertoire_pack` once per pack such as `latin@1`. `tp_policy_builder_bom` chooses `TP_BOM_TEXT` or `TP_BOM_STRIP`. A setter returns `TP_STATUS_UNSUPPORTED` for an ID the library does not know, and `tp_policy_builder_build` returns `TP_STATUS_POLICY_ERROR` with a diagnostic for a policy it cannot make, such as one without a repertoire. `tp_policy_string` borrows the pinned string; `tp_policy_parse` reads it back and refuses anything else with `TP_STATUS_POLICY_ERROR` and a diagnostic that names the defect and its byte range.

An input longer than `options.input_bytes` (two bytes per UTF-16 code unit) returns `TP_STATUS_INPUT_TOO_LARGE` before the library reads it. A call that needs more output or working storage than its caps returns `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY`, and a failed allocation `TP_STATUS_ALLOCATION_FAILED`; none of them makes an evaluation handle.

Link `target/debug/libtext_policy_ffi.so` (or `.a`) with `-std=c11 -Itext-policy-ffi/include`, or in C++17 (`std::unique_ptr` RAII handles) with `-std=c++17 -Itext-policy-ffi/include`. [C11 smoke test](tests/c_smoke.c) · [C++17 smoke test](tests/cpp_smoke.cpp)

## Python (`ctypes`) quick start

The pure-stdlib Python wrapper discovers `TEXT_POLICY_LIB` or `target/{debug,release}/libtext_policy_ffi.{so,dylib,dll}` and passes Python `str` inputs via native UTF-16 code units (`surrogatepass`) so lone surrogates fail with exact `utf16-units` offsets instead of silent `U+FFFD` replacement:

```python
import text_policy as tp

options = tp.Options.for_max_input(4096)
with tp.Policy.build(
    edition="u18.0.0-e18.0-cldr49-r1",
    preset="label@1",
    repertoire="any",
    limits={"graphemes": {"max": 80}},
) as policy:
    pinned = policy.policy_string
    with policy.evaluate("  Café de Paris  ", options) as ev:
        if ev.outcome == tp.OUTCOME_PASS:
            accepted = ev.accepted
```

`Policy.build` also takes `actions={"emoji@1": "reject"}` (`"reject"`, `"repair"` or `"permit"`), pack IDs such as `repertoire=["latin@1"]`, and `bom="strip"`. `tp.Policy.parse(pinned)` reads a stored pinned string back.

The binding checks an input against `options.input_bytes` before it copies it, and raises `TextPolicyError` with `Status.INPUT_TOO_LARGE`; the capacity statuses raise the same way.

Pass `bytes` or `bytearray` with `encoding="utf-8" | "utf-16-le" | "utf-16-be" | "utf-16-native"` when checking raw wire encodings or embedded NUL bytes. [Python binding](bindings/python/text_policy.py) · [Python tests](bindings/python/test_text_policy.py)

## JavaScript and WebAssembly quick start

The ES module instantiates `text_policy_ffi.wasm` directly via `WebAssembly.instantiate` with zero external packages and copies JS `string` UTF-16 code units (`charCodeAt`) directly into WASM memory so lone surrogates stay intact:

```js
import { OUTCOME_PASS, loadTextPolicy } from "./bindings/js/text-policy.mjs";

const tp = await loadTextPolicy();
const options = tp.Options.forMaxInput(4096);
const policy = tp.Policy.build({
  edition: "u18.0.0-e18.0-cldr49-r1",
  preset: "label@1",
  repertoire: "any",
  limits: { graphemes: { max: 80 } },
});
try {
  const ev = policy.evaluate("  Café de Paris  ", options);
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

As in Python, an input longer than its cap throws `TextPolicyError` with `STATUS_INPUT_TOO_LARGE` before it is copied into WASM memory, and the capacity statuses throw too. `tp.Policy.build` takes the same options as in Python (`actions`, `repertoire: ["latin@1"]`, `bom: "strip"`). `policy.policyString()` returns the pinned string, and `tp.Policy.parse(pinned)` reads it back.

Serve the repository root locally (for example, `uv run --offline --no-project python -I -m http.server 8000`) and open `/text-policy-ffi/bindings/js/demo.html` to try the offline browser demo against the compiled WASM module. [JS/WASM binding](bindings/js/text-policy.mjs) · [JS/WASM tests](bindings/js/test.mjs) · [Offline browser demo](bindings/js/demo.html)

## Read findings and scripts

A report's `findings_state` and `observations_state` say whether each list is `complete`, `truncated` at the report options' cap (with `omitted_findings` or `omitted_observations` counting the rest), or `omitted` because it was not requested. Treat anything but `complete` as a partial list. Each finding and observation with a single character gives its Unicode `name`, such as `NO-BREAK SPACE` or `RIGHT-TO-LEFT OVERRIDE`.

`tp_scripts_utf16` and `tp_scripts_bytes` (`tp.scripts` in Python and JavaScript) count the scripts a text uses, from the `Script_Extensions` data of the edition the caller names and within the caps in `tp_options_t`. An edition the library does not install gives `TP_STATUS_UNSUPPORTED`; `tp_editions_json` lists the installed ones. Each scalar counts once, under its whole value: the Arabic comma counts under the seven scripts that share it, never under each. Common, Inherited and Unknown scalars, such as ASCII digits and spaces, are not counted. [C11 header](include/text_policy.h) · [`scripts_present` in scripts.rs](../text-policy/src/scripts.rs)

## ABI invariants

- **Zero-enum fail-closed design:** All status, outcome, encoding, refusal, action, unit and BOM discriminants are fixed-width `uint32_t` constants. Zero values fail closed (`TP_OUTCOME_INVALID = 0`, a zero action, unit or BOM mode is `TP_STATUS_INVALID_ARGUMENT`, and a zeroed `tp_options_t` returns `TP_STATUS_INPUT_TOO_LARGE` for any non-empty input).
- **JSON writers:** every `*_json` call measures its JSON before writing it. A buffer too small for all of it gets `TP_STATUS_BUFFER_TOO_SMALL`, the needed length in `*out_len` and no bytes, and the library never holds the whole JSON in its own memory.
- **Thread safety:** `TpPolicy` is immutable and safe to share across threads (`Send + Sync`) until freed after all readers finish. `TpPolicyBuilder` and `TpEvaluation` are single-owner handles; do not share them across threads without external synchronization or free them concurrently with other calls.
- **Lifetimes:** Caller input buffers passed to `tp_evaluate_bytes` and `tp_evaluate_utf16` are only borrowed for the duration of the call, because `TpEvaluation` owns its decoded and accepted buffers independently of both the input buffer and `TpPolicy`. The borrowed slice from `tp_policy_string` stays valid until `tp_policy_free`, and `tp_evaluation_accepted_utf8` stays valid until `tp_evaluation_free`.
- **WASM linear memory (`memory.grow`):** `tp_wasm_alloc` returns an 8-byte aligned pointer (or a valid non-null 8-byte aligned sentinel for `size == 0`) and `NULL` on failure. Any `tp_wasm_alloc`, `tp_policy_builder_*`, `tp_policy_parse`, `tp_evaluate_*`, or JSON call can grow linear memory and detach prior `ArrayBuffer` views, so WASM hosts must re-acquire `Uint8Array`, `Uint16Array`, and `DataView` from `memory.buffer` after every call. [Rust FFI implementation](src/lib.rs) · [FFI ABI tests](tests/ffi_abi.rs)
