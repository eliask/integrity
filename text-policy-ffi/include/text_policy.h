#ifndef TEXT_POLICY_H
#define TEXT_POLICY_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * text-policy C11 ABI (version 2)
 *
 * Two operations: admission (`tp_admit_*`) asks whether a policy accepts a
 * text, and gives the accepted text or every violation at the first stage
 * that fails; inspection (`tp_inspect_*`) counts what a text contains under
 * one edition, with no policy. Each takes bytes in a declared encoding or
 * native UTF-16 code units, and gives an owned result handle.
 *
 * Design invariants:
 * - Zero C `enum` types: all status, outcome, encoding, action, unit, BOM and
 *   policy error discriminants use fixed-width `uint32_t` typedefs with
 *   explicit `#define` constants. Zero values fail closed: an outcome of `0`
 *   is invalid, a zero action, unit or BOM mode is
 *   `TP_STATUS_INVALID_ARGUMENT`, and a zeroed `tp_options_t` returns
 *   `TP_STATUS_INPUT_TOO_LARGE` for any non-empty input.
 * - Resource caps: `tp_options_t` caps the input, the output and the working
 *   storage of one call. An input longer than its cap (counting 2 bytes per
 *   UTF-16 code unit) is not read: the call returns
 *   `TP_STATUS_INPUT_TOO_LARGE` before decoding or copying anything. A call
 *   that needs more output or storage than its cap returns
 *   `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY` and no result;
 *   a failed allocation returns `TP_STATUS_ALLOCATION_FAILED`. A call that
 *   returns `TP_STATUS_OK` has read the whole input.
 * - Result handles give their outcome, and an admission that passes its
 *   accepted UTF-8 bytes, directly. Everything else comes from one JSON
 *   export per handle (`tp_admission_json()`, `tp_inspection_json()`), whose
 *   records are the ones the inspector and the debugger write too
 *   (`text-policy/src/records.rs`): canonical JSON (RFC 8785) with keys in
 *   sorted order, and locations as half-open `[start,end]` pairs in the
 *   input's own units: bytes, or UTF-16 code units for `tp_*_utf16()`.
 * - JSON writers measure their output before writing it: a buffer too small
 *   for all of it gets `TP_STATUS_BUFFER_TOO_SMALL`, the needed length in
 *   `*out_len` and no bytes. They allocate nothing.
 * - Pointer-and-length inputs allow embedded NUL bytes. Output byte slices and
 *   UTF-8 buffers are exact byte ranges without implicit NUL termination.
 * - Thread safety:
 *   - `TpPolicy` is immutable and safe to share across threads (`Send + Sync`),
 *     provided `tp_policy_free()` is called only after all concurrent uses
 *     complete.
 *   - `TpPolicyBuilder` is a single-owner mutable handle; do not use one
 *     builder from several threads at once.
 *   - `TpAdmission` and `TpInspection` are single-owner read-only handles; do
 *     not free one concurrently with accessors, and do not share one across
 *     threads without external synchronization.
 * - Borrowed slice lifetimes:
 *   - Pointers returned by `tp_policy_string()` remain valid until
 *     `tp_policy_free(policy)`.
 *   - Pointers returned by `tp_admission_accepted_utf8()` remain valid until
 *     `tp_admission_free(admission)`.
 *   - Caller input buffers need only remain valid for the duration of the
 *     call; result handles own their text independently of the input and of
 *     the policy.
 * - WebAssembly linear memory:
 *   - `tp_wasm_alloc()` returns an 8-byte aligned pointer (or a valid
 *     non-null 8-byte aligned sentinel for `size == 0`) and returns `NULL` on
 *     overflow or allocation failure without aborting.
 *   - Hosts must re-read WASM linear-memory views after any call that may grow
 *     WASM memory.
 */

#define TP_ABI_VERSION UINT32_C(3)

typedef uint32_t tp_status_t;
#define TP_STATUS_OK UINT32_C(0)
#define TP_STATUS_INVALID_ARGUMENT UINT32_C(1)
#define TP_STATUS_POLICY_ERROR UINT32_C(2)
#define TP_STATUS_ALLOCATION_FAILED UINT32_C(3)
#define TP_STATUS_BUFFER_TOO_SMALL UINT32_C(4)
#define TP_STATUS_UNSUPPORTED UINT32_C(5)
#define TP_STATUS_INTERNAL_ERROR UINT32_C(6)
#define TP_STATUS_INPUT_TOO_LARGE UINT32_C(7)
#define TP_STATUS_OUTPUT_CAPACITY UINT32_C(8)
#define TP_STATUS_STORAGE_CAPACITY UINT32_C(9)

/* The outcome of an admission. */
typedef uint32_t tp_outcome_t;
#define TP_OUTCOME_INVALID UINT32_C(0)
#define TP_OUTCOME_PASS UINT32_C(1)
#define TP_OUTCOME_REFUSE UINT32_C(2)

/* The outcome of an inspection: counted, or nothing counted because the input is malformed. */
typedef uint32_t tp_inspection_outcome_t;
#define TP_INSPECTION_INVALID UINT32_C(0)
#define TP_INSPECTION_COMPLETE UINT32_C(1)
#define TP_INSPECTION_INVALID_ENCODING UINT32_C(2)

typedef uint32_t tp_encoding_t;
#define TP_ENCODING_UTF8 UINT32_C(1)
#define TP_ENCODING_UTF16_NATIVE UINT32_C(2)
#define TP_ENCODING_UTF16_LE UINT32_C(3)
#define TP_ENCODING_UTF16_BE UINT32_C(4)

typedef uint32_t tp_action_t;
#define TP_ACTION_PERMIT UINT32_C(1)
#define TP_ACTION_REJECT UINT32_C(2)
#define TP_ACTION_REPAIR UINT32_C(3)

typedef uint32_t tp_unit_t;
#define TP_UNIT_BYTES UINT32_C(1)
#define TP_UNIT_SCALARS UINT32_C(2)
#define TP_UNIT_UTF16 UINT32_C(3)
#define TP_UNIT_GRAPHEMES UINT32_C(4)

typedef uint32_t tp_bom_t;
#define TP_BOM_TEXT UINT32_C(1)
#define TP_BOM_STRIP UINT32_C(2)

/* What is wrong with a policy string that `tp_policy_parse()` refuses. */
typedef uint32_t tp_policy_error_kind_t;
/* The bytes do not match the grammar. */
#define TP_POLICY_ERROR_INVALID_SYNTAX UINT32_C(1)
/* A version marker other than `tp1`. */
#define TP_POLICY_ERROR_UNSUPPORTED_VERSION UINT32_C(2)
/* A well-formed edition ID that this build does not install. */
#define TP_POLICY_ERROR_UNSUPPORTED_EDITION UINT32_C(3)
/* A well-formed preset, pack or rule ID that the catalogue does not define. */
#define TP_POLICY_ERROR_UNKNOWN_ID UINT32_C(4)
/* A pack or setting appears twice. */
#define TP_POLICY_ERROR_DUPLICATE UINT32_C(5)
/* A setting that changes nothing, such as `bom=text`. */
#define TP_POLICY_ERROR_REDUNDANT_SETTING UINT32_C(6)
/* A valid policy spelled differently from its pinned string. */
#define TP_POLICY_ERROR_NONCANONICAL UINT32_C(7)
/* The checksum does not match the body. */
#define TP_POLICY_ERROR_CHECKSUM_MISMATCH UINT32_C(8)
/* A short form carries a checksum. */
#define TP_POLICY_ERROR_UNEXPECTED_CHECKSUM UINT32_C(9)
/* A rule set to `repair` has no repair. */
#define TP_POLICY_ERROR_NO_REPAIR UINT32_C(10)
/* A minimum exceeds its maximum. */
#define TP_POLICY_ERROR_CONFLICTING_LIMITS UINT32_C(11)
/* An integer exceeds 9007199254740991. */
#define TP_POLICY_ERROR_INTEGER_OUT_OF_RANGE UINT32_C(12)
/* The definition needs a crate feature that this build leaves out. */
#define TP_POLICY_ERROR_FEATURE_DISABLED UINT32_C(13)

/*
 * Caps for one call, in bytes: the input (2 bytes per UTF-16 code unit), the
 * UTF-8 length of each text the call produces (the decoded text of a UTF-16
 * input and each repaired or accepted text) and the working storage the call
 * holds at once.
 */
typedef struct tp_options_t {
    uint64_t input_bytes;
    uint64_t output_bytes;
    uint64_t storage_bytes;
} tp_options_t;

/* A refused policy string: the kind of defect and the half-open byte range that shows it. */
typedef struct tp_policy_error_t {
    tp_policy_error_kind_t kind;
    uint64_t start;
    uint64_t end;
} tp_policy_error_t;

/*
 * What an inspection counts and keeps besides its counts. Scalar properties
 * and scripts are always counted. The matches of a rule are counted when
 * `every_rule` is nonzero, or when the `rules_len` bytes at `rules` list its
 * ID, comma-separated as in `controls@1,bidi-controls@1`; `invisibles@1` also
 * counts its exemptions. `packs` nonzero counts each pack's repertoire
 * matches. A rule ID this build does not know gives `TP_STATUS_UNSUPPORTED`,
 * and `every_rule` with a list `TP_STATUS_INVALID_ARGUMENT`. Each matcher
 * selected runs over the whole text.
 *
 * The occurrences of the counted rules, packs and exemptions can be kept: at
 * most `occurrences` in all, the first by feature in vocabulary order (rules,
 * then packs, then exemptions) and then by location, and at most
 * `occurrences_per_feature` of each feature. `characters` keeps that many
 * characters with an inspection class, in text order; `skip_plain_whitespace`
 * nonzero leaves U+0020 and U+000A out of them. `script_characters` nonzero
 * lists, under each Script_Extensions value, its distinct scalars, keeping the
 * lowest `script_characters` of the whole text. A zeroed request counts
 * properties and scripts only and keeps no detail. Counts never depend on what
 * is kept.
 */
typedef struct tp_inspection_request_t {
    const uint8_t *rules;
    size_t rules_len;
    uint32_t occurrences;
    uint32_t occurrences_per_feature;
    uint32_t characters;
    uint32_t script_characters;
    uint8_t every_rule;
    uint8_t packs;
    uint8_t skip_plain_whitespace;
} tp_inspection_request_t;

typedef struct TpPolicy TpPolicy;
typedef struct TpPolicyBuilder TpPolicyBuilder;
typedef struct TpAdmission TpAdmission;
typedef struct TpInspection TpInspection;

/* Return the ABI version implemented by this library (`TP_ABI_VERSION`). */
uint32_t tp_abi_version(void);

/*
 * Write a canonical JSON array of the editions this build installs, oldest first,
 * `[{"digest":...,"id":...},...]`, into `out_buf` (up to `out_cap` bytes), storing the
 * required byte length in `*out_len`. A policy or an inspection can name every listed
 * edition and no other. Returns `TP_STATUS_BUFFER_TOO_SMALL` if `out_cap < *out_len`.
 */
tp_status_t tp_editions_json(uint8_t *out_buf, size_t out_cap, size_t *out_len);

/*
 * Populate `*out_options` with the default caps for inputs up to
 * `max_input_bytes`: enough output and storage that every such input gets its
 * result. Size it from what the application accepts, never from an untrusted
 * input's own length.
 */
tp_status_t tp_options_for_max_input(uint64_t max_input_bytes, tp_options_t *out_options);

/*
 * Parse a pinned policy string, `tp1:EDITION:REPERTOIRE[:SETTINGS]:CHECK`, as
 * `tp_policy_string()` writes it. Every other spelling is refused, including a
 * short form such as `prose@1:any`; build a policy with `tp_policy_builder_*`
 * instead.
 *
 * On success, writes an owned handle to `*out_policy`, zeroes `*out_error`
 * (if non-null), sets `*err_len` to 0 (if non-null), and returns
 * `TP_STATUS_OK`.
 * On a refused string, sets `*out_policy = NULL`, writes the kind of defect and
 * its byte range in the input to `*out_error` (when non-null), writes up to
 * `err_cap` bytes of diagnostic text into `err_buf` (when non-null), writes the
 * full diagnostic byte length to `*err_len` (when non-null), and returns
 * `TP_STATUS_POLICY_ERROR` without leaking memory. The diagnostic names the
 * defect and ends with its byte range, `(bytes START..END)`.
 */
tp_status_t tp_policy_parse(
    const uint8_t *str_ptr,
    size_t str_len,
    TpPolicy **out_policy,
    tp_policy_error_t *out_error,
    uint8_t *err_buf,
    size_t err_cap,
    size_t *err_len
);

/* Free a policy handle (`NULL` is a safe no-op). */
void tp_policy_free(TpPolicy *policy);

/*
 * Borrow the pinned `tp1:` policy string for `policy`, with its edition and
 * checksum. Two policies are equal when their strings are equal. Valid until
 * `tp_policy_free(policy)`.
 */
tp_status_t tp_policy_string(
    const TpPolicy *policy,
    const uint8_t **out_ptr,
    size_t *out_len
);

/*
 * Policy builder. Start one under an edition, set what the policy needs, then
 * build it:
 *
 *     TpPolicyBuilder *b = NULL;
 *     tp_policy_builder_new((const uint8_t *)"u18.0.0-e18.0-cldr49-r1", 23, &b);
 *     tp_policy_builder_preset(b, (const uint8_t *)"prose@1", 7);
 *     tp_policy_builder_action(b, (const uint8_t *)"emoji@1", 7, TP_ACTION_REJECT);
 *     tp_policy_builder_repertoire_any(b);
 *     tp_policy_builder_limit(b, TP_UNIT_GRAPHEMES, 0, 0, 1, 80);
 *     tp_policy_builder_build(b, &policy, err_buf, sizeof err_buf, &err_len);
 *     tp_policy_builder_free(b);
 *
 * Each setter replaces what it sets and returns `TP_STATUS_OK`,
 * `TP_STATUS_INVALID_ARGUMENT` for a `NULL` builder or an unknown constant, or
 * `TP_STATUS_UNSUPPORTED` for an ID this build does not know. A refused call
 * leaves the builder unchanged. IDs are pointer-and-length byte strings.
 */

/*
 * Start a builder under the installed edition whose ID is the `edition_len`
 * bytes at `edition_ptr`, with no rules, no repertoire, no limits and a leading
 * U+FEFF kept as text. Returns `TP_STATUS_UNSUPPORTED` for an edition this build
 * does not install. On success, `*out_builder` receives an owned handle; free it
 * with `tp_policy_builder_free()`.
 */
tp_status_t tp_policy_builder_new(
    const uint8_t *edition_ptr,
    size_t edition_len,
    TpPolicyBuilder **out_builder
);

/* Replace the whole rule map with the expansion of a preset such as `prose@1` or `label@1`. */
tp_status_t tp_policy_builder_preset(
    TpPolicyBuilder *builder,
    const uint8_t *preset_ptr,
    size_t preset_len
);

/* Set one rule's action. `TP_ACTION_PERMIT` removes the rule from the policy. */
tp_status_t tp_policy_builder_action(
    TpPolicyBuilder *builder,
    const uint8_t *rule_ptr,
    size_t rule_len,
    tp_action_t action
);

/* Allow every character: the repertoire `any`. */
tp_status_t tp_policy_builder_repertoire_any(TpPolicyBuilder *builder);

/*
 * Add a pack such as `latin@1` to the repertoire; the first pack replaces an
 * unrestricted repertoire. A policy needs a repertoire: call this or
 * `tp_policy_builder_repertoire_any()` before building.
 */
tp_status_t tp_policy_builder_repertoire_pack(
    TpPolicyBuilder *builder,
    const uint8_t *pack_ptr,
    size_t pack_len
);

/*
 * Set the inclusive length bounds for `unit`: `min` applies when `has_min` is
 * nonzero and `max` when `has_max` is nonzero. Neither removes the limit; an
 * explicit zero stays a bound. Bounds above 9007199254740991 or a minimum above
 * the maximum are refused when building.
 */
tp_status_t tp_policy_builder_limit(
    TpPolicyBuilder *builder,
    tp_unit_t unit,
    uint8_t has_min,
    uint64_t min,
    uint8_t has_max,
    uint64_t max
);

/*
 * Set byte-order-mark handling: `TP_BOM_TEXT` keeps a leading U+FEFF as text;
 * `TP_BOM_STRIP` removes an exact initial signature of the declared encoding.
 */
tp_status_t tp_policy_builder_bom(TpPolicyBuilder *builder, tp_bom_t bom);

/*
 * Build a policy from the builder's settings. The builder stays owned by the
 * caller and can build again. A policy it cannot make (no repertoire, a rule
 * set to repair that has no repair, a minimum above its maximum, a bound out of
 * range, or a definition this build's features leave out) sets
 * `*out_policy = NULL`, writes a diagnostic as `tp_policy_parse()` does, and
 * returns `TP_STATUS_POLICY_ERROR`.
 */
tp_status_t tp_policy_builder_build(
    const TpPolicyBuilder *builder,
    TpPolicy **out_policy,
    uint8_t *err_buf,
    size_t err_cap,
    size_t *err_len
);

/* Free a policy builder handle (`NULL` is a safe no-op). */
void tp_policy_builder_free(TpPolicyBuilder *builder);

/*
 * Admit raw encoded bytes (`TP_ENCODING_UTF8`, `TP_ENCODING_UTF16_LE`, or
 * `TP_ENCODING_UTF16_BE`) under `policy`. Passing `TP_ENCODING_UTF16_NATIVE`
 * returns `TP_STATUS_UNSUPPORTED`; use `tp_admit_utf16()` for native code units.
 *
 * `input_ptr` may be `NULL` only when `input_len == 0`. `options` caps the
 * call. `diagnostic` nonzero asks a refusal at the candidate or the output to
 * keep the refused text at that stage in its JSON; one longer than the output
 * cap is left out. It is never accepted text.
 * On success, `*out_admission` receives an owned handle whose outcome is
 * `TP_OUTCOME_PASS` or `TP_OUTCOME_REFUSE`. A cap the call needs more than
 * returns its status (`TP_STATUS_INPUT_TOO_LARGE`, `TP_STATUS_OUTPUT_CAPACITY`
 * or `TP_STATUS_STORAGE_CAPACITY`) with `*out_admission = NULL`.
 */
tp_status_t tp_admit_bytes(
    const TpPolicy *policy,
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    const tp_options_t *options,
    uint8_t diagnostic,
    TpAdmission **out_admission
);

/*
 * Admit native-endian UTF-16 code units (`units_ptr` must be 2-byte aligned
 * when `units_len > 0`; a lone surrogate is refused at ingress, located in
 * code units). `units_ptr` may be `NULL` only when `units_len == 0`. The other
 * arguments and the results follow `tp_admit_bytes()`.
 */
tp_status_t tp_admit_utf16(
    const TpPolicy *policy,
    const uint16_t *units_ptr,
    size_t units_len,
    const tp_options_t *options,
    uint8_t diagnostic,
    TpAdmission **out_admission
);

/* Free an admission handle (`NULL` is a safe no-op). */
void tp_admission_free(TpAdmission *admission);

/* Return the outcome, or `TP_OUTCOME_INVALID` if `admission == NULL`. */
tp_outcome_t tp_admission_outcome(const TpAdmission *admission);

/*
 * Borrow the accepted UTF-8 text (`TP_OUTCOME_PASS` only).
 * Returns `TP_STATUS_UNSUPPORTED` (and sets `*out_ptr = NULL`, `*out_len = 0`)
 * for a refusal. Valid until `tp_admission_free(admission)`.
 */
tp_status_t tp_admission_accepted_utf8(
    const TpAdmission *admission,
    const uint8_t **out_ptr,
    size_t *out_len
);

/*
 * Write the admission as canonical JSON into `out_buf`.
 *
 * A pass is `{"counts":C,"ingress":I,"repairs":[R,...]}`:
 * - `C`, the lengths of the accepted text:
 *   `{"bytes":N,"graphemes":N,"scalars":N,"utf16_units":N}`.
 * - `I`, the input's form: `{"consumed_signature":[S,E]|null,
 *   "encoding":"utf-8"|"utf-16le"|"utf-16be"|"utf-16",
 *   "offset_unit":"bytes"|"utf16_units"}`.
 * - Each repair in repair order: `{"before":[S,E],"impact":"spelling"|"layout"|
 *   "discarded_whitespace","replacement":"...","rule":"cr@1","source":L,
 *   "surviving":[S,E]|null}`. `before` counts UTF-8 bytes of the repair pass's
 *   input, `surviving` UTF-8 bytes of the accepted text, and `source` locates
 *   what it replaced in the input.
 *
 * A refusal is `{"at":P,"counts":[{"count":N,"subject":S},...],"diagnostic":D,
 * "violations":{"items":[V,...],"total":N,"truncated":false}}`:
 * - `P`, the stage that failed: `{"stage":"ingress"|"candidate"|"output"}`, or
 *   `{"rule":"id","stage":"repair"}` for a repair pass.
 * - The exact number of violations of each subject, in catalogue order. A
 *   subject is `{"kind":"rule","rule":"id"}`, `{"kind":"repertoire"}`,
 *   `{"direction":"max"|"min","kind":"limit","unit":"bytes"}` or
 *   `{"kind":"encoding"}`.
 * - `D`, `{"at":P,"text":"..."}`, the refused text at the failing stage, only
 *   when requested and kept.
 * - The first 64 violations, ordered by where they start and then end in the
 *   input, then in catalogue order, with length limits last; `total` counts
 *   them all. A violation is `{"at":P,"location":L,"reason":R}`, and a reason
 *   `{"kind":"rule","match":M,"rule":"id"}`, `{"kind":"repertoire","match":M}`,
 *   `{"cause":"still_matches"|"changes_grapheme_segmentation",
 *   "kind":"repair_conflict","rule":"id"}`, `{"actual":N,"bound":N,
 *   "direction":"max"|"min","kind":"limit","unit":"bytes"}` or
 *   `{"error":"invalid_utf8","kind":"invalid_encoding"}`.
 * - A match `M` is what a rule found, such as
 *   `{"classes":["White_Space"],"kind":"scalar","name":"NO-BREAK SPACE","scalar":160}`:
 *   `name` is the Unicode name of a match of one character, otherwise a
 *   description of the kind.
 *
 * A location `L` is `{"kind":"exact","span":[S,E]}`,
 * `{"kind":"disjoint","spans":[[S,E],...]}`, `{"kind":"covering","span":[S,E]}`
 * or `{"kind":"whole_field"}`; a repair's source can also be an insertion,
 * `{"affinity":"left"|"right","kind":"inserted","offset":O}`.
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` (with the required length in `*out_len`)
 * and no bytes if `out_cap < *out_len`.
 */
tp_status_t tp_admission_json(
    const TpAdmission *admission,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Inspect raw encoded bytes under the installed edition whose ID is the
 * `edition_len` bytes at `edition_ptr`: count what the strictly decoded text
 * contains, with no repairs and no policy. Encodings and `input_ptr` follow
 * `tp_admit_bytes()`. `request` says what to count and keep, and `options`
 * caps the call with the statuses of an admission. Returns
 * `TP_STATUS_UNSUPPORTED` for an edition this build does not install or a rule
 * ID it does not know. On success, `*out_inspection` receives an owned handle.
 */
tp_status_t tp_inspect_bytes(
    const uint8_t *edition_ptr,
    size_t edition_len,
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    const tp_inspection_request_t *request,
    const tp_options_t *options,
    TpInspection **out_inspection
);

/* `tp_inspect_bytes()` for native-endian UTF-16 code units, as in `tp_admit_utf16()`. */
tp_status_t tp_inspect_utf16(
    const uint8_t *edition_ptr,
    size_t edition_len,
    const uint16_t *units_ptr,
    size_t units_len,
    const tp_inspection_request_t *request,
    const tp_options_t *options,
    TpInspection **out_inspection
);

/* Free an inspection handle (`NULL` is a safe no-op). */
void tp_inspection_free(TpInspection *inspection);

/* Return the outcome, or `TP_INSPECTION_INVALID` if `inspection == NULL`. */
tp_inspection_outcome_t tp_inspection_outcome(const TpInspection *inspection);

/*
 * Write the inspection as canonical JSON into `out_buf`.
 *
 * A complete inspection is `{"characters":D,"counts":C,"features":[F,...],
 * "ingress":I,"occurrences":D,"scripts":[{"scalars":N,"scripts":[{"code":"Arab",
 * "name":"Arabic"},...]},...]}`,
 * with `C`, `I`, `L` and `M` as in `tp_admission_json()`:
 * - `features` lists each counted feature with a nonzero count,
 *   `{"count":N,"feature":"rule/invisibles@1"}`, by its stable ID in vocabulary
 *   order.
 * - `scripts` has one entry per whole `Script_Extensions` value, most scalars
 *   first: a character several scripts share, such as the Arabic comma, counts
 *   once under the set of them. Each script gives its ISO 15924 `code` and its
 *   UCD `name`. Common, Inherited and Unknown scalars are not counted.
 * - A detail list `D` is `{"items":[...],"total":N,"truncated":false}`: what
 *   the request kept, how many there are in all, and whether some were left
 *   out. An occurrence is `{"feature":"rule/id","location":L,"match":M|null}`
 *   (`null` for an exemption) and a character
 *   `{"classes":["Cf",...],"location":L,"name":"ZERO WIDTH SPACE","scalar":8203}`.
 *
 * An input malformed in its encoding is `{"error":E,"location":L}`, where `E`
 * is `invalid_utf8`, `unpaired_high_surrogate`, `unpaired_low_surrogate` or
 * `odd_utf16_byte_length` and `L` locates the first malformed subsequence.
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` (with the required length in `*out_len`)
 * and no bytes if `out_cap < *out_len`.
 */
tp_status_t tp_inspection_json(
    const TpInspection *inspection,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * WebAssembly linear-memory allocator with 8-byte alignment.
 * For `size == 0`, returns a valid non-null 8-byte aligned sentinel pointer.
 * Returns `NULL` on overflow or allocation failure without aborting.
 */
uint8_t *tp_wasm_alloc(size_t size);

/*
 * Free memory previously returned by `tp_wasm_alloc(size)`.
 * Safe no-op when `ptr == NULL` or `size == 0`.
 */
void tp_wasm_dealloc(uint8_t *ptr, size_t size);

#ifdef __cplusplus
}
#endif

#endif /* TEXT_POLICY_H */
