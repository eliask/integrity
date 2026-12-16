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
 * - Zero C `enum` types: all status, outcome, encoding, exhaustion, refusal,
 *   and projection discriminants use fixed-width `uint32_t` typedefs with
 *   explicit `#define` constants. Zero-initialized structs fail closed
 *   (`TP_OUTCOME_INVALID = 0`, `TP_PROJECTION_INVALID = 0`, and a zeroed
 *   `tp_budget_t` returns `TP_OUTCOME_INCOMPLETE` with
 *   `TP_EXHAUSTION_INPUT_BYTES` for any non-empty input).
 * - Pointer-and-length inputs allow embedded NUL bytes. Output byte slices and
 *   UTF-8 buffers are exact byte ranges without implicit NUL termination.
 * - Thread safety:
 *   - `TpPolicy` is immutable after compilation and safe to share across
 *     threads (`Send + Sync`), provided `tp_policy_free()` is called only after
 *     all concurrent uses complete.
 *   - `TpEvaluation` is a single-owner read-only handle; do not call
 *     `tp_evaluation_free()` concurrently with accessors, and do not share an
 *     evaluation handle across threads without external synchronization.
 * - Borrowed slice lifetimes:
 *   - Pointers returned by `tp_policy_canonical_json()`,
 *     `tp_policy_digest_hex()` and `tp_policy_string()` remain valid until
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

typedef uint32_t tp_outcome_t;
#define TP_OUTCOME_INVALID UINT32_C(0)
#define TP_OUTCOME_PASS UINT32_C(1)
#define TP_OUTCOME_REFUSE UINT32_C(2)
#define TP_OUTCOME_INCOMPLETE UINT32_C(3)

typedef uint32_t tp_encoding_t;
#define TP_ENCODING_UTF8 UINT32_C(1)
#define TP_ENCODING_UTF16_NATIVE UINT32_C(2)
#define TP_ENCODING_UTF16_LE UINT32_C(3)
#define TP_ENCODING_UTF16_BE UINT32_C(4)

typedef uint32_t tp_exhaustion_t;
#define TP_EXHAUSTION_NONE UINT32_C(0)
#define TP_EXHAUSTION_INPUT_BYTES UINT32_C(1)
#define TP_EXHAUSTION_OUTPUT_BYTES UINT32_C(2)
#define TP_EXHAUSTION_WORK UINT32_C(3)
#define TP_EXHAUSTION_WORKING_STORAGE UINT32_C(4)
#define TP_EXHAUSTION_CANCELLED UINT32_C(5)
#define TP_EXHAUSTION_ALLOCATION_FAILED UINT32_C(6)
#define TP_EXHAUSTION_INTERNAL UINT32_C(7)

typedef uint32_t tp_refusal_class_t;
#define TP_REFUSAL_NONE UINT32_C(0)
#define TP_REFUSAL_INVALID_ENCODING UINT32_C(1)
#define TP_REFUSAL_RULE UINT32_C(2)
#define TP_REFUSAL_STILL_MATCHES UINT32_C(3)
#define TP_REFUSAL_REPAIR_CONFLICT UINT32_C(4)
#define TP_REFUSAL_MAX_LIMIT UINT32_C(5)
#define TP_REFUSAL_MIN_LIMIT UINT32_C(6)

typedef uint32_t tp_projection_kind_t;
#define TP_PROJECTION_INVALID UINT32_C(0)
#define TP_PROJECTION_EXACT UINT32_C(1)
#define TP_PROJECTION_AMBIGUOUS UINT32_C(2)
#define TP_PROJECTION_DELETED_LEFT UINT32_C(3)
#define TP_PROJECTION_DELETED_RIGHT UINT32_C(4)
#define TP_PROJECTION_UNAVAILABLE UINT32_C(5)

#define TP_AFFINITY_NONE UINT32_C(0)
#define TP_AFFINITY_LEFT UINT32_C(1)
#define TP_AFFINITY_RIGHT UINT32_C(2)

typedef struct tp_budget_t {
    uint64_t input_bytes;
    uint64_t output_bytes;
    uint64_t working_storage_bytes;
    uint64_t work;
    uint8_t has_optional_work;
    uint8_t has_optional_storage_bytes;
    uint8_t _reserved[6];
    uint64_t optional_work;
    uint64_t optional_storage_bytes;
} tp_budget_t;

typedef struct tp_report_options_t {
    uint8_t counts;
    uint8_t refused_candidate;
    uint8_t edit_map;
    uint8_t _reserved;
    uint32_t findings;
    uint32_t observations;
} tp_report_options_t;

typedef struct tp_projected_span_t {
    tp_projection_kind_t kind;
    uint32_t source_id;
    uint64_t start;
    uint64_t end;
    uint64_t offset;
    uint32_t affinity;
    uint32_t _reserved;
} tp_projected_span_t;

typedef struct TpPolicy TpPolicy;
typedef struct TpEvaluation TpEvaluation;

/* Return the ABI version implemented by this library (`TP_ABI_VERSION`). */
uint32_t tp_abi_version(void);

/*
 * Write a canonical JSON array of compiled-in editions `[{"digest":...,"id":...},...]`
 * into `out_buf` (up to `out_cap` bytes), storing the required byte length in `*out_len`.
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` if `out_cap < *out_len`.
 */
tp_status_t tp_editions_json(uint8_t *out_buf, size_t out_cap, size_t *out_len);

/*
 * Populate `*out_budget` with the documented default budget sized for
 * `max_input_bytes` (never pass an untrusted input's own length here).
 */
tp_status_t tp_budget_for_max_input(uint64_t max_input_bytes, tp_budget_t *out_budget);

/* Populate `*out_options` with the default report options. */
tp_status_t tp_report_options_default(tp_report_options_t *out_options);

/*
 * Parse and compile a schema-1 compact or expanded JSON policy document.
 *
 * On success, writes an owned handle to `*out_policy`, sets `*err_len` to 0
 * (if non-null), and returns `TP_STATUS_OK`.
 * On policy parse/validation failure, sets `*out_policy = NULL`, writes up to
 * `err_cap` bytes of diagnostic text into `err_buf` (when non-null), writes the
 * full diagnostic byte length to `*err_len` (when non-null), and returns
 * `TP_STATUS_POLICY_ERROR` without leaking memory.
 */
tp_status_t tp_policy_compile(
    const uint8_t *doc_ptr,
    size_t doc_len,
    TpPolicy **out_policy,
    uint8_t *err_buf,
    size_t err_cap,
    size_t *err_len
);

/*
 * Resolve and compile a policy string: a pinned `tp1:` string, or a short
 * policy (`PROFILE:REPERTOIRE[:SETTINGS]`) resolved against the newest edition
 * of this build. Either must be the canonical spelling. Errors and ownership
 * follow `tp_policy_compile()`; the diagnostic names the defect and its byte
 * range in the input.
 */
tp_status_t tp_policy_compile_string(
    const uint8_t *str_ptr,
    size_t str_len,
    TpPolicy **out_policy,
    uint8_t *err_buf,
    size_t err_cap,
    size_t *err_len
);

/* Free a compiled policy handle (`NULL` is a safe no-op). */
void tp_policy_free(TpPolicy *policy);

/*
 * Borrow the expanded RFC 8785 canonical schema-1 JSON bytes for `policy`.
 * Valid until `tp_policy_free(policy)`.
 */
tp_status_t tp_policy_canonical_json(
    const TpPolicy *policy,
    const uint8_t **out_ptr,
    size_t *out_len
);

/*
 * Borrow the 64-byte lowercase hexadecimal domain-separated policy digest.
 * Valid until `tp_policy_free(policy)`.
 */
tp_status_t tp_policy_digest_hex(
    const TpPolicy *policy,
    const uint8_t **out_ptr,
    size_t *out_len
);

/*
 * Borrow the canonical pinned `tp1:` policy string for `policy`, with its
 * edition and checksum. Valid until `tp_policy_free(policy)`.
 */
tp_status_t tp_policy_string(
    const TpPolicy *policy,
    const uint8_t **out_ptr,
    size_t *out_len
);

/*
 * Evaluate raw encoded bytes (`TP_ENCODING_UTF8`, `TP_ENCODING_UTF16_LE`, or
 * `TP_ENCODING_UTF16_BE`). Passing `TP_ENCODING_UTF16_NATIVE` returns
 * `TP_STATUS_UNSUPPORTED`; use `tp_evaluate_utf16()` for native code units.
 *
 * `input_ptr` may be `NULL` only when `input_len == 0`.
 * `options` may be `NULL` to use `tp_report_options_default()`.
 * On success, `*out_eval` receives an owned evaluation handle (even when the
 * evaluation outcome itself is `TP_OUTCOME_REFUSE` or `TP_OUTCOME_INCOMPLETE`).
 */
tp_status_t tp_evaluate_bytes(
    const TpPolicy *policy,
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    const tp_budget_t *budget,
    const tp_report_options_t *options,
    TpEvaluation **out_eval
);

/*
 * Evaluate native-endian UTF-16 code units (`units_ptr` must be 2-byte aligned
 * when `units_len > 0`; lone surrogates are strictly refused).
 *
 * `units_ptr` may be `NULL` only when `units_len == 0`.
 * `options` may be `NULL` to use `tp_report_options_default()`.
 */
tp_status_t tp_evaluate_utf16(
    const TpPolicy *policy,
    const uint16_t *units_ptr,
    size_t units_len,
    const tp_budget_t *budget,
    const tp_report_options_t *options,
    TpEvaluation **out_eval
);

/*
 * Count the scripts that `input` uses, from the Script_Extensions data of the
 * newest edition in this build, and write canonical JSON into `out_buf`:
 * `counts` (`[{"scalars":N,"scripts":[{"code":"Thai","name":"Thai"}]}]`, most
 * scalars first), `edition`, `encoding`, `exhaustion`, `outcome`
 * (`complete`, `incomplete` or `invalid-encoding`) and `usage`.
 *
 * Each scalar counts once, under its whole Script_Extensions value: a character
 * several scripts share, such as the Arabic comma, counts under the set of
 * them, never under each. Common, Inherited and Unknown scalars (digits,
 * spaces, most punctuation and accents, unassigned code points) are not
 * counted. `budget` bounds decoding, one unit of work per scalar and the
 * storage for the counts, like an evaluation.
 *
 * Encodings and `input_ptr` follow `tp_evaluate_bytes()`. Returns
 * `TP_STATUS_BUFFER_TOO_SMALL` with the required length in `*out_len` if
 * `out_cap < *out_len`; a second call with a larger buffer recounts and writes
 * the same JSON.
 */
tp_status_t tp_scripts_bytes(
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    const tp_budget_t *budget,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/* `tp_scripts_bytes()` for native-endian UTF-16 code units, as in `tp_evaluate_utf16()`. */
tp_status_t tp_scripts_utf16(
    const uint16_t *units_ptr,
    size_t units_len,
    const tp_budget_t *budget,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/* Free an evaluation handle (`NULL` is a safe no-op). */
void tp_evaluation_free(TpEvaluation *eval);

/* Return the outcome discriminant, or `TP_OUTCOME_INVALID` if `eval == NULL`. */
tp_outcome_t tp_evaluation_outcome(const TpEvaluation *eval);

/*
 * Return the exhaustion reason for `TP_OUTCOME_INCOMPLETE`, or
 * `TP_EXHAUSTION_NONE` for other outcomes or `eval == NULL`.
 */
tp_exhaustion_t tp_evaluation_exhaustion(const TpEvaluation *eval);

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
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` (with required length in `*out_len`) if
 * `out_cap < *out_len`, without mutating the evaluation.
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
 * `pass_range`, `replacement`, and `rule`.
 */
tp_status_t tp_evaluation_ledger_json(
    const TpEvaluation *eval,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Write canonical JSON report into `out_buf`, including `sources`,
 * `consumed_signature`, `usage`, `counts_state`/`counts`,
 * `findings_state`/`findings`/`omitted_findings`,
 * `observations_state`/`observations`/`omitted_observations`,
 * `edit_map_state`, `limits`, `outcome`, `policy`, and `diagnostic_candidate`.
 * Each `*_state` has `kind`: `complete` (lists everything found), `truncated`
 * (kept up to the report options' cap; `omitted_*` counts the rest),
 * `incomplete` (a budget ran out, named by `exhaustion`) or `omitted` (not
 * requested). Each finding and observation has `name`, the Unicode name of its
 * `scalar` (a control's Unicode 1.0 name, or a label such as `PRIVATE USE`),
 * or `null` when it has no single scalar. A styled letter or digit finding
 * gives its compatibility `decomposition_tag` (`<font>`, `<super>`, `<sub>`,
 * `<circle>` or `<square>`); other findings give `null`.
 * Returns `TP_STATUS_BUFFER_TOO_SMALL` (with required length in `*out_len`) if
 * `out_cap < *out_len`, without mutating the evaluation.
 */
tp_status_t tp_evaluation_report_json(
    const TpEvaluation *eval,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Project a half-open original-coordinate span `[start, end)` forward to the
 * accepted output, metered against `work_budget`.
 *
 * Returns `TP_STATUS_INVALID_ARGUMENT` (and sets `*out_projected` with
 * `TP_PROJECTION_INVALID`) if `eval == NULL`, `out_projected == NULL`, or
 * `start > end`.
 * Otherwise returns `TP_STATUS_OK` and sets `out_projected->kind`:
 * - `TP_PROJECTION_EXACT`, `TP_PROJECTION_AMBIGUOUS`, `TP_PROJECTION_DELETED_LEFT`,
 *   or `TP_PROJECTION_DELETED_RIGHT` when projection succeeds.
 * - `TP_PROJECTION_UNAVAILABLE` if the evaluation did not pass, `edit_map` was
 *   not enabled in `tp_report_options_t`, `[start, end)` is out of bounds, or
 *   `work_budget` was exhausted.
 */
tp_status_t tp_evaluation_project_span(
    const TpEvaluation *eval,
    uint64_t start,
    uint64_t end,
    uint64_t work_budget,
    tp_projected_span_t *out_projected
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
