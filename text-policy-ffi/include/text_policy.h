#ifndef TEXT_POLICY_H
#define TEXT_POLICY_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * text-policy C11 ABI (version 1)
 *
 * Design invariants:
 * - Zero C `enum` types: all status, outcome, encoding, refusal, action, unit
 *   and BOM discriminants use fixed-width `uint32_t` typedefs with explicit
 *   `#define` constants. Zero values fail closed: `TP_OUTCOME_INVALID` is `0`,
 *   a zero action, unit or BOM mode is `TP_STATUS_INVALID_ARGUMENT`, and a
 *   zeroed `tp_options_t` returns `TP_STATUS_INPUT_TOO_LARGE` for any
 *   non-empty input.
 * - Resource caps: `tp_options_t` caps the input, the output and the working
 *   storage of one call. An input longer than its cap (counting 2 bytes per
 *   UTF-16 code unit) is not evaluated: the call returns
 *   `TP_STATUS_INPUT_TOO_LARGE` before decoding or copying anything. A call
 *   that needs more output or storage than its cap returns
 *   `TP_STATUS_OUTPUT_CAPACITY` or `TP_STATUS_STORAGE_CAPACITY` and no result;
 *   a failed allocation returns `TP_STATUS_ALLOCATION_FAILED`. A call that
 *   returns `TP_STATUS_OK` has evaluated the whole input.
 * - JSON writers measure their output before writing it: a buffer too small
 *   for all of it gets `TP_STATUS_BUFFER_TOO_SMALL`, the needed length in
 *   `*out_len` and no bytes.
 * - Pointer-and-length inputs allow embedded NUL bytes. Output byte slices and
 *   UTF-8 buffers are exact byte ranges without implicit NUL termination.
 * - Thread safety:
 *   - `TpPolicy` is immutable and safe to share across threads (`Send + Sync`),
 *     provided `tp_policy_free()` is called only after all concurrent uses
 *     complete.
 *   - `TpPolicyBuilder` is a single-owner mutable handle; do not use one
 *     builder from several threads at once.
 *   - `TpEvaluation` is a single-owner read-only handle; do not call
 *     `tp_evaluation_free()` concurrently with accessors, and do not share an
 *     evaluation handle across threads without external synchronization.
 * - Borrowed slice lifetimes:
 *   - Pointers returned by `tp_policy_string()` remain valid until
 *     `tp_policy_free(policy)`.
 *   - Pointers returned by `tp_evaluation_accepted_utf8()` remain valid until
 *     `tp_evaluation_free(eval)`.
 *   - Caller input buffers passed to `tp_evaluate_bytes()` and
 *     `tp_evaluate_utf16()` need only remain valid for the duration of the
 *     call; `TpEvaluation` owns its decoded/accepted text independently.
 * - WebAssembly linear memory:
 *   - `tp_wasm_alloc()` returns an 8-byte aligned pointer (or a valid
 *     non-null 8-byte aligned sentinel for `size == 0`) and returns `NULL` on
 *     overflow or allocation failure without aborting.
 *   - Hosts must re-read WASM linear-memory views after any call that may grow
 *     WASM memory.
 */

#define TP_ABI_VERSION UINT32_C(1)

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

typedef uint32_t tp_outcome_t;
#define TP_OUTCOME_INVALID UINT32_C(0)
#define TP_OUTCOME_PASS UINT32_C(1)
#define TP_OUTCOME_REFUSE UINT32_C(2)

typedef uint32_t tp_encoding_t;
#define TP_ENCODING_UTF8 UINT32_C(1)
#define TP_ENCODING_UTF16_NATIVE UINT32_C(2)
#define TP_ENCODING_UTF16_LE UINT32_C(3)
#define TP_ENCODING_UTF16_BE UINT32_C(4)

typedef uint32_t tp_refusal_class_t;
#define TP_REFUSAL_NONE UINT32_C(0)
#define TP_REFUSAL_INVALID_ENCODING UINT32_C(1)
#define TP_REFUSAL_RULE UINT32_C(2)
#define TP_REFUSAL_STILL_MATCHES UINT32_C(3)
#define TP_REFUSAL_REPAIR_CONFLICT UINT32_C(4)
#define TP_REFUSAL_MAX_LIMIT UINT32_C(5)
#define TP_REFUSAL_MIN_LIMIT UINT32_C(6)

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

/*
 * Caps for one call, in bytes: the input (2 bytes per UTF-16 code unit), the
 * UTF-8 length of each text the call produces (the decoded text of a UTF-16
 * input and each repaired or accepted text) and the working storage the call
 * holds at once. A refused candidate longer than the output cap is left out.
 */
typedef struct tp_options_t {
    uint64_t input_bytes;
    uint64_t output_bytes;
    uint64_t storage_bytes;
} tp_options_t;

typedef struct tp_report_options_t {
    uint8_t counts;
    uint8_t refused_candidate;
    uint8_t edit_map;
    uint8_t _reserved;
    uint32_t findings;
    uint32_t observations;
} tp_report_options_t;

typedef struct TpPolicy TpPolicy;
typedef struct TpPolicyBuilder TpPolicyBuilder;
typedef struct TpEvaluation TpEvaluation;

/* Return the ABI version implemented by this library (`TP_ABI_VERSION`). */
uint32_t tp_abi_version(void);

/*
 * Write a canonical JSON array of the editions this build installs, oldest first,
 * `[{"digest":...,"id":...},...]`, into `out_buf` (up to `out_cap` bytes), storing the
 * required byte length in `*out_len`. A policy can name every listed edition and no
 * other. Returns `TP_STATUS_BUFFER_TOO_SMALL` if `out_cap < *out_len`.
 */
tp_status_t tp_editions_json(uint8_t *out_buf, size_t out_cap, size_t *out_len);

/*
 * Populate `*out_options` with the default caps for inputs up to
 * `max_input_bytes`: enough output and storage that every such input gets its
 * result. Size it from what the application accepts, never from an untrusted
 * input's own length.
 */
tp_status_t tp_options_for_max_input(uint64_t max_input_bytes, tp_options_t *out_options);

/* Populate `*out_report` with the default report options. */
tp_status_t tp_report_options_default(tp_report_options_t *out_report);

/*
 * Parse a pinned policy string, `tp1:EDITION:REPERTOIRE[:SETTINGS]:CHECK`, as
 * `tp_policy_string()` writes it. Every other spelling is refused, including a
 * short form such as `prose@1:any`; build a policy with `tp_policy_builder_*`
 * instead.
 *
 * On success, writes an owned handle to `*out_policy`, sets `*err_len` to 0
 * (if non-null), and returns `TP_STATUS_OK`.
 * On a refused string, sets `*out_policy = NULL`, writes up to `err_cap` bytes
 * of diagnostic text into `err_buf` (when non-null), writes the full diagnostic
 * byte length to `*err_len` (when non-null), and returns
 * `TP_STATUS_POLICY_ERROR` without leaking memory. The diagnostic names the
 * defect and ends with its byte range in the input, `(bytes START..END)`.
 */
tp_status_t tp_policy_parse(
    const uint8_t *str_ptr,
    size_t str_len,
    TpPolicy **out_policy,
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
 * caller and can build again. Ownership, errors and diagnostics follow
 * `tp_policy_parse()`: a policy without a repertoire, a rule set to repair that
 * has no repair, a minimum above its maximum, a bound out of range or a
 * definition this build's features leave out returns `TP_STATUS_POLICY_ERROR`.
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
 * Evaluate raw encoded bytes (`TP_ENCODING_UTF8`, `TP_ENCODING_UTF16_LE`, or
 * `TP_ENCODING_UTF16_BE`). Passing `TP_ENCODING_UTF16_NATIVE` returns
 * `TP_STATUS_UNSUPPORTED`; use `tp_evaluate_utf16()` for native code units.
 *
 * `input_ptr` may be `NULL` only when `input_len == 0`.
 * `options` caps the call; `report` may be `NULL` to use
 * `tp_report_options_default()`.
 * On success, `*out_eval` receives an owned evaluation handle whose outcome is
 * `TP_OUTCOME_PASS` or `TP_OUTCOME_REFUSE`. A cap the call needs more than
 * returns its status (`TP_STATUS_INPUT_TOO_LARGE`, `TP_STATUS_OUTPUT_CAPACITY`
 * or `TP_STATUS_STORAGE_CAPACITY`) with `*out_eval = NULL`.
 */
tp_status_t tp_evaluate_bytes(
    const TpPolicy *policy,
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    const tp_options_t *options,
    const tp_report_options_t *report,
    TpEvaluation **out_eval
);

/*
 * Evaluate native-endian UTF-16 code units (`units_ptr` must be 2-byte aligned
 * when `units_len > 0`; lone surrogates are strictly refused).
 *
 * `units_ptr` may be `NULL` only when `units_len == 0`. `options`, `report`
 * and the results follow `tp_evaluate_bytes()`.
 */
tp_status_t tp_evaluate_utf16(
    const TpPolicy *policy,
    const uint16_t *units_ptr,
    size_t units_len,
    const tp_options_t *options,
    const tp_report_options_t *report,
    TpEvaluation **out_eval
);

/*
 * Count the scripts that `input` uses, from the Script_Extensions data of the
 * installed edition whose ID is the `edition_len` bytes at `edition_ptr`, and
 * write canonical JSON into `out_buf`:
 * `counts` (`[{"scalars":N,"scripts":[{"code":"Thai","name":"Thai"}]}]`, most
 * scalars first), `edition` (the ID counted with), `encoding` (where a
 * malformed input stops being well formed, or `null`) and `outcome`
 * (`complete` or `invalid-encoding`).
 *
 * Each scalar counts once, under its whole Script_Extensions value: a character
 * several scripts share, such as the Arabic comma, counts under the set of
 * them, never under each. Common, Inherited and Unknown scalars (digits,
 * spaces, most punctuation and accents, unassigned code points) are not
 * counted. `options` caps the input, the decoded text and the storage for the
 * counts, with the statuses of an evaluation.
 *
 * Encodings and `input_ptr` follow `tp_evaluate_bytes()`. Returns
 * `TP_STATUS_UNSUPPORTED` for an edition this build does not install, and
 * `TP_STATUS_BUFFER_TOO_SMALL` with the required length in `*out_len` and no
 * bytes if `out_cap < *out_len`; a second call with a larger buffer recounts
 * and writes the same JSON.
 */
tp_status_t tp_scripts_bytes(
    const uint8_t *edition_ptr,
    size_t edition_len,
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    const tp_options_t *options,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/* `tp_scripts_bytes()` for native-endian UTF-16 code units, as in `tp_evaluate_utf16()`. */
tp_status_t tp_scripts_utf16(
    const uint8_t *edition_ptr,
    size_t edition_len,
    const uint16_t *units_ptr,
    size_t units_len,
    const tp_options_t *options,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/* Free an evaluation handle (`NULL` is a safe no-op). */
void tp_evaluation_free(TpEvaluation *eval);

/* Return the outcome discriminant, or `TP_OUTCOME_INVALID` if `eval == NULL`. */
tp_outcome_t tp_evaluation_outcome(const TpEvaluation *eval);

/*
 * Borrow the accepted UTF-8 text (`TP_OUTCOME_PASS` only).
 * Returns `TP_STATUS_UNSUPPORTED` (and sets `*out_ptr = NULL`, `*out_len = 0`)
 * if the evaluation did not pass. Valid until `tp_evaluation_free(eval)`.
 */
tp_status_t tp_evaluation_accepted_utf8(
    const TpEvaluation *eval,
    const uint8_t **out_ptr,
    size_t *out_len
);

/*
 * Return the refusal class for `TP_OUTCOME_REFUSE`, or `TP_REFUSAL_NONE` for
 * other outcomes or `eval == NULL`.
 */
tp_refusal_class_t tp_evaluation_refusal_class(const TpEvaluation *eval);

/*
 * Write canonical JSON describing the deciding refusal (`TP_OUTCOME_REFUSE`
 * only) into `out_buf`. Includes `class`, `source`, `attribution`, `spans`,
 * and refusal-specific `matcher`/`conflict`/`limit`/`encoding` details; a rule
 * refusal at one character adds its `scalar` and Unicode `name`.
 * Returns `TP_STATUS_UNSUPPORTED` if the outcome is not `TP_OUTCOME_REFUSE`.
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` (with required length in `*out_len`) and
 * no bytes if `out_cap < *out_len`, without mutating the evaluation.
 */
tp_status_t tp_evaluation_refusal_json(
    const TpEvaluation *eval,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Write canonical JSON array of coalesced repair ledger records into `out_buf`.
 * Each record contains `impact`, `original_attribution`, `output_span`,
 * `pass_range`, `replacement`, and `rule`. A too-small buffer gets
 * `TP_STATUS_BUFFER_TOO_SMALL`, the required length and no bytes.
 */
tp_status_t tp_evaluation_ledger_json(
    const TpEvaluation *eval,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Write canonical JSON report into `out_buf`, including `sources`,
 * `consumed_signature`, `counts_state`/`counts`,
 * `findings_state`/`findings`/`omitted_findings`,
 * `observations_state`/`observations`/`omitted_observations`,
 * `edit_map_state`, `limits`, `outcome`, `policy` (its `edition` and
 * `edition_digest`), and `diagnostic_candidate`.
 * Each `*_state` has `kind`: `complete` (lists everything found), `truncated`
 * (kept up to the report options' cap; `omitted_*` counts the rest) or
 * `omitted` (not requested). Each finding and observation has `name`, the Unicode name of its
 * `scalar` (a control's Unicode 1.0 name, or a label such as `PRIVATE USE`),
 * or `null` when it has no single scalar. A styled letter or digit finding
 * gives its compatibility `decomposition_tag` (`<font>`, `<super>`, `<sub>`,
 * `<circle>` or `<square>`); other findings give `null`.
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` (with required length in `*out_len`) and
 * no bytes if `out_cap < *out_len`, without mutating the evaluation.
 */
tp_status_t tp_evaluation_report_json(
    const TpEvaluation *eval,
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
