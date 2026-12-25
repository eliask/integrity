/*
 * The C contract a consumer relies on, checked from C:
 *
 * - every text writer, the diagnostics included, writes all or nothing at capacities 0, one
 *   short, exact and oversized, into sentinel-filled buffers, through texts with multibyte
 *   characters, and a diagnostic never replaces the call's own status;
 * - every failure of a writer, a NULL handle included, leaves the buffer unchanged and
 *   `*out_len` 0, and a finding with no name has no name result, as its JSON's null says;
 * - a refusal is enumerated by its count, a missing initializer is an error and never the end of
 *   the list, and 120 violations keep 64 with a total of 120;
 * - the refusal information names each stage as the record's `at` does, and the input's units;
 * - a consumed byte-order mark's length is in the refusal information, in the input's units, and
 *   every location counts it, in each encoding;
 * - the same text with a supplementary scalar, admitted as UTF-8, as UTF-16LE bytes and as native
 *   UTF-16 code units, gives the same record once each location is converted to code points, and
 *   each record names its own encoding and units in `ingress`;
 * - a batch admission gives each input the status, outcome and record of its own call, in any
 *   mix of encodings, and a failure of what the inputs share is every input's status;
 * - a struct one byte below its first published size is refused and left unwritten;
 * - an empty accepted text is read by its length.
 *
 * Built and run by check_c.py, with and without AddressSanitizer.
 */
#include "text_policy.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SENTINEL 0xA5

static int failures = 0;

static void check(int cond, const char *what) {
    if (!cond) {
        fprintf(stderr, "c_contract failure: %s\n", what);
        failures++;
    }
}

static const char *EDITION = "u18.0.0-e18.0-cldr49-r1";
static const tp_experimental_v7_t *x;

/* A text writer under test: `call` writes into (buf, cap, len). */
typedef struct writer {
    const char *name;
    tp_status_t (*call)(const struct writer *w, uint8_t *buf, size_t cap, size_t *len);
    const void *handle;
    size_t index;
} writer;

static int all_sentinel(const uint8_t *buf, size_t from, size_t to) {
    for (size_t i = from; i < to; i++) {
        if (buf[i] != SENTINEL) {
            return 0;
        }
    }
    return 1;
}

/* Measure, then write at 0, one short, exact and 7 over, each into a sentinel-filled buffer
   with a guard after it. Returns the text's length. */
static size_t check_writer(const writer *w, int want_multibyte) {
    char what[160];
    size_t needed = 12345;
    tp_status_t status = w->call(w, NULL, 0, &needed);
    snprintf(what, sizeof what, "%s: measuring with NULL and 0 gives BUFFER_TOO_SMALL and the size", w->name);
    check(status == TP_STATUS_BUFFER_TOO_SMALL && needed > 0, what);
    uint8_t *expected = malloc(needed);
    uint8_t *buf = malloc(needed + 8 + 16);
    if (expected == NULL || buf == NULL) {
        check(0, "malloc");
        exit(1);
    }
    size_t len = 0;
    check(w->call(w, expected, needed, &len) == TP_STATUS_OK && len == needed, w->name);
    /* A capacity that ends inside the first multibyte character, where a truncating writer
       would split it. */
    size_t inside = 0;
    for (size_t i = 0; i < needed && inside == 0; i++) {
        if (expected[i] >= 0x80) {
            inside = i + 1;
        }
    }
    snprintf(what, sizeof what, "%s: the text has a multibyte character", w->name);
    check(!want_multibyte || inside != 0, what);
    size_t caps[] = {0, needed - 1, needed, needed + 7, inside};
    for (size_t c = 0; c < (inside != 0 ? 5u : 4u); c++) {
        size_t cap = caps[c];
        memset(buf, SENTINEL, needed + 8 + 16);
        len = 999999;
        status = w->call(w, buf, cap, &len);
        if (cap < needed) {
            snprintf(what, sizeof what, "%s at capacity %zu of %zu: BUFFER_TOO_SMALL, the size, buffer unchanged",
                     w->name, cap, needed);
            check(status == TP_STATUS_BUFFER_TOO_SMALL && len == needed && all_sentinel(buf, 0, needed + 8 + 16),
                  what);
        } else {
            snprintf(what, sizeof what, "%s at capacity %zu of %zu: OK, the whole text, nothing after it", w->name,
                     cap, needed);
            check(status == TP_STATUS_OK && len == needed && memcmp(buf, expected, needed) == 0
                      && all_sentinel(buf, needed, needed + 8 + 16),
                  what);
        }
    }
    free(buf);
    free(expected);
    return needed;
}

static tp_status_t admission_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return tp_admission_json(w->handle, buf, cap, len);
}
static tp_status_t editions_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    (void)w;
    return tp_editions_json(buf, cap, len);
}
static tp_status_t catalogue_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    (void)w;
    return tp_catalogue_json(buf, cap, len);
}
static tp_status_t settings_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return tp_policy_settings_json(w->handle, buf, cap, len);
}
static tp_status_t builder_message(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return tp_policy_builder_message(w->handle, buf, cap, len);
}
static tp_status_t finding_name(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->admission_finding_name(w->handle, w->index, buf, cap, len);
}
static tp_status_t finding_describe(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->admission_finding_describe(w->handle, w->index, buf, cap, len);
}
static tp_status_t findings_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->admission_findings_json(w->handle, buf, cap, len);
}
static tp_status_t scalar_name(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->scalar_name(TP_STR(EDITION), (uint32_t)w->index, buf, cap, len);
}
static tp_status_t inspection_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->inspection_json(w->handle, buf, cap, len);
}
static tp_status_t review_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->review_json(w->handle, buf, cap, len);
}
static tp_status_t cleaning_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->cleaning_json(w->handle, buf, cap, len);
}
static tp_status_t scalar_name_elsewhere(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    return x->scalar_name(TP_STR("u99.0.0-e99.0-cldr99-r1"), (uint32_t)w->index, buf, cap, len);
}
static tp_status_t check_json(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    tp_options_t options = TP_OPTIONS_INIT;
    tp_options_for_max_input(256, &options);
    return x->check_bytes(w->handle, TP_ENCODING_UTF8, TP_STR("Caf\xc3\xa9\xe2\x80\xae"), &options, buf, cap, len);
}

/* A diagnostic as a writer: the call's own status must be `primary` whatever the buffer. */
typedef struct diagnosed {
    tp_status_t primary;
    int which; /* 0: a damaged pin; 1: a missing edition; 2: a recipe that does not parse */
    const TpPolicy *policy;
} diagnosed;

static tp_status_t diagnostic(const writer *w, uint8_t *buf, size_t cap, size_t *len) {
    const diagnosed *d = w->handle;
    tp_diagnostic_t diag = TP_DIAGNOSTIC_INIT;
    diag.buf = buf;
    diag.cap = cap;
    diag.status = 77;
    diag.len = 77;
    tp_status_t status;
    if (d->which == 0) {
        TpPolicy *policy = (TpPolicy *)1;
        tp_policy_error_t error = TP_POLICY_ERROR_INIT;
        status = tp_policy_parse(TP_STR("tp1:u18.0.0-e18.0-cldr49-r1:any:0000000000000000"), &policy, &error, &diag);
        check(policy == NULL && error.kind == TP_POLICY_ERROR_CHECKSUM_MISMATCH,
              "a damaged pin gives no policy and its kind, whatever the diagnostic buffer");
    } else if (d->which == 1) {
        TpPolicy *policy = (TpPolicy *)1;
        status = tp_policy_with_edition(d->policy, TP_STR("u99.0.0-e99.0-cldr99-r1\xc3\xa9"), &policy, &diag);
        check(policy == NULL, "a missing edition gives no policy");
    } else {
        TpCleaning *cleaning = (TpCleaning *)1;
        tp_options_t options = TP_OPTIONS_INIT;
        tp_options_for_max_input(64, &options);
        status = x->transform_bytes(TP_STR("tx-experimental-1:u18.0.0-e18.0-cldr49-r1:remove=bogus"),
                                    TP_ENCODING_UTF8, TP_STR("ab"), &options, &cleaning, &diag);
        check(cleaning == NULL, "a recipe that does not parse gives no cleaning");
    }
    check(status == d->primary, "the call's own status survives any diagnostic buffer");
    *len = diag.len;
    return diag.status;
}

/* The violations of a refusal by the count it gives; an error is reported, never taken as the
   end of the list. Returns the number shown, or -1 for an error. */
static long show_violations(const TpAdmission *admission, int forget_init) {
    tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
    if (tp_admission_refusal_info(admission, &info) != TP_STATUS_OK) {
        return -1;
    }
    long shown = 0;
    for (size_t i = 0; i < info.kept; i++) {
        tp_violation_t violation = TP_VIOLATION_INIT;
        if (forget_init) {
            memset(&violation, 0, sizeof violation);
        }
        if (tp_admission_violation(admission, i, &violation) != TP_STATUS_OK) {
            return -1;
        }
        shown++;
    }
    return shown;
}

static TpPolicy *build(const char *preset, int limit_max) {
    TpPolicyBuilder *builder = NULL;
    TpPolicy *policy = NULL;
    check(tp_policy_builder_new(TP_STR(EDITION), &builder) == TP_STATUS_OK, "builder");
    if (preset != NULL) {
        check(tp_policy_builder_preset(builder, TP_STR(preset)) == TP_STATUS_OK, "preset");
    }
    if (limit_max > 0) {
        check(tp_policy_builder_limit(builder, TP_UNIT_SCALARS, 0, 0, 1, (uint64_t)limit_max) == TP_STATUS_OK, "limit");
    }
    check(tp_policy_builder_build(builder, &policy) == TP_STATUS_OK && policy != NULL, "build");
    tp_policy_builder_free(builder);
    return policy;
}

static TpAdmission *admit(const TpPolicy *policy, tp_encoding_t encoding, const void *input, size_t len) {
    tp_options_t options = TP_OPTIONS_INIT;
    tp_options_for_max_input(4096, &options);
    TpAdmission *admission = NULL;
    check(tp_admit_bytes(policy, encoding, input, len, &options, 1, &admission) == TP_STATUS_OK, "admit");
    return admission;
}

/* The code points before `offset` units of `input`: UTF-8 bytes, UTF-16LE bytes or native code
   units. A continuation byte or a low surrogate starts no code point. */
static uint64_t code_points(tp_encoding_t encoding, const void *input, uint64_t offset) {
    uint64_t count = 0;
    for (uint64_t i = 0; i < offset; i++) {
        if (encoding == TP_ENCODING_UTF8) {
            count += (((const uint8_t *)input)[i] & 0xC0) != 0x80;
        } else if (encoding == TP_ENCODING_UTF16_LE) {
            const uint8_t *bytes = input;
            count += i % 2 == 0 && (bytes[i + 1] & 0xFC) != 0xDC;
        } else {
            count += (((const uint16_t *)input)[i] & 0xFC00) != 0xDC00;
        }
    }
    return count;
}

/* The refusal information's stage and units, and the record's `at` and `ingress`. */
static void check_stage(const TpAdmission *admission, tp_stage_t stage, const char *at, const char *rule,
                        tp_encoding_t encoding, tp_offset_unit_t unit) {
    tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
    check(tp_admission_refusal_info(admission, &info) == TP_STATUS_OK, "refusal info");
    check(info.stage == stage, at);
    check(info.encoding == encoding && info.offset_unit == unit, "the input's encoding and units");
    if (rule != NULL) {
        check(info.repair_rule_len == strlen(rule) && memcmp(info.repair_rule, rule, info.repair_rule_len) == 0,
              "the repair stage names its rule");
    } else {
        check(info.repair_rule_len == 0, "no rule outside a repair stage");
    }
    size_t len = 0;
    tp_admission_json(admission, NULL, 0, &len);
    char *json = malloc(len + 1);
    check(json != NULL && tp_admission_json(admission, (uint8_t *)json, len, &len) == TP_STATUS_OK, "json");
    json[len] = '\0';
    check(strncmp(json, at, strlen(at)) == 0, at);
    check(strstr(json, unit == TP_OFFSET_UNIT_BYTES ? "\"offset_unit\":\"bytes\"" : "\"offset_unit\":\"utf16_units\"")
              != NULL,
          "the record names the same units");
    free(json);
}

int main(void) {
    if (!tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR)) {
        fprintf(stderr, "library ABI %#x\n", (unsigned)tp_abi_version());
        return 1;
    }
    x = tp_experimental_v7();
    check(x != NULL, "tier 7");

    /* Writers. */
    TpPolicy *prose = build("prose@1", 0);
    TpAdmission *refused = admit(prose, TP_ENCODING_UTF8, TP_STR("Caf\xc3\xa9\xe2\x80\xae"));
    writer writers[] = {
        {"tp_admission_json", admission_json, refused, 0},
        {"tp_editions_json", editions_json, NULL, 0},
        {"tp_catalogue_json", catalogue_json, NULL, 0},
        {"tp_policy_settings_json", settings_json, prose, 0},
        {"admission_finding_name", finding_name, refused, 0},
        {"admission_finding_describe", finding_describe, refused, 0},
        {"admission_findings_json", findings_json, refused, 0},
        {"scalar_name", scalar_name, NULL, 0xE9},
        {"check_bytes", check_json, prose, 0},
    };
    int multibyte[] = {1, 0, 0, 0, 0, 0, 0, 0, 1};
    for (size_t i = 0; i < sizeof writers / sizeof writers[0]; i++) {
        check_writer(&writers[i], multibyte[i]);
    }
    /* A failed writer, given a NULL handle or what it cannot name, leaves the buffer unchanged
       and `*out_len` 0, whatever the capacity. */
    {
        static const struct {
            writer w;
            tp_status_t status;
        } failing[] = {
            {{"tp_admission_json", admission_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"tp_policy_settings_json", settings_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"tp_policy_builder_message", builder_message, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"admission_finding_name", finding_name, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"admission_finding_describe", finding_describe, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"admission_findings_json", findings_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"inspection_json", inspection_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"review_json", review_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"cleaning_json", cleaning_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"check_bytes", check_json, NULL, 0}, TP_STATUS_INVALID_ARGUMENT},
            {{"scalar_name of a surrogate", scalar_name, NULL, 0xD800}, TP_STATUS_INVALID_ARGUMENT},
            {{"scalar_name under a missing edition", scalar_name_elsewhere, NULL, 0x41}, TP_STATUS_UNSUPPORTED},
        };
        for (size_t i = 0; i < sizeof failing / sizeof failing[0]; i++) {
            for (size_t cap = 0; cap <= 64; cap += 64) {
                uint8_t buf[64];
                char what[160];
                memset(buf, SENTINEL, sizeof buf);
                size_t len = 12345;
                tp_status_t status = failing[i].w.call(&failing[i].w, cap == 0 ? NULL : buf, cap, &len);
                snprintf(what, sizeof what, "%s fails at capacity %zu with its status, the buffer unchanged and length 0",
                         failing[i].w.name, cap);
                check(status == failing[i].status && len == 0 && all_sentinel(buf, 0, sizeof buf), what);
            }
        }
    }
    /* A finding with no name, a malformed input's or a length limit's, is UNSUPPORTED with length
       0, as `"name":null` in its JSON; a named one is OK. */
    {
        TpPolicy *short_field = build(NULL, 3);
        static const struct {
            const char *input;
            size_t len;
            tp_status_t status;
            const char *json;
        } named[] = {
            {"ok\xff", 3, TP_STATUS_UNSUPPORTED, "\"name\":null"},
            {"abcdef", 6, TP_STATUS_UNSUPPORTED, "\"name\":null"},
            {"\xe2\x80\xae", 3, TP_STATUS_OK, "\"name\":\"RIGHT-TO-LEFT OVERRIDE\""},
        };
        for (size_t i = 0; i < sizeof named / sizeof named[0]; i++) {
            TpAdmission *a = admit(i == 1 ? short_field : prose, TP_ENCODING_UTF8, named[i].input, named[i].len);
            uint8_t buf[64];
            char json[2048];
            size_t len = 12345, json_len = 0;
            memset(buf, SENTINEL, sizeof buf);
            tp_status_t status = x->admission_finding_name(a, 0, buf, sizeof buf, &len);
            check(x->admission_findings_json(a, (uint8_t *)json, sizeof json - 1, &json_len) == TP_STATUS_OK,
                  "findings json");
            json[json_len] = '\0';
            check(status == named[i].status && strstr(json, named[i].json) != NULL
                      && (status == TP_STATUS_OK ? len > 0 : len == 0 && all_sentinel(buf, 0, sizeof buf)),
                  "a finding's name result agrees with its JSON name");
            tp_admission_free(a);
        }
        tp_policy_free(short_field);
    }
    TpPolicyBuilder *builder = NULL;
    tp_policy_builder_new(TP_STR(EDITION), &builder);
    check(tp_policy_builder_action(builder, TP_STR("emoji@9"), TP_ACTION_REJECT) == TP_STATUS_UNSUPPORTED, "setter");
    writer message = {"tp_policy_builder_message", builder_message, builder, 0};
    check_writer(&message, 0);
    check(tp_policy_builder_action(builder, TP_STR("emoji@1"), TP_ACTION_REJECT) == TP_STATUS_OK, "setter");
    size_t len = 99;
    check(tp_policy_builder_message(builder, NULL, 0, &len) == TP_STATUS_OK && len == 0,
          "no message after a setter succeeds: an empty text fits in 0 bytes");
    tp_policy_builder_free(builder);

    diagnosed damaged = {TP_STATUS_POLICY_ERROR, 0, NULL};
    diagnosed missing = {TP_STATUS_UNSUPPORTED, 1, prose};
    diagnosed recipe = {TP_STATUS_POLICY_ERROR, 2, NULL};
    writer diagnostics[] = {
        {"tp_policy_parse diagnostic", diagnostic, &damaged, 0},
        {"tp_policy_with_edition diagnostic", diagnostic, &missing, 0},
        {"transform_bytes diagnostic", diagnostic, &recipe, 0},
    };
    for (size_t i = 0; i < 3; i++) {
        check_writer(&diagnostics[i], i == 1);
    }
    /* A descriptor the call cannot use is refused before the call does anything. */
    {
        TpPolicy *policy = (TpPolicy *)1;
        tp_policy_error_t error = TP_POLICY_ERROR_INIT;
        tp_diagnostic_t zeroed;
        memset(&zeroed, 0, sizeof zeroed);
        check(tp_policy_parse(TP_STR("tp1:x"), &policy, &error, &zeroed) == TP_STATUS_INVALID_ARGUMENT
                  && policy == NULL && error.kind == 0,
              "a zeroed descriptor is an invalid argument, before parsing");
        tp_diagnostic_t no_buffer = TP_DIAGNOSTIC_INIT;
        no_buffer.cap = 8;
        check(tp_policy_parse(TP_STR("tp1:x"), &policy, &error, &no_buffer) == TP_STATUS_INVALID_ARGUMENT,
              "a NULL diagnostic buffer with a capacity is an invalid argument");
        check(tp_policy_parse(TP_STR("tp1:x"), &policy, &error, NULL) == TP_STATUS_POLICY_ERROR,
              "NULL asks for no diagnostic");
    }

    /* Enumeration: by the count, and a missing initializer is an error. */
    check(show_violations(refused, 0) == 2, "both violations shown");
    check(show_violations(refused, 1) == -1, "a missing initializer is reported as an error");
    tp_violation_t violation = TP_VIOLATION_INIT;
    check(tp_admission_violation(refused, 2, &violation) == TP_STATUS_INVALID_ARGUMENT, "at the count");
    {
        char many[121];
        memset(many, 0x01, 120);
        many[120] = '\0';
        TpPolicy *controls = build("prose@1", 0);
        TpAdmission *lots = admit(controls, TP_ENCODING_UTF8, many, 120);
        tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
        check(tp_admission_refusal_info(lots, &info) == TP_STATUS_OK && info.kept == 64 && info.total == 120,
              "120 violations keep 64 with a total of 120");
        check(show_violations(lots, 0) == 64, "64 shown");
        tp_admission_free(lots);
        tp_policy_free(controls);
    }
    {
        tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
        TpAdmission *pass = admit(prose, TP_ENCODING_UTF8, TP_STR("fine"));
        check(tp_admission_refusal_info(pass, &info) == TP_STATUS_UNSUPPORTED, "a pass has no refusal information");
        tp_admission_free(pass);
        tp_refusal_info_t zeroed;
        memset(&zeroed, 0, sizeof zeroed);
        check(tp_admission_refusal_info(refused, &zeroed) == TP_STATUS_INVALID_ARGUMENT, "a zeroed info struct");
    }

    /* Stages and units, as the record gives them. */
    {
        TpAdmission *a = admit(prose, TP_ENCODING_UTF8, "a\xff", 2);
        check_stage(a, TP_STAGE_INGRESS, "{\"at\":{\"stage\":\"ingress\"}", NULL, TP_ENCODING_UTF8, TP_OFFSET_UNIT_BYTES);
        tp_admission_free(a);
        TpPolicyBuilder *b = NULL;
        TpPolicy *trailing = NULL;
        tp_policy_builder_new(TP_STR(EDITION), &b);
        tp_policy_builder_action(b, TP_STR("line-end-whitespace@1"), TP_ACTION_REPAIR);
        tp_policy_builder_build(b, &trailing);
        tp_policy_builder_free(b);
        a = admit(trailing, TP_ENCODING_UTF8, TP_STR("a \xcc\x81"));
        check_stage(a, TP_STAGE_REPAIR, "{\"at\":{\"rule\":\"line-end-whitespace@1\",\"stage\":\"repair\"}",
                    "line-end-whitespace@1", TP_ENCODING_UTF8, TP_OFFSET_UNIT_BYTES);
        tp_admission_free(a);
        tp_policy_free(trailing);
        a = admit(prose, TP_ENCODING_UTF16_LE, "a\0\x2e\x20", 4);
        check_stage(a, TP_STAGE_CANDIDATE, "{\"at\":{\"stage\":\"candidate\"}", NULL, TP_ENCODING_UTF16_LE,
                    TP_OFFSET_UNIT_BYTES);
        tp_admission_free(a);
        TpPolicy *short_field = build(NULL, 3);
        a = admit(short_field, TP_ENCODING_UTF8, TP_STR("abcd"));
        check_stage(a, TP_STAGE_OUTPUT, "{\"at\":{\"stage\":\"output\"}", NULL, TP_ENCODING_UTF8, TP_OFFSET_UNIT_BYTES);
        tp_admission_free(a);
        const uint16_t units[] = {'a', 0x202E};
        tp_options_t options = TP_OPTIONS_INIT;
        tp_options_for_max_input(64, &options);
        check(tp_admit_utf16(prose, units, 2, &options, 0, &a) == TP_STATUS_OK, "admit units");
        check_stage(a, TP_STAGE_CANDIDATE, "{\"at\":{\"stage\":\"candidate\"}", NULL, TP_ENCODING_UTF16_NATIVE,
                    TP_OFFSET_UNIT_UTF16);
        tp_admission_free(a);

        /* An empty accepted text, read by its length. */
        check(tp_admit_bytes(short_field, TP_ENCODING_UTF8, NULL, 0, &options, 0, &a) == TP_STATUS_OK
                  && tp_admission_outcome(a) == TP_OUTCOME_PASS,
              "an empty input passes");
        const uint8_t *text = (const uint8_t *)1;
        size_t text_len = 99;
        check(tp_admission_accepted_utf8(a, &text, &text_len) == TP_STATUS_OK && text_len == 0,
              "an empty accepted text has length 0");
        tp_admission_free(a);
        tp_policy_free(short_field);
    }

    /* A consumed signature: its length in the input's units, which every location counts, as the
       record's `consumed_signature` says. */
    {
        TpPolicyBuilder *b = NULL;
        TpPolicy *strip = NULL;
        tp_policy_builder_new(TP_STR(EDITION), &b);
        tp_policy_builder_preset(b, TP_STR("prose@1"));
        tp_policy_builder_bom(b, TP_BOM_STRIP);
        check(tp_policy_builder_build(b, &strip) == TP_STATUS_OK, "a policy that strips a signature");
        tp_policy_builder_free(b);
        tp_options_t options = TP_OPTIONS_INIT;
        tp_options_for_max_input(64, &options);
        /* 'a' then U+202E, with and without a signature. */
        static const struct {
            tp_encoding_t encoding;
            const char *bytes;
            size_t len;
            uint64_t signature, start;
            const char *record;
        } cases[] = {
            {TP_ENCODING_UTF8, "\xef\xbb\xbf" "a\xe2\x80\xae", 7, 3, 4, "\"consumed_signature\":[0,3]"},
            {TP_ENCODING_UTF8, "a\xe2\x80\xae", 4, 0, 1, "\"consumed_signature\":null"},
            {TP_ENCODING_UTF16_LE, "\xff\xfe" "a\0\x2e\x20", 6, 2, 4, "\"consumed_signature\":[0,2]"},
            {TP_ENCODING_UTF16_BE, "\xfe\xff" "\0a\x20\x2e", 6, 2, 4, "\"consumed_signature\":[0,2]"},
        };
        for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
            TpAdmission *a = NULL;
            tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
            tp_violation_t v = TP_VIOLATION_INIT;
            char json[2048];
            size_t json_len = 0;
            check(tp_admit_bytes(strip, cases[i].encoding, (const uint8_t *)cases[i].bytes, cases[i].len, &options, 0, &a)
                          == TP_STATUS_OK
                      && tp_admission_refusal_info(a, &info) == TP_STATUS_OK && tp_admission_violation(a, 0, &v) == TP_STATUS_OK
                      && tp_admission_json(a, (uint8_t *)json, sizeof json - 1, &json_len) == TP_STATUS_OK,
                  "a refusal with or without a signature");
            json[json_len] = '\0';
            check(info.signature_len == cases[i].signature && v.start == cases[i].start
                      && strstr(json, cases[i].record) != NULL,
                  "the signature's length, counted by every location, as the record says");
            tp_admission_free(a);
        }
        const uint16_t units[] = {0xFEFF, 'a', 0x202E};
        TpAdmission *a = NULL;
        tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
        tp_violation_t v = TP_VIOLATION_INIT;
        check(tp_admit_utf16(strip, units, 3, &options, 0, &a) == TP_STATUS_OK
                  && tp_admission_refusal_info(a, &info) == TP_STATUS_OK && tp_admission_violation(a, 0, &v) == TP_STATUS_OK
                  && info.offset_unit == TP_OFFSET_UNIT_UTF16 && info.signature_len == 0 && v.start == 2,
              "native code units have no signature: a leading U+FEFF is text");
        tp_admission_free(a);
        tp_policy_free(strip);
    }

    /* One text in three encodings: 'x', U+1F600, 'y', U+202E, 'z', U+0001. Each refusal's record
       up to its `ingress`, the diagnostic included, is the same bytes, its `ingress` names its own form, and its violations
       select the same code points. */
    {
        static const uint8_t utf8[] = {'x', 0xF0, 0x9F, 0x98, 0x80, 'y', 0xE2, 0x80, 0xAE, 'z', 0x01};
        static const uint8_t utf16le[] = {'x', 0, 0x3D, 0xD8, 0x00, 0xDE, 'y', 0, 0x2E, 0x20, 'z', 0, 0x01, 0};
        static const uint16_t units[] = {'x', 0xD83D, 0xDE00, 'y', 0x202E, 'z', 0x0001};
        static const struct {
            tp_encoding_t encoding;
            const void *input;
            size_t len;
            const char *ingress;
        } forms[] = {
            {TP_ENCODING_UTF8, utf8, sizeof utf8,
             "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-8\",\"offset_unit\":\"bytes\"}"},
            {TP_ENCODING_UTF16_LE, utf16le, sizeof utf16le,
             "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-16le\",\"offset_unit\":\"bytes\"}"},
            {TP_ENCODING_UTF16_NATIVE, units, sizeof units / sizeof units[0],
             "\"ingress\":{\"consumed_signature\":null,\"encoding\":\"utf-16\",\"offset_unit\":\"utf16_units\"}"},
        };
        enum { FORMS = sizeof forms / sizeof forms[0], KEPT = 3 };
        char head[FORMS][1024];
        uint64_t where[FORMS][KEPT][2];
        tp_options_t options = TP_OPTIONS_INIT;
        tp_options_for_max_input(64, &options);
        for (size_t f = 0; f < FORMS; f++) {
            TpAdmission *a = NULL;
            tp_status_t status = forms[f].encoding == TP_ENCODING_UTF16_NATIVE
                                     ? tp_admit_utf16(prose, forms[f].input, forms[f].len, &options, 1, &a)
                                     : tp_admit_bytes(prose, forms[f].encoding, forms[f].input, forms[f].len, &options,
                                                      1, &a);
            tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
            char json[2048];
            size_t json_len = 0;
            check(status == TP_STATUS_OK && tp_admission_outcome(a) == TP_OUTCOME_REFUSE
                      && tp_admission_refusal_info(a, &info) == TP_STATUS_OK && info.kept == KEPT
                      && tp_admission_json(a, (uint8_t *)json, sizeof json - 1, &json_len) == TP_STATUS_OK,
                  "each encoding refuses the text with three violations");
            json[json_len] = '\0';
            const char *ingress = strstr(json, "\"ingress\":");
            check(ingress != NULL && strncmp(ingress, forms[f].ingress, strlen(forms[f].ingress)) == 0,
                  "each record names its own encoding and units");
            size_t head_len = ingress == NULL ? 0 : (size_t)(ingress - json);
            memcpy(head[f], json, head_len);
            head[f][head_len] = '\0';
            for (size_t i = 0; i < KEPT; i++) {
                tp_violation_t v = TP_VIOLATION_INIT;
                check(tp_admission_violation(a, i, &v) == TP_STATUS_OK, "a violation");
                where[f][i][0] = code_points(forms[f].encoding, forms[f].input, v.start);
                where[f][i][1] = code_points(forms[f].encoding, forms[f].input, v.end);
            }
            tp_admission_free(a);
        }
        for (size_t f = 1; f < FORMS; f++) {
            check(strcmp(head[f], head[0]) == 0, "the record before `ingress` is the same in every encoding");
            check(memcmp(where[f], where[0], sizeof where[0]) == 0,
                  "every violation selects the same code points in every encoding");
        }
        /* U+202E breaks two rules. */
        check(where[0][0][0] == 3 && where[0][0][1] == 4 && where[0][1][0] == 3 && where[0][1][1] == 4
                  && where[0][2][0] == 5 && where[0][2][1] == 6,
              "U+202E is code point 3 and U+0001 code point 5, after the supplementary scalar");
    }

    /* A batch admits each input as one call admits it alone, whatever the others are: UTF-8,
       UTF-16LE bytes and native code units, a pass, a repair, a refusal, malformed input, an
       empty input with no pointer and an input over the input cap, with the same status, outcome
       and record byte for byte. */
    {
        static const uint16_t units[] = {0x0048, 0x00E4, 0xD800};
        static const uint8_t le[] = {'O', 0, 'k', 0};
        static const char long_text[] = "this input is longer than the sixteen-byte input cap";
        const tp_input_t inputs[] = {
            {TP_ENCODING_UTF8, "Hyv\xc3\xa4\xc3\xa4", 7},
            {TP_ENCODING_UTF8, "a\r\nb", 4},
            {TP_ENCODING_UTF8, "a\xe2\x80\xae" "b", 5},
            {TP_ENCODING_UTF8, "a\xff", 2},
            {TP_ENCODING_UTF16_NATIVE, units, 3},
            {TP_ENCODING_UTF16_LE, le, sizeof le},
            {TP_ENCODING_UTF8, NULL, 0},
            {TP_ENCODING_UTF8, long_text, sizeof long_text - 1},
        };
        enum { COUNT = sizeof inputs / sizeof inputs[0] };
        tp_options_t options = TP_OPTIONS_INIT;
        check(tp_options_for_max_input(16, &options) == TP_STATUS_OK, "batch options");
        TpAdmission *batch[COUNT];
        tp_status_t statuses[COUNT];
        check(x->admit_many(prose, inputs, COUNT, &options, 1, batch, statuses) == TP_STATUS_OK, "admit_many");
        for (size_t i = 0; i < COUNT; i++) {
            TpAdmission *alone = NULL;
            tp_status_t status = inputs[i].encoding == TP_ENCODING_UTF16_NATIVE
                ? tp_admit_utf16(prose, inputs[i].ptr, inputs[i].len, &options, 1, &alone)
                : tp_admit_bytes(prose, inputs[i].encoding, inputs[i].ptr, inputs[i].len, &options, 1, &alone);
            check(statuses[i] == status, "each input's status is its own call's");
            check((batch[i] == NULL) == (status != TP_STATUS_OK), "a handle exactly for an admission");
            if (status == TP_STATUS_OK && batch[i] != NULL) {
                check(tp_admission_outcome(batch[i]) == tp_admission_outcome(alone), "the same outcome");
                uint8_t one[1024], other[1024];
                size_t one_len = 0, other_len = 0;
                check(tp_admission_json(batch[i], one, sizeof one, &one_len) == TP_STATUS_OK
                          && tp_admission_json(alone, other, sizeof other, &other_len) == TP_STATUS_OK
                          && one_len == other_len && memcmp(one, other, one_len) == 0,
                      "the same record");
            }
            tp_admission_free(alone);
            tp_admission_free(batch[i]);
        }
        check(statuses[COUNT - 1] == TP_STATUS_INPUT_TOO_LARGE, "the long input alone is too large");
        check(statuses[COUNT - 2] == TP_STATUS_OK, "an empty input with no pointer is admitted");
        /* What the inputs share fails every input, closed. */
        check(x->admit_many(NULL, inputs, COUNT, &options, 1, batch, statuses) == TP_STATUS_INVALID_ARGUMENT
                  && statuses[0] == TP_STATUS_INVALID_ARGUMENT && statuses[COUNT - 1] == TP_STATUS_INVALID_ARGUMENT
                  && batch[0] == NULL && batch[COUNT - 1] == NULL,
              "a NULL policy is every input's status");
    }

    /* A struct one byte below its first published size, which is this header's: refused, and
       nothing past its size field written. */
    {
        union {
            tp_violation_t violation;
            uint8_t bytes[sizeof(tp_violation_t)];
        } u;
        memset(&u, SENTINEL, sizeof u);
        u.violation.size = (uint32_t)sizeof u.violation - 1;
        check(tp_admission_violation(refused, 0, &u.violation) == TP_STATUS_INVALID_ARGUMENT
                  && all_sentinel(u.bytes, sizeof u.violation.size, sizeof u),
              "one byte below the first published size is refused, unwritten");
        tp_violation_t current = TP_VIOLATION_INIT;
        check(tp_admission_violation(refused, 0, &current) == TP_STATUS_OK && current.size == sizeof current,
              "the current size");
    }

    tp_admission_free(refused);
    tp_policy_free(prose);
    if (failures != 0) {
        fprintf(stderr, "c_contract: %d failures\n", failures);
        return 1;
    }
    printf("c_contract: all checks passed\n");
    return 0;
}
