/*
 * Print the size of every stable struct of text_policy.h and the offset and size of each member,
 * one line each, for check_abi.py to compare with layout.txt. A member added to the header must
 * be added here too; the struct's changed size shows a member left out.
 */
#include <stddef.h>
#include <stdio.h>

#include "text_policy.h"

#define SIZE(type) printf("%s sizeof 0 %zu\n", #type, sizeof(type))
#define MEMBER(type, member) \
    printf("%s.%s %zu %zu\n", #type, #member, offsetof(type, member), sizeof(((type *)0)->member))

int main(void) {
    SIZE(tp_options_t);
    MEMBER(tp_options_t, size);
    MEMBER(tp_options_t, input_bytes);
    MEMBER(tp_options_t, output_bytes);
    MEMBER(tp_options_t, storage_bytes);

    SIZE(tp_policy_error_t);
    MEMBER(tp_policy_error_t, size);
    MEMBER(tp_policy_error_t, kind);
    MEMBER(tp_policy_error_t, start);
    MEMBER(tp_policy_error_t, end);
    MEMBER(tp_policy_error_t, edition_start);
    MEMBER(tp_policy_error_t, edition_end);

    SIZE(tp_violation_t);
    MEMBER(tp_violation_t, size);
    MEMBER(tp_violation_t, location);
    MEMBER(tp_violation_t, reason);
    MEMBER(tp_violation_t, scalar);
    MEMBER(tp_violation_t, start);
    MEMBER(tp_violation_t, end);
    MEMBER(tp_violation_t, rule);
    MEMBER(tp_violation_t, rule_len);
    MEMBER(tp_violation_t, reason_id);
    MEMBER(tp_violation_t, reason_id_len);
    MEMBER(tp_violation_t, unit);
    MEMBER(tp_violation_t, bound);
    MEMBER(tp_violation_t, actual);
    return 0;
}
