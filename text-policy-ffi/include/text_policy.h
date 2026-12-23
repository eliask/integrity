#ifndef TEXT_POLICY_H
#define TEXT_POLICY_H

#include <stddef.h>
#include <stdint.h>

/*
 * `TP_STR(s)` expands to the pointer-and-length pair of a NUL-terminated
 * string, for any `const uint8_t *, size_t` parameter: an ID, a pinned string
 * or a text. It calls `strlen`, so include <string.h> where you use it.
 */
#define TP_STR(s) (const uint8_t *)(s), strlen(s)

#ifdef __cplusplus
extern "C" {
#endif

/*
 * text-policy C11 ABI
 *
 * Two interfaces with separate versions:
 *
 * - Admission, the stable ABI (`TP_ABI_VERSION`, 5): parse or build a pinned
 *   policy, admit a text under it, and read the accepted text, the refusal or
 *   the repair ledger. Within one ABI version, functions, structs, constants
 *   and the meaning of every record member stay as written here.
 * - Inspection, experimental (`TP_INSPECTION_ABI_VERSION`, 2, and the format
 *   tag `tp_inspection_format()` returns): count what a text contains under one
 *   edition, with no policy, or review it with the `review@1` warning
 *   classification. Its calls and results can change in any release; new calls
 *   or a new request layout get a new `TP_INSPECTION_ABI_VERSION` and a new
 *   result shape a new format tag.
 *
 * Check before use: `tp_abi_version()` must return the `TP_ABI_VERSION` this
 * header defines, before any other call. Before inspecting, also check
 * `tp_inspection_abi_version()` and `tp_inspection_format()`. The library
 * reads only the `version` member of an inspection request until it knows the
 * layout, and refuses any other version with `TP_STATUS_UNSUPPORTED`.
 *
 * Ownership and lifetimes:
 *
 *   What                          Owner   Valid until                  Free with
 *   TpPolicy *                    caller  freed                        tp_policy_free()
 *   TpPolicyBuilder *             caller  freed                        tp_policy_builder_free()
 *   TpAdmission *                 caller  freed                        tp_admission_free()
 *   TpInspection *                caller  freed                        tp_inspection_free()
 *   TpReview *                    caller  freed                        tp_review_free()
 *   tp_policy_string() bytes      policy  tp_policy_free(policy)       (borrowed)
 *   tp_admission_accepted_utf8()  result  tp_admission_free(result)    (borrowed)
 *   tp_inspection_format() bytes  library the library is unloaded      (borrowed)
 *   tp_status_name() string       library the library is unloaded      (borrowed)
 *   tp_violation_t.rule bytes     library the library is unloaded      (borrowed)
 *   JSON written by *_json()      caller  (the caller's buffer)        (caller's)
 *   diagnostics and messages      caller  (the caller's buffer)        (caller's)
 *   input buffers                 caller  the call returns             (caller's)
 *
 * A result handle owns its text independently of the input and of the policy,
 * so both can be freed or reused once the call returns. `NULL` is a safe no-op
 * for every free function. A borrowed byte range is exact: no NUL terminator.
 * Inputs are pointer-and-length and may contain NUL bytes. A pointer may be
 * `NULL` only when its length is zero.
 *
 * Statuses: every fallible call returns a `tp_status_t`.
 *
 *   TP_STATUS_OK                 done; out-parameters are set
 *   TP_STATUS_INVALID_ARGUMENT   a NULL or misaligned pointer, an unknown constant
 *   TP_STATUS_POLICY_ERROR       a refused policy string, with its kind in
 *                                `tp_policy_error_t`, or builder settings that
 *                                make no policy
 *   TP_STATUS_UNSUPPORTED        from a builder, `tp_policy_with_edition()` or
 *                                an inspection, an edition this build does not
 *                                install or a rule, pack or preset ID it does
 *                                not know; from `tp_admission_violation()`, a
 *                                pass; a native-UTF-16
 *                                encoding passed to *_bytes(); the accepted
 *                                text of a refusal; or an inspection request
 *                                version this library does not implement
 *   TP_STATUS_INPUT_TOO_LARGE    the input is longer than the input cap; it was
 *                                not read
 *   TP_STATUS_OUTPUT_CAPACITY    a text the call produces is longer than the
 *                                output cap
 *   TP_STATUS_STORAGE_CAPACITY   the call needs more working storage than the
 *                                storage cap
 *   TP_STATUS_ALLOCATION_FAILED  an allocation failed
 *   TP_STATUS_BUFFER_TOO_SMALL   a JSON writer's buffer is too small; nothing was
 *                                written and `*out_len` holds the size needed
 *   TP_STATUS_INTERNAL_ERROR     an internal consistency check failed
 *
 * `tp_status_name()` names a status for a log line. Only `TP_STATUS_OK` from
 * `tp_admit_*()` carries a decision. Every other
 * status from an admission means no decision was made: withhold the text. A
 * refusal is `TP_STATUS_OK` with the outcome `TP_OUTCOME_REFUSE`.
 *
 * Discriminants are `uint32_t` constants, never C enums. Zero is never a
 * valid value: an outcome of 0 is invalid, a zero action, unit or BOM mode is
 * `TP_STATUS_INVALID_ARGUMENT`, and a zeroed `tp_options_t` refuses every
 * non-empty input with `TP_STATUS_INPUT_TOO_LARGE`.
 *
 * Caps: `tp_options_t` caps one call's input (bytes supplied, two per UTF-16
 * code unit), output (the UTF-8 length of each text the call produces) and
 * working storage. Input and output caps above 4294967295 count as 4294967295,
 * the most this implementation addresses; a larger input is refused before it
 * is read. `tp_options_for_max_input(M)` with `B = min(M, 4294967295)` gives
 * input `B`, output `min(4B, 4294967295)` and storage `72B + 65536`. A cap is
 * not part of a policy: any caps that let a call finish give the same result.
 *
 * Records: `tp_admission_json()` and `tp_inspection_json()` write canonical
 * JSON (RFC 8785): keys in sorted order, no insignificant whitespace, strings
 * in UTF-8. The text-policy FFI guide gives the complete grammar. Locations are
 * half-open `[start,end]` pairs in the input's own units: bytes, or UTF-16 code
 * units for `tp_*_utf16()`. Within one ABI version an admission record keeps
 * every member, type and value listed here; a reader must ignore members it
 * does not know, which a later release may add. A pinned policy string's
 * record never changes: a value the reader's documentation does not list can
 * come only from a policy string naming an edition or definition newer than
 * the reader, and the outcome and accepted text stay valid. Show it as given.
 *
 * JSON writers measure their output before writing it, write all of it or
 * nothing, and allocate nothing. To measure, call one with `NULL` and a
 * capacity of 0: it returns `TP_STATUS_BUFFER_TOO_SMALL` with the length in
 * `*out_len`.
 *
 * Thread safety: a `TpPolicy` is immutable and may be shared across threads;
 * free it only after every concurrent use has returned. A builder, an
 * admission and an inspection are single-owner handles: don't use one from two
 * threads at once without your own locking.
 *
 * WebAssembly: `tp_wasm_alloc()` returns 8-byte aligned memory (a non-null
 * aligned sentinel for size 0) or `NULL`; free it with `tp_wasm_dealloc()` and
 * the same size. Re-read linear-memory views after any call, since a call can
 * grow memory.
 */

#define TP_ABI_VERSION UINT32_C(5)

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

/*
 * What is wrong with a policy string that `tp_policy_parse()` refuses. Four
 * kinds say the string names a later format version or something this build
 * does not have, so the policy is unavailable here:
 * `TP_POLICY_ERROR_UNSUPPORTED_VERSION`, `TP_POLICY_ERROR_UNSUPPORTED_EDITION`,
 * `TP_POLICY_ERROR_UNKNOWN_ID` and `TP_POLICY_ERROR_FEATURE_DISABLED`;
 * `tp_policy_error_is_unavailable()` returns 1 for them. Keep the pin and change
 * the build, or migrate the pin. Every other kind says the string is not a
 * policy. The checksum is checked before the edition and the IDs, so a
 * mistyped or edited pin is `CHECKSUM_MISMATCH`, and `UNKNOWN_ID` or
 * `UNSUPPORTED_EDITION` come only from an intact pin.
 */
typedef uint32_t tp_policy_error_kind_t;
/* The bytes do not match the grammar. */
#define TP_POLICY_ERROR_INVALID_SYNTAX UINT32_C(1)
/* A version marker other than `tp1`. */
#define TP_POLICY_ERROR_UNSUPPORTED_VERSION UINT32_C(2)
/* A well-formed edition ID that this build does not install. */
#define TP_POLICY_ERROR_UNSUPPORTED_EDITION UINT32_C(3)
/* A well-formed preset, pack or rule ID that this build's catalogue does not define. */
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

/*
 * A refused policy string: the kind of defect and the half-open byte range that
 * shows it, and the byte range of the edition ID the string names when the
 * reader got that far. That is every kind but `INVALID_SYNTAX`,
 * `UNSUPPORTED_VERSION` and `CHECKSUM_MISMATCH`: the refused edition for `UNSUPPORTED_EDITION` and for
 * `FEATURE_DISABLED` over it, and an installed one otherwise. With no edition,
 * `edition_start == edition_end`.
 */
typedef struct tp_policy_error_t {
    tp_policy_error_kind_t kind;
    uint64_t start;
    uint64_t end;
    uint64_t edition_start;
    uint64_t edition_end;
} tp_policy_error_t;

/* Where a violation is: `TP_LOCATION_DISJOINT` gives the range covering its spans. */
typedef uint32_t tp_location_kind_t;
#define TP_LOCATION_EXACT UINT32_C(1)
#define TP_LOCATION_DISJOINT UINT32_C(2)
#define TP_LOCATION_COVERING UINT32_C(3)
#define TP_LOCATION_WHOLE_FIELD UINT32_C(4)

/* Why a violation fails its stage: the `kind` of its reason in the admission record. */
typedef uint32_t tp_reason_kind_t;
#define TP_REASON_RULE UINT32_C(1)
#define TP_REASON_REPERTOIRE UINT32_C(2)
#define TP_REASON_REPAIR_CONFLICT UINT32_C(3)
#define TP_REASON_LIMIT UINT32_C(4)
#define TP_REASON_INVALID_ENCODING UINT32_C(5)

/*
 * One violation of a refusal, as `tp_admission_violation()` writes it: its
 * location kind and half-open range `[start, end)` in the input's units (0 and
 * 0 for `TP_LOCATION_WHOLE_FIELD`), its reason kind, and the rule ID for
 * `TP_REASON_RULE` and `TP_REASON_REPAIR_CONFLICT` (`NULL` and 0 otherwise),
 * borrowed from the library. The record's JSON has the rest.
 */
typedef struct tp_violation_t {
    tp_location_kind_t location;
    tp_reason_kind_t reason;
    uint64_t start;
    uint64_t end;
    const uint8_t *rule;
    size_t rule_len;
} tp_violation_t;

typedef struct TpPolicy TpPolicy;
typedef struct TpPolicyBuilder TpPolicyBuilder;
typedef struct TpAdmission TpAdmission;

/* Return the ABI version implemented by this library (`TP_ABI_VERSION`). */
uint32_t tp_abi_version(void);

/*
 * Return the name of `status`, such as "TP_STATUS_INPUT_TOO_LARGE", as a
 * NUL-terminated string the library owns, or "unknown status" for a value no
 * constant has.
 */
const char *tp_status_name(tp_status_t status);

/*
 * Return 1 when a refused policy string of `kind` is unavailable in this build
 * rather than invalid (the four kinds above), and 0 otherwise.
 */
uint8_t tp_policy_error_is_unavailable(tp_policy_error_kind_t kind);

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
 * defect and ends with its byte range, `(bytes START..END)`; for an unknown ID
 * or edition it names the ID, and for an edition the installed editions too.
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
 * Write what `policy` is made of as canonical JSON, the way a JSON writer does
 * (see `tp_admission_json()`):
 * `{"actions":{"cr@1":"repair",...},"bom":"text"|"strip","edition":"...",
 * "limits":{"graphemes":{"max":80},...},"repertoire":"any"|["latin@1",...]}`.
 * `actions` lists the rules that reject or repair, and `limits` the units with
 * a bound; a bound left out is open. These are the settings the Python and
 * JavaScript builders take.
 */
tp_status_t tp_policy_settings_json(
    const TpPolicy *policy,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Build the policy that `policy`'s settings make under the installed edition
 * whose ID is the `edition_len` bytes at `edition_ptr`: a new policy with its
 * own pinned string. It is a migration, not a copy: another edition's Unicode
 * data can change decisions, so admit stored values under the new policy
 * before you store its pin. Nothing chooses an edition for you. Returns
 * `TP_STATUS_UNSUPPORTED` for an edition this build does not install and
 * `TP_STATUS_POLICY_ERROR` for settings the build cannot make, with a
 * diagnostic for both as `tp_policy_builder_build()` writes one.
 */
tp_status_t tp_policy_with_edition(
    const TpPolicy *policy,
    const uint8_t *edition_ptr,
    size_t edition_len,
    TpPolicy **out_policy,
    uint8_t *err_buf,
    size_t err_cap,
    size_t *err_len
);

/*
 * Policy builder. Start one under an edition, set what the policy needs, then
 * build it:
 *
 *     TpPolicyBuilder *b = NULL;
 *     tp_policy_builder_new(TP_STR("u18.0.0-e18.0-cldr49-r1"), &b);
 *     tp_policy_builder_preset(b, TP_STR("prose@1"));
 *     tp_policy_builder_action(b, TP_STR("emoji@1"), TP_ACTION_REJECT);
 *     tp_policy_builder_repertoire_any(b);
 *     tp_policy_builder_limit(b, TP_UNIT_GRAPHEMES, 0, 0, 1, 80);
 *     tp_policy_builder_build(b, &policy, err_buf, sizeof err_buf, &err_len);
 *     tp_policy_builder_free(b);
 *
 * Check each setter's status. A setter refuses what it can check alone, at
 * the call, and leaves the builder unchanged: `TP_STATUS_INVALID_ARGUMENT` for
 * a `NULL` builder, a `NULL` ID with a nonzero length or an unknown constant;
 * `TP_STATUS_UNSUPPORTED` for an ID this build does not know; and
 * `TP_STATUS_POLICY_ERROR` for a setting that makes no policy even alone: a
 * repair for a rule without one, a minimum above its maximum, a bound above
 * 9007199254740991, or a definition this build's features leave out.
 * `tp_policy_builder_message()` then says why. `tp_policy_builder_build()`
 * refuses only what takes several settings to see: no repertoire. Each setter
 * replaces what it sets. IDs are pointer-and-length byte strings.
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
 * nonzero and `max` when `has_max` is nonzero. With both flags zero the call
 * removes the unit's limit; an explicit zero is a bound. A bound above
 * 9007199254740991 or a minimum above the maximum gives
 * `TP_STATUS_POLICY_ERROR`.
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
 * Write why the builder's most recent setter call was refused, or nothing when
 * it succeeded: up to `out_cap` bytes into `out_buf`, and the whole length into
 * `*out_len`. Returns `TP_STATUS_INVALID_ARGUMENT` for a `NULL` builder or
 * `out_len`. The message has no NUL terminator.
 */
tp_status_t tp_policy_builder_message(
    const TpPolicyBuilder *builder,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Build a policy from the builder's settings. The builder stays owned by the
 * caller and can build again. A policy it cannot make (no repertoire) sets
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
 * Write the refusal's violation at `index` (from 0, in the record's order) to
 * `*out_violation`, so a caller can show where and why without reading JSON.
 * Returns `TP_STATUS_INVALID_ARGUMENT` for a `NULL` argument or an `index` past
 * the violations the record keeps, so a loop from 0 stops there, and
 * `TP_STATUS_UNSUPPORTED` for a pass.
 */
tp_status_t tp_admission_violation(
    const TpAdmission *admission,
    size_t index,
    tp_violation_t *out_violation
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
 * - Each repair in repair order: `{"before":[S,E],"replacement":"...",
 *   "rule":"cr@1","source":L,"surviving":[S,E]|null}`. `before` counts UTF-8
 *   bytes of the repair pass's input (the decoded input for the first pass,
 *   the previous pass's output after it), `surviving` UTF-8 bytes of the
 *   accepted text, and `source` locates what it replaced in the input; a
 *   repair's `source` is `exact`, `disjoint` or `covering`, never
 *   `whole_field`. `surviving` is null when the bytes that survive do not form
 *   one nonempty range, as for a deletion.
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
 * `{"kind":"disjoint","spans":[[S,E],...]}` (two or more spans, in order, with
 * gaps between them; a violation lists at most 16 and reports more as `covering`), `{"kind":"covering","span":[S,E]}` (a conservative range) or
 * `{"kind":"whole_field"}` (a length limit).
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
 * Experimental inspection
 *
 * Negotiate before use: `tp_inspection_abi_version()` must equal the
 * `TP_INSPECTION_ABI_VERSION` this header defines, and `tp_inspection_format()`
 * the format tag the caller reads. Set `version` in every request.
 */

#define TP_INSPECTION_ABI_VERSION UINT32_C(2)

/* The outcome of an inspection: counted, or nothing counted because the input is malformed. */
typedef uint32_t tp_inspection_outcome_t;
#define TP_INSPECTION_INVALID UINT32_C(0)
#define TP_INSPECTION_COMPLETE UINT32_C(1)
#define TP_INSPECTION_INVALID_ENCODING UINT32_C(2)

/*
 * What an inspection counts and keeps besides its counts. `version` must be
 * `TP_INSPECTION_ABI_VERSION`; the library reads it first and refuses any other
 * value with `TP_STATUS_UNSUPPORTED` without reading the rest.
 *
 * Scalar properties and scripts are always counted. The matches of a rule are
 * counted when `every_rule` is nonzero, or when the `rules_len` bytes at
 * `rules` list its ID, comma-separated as in `controls@1,bidi-controls@1`;
 * `invisibles@1` also counts its exemptions. `packs` nonzero counts each pack's
 * repertoire matches. A rule ID this build does not know gives
 * `TP_STATUS_UNSUPPORTED`, and `every_rule` with a list
 * `TP_STATUS_INVALID_ARGUMENT`. Each selected matcher runs over the whole text.
 *
 * Detail kept besides the counts, each list with its exact total:
 * - `occurrences` in all and `occurrences_per_feature` of each feature: the
 *   first by feature in vocabulary order (rules, then packs, then exemptions)
 *   and then by location.
 * - `characters`: characters with an inspection class, in text order;
 *   `skip_plain_whitespace` nonzero leaves U+0020 and U+000A out of them.
 * - `scalars`: the facts of the text's distinct scalars, lowest code points
 *   first, at most `scalars` of them. Zero asks for no table.
 * A request with only `version` set counts properties and scripts and keeps no
 * detail. Counts never depend on what is kept.
 */
typedef struct tp_inspection_request_t {
    uint32_t version;
    uint32_t occurrences;
    uint32_t occurrences_per_feature;
    uint32_t characters;
    uint32_t scalars;
    uint8_t every_rule;
    uint8_t packs;
    uint8_t skip_plain_whitespace;
    const uint8_t *rules;
    size_t rules_len;
} tp_inspection_request_t;

typedef struct TpInspection TpInspection;

/* Return the inspection ABI version implemented by this library (`TP_INSPECTION_ABI_VERSION`). */
uint32_t tp_inspection_abi_version(void);

/*
 * Borrow the format tag of this library's inspection results, such as
 * `inspection-experimental-3`. Every inspection result carries the same tag in
 * its `format` member. Valid until the library is unloaded.
 */
tp_status_t tp_inspection_format(const uint8_t **out_ptr, size_t *out_len);

/*
 * Inspect raw encoded bytes under the installed edition whose ID is the
 * `edition_len` bytes at `edition_ptr`: count what the strictly decoded text
 * contains, with no repairs and no policy. Encodings and `input_ptr` follow
 * `tp_admit_bytes()`. `request` says what to count and keep, and `options`
 * caps the call with the statuses of an admission. Returns
 * `TP_STATUS_UNSUPPORTED` for a request version this library does not
 * implement, an edition this build does not install or a rule ID it does not
 * know. On success, `*out_inspection` receives an owned handle.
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
 * Write the inspection as canonical JSON into `out_buf`. The FFI guide gives
 * the grammar of the format this library's tag names.
 *
 * A complete inspection is `{"characters":D,"counts":C,"features":[F,...],
 * "format":T,"ingress":I,"occurrences":D,"scalars":D|null,"scripts":[S,...]}`
 * and a malformed input `{"error":E,"format":T,"location":L}`, where `T` is the
 * format tag, `E` is `invalid_utf8`, `unpaired_high_surrogate`,
 * `unpaired_low_surrogate` or `odd_utf16_byte_length` and `L` locates the
 * first malformed code unit or subsequence. Returns
 * `TP_STATUS_BUFFER_TOO_SMALL` (with the required length in `*out_len`) and no
 * bytes if `out_cap < *out_len`.
 */
tp_status_t tp_inspection_json(
    const TpInspection *inspection,
    uint8_t *out_buf,
    size_t out_cap,
    size_t *out_len
);

/*
 * Review: which parts of a text deserve a reader's attention, with the
 * `review@1` classification. Classes 1 to 4 warn and 5 and 6 only describe;
 * the FFI guide lists the reasons.
 */

/* Where a reviewed text came from, which decides what a leading U+FEFF is. */
typedef uint32_t tp_medium_t;
/* A file: a leading U+FEFF is its encoding signature, described as layout. */
#define TP_MEDIUM_FILE UINT32_C(1)
/* A copied or typed string: a leading U+FEFF is hidden spacing, a warning. */
#define TP_MEDIUM_STRING UINT32_C(2)

/* The outcome of a review: clear, attention, or nothing classified because the input is malformed. */
typedef uint32_t tp_review_outcome_t;
#define TP_REVIEW_INVALID UINT32_C(0)
#define TP_REVIEW_CLEAR UINT32_C(1)
#define TP_REVIEW_ATTENTION UINT32_C(2)
#define TP_REVIEW_INVALID_ENCODING UINT32_C(3)

typedef struct TpReview TpReview;

/*
 * Review raw encoded bytes under the installed edition whose ID is the
 * `edition_len` bytes at `edition_ptr`, as a text from `medium`, keeping at
 * most `shown` locations; every count stays exact. Encodings and `input_ptr`
 * follow `tp_admit_bytes()`, and `options` caps the call with the statuses of
 * an admission: an input over its cap gives `TP_STATUS_INPUT_TOO_LARGE`, a
 * review that needs more output or storage `TP_STATUS_OUTPUT_CAPACITY` or
 * `TP_STATUS_STORAGE_CAPACITY`, and none of them a handle, so an unfinished
 * review never reads as clear. Returns `TP_STATUS_UNSUPPORTED` for an edition
 * this build does not install or a build without the review's data, and
 * `TP_STATUS_INVALID_ARGUMENT` for an unknown medium. On success,
 * `*out_review` receives an owned handle.
 */
tp_status_t tp_review_bytes(
    const uint8_t *edition_ptr,
    size_t edition_len,
    tp_encoding_t encoding,
    const uint8_t *input_ptr,
    size_t input_len,
    tp_medium_t medium,
    uint32_t shown,
    const tp_options_t *options,
    TpReview **out_review
);

/* `tp_review_bytes()` for native-endian UTF-16 code units; locations count code units. */
tp_status_t tp_review_utf16(
    const uint8_t *edition_ptr,
    size_t edition_len,
    const uint16_t *units_ptr,
    size_t units_len,
    tp_medium_t medium,
    uint32_t shown,
    const tp_options_t *options,
    TpReview **out_review
);

/* Free a review handle (`NULL` is a safe no-op). */
void tp_review_free(TpReview *review);

/* Return the outcome, or `TP_REVIEW_INVALID` if `review == NULL`. */
tp_review_outcome_t tp_review_outcome(const TpReview *review);

/*
 * Write the review as JSON into `out_buf`: the document `text-inspect` and the
 * debugger read. It always has `classification` (`review@1`), `edition`,
 * `format` (the inspection format tag), `medium` and `outcome` (`clear`,
 * `attention` or `invalid`); a completed review adds `classes`, `counts`,
 * `ingress`, `locations`, `reasons`, `rules` and `warnings`, and a malformed
 * input `error`, `limit` and `location`. Returns `TP_STATUS_BUFFER_TOO_SMALL`
 * (with the required length in `*out_len`) and no bytes if
 * `out_cap < *out_len`.
 */
tp_status_t tp_review_json(
    const TpReview *review,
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
