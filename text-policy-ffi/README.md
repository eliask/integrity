# Use text-policy from C, Python and JavaScript

Admit each value under its field's pinned policy and store only the accepted text: an admission returns that text or a refusal saying what failed and where, and any other result means no decision, so publish nothing. Admission is the stable interface (ABI 4); inspection, which counts what a text contains, is experimental and negotiated on its own.

The release has one package per language: `c/` (the header with a shared and a static library), a Python wheel, and a JavaScript package with its WebAssembly module. None has dependencies, and all run offline. [Build from source](#build-from-source) for another platform.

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
            first = result.violations["items"][0]
            print("refuse", result.violations["total"], first["reason"]["rule"], first["location"])

# Inspection is experimental: counts under one edition, with no policy.
found = tp.inspect(EDITION, "Caf\u00e9 \u0430", options, rules=[], packs=False, scalars=3)
print(found.format, [entry["scalars"] for entry in found.scripts], found.scalars["total"])
print(found.scalars["items"][1])
```

```text
tp1:u18.0.0-e18.0-cldr49-r1:any:bidi-con ... :4d648dce7a0b9014
accept 'Café de Paris' ['outer-whitespace@1', 'outer-whitespace@1']
refuse 2 bidi-controls@1 {'kind': 'exact', 'span': [4, 5]}
inspection-experimental-2 [4, 1] 6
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
      const [first] = result.violations.items;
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
inspection-experimental-2 [ 4, 1 ] 6
{ category: 'Lu', scalar: 67, script_set: 0, white_space: false }
```

`loadTextPolicy()` loads the `text_policy_ffi.wasm` beside the module. In a browser, or for another copy, pass its bytes, a `Response`, a `WebAssembly.Module`, or a path or URL. Free each policy with `dispose()`; the binding frees admission and inspection results itself.

### C

Compile with `-std=c11 -Iinclude` (the header also compiles as C++17) and link `lib/libtext_policy_ffi.so`, or `lib/libtext_policy_ffi.a` with `-lpthread -ldl -lm`. The package's `example.c` is this program:

```c
#include "text_policy.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ID(s) (const uint8_t *)(s), strlen(s)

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

int main(void) {
    if (tp_abi_version() != TP_ABI_VERSION) {
        fprintf(stderr, "library ABI %u, header ABI %u\n", tp_abi_version(), TP_ABI_VERSION);
        return 1;
    }
    const char *edition = "u18.0.0-e18.0-cldr49-r1";

    /* Once, when you configure the field: build its policy and store the pinned string. */
    TpPolicyBuilder *builder = NULL;
    TpPolicy *policy = NULL;
    uint8_t message[256];
    size_t message_len = 0;
    tp_status_t status = tp_policy_builder_new(ID(edition), &builder);
    if (status == TP_STATUS_OK) {
        tp_policy_builder_preset(builder, ID("label@1"));
        tp_policy_builder_repertoire_any(builder);
        tp_policy_builder_limit(builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 80);
        status = tp_policy_builder_build(builder, &policy, message, sizeof message, &message_len);
    }
    tp_policy_builder_free(builder);
    if (status != TP_STATUS_OK) {
        fprintf(stderr, "no policy (status %u): %.*s\n", status, (int)message_len, (const char *)message);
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
        status = tp_admit_bytes(policy, TP_ENCODING_UTF8, ID(values[i]), &options, 0, &admission);
        if (status != TP_STATUS_OK) {
            printf("no decision (status %u): withhold the value\n", status);
        } else if (tp_admission_outcome(admission) == TP_OUTCOME_PASS) {
            const uint8_t *text = NULL;
            size_t text_len = 0;
            tp_admission_accepted_utf8(admission, &text, &text_len);
            printf("accept \"%.*s\"\n", (int)text_len, (const char *)text);
        } else {
            print_admission(admission);
        }
        tp_admission_free(admission);
    }
    tp_policy_free(policy);

    /* Inspection is experimental: check its ABI and format before the first call. */
    const char *format = "inspection-experimental-2";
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
    status = tp_inspect_bytes(ID(edition), TP_ENCODING_UTF8, ID("Caf\xc3\xa9 \xd0\xb0"), &request, &options,
                              &inspection);
    printf("inspection status %u, outcome %u\n", status, tp_inspection_outcome(inspection));
    tp_inspection_free(inspection);
    return 0;
}
```

```text
tp1:u18.0.0-e18.0-cldr49-r1:any:bidi-con ... :4d648dce7a0b9014
accept "Café de Paris"
{"at":{"stage":"candidate"},"counts":[{"count":1,"subject":{"kind":"rule","rule":"bidi-controls@1"}},{"count":1,"subject":{"kind":"rule","rule":"invisibles@1"}}],"violations":{"items":[{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"bidi-controls@1"}},{"at":{"stage":"candidate"},"location":{"kind":"exact","span":[5,8]},"reason":{"kind":"rule","match":{"classes":["Cf","Bidi_Control","Default_Ignorable_Code_Point"],"kind":"scalar","name":"RIGHT-TO-LEFT OVERRIDE","scalar":8238},"rule":"invisibles@1"}}],"total":2,"truncated":false}}
inspection status 0, outcome 1
```

The refused value is located at UTF-8 bytes 5 to 8 in C and at index 4 in Python and JavaScript, because each binding counts in its own string's units ([Where ranges point](#where-ranges-point)).

## Make a policy

A policy is an edition, a repertoire, each rule's action, length limits and byte-order-mark handling. Start from a preset, `label@1` for names and titles or `prose@1` for free text, and set the rules you change to `reject`, `repair` or `permit`. Allow `any` character, or one or more packs: `latin@1`, `greek-limited@1`, `cyrillic-limited@1` and `cjk-limited@1`. Bound lengths in `bytes`, `scalars`, `utf16` units or `graphemes`. `bom=strip` removes an exact initial signature of a byte encoding. [Field profiles and rules](../text-policy/docs/policies.md)

Parsing reads only the pinned string, with its edition and checksum, and refuses every other spelling, including a short form such as `label@1:any`. A refusal gives the kind of defect and its byte range: `tp_policy_error_t` in C, `TextPolicyError.kind` and `.span` in the bindings. A pin naming an edition this build does not install is refused with `UNSUPPORTED_EDITION`; `tp_editions_json()` (`tp.editions()` in both bindings) lists the installed editions. Two policies are equal when their pinned strings are equal. [Policy string specification](../text-policy/spec/policy-string-1.md)

## Publish only on a decision

Every C call that can fail returns a `uint32_t` status. The bindings retry `BUFFER_TOO_SMALL` themselves, and for every other status but `OK` they raise or throw `TextPolicyError` with the status in its `status`.

| Status | Meaning | Publish |
| --- | --- | --- |
| `OK` from `tp_admit_*` | A decision: `TP_OUTCOME_PASS` with the accepted text, or `TP_OUTCOME_REFUSE` | The accepted text of a pass; nothing for a refusal |
| `INPUT_TOO_LARGE` | The input is longer than the input cap and was not read | Nothing |
| `OUTPUT_CAPACITY`, `STORAGE_CAPACITY` | The call needed a larger output or storage cap | Nothing |
| `ALLOCATION_FAILED`, `INTERNAL_ERROR` | The call stopped | Nothing |
| `INVALID_ARGUMENT` | A null or misaligned pointer, an unknown constant, or a value out of range | Nothing; fix the call |
| `UNSUPPORTED` | An edition, rule, pack or preset this build does not know; native UTF-16 passed to `*_bytes`; the accepted text of a refusal; or an incompatible library or inspection | Nothing |
| `POLICY_ERROR` | A refused policy string or builder settings | No policy was made |
| `BUFFER_TOO_SMALL` | A JSON writer's buffer is too small; `*out_len` holds the size needed | Retry with that size |

A malformed input is a decision, not an error: admission refuses it at `ingress` with an `invalid_encoding` violation, and inspection returns `TP_INSPECTION_INVALID_ENCODING`. A cap that is too small never changes a decision: all caps under which a call completes give the same result. [Failures and deadlines](../text-policy/docs/guarantees.md#failures-and-deadlines)

## What stays fixed

Two interfaces carry separate versions.

- **Admission, ABI 4, stable.** Policies, builders, editions, caps, admission and its record. Within one ABI version the functions, structs, constants and the meaning of every record member stay as written in the header. A later release may add record members, and a reader ignores members it does not know. Call `tp_abi_version()` before any other function and stop unless it equals `TP_ABI_VERSION`; the bindings check it when they load the library and raise or throw `UNSUPPORTED`.
- **Inspection, experimental.** Its request layout has its own version, `TP_INSPECTION_ABI_VERSION` (1), and its results a format tag, `inspection-experimental-2`, which every result carries in `format`. Either can change in any release. Before inspecting, compare `tp_inspection_abi_version()` with the version you write and `tp_inspection_format()` with the tag you read. The bindings check both before each inspection and raise or throw `UNSUPPORTED` without calling the library's inspection; admission keeps working.

The library reads only the leading `uint32_t version` of an inspection request until it knows the layout, and refuses any other version with `UNSUPPORTED`, so a request written for another layout is never misread.

Four identities answer four questions, and none stands in for another: the ABI version says how to make a call, the inspection format how to read an inspection, the edition which Unicode data applies, and the pinned policy what admission does.

## Size the caps

`tp_options_t` caps one call in bytes: the input, the output and the working storage. Size it once from the longest input the field takes, never from the value at hand, with `tp_options_for_max_input(M)` (`Options.for_max_input` in Python, `Options.forMaxInput` in JavaScript). With `B = min(M, 4294967295)`:

| Cap | Default | At `M` = 512 KiB |
| --- | --- | --- |
| Input | `B` bytes | 512 KiB |
| Output: the UTF-8 length of each text the call produces | `min(4B, 4294967295)` bytes | 2 MiB |
| Working storage held at once | `72B + 65536` bytes | 36.0625 MiB |

- **UTF-16 input** counts two input-cap bytes per code unit, a JavaScript string or Python `str` included.
- **The ceiling.** Input and output caps above 4,294,967,295 count as 4,294,967,295, the most this implementation addresses, and a longer input is refused unread. Policy length limits are not narrowed to it.
- **Refused before copying.** The bindings check the input cap before they copy the input.
- **Outside the storage cap:** the 64 refusal witnesses, the diagnostic, which is at most the output cap, and kept inspection detail, which its own counts bound. An inspection's scalar table collects the distinct scalars in a fixed 139,264-byte set, so asking for it never makes a completing inspection fail with `STORAGE_CAPACITY`.
- **Not counted:** allocator overhead, the overlap while a buffer grows, your buffers and the input itself, JSON output, copies a binding makes, and runtime overhead such as WebAssembly memory growing in steps. WebAssembly memory never shrinks.

A zeroed `tp_options_t` refuses every non-empty input. [Enforced limits](../text-policy/docs/guarantees.md#enforced-limits)

## Where ranges point

Every range is a half-open pair `[start, end]` in the units of the text it points into, as the caller holds it: input locations (violations, repair sources, a consumed signature, inspection locations) in the input as passed, and a repair's `surviving` in the accepted text as returned. Only a repair's `before` always counts UTF-8 bytes, of a repair pass's input, which the caller never holds. A pass's record names the input's unit in `ingress.offset_unit`; a refusal's record has no `ingress`, and its ranges count in the unit of the input as passed, as listed below.

- **C:** bytes of a byte input and UTF-16 code units of `tp_*_utf16`; `surviving` in UTF-8 bytes of the accepted text.
- **Python:** code points of a `str`, the indices `value[start:end]` takes (`offset_unit` is `code_points`), and bytes of `bytes` (code units for `utf-16-native`); `surviving` in code points of the accepted `str`.
- **JavaScript:** UTF-16 code units of a string, the indices `value.slice(start, end)` takes, and bytes of a `Uint8Array` (code units for `utf-16-native`); `surviving` in code units of the accepted string.

[Coordinate units](../text-policy/spec/core-1.md#coordinate-units)

## The admission record

`tp_admission_json()` writes canonical JSON (RFC 8785): sorted keys, no whitespace, UTF-8 strings, integers only. The bindings give the same members: Python as `Accepted(text, counts, ingress, repairs)` or `Refused(at, counts, violations, diagnostic)` holding dicts and lists, JavaScript as one object with `outcome`, and `text` for a pass.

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

An inspection counts what a text contains under one edition, with no policy and no repairs. It reads the text as given: a leading U+FEFF is text, and `consumed_signature` is always null. The format `inspection-experimental-2` defines everything below. Python returns `Inspection` or `InvalidEncoding` with these members, JavaScript one object with `outcome` added.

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
{"characters":D, "counts":C, "features":[{"count":N, "feature":"id"}, ...], "format":"inspection-experimental-2",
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
{"error":E, "format":"inspection-experimental-2", "location":{"kind":"exact", "span":[S,E]}}
```

Nothing is counted. `error` and `location` are as in an admission's `invalid_encoding` violation.

## Handles and ownership

| What | Owner | Valid until | Free with |
| --- | --- | --- | --- |
| `TpPolicy *` | caller | freed | `tp_policy_free()` |
| `TpPolicyBuilder *` | caller | freed | `tp_policy_builder_free()` |
| `TpAdmission *` | caller | freed | `tp_admission_free()` |
| `TpInspection *` | caller | freed | `tp_inspection_free()` |
| `tp_policy_string()` bytes | the policy | `tp_policy_free(policy)` | borrowed |
| `tp_admission_accepted_utf8()` bytes | the admission | `tp_admission_free(admission)` | borrowed |
| `tp_inspection_format()` bytes | the library | the library is unloaded | borrowed |
| JSON from `*_json()` | caller | your buffer | yours |
| Input buffers | caller | the call returns | yours |

- A result owns its text, so the input and the policy can be freed or reused once the call returns. `NULL` is a safe no-op for every free function. Borrowed bytes have no NUL terminator.
- Inputs are pointer and length and may contain NUL bytes. A pointer may be `NULL` only when its length is zero, and UTF-16 units must be 2-byte aligned.
- A JSON writer measures its JSON and writes all of it or nothing: call it with no buffer to get the length, then with a buffer of that length. Writers allocate nothing.
- Discriminants are `uint32_t` constants, never C enums, and zero is never valid: an outcome of 0 is `TP_OUTCOME_INVALID`, and a zero action, unit or BOM mode is `INVALID_ARGUMENT`.
- A `TpPolicy` is immutable and can be shared across threads; free it after every use has returned. A builder, an admission or an inspection belongs to one thread at a time.
- WebAssembly hosts allocate with `tp_wasm_alloc(size)`, which returns 8-byte aligned memory, a non-null sentinel for size 0, or `NULL`, and free with `tp_wasm_dealloc(ptr, size)`. Any call can grow memory, so take views of `memory.buffer` again after each call.

## Binding details

### Python

- **Loading.** The binding loads the library named by `TEXT_POLICY_LIB`, else the one installed beside the module, else a build in this repository's Cargo target directory; `lib_path=` on any entry point chooses one. A library of another ABI raises `TextPolicyError` with `Status.UNSUPPORTED` before any other call.
- **Values.** `admit` and `inspect` take a `str`, or `bytes`, `bytearray` or `memoryview` with `encoding="utf-8"` (the default), `"utf-16-le"`, `"utf-16-be"` or `"utf-16-native"`. Arguments of the wrong type raise `TypeError`.
- **Malformed `str`.** Every surrogate code point in a `str` is unpaired, even a high one followed by a low one: the first is refused at `ingress` as `unpaired_high_surrogate` or `unpaired_low_surrogate`, located at that code point. A pair is not joined, because the accepted text would then differ from the `str` with no repair record.
- **Integers.** `Options.for_max_input` takes 0 to 2^64 − 1, kept amounts 0 to 2^32 − 1 and length limits 0 to 2^64 − 1, outside which the binding raises `INVALID_ARGUMENT`; a limit above 2^53 − 1 makes the policy `POLICY_ERROR`.
- **Results.** `Accepted`, `Refused`, `Inspection` and `InvalidEncoding` are frozen dataclasses with an `outcome` class attribute. A policy is freed by `with`, `close()` or garbage collection.

### JavaScript

- **Loading.** `loadTextPolicy(source)` takes the module's bytes, a `Response`, a `WebAssembly.Module`, or a path or URL, and with no argument loads `text_policy_ffi.wasm` beside the binding. It runs in Node.js and in browsers. A module of another ABI is rejected with `STATUS_UNSUPPORTED`.
- **Values.** `admit` and `inspect` take a string, or a `Uint8Array` with `encoding: "utf-8"` (the default), `"utf-16-le"`, `"utf-16-be"` or `"utf-16-native"`.
- **Malformed strings.** A lone surrogate is passed as it is and refused at `ingress`, located at its code unit.
- **Integers.** Caps and length limits take a non-negative safe integer or a BigInt up to 2^64 − 1, and kept amounts 0 to 2^32 − 1. `Options.forMaxInput` returns numbers. No integer in a record exceeds 2^53 − 1, so `JSON.parse` reads every one exactly; a limit's `bound` can reach that value.
- **Results.** Plain objects: `outcome` is `OUTCOME_PASS` or `OUTCOME_REFUSE` for an admission, `INSPECTION_COMPLETE` or `INSPECTION_INVALID_ENCODING` for an inspection. A policy has no finalizer: call `dispose()`.

## Build from source

```sh
cargo build -p text-policy-ffi --release --locked --offline
cargo build -p text-policy-ffi --target wasm32-unknown-unknown --release --locked --offline
```

The first gives `target/release/libtext_policy_ffi.so` and `.a`, the second `target/wasm32-unknown-unknown/release/text_policy_ffi.wasm`. Each edition the library can install is a Cargo feature, and `edition-u18` is the default. A build that pins one edition enables only its feature (`--no-default-features --features edition-u18`) and carries no other edition's data. Each binding is one file: [text_policy.py](bindings/python/text_policy.py) and [text-policy.mjs](bindings/js/text-policy.mjs).

To try the bindings in a browser, serve the repository root (for example `uv run --offline --no-project python -I -m http.server 8000`) and open `/text-policy-ffi/bindings/js/demo.html`.

[C header](include/text_policy.h) · [ABI tests](tests/ffi_abi.rs) · [Python tests](bindings/python/test_text_policy.py) · [JavaScript tests](bindings/js/test.mjs) · [Specification index](../text-policy/spec/README.md)
