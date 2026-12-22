# Check text from C, Python, and WebAssembly

Build `text-policy-ffi` to enforce text policies from C11, zero-dependency Python `ctypes`, and standalone WebAssembly (`wasm32-unknown-unknown`) without runtime dependencies. It has two operations: admission asks whether a policy accepts a text and gives the accepted text or the violations that refused it, and inspection counts what a text contains under one edition, with no policy. All workspace crates remain pre-release (`0.1.0`, `publish = false`), so ABI version `2` and binding surfaces stay open to review before a `1.0` freeze. [C11 header](include/text_policy.h) · [Rust policy specification](../text-policy/spec/README.md)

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

Build a policy once, size a `tp_options_t` from your configured maximum input length (never an untrusted input's length), admit UTF-8 bytes or native UTF-16 code units, and free the handles when done:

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
    TpAdmission *admission = NULL;
    if (tp_admit_bytes(policy, TP_ENCODING_UTF8, in, strlen((const char *)in), &options, 0, &admission) == TP_STATUS_OK) {
        if (tp_admission_outcome(admission) == TP_OUTCOME_PASS) {
            const uint8_t *out = NULL;
            size_t out_len = 0;
            tp_admission_accepted_utf8(admission, &out, &out_len);
        }
        tp_admission_free(admission);
    }
    tp_policy_free(policy);
}
```

`tp_policy_builder_preset` replaces the whole rule map; `tp_policy_builder_action` then sets one rule to `TP_ACTION_REJECT`, `TP_ACTION_REPAIR` or `TP_ACTION_PERMIT`, which removes it. Choose the repertoire with `tp_policy_builder_repertoire_any`, or call `tp_policy_builder_repertoire_pack` once per pack such as `latin@1`. `tp_policy_builder_bom` chooses `TP_BOM_TEXT` or `TP_BOM_STRIP`. A setter returns `TP_STATUS_UNSUPPORTED` for an ID the library does not know, and `tp_policy_builder_build` returns `TP_STATUS_POLICY_ERROR` with a diagnostic for a policy it cannot make, such as one without a repertoire. `tp_policy_string` borrows the pinned string; `tp_policy_parse` reads it back and refuses anything else with `TP_STATUS_POLICY_ERROR`, the kind of defect and its byte range in a `tp_policy_error_t`, and a diagnostic.

`tp_admission_json` writes the rest of an admission as JSON. A pass gives the accepted text's lengths, the input's encoding and the byte-order mark it consumed, and every repair with where it came from in the input. A refusal gives the stage that failed (the ingress, a repair pass, the candidate or the output), every violation at that stage, ordered by where it starts in the input and keeping the first 64, and the exact number of violations of each rule, of the repertoire and of each limit. Pass a nonzero `diagnostic` to `tp_admit_*` to also keep the refused text at the candidate or output stage. Locations count bytes, or UTF-16 code units for `tp_admit_utf16`. The header documents each JSON shape.

An input longer than `options.input_bytes` (two bytes per UTF-16 code unit) returns `TP_STATUS_INPUT_TOO_LARGE` before the library reads it. A call that needs more output or working storage than its caps returns `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY`, and a failed allocation `TP_STATUS_ALLOCATION_FAILED`; none of them makes a result handle.

Link `target/debug/libtext_policy_ffi.so` (or `.a`) with `-std=c11 -Itext-policy-ffi/include`, or in C++17 (`std::unique_ptr` RAII handles) with `-std=c++17 -Itext-policy-ffi/include`. [C11 smoke test](tests/c_smoke.c) · [C++17 smoke test](tests/cpp_smoke.cpp)

## Python (`ctypes`) quick start

The pure-stdlib Python wrapper discovers `TEXT_POLICY_LIB` or `target/{debug,release}/libtext_policy_ffi.{so,dylib,dll}` and passes Python `str` inputs via native UTF-16 code units (`surrogatepass`) so lone surrogates are refused at ingress with their code-unit offsets instead of silent `U+FFFD` replacement:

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
    result = policy.admit("  Café de Paris  ", options)
    if isinstance(result, tp.Accepted):
        accepted = result.text
    else:
        first = result.violations["items"][0]
```

`policy.admit` returns `Accepted(text, counts, ingress, repairs)` or `Refused(at, counts, violations, diagnostic)`, frozen dataclasses whose fields hold the JSON records `tp_admission_json` writes; `diagnostic=True` keeps the refused text. `Policy.build` also takes `actions={"emoji@1": "reject"}` (`"reject"`, `"repair"` or `"permit"`), pack IDs such as `repertoire=["latin@1"]`, and `bom="strip"`. `tp.Policy.parse(pinned)` reads a stored pinned string back, and a refused string raises `TextPolicyError` with its `kind` and `span`.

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
  const result = policy.admit("  Café de Paris  ", options);
  if (result.outcome === OUTCOME_PASS) {
    const accepted = result.text;
  }
} finally {
  policy.dispose();
}
```

`policy.admit(input, options, { encoding, diagnostic })` returns a plain object: `{ outcome: OUTCOME_PASS, text, counts, ingress, repairs }` or `{ outcome: OUTCOME_REFUSE, at, counts, violations, diagnostic }`, with `diagnostic` null unless asked for and kept. As in Python, an input longer than its cap throws `TextPolicyError` with `STATUS_INPUT_TOO_LARGE` before it is copied into WASM memory, and the capacity statuses throw too. `tp.Policy.build` takes the same options as in Python (`actions`, `repertoire: ["latin@1"]`, `bom: "strip"`). `policy.policyString()` returns the pinned string, and `tp.Policy.parse(pinned)` reads it back.

Serve the repository root locally (for example, `uv run --offline --no-project python -I -m http.server 8000`) and open `/text-policy-ffi/bindings/js/demo.html` to try the offline browser demo against the compiled WASM module. [JS/WASM binding](bindings/js/text-policy.mjs) · [JS/WASM tests](bindings/js/test.mjs) · [Offline browser demo](bindings/js/demo.html)

## Inspect a text

`tp_inspect_bytes` and `tp_inspect_utf16` (`tp.inspect` in Python and JavaScript) count what a text contains under the edition the caller names, within the caps in `tp_options_t`, with no policy and no repairs. An edition the library does not install gives `TP_STATUS_UNSUPPORTED`; `tp_editions_json` lists the installed ones. A malformed input gives `TP_INSPECTION_INVALID_ENCODING` and the location of its first malformed subsequence.

An inspection always counts the text's lengths, its scalar properties and its scripts. `tp_inspection_request_t` adds the matches of every rule (`every_rule`) or of the rules it lists (`rules`, comma-separated IDs) and of every pack (`packs`), and how many occurrences and characters with an inspection class to keep, in all and per feature. `script_characters` lists, under each `Script_Extensions` value, the distinct characters that have it, keeping the lowest that many code points of the whole text, so the scripts of single characters, such as the letters of a mixed-script word, can be looked up without another call. Each rule and pack counted runs a matcher over the whole text, so ask only for the ones you use. Each kept list gives its `total` and whether it was `truncated`, so a short list is never mistaken for the whole; the counts never depend on what is kept. Scripts count each scalar once under its whole `Script_Extensions` value: the Arabic comma counts under the set of seven scripts that share it, never under each. Common, Inherited and Unknown scalars, such as ASCII digits and spaces, are not counted.

```python
found = tp.inspect("u18.0.0-e18.0-cldr49-r1", text, options, occurrences=32, characters=32)
if isinstance(found, tp.Inspection):
    scripts = found.scripts  # [{"scalars": 5, "scripts": [{"code": "Latn", "name": "Latin"}]}, ...]
    # With script_characters=N each entry also has "characters": {"items": [97, ...], "total": T, "truncated": False}.
```

In Python an inspection is `Inspection(characters, counts, features, ingress, occurrences, scripts)` or `InvalidEncoding(error, location)`. Both take `rules`, a list of rule IDs (every rule by default, none for an empty list), and `packs`, true by default. JavaScript's `tp.inspect(edition, input, options, { rules, packs, occurrences, occurrencesPerFeature, characters, skipPlainWhitespace, scriptCharacters })` returns the same record with its `outcome`. [C11 header](include/text_policy.h)

## ABI invariants

- **Zero-enum fail-closed design:** All status, outcome, encoding, action, unit, BOM and policy error discriminants are fixed-width `uint32_t` constants. Zero values fail closed (`TP_OUTCOME_INVALID = 0` and `TP_INSPECTION_INVALID = 0`, a zero action, unit or BOM mode is `TP_STATUS_INVALID_ARGUMENT`, and a zeroed `tp_options_t` returns `TP_STATUS_INPUT_TOO_LARGE` for any non-empty input).
- **JSON writers:** every `*_json` call measures its JSON before writing it. A buffer too small for all of it gets `TP_STATUS_BUFFER_TOO_SMALL`, the needed length in `*out_len` and no bytes. The writers allocate nothing, so the library never holds the whole JSON in its own memory.
- **Thread safety:** `TpPolicy` is immutable and safe to share across threads (`Send + Sync`) until freed after all readers finish. `TpPolicyBuilder`, `TpAdmission` and `TpInspection` are single-owner handles; do not share them across threads without external synchronization or free them concurrently with other calls.
- **Lifetimes:** Caller input buffers passed to `tp_admit_*` and `tp_inspect_*` are only borrowed for the duration of the call, because each result handle owns its text independently of both the input buffer and `TpPolicy`. The borrowed slice from `tp_policy_string` stays valid until `tp_policy_free`, and `tp_admission_accepted_utf8` stays valid until `tp_admission_free`.
- **WASM linear memory (`memory.grow`):** `tp_wasm_alloc` returns an 8-byte aligned pointer (or a valid non-null 8-byte aligned sentinel for `size == 0`) and `NULL` on failure. Any `tp_wasm_alloc`, `tp_policy_builder_*`, `tp_policy_parse`, `tp_admit_*`, `tp_inspect_*`, or JSON call can grow linear memory and detach prior `ArrayBuffer` views, so WASM hosts must re-acquire `Uint8Array`, `Uint16Array`, and `DataView` from `memory.buffer` after every call. [Rust FFI implementation](src/lib.rs) · [FFI ABI tests](tests/ffi_abi.rs)
