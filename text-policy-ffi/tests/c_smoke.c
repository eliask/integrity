#include "text_policy.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void check(int cond, const char *msg) {
    if (!cond) {
        fprintf(stderr, "c_smoke failure: %s\n", msg);
        exit(1);
    }
}

static char *read_json_alloc(
    tp_status_t (*fn)(const TpEvaluation *, uint8_t *, size_t, size_t *),
    const TpEvaluation *eval,
    size_t *out_size
) {
    size_t needed = 0;
    tp_status_t st = fn(eval, NULL, 0, &needed);
    check(st == TP_STATUS_BUFFER_TOO_SMALL || st == TP_STATUS_OK, "size probe");
    char *buf = malloc(needed + 1);
    check(buf != NULL, "malloc");
    size_t written = 0;
    st = fn(eval, (uint8_t *)buf, needed, &written);
    check(st == TP_STATUS_OK, "json read");
    check(written == needed, "written == needed");
    buf[written] = '\0';
    if (out_size != NULL) {
        *out_size = written;
    }
    return buf;
}

int main(void) {
    check(tp_abi_version() == TP_ABI_VERSION, "abi version == 1");
    check(tp_evaluation_outcome(NULL) == TP_OUTCOME_INVALID, "null outcome invalid");
    check(tp_evaluation_exhaustion(NULL) == TP_EXHAUSTION_NONE, "null exhaustion none");
    check(tp_evaluation_refusal_class(NULL) == TP_REFUSAL_NONE, "null refusal none");

    /* 1. Query the installed editions JSON. */
    size_t ed_len = 0;
    check(tp_editions_json(NULL, 0, &ed_len) == TP_STATUS_BUFFER_TOO_SMALL, "editions probe");
    char *ed_json = malloc(ed_len + 1);
    check(ed_json != NULL, "ed_json malloc");
    size_t ed_written = 0;
    check(tp_editions_json((uint8_t *)ed_json, ed_len, &ed_written) == TP_STATUS_OK, "editions ok");
    ed_json[ed_written] = '\0';
    check(strstr(ed_json, "u18.0.0-e18.0-cldr49-r1") != NULL, "edition id present");
    free(ed_json);

    /* 2. Compile invalid policy and inspect diagnostic without leaks. */
    const char *bad_doc = "{\"schema\":99}";
    TpPolicy *bad_policy = NULL;
    uint8_t err_buf[128];
    size_t err_len = 0;
    tp_status_t bad_st = tp_policy_compile(
        (const uint8_t *)bad_doc,
        strlen(bad_doc),
        &bad_policy,
        err_buf,
        sizeof(err_buf),
        &err_len
    );
    check(bad_st == TP_STATUS_POLICY_ERROR, "bad policy status");
    check(bad_policy == NULL, "bad policy stays null");
    check(err_len > 0, "bad policy error message non-empty");

    /* 3. Compile unified prose@1 unrestricted policy. */
    const char *policy_doc =
        "{\"schema\":1,\"edition\":\"u18.0.0-e18.0-cldr49-r1\","
        "\"field\":\"prose@1\","
        "\"ingress\":{\"mode\":\"strict\",\"bom\":\"strip-encoded-signature\"},"
        "\"repertoire\":{\"mode\":\"unrestricted\"}}";
    TpPolicy *policy = NULL;
    check(
        tp_policy_compile(
            (const uint8_t *)policy_doc,
            strlen(policy_doc),
            &policy,
            err_buf,
            sizeof(err_buf),
            &err_len
        ) == TP_STATUS_OK,
        "compile prose@1 unrestricted"
    );
    check(policy != NULL, "policy non-null");
    check(err_len == 0, "err_len zero on success");

    const uint8_t *dig_ptr = NULL;
    size_t dig_len = 0;
    check(tp_policy_digest_hex(policy, &dig_ptr, &dig_len) == TP_STATUS_OK, "digest ok");
    check(dig_ptr != NULL && dig_len == 64, "digest 64 hex bytes");

    /* 4. Evaluate UTF-8 bytes with BOM + NFC. */
    tp_budget_t budget;
    memset(&budget, 0, sizeof(budget));
    check(tp_budget_for_max_input(1024, &budget) == TP_STATUS_OK, "budget init");

    tp_report_options_t opts;
    memset(&opts, 0, sizeof(opts));
    check(tp_report_options_default(&opts) == TP_STATUS_OK, "options default");
    opts.edit_map = 1;

    const uint8_t utf8_in[] = {0xEF, 0xBB, 0xBF, 'e', 0xCC, 0x81, ' ', 'a'};
    TpEvaluation *eval_pass = NULL;
    check(
        tp_evaluate_bytes(
            policy,
            TP_ENCODING_UTF8,
            utf8_in,
            sizeof(utf8_in),
            &budget,
            &opts,
            &eval_pass
        ) == TP_STATUS_OK,
        "evaluate utf8 pass"
    );
    check(tp_evaluation_outcome(eval_pass) == TP_OUTCOME_PASS, "outcome pass");

    const uint8_t *acc_ptr = NULL;
    size_t acc_len = 0;
    check(tp_evaluation_accepted_utf8(eval_pass, &acc_ptr, &acc_len) == TP_STATUS_OK, "accepted ok");
    const uint8_t expected_out[] = {0xC3, 0xA9, ' ', 'a'};
    check(acc_len == sizeof(expected_out), "accepted len");
    check(memcmp(acc_ptr, expected_out, acc_len) == 0, "accepted bytes NFC");

    char *ledger = read_json_alloc(tp_evaluation_ledger_json, eval_pass, NULL);
    check(strstr(ledger, "\"non-nfc@1\"") != NULL, "ledger has non-nfc@1");
    free(ledger);

    char *report = read_json_alloc(tp_evaluation_report_json, eval_pass, NULL);
    check(strstr(report, "\"consumed_signature\":[0,3]") != NULL, "report has consumed_signature");
    free(report);
    tp_evaluation_free(eval_pass);

    /* 5. Evaluate native UTF-16 lone surrogate -> Refuse + refusal_json. */
    const uint16_t utf16_bad[] = {0x0061u, 0xDC00u};
    TpEvaluation *eval_ref = NULL;
    check(
        tp_evaluate_utf16(policy, utf16_bad, 2, &budget, &opts, &eval_ref) == TP_STATUS_OK,
        "evaluate utf16 lone surrogate"
    );
    check(tp_evaluation_outcome(eval_ref) == TP_OUTCOME_REFUSE, "outcome refuse");
    check(tp_evaluation_refusal_class(eval_ref) == TP_REFUSAL_INVALID_ENCODING, "invalid encoding");
    check(
        tp_evaluation_accepted_utf8(eval_ref, &acc_ptr, &acc_len) == TP_STATUS_UNSUPPORTED,
        "accepted_utf8 rejected on refuse"
    );
    char *refusal = read_json_alloc(tp_evaluation_refusal_json, eval_ref, NULL);
    check(strstr(refusal, "\"unpaired_low_surrogate\"") != NULL, "refusal json kind");
    free(refusal);
    tp_evaluation_free(eval_ref);

    /* 6. Zero-initialized budget fails closed with Incomplete. */
    tp_budget_t zero_budget;
    memset(&zero_budget, 0, sizeof(zero_budget));
    TpEvaluation *eval_inc = NULL;
    check(
        tp_evaluate_bytes(policy, TP_ENCODING_UTF8, (const uint8_t *)"hi", 2, &zero_budget, NULL, &eval_inc)
            == TP_STATUS_OK,
        "evaluate zero budget"
    );
    check(tp_evaluation_outcome(eval_inc) == TP_OUTCOME_INCOMPLETE, "outcome incomplete");
    check(tp_evaluation_exhaustion(eval_inc) == TP_EXHAUSTION_INPUT_BYTES, "exhaustion input_bytes");
    tp_evaluation_free(eval_inc);

    /* 7. Policy strings: the compiled document's tp1 string, and short and pinned input. */
    const uint8_t *ps_ptr = NULL;
    size_t ps_len = 0;
    check(tp_policy_string(policy, &ps_ptr, &ps_len) == TP_STATUS_OK, "policy string ok");
    const char *ps_prefix = "tp1:u18.0.0-e18.0-cldr49-r1:prose@1:any:bom=strip:";
    check(ps_len == strlen(ps_prefix) + 16, "policy string length");
    check(memcmp(ps_ptr, ps_prefix, strlen(ps_prefix)) == 0, "policy string prefix");
    check(memcmp(ps_ptr + strlen(ps_prefix), dig_ptr, 16) == 0, "checksum is the digest prefix");

    const char *short_policy = "prose@1:any:bom=strip";
    TpPolicy *from_short = NULL;
    check(
        tp_policy_compile_string(
            (const uint8_t *)short_policy,
            strlen(short_policy),
            &from_short,
            err_buf,
            sizeof(err_buf),
            &err_len
        ) == TP_STATUS_OK,
        "compile short policy"
    );
    const uint8_t *short_ptr = NULL;
    size_t short_len = 0;
    check(tp_policy_string(from_short, &short_ptr, &short_len) == TP_STATUS_OK, "short policy string");
    check(short_len == ps_len && memcmp(short_ptr, ps_ptr, ps_len) == 0, "short resolves to pinned");
    tp_policy_free(from_short);

    char edited[128];
    check(ps_len < sizeof(edited), "policy string fits");
    memcpy(edited, ps_ptr, ps_len);
    edited[ps_len - 1] = edited[ps_len - 1] == '0' ? '1' : '0';
    TpPolicy *bad_string = NULL;
    check(
        tp_policy_compile_string(
            (const uint8_t *)edited, ps_len, &bad_string, err_buf, sizeof(err_buf), &err_len
        ) == TP_STATUS_POLICY_ERROR,
        "edited checksum refused"
    );
    check(bad_string == NULL, "refused string stays null");
    check(err_len > 0 && err_len <= sizeof(err_buf), "checksum diagnostic");
    check(memcmp(err_buf, "checksum", 8) == 0, "diagnostic names the checksum");

    /* 8. Scripts in UTF-8 text: "Caf\u00e9 \u0430" has four Latin scalars and one Cyrillic. */
    const char *edition = "u18.0.0-e18.0-cldr49-r1";
    const char *mixed = "Caf\xc3\xa9 \xd0\xb0";
    size_t scripts_len = 0;
    check(
        tp_scripts_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, (const uint8_t *)mixed,
            strlen(mixed), &budget, NULL, 0, &scripts_len
        ) == TP_STATUS_BUFFER_TOO_SMALL,
        "scripts probe"
    );
    const char *absent = "u99.0.0-e99.0-cldr99-r1";
    size_t absent_len = 0;
    check(
        tp_scripts_bytes(
            (const uint8_t *)absent, strlen(absent), TP_ENCODING_UTF8, (const uint8_t *)mixed,
            strlen(mixed), &budget, NULL, 0, &absent_len
        ) == TP_STATUS_UNSUPPORTED,
        "scripts refuse an edition this build does not install"
    );
    char *scripts = malloc(scripts_len + 1);
    check(scripts != NULL, "scripts malloc");
    size_t scripts_written = 0;
    check(
        tp_scripts_bytes(
            (const uint8_t *)edition, strlen(edition), TP_ENCODING_UTF8, (const uint8_t *)mixed,
            strlen(mixed), &budget, (uint8_t *)scripts, scripts_len, &scripts_written
        ) == TP_STATUS_OK && scripts_written == scripts_len,
        "scripts json"
    );
    scripts[scripts_written] = '\0';
    check(
        strstr(scripts, "{\"counts\":[{\"scalars\":4,\"scripts\":[{\"code\":\"Latn\",\"name\":\"Latin\"}]},"
                        "{\"scalars\":1,\"scripts\":[{\"code\":\"Cyrl\",\"name\":\"Cyrillic\"}]}]") == scripts,
        "scripts counts"
    );
    check(strstr(scripts, "\"outcome\":\"complete\"") != NULL, "scripts complete");
    free(scripts);

    /* 9. WASM allocator sanity check. */
    uint8_t *z = tp_wasm_alloc(0);
    check(z != NULL && (((uintptr_t)z) % 8u) == 0u, "wasm alloc(0) aligned non-null");
    tp_wasm_dealloc(z, 0);

    tp_policy_free(policy);
    return 0;
}
