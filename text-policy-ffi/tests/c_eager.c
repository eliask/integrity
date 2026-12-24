/*
 * An ordinary program that uses experimental tier 7 when the library has it, built with eager
 * binding (-Wl,-z,now) by check_c.py and run unchanged against the matching library and against
 * stand-ins for later compatible ones. It must start against each, and pass and refuse through
 * stable admission whatever the tier, never treating a missing tier or an unknown outcome as a
 * decision.
 */
#include "text_policy.h"

#include <stdio.h>
#include <string.h>

int main(void) {
    if (!tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR)) {
        printf("incompatible library\n");
        return 2;
    }
    const tp_experimental_v7_t *x = tp_experimental_v7();
    printf("tier 7: %s\n", x != NULL ? "yes" : "no");
    TpPolicyBuilder *builder = NULL;
    TpPolicy *policy = NULL;
    if (tp_policy_builder_new(TP_STR("u18.0.0-e18.0-cldr49-r1"), &builder) != TP_STATUS_OK
        || tp_policy_builder_preset(builder, TP_STR("label@1")) != TP_STATUS_OK
        || tp_policy_builder_build(builder, &policy) != TP_STATUS_OK) {
        printf("no policy\n");
        return 2;
    }
    tp_policy_builder_free(builder);
    tp_options_t options = TP_OPTIONS_INIT;
    tp_policy_options_for_input(policy, 256, &options);
    const char *values[] = {"Caf\xc3\xa9", "a\xe2\x80\xae" "b"};
    for (size_t i = 0; i < 2; i++) {
        TpAdmission *admission = NULL;
        if (tp_admit_bytes(policy, TP_ENCODING_UTF8, TP_STR(values[i]), &options, 0, &admission) != TP_STATUS_OK) {
            printf("no decision\n");
            continue;
        }
        tp_outcome_t outcome = tp_admission_outcome(admission);
        if (outcome == TP_OUTCOME_PASS) {
            const uint8_t *text = NULL;
            size_t len = 0;
            tp_admission_accepted_utf8(admission, &text, &len);
            printf("accept %zu bytes\n", len);
        } else if (outcome == TP_OUTCOME_REFUSE) {
            size_t findings = 0;
            uint8_t words[256];
            size_t words_len = 0;
            if (x != NULL && x->admission_finding_count(admission, &findings) == TP_STATUS_OK && findings > 0
                && x->admission_finding_describe(admission, 0, words, sizeof words, &words_len) == TP_STATUS_OK) {
                printf("refuse: ");
                fwrite(words, 1, words_len, stdout);
                printf("\n");
            } else {
                tp_refusal_info_t info = TP_REFUSAL_INFO_INIT;
                tp_violation_t violation = TP_VIOLATION_INIT;
                if (tp_admission_refusal_info(admission, &info) == TP_STATUS_OK && info.kept > 0
                    && tp_admission_violation(admission, 0, &violation) == TP_STATUS_OK) {
                    printf("refuse: ");
                    fwrite(violation.reason_id, 1, violation.reason_id_len, stdout);
                    printf(" at %llu..%llu of %llu violations\n", (unsigned long long)violation.start,
                           (unsigned long long)violation.end, (unsigned long long)info.total);
                } else {
                    printf("refuse\n");
                }
            }
        } else {
            printf("no decision: outcome %u\n", (unsigned)outcome);
        }
        tp_admission_free(admission);
    }
    tp_policy_free(policy);
    return 0;
}
