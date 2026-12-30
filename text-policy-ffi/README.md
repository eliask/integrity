# Use text-policy from C, Python and JavaScript

Admit each value under its field's pinned policy and store only the accepted text: an admission returns that text or a refusal saying what failed and where, and any other result means no decision, so publish nothing. Admission is the stable interface, ABI 1.0, which later minor releases only add to; a refusal's findings grouped by location, inspection, review, cleaning, the one-call check and batch admission are experimental tier 7, which a later release can replace while admission keeps working. A shared catalogue gives every binding the same plain-English explanation and next step for each rule and reason.

The release has one package per language: for C, `text-policy-c-VERSION-TARGET.tar.gz` for Linux on x86_64 or arm64 (the header and the shared library, the `c/` package a local build writes); a Python wheel per platform; and the JavaScript package `text-policy-VERSION.tgz` with its WebAssembly module. All run offline and need no other package; the Python wheel and the C library need only the system's C library ([Dependencies](#dependencies)).

## Quick start

Build a policy once, when you configure the field, and store its pinned `tp1:` string with the field. For each value, parse the stored string and admit the value. A string pinned in one binding parses in every other. The string ends in its checksum, with no line feed: if you keep it in a file that an editor saved with a final line feed, remove that before you parse.

Nothing is published to a registry yet, so the install commands below take the files that [Build the packages](#build-the-packages) writes. To try a binding first, [use a build without packages](#use-a-build-without-packages), which needs only `cargo build`.

### Python

```sh
uv pip install text_policy-0.1.0-py3-none-linux_x86_64.whl
```

<!-- packaged example: python -->
```python
import text_policy as tp

EDITION = "u18.0r1"

# Once, when you configure the field: build its policy and store the pinned string.
with tp.Policy.build(
    edition=EDITION, preset="label", limits={"graphemes": {"max": 80}}
) as policy:
    pinned = policy.policy_string
print(pinned[:40], "...", pinned[-17:])

# For each value: load the stored pin, which any binding can have made, and admit.
with tp.Policy.parse(pinned) as policy:
    options = policy.options_for_text(1000)  # the longest value the form takes, in code points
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
            # Experimental: one finding per location, with what to tell the person.
            for finding in result.findings["items"]:
                explanation, next_step = tp.explain(finding["reasons"][0]["id"])
                print(finding["name"], finding["location"]["span"], next_step)

# Inspection is experimental: counts under one edition, with no policy.
found = tp.inspect(EDITION, "Caf\u00e9 \u0430", options, rules=[], packs=False, scalars=3)
print(found.format, [entry["scalars"] for entry in found.scripts], found.scalars["total"])
print(found.scalars["items"][1])
```

```text
tp1:u18.0r1:any:apostrophe-variants@1=re ... :422f96dd5f289620
accept 'Café de Paris' ['outer-whitespace@1', 'outer-whitespace@1']
refuse 2 bidi-controls@1 {'kind': 'exact', 'span': [4, 5]}
RIGHT-TO-LEFT OVERRIDE [4, 5] Remove the direction control: in code it can make the code read differently from how it runs, and right-to-left text displays correctly without it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.
inspection-experimental-3 [4, 1] 6
{'category': 'Lu', 'scalar': 67, 'script_set': 0, 'white_space': False}
```

`with` frees a policy when the block ends, as `policy.close()` does. The override is refused by two rules, `bidi-controls` and `invisibles`, which the record lists as two violations and the findings as one character. The span `[4, 5]` counts code points of the `str`, the indices `value[4:5]` takes. A browser counts UTF-16 code units, so convert a range with `tp.utf16_range(value, start, end)` before a page selects it ([Where ranges point](#where-ranges-point)).

### JavaScript

```sh
npm install ./text-policy-0.1.0.tgz
```

<!-- packaged example: js -->
```js
import { TextPolicyError, loadTextPolicy } from "text-policy";

const EDITION = "u18.0r1";
const tp = await loadTextPolicy();

// Once, when you configure the field: build its policy and store the pinned string.
const built = tp.Policy.build({
  edition: EDITION, preset: "label", limits: { graphemes: { max: 80 } },
});
const pinned = built.policyString();
built.dispose();
console.log(pinned.slice(0, 40), "...", pinned.slice(-17));

// For each value: load the stored pin, which any binding can have made, and admit.
const policy = tp.Policy.parse(pinned);
const options = policy.optionsForText(1000); // the longest value the form takes, as maxlength counts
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
    if (result.outcome === "pass") {
      console.log("accept", JSON.stringify(result.text), result.repairs.map((repair) => repair.rule));
    } else {
      const [first] = result.violations;
      console.log("refuse", result.violations.total, first.reason.rule, first.location);
      // Experimental: one finding per location, with what to tell the person.
      for (const finding of result.findings.items) {
        const { nextStep } = tp.explain(finding.reasons[0].id);
        console.log(finding.name, finding.location.span, nextStep);
      }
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
tp1:u18.0r1:any:apostrophe-variants@1=re ... :422f96dd5f289620
accept "Café de Paris" [ 'outer-whitespace@1', 'outer-whitespace@1' ]
refuse 2 bidi-controls@1 { kind: 'exact', span: [ 4, 5 ] }
RIGHT-TO-LEFT OVERRIDE [ 4, 5 ] Remove the direction control: in code it can make the code read differently from how it runs, and right-to-left text displays correctly without it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.
inspection-experimental-3 [ 4, 1 ] 6
{ category: 'Lu', scalar: 67, script_set: 0, white_space: false }
```

`loadTextPolicy()` loads a WebAssembly module beside the module, which it finds as `new URL("./text_policy_ffi_simd.wasm", import.meta.url)` or `new URL("./text_policy_ffi.wasm", import.meta.url)`: the first is built with WebAssembly SIMD and is faster, the second runs on engines without SIMD, and the two give identical results. A WebAssembly module cannot test for SIMD itself, so the loader first asks the engine to validate a few-byte module that holds one SIMD instruction, loads the SIMD build if it does, and downloads only the one it loads; `loadTextPolicy(undefined, { simd: false })` loads the baseline build, and `tp.wasm.simd` tells which one loaded. For another copy, pass its bytes, a `Response`, a `WebAssembly.Module`, or a path or URL, which loads as given. Free each policy with `dispose()`, or declare it with `using policy = tp.Policy.parse(pinned)` where the runtime has explicit resource management, as Node.js 24 does: the policy is freed when the block ends. The binding frees admission and inspection results itself.

In a browser, the bare name `text-policy` needs a bundler or an import map, and the WebAssembly file must be served beside the module, or its URL passed to `loadTextPolicy`. Without a bundler, map the name to the module:

```html
<script type="importmap">{ "imports": { "text-policy": "/node_modules/text-policy/text-policy.mjs" } }</script>
```

A bundler must copy `text_policy_ffi.wasm` and `text_policy_ffi_simd.wasm` with the module; if yours does not follow `new URL(..., import.meta.url)`, copy the file to your static assets and call `loadTextPolicy(new URL("/assets/text_policy_ffi.wasm", location.href))`.

#### Admission-only entry point (`text-policy/admit`)

If you only need to parse pinned policies and admit text, import from `text-policy/admit` instead of `text-policy`. It loads `text_policy_ffi_admit_simd.wasm`, or `text_policy_ffi_admit.wasm` where the engine lacks SIMD, built with `--profile wasm-size --no-default-features --features edition-u18`: all writing-system packs (including `arabic-script`), explicit scalar additions, emoji support and IVD sequence data are included, while inspection, review, cleaning, transforms, one-call `check`, batch `admitMany`, the catalogue (`describe`) and scalar names are omitted. Use the default `text-policy` entry point when you need any of those surfaces, or build `text-policy-ffi` directly with the Cargo features you need (`describe`, `experimental` and `scalar-names`).

| Entry point | WebAssembly file | Included |
| --- | --- | --- |
| `text-policy` | `text_policy_ffi.wasm` | Admission, catalogue, experimental tier, names |
| `text-policy/admit` | `text_policy_ffi_admit.wasm` | Admission only (all packs, scalars, emoji, IVD) |

Each also ships as a `_simd` build (`text_policy_ffi_simd.wasm`, `text_policy_ffi_admit_simd.wasm`) that the loader prefers, as above.

With `text-policy/admit`, `tp.wasm.exports.tp_experimental_api(7)` returns `0`, a refusal's `findings` and `descriptions` are `null`, and `inspect`, `review`, `clean`, `transform`, `check`, `admitMany`, `scalarLabels`, `catalogue` and `explain` throw `TextPolicyError` with `STATUS_UNSUPPORTED`.

### C

Compile with `-std=c11 -Iinclude` (the header also compiles as C++17) and link `lib/libtext_policy_ffi.so`, the library to ship ([Dependencies](#dependencies)). The program needs ABI 1.0 and uses experimental tier 7 when the library has it. The package's `example.c` is this program:

<!-- packaged example: c -->
```c
#include "text_policy.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Write exactly `len` bytes the library gave: its texts have no NUL terminator. */
static void put(const uint8_t *bytes, size_t len) {
    if (len > 0) {
        fwrite(bytes, 1, len, stdout);
    }
}

/* Print the builder's reason for its last refused setting, however long: measure, then write. */
static void print_builder_message(const TpPolicyBuilder *builder) {
    size_t len = 0;
    if (tp_policy_builder_message(builder, NULL, 0, &len) != TP_STATUS_BUFFER_TOO_SMALL) {
        return; /* no message */
    }
    uint8_t *message = malloc(len);
    if (message != NULL && tp_policy_builder_message(builder, message, len, &len) == TP_STATUS_OK) {
        fwrite(message, 1, len, stderr);
        fputc('\n', stderr);
    }
    free(message);
}

/* Stop on a refused builder setting, with the reason the builder gives. */
static int set(TpPolicyBuilder *builder, tp_status_t status, const char *call) {
    if (status != TP_STATUS_OK) {
        fprintf(stderr, "%s: %s: ", call, tp_status_name(status));
        print_builder_message(builder);
    }
    return status == TP_STATUS_OK;
}

/* Print an admission's record: measure it, then write it. */
static void print_record(const TpAdmission *admission) {
    size_t len = 0;
    if (tp_admission_json(admission, NULL, 0, &len) != TP_STATUS_BUFFER_TOO_SMALL) {
        return;
    }
    uint8_t *json = malloc(len);
    if (json != NULL && tp_admission_json(admission, json, len, &len) == TP_STATUS_OK) {
        put(json, len);
        putchar('\n');
    }
    free(json);
}

/* Show a refusal: every violation it keeps, located in the input's units, then what to tell the
   person who typed it, from the findings when tier 7 is there and from the catalogue otherwise. */
static void show_refusal(const TpAdmission *admission, const tp_experimental_v7_t *x) {
    tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
    if (tp_admission_refusal_info(admission, &info) != TP_STATUS_OK) {
        puts("refuse");
        return;
    }
    const char *unit = info.offset_unit == TP_OFFSET_UNIT_UTF16 ? "UTF-16 units" : "bytes";
    printf("refuse: %llu violations\n", (unsigned long long)info.total);
    for (size_t i = 0; i < info.kept; i++) {
        tp_violation_t violation = TP_VIOLATION_INIT;
        if (tp_admission_violation(admission, i, &violation) != TP_STATUS_OK) {
            fprintf(stderr, "cannot read violation %zu\n", i);
            return;
        }
        printf("  ");
        put(violation.reason_id, violation.reason_id_len);
        printf(" at %s %llu..%llu\n", unit, (unsigned long long)violation.start, (unsigned long long)violation.end);
        const uint8_t *explanation = NULL, *next_step = NULL;
        size_t explanation_len = 0, next_step_len = 0;
        if (x == NULL && tp_explain(violation.reason_id, violation.reason_id_len, &explanation, &explanation_len,
                                    &next_step, &next_step_len) == TP_STATUS_OK) {
            printf("  tell the person: ");
            put(next_step, next_step_len);
            putchar('\n');
        }
    }
    if (info.total > info.kept) {
        printf("  and %llu more\n", (unsigned long long)(info.total - info.kept));
    }
    size_t findings = 0;
    if (x == NULL || x->admission_finding_count(admission, &findings) != TP_STATUS_OK) {
        return;
    }
    /* Experimental: one finding per place, in words, with the next step for its first reason. */
    for (size_t i = 0; i < findings; i++) {
        uint8_t words[512];
        size_t words_len = 0;
        tp_violation_t reason = TP_VIOLATION_INIT;
        const uint8_t *explanation = NULL, *next_step = NULL;
        size_t explanation_len = 0, next_step_len = 0;
        if (x->admission_finding_describe(admission, i, words, sizeof words, &words_len) == TP_STATUS_OK
            && x->admission_finding_reason(admission, i, 0, &reason) == TP_STATUS_OK
            && tp_explain(reason.reason_id, reason.reason_id_len, &explanation, &explanation_len, &next_step,
                          &next_step_len) == TP_STATUS_OK) {
            printf("  tell the person: the value ");
            put(words, words_len);
            printf(". ");
            put(next_step, next_step_len);
            putchar('\n');
        }
    }
}

int main(void) {
    /* 1. The library must have this header's major version and at least its minor version. */
    if (!tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR)) {
        fprintf(stderr, "library ABI %#x, header ABI %#x\n", tp_abi_version(), TP_ABI_VERSION);
        return 1;
    }
    /* 2. Experimental tier 7, or NULL: then this program uses the stable calls alone. */
    const tp_experimental_v7_t *x = tp_experimental_v7();
    const char *edition = "u18.0r1";

    /* 3. Once, when you configure the field: build its policy and store the pinned string. */
    TpPolicyBuilder *builder = NULL;
    if (tp_policy_builder_new(TP_STR(edition), &builder) != TP_STATUS_OK) {
        fprintf(stderr, "this library does not install %s\n", edition);
        return 1;
    }
    TpPolicy *built = NULL;
    if (set(builder, tp_policy_builder_preset(builder, TP_STR("label")), "preset")
        && set(builder, tp_policy_builder_limit(builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 80), "limit")) {
        tp_status_t status = tp_policy_builder_build(builder, &built);
        if (status != TP_STATUS_OK) {
            fprintf(stderr, "no policy: %s\n", tp_status_name(status));
        }
    }
    tp_policy_builder_free(builder);
    if (built == NULL) {
        return 1;
    }
    const uint8_t *pin = NULL;
    size_t pin_len = 0;
    if (tp_policy_string(built, &pin, &pin_len) != TP_STATUS_OK || pin_len < 57) {
        return 1;
    }
    put(pin, 40);
    printf(" ... ");
    put(pin + pin_len - 17, 17);
    putchar('\n');

    /* For each value: parse the stored pin, with its words on failure, then admit. */
    TpPolicy *policy = NULL;
    tp_policy_error_t error = TP_POLICY_ERROR_INIT;
    uint8_t words[256];
    tp_diagnostic_t diagnostic = TP_DIAGNOSTIC_INIT;
    diagnostic.buf = words;
    diagnostic.cap = sizeof words;
    tp_status_t parsed = tp_policy_parse(pin, pin_len, &policy, &error, &diagnostic);
    tp_policy_free(built);
    if (parsed != TP_STATUS_OK) {
        fprintf(stderr, "the stored pin is %s: ",
                tp_policy_error_is_unavailable(error.kind) ? "unavailable here" : "invalid");
        if (diagnostic.status == TP_STATUS_OK) {
            fwrite(words, 1, diagnostic.len, stderr);
        }
        fputc('\n', stderr);
        return 1;
    }
    tp_options_t options = TP_OPTIONS_INIT; /* sized from the longest value the field takes */
    if (tp_policy_options_for_input(policy, 4096, &options) != TP_STATUS_OK) {
        fprintf(stderr, "no caps for this policy\n");
        tp_policy_free(policy);
        return 1;
    }
    const char *values[] = {"  Caf\xc3\xa9 de Paris  ", "Caf\xc3\xa9\xe2\x80\xae"};
    for (size_t i = 0; i < 2; i++) {
        TpAdmission *admission = NULL;
        tp_status_t status = tp_admit_bytes(policy, TP_ENCODING_UTF8, TP_STR(values[i]), &options, 0, &admission);
        /* 4. Store text only on OK with an explicit pass. Anything else is no decision. */
        if (status != TP_STATUS_OK) {
            printf("no decision (%s): withhold the value\n", tp_status_name(status));
        } else if (tp_admission_outcome(admission) == TP_OUTCOME_PASS) {
            const uint8_t *text = NULL;
            size_t text_len = 0;
            if (tp_admission_accepted_utf8(admission, &text, &text_len) == TP_STATUS_OK) {
                printf("accept \"");
                put(text, text_len);
                printf("\"\n");
            }
        } else if (tp_admission_outcome(admission) == TP_OUTCOME_REFUSE) {
            /* 5. Every kept violation, with checked calls and its units. */
            show_refusal(admission, x);
            print_record(admission);
        } else {
            printf("no decision (an outcome this program does not know): withhold the value\n");
        }
        /* 6. Free each handle once; NULL is a no-op. */
        tp_admission_free(admission);
    }
    tp_policy_free(policy);

    /* Inspection is experimental: check its result format before reading a result. */
    const char *format = "inspection-experimental-3";
    const uint8_t *tag = NULL;
    size_t tag_len = 0;
    if (x == NULL || x->inspection_format(&tag, &tag_len) != TP_STATUS_OK || tag_len != strlen(format)
        || memcmp(tag, format, tag_len) != 0) {
        printf("no inspection: this library has no experimental tier 7 with %s\n", format);
        return 0;
    }
    tp_inspection_request_t request = {0};
    request.scalars = 3;
    TpInspection *inspection = NULL;
    tp_status_t status = x->inspect_bytes(TP_STR(edition), TP_ENCODING_UTF8, TP_STR("Caf\xc3\xa9 \xd0\xb0"), &request,
                                          &options, &inspection);
    printf("inspection %s, outcome %u\n", tp_status_name(status), x->inspection_outcome(inspection));
    x->inspection_free(inspection);
    return 0;
}
```

```text
tp1:u18.0r1:any:apostrophe-variants@1=re ... :422f96dd5f289620
accept "Café de Paris"
refuse: 2 violations
  bidi-controls@1 at bytes 5..8
  invisibles@1 at bytes 5..8
  tell the person: the value contains a direction control (U+202E RIGHT-TO-LEFT OVERRIDE). Remove the direction control: in code it can make the code read differently from how it runs, and right-to-left text displays correctly without it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.
{"at":{"stage":"candidate"},"counts":[{"count":1,"subject":{"kind":"rule","rule":"bidi-controls@1"}},{"count":1,"subject":{"kind":"rule","rule":"invisibles@1"}}],"ingress":{"consumed_signature":null,"encoding":"utf-8","offset_unit":"bytes"},"violations":{"items":[{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"bidi-controls@1"}},{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"invisibles@1"}}],"total":2,"truncated":false}}
inspection TP_STATUS_OK, outcome 1
```

A later 1.x library may replace or drop tier 7. The same program, unchanged, then gets `NULL` from `tp_experimental_v7()` and still admits and refuses, telling the person what to do from the catalogue:

<!-- packaged example output without tier 7: c -->
```text
tp1:u18.0r1:any:apostrophe-variants@1=re ... :422f96dd5f289620
accept "Café de Paris"
refuse: 2 violations
  bidi-controls@1 at bytes 5..8
  tell the person: Remove the direction control: in code it can make the code read differently from how it runs, and right-to-left text displays correctly without it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.
  invisibles@1 at bytes 5..8
  tell the person: Remove the invisible character; if it is inside a word, retyping the word removes it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it.
{"at":{"stage":"candidate"},"counts":[{"count":1,"subject":{"kind":"rule","rule":"bidi-controls@1"}},{"count":1,"subject":{"kind":"rule","rule":"invisibles@1"}}],"ingress":{"consumed_signature":null,"encoding":"utf-8","offset_unit":"bytes"},"violations":{"items":[{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"bidi-controls@1"}},{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"invisibles@1"}}],"total":2,"truncated":false}}
no inspection: this library has no experimental tier 7 with inspection-experimental-3
```

The refused value is located at UTF-8 bytes 5 to 8 in C and at index 4 in Python and JavaScript, because each binding counts in its own string's units, which `offset_unit` names ([Where ranges point](#where-ranges-point)). The program follows the safe path in full:

1. Check stable compatibility before any other call.
2. Get tier 7 or `NULL`. Never call an experimental function any other way, and never treat its absence as a pass.
3. Build the policy, and read every text the library writes all or nothing: measure with `NULL` and 0, then write, and print exactly the length given. A parse diagnostic goes into a `tp_diagnostic_t` and never changes the call's status.
4. Store text only for `TP_STATUS_OK` with `TP_OUTCOME_PASS`. A refusal is `TP_OUTCOME_REFUSE`; any other status or outcome is no decision.
5. Read a refusal's `kept` violations from `tp_admission_refusal_info()`, checking each call, and say when `total` is larger.
6. Free each handle once.

`TP_STR(s)` from the header passes a NUL-terminated string as the pointer and length every call takes. Every stable struct you pass starts from its `_INIT` macro, which sets its size ([What stays fixed](#what-stays-fixed)).

## Make a policy

A policy is an edition, a repertoire, each rule's action, length limits and byte-order-mark handling. Start from a preset, `label` for names and titles, `prose` for free text or `source` for source code and data files, and set each rule you change to `reject`, `repair` or `permit` with `actions` in Python and JavaScript, or `tp_policy_builder_action` in C. A CommonMark body, for example, permits `line-end-whitespace`: `actions={"line-end-whitespace": "permit"}` in Python, `actions: { "line-end-whitespace": "permit" }` in JavaScript. Allow `any` character, the default, or one or more packs: `latin-text`, `greek-text`, `cyrillic-text` and `east-asian-text`. Bound lengths in `bytes`, `scalars`, `utf16` units or `graphemes` with `limits`, in the unit the receiving field counts: [Choose a count](../text-policy/docs/design.md#choose-a-count) gives it for each database column type and language, such as `scalars` for PostgreSQL `varchar(n)` and `utf16` for HTML `maxlength`. `bom=strip` removes an exact initial signature of a byte encoding. Each binding's reference below gives every parameter. [Field profiles and rules](../text-policy/docs/policies.md) · [Python reference](#python-reference) · [JavaScript reference](#javascript-reference)

No preset or pack is an account-name check. Check a username's exact grammar, length and uniqueness in your own code: [Account names and identifiers](../text-policy/docs/policies.md#account-names-and-identifiers) shows it for an ASCII name and lists what an international identifier needs besides.

Parsing reads only the pinned string, with its edition and checksum, and refuses every other spelling, including a short form such as `label:any`. A refusal returns `POLICY_ERROR` with the kind of defect and its byte range: `tp_policy_error_t` in C, `TextPolicyError.kind` and `.span` in the bindings. The kind says whether the pin is unavailable in this build or invalid ([below](#tell-unavailable-from-invalid)); `tp_editions_json()` (`tp.editions()` in both bindings) lists the installed editions. Two policies are equal when their pinned strings are equal: Python's `==` and `hash()` compare them, and so does JavaScript's `policy.equals(other)`. [Policy string specification](../text-policy/spec/policy-string-1.md)

Name the edition yourself, as the examples' `EDITION` constant does, and change it deliberately. `editions()[-1]` is the newest edition only until the library is upgraded, so pins built from it move to a new edition without anyone deciding to.

### Tell the user instead of repairing

A preset repairs some characters, and the accepted text then simply lacks them or has a replacement: `label` deletes a zero width space, a soft hyphen or a word joiner, and turns a no-break or thin space into a space. To refuse hidden characters a preset would silently delete while keeping substituting and `White_Space`-trimming repairs (such as normalizing thin spaces in section numbers or CRLF line endings), pass `refuse_hidden_deletions=True` (`refuseHiddenDeletions: true` in JavaScript, `tp_policy_builder_refuse_hidden_deletions()` in C, `.refuse_hidden_deletions()` in Rust, `--refuse-hidden-deletions` in the CLI), which turns repairing rules that delete default-ignorable or format (`Cf`) characters (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`) into `reject` before `actions` runs:

```python
policy = tp.Policy.build(edition=EDITION, preset="label", refuse_hidden_deletions=True)
```

For `label` this turns `paste-debris`, `soft-hyphens` and `word-joiners` into `reject`, while leaving `apostrophe-variants`, `controls-except-lf`, `cr`, `hyphen-variants`, `ideographic-space`, `latin-ligatures`, `non-nfc`, `outer-whitespace`, `repeated-spaces` and `space-variants` repairing. For `prose` it turns `paste-debris` into `reject`, while leaving `cr`, `line-end-whitespace` and `non-nfc` repairing. `"Jo\u200bhn"` is then refused, by `invisibles` and `paste-debris` at `[2, 3]`, and `"hand\u00adbook"` by `soft-hyphens` at `[4, 5]`, instead of accepted without them; meanwhile `"12\u2009b\u00a7"` is still normalized to `"12 b\u00a7"` and `"a\u00a0b"` to `"a b"`. `label` refuses a direction mark such as `"a\u200fb"` already, by `direction-marks` at `[1, 2]`. You can override a single rule back after `refuse_hidden_deletions=True` by passing `actions={"soft-hyphens": "repair"}`. The resulting `tp1:` string spells out every action explicitly; store that pinned `tp1:` string, not a preset name, to freeze a policy across releases.

To show what a policy that keeps repairing changed, clean the value with an empty recipe, `policy.clean(f"tx-experimental-1:{EDITION}:", value, options)`: the result's `changes` give each change with the text it removed, its replacement, and its range in the value you passed and in the accepted text ([Clean text before admission](#clean-text-before-admission)). A pass's `repairs` is the proof record, not an edit list: its `before` ranges count UTF-8 bytes of intermediate texts you never hold. When a change's removed text and replacement look alike, as a composed `"\u00e9"` and `"e\u0301"` do, show their characters with `tp.scalar_labels(EDITION, text)` (`tp.scalarLabels` in JavaScript, `x->scalar_name()` in C): `['U+0065 LATIN SMALL LETTER E', 'U+0301 COMBINING ACUTE ACCENT']` and `['U+00E9 LATIN SMALL LETTER E WITH ACUTE']`.

### Check a value in one call

For a form, `policy.check(value, options)` gives in one call what a form shows: whether the policy accepted the value, the accepted text to store, each finding of a refusal with its words, next step, reason ID and place, the checks a refusal never reached, and what a pass changed. It gives what `admit`, the refusal's `descriptions` and `clean` with an empty recipe give one at a time, and each message's words add where the character is, from the input it holds in the same call; the sections below describe its parts. A message is one finding, except that a value breaking two length limits gets one message for each limit, as the findings list them, so shortening the text to the first limit never meets the second as a surprise. It is experimental.

```python
policy = tp.Policy.build(edition=EDITION, preset="label", limits={"graphemes": {"min": 3, "max": 20}})
options = policy.options_for_text(40)
for value in ["  Al\u00a0Smith ", "Al\u202eice"]:
    checked = policy.check(value, options)
    if checked.accepted:
        print("store", repr(checked.text), [change["rules"] for change in checked.changes])
    for message in checked.messages:
        print(f"Your name {message['text']}. {message['next_step']}", message["id"], message["span"])
    if "limits" in checked.checks_not_run:
        print("The length was not checked yet.")
```

```text
store 'Al Smith' [['outer-whitespace'], ['space-variants'], ['outer-whitespace']]
Your name contains a direction control (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al'. Remove the direction control: in code it can make the code read differently from how it runs, and right-to-left text displays correctly without it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it. bidi-controls [2, 3]
The length was not checked yet.
```

Python returns `tp.Checked(accepted, text, messages, checks_not_run, changes, ingress)`, and JavaScript's `policy.check(value, options)` the object `{ accepted, text, messages, checks_not_run, changes, ingress }`, where `ingress` names the units the spans count in. `text` is `None` or `null` for a refusal; `messages`, each `{ id, next_step, span, text }`, and `checks_not_run` are empty for a pass, and `changes` for a refusal. A message's `span` counts the input as `admit` counts it, so it selects the character in a form ([Where ranges point](#where-ranges-point)), and is `None` or `null` for a length limit; key translations by its `id`. In C, the tier-7 members `x->check_bytes()` and `x->check_utf16()` write the same members as JSON, and in Rust `policy.check(input, &options)` returns a `text_policy::check::Checked`.

### Show a refusal to the person who typed it

A refusal's record lists every violation, and one character can be several: a zero width space in a name that rejects `paste-debris` is refused by `invisibles`, by `paste-debris` and by the Latin pack, three violations at one place. To tell a person what to fix, read the refusal's findings, which are experimental: one per location, with the character and its Unicode name, the primary reason first and the others after it, located in the units of the string you passed. Each finding comes in words too, in `descriptions`, which completes a sentence whose subject is your field from what the refusal kept, and each reason's `id` is a catalogue ID that `explain` turns into what to do. For words that also quote the text before the character, check the value in one call ([Check a value in one call](#check-a-value-in-one-call)):

```python
policy = tp.Policy.build(
    edition=EDITION, preset="label", repertoire=["latin-text"],
    actions={"paste-debris": "reject"}, limits={"graphemes": {"min": 3, "max": 20}},
)
refused = policy.admit("Al\u200bice", policy.options_for_text(40))
for finding, words in zip(refused.findings["items"], refused.descriptions):
    _, next_step = tp.explain(finding["reasons"][0]["id"])
    print(f"Your name {words}. {next_step}", finding["location"]["span"])
if "limits" in refused.findings["checks_not_run"]:
    print("The length was not checked yet.")
```

```text
Your name contains an invisible character (U+200B ZERO WIDTH SPACE). Remove the invisible character; if it is inside a word, retyping the word removes it. If it is meant in code or data, write it as an escape of its code point, or name it, so readers see it. [2, 3]
The length was not checked yet.
```

- **The words.** A description is the catalogue's `found` phrase for the primary reason, the character's code point and name when the finding has one, and a length limit's numbers, as in "is shorter than this field requires (2 graphemes, at least 3)". It comes from the refusal alone, so a stored refusal describes itself correctly long after its input is gone. A check's message adds where the character is: the text before it on its line, at most 12 graphemes and 64 scalars cut between graphemes so no letter, emoji or flag is split, with the line number after the first line, or `at the start`; and for a word that mixes writing systems, its odd letter. Every character of the quoted text that a reader could not see or that could change the display appears as `<U+XXXX>`: controls, spaces other than U+0020, direction and format characters, joiners and every variation selector (also inside an emoji sequence), tag characters, private-use, noncharacter and unassigned code points. A hidden message spelled in variation selectors or tags never survives in a message, and every binding gets the same words because the library writes them.
- **What was not checked.** Admission stops at the first stage that fails, so a refusal at the candidate check says nothing about length: `checks_not_run` lists the checks of the policy it never reached, among `repairs`, `rules`, `normalization` and `limits`, and only checks the policy has ([The findings record](#the-findings-record)). Say they are unchecked; never imply the text meets them. To check them anyway, admit the value again once the person has fixed it.
- **A repair that would change the letters around it.** When removing a character would join or split the letters beside it, as a zero width space between `e` and a combining accent would, the policy refuses instead of guessing. The finding's `edited` names that character and its location, and `location` covers the neighbors it affects.
- **Words that stay yours.** The catalogue's English, the descriptions' included, can change in any release, so store and compare its IDs, never its sentences, and key your own translations by them: a rule ID such as `bidi-controls`, and for every other reason `kind:member` as the record spells it, such as `limit:max`, `repertoire:unsupported_spelling` or `invalid_encoding:invalid_utf8`. Each catalogue entry has a `noun`, such as "an invisible character", and a `found` phrase, such as "contains an invisible character", to build your own sentence from; fill in the numbers from the record, as "81 UTF-16 units; maximum 80". `catalogue()` gives the whole catalogue: the installed editions, the presets with their rules and `bom` handling (`"text"` or `"strip"`), the packs, the rules with whether each can repair, the units, the checks and every explanation.

In C the findings are members of the tier-7 table `x = tp_experimental_v7()`: `x->admission_finding_count()` says how many there are, `x->admission_finding()` and `x->admission_finding_reason()` read them without JSON, `x->admission_finding_name()` writes a finding's name, or returns `UNSUPPORTED` for a malformed input's or a length limit's finding, which has none, `x->admission_finding_describe()` its words, and `x->admission_checks_not_run()` gives the checks as `TP_CHECK_` bits. Without tier 7, `tp_admission_refusal_info()` and `tp_admission_violation()` give every kept violation, `tp_violation_t.reason_id` is each one's catalogue ID, its `unit`, `bound` and `actual` give a limit's numbers, and `tp_explain()` borrows the sentences. JavaScript has `result.findings`, `result.descriptions` and `tp.explain(id)`, which returns `{ explanation, nextStep }`. [The findings record](#the-findings-record) · [Explain a refusal in Rust](../text-policy/docs/design.md#tell-the-person-what-to-do)

### Read a policy back and move it to another edition

A parsed policy gives back its settings in the form the builder takes: `policy.settings` in Python, `policy.settings()` in JavaScript and `tp_policy_settings_json()` in C, with `edition`, `repertoire`, `actions` (the rules that reject or repair), `limits` (the units with a bound) and `bom`. Building those settings again gives the same pin.

To move a stored pin to another installed edition, call `policy.with_edition(edition)` in Python, `policy.withEdition(edition)` in JavaScript or `tp_policy_with_edition()` in C. It builds the same settings under the edition you name and returns a new policy with a new pin; it never picks an edition for you. Another edition's Unicode data can change decisions, so admit the values you have stored under the new policy before you store its pin. [Migration](../text-policy/spec/edition-manifest-1.md#migration)

## Publish only on a decision

Every C call that can fail returns a `uint32_t` status. The bindings retry `BUFFER_TOO_SMALL` themselves, and for every other status but `OK` they raise or throw `TextPolicyError` with the status in its `status`.

- **`OK` from `tp_admit_*`**
  - **Meaning.** A decision: `TP_OUTCOME_PASS` with the accepted text, or `TP_OUTCOME_REFUSE`
  - **Publish.** The accepted text of a pass; nothing for a refusal
- **`INPUT_TOO_LARGE`**
  - **Meaning.** The input is longer than the input cap and was not read
  - **Publish.** Nothing; say it is too large to check, with the maximum ([Size the caps](#size-the-caps))
- **`OUTPUT_CAPACITY`, `STORAGE_CAPACITY`**
  - **Meaning.** A text the call produced was longer than the output cap, or the call needed more working storage than its cap; how much more may be unknown
  - **Publish.** Nothing
- **`ALLOCATION_FAILED`, `INTERNAL_ERROR`**
  - **Meaning.** The call stopped; a larger cap is no remedy for a failed allocation
  - **Publish.** Nothing
- **`INVALID_ARGUMENT`**
  - **Meaning.** A null or misaligned pointer, an unknown constant, a value out of range, or a struct whose `size` is below its first published size
  - **Publish.** Nothing; fix the call
- **`UNSUPPORTED`**
  - **Meaning.** What the library cannot do or does not have: an edition this build does not install or a rule, pack or preset ID it does not know; a recipe operation that needs Unicode data the build lacks; native UTF-16 passed to `*_bytes`; an ID `tp_explain()` does not know; a nonzero struct member this library does not know; and what a result lacks: accepted text of a refusal, refusal information, violations and findings of a pass, and the name of a finding that has none. In Python and JavaScript also an experimental call the library's tier does not provide; in C the tier's table is then `NULL`
  - **Publish.** Nothing
- **`POLICY_ERROR`**
  - **Meaning.** A refused policy string, with its kind; a builder setting that makes no policy, including a definition the build's features leave out; or a cleaning recipe that does not parse
  - **Publish.** No policy was made, or nothing was cleaned
- **`BUFFER_TOO_SMALL`**
  - **Meaning.** A text writer's buffer is too small: it is unchanged, and `*out_len` holds the size needed
  - **Publish.** Retry with that size

Never retry a capacity failure with caps that grow by themselves: size the caps from what the application accepts ([Size the caps](#size-the-caps)). A malformed input is a decision, not an error: admission refuses it at `ingress` with an `invalid_encoding` violation, and inspection returns `TP_INSPECTION_INVALID_ENCODING`. A cap that is too small never changes a decision: all caps under which a call completes give the same result. [Failures and deadlines](../text-policy/docs/guarantees.md#failures-and-deadlines)

### Tell unavailable from invalid

A refused policy string always returns `POLICY_ERROR`, never `UNSUPPORTED`, and one test says which of two things happened. Unavailable means the pin names a later format version, or an edition or definition this build does not have: keep the pin and change the build or migrate the pin. Otherwise the string is invalid: restore it from a good copy, or build the policy again. [Unavailable or invalid](../text-policy/spec/policy-string-1.md#unavailable-or-invalid)

| Binding | The pin is unavailable when | The edition it names |
| --- | --- | --- |
| C | `tp_policy_error_is_unavailable(error.kind)` returns 1 | Bytes `error.edition_start` to `error.edition_end` of the pin |
| Python | `error.is_unavailable()` | `error.requested_edition`, with `error.installed_editions` |
| JavaScript | `error.isUnavailable()` | `error.requestedEdition`, with `error.installedEditions` |

The kind says more where the reader has evidence. `FEATURE_DISABLED` means the build knows the edition or definition but was compiled without it, so a build with the named feature reads the pin. `UNSUPPORTED_EDITION` and `UNKNOWN_ID` mean the build has never heard of an ID in an intact pin, such as one a later release defines: keep the pin and change the build. The reader checks the checksum before the edition and the IDs, so a mistyped or edited pin, such as `cr@2` typed for `cr` or a wrong digit in the edition, gives `CHECKSUM_MISMATCH` and is invalid. The edition the pin names is known from the reader's edition step on: for every kind but `INVALID_SYNTAX`, `UNSUPPORTED_VERSION` and `CHECKSUM_MISMATCH`.

**Test it before an upgrade.** One edition ships, so no packaged build can read a stored pin under a newer edition, and the packages hold no second one. You can still exercise your code's handling of an unavailable pin offline, with the specification's unavailable-pin vectors: `tp1:u19.0r1:any:82327488fa0410cb` names an edition this build lacks and gives `UNSUPPORTED_EDITION`, and `tp1:u18.0r1:any:emoji@2=reject:791427b827b55f66` names a rule ID this build lacks and gives `UNKNOWN_ID`; both are unavailable, as a pin from a later release would be. They show what your code receives and that it keeps the pin; they are not a real newer edition. The repository's edition matrix, which builds a test-only second edition and loads old pins into it, needs a checkout and runs only in the full gate. [The vectors](../text-policy/spec/policy-string-1.md#unavailable-or-invalid) · [Editions over time](../text-policy/docs/guarantees.md#editions-over-time)

## What stays fixed

Admission is a stable ABI with a major and a minor version, now 1.0; findings, inspection, review, cleaning, the one-call check, scalar names and batch admission are experimental tier 7, which a release can replace.

- **Admission, stable.** Policies, builders, editions, caps, the catalogue calls, admission and its record. A minor release only adds: functions, constants, members at the end of a struct, and record members, which a reader ignores when it does not know them. Removing or changing anything is a new major version, with a new library name. Before any other call, check `tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR)`: the library must have the same major version and a minor version at least the one you need, the header's. The bindings check it when they load the library and raise or throw `UNSUPPORTED`.
- **Experimental tier 7.** A refusal's findings, with their names, descriptions and the checks left unrun; inspection, with its own result format; review; transforms and cleaning, with the recipe's text form; the one-call check; scalar names; and batch admission. A native library exports none of these: a C program gets them from the stable `tp_experimental_v7()`, a typed table of functions with exact layouts, or `NULL` when the library has no tier 7. A later release may replace the tier with another table or drop it, and a program built for tier 7 still starts and keeps stable admission, because it imports only stable functions. Inspection results also carry a format tag, `inspection-experimental-3`, in `format`: compare `x->inspection_format()` with the tag you read. Without the tier, show refusals from the stable violations, and report review or cleaning as unavailable rather than skip them. The bindings do the same: inspection, review, cleaning, the check, scalar names and batch admission raise or throw `UNSUPPORTED` without calling the library, a refusal's `findings` and `descriptions` are `None` or `null`, and admission keeps working.

**Growable structs.** Every stable struct you pass in or out starts with `uint32_t size`, which its `_INIT` macro sets to `sizeof` the struct your header declares: `TP_OPTIONS_INIT`, `TP_POLICY_ERROR_INIT`, `TP_VIOLATION_INIT`, `TP_DIAGNOSTIC_INIT` and `TP_REFUSAL_INFO_INIT`. The library reads and writes only the members within that size, so a program built against 1.0 keeps working with a 1.2 library whose structs have grown. A struct the library reads, `tp_options_t`, gives a member your size leaves out its default, and refuses a nonzero member past what the library knows with `UNSUPPORTED`, because it cannot honor it; a struct the library writes keeps your values past what it knows. A size below the struct's first published size, its size in 1.0, such as a zeroed struct, is `INVALID_ARGUMENT`. Structs have the target's natural C layout: use `sizeof` and `offsetof`, never a packed copy, and store nothing in their padding. The experimental `tp_finding_t`, inspection request and `tp_input_t` have no `size`: their layout is exact for the tier, and their initializers only set defaults.

**Open constants.** A later minor version can add a status, an outcome, a policy error kind, a stage, a reason kind, a location kind, an encoding, an offset unit, a length unit or a check. Treat a status you do not know as a failure with no result, and an outcome you do not know as no decision; a policy error kind as invalid unless `tp_policy_error_is_unavailable()` says otherwise; a reason or location kind as part of the refusal, showing its range and its `reason_id` as given; an encoding or offset unit in `tp_refusal_info_t` as an input form you cannot convert, showing ranges as given; a limit's unit by the name the record's JSON gives it; and a `TP_CHECK_` bit as a check still unrun. A constant you pass that the library does not know, such as a later version's encoding, is `INVALID_ARGUMENT`. A pinned policy string's record never changes, so a value its reader does not know, such as a rule ID, a reason, a cause, a match kind, a class or a tag, can come only from a policy string that names an edition or definition newer than the reader. The outcome and the accepted text are still valid; only the explanation is unknown.

**Library names.** The packaged shared library's name carries its major version, so two majors can be installed side by side and a program never loads one it was not built for. On Linux the package's library is `libtext_policy_ffi.so.1`, its SONAME, and `libtext_policy_ffi.so` links to it for the linker. The version check protects struct members, so a program built for 1.0 runs on a later 1.x library; it cannot protect functions. A program that calls a function added in 1.N needs a library of at least 1.N to load at all: the dynamic loader refuses a library without the function before `main` runs, so the check never gets to say why. State the minor version your program needs beside its other dependencies. A library from a plain `cargo build` has no SONAME: a program linked against it loads it as `libtext_policy_ffi.so`, whatever its major version, so ship the package. On macOS it will be `libtext_policy_ffi.1.dylib` with that install name, and on Windows `text_policy_ffi-1.dll` with an import library of the same name; neither is built or tested yet.

**Threads.** A `TpPolicy` is immutable: share one between threads and call with it concurrently, and free it once every call using it, and every use of its pinned string, has finished. Every call that takes no handle, stable or experimental, can run on any thread at once with its own output buffers, and the strings and the table the library lends are immutable until it is unloaded. A builder, an admission, an inspection, a review and a cleaning belong to one thread at a time, readers included: use your own lock, or hand one to another thread between calls. A text borrowed from a handle, and the admission a cleaning lends, follow their handle's rule; never free that admission. A free never runs while another call uses the handle or a view borrowed from it, and `const` in a declaration promises nothing about threads. [`one_policy_serves_many_threads_at_once` in ffi_abi.rs](tests/ffi_abi.rs)

Four identities answer four questions, and none stands in for another: the ABI version and the experimental table say how to make a call, the inspection format how to read an inspection, the edition which Unicode data applies, and the pinned policy what admission does. The committed lists of exported functions and table members, of every declaration's types and values, and of struct layouts, checked by `scripts/gate.sh`, hold the ABI to these rules, and C programs built and run against the library and against stand-ins for later releases hold the contract. [abi/](abi) · [check_c.py](tests/check_c.py)

### Dependencies

Ship the shared library, `libtext_policy_ffi.so.1`, with your program. The package's copy is built for Linux on x86_64 or arm64 against glibc 2.17, as the manylinux2014 Python wheel's is, so it loads on RHEL 7 and 8, Amazon Linux 2, Ubuntu 18.04 and newer, and Debian 10 and newer. It needs only `libc.so.6`, `libpthread.so.0`, `libdl.so.2` and the dynamic loader, all part of glibc, and exports only `tp_` functions. The Python wheel bundles the same library.

There is no static library: it would carry the Rust runtime's global symbols, which collide with another Rust library's and can replace the program's own math functions.

The release workflow also builds the library for the other wheels: musl Linux (Alpine 3.13 and newer), macOS 10.12 and newer on Intel and 11 and newer on Apple silicon, and Windows 10 and newer on x64, where the C runtime is linked in. No C package holds those yet.

## Size the caps

`tp_options_t` caps one call in bytes: the input, the output and the working storage. Size it once from the longest input the field takes, never from the value at hand. From the policy, take `policy.options_for_text(n)` in Python, for a `str` of at most `n` code points, the `len()` a form limit counts, or `policy.optionsForText(n)` in JavaScript, for a string of at most `n` UTF-16 code units, the `length` and `maxlength` count; for bytes, `policy.options_for_input(bytes)`, `policy.optionsForInput(bytes)` or `tp_policy_options_for_input()`. A policy that repairs nothing gets a smaller output cap, one and a half times the input cap rounded down (1001 bytes give 1501); otherwise these are `tp_options_for_max_input(M)` (`Options.for_max_input`, `Options.forMaxInput`). The [cap table](../text-policy/docs/guarantees.md#enforced-limits) gives what each cap bounds, its default and the status when it is too small; a UTF-16 code unit, of a JavaScript string or a Python `str` too, counts two input-cap bytes.

An input over the cap is not read, and no length violation is invented for it, since the policy never measured the text. The error says what to tell the person: "too large to check, maximum 1,000 characters". In Python and JavaScript a cap error carries `resource` (`input`, `output` or `storage`), `limit`, the configured maximum, `actual`, the size needed, exact when `actual_exact` (`actualExact`) and otherwise a lower bound, and `unit`: `code_points` or `utf16_units` for options sized from text, `bytes` otherwise. In C the status names the resource and the `tp_options_t` member is the maximum: for `INPUT_TOO_LARGE` the input you hold, in bytes and two per UTF-16 code unit, is the exact size; for `OUTPUT_CAPACITY` and `STORAGE_CAPACITY` the size needed may be unknown, and the cap plus one is a lower bound. The bindings report the same: their `actual` for output and storage is that lower bound, with `actual_exact` false. A length limit the text breaks is a refusal, measured on the accepted text.

```python
try:
    policy.admit(comment, policy.options_for_text(4000))
except tp.TextPolicyError as error:
    if error.resource == "input":
        print(f"Too long to check: {error.actual} characters, maximum {error.limit}.")
```

The bindings check the input cap before they copy the input. A `tp_options_t` with zero caps refuses every non-empty input. WebAssembly memory never shrinks, so a JavaScript host keeps the memory its largest call needed.

## Where ranges point

Every range is half-open, from `start` up to but not including `end`, written in JSON as the pair `[start, end]`, in the units of the text it points into, as the caller holds it: input locations (violations, repair sources, a consumed signature, inspection locations, a change's `original`) in the input as passed, a repair's `surviving` in the accepted text and a change's `output` in the result as returned, and a cleaning's admission in its proposed text as returned. Only a repair's `before` and the ranges of a transform history always count UTF-8 bytes, of texts the caller never holds. Every admission record, a pass's and a refusal's, names the input's form in `ingress`: its `encoding` and the `offset_unit` its input ranges count in, so a stored record reads alone. So do the findings, check, inspection, review and cleaning records, a malformed input's included. The units are:

- **C:** bytes of a byte input, any consumed byte-order mark included, and UTF-16 code units of `tp_*_utf16`; `surviving`, a change's `output` and a cleaning's admission in UTF-8 bytes of the text they point into. `tp_refusal_info_t` gives the unit, `offset_unit`, and the consumed mark's length in it, `signature_len`, without JSON; native code units never have a consumed mark, since a leading U+FEFF in them is text.
- **Python:** code points of a `str`, the indices `value[start:end]` takes (`offset_unit` is `code_points`), and bytes of `bytes` (code units for `"utf-16"`); `surviving`, a change's `output` and a cleaning's admission in code points of the `str` they point into.
- **JavaScript:** UTF-16 code units of a string, the indices `value.slice(start, end)` takes, and bytes of a `Uint8Array` or `ArrayBuffer` (code units for `"utf-16"`); `surviving`, a change's `output` and a cleaning's admission in code units of the string they point into.

A browser counts UTF-16 code units, as `textarea.setSelectionRange(start, end)` does, so a Python server that highlights a refused character in a form converts each code-point range of the submitted `str` with `tp.utf16_range(value, start, end)`. For `"e\u0301\U0001F600x\u200b!"` the zero width space is at `[4, 5]` in Python and `tp.utf16_range` gives `(5, 6)`, the range JavaScript reports for the same string.

A C server converts a byte range of UTF-8 input to the code units of the same text as the page holds it, without a signature: count the scalars from byte `signature_len` up to `start`, one unit for each up to U+FFFF and two for each above, and likewise up to `end`. With no signature, `signature_len` is 0. Two kinds of range need more:

- **A malformed input.** An `invalid_encoding` violation covers the first malformed bytes, which have no UTF-16 equivalent. Convert its `start`, before which the input is valid, and highlight one unit there: a page that decodes the bytes with `TextDecoder` puts one U+FFFD in their place, since it replaces the same maximal subpart the range covers.
- **A disjoint location.** `tp_violation_t` gives a `TP_LOCATION_DISJOINT` violation's covering range, which includes the text between its spans. The separate spans are only in the record's JSON, as `location.spans`.

A browser submits a form's line breaks as CRLF, though the textarea's `value` holds LF, so a range computed for the posted value lies one unit further on for each line break before it. Replace each CRLF with LF before you admit a posted value, as `value.replace("\r\n", "\n")`, and store and highlight that text.

The input encodings take the names a pass's `ingress.encoding` reports: `"utf-8"`, `"utf-16le"`, `"utf-16be"`, and `"utf-16"` for native-endian code units with no byte-order detection. A limit's unit `utf16` and the count `utf16_units` count the same UTF-16 code units: `utf16` is the unit's name in a policy string and its limits, and `utf16_units` is a length in a record, beside `bytes`, `scalars` and `graphemes`.

[Coordinate units](../text-policy/spec/core-1.md#coordinate-units)

## The admission record

`tp_admission_json()` writes record JSON, the header's name for JSON in the order and number form of RFC 8785: sorted keys, no whitespace, integers only. Strings are UTF-8, except that every character of the output-safety set that comes from the input (controls, spaces other than U+0020, direction and format characters, joiners, variation selectors, tags, private-use, noncharacter and unassigned code points) is written as a lowercase `\uXXXX` escape, so printing a record never sends a raw control or direction character to a terminal; a parser reads the same text either way. Every other record the library writes, such as `x->check_bytes()`'s, does the same; [the specification](../text-policy/spec/core-1.md#refusals) defines it.

The bindings return typed equivalents: Python returns `Accepted(text, counts, ingress, repairs)` or `Refused(at, counts, ingress, violations, diagnostic, findings, descriptions)` (with `findings` and `descriptions` set to `None` when experimental tier 7 is absent); JavaScript returns one object with `outcome`, plus `text` for a pass.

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

- `rule`: the repaired rule, such as `cr`. Its impact is in core-1's [repair priority list](../text-policy/spec/core-1.md#repair-priority).
- `before`: the replaced range, in UTF-8 bytes of that pass's input: the decoded input for the first pass, the previous pass's output after that. Never empty.
- `replacement`: the text that replaced it; empty for a deletion.
- `source`: where `before` came from in the input, a location (below) of kind `exact`, `disjoint` or `covering`.
- `surviving`: where the replacement's bytes that survive later passes lie in the accepted text, when they form one nonempty range; otherwise null, as for every deletion. Null does not mean that nothing survived: the survivors can be split.

To replay the ledger, take consecutive records with the same `rule` as one pass: apply them to that pass's input in one sweep, never shifting a `before` range, and feed the result to the next pass. The last result is the accepted text. [Repair replay](../text-policy/spec/core-1.md#repair-replay)

### A refusal

```text
{"at":P, "counts":[{"count":N, "subject":S}, ...], "diagnostic":D, "ingress":I, "violations":{"items":[V, ...], "total":N, "truncated":B}}
```

- **`at`**: The stage that failed: `{"stage":"ingress"}`, `{"stage":"candidate"}`, `{"stage":"output"}`, or `{"rule":"id","stage":"repair"}` for a repair pass. A refusal reports only that stage's violations.
- **`counts`**: The exact number of violations of each subject that has any, in this order: `{"kind":"encoding"}`; each `{"kind":"rule","rule":"id"}` in catalogue order, with `{"kind":"repertoire"}` just before `mixed-script-words`; then each `{"direction":X,"kind":"limit","unit":U}` with `X` `max` or `min`, maxima before minima, each in unit order `bytes`, `scalars`, `utf16`, `graphemes`.
- **`diagnostic`**: Present only when asked for (`keep_refused_text` nonzero in C, `diagnostic=True` in Python, `{ diagnostic: true }` in JavaScript), at a `candidate` or `output` refusal, and when the text fits the output cap: `{"at":P,"text":"..."}`, the value that failed at that stage. Python gives `None` and JavaScript `null` when it is absent. It is evidence for a reviewer, never accepted text: storing it would store what the policy refused.
- **`ingress`**: The input's form, as in a pass: `encoding`, the `offset_unit` every violation's location counts in, and `consumed_signature`. Python adds `ingress` to `Refused`, and JavaScript to the result.
- **`violations`**: The first 64 violations in order. `total` counts all of them, and `truncated` is true when some are left out.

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

- `classes` comes with kind `scalar` and no other, always, empty when the scalar has none of the classes (U+2010 under `hyphen-variants`). It lists them in this order: `Cc`, `Cf`, `White_Space`, `Bidi_Control`, `Join_Control`, `Variation_Selector`, `Default_Ignorable_Code_Point`, `Tag_Payload`, `Language_Tag`, `Cancel_Tag`, `Co`, `Noncharacter_Code_Point`, `Cn`.
- `scalar`, the code point, comes with kinds `scalar`, `styled_compatibility`, `hard_break`, `cr`, `ideographic_space_context`, `outside_repertoire`, `repeated_word_break`, `mark_after_joiner`, `chillu_non_joiner`, `virama_zero_width_space`, `ol_chiki_non_joiner` and `sinhala_vowel_sign_non_joiner`. `name` is then the scalar's Unicode name (a control's Unicode 1.0 name), a label such as `PRIVATE USE` or `UNASSIGNED`, or `U+XXXX` in a build without names. For the other kinds `name` describes the match, such as `CRLF` or `word with incompatible scripts`. `name` is display text that a release may reword: decide on `kind`, `scalar`, `tag` and `classes`.
- `tag` comes only with kind `styled_compatibility`: `<font>`, `<super>`, `<sub>`, `<circle>` or `<square>`, or `<compat>` for a Roman numeral (U+2160 to U+217F) or a parenthesized, bracketed or punctuated letter or digit (U+2474 to U+24B5, U+1F100 to U+1F10A and U+1F110 to U+1F12A).
- `K` is one of `scalar`, `styled_compatibility`, `hard_break`, `cr`, `crlf`, `ideographic_space_context`, `outside_repertoire`, `unsupported_spelling`, `tag_payload`, `emoji`, `non_nfc`, `line_end_whitespace`, `outer_whitespace`, `repeated_spaces`, `invalid_mark_sequence`, `excessive_marks`, `blank_field`, `mixed_script_word`, `repeated_word_break`, `mark_after_joiner`, `virama_joiner_pair`, `chillu_non_joiner`, `virama_zero_width_space`, `ol_chiki_non_joiner` and `sinhala_vowel_sign_non_joiner`.

[Refusals](../text-policy/spec/core-1.md#refusals) · [Match kinds, with the rules that produce each](../text-policy/spec/core-1.md#match-kinds)

### The findings record

A refusal's findings are experimental, built from its record: Python's `Refused.findings` and JavaScript's `result.findings`, or `x->admission_findings_json()` in C.

```text
{"at":P, "checks_not_run":["normalization","limits"], "ingress":I, "items":[F, ...], "total":N, "truncated":B}
```

- `at` is the refusal's stage, `ingress` its input's form, `total` and `truncated` its violations: findings come from the kept violations, so a truncated refusal can have locations no finding shows.
- `checks_not_run` lists the checks of the policy the refusal never reached, in the order admission runs them, and only checks the policy has: `repairs` when a repair pass comes after the stage that failed, `rules` when the policy rejects a rule or allows only packs, `normalization` (NFC and the checks after it) when it repairs `non-nfc`, and `limits` when it bounds a length. A refusal at `output` reaches every check, so its list is empty.
- A finding `F` is `{"edited":E|null, "location":L, "name":"..."|null, "reasons":[{"id":"...","reason":R}, ...], "scalar":N|null}`, one per location, in the order of the violations. `reasons` lists the primary reason, the first in catalogue order, then the others at the same location, each with its catalogue ID. `scalar` is the first character any of its reasons matched, whatever the primary reason: a lone U+2800 refused first by `blank` and also by `blank-substitutes` is named BRAILLE PATTERN BLANK; with none, the character a repair conflict's repair would edit. `name` is that character's Unicode name; only when there is no such character does `name` say what the primary reason matched, such as `word with incompatible scripts`, with `scalar` null. For a repair that would change how the characters around it combine, `edited` is `{"location":L, "name":"...", "scalar":N}`, the character the repair would remove or replace, and `location` covers the neighbors.

## The inspection record

An inspection counts what a text contains under one edition, with no policy and no repairs. It reads the text as given: a leading U+FEFF is text, and `consumed_signature` is always null. The format `inspection-experimental-3` defines everything below. Python returns `Inspection` or `InvalidEncoding` with these members, JavaScript one object with `outcome` added.

### What to count and keep

| C member | Python, JavaScript | Effect |
| --- | --- | --- |
| `every_rule`, `rules`, `rules_len` | `rules`: `None` or `null` (the default) for every rule, a list of IDs, `[]` for none | Which rules' matches are counted. C lists the IDs comma-separated, as `controls,cr`, and refuses a list beside `every_rule`. |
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
- `features`: every counted feature with a nonzero count, in vocabulary order:
  - `prop/gc/Xx` for each `General_Category` value.
  - `prop/White_Space`, `prop/Bidi_Control`, `prop/Join_Control`, `prop/Variation_Selector`, `prop/Default_Ignorable_Code_Point`, `scalar/tag-payload`, `scalar/language-tag`, `scalar/cancel-tag`, and `prop/Noncharacter_Code_Point`.
  - `script/sc/Xxxx` for each `Script` value (Common, Inherited and Unknown included), then `script/scx/Xxxx` for each script in `Script_Extensions` (these can sum to more than the scalar count).
  - `rule/id` for each rule's completed matches, and `repertoire/pack` for what a repertoire of only that pack would refuse.
  - `exempt/invisibles/X` for scalars that `invisibles` passes in context, where `X` is one of `virama-joiner`, `joining-zwnj`, `word-break-zwsp`, `registered-variation`, `emoji-sequence`, `joining-form-zwj`, `jamo-separator`, `reordering-cgj`, `meteg-joiner`, `arabic-ligature-control` or `indic-ligature-control`. Every feature except rules and packs counts scalars.
- `occurrences`: items `{"feature":"id", "location":L, "match":M|null}` for rules, packs and exemptions, by feature in vocabulary order and then by location. `match` is null for an exemption, and `L` is always `exact`.
- `characters`: items `{"classes":[...], "location":L, "name":"...", "scalar":N}` for each scalar with one of the classes a match can name, in text order.
- `scalars`: null unless asked for. Items `{"category":"Ll", "scalar":97, "script_set":N|null, "white_space":false}`, one per distinct scalar of the text, lowest code point first, Common, Inherited and unassigned (`Cn`) scalars included. `category` is the General_Category, `white_space` the White_Space property (U+0009 is `Cc` and white space), and `script_set` the index of the scalar's entry in `scripts`, or null for a scalar that counts under no script. `total` counts the distinct scalars; a scalar missing from a truncated table is unknown, not absent from the text.
- `scripts`: one entry per distinct Script_Extensions value, most scalars first, then by script codes. Each scalar counts once, under its whole value: the Arabic comma counts under the seven scripts that share it. Scalars that are only Common, Inherited or Unknown are not counted; a Common or Inherited scalar with its own Script_Extensions is, such as the combining acute accent under eight scripts.

### A malformed input

```text
{"error":E, "format":"inspection-experimental-3", "ingress":I, "location":{"kind":"exact", "span":[S,E]}}
```

Nothing is counted. `error` and `location` are as in an admission's `invalid_encoding` violation, and `ingress` names the input's encoding and the unit `location` counts in, as in an admission record. Inspection reads a byte-order mark as text, so `consumed_signature` is null.

## The review document

To learn what in a text deserves a reader's attention, review it: `x->review_bytes` or `x->review_utf16` in C, `tp.review(edition, input_data, options, medium=..., shown=...)` in Python, `tp.review(edition, input, options, { medium, shown })` in JavaScript. A review classifies the text with `review`, with no policy and no repairs, and gives the JSON document that `text-inspect` and the debugger read too; the [Rust guide](../text-policy/docs/design.md#inspect-a-text-experimental) lists the classes and reasons. `medium` is `"string"` (`TP_MEDIUM_STRING`) for a copied or typed text, where a leading U+FEFF is hidden spacing that warns, or `"file"` (`TP_MEDIUM_FILE`), where it is the file's signature. `shown` (64 in Python and JavaScript unless given) bounds the locations kept; every count stays exact. Python returns `tp.Review` or, for a malformed input, `tp.InvalidReview`; a `str` input is located in code points, as `admit` does.

```text
{"classes":[{"class":1, "id":"direction-and-controls", "locations":N, "warning":true}, ...],
 "classification":"review", "counts":C, "edition":{"digest":"...", "id":"..."}, "format":"inspection-experimental-3",
 "ingress":I, "layout_conventions":[...], "locations":D, "medium":"string", "outcome":"clear"|"attention",
 "reasons":[{"class":N, "label":"Direction override", "locations":N, "reason":"direction-override"}, ...],
 "rules":[{"matches":N, "rule":"id"}, ...], "warnings":N}
```

- `outcome` is `attention` when a location of class 1 to 4 exists, and `warnings` counts those locations. `classes` counts the locations of each class; `reasons` each nonempty primary reason in rank order, with an English `label` every client shows; `rules` each rule's raw matches, several of which can fall on one location.
- `layout_conventions`: summarized repetitive layout conventions (`crlf-line-endings`, `structural-tabs`, `repeated-spaces`), each with `kind`, `label`, `reason`, `matching_lines`, `total_lines`, `locations`, `uniform` and `departures` (`items` keeping the first 8 contiguous 1-based inclusive departing line ranges as `{"end_line":E, "start_line":S}`, `total` counting all departing lines, `truncated` when the kept ranges cover fewer than `total`). Counts in `classes`, `reasons`, `rules` and `locations.total` stay exact; locations solely covered by summarized reasons are omitted from `locations.items`.
- `locations`: items in rank order (class, then severity, then position), where `text-inspect inspect --format json` lists the same items in position order, so match a location by its `span`, not its index: `{"class":N, "column":C, "line":L, "possible_bytes":{"bytes":"68 69", "length":N, "text":"..."|null}|null, "reason":"id", "rules":[...], "scalars":D, "secondary":[...], "span":[S,E], "tags":{"length":N, "text":"...", "truncated":B}|null, "word":{"majority":{"code":"Latn", "name":"Latin"}|null, "odd":D}|null}`. `span` is in the input's units, `line` and `column` count from 1, the column in scalars. `tags` decodes a run of tag characters, `possible_bytes` reads unexplained variation selectors as bytes, a possibility rather than a claim, and `word` names each odd letter of a mixed-script word with its scripts. The kept items hold a representative of every nonempty class, then the first location of every nonempty reason, before the rest.
- A malformed input gives `{"classification":"review", "edition":{...}, "error":E, "format":"...", "ingress":I, "limit":null, "location":{"kind":"exact", "span":[S,E]}, "medium":"...", "outcome":"invalid"}`.

A review that cannot finish gives no document: C returns `TP_STATUS_INPUT_TOO_LARGE`, `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY` with no handle, and Python and JavaScript raise or throw them. Say the text was not checked; never treat it as clear. `x->review_outcome()` gives `TP_REVIEW_CLEAR`, `TP_REVIEW_ATTENTION` or `TP_REVIEW_INVALID_ENCODING` without parsing the JSON.

## Clean text before admission

When a policy refuses text whose author wants it changed, such as END OF TEXT (U+0003) pasted from a PDF, run a recipe of transforms and admit the result: `policy.clean(recipe, value, options)` in Python and JavaScript, `x->clean_bytes` or `x->clean_utf16` in C. Store only the admission's accepted text. The proposed text is what the recipe made, and the policy can still refuse it. Cleaning is experimental. [Clean text before admission: operations, selectors and recipes for copied text](../text-policy/docs/cleaning.md)

```python
RECIPE = "tx-experimental-1:u18.0r1:remove=U+0003"
with tp.Policy.build(edition=EDITION, preset="prose") as policy:
    cleaned = policy.clean(RECIPE, "echo hi\u0003 && rm -rf foo\n", policy.options_for_text(1000))
    if isinstance(cleaned, tp.Cleaned) and isinstance(cleaned.admission, tp.Accepted):
        print(repr(cleaned.admission.text))
        for change in cleaned.changes:
            print(change["original"], repr(change["removed"]), "->", repr(change["replacement"]), change["operations"])
```

```text
'echo hi && rm -rf foo\n'
[7, 8] '\x03' -> '' [0]
```

- **The recipe** is its text form, `tx-experimental-1:EDITION:OP,OP,...`, under the policy's edition; only the canonical spelling parses. `tp.transform(recipe, value, options)` in both bindings, or `x->transform_bytes` and `x->transform_utf16` in C, runs a recipe with no policy and gives only the proposed text.
- **The result.** Python gives `tp.Cleaned(proposed, admission, changes, history, ingress)`, and JavaScript `{ outcome: "complete", proposed, admission, changes, history, ingress }`. `admission` is the pass or refusal `admit` gives, of the proposed text, so its locations point into `proposed`. `changes` lists what changed from the input to the accepted text, transforms and repairs together, and is `None` or `null` when the policy refused the proposed text. Show a refused cleaning's proposed text only labelled as proposed, beside the refusal. A transform's result has no `admission`, and its `changes` run to the proposed text.
- **Malformed input** gives `tp.MalformedInput(error, ingress, location)` in Python, `{ outcome: "invalid_encoding", error, ingress, location }` in JavaScript and the outcome `TP_CLEANING_INVALID_ENCODING` in C. No operation ran and nothing was replaced with U+FFFD: decode the input correctly first.
- **Errors.** A recipe that does not parse raises or returns `POLICY_ERROR`, with the byte where it stops in the message or diagnostic. A recipe naming an edition the build does not install is `UNSUPPORTED`, with `requested_edition` (`requestedEdition`) and the installed editions, and so is an operation that needs Unicode data the build lacks for the recipe's edition, such as `nfkc` outside `u18.0r1`. A policy under another edition than the recipe's is `INVALID_ARGUMENT`.
- **In C**, the calls are members of the tier-7 table: `x->cleaning_proposed_utf8()` borrows the proposed text, `x->cleaning_admission()` lends the admission, which every `tp_admission_*()` reader takes and which you never free, and `x->cleaning_json()` writes the cleaning record. The C call writes words for the three errors above into its optional `tp_diagnostic_t`, as `tp_policy_parse()` does.

### The cleaning record

```text
{"changes":[C, ...]|null, "history":H, "ingress":I}
```

- A change `C` is `{"may_stand_for_character":true?, "operations":[N, ...], "original":[S,E], "output":[S,E], "precision":"exact"|"composed"|"coarse", "removed":"...", "replacement":"...", "rules":["id", ...]}`: the range of the input it replaced and the range of the result its replacement fills ([Where ranges point](#where-ranges-point)), the text it removed and the text that replaces it, the recipe positions and the admission repairs that contributed, and its precision. `may_stand_for_character` is present (and `true`) when the change removed control characters inside a line that may have stood for a visible character (such as END OF TEXT for `]`). `exact` is one edit, `composed` overlapping edits of several steps that cannot be divided, and `coarse` the text from the first difference to the last, when the precise list does not fit the storage cap. Applying the changes in order to the input gives the result exactly. The list is derived, neither unique nor minimal: the history and the repair ledger stay the records.
- `H` is `{"recipe":"tx-experimental-1:...", "steps":[{"edits":[{"after":[S,E], "before":[S,E], "replacement":"..."}, ...], "index":N, "operation":"remove=U+0003"}, ...]}`: one step per operation in the order they ran, including those that changed nothing, with each edit's range in the text the operation was given (`before`) and in the text it made (`after`), in UTF-8 bytes.
- `I` is the input's form, as in an admission record, which names the units of each change's `original`.
- A malformed input gives `{"error":E, "ingress":I, "location":{"kind":"exact", "span":[S,E]}}`, with `error` as in an admission's `invalid_encoding` violation and `I` naming the unit of `location`. A cleaning decodes as its policy does, so `consumed_signature` is the byte-order mark an admission of the same input consumes; a transform reads one as text.

## C reference

`#include "text_policy.h"`. Every call that can fail returns a `tp_status_t` ([Publish only on a decision](#publish-only-on-a-decision)), and `tp_status_name(status)` names it for a log line. The header gives each call's parameters and the exact statuses.

- **`tp_abi_version()`**: The library's ABI version; before any other call, stop unless `tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR)` is nonzero: the same major version and at least your minor version, so a later 1.x library serves you
- **`tp_status_name(status)`**: The constant's name, such as `"TP_STATUS_INPUT_TOO_LARGE"`, NUL-terminated
- **`tp_editions_json(buf, cap, len)`**: The installed editions as JSON
- **`tp_options_for_max_input(max, options)`**: The default caps for inputs up to `max` bytes
- **`tp_policy_options_for_input(policy, max, options)`**: The caps `policy` gives inputs up to `max` bytes
- **`tp_catalogue_json(buf, cap, len)`**: The shared catalogue as JSON ([Show a refusal](#show-a-refusal-to-the-person-who-typed-it))
- **`tp_explain(id, len, explanation, len, next_step, len)`**: Borrow the explanation and next step of a rule or reason ID; `UNSUPPORTED` for an ID the library does not know
- **`tp_policy_parse(pin, len, policy, error, diagnostic)`**: Parse a pinned string; a refusal fills `tp_policy_error_t`: the kind, its range and the range of the edition the pin names, and the optional `tp_diagnostic_t` with words
- **`tp_policy_error_is_unavailable(kind)`**: 1 when a refused pin is unavailable here, 0 when it is invalid
- **`tp_policy_string(policy, ptr, len)`**: Borrow the pinned string
- **`tp_policy_settings_json(policy, buf, cap, len)`**: The policy's settings as JSON
- **`tp_policy_with_edition(policy, edition, len, out, diagnostic)`**: The same settings under another installed edition; `UNSUPPORTED`, with words naming the requested and installed editions, for one this build does not install
- **`tp_policy_builder_new(edition, len, builder)`**: Start a builder; `TP_STATUS_UNSUPPORTED` for an edition this build does not install
- **`tp_policy_builder_preset`, `_refuse_hidden_deletions`, `_action`, `_repertoire_any`, `_repertoire_pack`, `_repertoire_scalar_range`, `_limit`, `_bom`**: Set one thing. Each refuses, at the call and leaving the builder unchanged, an unknown ID or constant and a setting that makes no policy even alone. `_repertoire_pack` and `_repertoire_scalar_range` preserve each other regardless of call order, and `_repertoire_any` clears both. `_refuse_hidden_deletions` turns repairing rules that delete default-ignorable or format (`Cf`) characters (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`) currently set to `TP_ACTION_REPAIR` into `TP_ACTION_REJECT`
- **`tp_policy_builder_message(builder, buf, cap, len)`**: Why the most recent setter call was refused; nothing after one that succeeded
- **`tp_policy_builder_build(builder, policy)`**: Build a policy; the setters have refused whatever makes no policy, so it fails only when memory runs out
- **`tp_admit_bytes(policy, encoding, input, len, options, keep_refused_text, admission)`, `tp_admit_utf16(...)`**: Admit a value; `options` is required, and `NULL` is `INVALID_ARGUMENT`
- **`tp_admission_outcome(admission)`**: `TP_OUTCOME_PASS` or `TP_OUTCOME_REFUSE`; treat any other value as no decision
- **`tp_admission_accepted_utf8(admission, ptr, len)`**: Borrow the accepted text of a pass
- **`tp_admission_refusal_info(admission, info)`**: How many violations a refusal keeps (`kept`) and has (`total`), the stage that failed with a repair's rule, the input's encoding and offset unit, and the consumed byte-order mark's length; `UNSUPPORTED` for a pass
- **`tp_admission_violation(admission, index, violation)`**: A refusal's violation, for `index` below `kept`: its location kind and range, its reason kind and catalogue ID, its rule and, for a limit, its unit, bound and actual length; `INVALID_ARGUMENT` at or past `kept`, and for a struct whose `size` was not set
- **`tp_admission_json(admission, buf, cap, len)`**: The whole record as JSON
- **`tp_experimental_api(version)`, `tp_experimental_v7()`**: The experimental tier-7 table, or `NULL` when the library has no tier 7; call every experimental function through it
- **`x->admission_checks_not_run`, `x->admission_finding_count`, `x->admission_finding`, `x->admission_finding_reason`, `x->admission_finding_name`, `x->admission_finding_describe`, `x->admission_findings_json`**: Experimental findings ([The findings record](#the-findings-record))
- **`x->inspection_format`, `x->inspect_bytes`, `x->inspect_utf16`, `x->inspection_outcome`, `x->inspection_json`, `x->inspection_free`**: Experimental inspection ([The inspection record](#the-inspection-record))
- **`x->review_bytes`, `x->review_utf16`, `x->review_outcome`, `x->review_json`, `x->review_free`**: Experimental review with `review` ([The review document](#the-review-document))
- **`x->transform_bytes`, `x->transform_utf16`, `x->clean_bytes`, `x->clean_utf16`, `x->cleaning_outcome`, `x->cleaning_proposed_utf8`, `x->cleaning_admission`, `x->cleaning_json`, `x->cleaning_free`**: Experimental cleaning ([Clean text before admission](#clean-text-before-admission)), with an optional `tp_diagnostic_t`
- **`x->check_bytes`, `x->check_utf16`**: Experimental: write `{"accepted":B,"changes":[...],"checks_not_run":[...],"ingress":I,"messages":[...],"text":"..."|null}`, what a form shows, in one call ([Check a value in one call](#check-a-value-in-one-call)); a too-small buffer gets `BUFFER_TOO_SMALL`, and the retry checks again
- **`x->scalar_name(edition, len, scalar, buf, cap, len)`**: Experimental: write a scalar's name under an installed edition, such as `LATIN SMALL LETTER E WITH ACUTE`, at most 128 bytes; `UNSUPPORTED` for an edition the library does not install, `INVALID_ARGUMENT` for a surrogate or a value above U+10FFFF
- **`x->admit_many(policy, inputs, count, options, keep_refused_text, admissions, statuses)`**: Experimental: admit `count` inputs, each a `tp_input_t` of an encoding, a pointer and a length, with one `options`; input `i` gets the status and handle `tp_admit_bytes()` or `tp_admit_utf16()` would give it alone in `statuses[i]` and `admissions[i]`, so one input over a cap changes no other. Free each handle with `tp_admission_free()`. A `NULL` policy, refused caps or a `NULL` `inputs` is every input's status and the call's
- **`tp_policy_free`, `tp_policy_builder_free`, `tp_admission_free`**: Free a handle; `NULL` does nothing
- **`tp_wasm_alloc(size)`, `tp_wasm_dealloc(ptr, size)`**: A WebAssembly module's allocator, for its host; declared only when compiling for WebAssembly, and not exported by a native library

### Handles and ownership

- **`TpPolicy *`**. Owner: caller. Valid until: freed. Free with: `tp_policy_free()`.
- **`TpPolicyBuilder *`**. Owner: caller. Valid until: freed. Free with: `tp_policy_builder_free()`.
- **`TpAdmission *`**. Owner: caller. Valid until: freed. Free with: `tp_admission_free()`.
- **`TpInspection *`**. Owner: caller. Valid until: freed. Free with: `x->inspection_free()`.
- **`TpReview *`**. Owner: caller. Valid until: freed. Free with: `x->review_free()`.
- **`TpCleaning *`**. Owner: caller. Valid until: freed. Free with: `x->cleaning_free()`.
- **`tp_policy_string()` bytes**. Owner: the policy. Valid until: `tp_policy_free(policy)`. Free with: borrowed.
- **`tp_admission_accepted_utf8()` bytes**. Owner: the admission. Valid until: `tp_admission_free(admission)`. Free with: borrowed.
- **`x->cleaning_proposed_utf8()` bytes, `x->cleaning_admission()` admission**. Owner: the cleaning. Valid until: `x->cleaning_free(cleaning)`. Free with: borrowed.
- **The experimental table, `x->inspection_format()` bytes, `tp_status_name()` strings, `tp_explain()` text, `tp_violation_t.rule`, `.reason_id` and `tp_refusal_info_t.repair_rule` bytes**. Owner: the library. Valid until: the library is unloaded. Free with: borrowed.
- **JSON, diagnostics, builder messages, names and descriptions**. Owner: caller. Valid until: your buffer. Free with: yours.
- **Input buffers**. Owner: caller. Valid until: the call returns. Free with: yours.

- A result owns its text, so the input and the policy can be freed or reused once the call returns. `NULL` is a safe no-op for every free function. Borrowed bytes have no NUL terminator, and an empty borrowed text may come with any pointer: test its length first. Handles and the table belong to the library that made them.
- Inputs are pointer and length and may contain NUL bytes; `TP_STR(s)` gives both for a NUL-terminated string, and needs `<string.h>`. A pointer may be `NULL` only when its length is zero, and UTF-16 units must be 2-byte aligned.
- Every call that writes text into your buffer, JSON, a name, a description, a builder message or a diagnostic, writes all of it or nothing. To measure, call it with no buffer, `NULL` and capacity 0: it returns `BUFFER_TOO_SMALL` with the length in `*out_len`, then `OK` when you call it again with a buffer of that length. An empty text, such as the builder's message after a setter succeeded, fits in 0 bytes, so measuring it returns `OK` with length 0 at once. Any other status leaves the buffer unchanged and `*out_len` 0. Write out exactly `*out_len` bytes, never a NUL-terminated string. A diagnostic, `tp_diagnostic_t`, reports the same in its `status` and `len`, and never changes the status of the call it belongs to.
- Discriminants are `uint32_t` constants, never C enums, and zero is never valid: an outcome of 0 is `TP_OUTCOME_INVALID`, and a zero action, unit or BOM mode is `INVALID_ARGUMENT`.
- A `TpPolicy` is immutable and can be shared across threads; free it after every use has returned. A builder, an admission, an inspection, a review or a cleaning belongs to one thread at a time, readers included ([Threads](#what-stays-fixed)).
- Every stable struct you pass starts from its `_INIT` macro, which sets its `size` ([Growable structs](#what-stays-fixed)).
- A WebAssembly host allocates in the module with `tp_wasm_alloc(size)`, which returns 8-byte aligned memory, a non-null sentinel for size 0, or `NULL`, and free with `tp_wasm_dealloc(ptr, size)`. Any call can grow memory, so take views of `memory.buffer` again after each call.

## Python reference

`import text_policy as tp`. A failed call raises `tp.TextPolicyError`, whose `status` is a `tp.Status`; a policy string that does not parse also sets `kind`, a `tp.PolicyErrorKind`, and `span`, the `(start, end)` byte range that shows the defect, and `error.is_unavailable()` tells [unavailable from invalid](#tell-unavailable-from-invalid). A refused pin sets `requested_edition` to the edition it names whenever the reader got that far, for every kind but `INVALID_SYNTAX`, `UNSUPPORTED_VERSION` and `CHECKSUM_MISMATCH`, so `UNKNOWN_ID` and `NO_REPAIR` under an installed edition set it too; a call given an edition the library does not install sets it to that edition. `installed_editions`, the IDs the library installs, comes with it; both are `None` otherwise. A cap error sets `resource`, `limit`, `actual`, `actual_exact` and `unit` ([Size the caps](#size-the-caps)); all are `None` otherwise. Arguments fail as Python's own calls do: a wrong Python type, a keyword the call does not have or a missing one raises `TypeError`, and setting an attribute `Options` does not have raises `AttributeError`; a value of the right type that the library does not take, such as an unknown encoding name or a cap out of range, raises `TextPolicyError` with `INVALID_ARGUMENT`, or `UNSUPPORTED` for an ID it does not know. The package ships the `py.typed` marker, so type checkers read its annotations. The first call loads the library: the one `TEXT_POLICY_LIB` names, else the one installed beside the module, else a build in this repository's Cargo target directory; finding none raises `INVALID_ARGUMENT`, and a library of another major version or an earlier minor version raises `UNSUPPORTED` before any other call. Any call that reaches the library can also raise `ALLOCATION_FAILED` or `INTERNAL_ERROR`: it stopped.

- **`tp.editions(lib_path=None)`**
  - **Returns.** The installed editions, oldest first: a list of `{"id": ..., "digest": ...}`
- **`tp.catalogue(lib_path=None)`**
  - **Returns.** The shared catalogue, a `tp.Catalogue` dict ([Show a refusal](#show-a-refusal-to-the-person-who-typed-it))
- **`tp.explain(reason_id, lib_path=None)`**
  - **Returns.** `(explanation, next_step)` for a rule ID, a reason ID such as a finding reason's `id`, or a `review` reason; `None` for an ID the library does not know
  - **Raises.** `TypeError` for an ID that is not a `str`
- **`tp.scalar_labels(edition, text, lib_path=None)`**
  - **Returns.** Experimental: each code point of `text` as `U+XXXX NAME`, named under `edition`, such as `['U+0065 LATIN SMALL LETTER E', 'U+0301 COMBINING ACUTE ACCENT']` for `"e\u0301"`; a surrogate, or any scalar in a build without names, as `U+XXXX` alone ([Tell the user instead of repairing](#tell-the-user-instead-of-repairing))
  - **Raises.** `UNSUPPORTED` with `requested_edition` for an edition the library does not install, and when the library has no experimental tier 7; `TypeError` for an `edition` or `text` that is not a `str`
- **`tp.utf16_range(value, start, end)`**
  - **Returns.** `(start, end)`: a code-point range of the `str` `value` in UTF-16 code units, the range a browser selects ([Where ranges point](#where-ranges-point)); needs no library
  - **Raises.** `TypeError` for a `value` that is not a `str` or an index that is not an `int`; `INVALID_ARGUMENT` for a range outside `value`
- **`tp.Options(*, input_bytes=0, output_bytes=0, storage_bytes=0)`**
  - **Returns.** Caps for a call, shown as `Options(input_bytes=..., ...)`. The three attributes can be set later.
  - **Raises.** `INVALID_ARGUMENT` for a value outside 0 to 2<sup>64</sup> − 1
- **`tp.Options.for_max_input(max_input_bytes, lib_path=None)`**
  - **Returns.** The default caps for inputs up to `max_input_bytes` bytes
  - **Raises.** `INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1
- **`tp.Policy.parse(pinned, lib_path=None)`**
  - **Returns.** A `Policy`
  - **Raises.** `POLICY_ERROR` with `kind` and `span`: [unavailable or invalid](#tell-unavailable-from-invalid)
- **`tp.Policy.build(*, edition, repertoire="any", preset=None, refuse_hidden_deletions=False, actions=None, limits=None, bom=None, lib_path=None)`**
  - **Returns.** A `Policy`
  - **Raises.** `TypeError` for a `refuse_hidden_deletions` that is not a `bool`. `UNSUPPORTED` for an edition the library does not install, or a preset, rule or pack ID it does not know. `INVALID_ARGUMENT` for an unknown action, unit, bound member or `bom` value, a repertoire string other than `"any"`, or a bound outside 0 to 2<sup>64</sup> − 1. `POLICY_ERROR` for settings that make no policy: an empty list of packs, a repair for a rule without one, a minimum above its maximum, a bound above 2<sup>53</sup> − 1, or a definition the library's features leave out.
- **`policy.policy_string`**
  - **Returns.** The pinned `tp1:` string, a `str`. Policies compare and hash by it.
  - **Raises.** `INVALID_ARGUMENT` once the policy is closed
- **`policy.settings`**
  - **Returns.** A `tp.PolicySettings` dict: the keyword arguments `Policy.build` takes, `edition`, `repertoire`, `actions`, `limits` and `bom`, that make this policy
  - **Raises.** `INVALID_ARGUMENT` once the policy is closed
- **`policy.with_edition(edition)`**
  - **Returns.** A new `Policy` with the same settings under `edition`, with its own pin ([Read a policy back](#read-a-policy-back-and-move-it-to-another-edition))
  - **Raises.** `UNSUPPORTED` with `requested_edition` and `installed_editions` for an edition the library does not install
- **`policy.options_for_input(max_input_bytes)`**
  - **Returns.** The caps for inputs of up to `max_input_bytes` bytes under this policy ([Size the caps](#size-the-caps))
  - **Raises.** `INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1
- **`policy.options_for_text(max_code_points)`**
  - **Returns.** The caps for a `str` of up to `max_code_points` code points; a longer one raises `INPUT_TOO_LARGE` with `unit` `"code_points"` before it is copied
  - **Raises.** `INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1
- **`policy.admit(input_data, options, *, encoding=None, diagnostic=False)`**
  - **Returns.** `tp.Accepted(text, counts, ingress, repairs)` or `tp.Refused(at, counts, ingress, violations, diagnostic, findings, descriptions)`, frozen dataclasses holding [the admission record](#the-admission-record); `violations` is a `tp.KeptList` of `tp.Violation`, `findings`, experimental, a `tp.Findings` dict ([The findings record](#the-findings-record)) or `None` when the library has no experimental tier 7, and `descriptions` a list of each finding in words ([Show a refusal](#show-a-refusal-to-the-person-who-typed-it)), `None` with `findings`
  - **Raises.** `INPUT_TOO_LARGE`, before the input is copied; `OUTPUT_CAPACITY` or `STORAGE_CAPACITY`. `INVALID_ARGUMENT` for an unknown encoding, a `str` with an encoding other than `"utf-16"`, `"utf-16"` bytes of odd length, or a closed policy.
- **`policy.admit_many(values, options, *, encoding=None, diagnostic=False)`**
  - **Returns.** Experimental: a list with one item per value, in order: what `admit` returns for it, or the `tp.TextPolicyError` `admit` would raise for it, unraised, such as `INPUT_TOO_LARGE` for a value over a cap, so it changes no other value's result. One library call admits them all, with one `options`, `encoding` and `diagnostic`.
  - **Raises.** Before admitting anything: `TypeError` for a value that is not a `str` or bytes, for `values` that are one `str` or bytes, or for `options` that are not `tp.Options`; `INVALID_ARGUMENT` for an unknown encoding or a closed policy; `UNSUPPORTED` when the library has no experimental tier 7
- **`policy.clean(recipe, input_data, options, *, encoding=None)`**
  - **Returns.** Experimental: `tp.Cleaned(proposed, admission, changes, history, ingress)`, or `tp.MalformedInput(error, ingress, location)` for a malformed input ([Clean text before admission](#clean-text-before-admission)). `admission` is a `tp.Accepted` or `tp.Refused` of the proposed text, located in it; `changes` is a list of `tp.Change`, or `None` for a refusal; `history` a `tp.TransformHistory`.
  - **Raises.** `POLICY_ERROR` for a recipe that does not parse; `UNSUPPORTED` for a recipe edition the library does not install, with `requested_edition` and `installed_editions`, or an operation it cannot run, and when the library has no experimental tier 7; `INVALID_ARGUMENT` for a recipe under another edition; `TypeError` for a recipe that is not a `str`. The input and the caps as in `admit`.
- **`policy.check(input_data, options, *, encoding=None)`**
  - **Returns.** Experimental: `tp.Checked(accepted, text, messages, checks_not_run, changes, ingress)`, frozen: whether the policy accepted the value, the accepted text or `None`, each finding of a refusal as a `tp.CheckMessage` dict `{id, next_step, span, text}` with the words `descriptions` gives followed by where the character is, the checks a refusal never reached, and what a pass changed as `clean` with an empty recipe gives it ([Check a value in one call](#check-a-value-in-one-call))
  - **Raises.** As `admit`; `UNSUPPORTED` when the library has no experimental tier 7
- **`policy.close()`**
  - **Returns.** `None`. Frees the policy; a second call does nothing. `with` and garbage collection call it too.
- **`tp.TextPolicy(pinned, *, max_input, lib_path=None)`**
  - **Returns.** Experimental: a field validator. Called with a `str`, it returns the accepted text or raises `tp.FieldRefused`, a `ValueError` whose `violations` are `tp.FieldViolation` dicts; in Pydantic v2, `Annotated[str, tp.TextPolicy(...)]` reports them as one `text_policy` error at the field ([Use it in a validation library](../text-policy/docs/recipes.md#use-it-in-a-validation-library))
  - **Raises.** As `Policy.parse`; once built, `INPUT_TOO_LARGE` becomes an `input-too-large` violation, and other errors raise as in `admit`
- **`tp.format_violation(violation)`**
  - **Returns.** Experimental: `LINE:COLUMN (bytes START-END): MESSAGE [ID]`, or `MESSAGE [ID]` for the whole field, as every binding writes it
- **`tp.transform(recipe, input_data, options, *, encoding=None, lib_path=None)`**
  - **Returns.** Experimental: `tp.Transformed(proposed, changes, history, ingress)` with no admission, or `tp.MalformedInput`
  - **Raises.** As `policy.clean`, less the check of the policy's edition
- **`tp.inspect(edition, input_data, options, *, encoding=None, rules=None, packs=True, occurrences=0, occurrences_per_feature=0, characters=0, skip_plain_whitespace=False, scalars=0, lib_path=None)`**
  - **Returns.** Experimental: `tp.Inspection`, or `tp.InvalidEncoding` for a malformed input, holding [the inspection record](#the-inspection-record)
  - **Raises.** `UNSUPPORTED` when the library's inspection ABI or format is not the one the binding reads, for an edition it does not install or a rule ID it does not know. `INVALID_ARGUMENT` for a kept amount outside 0 to 2<sup>32</sup> − 1. The encoding and the caps as in `admit`.
- **`tp.review(edition, input_data, options, *, encoding=None, medium="string", shown=64, lib_path=None)`**
  - **Returns.** Experimental: `tp.Review`, or `tp.InvalidReview` for a malformed input, holding [the review document](#the-review-document); `outcome` is a `tp.ReviewOutcome`, `CLEAR` or `ATTENTION` for a `Review`
  - **Raises.** `INPUT_TOO_LARGE`, `OUTPUT_CAPACITY` or `STORAGE_CAPACITY` for a review that cannot finish; `UNSUPPORTED` as for `tp.inspect`; `INVALID_ARGUMENT` for another `medium`; the encoding and the caps as in `admit`

The parameters, by name, with their types and defaults:

- **`edition`** (`str`): An exact edition ID that `tp.editions()` lists, such as `"u18.0r1"`; name it in your code, not as `editions()[-1]`
- **`repertoire`** (`"any"`, the default, or a list of packs): Every character, or the union of the packs, such as `["latin-text"]`. A bare name selects the latest version this library has and an exact ID such as `"latin-text@1"` that version; the pinned string always records the exact one. Presets, rules and the edition are named the same way.
- **`preset`** (`str` or `None`): The preset whose rules the policy starts from, `"prose"`, `"label"` or `"source"`; `None` starts with every rule permitting
- **`actions`** (`dict` of rule ID to `"reject"`, `"repair"` or `"permit"`, or `None`): Each rule to change after the preset; `"permit"` removes the rule
- **`limits`** (`dict` of unit to bounds, or `None`): Units are `"bytes"`, `"scalars"`, `"utf16"` and `"graphemes"`; bounds are `{"min": n, "max": n}`, inclusive, counted on the accepted text. A bound left out or `None` is open.
- **`refuse_hidden_deletions`** (`bool`; `False`): Turn repairing rules that delete default-ignorable or format (`Cf`) characters (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`) set by `preset` into `"reject"` before `actions` runs
- **`bom`** (`"text"` or `"strip"`; the preset's, `"strip"` for `source` and `"text"` otherwise): `"strip"` removes an exact initial signature of a byte encoding, except directly before `#!`
- **`pinned`** (`str`, or `bytes`, `bytearray` or `memoryview`): The stored pinned string, or its bytes as stored, UTF-8 or not. A policy file can end in one LF, which is not part of the string: remove it first.
- **`input_data`** (`str`, or `bytes`, `bytearray` or `memoryview`): The value. A `str` passes as UTF-16 code units, two input-cap bytes each, and its ranges count code points ([Where ranges point](#where-ranges-point))
- **`values`** (Any iterable of what `input_data` takes, such as a list): The values to admit, each on its own
- **`options`** (`tp.Options`): The call's caps
- **`encoding`** (`None`, `"utf-8"`, `"utf-16le"`, `"utf-16be"`, `"utf-16"` or an `ENCODING_` constant): How bytes are encoded, by the names `ingress["encoding"]` reports; `"utf-16"` is native-endian code units. `None` means UTF-8 for bytes and native UTF-16 for a `str`
- **`diagnostic`** (`bool`; `False`): Keep the refused text at the failing stage as `Refused.diagnostic`: evidence, never accepted text
- **`max_input_bytes`** (`int`, bytes): The longest input the field takes, never the length of the input at hand
- **`input_bytes`, `output_bytes`, `storage_bytes`** (`int`, bytes): The input, output and storage caps of the [caps](../text-policy/docs/guarantees.md#enforced-limits)
- **`lib_path`** (`str`, a path, or `None`): A library to load instead of the one found as above
- **`reason_id`** (`str`): A catalogue ID: a rule ID, `kind:member` such as `limit:max`, or a `review` reason
- **`value`, `start`, `end`** (`str`, `int`, `int`): A `str` and a code-point range of it, as a finding's `location` gives it
- **`text`** (`str`): Text whose characters to label, such as a change's `removed` or `replacement`
- **`max_code_points`** (`int`, code points): The longest `str` the field takes, as `len()` counts it
- **`max_input`** (`int`, code points): The longest value the field takes, as `max_code_points`
- **`violation`** (`tp.FieldViolation`): One violation of a `tp.FieldRefused`
- **`medium`** (`"string"`, the default, or `"file"`): Where a reviewed text came from, which decides what a leading U+FEFF is
- **`shown`** (`int`; 64): The most locations a review keeps; every count stays exact
- **`rules`, `packs`, `occurrences`, `occurrences_per_feature`, `characters`, `skip_plain_whitespace`, `scalars`** (As in the signature): What an inspection counts and keeps: [What to count and keep](#what-to-count-and-keep)
- **`recipe`** (`str`): A recipe's text form, such as `"tx-experimental-1:u18.0r1:remove=U+0003"` ([Recipe text](../text-policy/docs/cleaning.md#recipe-text))

Every surrogate code point in a `str` is unpaired, even a high one followed by a low one: the first is refused at `ingress` as `unpaired_high_surrogate` or `unpaired_low_surrogate`, located at that code point, because joining a pair would make the accepted text differ from the `str` with no repair record. Each result class has an `outcome` class attribute, a `tp.Outcome`, `tp.InspectionOutcome` or `tp.CleaningOutcome`. `tp.KeptList(items, total, truncated)` iterates, indexes and measures its `items`.

## JavaScript reference

`import { loadTextPolicy } from "text-policy"` and `const tp = await loadTextPolicy()`. A failed call throws `TextPolicyError`, whose `status` is one of the `STATUS_` constants and `statusName` that constant's name, such as `"STATUS_INPUT_TOO_LARGE"`; a policy string that does not parse also sets `kind`, one of the `POLICY_ERROR_` constants, `kindName`, that constant's name for a log line, such as `"POLICY_ERROR_UNSUPPORTED_EDITION"`, and `span`, the half-open `[start, end]` byte range that shows the defect, and `error.isUnavailable()` tells [unavailable from invalid](#tell-unavailable-from-invalid). An error about an edition sets `requestedEdition` and `installedEditions` as in Python, and a cap error `resource`, `limit`, `actual`, `actualExact` and `unit`; all are `null` otherwise. Arguments fail as Python's do, with a message that names the argument: a wrong type, such as `null` or a `String` object for the input, or an options object with a member its call does not take throws `TypeError`, so a misspelled option never goes unnoticed; a value of the right type that the module does not take, such as an unknown encoding name, a negative cap or a member a bounds object does not have, throws `TextPolicyError` with `STATUS_INVALID_ARGUMENT`, or `STATUS_UNSUPPORTED` for an ID it does not know. Each result's `outcome` is a name: `"pass"` or `"refuse"` for an admission, `"complete"` or `"invalid_encoding"` for an inspection or a cleaning, and `"clear"`, `"attention"` or `"invalid"` for a review; the `OUTCOME_`, `INSPECTION_`, `CLEANING_` and `REVIEW_` constants hold the same names. The package ships `text-policy.d.ts`, declarations of every export and record. Any call can also throw `STATUS_ALLOCATION_FAILED` or `STATUS_INTERNAL_ERROR`: it stopped. `tp` also holds every constant the module exports, and `TextPolicyError`.

- **`loadTextPolicy(source, { simd })`**
  - **Returns.** The API object `tp`. With no `source`, loads `text_policy_ffi_simd.wasm` beside the module if the engine supports WebAssembly SIMD, and `text_policy_ffi.wasm` otherwise. Runs in Node.js and in browsers.
  - **Throws.** `TypeError` for a member other than `simd` or a `simd` that is not a boolean; `STATUS_UNSUPPORTED` for a module of another major version or an earlier minor version; `STATUS_INVALID_ARGUMENT` for one without text-policy's exports or a failed fetch. Errors reading or compiling the module pass through.
- **`tp.editions()`**
  - **Returns.** The installed editions, oldest first: an array of `{ id, digest }`
- **`tp.catalogue()`**
  - **Returns.** The shared catalogue, as in Python
- **`tp.explain(id)`**
  - **Returns.** `{ explanation, nextStep }` for a rule or reason ID, as in Python; `null` for an ID the module does not know
  - **Throws.** `TypeError` for an ID that is not a string
- **`tp.scalarLabels(edition, text)`**
  - **Returns.** Experimental: each code point of `text` as `U+XXXX NAME`, as in Python
  - **Throws.** `STATUS_UNSUPPORTED` with `requestedEdition` for an edition the module does not install, and when the module has no experimental tier 7; `TypeError` for an `edition` or `text` that is not a string
- **`new tp.Options({ inputBytes, outputBytes, storageBytes })`**
  - **Returns.** Caps for a call; each member defaults to 0 and can be set later
  - **Throws.** `TypeError` for another member, now or at the call that uses it, or a value that is neither a number nor a BigInt; `STATUS_INVALID_ARGUMENT` for one that is not a non-negative safe integer or a BigInt up to 2<sup>64</sup> − 1
- **`tp.Options.forMaxInput(maxInputBytes)`**
  - **Returns.** The default caps for inputs up to `maxInputBytes` bytes, as numbers
  - **Throws.** `STATUS_INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1
- **`tp.Policy.parse(pinned)`**
  - **Returns.** A policy
  - **Throws.** `STATUS_POLICY_ERROR` with `kind` and `span`: [unavailable or invalid](#tell-unavailable-from-invalid)
- **`tp.Policy.build({ edition, repertoire, preset, refuseHiddenDeletions, actions, limits, bom })`**
  - **Returns.** A policy
  - **Throws.** `STATUS_UNSUPPORTED` for an edition the module does not install, or a preset, rule or pack ID it does not know. `TypeError` for another member, a `refuseHiddenDeletions` that is not a boolean, or a repertoire that is neither a string nor an array. `STATUS_INVALID_ARGUMENT` for an unknown action, unit, bound member or `bom` value, a bound outside 0 to 2<sup>64</sup> − 1, or a repertoire string other than `"any"`. `STATUS_POLICY_ERROR` for settings that make no policy, as in Python.
- **`policy.policyString()`**
  - **Returns.** The pinned `tp1:` string
  - **Throws.** `STATUS_INVALID_ARGUMENT` once disposed
- **`policy.equals(other)`**
  - **Returns.** Whether `other` is a policy with the same pinned string
  - **Throws.** `STATUS_INVALID_ARGUMENT` once either is disposed
- **`policy.settings()`**
  - **Returns.** `{ edition, repertoire, actions, limits, bom }`, the object `Policy.build` takes, that makes this policy
  - **Throws.** `STATUS_INVALID_ARGUMENT` once disposed
- **`policy.withEdition(edition)`**
  - **Returns.** A new policy with the same settings under `edition`, as in Python
  - **Throws.** `STATUS_UNSUPPORTED` with `requestedEdition` and `installedEditions` for an edition the module does not install
- **`policy.optionsForInput(maxInputBytes)`**
  - **Returns.** The caps for inputs of up to `maxInputBytes` bytes under this policy
  - **Throws.** `STATUS_INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1
- **`policy.optionsForText(maxUnits)`**
  - **Returns.** The caps for a string of up to `maxUnits` UTF-16 code units; a longer one throws `STATUS_INPUT_TOO_LARGE` with `unit` `"utf16_units"` before it is copied
  - **Throws.** `STATUS_INVALID_ARGUMENT` outside 0 to 2<sup>64</sup> − 1
- **`policy.admit(input, options, { encoding, diagnostic })`**
  - **Returns.** `{ outcome: "pass", text, counts, ingress, repairs }` or `{ outcome: "refuse", at, counts, ingress, violations, diagnostic, findings, descriptions }`, as in [the admission record](#the-admission-record); `violations` is an array with `total` and `truncated`, `diagnostic` is `null` unless asked for and kept, and `findings` and `descriptions` are experimental, as in Python
  - **Throws.** `STATUS_INPUT_TOO_LARGE`, before the input is copied; `STATUS_OUTPUT_CAPACITY` or `STATUS_STORAGE_CAPACITY`. `TypeError` for `options` that are not `Options` or an input that is neither a string nor bytes. `STATUS_INVALID_ARGUMENT` for an unknown encoding, a string with an encoding other than `"utf-16"`, `"utf-16"` bytes of odd length, or a disposed policy.
- **`policy.admitMany(values, options, { encoding, diagnostic })`**
  - **Returns.** Experimental: an array with one item per value, in order: what `admit` returns for it, or the `TextPolicyError` `admit` would throw for it, unthrown, as in Python
  - **Throws.** Before admitting anything: `TypeError` for `values` that are not an array, a value that is neither a string nor bytes, `options` that are not `Options` or another member; `STATUS_INVALID_ARGUMENT` for an unknown encoding or a disposed policy; `STATUS_UNSUPPORTED` when the module has no experimental tier 7
- **`policy.clean(recipe, input, options, { encoding })`**
  - **Returns.** Experimental: `{ outcome: "complete", proposed, admission, changes, history, ingress }` or `{ outcome: "invalid_encoding", error, ingress, location }`, as in Python
  - **Throws.** As in Python, with `STATUS_` names; `TypeError` for a recipe that is not a string
- **`policy.check(input, options, { encoding })`**
  - **Returns.** Experimental: `{ accepted, text, messages, checks_not_run, changes, ingress }`, as in Python, with spans in UTF-16 code units of a string
  - **Throws.** As `admit`, with `STATUS_` names; `TypeError` for another member
- **`policy.dispose()`**
  - **Returns.** Frees the policy; a second call does nothing. A policy has no finalizer, so call it.
- **`tp.inspect(edition, input, options, { encoding, rules, packs, occurrences, occurrencesPerFeature, characters, skipPlainWhitespace, scalars })`**
  - **Returns.** Experimental: `{ outcome: "complete", ... }` or `{ outcome: "invalid_encoding", error, format, ingress, location }`, as in [the inspection record](#the-inspection-record)
  - **Throws.** As in Python, with `STATUS_` names
- **`tp.review(edition, input, options, { encoding, medium, shown })`**
  - **Returns.** Experimental: [the review document](#the-review-document), with `outcome` `"clear"`, `"attention"` or `"invalid"`
  - **Throws.** `STATUS_INPUT_TOO_LARGE`, `STATUS_OUTPUT_CAPACITY` or `STATUS_STORAGE_CAPACITY` for a review that cannot finish; `STATUS_UNSUPPORTED` as for `tp.inspect`; `TypeError` for another member, `STATUS_INVALID_ARGUMENT` for another medium
- **`tp.transform(recipe, input, options, { encoding })`**
  - **Returns.** Experimental: `{ outcome: "complete", proposed, changes, history, ingress }` or `{ outcome: "invalid_encoding", error, ingress, location }`, as in Python
  - **Throws.** As for `policy.clean`, less the check of the policy's edition
- **`tp.standardSchema(pinned, { maxInput })`**
  - **Returns.** Experimental: a field's Standard Schema v1 object, `{ "~standard": { version: 1, vendor: "text-policy", validate }, policy, dispose }`; `validate(value)` gives `{ value }`, the accepted text, or `{ issues }`, one `{ message, violation }` per finding ([Use it in a validation library](../text-policy/docs/recipes.md#use-it-in-a-validation-library))
  - **Throws.** As `tp.Policy.parse`; `STATUS_UNSUPPORTED` when the module has no experimental tier 7, as `text-policy/admit`; `TypeError` for another member. Once built, `STATUS_INPUT_TOO_LARGE` becomes an `input-too-large` issue
- **`formatViolation(violation)`**
  - **Returns.** Experimental: the issue message, as in Python's `format_violation`
- **`zodTransform(schema)`**
  - **Returns.** Experimental: the function `z.string().transform()` takes in Zod 4: the accepted text, or each violation as a custom issue with the violation in `params.violation`
- **`valibotTransform(schema)`**
  - **Returns.** Experimental: the function `v.rawTransform()` takes in Valibot 1: the accepted text, or each violation as an issue
- **`bindInputValidity(element, schema)`**
  - **Returns.** Experimental: a function that stops checking. Until then each `input` event checks `element.value` and calls `setCustomValidity` with the first violation's words, or `""`
- **`tp.wasm.memory`, `tp.wasm.exports`, `tp.wasm.alloc(size)`, `tp.wasm.dealloc(ptr, size)`, `tp.wasm.simd`**
  - **Returns.** The module's memory, its raw exports and its allocator, and whether the SIMD build loaded (`true`, `false`, or `null` for a module you passed), for measurement and tests, outside the compatibility promise

The parameters, by name, with their types and defaults:

- **`source`** (Bytes (`Uint8Array` or `ArrayBuffer`), a `Response`, a `WebAssembly.Module`, or a path or URL; optional): Where to load the module from
- **`simd`** (`false`, or omitted for the engine's best): With no `source`, `false` loads the baseline module even where the engine supports SIMD
- **`edition`, `repertoire`, `preset`, `refuseHiddenDeletions`, `bom`** (As in Python; `refuseHiddenDeletions` is `false` and `bom` is the preset's unless given): As in Python
- **`actions`** (Object of rule ID to `"reject"`, `"repair"` or `"permit"`): As in Python
- **`limits`** (Object of unit to `{ min, max }`): As in Python; a bound left out or `null` is open
- **`pinned`** (String, or the stored bytes as a `Uint8Array` or `ArrayBuffer`): As in Python
- **`other`** (A policy): The policy to compare with
- **`id`** (String): A catalogue ID, as Python's `reason_id`
- **`text`** (String): As in Python
- **`maxUnits`** (A non-negative safe integer or a BigInt, UTF-16 code units): The longest string the field takes, as `length` and `maxlength` count it
- **`maxInput`** (As `maxUnits`): The longest value a field schema takes
- **`violation`** (A `FieldViolation`): One issue's `violation`
- **`schema`** (What `tp.standardSchema` returns): The field schema
- **`element`** (An `<input>` or `<textarea>`): The form control to check
- **`input`** (String, or bytes as a `Uint8Array` or `ArrayBuffer`): The value. A string passes as its UTF-16 code units, two input-cap bytes each, and its ranges count code units ([Where ranges point](#where-ranges-point))
- **`values`** (Array of what `input` takes): The values to admit, each on its own
- **`options`** (`Options`): The call's caps
- **`encoding`** (`"utf-8"`, `"utf-16le"`, `"utf-16be"`, `"utf-16"` or an `ENCODING_` constant; optional): As in Python; left out, UTF-8 for bytes and native UTF-16 for a string
- **`diagnostic`** (Boolean; `false`): As in Python
- **`maxInputBytes`, `inputBytes`, `outputBytes`, `storageBytes`** (A non-negative safe integer or a BigInt, bytes): As in Python's `max_input_bytes` and caps
- **`rules`, `packs`, `occurrences`, `occurrencesPerFeature`, `characters`, `skipPlainWhitespace`, `scalars`** (`rules` is `null` unless given, `packs` `true`, the others 0 or `false`): What an inspection counts and keeps: [What to count and keep](#what-to-count-and-keep)
- **`recipe`** (String): As in Python
- **`medium`, `shown`** (`"string"` unless given, and 64): Where a reviewed text came from, and how many locations to keep: [The review document](#the-review-document)
- **`size`, `ptr`** (Numbers, bytes and a memory address): As `tp_wasm_alloc` and `tp_wasm_dealloc` take them

A lone surrogate in a string passes as it is and is refused at `ingress`, located at its code unit. No integer in a record exceeds 2<sup>53</sup> − 1, so `JSON.parse` reads every one exactly; a limit's `bound` can reach that value.

## Use it from Rust

The bindings give what text-policy's Rust API gives, and Rust needs no binding: depend on the `text-policy` crate by path. `cargo doc -p text-policy --open` builds its documentation, which the release ships as `rust-docs/`. One workflow from parse to admit to what to tell the person:

```rust
use text_policy::{Admission, Edition, Policy, catalogue};

let policy = Policy::parse(pinned.as_bytes())?; // the stored `tp1:` string
let options = policy.options_for_input(4096); // the longest input the field takes, in bytes
match policy.admit(value, &options) {
    Ok(Admission::Pass(accepted)) => store(accepted.as_str()),
    Ok(Admission::Refuse(refused)) => {
        // Experimental: one finding per location, explained by the shared catalogue.
        for finding in refused.findings(policy.edition()).iter() {
            let explanation = finding.explanation().expect("a finding has a reason");
            println!("{:?} {:?}: {}", finding.location(), finding.name(), explanation.next_step);
        }
        for check in refused.checks_not_run(&policy).iter() {
            println!("{}", catalogue::check(check).explanation);
        }
    }
    // No decision: store nothing. A cap names its resource and maximum.
    Err(error) => println!("not checked: {error} ({:?})", error.resource_failure()),
}
```

| In the bindings | In Rust |
| --- | --- |
| A policy, its pin and its settings | `Policy`: `parse`, `as_str`, `edition`, `rules`, `repertoire`, `limit`, `bom`, `with_edition`, `into_builder`, `options_for_input` |
| A builder | `PolicyBuilder` |
| A refused pin | `PolicyStringError`, whose `kind()` is a `PolicyStringErrorKind` with `is_unavailable()` |
| The installed editions | `Edition`: `installed`, `from_id` |
| The caps | `Options` |
| An admission | `Admission`: `Accepted` or `Refused` |
| A violation | `Violation`, with its `Location` and `Reason` |
| The findings, experimental | `Refused::findings` gives `Findings` of `Finding`, whose `describe_retained(edition)` gives the words from the refusal alone and `describe(edition, input)` adds the text before the finding; `Refused::checks_not_run` gives `Checks` of `Check` |
| The catalogue | `text_policy::catalogue`: `rule`, `reason`, `explain`, `check`, `unit`, `write_json` |
| A repair | `Repair`, in a `RepairLedger` |
| A cleaning, experimental | `text_policy::transform`: `Recipe`, `transform`, `clean`; `text_policy::changes`: `proposed_changes`, `cleaned_changes` |
| A check in one call, experimental | `Policy::check`, or `text_policy::check::check`, gives a `Checked`: `is_accepted`, `text`, `messages` of `CheckMessage`, `checks_not_run`, `changes` |
| Many values in one call, experimental | `Policy::admit_many`: each input's `admit` result, in order |
| No decision | `OperationError`, whose `resource_failure()` gives a `ResourceFailure`, and a builder's `BuildError` |

Rust locations count UTF-8 bytes, or UTF-16 code units for `Input::Utf16Units`. [Check text fields in Rust](../text-policy/README.md) · [Rust API guide](../text-policy/docs/design.md)

## Build from source

You need the Rust toolchain that [rust-toolchain.toml](../rust-toolchain.toml) pins, which rustup installs on the first `cargo` call, and what each binding runs on: a C11 compiler; Python 3.11 or newer; or Node.js 18 or newer and the WebAssembly target, `rustup target add wasm32-unknown-unknown`. The library uses no crates.io package, but Cargo reads the crates.io index for every package `Cargo.lock` lists, so build once with network access:

```sh
cargo build -p text-policy-ffi --release --locked
cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked
```

The first gives `target/release/libtext_policy_ffi.so`, the second `target/wasm32-unknown-unknown/release/text_policy_ffi.wasm`. Later builds can add `--offline`. Each edition the library can install is a Cargo feature, and `edition-u18` is the default. A build that pins one edition enables only its feature (`--no-default-features --features edition-u18`) and carries no other edition's data. The default build also enables `describe`, `experimental` and `scalar-names`, so `--no-default-features --features edition-u18` builds the admission-only library (with all packs, explicit scalar additions, emoji and IVD); pass `--no-default-features --features edition-u18,describe,experimental,scalar-names` to keep all default surfaces.

### Use a build without packages

Each binding is one file, [text_policy.py](bindings/python/text_policy.py) and [text-policy.mjs](bindings/js/text-policy.mjs), with its types beside it: `py.typed` and `text-policy.d.ts`.

- **Python:** put `text_policy.py` where your code imports it, and name the library: `TEXT_POLICY_LIB=/path/to/target/release/libtext_policy_ffi.so python app.py`. Without `TEXT_POLICY_LIB`, the binding looks beside itself and then, while it is still in this repository, in its `target/`.
- **JavaScript:** import `text-policy.mjs` by its path and pass the module, as `await loadTextPolicy("/path/to/text_policy_ffi.wasm")` in Node.js; or copy the `.wasm` beside the `.mjs` (and, to let the loader pick, the `_simd` build beside it, built with `CARGO_ENCODED_RUSTFLAGS=-Ctarget-feature=+simd128`).
- **C:** compile and link against the build, as in `gcc -std=c11 -I text-policy-ffi/include app.c -L target/release -ltext_policy_ffi -Wl,-rpath,"$PWD/target/release"`. Link it with `-l`, not by its path, which a library without a SONAME leaves in the program as given: this library has none, so the program loads it by its own name, `libtext_policy_ffi.so`, and only the packaged library has one ([Library names](#what-stays-fixed)).

### Build the packages

To build the release packages, commit your changes and run `uv run --offline --no-project python -I scripts/package-release.py` from the repository root. It builds offline from the gate's Cargo cache, so [prepare the offline gate](../text-policy/tools/README.md#prepare-the-offline-gate) first. It writes `c/`, the wheel, the JavaScript package, the `bounded-unicode` and `text-policy` crates as `cargo package` makes them for crates.io, the Rust API documentation and `docs/`, the guides and the specification with its vectors, to `target/release-packages/`, each directory with a `SHA256SUMS` of its files. Their links to other repository files name the commit they were built from. It passes only if each package installs offline in a fresh directory and runs this page's example with the output shown, the C example also under the sanitizers with and without tier 7; the crates must build the text-policy README's Rust example and install `text-inspect` with `cargo install`, from a Cargo home whose crates.io holds only them. With the tools [wheel-tools.txt](../packaging/wheel-tools.txt) pins installed in a virtual environment whose `bin/` comes first on `PATH`, the C library is the release build, linked against glibc 2.17; without them it is a local build that needs this machine's glibc, which the script prints and the packaged README's Dependencies says. The release workflow builds the same packages with the script's `c`, `wheel` and `js` forms, a C archive on each Linux CPU and a wheel on each platform. [package-release.py](../scripts/package-release.py) · [The library packages](../packaging/README.md#the-library-packages)

To try the bindings in a browser, serve the repository root (for example `uv run --offline --no-project python -I -m http.server 8000`) and open `/text-policy-ffi/bindings/js/demo.html`.

[C header](include/text_policy.h) · [ABI tests](tests/ffi_abi.rs) · [Python tests](bindings/python/test_text_policy.py) · [JavaScript tests](bindings/js/test.mjs) · [Specification index](../text-policy/spec/README.md)
