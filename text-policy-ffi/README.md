# Use text-policy from C, Python and JavaScript

Admit each value under its field's pinned policy and store only the accepted text: an admission returns that text or a refusal saying what failed and where, and any other result means no decision, so publish nothing. Admission is the stable interface (ABI 5); inspection, which counts what a text contains, is experimental and negotiated on its own.

The release has one package per language: `c/` (the header with a shared and a static library), a Python wheel, and a JavaScript package with its WebAssembly module. None has dependencies, and all run offline. Nothing is published to a registry yet: the install commands below take the files that [Build the packages](#build-the-packages) writes, and [Use a build without packages](#use-a-build-without-packages) needs only `cargo build`.

## Quick start

Build a policy once, when you configure the field, and store its pinned `tp1:` string with the field. For each value, parse the stored string and admit the value. A string pinned in one binding parses in every other.

### Python

```sh
uv pip install text_policy-0.1.0-py3-none-linux_x86_64.whl
```

```python
import text_policy as tp

EDITION = "u18.0.0-e18.0-cldr49-r1"

# Once, when you configure the field: build its policy and store the pinned string.
with tp.Policy.build(
    edition=EDITION, preset="label@1", repertoire="any", limits={"graphemes": {"max": 80}}
) as policy:
    pinned = policy.policy_string
print(pinned[:40], "...", pinned[-17:])

# For each value: load the stored pin, which any binding can have made, and admit.
options = tp.Options.for_max_input(4096)  # from the longest value the field takes
with tp.Policy.parse(pinned) as policy:
    for value in ["  Caf\u00e9 de Paris  ", "Caf\u00e9\u202e"]:
        try:
            result = policy.admit(value, options)
        except tp.TextPolicyError as error:
            print("no decision, withhold the value:", error)
            continue
        if isinstance(result, tp.Accepted):
            print("accept", repr(result.text), [repair["rule"] for repair in result.repairs])
        else:
            first = result.violations[0]
            print("refuse", result.violations.total, first["reason"]["rule"], first["location"])

# Inspection is experimental: counts under one edition, with no policy.
found = tp.inspect(EDITION, "Caf\u00e9 \u0430", options, rules=[], packs=False, scalars=3)
print(found.format, [entry["scalars"] for entry in found.scripts], found.scalars["total"])
print(found.scalars["items"][1])
```

```text
tp1:u18.0.0-e18.0-cldr49-r1:any:bidi-con ... :4d648dce7a0b9014
accept 'Café de Paris' ['outer-whitespace@1', 'outer-whitespace@1']
refuse 2 bidi-controls@1 {'kind': 'exact', 'span': [4, 5]}
inspection-experimental-3 [4, 1] 6
{'category': 'Lu', 'scalar': 67, 'script_set': 0, 'white_space': False}
```

`with` frees a policy when the block ends, as `policy.close()` does.

### JavaScript

```sh
npm install ./text-policy-0.1.0.tgz
```

```js
import { OUTCOME_PASS, TextPolicyError, loadTextPolicy } from "text-policy";

const EDITION = "u18.0.0-e18.0-cldr49-r1";
const tp = await loadTextPolicy();

// Once, when you configure the field: build its policy and store the pinned string.
const built = tp.Policy.build({
  edition: EDITION, preset: "label@1", repertoire: "any", limits: { graphemes: { max: 80 } },
});
const pinned = built.policyString();
built.dispose();
console.log(pinned.slice(0, 40), "...", pinned.slice(-17));

// For each value: load the stored pin, which any binding can have made, and admit.
const options = tp.Options.forMaxInput(4096); // from the longest value the field takes
const policy = tp.Policy.parse(pinned);
try {
  for (const value of ["  Caf\u{E9} de Paris  ", "Caf\u{E9}\u{202E}"]) {
    let result;
    try {
      result = policy.admit(value, options);
    } catch (error) {
      if (!(error instanceof TextPolicyError)) throw error;
      console.log("no decision, withhold the value:", error.message);
      continue;
    }
    if (result.outcome === OUTCOME_PASS) {
      console.log("accept", JSON.stringify(result.text), result.repairs.map((repair) => repair.rule));
    } else {
      const [first] = result.violations;
      console.log("refuse", result.violations.total, first.reason.rule, first.location);
    }
  }
} finally {
  policy.dispose();
}

// Inspection is experimental: counts under one edition, with no policy.
const found = tp.inspect(EDITION, "Caf\u{E9} \u{430}", options, { rules: [], packs: false, scalars: 3 });
console.log(found.format, found.scripts.map((entry) => entry.scalars), found.scalars.total);
console.log(found.scalars.items[1]);
```

```text
tp1:u18.0.0-e18.0-cldr49-r1:any:bidi-con ... :4d648dce7a0b9014
accept "Café de Paris" [ 'outer-whitespace@1', 'outer-whitespace@1' ]
refuse 2 bidi-controls@1 { kind: 'exact', span: [ 4, 5 ] }
inspection-experimental-3 [ 4, 1 ] 6
{ category: 'Lu', scalar: 67, script_set: 0, white_space: false }
```

`loadTextPolicy()` loads the `text_policy_ffi.wasm` beside the module, which it finds as `new URL("./text_policy_ffi.wasm", import.meta.url)`; for another copy, pass its bytes, a `Response`, a `WebAssembly.Module`, or a path or URL. Free each policy with `dispose()`, or declare it with `using policy = tp.Policy.parse(pinned)` where the runtime has explicit resource management, as Node.js 24 does: the policy is freed when the block ends. The binding frees admission and inspection results itself.

In a browser, the bare name `text-policy` needs a bundler or an import map, and the WebAssembly file must be served beside the module, or its URL passed to `loadTextPolicy`. Without a bundler, map the name to the module:

```html
<script type="importmap">{ "imports": { "text-policy": "/node_modules/text-policy/text-policy.mjs" } }</script>
```

A bundler must copy `text_policy_ffi.wasm` with the module; if yours does not follow `new URL(..., import.meta.url)`, copy the file to your static assets and call `loadTextPolicy(new URL("/assets/text_policy_ffi.wasm", location.href))`.

### C

Compile with `-std=c11 -Iinclude` (the header also compiles as C++17) and link `lib/libtext_policy_ffi.so`, or `lib/libtext_policy_ffi.a` with `-lpthread -ldl -lm`. The package's `example.c` is this program:

```c
#include "text_policy.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Print an admission's record: measure it, then write it. */
static void print_admission(const TpAdmission *admission) {
    size_t len = 0;
    tp_admission_json(admission, NULL, 0, &len);
    uint8_t *json = malloc(len);
    if (json != NULL && tp_admission_json(admission, json, len, &len) == TP_STATUS_OK) {
        printf("%.*s\n", (int)len, (const char *)json);
    }
    free(json);
}

/* Stop on a refused builder setting, with the reason the builder gives. */
static int set(TpPolicyBuilder *builder, tp_status_t status, const char *call) {
    if (status != TP_STATUS_OK) {
        uint8_t message[256];
        size_t len = 0;
        tp_policy_builder_message(builder, message, sizeof message, &len);
        fprintf(stderr, "%s: %s: %.*s\n", call, tp_status_name(status), (int)len, (const char *)message);
    }
    return status == TP_STATUS_OK;
}

int main(void) {
    if (tp_abi_version() != TP_ABI_VERSION) {
        fprintf(stderr, "library ABI %u, header ABI %u\n", tp_abi_version(), TP_ABI_VERSION);
        return 1;
    }
    const char *edition = "u18.0.0-e18.0-cldr49-r1";

    /* Once, when you configure the field: build its policy and store the pinned string. */
    TpPolicyBuilder *builder = NULL;
    if (tp_policy_builder_new(TP_STR(edition), &builder) != TP_STATUS_OK) {
        fprintf(stderr, "this library does not install %s\n", edition);
        return 1;
    }
    TpPolicy *policy = NULL;
    if (set(builder, tp_policy_builder_preset(builder, TP_STR("label@1")), "preset")
        && set(builder, tp_policy_builder_repertoire_any(builder), "repertoire")
        && set(builder, tp_policy_builder_limit(builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 80), "limit")) {
        uint8_t message[256];
        size_t len = 0;
        tp_status_t built = tp_policy_builder_build(builder, &policy, message, sizeof message, &len);
        if (built != TP_STATUS_OK) {
            fprintf(stderr, "no policy (%s): %.*s\n", tp_status_name(built), (int)len, (const char *)message);
        }
    }
    tp_policy_builder_free(builder);
    if (policy == NULL) {
        return 1;
    }
    const uint8_t *pinned = NULL;
    size_t pinned_len = 0;
    tp_policy_string(policy, &pinned, &pinned_len);
    printf("%.40s ... %.17s\n", (const char *)pinned, (const char *)pinned + pinned_len - 17);

    /* For each value: admit, then store the accepted text or nothing. */
    tp_options_t options;
    tp_options_for_max_input(4096, &options); /* from the longest value the field takes */
    const char *values[] = {"  Caf\xc3\xa9 de Paris  ", "Caf\xc3\xa9\xe2\x80\xae"};
    for (size_t i = 0; i < 2; i++) {
        TpAdmission *admission = NULL;
        tp_status_t status = tp_admit_bytes(policy, TP_ENCODING_UTF8, TP_STR(values[i]), &options, 0, &admission);
        if (status != TP_STATUS_OK) {
            printf("no decision (%s): withhold the value\n", tp_status_name(status));
        } else if (tp_admission_outcome(admission) == TP_OUTCOME_PASS) {
            const uint8_t *text = NULL;
            size_t text_len = 0;
            tp_admission_accepted_utf8(admission, &text, &text_len);
            printf("accept \"%.*s\"\n", (int)text_len, (const char *)text);
        } else {
            tp_violation_t first;
            tp_admission_violation(admission, 0, &first);
            printf("refuse: %.*s at bytes %llu..%llu\n", (int)first.rule_len, (const char *)first.rule,
                   (unsigned long long)first.start, (unsigned long long)first.end);
            print_admission(admission);
        }
        tp_admission_free(admission);
    }
    tp_policy_free(policy);

    /* Inspection is experimental: check its ABI and format before the first call. */
    const char *format = "inspection-experimental-3";
    const uint8_t *tag = NULL;
    size_t tag_len = 0;
    tp_inspection_format(&tag, &tag_len);
    if (tp_inspection_abi_version() != TP_INSPECTION_ABI_VERSION || tag_len != strlen(format)
        || memcmp(tag, format, tag_len) != 0) {
        fprintf(stderr, "the library's inspection is not the one this program reads\n");
        return 1;
    }
    tp_inspection_request_t request = {.version = TP_INSPECTION_ABI_VERSION, .scalars = 3};
    TpInspection *inspection = NULL;
    tp_status_t status = tp_inspect_bytes(TP_STR(edition), TP_ENCODING_UTF8, TP_STR("Caf\xc3\xa9 \xd0\xb0"), &request, &options,
                              &inspection);
    printf("inspection %s, outcome %u\n", tp_status_name(status), tp_inspection_outcome(inspection));
    tp_inspection_free(inspection);
    return 0;
}
```

```text
tp1:u18.0.0-e18.0-cldr49-r1:any:bidi-con ... :4d648dce7a0b9014
accept "Café de Paris"
refuse: bidi-controls@1 at bytes 5..8
{"at":{"stage":"candidate"},"counts":[{"count":1,"subject":{"kind":"rule","rule":"bidi-controls@1"}},{"count":1,"subject":{"kind":"rule","rule":"invisibles@1"}}],"violations":{"items":[{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"bidi-controls@1"}},{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"invisibles@1"}}],"total":2,"truncated":false}}
inspection TP_STATUS_OK, outcome 1
```

The refused value is located at UTF-8 bytes 5 to 8 in C and at index 4 in Python and JavaScript, because each binding counts in its own string's units ([Where ranges point](#where-ranges-point)). `TP_STR(s)` from the header passes a NUL-terminated string as the pointer and length every call takes; `tp_admission_violation()` reads a violation without the JSON.

## Make a policy

A policy is an edition, a repertoire, each rule's action, length limits and byte-order-mark handling. Start from a preset, `label@1` for names and titles or `prose@1` for free text, and set each rule you change to `reject`, `repair` or `permit` with `actions` in Python and JavaScript, or `tp_policy_builder_action` in C. A CommonMark body, for example, permits `line-end-whitespace@1`: `actions={"line-end-whitespace@1": "permit"}` in Python, `actions: { "line-end-whitespace@1": "permit" }` in JavaScript. Allow `any` character, or one or more packs: `latin@1`, `greek-limited@1`, `cyrillic-limited@1` and `cjk-limited@1`. Bound lengths in `bytes`, `scalars`, `utf16` units or `graphemes` with `limits`. `bom=strip` removes an exact initial signature of a byte encoding. Each binding's reference below gives every parameter. [Field profiles and rules](../text-policy/docs/policies.md) · [Python reference](#python-reference) · [JavaScript reference](#javascript-reference)

Parsing reads only the pinned string, with its edition and checksum, and refuses every other spelling, including a short form such as `label@1:any`. A refusal returns `POLICY_ERROR` with the kind of defect and its byte range: `tp_policy_error_t` in C, `TextPolicyError.kind` and `.span` in the bindings. The kind says whether the pin is unavailable in this build or invalid ([below](#tell-unavailable-from-invalid)); `tp_editions_json()` (`tp.editions()` in both bindings) lists the installed editions. Two policies are equal when their pinned strings are equal: Python's `==` and `hash()` compare them, and so does JavaScript's `policy.equals(other)`. [Policy string specification](../text-policy/spec/policy-string-1.md)

Name the edition yourself, as the examples' `EDITION` constant does, and change it deliberately. `editions()[-1]` is the newest edition only until the library is upgraded, so pins built from it move to a new edition without anyone deciding to.

### Tell the user instead of repairing

A preset repairs some characters that nobody sees, and the accepted text simply lacks them. `label@1` deletes a zero width space, a word joiner or a byte-order mark (`paste-debris@1`) and a soft hyphen (`soft-hyphens@1`), and turns a no-break space into a space (`space-variants@1`); `prose@1` deletes the first three too. To refuse such a value and tell the user where the character is, set those rules to `reject`, as in `actions={"paste-debris@1": "reject", "soft-hyphens@1": "reject", "space-variants@1": "reject"}` for a display name. `"Jo\u200bhn"` is then refused, by `invisibles@1` and `paste-debris@1` at `[2, 3]`, instead of accepted as `"John"`. A policy that keeps repairing lists every change in the pass's `repairs`, so the application can still show what changed.

### Read a policy back and move it to another edition

A parsed policy gives back its settings in the form the builder takes: `policy.settings` in Python, `policy.settings()` in JavaScript and `tp_policy_settings_json()` in C, with `edition`, `repertoire`, `actions` (the rules that reject or repair), `limits` (the units with a bound) and `bom`. Building those settings again gives the same pin.

To move a stored pin to another installed edition, call `policy.with_edition(edition)` in Python, `policy.withEdition(edition)` in JavaScript or `tp_policy_with_edition()` in C. It builds the same settings under the edition you name and returns a new policy with a new pin; it never picks an edition for you. Another edition's Unicode data can change decisions, so admit the values you have stored under the new policy before you store its pin. [Migration](../text-policy/spec/edition-manifest-1.md#migration)

## Publish only on a decision

Every C call that can fail returns a `uint32_t` status. The bindings retry `BUFFER_TOO_SMALL` themselves, and for every other status but `OK` they raise or throw `TextPolicyError` with the status in its `status`.

| Status | Meaning | Publish |
| --- | --- | --- |
| `OK` from `tp_admit_*` | A decision: `TP_OUTCOME_PASS` with the accepted text, or `TP_OUTCOME_REFUSE` | The accepted text of a pass; nothing for a refusal |
| `INPUT_TOO_LARGE` | The input is longer than the input cap and was not read | Nothing |
| `OUTPUT_CAPACITY`, `STORAGE_CAPACITY` | The call needed a larger output or storage cap | Nothing |
| `ALLOCATION_FAILED`, `INTERNAL_ERROR` | The call stopped | Nothing |
| `INVALID_ARGUMENT` | A null or misaligned pointer, an unknown constant, or a value out of range | Nothing; fix the call |
| `UNSUPPORTED` | From a builder, a move to another edition or an inspection, an edition this build does not install or a rule, pack or preset ID it does not know; native UTF-16 passed to `*_bytes`; the accepted text of a refusal or a violation of a pass; or an incompatible library or inspection | Nothing |
| `POLICY_ERROR` | A refused policy string, with its kind; or a builder setting that makes no policy, including a definition the build's features leave out | No policy was made |
| `BUFFER_TOO_SMALL` | A JSON writer's buffer is too small; `*out_len` holds the size needed | Retry with that size |

A malformed input is a decision, not an error: admission refuses it at `ingress` with an `invalid_encoding` violation, and inspection returns `TP_INSPECTION_INVALID_ENCODING`. A cap that is too small never changes a decision: all caps under which a call completes give the same result. [Failures and deadlines](../text-policy/docs/guarantees.md#failures-and-deadlines)

### Tell unavailable from invalid

A refused policy string always returns `POLICY_ERROR`, never `UNSUPPORTED`, and one test says which of two things happened. Unavailable means the pin names a later format version, or an edition or definition this build does not have: keep the pin and change the build or migrate the pin. Otherwise the string is invalid: restore it from a good copy, or build the policy again. [Unavailable or invalid](../text-policy/spec/policy-string-1.md#unavailable-or-invalid)

| Binding | The pin is unavailable when | The edition it names |
| --- | --- | --- |
| C | `tp_policy_error_is_unavailable(error.kind)` returns 1 | Bytes `error.edition_start` to `error.edition_end` of the pin |
| Python | `error.is_unavailable()` | `error.requested_edition`, with `error.installed_editions` |
| JavaScript | `error.isUnavailable()` | `error.requestedEdition`, with `error.installedEditions` |

The kind says more where the reader has evidence. `FEATURE_DISABLED` means the build knows the edition or definition but was compiled without it, so a build with the named feature reads the pin. `UNSUPPORTED_EDITION` and `UNKNOWN_ID` mean the build has never heard of the ID, and that is also what a mistyped ID gives: `cr@2` for `cr@1`, or a wrong digit in the edition. The reader checks the edition and the IDs before the checksum, so it cannot tell a typo from an ID a later release defines. A pin comes from a builder, so a typo means someone edited it: treat these two as unavailable, log the ID the error names, and compare the pin with the copy it was stored from before you change the build. The edition the pin names is known from the reader's edition step on: for every kind but `INVALID_SYNTAX` and `UNSUPPORTED_VERSION`.

## What stays fixed

Two interfaces carry separate versions.

- **Admission, ABI 5, stable.** Policies, builders, editions, caps, admission and its record. Within one ABI version the functions, structs, constants and the meaning of every record member stay as written in the header. A later release may add record members, and a reader ignores members it does not know. A pinned policy string's record never changes, so a reader never meets an unknown value from a policy it pinned. A value its documentation does not list, such as a rule ID, a reason, a cause, a match kind, a class or a tag, can come only from a policy string that names an edition or definition newer than the reader. The outcome and the accepted text are still valid; only the explanation is unknown, so show the value as given. Call `tp_abi_version()` before any other function and stop unless it equals `TP_ABI_VERSION`; the bindings check it when they load the library and raise or throw `UNSUPPORTED`.
- **Inspection, experimental.** Its calls (`tp_inspect_*` and `tp_review_*`) and request layout have their own version, `TP_INSPECTION_ABI_VERSION` (2), and its results a format tag, `inspection-experimental-3`, which every result carries in `format`. Either can change in any release. Before inspecting, compare `tp_inspection_abi_version()` with the version you write and `tp_inspection_format()` with the tag you read. The bindings check both before each inspection and raise or throw `UNSUPPORTED` without calling the library's inspection; admission keeps working.

The library reads only the leading `uint32_t version` of an inspection request until it knows the layout, and refuses any other version with `UNSUPPORTED`, so a request written for another layout is never misread.

Four identities answer four questions, and none stands in for another: the ABI version says how to make a call, the inspection format how to read an inspection, the edition which Unicode data applies, and the pinned policy what admission does.

## Size the caps

`tp_options_t` caps one call in bytes: the input, the output and the working storage. Size it once from the longest input the field takes, never from the value at hand, with `tp_options_for_max_input(M)` (`Options.for_max_input` in Python, `Options.forMaxInput` in JavaScript). The [cap table](../text-policy/docs/guarantees.md#enforced-limits) gives what each cap bounds, its default and the status when it is too small; a UTF-16 code unit, of a JavaScript string or a Python `str` too, counts two input-cap bytes.

The bindings check the input cap before they copy the input. A zeroed `tp_options_t` refuses every non-empty input. WebAssembly memory never shrinks, so a JavaScript host keeps the memory its largest call needed.

## Where ranges point

Every range is a half-open pair `[start, end]` in the units of the text it points into, as the caller holds it: input locations (violations, repair sources, a consumed signature, inspection locations) in the input as passed, and a repair's `surviving` in the accepted text as returned. Only a repair's `before` always counts UTF-8 bytes, of a repair pass's input, which the caller never holds. A pass's record names the input's unit in `ingress.offset_unit`; a refusal's record has no `ingress`, and its ranges count in the unit of the input as passed, as listed below.

- **C:** bytes of a byte input and UTF-16 code units of `tp_*_utf16`; `surviving` in UTF-8 bytes of the accepted text.
- **Python:** code points of a `str`, the indices `value[start:end]` takes (`offset_unit` is `code_points`), and bytes of `bytes` (code units for `"utf-16"`); `surviving` in code points of the accepted `str`.
- **JavaScript:** UTF-16 code units of a string, the indices `value.slice(start, end)` takes, and bytes of a `Uint8Array` or `ArrayBuffer` (code units for `"utf-16"`); `surviving` in code units of the accepted string.

A browser counts UTF-16 code units, as `textarea.setSelectionRange(start, end)` does, so a Python server that highlights a refused character in a form converts each code-point range of the submitted `str`:

```py
def utf16_range(value: str, start: int, end: int) -> tuple[int, int]:
    """A code-point range of `value` as UTF-16 code units, the range a browser selects."""
    units = lambda i: len(value[:i].encode("utf-16-le", "surrogatepass")) // 2
    return units(start), units(end)
```

For `"e\u0301\U0001F600x\u200b!"` the zero width space is at `[4, 5]` in Python and `utf16_range` gives `(5, 6)`, the range JavaScript reports for the same string. The input encodings take the names a pass's `ingress.encoding` reports: `"utf-8"`, `"utf-16le"`, `"utf-16be"`, and `"utf-16"` for native-endian code units with no byte-order detection. A limit's unit `utf16` and the count `utf16_units` count the same UTF-16 code units: `utf16` is the unit's name in a policy string and its limits, and `utf16_units` is a length in a record, beside `bytes`, `scalars` and `graphemes`.

[Coordinate units](../text-policy/spec/core-1.md#coordinate-units)

## The admission record

`tp_admission_json()` writes canonical JSON (RFC 8785): sorted keys, no whitespace, UTF-8 strings, integers only. The bindings give the same members, typed: Python as `Accepted(text, counts, ingress, repairs)` or `Refused(at, counts, violations, diagnostic)`, JavaScript as one object with `outcome`, and `text` for a pass.

- The records inside are the JSON's dicts and objects, declared once as Python TypedDicts (`tp.Violation`, `tp.Location`, `tp.Reason`, `tp.Repair` and the rest, with the `py.typed` marker), from which [record_types.py](bindings/record_types.py) writes the TypeScript declarations in `text-policy.d.ts`. A union such as `Location` or `Reason` is told apart by its `kind`.
- A refusal's `violations` iterate over the violations and have `total` and `truncated`: a `tp.KeptList` in Python, an array in JavaScript. `JSON.stringify` writes the JavaScript array in the record's form, `{"items": [...], "total": N, "truncated": B}`, and `dataclasses.asdict` gives that form in Python. An inspection's kept lists, which are experimental, keep the record's form.

### A pass

```text
{"counts":C, "ingress":I, "repairs":[R, ...]}
```

| Member | Content |
| --- | --- |
| `counts` | The accepted text's lengths: `bytes` (UTF-8), `graphemes` (extended grapheme clusters), `scalars` and `utf16_units` |
| `ingress` | `consumed_signature`, the range of the byte-order mark `bom=strip` removed, or null; `encoding`, one of `"utf-8"`, `"utf-16le"`, `"utf-16be"` and `"utf-16"` (native code units); `offset_unit`, one of `"bytes"`, `"utf16_units"` and, for a Python `str`, `"code_points"` |
| `repairs` | One record per coalesced edit: the passes in repair order, each pass's edits in ascending `before` order; empty when nothing changed |

A repair record `R` is `{"before":[S,E], "replacement":"...", "rule":"id", "source":L, "surviving":[S,E]|null}`:

- `rule`: the repaired rule, such as `cr@1`. Its impact is in core-1's [repair priority table](../text-policy/spec/core-1.md#repair-priority).
- `before`: the replaced range, in UTF-8 bytes of that pass's input: the decoded input for the first pass, the previous pass's output after that. Never empty.
- `replacement`: the text that replaced it; empty for a deletion.
- `source`: where `before` came from in the input, a location (below) of kind `exact`, `disjoint` or `covering`.
- `surviving`: where the replacement's bytes that survive later passes lie in the accepted text, when they form one nonempty range; otherwise null, as for every deletion. Null does not mean that nothing survived: the survivors can be split.

To replay the ledger, take consecutive records with the same `rule` as one pass: apply them to that pass's input in one sweep, never shifting a `before` range, and feed the result to the next pass. The last result is the accepted text. [Repair replay](../text-policy/spec/core-1.md#repair-replay)

### A refusal

```text
{"at":P, "counts":[{"count":N, "subject":S}, ...], "diagnostic":D, "violations":{"items":[V, ...], "total":N, "truncated":B}}
```

| Member | Content |
| --- | --- |
| `at` | The stage that failed: `{"stage":"ingress"}`, `{"stage":"candidate"}`, `{"stage":"output"}`, or `{"rule":"id","stage":"repair"}` for a repair pass. A refusal reports only that stage's violations. |
| `counts` | The exact number of violations of each subject that has any, in this order: `{"kind":"encoding"}`; each `{"kind":"rule","rule":"id"}` in catalogue order, with `{"kind":"repertoire"}` just before `mixed-script-words@1`; then each `{"direction":X,"kind":"limit","unit":U}` with `X` `max` or `min`, maxima before minima, each in unit order `bytes`, `scalars`, `utf16`, `graphemes`. |
| `diagnostic` | Present only when asked for (`diagnostic` nonzero in C, `diagnostic=True` in Python, `{ diagnostic: true }` in JavaScript), at a `candidate` or `output` refusal, and when the text fits the output cap: `{"at":P,"text":"..."}`, the value that failed at that stage. Python gives `None` and JavaScript `null` when it is absent. It is evidence for a reviewer, never accepted text: storing it would store what the policy refused. |
| `violations` | The first 64 violations in order. `total` counts all of them, and `truncated` is true when some are left out. |

A violation `V` is `{"at":P, "location":L, "reason":R}`. Violations are ordered by where their location starts, then where it ends, then in catalogue order, then as found; whole-field limits come last, maxima before minima, in unit order.

A location `L` is one of:

| `kind` | Members | Meaning |
| --- | --- | --- |
| `exact` | `span`: `[S,E]` | The range itself |
| `disjoint` | `spans`: two or more ranges, ascending, with gaps between them | Exact ranges that an earlier deletion separated. A violation lists at most 16 and reports more as their covering range; a repair's `source` lists every range |
| `covering` | `span`: `[S,E]` | A conservative range covering everything that contributed |
| `whole_field` | none | A length limit |

A reason `R` is one of:

| `kind` | Members |
| --- | --- |
| `rule` | `rule`, the rejected rule; `match`, what it found |
| `repertoire` | `match`, a character outside the repertoire |
| `repair_conflict` | `rule`, the repaired rule; `cause`, either `changes_grapheme_segmentation` (the repair would change grapheme boundaries) or `still_matches` (the rule still matches the repaired value) |
| `limit` | `unit`; `direction`, `max` or `min`; `bound`, the policy's bound; `actual`, the repaired value's length in that unit |
| `invalid_encoding` | `error`: `invalid_utf8`, `unpaired_high_surrogate`, `unpaired_low_surrogate` or `odd_utf16_byte_length`, located at the first malformed subsequence |

A match `M` is `{"classes":[...], "kind":K, "name":"...", "scalar":N, "tag":"..."}`:

- `classes` comes only with kind `scalar`: some of `Cc`, `Cf`, `Co`, `Cn`, `White_Space`, `Bidi_Control`, `Join_Control`, `Variation_Selector`, `Default_Ignorable_Code_Point`, `Tag_Payload`, `Language_Tag`, `Cancel_Tag` and `Noncharacter_Code_Point`.
- `scalar` comes when the match is one scalar, and `name` is then its Unicode name, a label such as `PRIVATE USE` for a scalar without one, or `U+XXXX` in a build without names; otherwise `name` describes the match.
- `tag` comes only with kind `styled_compatibility`: `<font>`, `<super>`, `<sub>`, `<circle>` or `<square>`.
- `K` is one of `scalar`, `styled_compatibility`, `tag_payload`, `emoji`, `non_nfc`, `crlf`, `cr`, `hard_break`, `line_end_whitespace`, `outer_whitespace`, `repeated_spaces`, `outside_repertoire`, `invalid_mark_sequence`, `excessive_marks`, `blank_field`, `ideographic_space_context` and `mixed_script_word`.

[Refusals](../text-policy/spec/core-1.md#refusals)

## The inspection record

An inspection counts what a text contains under one edition, with no policy and no repairs. It reads the text as given: a leading U+FEFF is text, and `consumed_signature` is always null. The format `inspection-experimental-3` defines everything below. Python returns `Inspection` or `InvalidEncoding` with these members, JavaScript one object with `outcome` added.

### What to count and keep

| C member | Python, JavaScript | Effect |
| --- | --- | --- |
| `version` | set by the binding | `TP_INSPECTION_ABI_VERSION`; another value gives `UNSUPPORTED` |
| `every_rule`, `rules`, `rules_len` | `rules`: `None` or `null` (the default) for every rule, a list of IDs, `[]` for none | Which rules' matches are counted. C lists the IDs comma-separated, as `controls@1,cr@1`, and refuses a list beside `every_rule`. |
| `packs` | `packs`, true by default | Count each pack's repertoire matches |
| `occurrences`, `occurrences_per_feature` | `occurrences`; `occurrences_per_feature` or `occurrencesPerFeature` | Keep at most this many occurrences in all and of each feature; both apply |
| `characters` | `characters` | Keep at most this many characters with a class |
| `skip_plain_whitespace` | `skip_plain_whitespace` or `skipPlainWhitespace` | Leave U+0020 and U+000A out of the characters and their total |
| `scalars` | `scalars` | Keep the facts of at most this many distinct scalars; zero, the default, asks for no table |

Scalar properties and scripts are always counted. Each rule and pack counted runs a matcher over the whole text, so ask only for those you use. The kept amounts are `uint32_t`, and no count depends on them.

### A complete inspection

```text
{"characters":D, "counts":C, "features":[{"count":N, "feature":"id"}, ...], "format":"inspection-experimental-3",
 "ingress":I, "occurrences":D, "scalars":D|null, "scripts":[{"scalars":N, "scripts":[{"code":"Latn", "name":"Latin"}, ...]}, ...]}
```

Each kept list `D` is `{"items":[...], "total":N, "truncated":B}`: `total` is exact, and `truncated` is true when items were left out, so a short list is never taken for the whole.

- `counts` and `ingress`: as in an admission, of the decoded text.
- `features`: every counted feature with a nonzero count, in vocabulary order. First `prop/gc/Xx@1` for each General_Category value; then `prop/White_Space@1`, `prop/Bidi_Control@1`, `prop/Join_Control@1`, `prop/Variation_Selector@1`, `prop/Default_Ignorable_Code_Point@1`, `scalar/tag-payload@1`, `scalar/language-tag@1`, `scalar/cancel-tag@1` and `prop/Noncharacter_Code_Point@1`; then `script/sc/Xxxx@1` for each Script value, Common, Inherited and Unknown included; then `script/scx/Xxxx@1` for each script of a scalar's Script_Extensions, so these can sum to more than the scalars; then `rule/id`, counting the rule's completed matches, and `repertoire/pack@1`, counting what a repertoire of only that pack would refuse; and last `exempt/invisibles@1/X`, scalars that `invisibles@1` passes in context, where `X` is `virama-joiner`, `joining-zwnj`, `word-break-zwsp`, `registered-variation` or `emoji-sequence`. Every feature but the rules and packs counts scalars.
- `occurrences`: items `{"feature":"id", "location":L, "match":M|null}` for rules, packs and exemptions, by feature in vocabulary order and then by location. `match` is null for an exemption, and `L` is always `exact`.
- `characters`: items `{"classes":[...], "location":L, "name":"...", "scalar":N}` for each scalar with one of the classes a match can name, in text order.
- `scalars`: null unless asked for. Items `{"category":"Ll", "scalar":97, "script_set":N|null, "white_space":false}`, one per distinct scalar of the text, lowest code point first, Common, Inherited and unassigned (`Cn`) scalars included. `category` is the General_Category, `white_space` the White_Space property (U+0009 is `Cc` and white space), and `script_set` the index of the scalar's entry in `scripts`, or null for a scalar that counts under no script. `total` counts the distinct scalars; a scalar missing from a truncated table is unknown, not absent from the text.
- `scripts`: one entry per distinct Script_Extensions value, most scalars first, then by script codes. Each scalar counts once, under its whole value: the Arabic comma counts under the seven scripts that share it. Scalars that are only Common, Inherited or Unknown are not counted; a Common or Inherited scalar with its own Script_Extensions is, such as the combining acute accent under eight scripts.

### A malformed input

```text
{"error":E, "format":"inspection-experimental-3", "location":{"kind":"exact", "span":[S,E]}}
```

Nothing is counted. `error` and `location` are as in an admission's `invalid_encoding` violation.

## The review document

To learn what in a text deserves a reader's attention, review it: `tp_review_bytes` or `tp_review_utf16` in C, `tp.review(edition, input, options, { medium, shown })` in JavaScript. A review classifies the text with `review@1`, with no policy and no repairs, and gives the JSON document that `text-inspect` and the debugger read too; the [Rust guide](../text-policy/docs/design.md#inspect-a-text-experimental) lists the classes and reasons. `medium` is `"string"` (`TP_MEDIUM_STRING`) for a copied or typed text, where a leading U+FEFF is hidden spacing that warns, or `"file"` (`TP_MEDIUM_FILE`), where it is the file's signature. `shown` (64 in JavaScript unless given) bounds the locations kept; every count stays exact.

```text
{"classes":[{"class":1, "id":"direction-and-controls", "locations":N, "warning":true}, ...],
 "classification":"review@1", "counts":C, "edition":{"digest":"...", "id":"..."}, "format":"inspection-experimental-3",
 "ingress":I, "locations":D, "medium":"string", "outcome":"clear"|"attention",
 "reasons":[{"class":N, "label":"Direction override", "locations":N, "reason":"direction-override"}, ...],
 "rules":[{"matches":N, "rule":"id"}, ...], "warnings":N}
```

- `outcome` is `attention` when a location of class 1 to 4 exists, and `warnings` counts those locations. `classes` counts the locations of each class; `reasons` each nonempty primary reason in rank order, with an English `label` every client shows; `rules` each rule's raw matches, several of which can fall on one location.
- `locations`: items in rank order (class, then severity, then position): `{"class":N, "column":C, "line":L, "possible_bytes":{"bytes":"68 69", "length":N, "text":"..."|null}|null, "reason":"id", "rules":[...], "scalars":D, "secondary":[...], "span":[S,E], "tags":{"length":N, "text":"...", "truncated":B}|null, "word":{"majority":{"code":"Latn", "name":"Latin"}|null, "odd":D}|null}`. `span` is in the input's units, `line` and `column` count from 1, the column in scalars. `tags` decodes a run of tag characters, `possible_bytes` reads unexplained variation selectors as bytes, a possibility rather than a claim, and `word` names each odd letter of a mixed-script word with its scripts. The kept items hold a representative of every nonempty class, then the first location of every nonempty reason, before the rest.
- A malformed input gives `{"classification":"review@1", "edition":{...}, "error":E, "format":"...", "limit":null, "location":{"kind":"exact", "span":[S,E]}, "medium":"...", "outcome":"invalid"}`.

A review that cannot finish gives no document: C returns `TP_STATUS_INPUT_TOO_LARGE`, `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY` with no handle, and JavaScript throws them. Say the text was not checked; never treat it as clear. `tp_review_outcome()` gives `TP_REVIEW_CLEAR`, `TP_REVIEW_ATTENTION` or `TP_REVIEW_INVALID_ENCODING` without parsing the JSON.

## C reference

`#include "text_policy.h"`. Every call that can fail returns a `tp_status_t` ([Publish only on a decision](#publish-only-on-a-decision)), and `tp_status_name(status)` names it for a log line. The header gives each call's parameters and the exact statuses.

| Call | What it does |
| --- | --- |
| `tp_abi_version()` | The ABI version; stop unless it equals `TP_ABI_VERSION` |
| `tp_status_name(status)` | The constant's name, such as `"TP_STATUS_INPUT_TOO_LARGE"`, NUL-terminated |
| `tp_editions_json(buf, cap, len)` | The installed editions as JSON |
| `tp_options_for_max_input(max, options)` | The default caps for inputs up to `max` bytes |
| `tp_policy_parse(pin, len, policy, error, buf, cap, len)` | Parse a pinned string; a refusal fills `tp_policy_error_t`: the kind, its range and the range of the edition the pin names |
| `tp_policy_error_is_unavailable(kind)` | 1 when a refused pin is unavailable here, 0 when it is invalid |
| `tp_policy_string(policy, ptr, len)` | Borrow the pinned string |
| `tp_policy_settings_json(policy, buf, cap, len)` | The policy's settings as JSON |
| `tp_policy_with_edition(policy, edition, len, out, buf, cap, len)` | The same settings under another installed edition |
| `tp_policy_builder_new(edition, len, builder)` | Start a builder; `TP_STATUS_UNSUPPORTED` for an edition this build does not install |
| `tp_policy_builder_preset`, `_action`, `_repertoire_any`, `_repertoire_pack`, `_limit`, `_bom` | Set one thing. Each refuses, at the call and leaving the builder unchanged, an unknown ID or constant and a setting that makes no policy even alone |
| `tp_policy_builder_message(builder, buf, cap, len)` | Why the most recent setter call was refused; nothing after one that succeeded |
| `tp_policy_builder_build(builder, policy, buf, cap, len)` | Build a policy; refuses only a builder with no repertoire |
| `tp_admit_bytes(policy, encoding, input, len, options, diagnostic, admission)`, `tp_admit_utf16(...)` | Admit a value |
| `tp_admission_outcome(admission)` | `TP_OUTCOME_PASS` or `TP_OUTCOME_REFUSE` |
| `tp_admission_accepted_utf8(admission, ptr, len)` | Borrow the accepted text of a pass |
| `tp_admission_violation(admission, index, violation)` | A refusal's violation: its location kind and range, its reason kind and its rule; `TP_STATUS_INVALID_ARGUMENT` past the last one kept |
| `tp_admission_json(admission, buf, cap, len)` | The whole record as JSON |
| `tp_inspection_abi_version()`, `tp_inspection_format(ptr, len)`, `tp_inspect_bytes(...)`, `tp_inspect_utf16(...)`, `tp_inspection_outcome(...)`, `tp_inspection_json(...)` | Experimental inspection ([The inspection record](#the-inspection-record)) |
| `tp_review_bytes(edition, len, encoding, input, len, medium, shown, options, review)`, `tp_review_utf16(...)`, `tp_review_outcome(...)`, `tp_review_json(...)` | Experimental review with `review@1` ([The review document](#the-review-document)) |
| `tp_policy_free`, `tp_policy_builder_free`, `tp_admission_free`, `tp_inspection_free`, `tp_review_free` | Free a handle; `NULL` does nothing |
| `tp_wasm_alloc(size)`, `tp_wasm_dealloc(ptr, size)` | WebAssembly hosts' allocator |

### Handles and ownership

| What | Owner | Valid until | Free with |
| --- | --- | --- | --- |
| `TpPolicy *` | caller | freed | `tp_policy_free()` |
| `TpPolicyBuilder *` | caller | freed | `tp_policy_builder_free()` |
| `TpAdmission *` | caller | freed | `tp_admission_free()` |
| `TpInspection *` | caller | freed | `tp_inspection_free()` |
| `TpReview *` | caller | freed | `tp_review_free()` |
| `tp_policy_string()` bytes | the policy | `tp_policy_free(policy)` | borrowed |
| `tp_admission_accepted_utf8()` bytes | the admission | `tp_admission_free(admission)` | borrowed |
| `tp_inspection_format()` bytes, `tp_status_name()` strings, `tp_violation_t.rule` bytes | the library | the library is unloaded | borrowed |
| JSON from `*_json()`, diagnostics, builder messages | caller | your buffer | yours |
| Input buffers | caller | the call returns | yours |

- A result owns its text, so the input and the policy can be freed or reused once the call returns. `NULL` is a safe no-op for every free function. Borrowed bytes have no NUL terminator.
- Inputs are pointer and length and may contain NUL bytes; `TP_STR(s)` gives both for a NUL-terminated string, and needs `<string.h>`. A pointer may be `NULL` only when its length is zero, and UTF-16 units must be 2-byte aligned.
- A JSON writer measures its JSON and writes all of it or nothing. Call it with no buffer, `NULL` and capacity 0: it returns `BUFFER_TOO_SMALL` with the length in `*out_len`. Then call it with a buffer of that length, and it returns `OK`. Writers allocate nothing.
- Discriminants are `uint32_t` constants, never C enums, and zero is never valid: an outcome of 0 is `TP_OUTCOME_INVALID`, and a zero action, unit or BOM mode is `INVALID_ARGUMENT`.
- A `TpPolicy` is immutable and can be shared across threads; free it after every use has returned. A builder, an admission or an inspection belongs to one thread at a time.
- WebAssembly hosts allocate with `tp_wasm_alloc(size)`, which returns 8-byte aligned memory, a non-null sentinel for size 0, or `NULL`, and free with `tp_wasm_dealloc(ptr, size)`. Any call can grow memory, so take views of `memory.buffer` again after each call.

## Python reference

`import text_policy as tp`. A failed call raises `tp.TextPolicyError`, whose `status` is a `tp.Status`; a policy string that does not parse also sets `kind`, a `tp.PolicyErrorKind`, and `span`, the `(start, end)` byte range that shows the defect, and `error.is_unavailable()` tells [unavailable from invalid](#tell-unavailable-from-invalid). An error about an edition sets `requested_edition`, the edition a refused pin names or the one a call was given but the library does not install, and `installed_editions`, the IDs it does install; both are `None` otherwise. Arguments fail as Python's own calls do: a wrong Python type, a keyword the call does not have or a missing one raises `TypeError`, and setting an attribute `Options` does not have raises `AttributeError`; a value of the right type that the library does not take, such as an unknown encoding name or a cap out of range, raises `TextPolicyError` with `INVALID_ARGUMENT`, or `UNSUPPORTED` for an ID it does not know. The package ships the `py.typed` marker, so type checkers read its annotations. The first call loads the library: the one `TEXT_POLICY_LIB` names, else the one installed beside the module, else a build in this repository's Cargo target directory; finding none raises `INVALID_ARGUMENT`, and a library of another ABI raises `UNSUPPORTED` before any other call. Any call that reaches the library can also raise `ALLOCATION_FAILED` or `INTERNAL_ERROR`: it stopped.

| Call | Returns | Raises |
| --- | --- | --- |
| `tp.editions(lib_path=None)` | The installed editions, oldest first: a list of `{"id": ..., "digest": ...}` | — |
| `tp.Options(*, input_bytes=0, output_bytes=0, storage_bytes=0)` | Caps for a call, shown as `Options(input_bytes=..., ...)`. The three attributes can be set later. | `INVALID_ARGUMENT` for a value outside 0 to 2<sup>64</sup> − 1 |
| `tp.Options.for_max_input(max_input_bytes, lib_path=None)` | The default caps for inputs up to `max_input_bytes` bytes | `INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1 |
| `tp.Policy.parse(pinned, lib_path=None)` | A `Policy` | `POLICY_ERROR` with `kind` and `span`: [unavailable or invalid](#tell-unavailable-from-invalid) |
| `tp.Policy.build(*, edition, repertoire, preset=None, actions=None, limits=None, bom="text", lib_path=None)` | A `Policy` | `UNSUPPORTED` for an edition the library does not install, or a preset, rule or pack ID it does not know. `INVALID_ARGUMENT` for an unknown action, unit, bound member or `bom` value, a repertoire string other than `"any"`, or a bound outside 0 to 2<sup>64</sup> − 1. `POLICY_ERROR` for settings that make no policy: no repertoire, a repair for a rule without one, a minimum above its maximum, a bound above 2<sup>53</sup> − 1, or a definition the library's features leave out. |
| `policy.policy_string` | The pinned `tp1:` string, a `str`. Policies compare and hash by it. | `INVALID_ARGUMENT` once the policy is closed |
| `policy.settings` | A `tp.PolicySettings` dict: the keyword arguments `Policy.build` takes, `edition`, `repertoire`, `actions`, `limits` and `bom`, that make this policy | `INVALID_ARGUMENT` once the policy is closed |
| `policy.with_edition(edition)` | A new `Policy` with the same settings under `edition`, with its own pin ([Read a policy back](#read-a-policy-back-and-move-it-to-another-edition)) | `UNSUPPORTED` with `requested_edition` and `installed_editions` for an edition the library does not install |
| `policy.admit(input_data, options, *, encoding=None, diagnostic=False)` | `tp.Accepted(text, counts, ingress, repairs)` or `tp.Refused(at, counts, violations, diagnostic)`, frozen dataclasses holding [the admission record](#the-admission-record); `violations` is a `tp.KeptList` of `tp.Violation` | `INPUT_TOO_LARGE`, before the input is copied; `OUTPUT_CAPACITY` or `STORAGE_CAPACITY`. `INVALID_ARGUMENT` for an unknown encoding, a `str` with an encoding other than `"utf-16"`, `"utf-16"` bytes of odd length, or a closed policy. |
| `policy.close()` | `None`. Frees the policy; a second call does nothing. `with` and garbage collection call it too. | — |
| `tp.inspect(edition, input_data, options, *, encoding=None, rules=None, packs=True, occurrences=0, occurrences_per_feature=0, characters=0, skip_plain_whitespace=False, scalars=0, lib_path=None)` | Experimental: `tp.Inspection`, or `tp.InvalidEncoding` for a malformed input, holding [the inspection record](#the-inspection-record) | `UNSUPPORTED` when the library's inspection ABI or format is not the one the binding reads, for an edition it does not install or a rule ID it does not know. `INVALID_ARGUMENT` for a kept amount outside 0 to 2<sup>32</sup> − 1. The encoding and the caps as in `admit`. |

| Parameter | Type and default | Meaning |
| --- | --- | --- |
| `edition` | `str` | An edition ID that `tp.editions()` lists, such as `"u18.0.0-e18.0-cldr49-r1"`; name it in your code, not as `editions()[-1]` |
| `repertoire` | `"any"`, or a list of pack IDs | Every character, or the union of the packs, such as `["latin@1"]` |
| `preset` | `str` or `None` | The preset whose rules the policy starts from, `"prose@1"` or `"label@1"`; `None` starts with every rule permitting |
| `actions` | `dict` of rule ID to `"reject"`, `"repair"` or `"permit"`, or `None` | Each rule to change after the preset; `"permit"` removes the rule |
| `limits` | `dict` of unit to bounds, or `None` | Units are `"bytes"`, `"scalars"`, `"utf16"` and `"graphemes"`; bounds are `{"min": n, "max": n}`, inclusive, counted on the accepted text. A bound left out or `None` is open. |
| `bom` | `"text"` or `"strip"`; `"text"` | `"strip"` removes an exact initial signature of a byte encoding |
| `pinned` | `str`, or `bytes`, `bytearray` or `memoryview` | The stored pinned string, or its bytes as stored, UTF-8 or not. A policy file can end in one LF, which is not part of the string: remove it first. |
| `input_data` | `str`, or `bytes`, `bytearray` or `memoryview` | The value. A `str` passes as UTF-16 code units, two input-cap bytes each, and its ranges count code points ([Where ranges point](#where-ranges-point)) |
| `options` | `tp.Options` | The call's caps |
| `encoding` | `None`, `"utf-8"`, `"utf-16le"`, `"utf-16be"`, `"utf-16"` or an `ENCODING_` constant | How bytes are encoded, by the names `ingress["encoding"]` reports; `"utf-16"` is native-endian code units. `None` means UTF-8 for bytes and native UTF-16 for a `str` |
| `diagnostic` | `bool`; `False` | Keep the refused text at the failing stage as `Refused.diagnostic`: evidence, never accepted text |
| `max_input_bytes` | `int`, bytes | The longest input the field takes, never the length of the input at hand |
| `input_bytes`, `output_bytes`, `storage_bytes` | `int`, bytes | The input, output and storage caps of the [cap table](../text-policy/docs/guarantees.md#enforced-limits) |
| `lib_path` | `str`, a path, or `None` | A library to load instead of the one found as above |
| `rules`, `packs`, `occurrences`, `occurrences_per_feature`, `characters`, `skip_plain_whitespace`, `scalars` | As in the signature | What an inspection counts and keeps: [What to count and keep](#what-to-count-and-keep) |

Every surrogate code point in a `str` is unpaired, even a high one followed by a low one: the first is refused at `ingress` as `unpaired_high_surrogate` or `unpaired_low_surrogate`, located at that code point, because joining a pair would make the accepted text differ from the `str` with no repair record. Each result class has an `outcome` class attribute, a `tp.Outcome` or `tp.InspectionOutcome`. `tp.KeptList(items, total, truncated)` iterates, indexes and measures its `items`.

## JavaScript reference

`import { loadTextPolicy } from "text-policy"` and `const tp = await loadTextPolicy()`. A failed call throws `TextPolicyError`, whose `status` is one of the `STATUS_` constants and `statusName` that constant's name, such as `"STATUS_INPUT_TOO_LARGE"`; a policy string that does not parse also sets `kind`, one of the `POLICY_ERROR_` constants, and `span`, the `[start, end]` byte range that shows the defect, and `error.isUnavailable()` tells [unavailable from invalid](#tell-unavailable-from-invalid). An error about an edition sets `requestedEdition` and `installedEditions` as in Python; both are `null` otherwise. Every argument that is wrong, of the wrong type, an object with a member its call does not take or a value the module does not take, throws `STATUS_INVALID_ARGUMENT` with a message that names it, so a misspelled option never goes unnoticed. The package ships `text-policy.d.ts`, declarations of every export and record. Any call can also throw `STATUS_ALLOCATION_FAILED` or `STATUS_INTERNAL_ERROR`: it stopped. `tp` also holds every constant the module exports, and `TextPolicyError`.

| Call | Returns | Throws |
| --- | --- | --- |
| `loadTextPolicy(source)` | The API object `tp`. With no `source`, loads `text_policy_ffi.wasm` beside the module. Runs in Node.js and in browsers. | `STATUS_UNSUPPORTED` for a module of another ABI; `STATUS_INVALID_ARGUMENT` for one without text-policy's exports or a failed fetch. Errors reading or compiling the module pass through. |
| `tp.editions()` | The installed editions, oldest first: an array of `{ id, digest }` | — |
| `new tp.Options({ inputBytes, outputBytes, storageBytes })` | Caps for a call; each member defaults to 0 and can be set later | `STATUS_INVALID_ARGUMENT` for another member, now or at the call that uses it, or a value that is not a non-negative safe integer or a BigInt up to 2<sup>64</sup> − 1 |
| `tp.Options.forMaxInput(maxInputBytes)` | The default caps for inputs up to `maxInputBytes` bytes, as numbers | `STATUS_INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1 |
| `tp.Policy.parse(pinned)` | A policy | `STATUS_POLICY_ERROR` with `kind` and `span`: [unavailable or invalid](#tell-unavailable-from-invalid) |
| `tp.Policy.build({ edition, repertoire, preset, actions, limits, bom })` | A policy | `STATUS_UNSUPPORTED` for an edition the module does not install, or a preset, rule or pack ID it does not know. `STATUS_INVALID_ARGUMENT` for another member, an unknown action, unit, bound member or `bom` value, a bound outside 0 to 2<sup>64</sup> − 1, or a repertoire that is neither `"any"` nor an array. `STATUS_POLICY_ERROR` for settings that make no policy, as in Python. |
| `policy.policyString()` | The pinned `tp1:` string | `STATUS_INVALID_ARGUMENT` once disposed |
| `policy.equals(other)` | Whether `other` is a policy with the same pinned string | `STATUS_INVALID_ARGUMENT` once either is disposed |
| `policy.settings()` | `{ edition, repertoire, actions, limits, bom }`, the object `Policy.build` takes, that makes this policy | `STATUS_INVALID_ARGUMENT` once disposed |
| `policy.withEdition(edition)` | A new policy with the same settings under `edition`, as in Python | `STATUS_UNSUPPORTED` with `requestedEdition` and `installedEditions` for an edition the module does not install |
| `policy.admit(input, options, { encoding, diagnostic })` | `{ outcome: OUTCOME_PASS, text, counts, ingress, repairs }` or `{ outcome: OUTCOME_REFUSE, at, counts, violations, diagnostic }`, as in [the admission record](#the-admission-record); `violations` is an array with `total` and `truncated`, and `diagnostic` is `null` unless asked for and kept | `STATUS_INPUT_TOO_LARGE`, before the input is copied; `STATUS_OUTPUT_CAPACITY` or `STATUS_STORAGE_CAPACITY`. `STATUS_INVALID_ARGUMENT` for `options` that are not `Options`, an unknown encoding, a string with an encoding other than `"utf-16"`, `"utf-16"` bytes of odd length, or a disposed policy. |
| `policy.dispose()` | Frees the policy; a second call does nothing. A policy has no finalizer, so call it. | — |
| `tp.inspect(edition, input, options, { encoding, rules, packs, occurrences, occurrencesPerFeature, characters, skipPlainWhitespace, scalars })` | Experimental: `{ outcome: INSPECTION_COMPLETE, ... }` or `{ outcome: INSPECTION_INVALID_ENCODING, error, format, location }`, as in [the inspection record](#the-inspection-record) | As in Python, with `STATUS_` names |
| `tp.review(edition, input, options, { encoding, medium, shown })` | Experimental: [the review document](#the-review-document), with `outcome` `"clear"`, `"attention"` or `"invalid"` | `STATUS_INPUT_TOO_LARGE`, `STATUS_OUTPUT_CAPACITY` or `STATUS_STORAGE_CAPACITY` for a review that cannot finish; `STATUS_UNSUPPORTED` as for `tp.inspect`; `STATUS_INVALID_ARGUMENT` for another member or medium |
| `tp.wasm.memory`, `tp.wasm.exports`, `tp.wasm.alloc(size)`, `tp.wasm.dealloc(ptr, size)` | The module's memory, its raw exports and its allocator, for measurement and tests, outside the compatibility promise | — |

| Parameter | Type and default | Meaning |
| --- | --- | --- |
| `source` | Bytes (`Uint8Array` or `ArrayBuffer`), a `Response`, a `WebAssembly.Module`, or a path or URL; optional | Where to load the module from |
| `edition`, `repertoire`, `preset`, `bom` | As in Python; `bom` is `"text"` unless given | As in Python |
| `actions` | Object of rule ID to `"reject"`, `"repair"` or `"permit"` | As in Python |
| `limits` | Object of unit to `{ min, max }` | As in Python; a bound left out or `null` is open |
| `pinned` | String, or the stored bytes as a `Uint8Array` or `ArrayBuffer` | As in Python |
| `other` | A policy | The policy to compare with |
| `input` | String, or bytes as a `Uint8Array` or `ArrayBuffer` | The value. A string passes as its UTF-16 code units, two input-cap bytes each, and its ranges count code units ([Where ranges point](#where-ranges-point)) |
| `options` | `Options` | The call's caps |
| `encoding` | `"utf-8"`, `"utf-16le"`, `"utf-16be"`, `"utf-16"` or an `ENCODING_` constant; optional | As in Python; left out, UTF-8 for bytes and native UTF-16 for a string |
| `diagnostic` | Boolean; `false` | As in Python |
| `maxInputBytes`, `inputBytes`, `outputBytes`, `storageBytes` | A non-negative safe integer or a BigInt, bytes | As in Python's `max_input_bytes` and caps |
| `rules`, `packs`, `occurrences`, `occurrencesPerFeature`, `characters`, `skipPlainWhitespace`, `scalars` | `rules` is `null` unless given, `packs` `true`, the others 0 or `false` | What an inspection counts and keeps: [What to count and keep](#what-to-count-and-keep) |
| `medium`, `shown` | `"string"` unless given, and 64 | Where a reviewed text came from, and how many locations to keep: [The review document](#the-review-document) |
| `size`, `ptr` | Numbers, bytes and a memory address | As `tp_wasm_alloc` and `tp_wasm_dealloc` take them |

A lone surrogate in a string passes as it is and is refused at `ingress`, located at its code unit. No integer in a record exceeds 2<sup>53</sup> − 1, so `JSON.parse` reads every one exactly; a limit's `bound` can reach that value.

## The same types in Rust

The bindings give what text-policy's Rust API gives. `cargo doc -p text-policy --open` builds its documentation, which the release ships as `rust-docs/`. These are the types a binding user meets there:

| In the bindings | In Rust |
| --- | --- |
| A policy, its pin and its settings | `Policy`: `parse`, `as_str`, `edition`, `rules`, `repertoire`, `limit`, `bom`, `into_builder` |
| A builder | `PolicyBuilder` |
| A refused pin | `PolicyStringError`, whose `kind()` is a `PolicyStringErrorKind` with `is_unavailable()` |
| The installed editions | `Edition`: `installed`, `from_id` |
| The caps | `Options` |
| An admission | `Admission`: `Accepted` or `Refused` |
| A violation | `Violation`, with its `Location` and `Reason` |
| A repair | `Repair`, in a `RepairLedger` |
| No decision | `OperationError`, and a builder's `BuildError` |

Rust locations count UTF-8 bytes, or UTF-16 code units for `Input::Utf16Units`. [Check text fields in Rust](../text-policy/README.md) · [Rust API guide](../text-policy/docs/design.md)

## Build from source

You need the Rust toolchain that [rust-toolchain.toml](../rust-toolchain.toml) pins, which rustup installs on the first `cargo` call, and what each binding runs on: a C11 compiler; Python 3.11 or newer; or Node.js 18 or newer and the WebAssembly target, `rustup target add wasm32-unknown-unknown`. The library uses no crates.io package, but Cargo reads the crates.io index for every package `Cargo.lock` lists, so build once with network access:

```sh
cargo build -p text-policy-ffi --release --locked
cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked
```

The first gives `target/release/libtext_policy_ffi.so` and `.a`, the second `target/wasm32-unknown-unknown/release/text_policy_ffi.wasm`. Later builds can add `--offline`. Each edition the library can install is a Cargo feature, and `edition-u18` is the default. A build that pins one edition enables only its feature (`--no-default-features --features edition-u18`) and carries no other edition's data.

### Use a build without packages

Each binding is one file, [text_policy.py](bindings/python/text_policy.py) and [text-policy.mjs](bindings/js/text-policy.mjs), with its types beside it: `py.typed` and `text-policy.d.ts`.

- **Python:** put `text_policy.py` where your code imports it, and name the library: `TEXT_POLICY_LIB=/path/to/target/release/libtext_policy_ffi.so python app.py`. Without `TEXT_POLICY_LIB`, the binding looks beside itself and then, while it is still in this repository, in its `target/`.
- **JavaScript:** import `text-policy.mjs` by its path and pass the module, as `await loadTextPolicy("/path/to/text_policy_ffi.wasm")` in Node.js; or copy the `.wasm` beside the `.mjs`.
- **C:** compile with `-I text-policy-ffi/include` and link `target/release/libtext_policy_ffi.so`.

### Build the packages

To build the release packages, commit your changes and run `uv run --offline --no-project python -I scripts/package-release.py` from the repository root. It builds offline from the gate's Cargo cache, so [prepare the offline gate](../text-policy/tools/README.md#prepare-the-offline-gate) first. It writes `c/`, the wheel, the JavaScript package, the Rust API documentation and `docs/`, the guides and the specification with its vectors, to `target/release-packages/`, each directory with a `SHA256SUMS` of its files. Their links to other repository files name the commit they were built from. It passes only if each package installs offline in a fresh directory and runs this page's example with the output shown. [package-release.py](../scripts/package-release.py)

To try the bindings in a browser, serve the repository root (for example `uv run --offline --no-project python -I -m http.server 8000`) and open `/text-policy-ffi/bindings/js/demo.html`.

[C header](include/text_policy.h) · [ABI tests](tests/ffi_abi.rs) · [Python tests](bindings/python/test_text_policy.py) · [JavaScript tests](bindings/js/test.mjs) · [Specification index](../text-policy/spec/README.md)
