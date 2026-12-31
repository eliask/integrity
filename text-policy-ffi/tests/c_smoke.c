/* mmap, MAP_ANONYMOUS and memmem under -std=c11. */
#define _DEFAULT_SOURCE
#include "text_policy.h"

#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__unix__) || defined(__APPLE__)
#include <sys/mman.h>
#define SMOKE_HAS_MMAP 1
#endif

/* The layout tier 7 gives the inspection request: the counts, the flags, then the rule list. */
_Static_assert(offsetof(tp_inspection_request_t, scalars) == 12, "scalars");
_Static_assert(offsetof(tp_inspection_request_t, rules) == 24, "rules after the counts and flags");
_Static_assert(sizeof(tp_inspection_request_t) == 24 + 2 * sizeof(void *), "request size");
/* Every stable struct starts with its size. text-policy-ffi/abi/layout.txt has the rest. */
_Static_assert(offsetof(tp_options_t, size) == 0, "options size first");
_Static_assert(offsetof(tp_policy_error_t, size) == 0, "policy error size first");
_Static_assert(offsetof(tp_violation_t, size) == 0, "violation size first");
_Static_assert(offsetof(tp_diagnostic_t, size) == 0, "diagnostic size first");
_Static_assert(offsetof(tp_refusal_info_t, size) == 0, "refusal info size first");

/* Tier 7's calls, which this program requires: main refuses to run without them. */
static const tp_experimental_v7_t *x;

static void check(int cond, const char *msg) {
    if (!cond) {
        fprintf(stderr, "c_smoke failure: %s\n", msg);
        exit(1);
    }
}

/* The admission's JSON, NUL-terminated, in a buffer the caller frees. */
static char *admission_json(const TpAdmission *admission, size_t *out_size) {
    size_t needed = 0;
    tp_status_t st = tp_admission_json(admission, NULL, 0, &needed);
    check(st == TP_STATUS_BUFFER_TOO_SMALL, "admission json size probe");
    char *buf = malloc(needed + 1);
    check(buf != NULL, "malloc");
    size_t written = 0;
    check(tp_admission_json(admission, (uint8_t *)buf, needed, &written) == TP_STATUS_OK, "admission json");
    check(written == needed, "written == needed");
    buf[written] = '\0';
    if (out_size != NULL) {
        *out_size = written;
    }
    return buf;
}

/* The inspection's JSON, NUL-terminated, in a buffer the caller frees. */
static char *inspection_json(const TpInspection *inspection) {
    size_t needed = 0;
    tp_status_t st = x->inspection_json(inspection, NULL, 0, &needed);
    check(st == TP_STATUS_BUFFER_TOO_SMALL, "inspection json size probe");
    char *buf = malloc(needed + 1);
    check(buf != NULL, "malloc");
    size_t written = 0;
    check(x->inspection_json(inspection, (uint8_t *)buf, needed, &written) == TP_STATUS_OK, "inspection json");
    check(written == needed, "written == needed");
    buf[written] = '\0';
    return buf;
}

/* The review's JSON, NUL-terminated, in a buffer the caller frees. */
static char *review_json(const TpReview *review) {
    size_t needed = 0;
    check(x->review_json(review, NULL, 0, &needed) == TP_STATUS_BUFFER_TOO_SMALL, "review json size probe");
    char *buf = malloc(needed + 1);
    check(buf != NULL, "malloc");
    size_t written = 0;
    check(x->review_json(review, (uint8_t *)buf, needed, &written) == TP_STATUS_OK, "review json");
    check(written == needed, "written == needed");
    buf[written] = '\0';
    return buf;
}

/* The cleaning's JSON, NUL-terminated, in a buffer the caller frees. */
static char *cleaning_json(const TpCleaning *cleaning) {
    size_t needed = 0;
    check(x->cleaning_json(cleaning, NULL, 0, &needed) == TP_STATUS_BUFFER_TOO_SMALL, "cleaning json size probe");
    char *buf = malloc(needed + 1);
    check(buf != NULL, "malloc");
    size_t written = 0;
    check(x->cleaning_json(cleaning, (uint8_t *)buf, needed, &written) == TP_STATUS_OK, "cleaning json");
    check(written == needed, "written == needed");
    buf[written] = '\0';
    return buf;
}

int main(void) {
    check(tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR), "abi version");
    check(TP_ABI_VERSION == (1u << 16), "abi version 1.0");
    /* Negotiate the experimental calls before any of them: the table, then, for inspection, the
       result format below. */
    check(tp_experimental_api(6) == NULL && tp_experimental_api(8) == NULL, "only tier 7");
    x = tp_experimental_v7();
    check(x != NULL, "tier 7 table");
    {
        /* Experimental: a scalar's name, which tells U+00E9 from e and U+0301. */
        const char *edition = "u18.0r1";
        uint8_t name[128];
        size_t name_len = 0;
        check(x->scalar_name((const uint8_t *)edition, strlen(edition), 0xE9, name, sizeof name, &name_len) == TP_STATUS_OK,
              "scalar name");
        check(name_len == 31 && memcmp(name, "LATIN SMALL LETTER E WITH ACUTE", 31) == 0, "scalar name text");
        check(x->scalar_name((const uint8_t *)edition, strlen(edition), 0xD800, name, sizeof name, &name_len) ==
                  TP_STATUS_INVALID_ARGUMENT,
              "a surrogate has no name");
    }
    /* A library of the same major and a later minor serves a caller; another major or an older
       minor does not. */
    check(tp_abi_compatible(UINT32_C(0x00010003), 1, 2), "a later minor is compatible");
    check(!tp_abi_compatible(UINT32_C(0x00010001), 1, 2), "an older minor is not");
    check(!tp_abi_compatible(UINT32_C(0x00020000), 1, 0), "another major is not");
    check(strcmp(tp_status_name(TP_STATUS_INPUT_TOO_LARGE), "TP_STATUS_INPUT_TOO_LARGE") == 0, "status name");
    check(strcmp(tp_status_name(99), "unknown status") == 0, "unknown status name");

    const char *format = "inspection-experimental-3";
    const uint8_t *tag = NULL;
    size_t tag_len = 0;
    check(x->inspection_format(&tag, &tag_len) == TP_STATUS_OK, "inspection format");
    check(tag_len == strlen(format) && memcmp(tag, format, tag_len) == 0, "inspection format tag");
    check(tp_admission_outcome(NULL) == TP_OUTCOME_INVALID, "null admission invalid");
    check(x->inspection_outcome(NULL) == TP_INSPECTION_INVALID, "null inspection invalid");

    /* 1. Query the installed editions JSON. */
    size_t ed_len = 0;
    check(tp_editions_json(NULL, 0, &ed_len) == TP_STATUS_BUFFER_TOO_SMALL, "editions probe");
    char *ed_json = malloc(ed_len + 1);
    check(ed_json != NULL, "ed_json malloc");
    size_t ed_written = 0;
    check(tp_editions_json((uint8_t *)ed_json, ed_len, &ed_written) == TP_STATUS_OK, "editions ok");
    ed_json[ed_written] = '\0';
    check(strstr(ed_json, "u18.0r1") != NULL, "edition id present");
    free(ed_json);

    /* 2. The strict reader refuses a short form with its kind, its bytes and a diagnostic. */
    const char *short_policy = "prose:any";
    TpPolicy *bad_policy = NULL;
    tp_policy_error_t error = TP_POLICY_ERROR_INIT;
    uint8_t err_buf[128];
    tp_diagnostic_t diag = TP_DIAGNOSTIC_INIT;
    diag.buf = err_buf;
    diag.cap = sizeof err_buf;
    tp_status_t bad_st = tp_policy_parse(
        (const uint8_t *)short_policy,
        strlen(short_policy),
        &bad_policy,
        &error,
        &diag
    );
    check(bad_st == TP_STATUS_POLICY_ERROR, "short form refused");
    check(bad_policy == NULL, "refused policy stays null");
    check(error.kind == TP_POLICY_ERROR_INVALID_SYNTAX, "short form is invalid syntax");
    check(error.start <= error.end && error.end <= strlen(short_policy), "short form span");
    check(diag.status == TP_STATUS_OK && diag.len > 0, "short form diagnostic non-empty");
    check(error.edition_start == error.edition_end, "a syntax error names no edition");
    check(!tp_policy_error_is_unavailable(error.kind), "invalid syntax is not unavailable");

    /* An edition this build does not install: unavailable, and named in the error. */
    const char *later = "tp1:u99.0r1:any:1b8c1916655cf837";
    check(
        tp_policy_parse(TP_STR(later), &bad_policy, &error, &diag) == TP_STATUS_POLICY_ERROR,
        "later edition refused"
    );
    check(error.kind == TP_POLICY_ERROR_UNSUPPORTED_EDITION, "unsupported edition kind");
    check(tp_policy_error_is_unavailable(error.kind) == 1, "an unsupported edition is unavailable");
    check(error.edition_start == 4 && error.edition_end == 11, "the pin's edition range");
    check(
        diag.status == TP_STATUS_OK && memmem(err_buf, diag.len, "u99", 3) != NULL,
        "the diagnostic names the edition"
    );

    /* 3. Build prose, which allows any character by default, stripping an encoded signature. */
    const char *edition = "u18.0r1";
    TpPolicyBuilder *builder = NULL;
    check(
        tp_policy_builder_new((const uint8_t *)edition, strlen(edition), &builder) == TP_STATUS_OK,
        "builder new"
    );
    check(tp_policy_builder_preset(builder, TP_STR("prose@1")) == TP_STATUS_OK, "preset");
    check(
        tp_policy_builder_refuse_hidden_deletions(NULL) == TP_STATUS_INVALID_ARGUMENT,
        "refuse_hidden_deletions rejects null builder"
    );
    {
        TpPolicyBuilder *strict_builder = NULL;
        TpPolicy *strict_policy = NULL;
        const uint8_t *pin_ptr = NULL;
        size_t pin_len = 0;
        check(
            tp_policy_builder_new((const uint8_t *)edition, strlen(edition), &strict_builder) == TP_STATUS_OK,
            "strict builder new"
        );
        check(tp_policy_builder_preset(strict_builder, TP_STR("label@1")) == TP_STATUS_OK, "strict preset");
        check(tp_policy_builder_refuse_hidden_deletions(strict_builder) == TP_STATUS_OK, "refuse hidden deletions");
        check(tp_policy_builder_build(strict_builder, &strict_policy) == TP_STATUS_OK, "strict build");
        check(tp_policy_string(strict_policy, &pin_ptr, &pin_len) == TP_STATUS_OK, "strict policy string");
        int saw_shy_reject = 0;
        int saw_space_repair = 0;
        const char *shy_reject = "soft-hyphens@1=reject";
        const size_t shy_len = strlen(shy_reject);
        const char *space_repair = "space-variants@1=repair";
        const size_t space_len = strlen(space_repair);
        for (size_t i = 0; i + shy_len <= pin_len; i++) {
            if (memcmp(pin_ptr + i, shy_reject, shy_len) == 0) {
                saw_shy_reject = 1;
            }
        }
        for (size_t i = 0; i + space_len <= pin_len; i++) {
            if (memcmp(pin_ptr + i, space_repair, space_len) == 0) {
                saw_space_repair = 1;
            }
        }
        check(saw_shy_reject, "soft-hyphens@1=reject after refuse_hidden_deletions");
        check(saw_space_repair, "space-variants@1=repair after refuse_hidden_deletions");
        tp_policy_free(strict_policy);
        tp_policy_builder_free(strict_builder);
    }
    check(
        tp_policy_builder_action(builder, TP_STR("emoji@9"), TP_ACTION_REJECT) == TP_STATUS_UNSUPPORTED,
        "unknown rule unsupported"
    );
    size_t message_len = 0;
    check(tp_policy_builder_message(builder, err_buf, sizeof(err_buf), &message_len) == TP_STATUS_OK, "message");
    check(
        message_len == strlen("this build does not know that rule ID")
            && memcmp(err_buf, "this build does not know that rule ID", message_len) == 0,
        "the setter says why at the call"
    );
    check(
        tp_policy_builder_action(builder, TP_STR("emoji@1"), TP_ACTION_REPAIR) == TP_STATUS_POLICY_ERROR,
        "a repair for a rule without one is refused at the call"
    );
    TpPolicy *policy = NULL;
    check(tp_policy_builder_bom(builder, TP_BOM_STRIP) == TP_STATUS_OK, "bom strip");
    check(tp_policy_builder_build(builder, &policy) == TP_STATUS_OK, "build prose any");
    check(policy != NULL, "policy non-null");
    tp_policy_builder_free(builder);

    /* 4. Admit UTF-8 bytes with a signature and a decomposed letter. */
    tp_options_t options = TP_OPTIONS_INIT;
    check(tp_options_for_max_input(1024, &options) == TP_STATUS_OK, "options init");
    check(options.input_bytes == 1024 && options.output_bytes == 4096, "default caps");
    check(options.size == sizeof(tp_options_t), "the library keeps the caller's size");
    /* A policy that repairs sizes its own caps; one that repairs nothing needs less output. */
    tp_options_t sized = TP_OPTIONS_INIT;
    check(tp_policy_options_for_input(policy, 1024, &sized) == TP_STATUS_OK, "policy options");
    check(sized.input_bytes == 1024 && sized.output_bytes == 4096, "a repairing policy's caps");
    /* A struct from an older or broken caller, smaller than ABI 1.0's, is refused untouched. */
    tp_options_t tiny = TP_OPTIONS_INIT;
    tiny.size = 8;
    check(tp_options_for_max_input(1024, &tiny) == TP_STATUS_INVALID_ARGUMENT, "a size below 1.0");
    check(tiny.input_bytes == 0, "nothing written to a struct that is too small");

    const uint8_t utf8_in[] = {0xEF, 0xBB, 0xBF, 'e', 0xCC, 0x81, ' ', 'a'};
    TpAdmission *passed = NULL;
    check(
        tp_admit_bytes(policy, TP_ENCODING_UTF8, utf8_in, sizeof(utf8_in), &options, 0, &passed)
            == TP_STATUS_OK,
        "admit utf8"
    );
    check(tp_admission_outcome(passed) == TP_OUTCOME_PASS, "outcome pass");

    const uint8_t *acc_ptr = NULL;
    size_t acc_len = 0;
    check(tp_admission_accepted_utf8(passed, &acc_ptr, &acc_len) == TP_STATUS_OK, "accepted ok");
    const uint8_t expected_out[] = {0xC3, 0xA9, ' ', 'a'};
    check(acc_len == sizeof(expected_out), "accepted len");
    check(memcmp(acc_ptr, expected_out, acc_len) == 0, "accepted bytes NFC");

    size_t pass_len = 0;
    char *pass_json = admission_json(passed, &pass_len);
    check(strstr(pass_json, "\"rule\":\"non-nfc@1\"") != NULL, "pass repairs name non-nfc");
    check(strstr(pass_json, "\"consumed_signature\":[0,3]") != NULL, "pass ingress consumed the signature");
    free(pass_json);

    /* A buffer one byte short gets the needed length and no bytes. */
    uint8_t *short_buf = malloc(pass_len);
    check(short_buf != NULL, "short buffer malloc");
    memset(short_buf, 0xA5, pass_len);
    size_t short_len = 0;
    check(
        tp_admission_json(passed, short_buf, pass_len - 1, &short_len) == TP_STATUS_BUFFER_TOO_SMALL,
        "admission json into a short buffer"
    );
    check(short_len == pass_len, "short buffer gets the needed length");
    for (size_t i = 0; i < pass_len; i++) {
        check(short_buf[i] == 0xA5, "short buffer untouched");
    }
    free(short_buf);
    tp_admission_free(passed);

    /* 5. A lone surrogate in native UTF-16 is refused at ingress, located in code units. */
    const uint16_t utf16_bad[] = {0x0061u, 0xDC00u};
    TpAdmission *refused = NULL;
    check(tp_admit_utf16(policy, utf16_bad, 2, &options, 1, &refused) == TP_STATUS_OK, "admit utf16");
    check(tp_admission_outcome(refused) == TP_OUTCOME_REFUSE, "outcome refuse");
    check(
        tp_admission_accepted_utf8(refused, &acc_ptr, &acc_len) == TP_STATUS_UNSUPPORTED
            && acc_ptr == NULL && acc_len == 0,
        "no accepted text on a refusal"
    );
    tp_violation_t violation = TP_VIOLATION_INIT;
    check(tp_admission_violation(refused, 0, &violation) == TP_STATUS_OK, "first violation");
    check(
        violation.location == TP_LOCATION_EXACT && violation.reason == TP_REASON_INVALID_ENCODING
            && violation.start == 1 && violation.end == 2 && violation.rule == NULL && violation.rule_len == 0
            && violation.scalar == TP_SCALAR_NONE,
        "the first violation without JSON"
    );
    const char *unpaired = "invalid_encoding:unpaired_low_surrogate";
    check(
        violation.reason_id_len == strlen(unpaired) && memcmp(violation.reason_id, unpaired, strlen(unpaired)) == 0,
        "the violation's catalogue ID"
    );
    const uint8_t *explanation = NULL;
    const uint8_t *next_step = NULL;
    size_t explanation_len = 0;
    size_t next_step_len = 0;
    check(
        tp_explain(violation.reason_id, violation.reason_id_len, &explanation, &explanation_len, &next_step,
                   &next_step_len) == TP_STATUS_OK
            && explanation_len > 0 && next_step_len > 0,
        "the catalogue explains the reason"
    );
    check(
        tp_explain(TP_STR("cr@2"), &explanation, &explanation_len, &next_step, &next_step_len)
                == TP_STATUS_UNSUPPORTED
            && explanation == NULL && explanation_len == 0,
        "an ID the catalogue does not know"
    );
    check(x->admission_checks_not_run(refused) == (TP_CHECK_REPAIRS | TP_CHECK_RULES | TP_CHECK_NORMALIZATION),
          "an ingress refusal leaves the policy's later checks unrun");
    tp_finding_t finding = TP_FINDING_INIT;
    check(x->admission_finding(refused, 0, &finding) == TP_STATUS_OK, "first finding");
    check(finding.location == TP_LOCATION_EXACT && finding.start == 1 && finding.reasons == 1, "the finding");
    check(x->admission_finding(refused, 1, &finding) == TP_STATUS_INVALID_ARGUMENT, "past the last finding");
    check(tp_admission_violation(refused, 1, &violation) == TP_STATUS_INVALID_ARGUMENT, "past the last");
    char *refusal = admission_json(refused, NULL);
    check(strstr(refusal, "{\"at\":{\"stage\":\"ingress\"}") == refusal, "refused at ingress");
    check(
        strstr(refusal, "\"location\":{\"kind\":\"exact\",\"span\":[1,2]},\"reason\":"
                        "{\"error\":\"unpaired_low_surrogate\",\"kind\":\"invalid_encoding\"}") != NULL,
        "refusal locates the surrogate"
    );
    free(refusal);
    tp_admission_free(refused);

    /* A length limit gives its unit, bound and actual length without JSON. */
    TpPolicyBuilder *limited_builder = NULL;
    TpPolicy *limited = NULL;
    check(tp_policy_builder_new(TP_STR(edition), &limited_builder) == TP_STATUS_OK, "limited builder");
    check(tp_policy_builder_limit(limited_builder, TP_UNIT_GRAPHEMES, 0, 0, 1, 3) == TP_STATUS_OK, "limit");
    check(tp_policy_builder_build(limited_builder, &limited) == TP_STATUS_OK, "limited build");
    tp_policy_builder_free(limited_builder);
    TpAdmission *too_long = NULL;
    check(tp_admit_bytes(limited, TP_ENCODING_UTF8, TP_STR("abcd"), &options, 0, &too_long) == TP_STATUS_OK,
          "admit too long");
    tp_violation_t limit = TP_VIOLATION_INIT;
    check(tp_admission_violation(too_long, 0, &limit) == TP_STATUS_OK, "the limit violation");
    check(limit.reason == TP_REASON_LIMIT && limit.unit == TP_UNIT_GRAPHEMES && limit.bound == 3 && limit.actual == 4
              && limit.reason_id_len == strlen("limit:max") && memcmp(limit.reason_id, "limit:max", 9) == 0,
          "a limit's unit, bound and actual length");
    /* Experimental: the finding in words, measured first, as every text writer is. */
    size_t words_len = 0;
    check(x->admission_finding_describe(too_long, 0, NULL, 0, &words_len) == TP_STATUS_BUFFER_TOO_SMALL,
          "describe measures");
    char words[256];
    const char *numbers = " (4 graphemes, at most 3)";
    check(words_len < sizeof(words)
              && x->admission_finding_describe(too_long, 0, (uint8_t *)words, sizeof(words), &words_len)
                     == TP_STATUS_OK
              && words_len > strlen(numbers)
              && memcmp(words + words_len - strlen(numbers), numbers, strlen(numbers)) == 0,
          "a limit described with its numbers");
    tp_admission_free(too_long);
    tp_policy_free(limited);

    /* 6. Zero caps fail closed: a non-empty input is not read. A struct with no size is refused. */
    tp_options_t zero_options = TP_OPTIONS_INIT;
    TpAdmission *none = NULL;
    check(
        tp_admit_bytes(policy, TP_ENCODING_UTF8, (const uint8_t *)"hi", 2, &zero_options, 0, &none)
            == TP_STATUS_INPUT_TOO_LARGE && none == NULL,
        "admit with zero caps"
    );
    memset(&zero_options, 0, sizeof(zero_options));
    check(
        tp_admit_bytes(policy, TP_ENCODING_UTF8, (const uint8_t *)"hi", 2, &zero_options, 0, &none)
            == TP_STATUS_INVALID_ARGUMENT && none == NULL,
        "admit with a zeroed struct"
    );

    /* One byte over the input cap is not read, malformed from its first byte or not. */
    tp_inspection_request_t request;
    memset(&request, 0, sizeof(request));
    TpInspection *not_inspected = NULL;
    const uint8_t malformed[] = {0xFF, 'a', 'b'};
    tp_options_t two = options;
    two.input_bytes = 2;
    check(
        tp_admit_bytes(policy, TP_ENCODING_UTF8, malformed, 3, &two, 0, &none)
            == TP_STATUS_INPUT_TOO_LARGE && none == NULL,
        "malformed input over the cap"
    );
    check(
        x->inspect_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, malformed, 3, &request, &two,
            &not_inspected
        ) == TP_STATUS_INPUT_TOO_LARGE && not_inspected == NULL,
        "inspection over the cap"
    );
    const uint16_t lone[] = {0xDC00u, 0x0061u};
    tp_options_t three = options;
    three.input_bytes = 3;
    check(
        tp_admit_utf16(policy, lone, 2, &three, 0, &none) == TP_STATUS_INPUT_TOO_LARGE && none == NULL,
        "UTF-16 over the cap counts two bytes a unit"
    );
    three.input_bytes = 4;
    TpAdmission *at_cap = NULL;
    check(
        tp_admit_utf16(policy, lone, 2, &three, 0, &at_cap) == TP_STATUS_OK
            && tp_admission_outcome(at_cap) == TP_OUTCOME_REFUSE,
        "UTF-16 at the cap is admitted"
    );
    tp_admission_free(at_cap);

#ifdef SMOKE_HAS_MMAP
    /* The cap is checked before any byte is read: these pages fault when touched. */
    size_t unread_len = 1u << 16;
    void *unread = mmap(NULL, unread_len, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    check(unread != MAP_FAILED, "mmap");
    tp_options_t under = options;
    under.input_bytes = unread_len - 1;
    check(
        tp_admit_bytes(policy, TP_ENCODING_UTF8, unread, unread_len, &under, 0, &none)
            == TP_STATUS_INPUT_TOO_LARGE,
        "unread bytes over the cap"
    );
    check(
        tp_admit_utf16(policy, unread, unread_len / 2, &under, 0, &none) == TP_STATUS_INPUT_TOO_LARGE,
        "unread units over the cap"
    );
    check(
        x->inspect_utf16(
            (const uint8_t *)edition, strlen(edition), unread, unread_len / 2, &request, &under,
            &not_inspected
        ) == TP_STATUS_INPUT_TOO_LARGE,
        "unread inspection input over the cap"
    );
    check(munmap(unread, unread_len) == 0, "munmap");
#endif

    /* The review classification: an override warns, and an input over the cap gives no handle. */
    TpReview *review = NULL;
    const char *rlo = "a\xE2\x80\xAE" "b";
    check(
        x->review_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, (const uint8_t *)rlo,
            strlen(rlo), TP_MEDIUM_STRING, 64, &options, &review
        ) == TP_STATUS_OK,
        "review@1"
    );
    check(x->review_outcome(review) == TP_REVIEW_ATTENTION, "review outcome");
    char *reviewed = review_json(review);
    check(strstr(reviewed, "\"reason\":\"review:direction-override\"") != NULL, "review names the override");
    check(strstr(reviewed, "\"classification\":\"review@1\"") != NULL, "review classification");
    free(reviewed);
    x->review_free(review);
    TpReview *invalid_review = NULL;
    check(
        x->review_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, malformed, 3, TP_MEDIUM_FILE,
            64, &options, &invalid_review
        ) == TP_STATUS_OK,
        "malformed review bytes"
    );
    check(x->review_outcome(invalid_review) == TP_REVIEW_INVALID_ENCODING, "malformed review outcome");
    reviewed = review_json(invalid_review);
    check(
        strstr(reviewed, "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"}")
            != NULL,
        "malformed review bytes ingress"
    );
    check(strstr(reviewed, "\"location\":{\"kind\":\"exact\",\"span\":[0,1]}") != NULL, "malformed review bytes span");
    free(reviewed);
    x->review_free(invalid_review);
    const uint16_t lone_high[] = {'a', 0xD800};
    invalid_review = NULL;
    check(
        x->review_utf16(
            (const uint8_t *)edition, strlen(edition), lone_high, 2, TP_MEDIUM_STRING, 64, &options,
            &invalid_review
        ) == TP_STATUS_OK,
        "malformed review utf16"
    );
    check(x->review_outcome(invalid_review) == TP_REVIEW_INVALID_ENCODING, "malformed review utf16 outcome");
    reviewed = review_json(invalid_review);
    check(
        strstr(reviewed, "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-16\",\"offset_unit\":\"utf16_units\"}")
            != NULL,
        "malformed review utf16 ingress"
    );
    check(strstr(reviewed, "\"location\":{\"kind\":\"exact\",\"span\":[1,2]}") != NULL, "malformed review utf16 span");
    free(reviewed);
    x->review_free(invalid_review);
    TpReview *not_reviewed = NULL;
    check(
        x->review_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, malformed, 3, TP_MEDIUM_FILE,
            64, &two, &not_reviewed
        ) == TP_STATUS_INPUT_TOO_LARGE && not_reviewed == NULL,
        "review over the cap"
    );

    /* 7. The pinned string of the built policy parses back to the same policy. */
    const uint8_t *ps_ptr = NULL;
    size_t ps_len = 0;
    check(tp_policy_string(policy, &ps_ptr, &ps_len) == TP_STATUS_OK, "policy string ok");
    const char *ps_prefix = "tp1:u18.0r1:any:direction-overrides@1=reject,bom=strip,";
    check(ps_len > strlen(ps_prefix) + 17, "policy string length");
    check(memcmp(ps_ptr, ps_prefix, strlen(ps_prefix)) == 0, "policy string prefix");
    check(ps_ptr[ps_len - 17] == ':', "checksum section");

    TpPolicy *parsed = NULL;
    check(
        tp_policy_parse(ps_ptr, ps_len, &parsed, &error, &diag) == TP_STATUS_OK && diag.len == 0,
        "parse pinned string"
    );
    check(error.kind == 0 && error.start == 0 && error.end == 0, "no error on success");
    const uint8_t *parsed_ptr = NULL;
    size_t parsed_len = 0;
    check(tp_policy_string(parsed, &parsed_ptr, &parsed_len) == TP_STATUS_OK, "parsed policy string");
    check(parsed_len == ps_len && memcmp(parsed_ptr, ps_ptr, ps_len) == 0, "pinned string round trip");
    tp_policy_free(parsed);

    char edited[512];
    check(ps_len < sizeof(edited), "policy string fits");
    memcpy(edited, ps_ptr, ps_len);
    edited[ps_len - 1] = edited[ps_len - 1] == '0' ? '1' : '0';
    TpPolicy *bad_string = NULL;
    check(
        tp_policy_parse(
            (const uint8_t *)edited, ps_len, &bad_string, &error, &diag
        ) == TP_STATUS_POLICY_ERROR,
        "edited checksum refused"
    );
    check(bad_string == NULL, "refused string stays null");
    check(error.kind == TP_POLICY_ERROR_CHECKSUM_MISMATCH, "checksum mismatch kind");
    check(error.start == ps_len - 16 && error.end == ps_len, "checksum span");
    check(diag.status == TP_STATUS_OK && diag.len > 0, "checksum diagnostic");
    check(memcmp(err_buf, "checksum", 8) == 0, "diagnostic names the checksum");

    /* 8. Inspect UTF-8 text: "Caf" U+00E9 " " U+0430 has four Latin scalars and one Cyrillic. */
    const char *mixed = "Caf\xc3\xa9 \xd0\xb0";
    const char *absent = "u99";
    check(
        x->inspect_bytes(
            (const uint8_t *)absent, strlen(absent), TP_ENCODING_UTF8, (const uint8_t *)mixed,
            strlen(mixed), &request, &options, &not_inspected
        ) == TP_STATUS_UNSUPPORTED && not_inspected == NULL,
        "inspection refuses an edition this build does not install"
    );
    TpInspection *inspected = NULL;
    check(
        x->inspect_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, (const uint8_t *)mixed,
            strlen(mixed), &request, &options, &inspected
        ) == TP_STATUS_OK,
        "inspect utf8"
    );
    check(x->inspection_outcome(inspected) == TP_INSPECTION_COMPLETE, "inspection complete");
    char *scripts = inspection_json(inspected);
    check(
        strstr(scripts, "\"scripts\":[{\"scalars\":4,\"scripts\":[{\"code\":\"Latn\",\"name\":\"Latin\"}]},"
                        "{\"scalars\":1,\"scripts\":[{\"code\":\"Cyrl\",\"name\":\"Cyrillic\"}]}]}") != NULL,
        "inspection scripts"
    );
    check(strstr(scripts, "\"format\":\"inspection-experimental-3\"") != NULL, "result carries the format");
    check(strstr(scripts, "\"scalars\":null") != NULL, "no scalar table unless asked for");
    free(scripts);
    x->inspection_free(inspected);

    /* The three lowest of six distinct scalars, with the exact total. */
    tp_inspection_request_t table = request;
    table.scalars = 3;
    check(
        x->inspect_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, (const uint8_t *)mixed,
            strlen(mixed), &table, &options, &inspected
        ) == TP_STATUS_OK,
        "inspect with a scalar table"
    );
    char *facts = inspection_json(inspected);
    check(
        strstr(facts, "\"scalars\":{\"items\":[{\"category\":\"Zs\",\"scalar\":32,\"script_set\":null,"
                      "\"white_space\":true},{\"category\":\"Lu\",\"scalar\":67,\"script_set\":0,"
                      "\"white_space\":false},{\"category\":\"Ll\",\"scalar\":97,\"script_set\":0,"
                      "\"white_space\":false}],\"total\":6,\"truncated\":true}") != NULL,
        "scalar table"
    );
    free(facts);
    x->inspection_free(inspected);

    /* 8. Clean a pasted command line: the recipe removes END OF TEXT, and prose accepts the rest.
       The proposed text is never accepted text; only the admission the cleaning lends gives that. */
    const char *recipe = "tx-experimental-1:u18.0r1:remove=U+0003";
    const char *pasted = "echo hi\x03 && rm -rf foo\n";
    TpCleaning *cleaned = NULL;
    check(
        x->clean_bytes(
            policy, TP_STR(recipe), TP_ENCODING_UTF8, TP_STR(pasted), &options, &cleaned, &diag
        ) == TP_STATUS_OK && diag.status == TP_STATUS_OK && diag.len == 0,
        "clean"
    );
    check(x->cleaning_outcome(cleaned) == TP_CLEANING_COMPLETE, "cleaning complete");
    const TpAdmission *cleaned_admission = x->cleaning_admission(cleaned);
    check(tp_admission_outcome(cleaned_admission) == TP_OUTCOME_PASS, "the proposed text is accepted");
    const uint8_t *text = NULL;
    size_t text_len = 0;
    check(tp_admission_accepted_utf8(cleaned_admission, &text, &text_len) == TP_STATUS_OK, "accepted");
    check(text_len == 22 && memcmp(text, "echo hi && rm -rf foo\n", 22) == 0, "accepted text");
    char *record = cleaning_json(cleaned);
    check(
        strstr(record, "{\"changes\":[{\"may_stand_for_character\":true,\"operations\":[0],"
                       "\"original\":[7,8],\"output\":[7,7],"
                       "\"precision\":\"exact\",\"removed\":\"\\u0003\",\"replacement\":\"\",\"rules\":[]}],")
            == record,
        "the change, in input bytes"
    );
    free(record);
    x->cleaning_free(cleaned);

    /* A transform of UTF-16 counts the change's original range in code units, past U+1F600. */
    const uint16_t units_in[] = {0xD83D, 0xDE00, 'a', 0x0003, 'b'};
    check(
        x->transform_utf16(TP_STR(recipe), units_in, 5, &options, &cleaned, NULL) == TP_STATUS_OK,
        "transform utf16"
    );
    check(x->cleaning_admission(cleaned) == NULL, "a transform admits nothing");
    check(x->cleaning_proposed_utf8(cleaned, &text, &text_len) == TP_STATUS_OK, "proposed");
    check(text_len == 6 && memcmp(text, "\xF0\x9F\x98\x80" "ab", 6) == 0, "proposed text");
    record = cleaning_json(cleaned);
    check(strstr(record, "\"original\":[3,4],\"output\":[5,5]") != NULL, "code units in, UTF-8 bytes out");
    free(record);
    x->cleaning_free(cleaned);

    /* A recipe that does not parse is a policy error; malformed input is an outcome, never U+FFFD. */
    check(
        x->transform_bytes(
            TP_STR("tx-experimental-1:u18.0r1:remove=bogus"), TP_ENCODING_UTF8, TP_STR("ab"),
            &options, &cleaned, &diag
        ) == TP_STATUS_POLICY_ERROR && cleaned == NULL && diag.status == TP_STATUS_OK && diag.len > 0,
        "recipe syntax error"
    );
    const uint8_t bad_utf8[] = {'a', 0xFF};
    check(
        x->transform_bytes(TP_STR(recipe), TP_ENCODING_UTF8, bad_utf8, 2, &options, &cleaned, NULL)
            == TP_STATUS_OK,
        "transform malformed"
    );
    check(x->cleaning_outcome(cleaned) == TP_CLEANING_INVALID_ENCODING, "malformed outcome");
    check(x->cleaning_proposed_utf8(cleaned, &text, &text_len) == TP_STATUS_UNSUPPORTED, "no proposed text");
    record = cleaning_json(cleaned);
    check(
        strcmp(record,
               "{\"error\":\"invalid_utf8\",\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\","
               "\"offset_unit\":\"bytes\"},\"location\":{\"kind\":\"exact\",\"span\":[1,2]}}") == 0,
        "malformed record"
    );
    free(record);
    x->cleaning_free(cleaned);

    /* 9. One-call check (experimental): a refusal's words, and a pass's text and changes. */
    {
        char check_buf[1024];
        size_t check_len = 0;
        check(x->check_bytes(policy, TP_ENCODING_UTF8, TP_STR("a\xE2\x80\xAE" "b"), &options, (uint8_t *)check_buf,
                             2, &check_len) == TP_STATUS_BUFFER_TOO_SMALL,
              "check sizes its JSON");
        check(x->check_bytes(policy, TP_ENCODING_UTF8, TP_STR("a\xE2\x80\xAE" "b"), &options, (uint8_t *)check_buf,
                             sizeof check_buf, &check_len) == TP_STATUS_OK,
              "check a refusal");
        const char *refused = "{\"accepted\":false,\"changes\":[],\"checks_not_run\":[\"normalization\"],"
                              "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\","
                              "\"offset_unit\":\"bytes\"},\"messages\":[{\"id\":\"direction-overrides@1\",\"next_step\":\"Remove the direction "
                              "control: in code it can make the code read differently from how it runs, "
                              "and right-to-left text displays correctly without it. If it is meant in code or data, write it "
                              "as an escape of its code point, or name it, so readers see it.\",\"span\":[1,4],"
                              "\"text\":\"contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'a'\"}],"
                              "\"text\":null}";
        check(check_len == strlen(refused) && memcmp(check_buf, refused, check_len) == 0, "check refusal JSON");
        check(x->check_bytes(policy, TP_ENCODING_UTF8, TP_STR("ok \n"), &options, (uint8_t *)check_buf,
                             sizeof check_buf, &check_len) == TP_STATUS_OK,
              "check a pass");
        const char *passed = "{\"accepted\":true,\"changes\":[{\"operations\":[],\"original\":[2,3],\"output\":[2,2],"
                             "\"precision\":\"exact\",\"removed\":\" \",\"replacement\":\"\",\"rules\":"
                             "[\"line-end-whitespace@1\"]}],\"checks_not_run\":[],"
                             "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\","
                             "\"offset_unit\":\"bytes\"},\"messages\":[],"
                             "\"text\":\"ok\\n\"}";
        check(check_len == strlen(passed) && memcmp(check_buf, passed, check_len) == 0, "check pass JSON");
    }

    /* Explicit scalar range builder check (ABI 1.0 addition). */
    {
        TpPolicyBuilder *sb = NULL;
        TpPolicy *sp = NULL;
        check(tp_policy_builder_new(TP_STR("u18.0r1"), &sb) == TP_STATUS_OK, "scalar builder new");
        check(tp_policy_builder_repertoire_scalar_range(sb, 0x2212, 0x2212) == TP_STATUS_OK, "add U+2212");
        check(tp_policy_builder_repertoire_pack(sb, TP_STR("latin-text@1")) == TP_STATUS_OK, "add latin pack after scalar");
        check(tp_policy_builder_repertoire_scalar_range(sb, 0x0009, 0x0009) == TP_STATUS_POLICY_ERROR, "reject ineligible TAB");
        check(tp_policy_builder_build(sb, &sp) == TP_STATUS_OK, "build scalar policy");
        tp_policy_builder_free(sb);
        const uint8_t *sp_str = NULL;
        size_t sp_len = 0;
        check(tp_policy_string(sp, &sp_str, &sp_len) == TP_STATUS_OK, "scalar policy string");
        tp_policy_free(sp);
    }

    tp_policy_free(policy);
    return 0;
}
