/*
 * The C11 producer and consumer of the edition matrix (run.py), through the C ABI in
 * text_policy.h. It answers the requests agent.rs describes, one JSON line per request line:
 * builders with tp_policy_builder_*, pinned strings with tp_policy_parse, admissions with
 * tp_admit_bytes and inspections with tp_inspect_bytes, printing the library's own JSON.
 */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "text_policy.h"

#define MAX_LINE 65536
#define MAX_FIELDS 8

static tp_options_t options = TP_OPTIONS_INIT;
static uint8_t json[1 << 20];
static uint8_t findings[1 << 20];
static uint8_t descriptions[1 << 20];

static const char *const KINDS[] = {
    "other", "invalid_syntax", "unsupported_version", "unsupported_edition", "unknown_id",
    "duplicate", "redundant_setting", "noncanonical", "checksum_mismatch",
    "unexpected_checksum", "no_repair", "conflicting_limits", "integer_out_of_range",
    "feature_disabled",
};

static int unhex(const char *text, uint8_t *out, size_t *len) {
    size_t n = strlen(text);
    if (n % 2 != 0) {
        return 0;
    }
    for (size_t i = 0; i < n / 2; i++) {
        unsigned value;
        if (sscanf(text + 2 * i, "%2x", &value) != 1) {
            return 0;
        }
        out[i] = (uint8_t)value;
    }
    *len = n / 2;
    return 1;
}

static void print_hex(const uint8_t *bytes, size_t len) {
    putchar('"');
    for (size_t i = 0; i < len; i++) {
        printf("%02x", bytes[i]);
    }
    putchar('"');
}

/* A refusal's findings in words, from the input it read, as a JSON array of strings in
   `descriptions`: 1 when every finding was described. */
static int describe_all(const TpAdmission *admission, const uint8_t *input, size_t input_len, size_t *out_len) {
    static uint8_t words[1 << 16];
    tp_finding_t finding = TP_FINDING_INIT;
    size_t len = 0;
    descriptions[len++] = '[';
    for (size_t i = 0; tp_admission_finding(admission, i, &finding) == TP_STATUS_OK; i++) {
        size_t words_len = 0;
        if (tp_admission_finding_describe(admission, i, TP_ENCODING_UTF8, input, input_len, words, sizeof words,
                                          &words_len) != TP_STATUS_OK ||
            len + 6 * words_len + 4 > sizeof descriptions) {
            return 0;
        }
        if (i > 0) {
            descriptions[len++] = ',';
        }
        descriptions[len++] = '"';
        for (size_t j = 0; j < words_len; j++) {
            uint8_t c = words[j];
            if (c == '"' || c == '\\') {
                descriptions[len++] = '\\';
                descriptions[len++] = c;
            } else if (c < 0x20) {
                len += (size_t)snprintf((char *)descriptions + len, 7, "\\u%04x", c);
            } else {
                descriptions[len++] = c;
            }
        }
        descriptions[len++] = '"';
    }
    descriptions[len++] = ']';
    *out_len = len;
    return 1;
}

static const uint8_t *id(const char *text) {
    return (const uint8_t *)text;
}

static void agent_error(void) {
    puts("{\"error\":{\"status\":\"agent\"}}");
}

static void editions(void) {
    size_t len = 0;
    if (tp_editions_json(json, sizeof json, &len) != TP_STATUS_OK) {
        agent_error();
        return;
    }
    printf("{\"editions\":%.*s}\n", (int)len, (const char *)json);
}

static int split_list(char *list, char **items, int max) {
    int count = 0;
    if (strcmp(list, "-") == 0) {
        return 0;
    }
    for (char *item = strtok(list, ","); item != NULL && count < max; item = strtok(NULL, ",")) {
        items[count++] = item;
    }
    return count;
}

static int configure(TpPolicyBuilder *builder, char **f) {
    char *items[32];
    if (strcmp(f[1], "-") != 0 &&
        tp_policy_builder_preset(builder, id(f[1]), strlen(f[1])) != TP_STATUS_OK) {
        return 0;
    }
    if (strcmp(f[2], "any") == 0) {
        if (tp_policy_builder_repertoire_any(builder) != TP_STATUS_OK) {
            return 0;
        }
    } else {
        int n = split_list(f[2], items, 32);
        for (int i = 0; i < n; i++) {
            if (tp_policy_builder_repertoire_pack(builder, id(items[i]), strlen(items[i])) !=
                TP_STATUS_OK) {
                return 0;
            }
        }
    }
    int n = split_list(f[3], items, 32);
    for (int i = 0; i < n; i++) {
        char *eq = strchr(items[i], '=');
        if (eq == NULL) {
            return 0;
        }
        *eq = '\0';
        const char *action = eq + 1;
        tp_action_t code = strcmp(action, "reject") == 0   ? TP_ACTION_REJECT
                           : strcmp(action, "repair") == 0 ? TP_ACTION_REPAIR
                           : strcmp(action, "permit") == 0 ? TP_ACTION_PERMIT
                                                           : 0;
        if (tp_policy_builder_action(builder, id(items[i]), strlen(items[i]), code) !=
            TP_STATUS_OK) {
            return 0;
        }
    }
    n = split_list(f[4], items, 32);
    for (int i = 0; i < n; i++) {
        char *unit = strtok(items[i], ":");
        char *min = strtok(NULL, ":");
        char *max = strtok(NULL, ":");
        if (unit == NULL || min == NULL || max == NULL) {
            return 0;
        }
        tp_unit_t code = strcmp(unit, "bytes") == 0       ? TP_UNIT_BYTES
                         : strcmp(unit, "scalars") == 0   ? TP_UNIT_SCALARS
                         : strcmp(unit, "utf16") == 0     ? TP_UNIT_UTF16
                         : strcmp(unit, "graphemes") == 0 ? TP_UNIT_GRAPHEMES
                                                          : 0;
        int has_min = strcmp(min, "-") != 0;
        int has_max = strcmp(max, "-") != 0;
        if (tp_policy_builder_limit(builder, code, (uint8_t)has_min,
                                    has_min ? strtoull(min, NULL, 10) : 0, (uint8_t)has_max,
                                    has_max ? strtoull(max, NULL, 10) : 0) != TP_STATUS_OK) {
            return 0;
        }
    }
    tp_bom_t bom = strcmp(f[5], "strip") == 0 ? TP_BOM_STRIP : TP_BOM_TEXT;
    return tp_policy_builder_bom(builder, bom) == TP_STATUS_OK;
}

static void build(char **f) {
    TpPolicyBuilder *builder = NULL;
    tp_status_t status = tp_policy_builder_new(id(f[0]), strlen(f[0]), &builder);
    if (status == TP_STATUS_UNSUPPORTED) {
        puts("{\"error\":{\"status\":\"unsupported\"}}");
        return;
    }
    if (status != TP_STATUS_OK || !configure(builder, f)) {
        tp_policy_builder_free(builder);
        agent_error();
        return;
    }
    TpPolicy *policy = NULL;
    char err[512];
    size_t err_len = 0;
    status = tp_policy_builder_build(builder, &policy, (uint8_t *)err, sizeof err, &err_len);
    tp_policy_builder_free(builder);
    if (status == TP_STATUS_POLICY_ERROR) {
        puts("{\"error\":{\"status\":\"policy_error\"}}");
        return;
    }
    const uint8_t *pin = NULL;
    size_t pin_len = 0;
    if (status != TP_STATUS_OK || tp_policy_string(policy, &pin, &pin_len) != TP_STATUS_OK) {
        tp_policy_free(policy);
        agent_error();
        return;
    }
    printf("{\"pin\":\"%.*s\"}\n", (int)pin_len, (const char *)pin);
    tp_policy_free(policy);
}

static void admit(const char *pin, const char *input_hex) {
    static uint8_t input[MAX_LINE];
    size_t input_len = 0;
    if (!unhex(input_hex, input, &input_len)) {
        agent_error();
        return;
    }
    TpPolicy *policy = NULL;
    tp_policy_error_t error = TP_POLICY_ERROR_INIT;
    tp_status_t status =
        tp_policy_parse(id(pin), strlen(pin), &policy, &error, NULL, 0, NULL);
    if (status == TP_STATUS_POLICY_ERROR) {
        const char *kind = error.kind < sizeof KINDS / sizeof KINDS[0] ? KINDS[error.kind] : "other";
        printf("{\"error\":{\"kind\":\"%s\",\"span\":[%llu,%llu],\"stage\":\"parse\"}}\n", kind,
               (unsigned long long)error.start, (unsigned long long)error.end);
        return;
    }
    TpAdmission *admission = NULL;
    size_t len = 0;
    if (status != TP_STATUS_OK ||
        tp_admit_bytes(policy, TP_ENCODING_UTF8, input, input_len, &options, 1, &admission) !=
            TP_STATUS_OK ||
        tp_admission_json(admission, json, sizeof json, &len) != TP_STATUS_OK) {
        tp_admission_free(admission);
        tp_policy_free(policy);
        agent_error();
        return;
    }
    const uint8_t *accepted = NULL;
    size_t accepted_len = 0;
    const uint8_t *canonical = NULL;
    size_t canonical_len = 0;
    tp_outcome_t outcome = tp_admission_outcome(admission);
    if ((outcome == TP_OUTCOME_PASS &&
         tp_admission_accepted_utf8(admission, &accepted, &accepted_len) != TP_STATUS_OK) ||
        (outcome != TP_OUTCOME_PASS && outcome != TP_OUTCOME_REFUSE) ||
        tp_policy_string(policy, &canonical, &canonical_len) != TP_STATUS_OK) {
        tp_admission_free(admission);
        tp_policy_free(policy);
        agent_error();
        return;
    }
    /* A refusal's experimental findings and their words join its record, as the Python and
       JavaScript bindings give them, so every binding's findings and words are compared too. */
    size_t findings_len = 0;
    size_t descriptions_len = 0;
    if (outcome == TP_OUTCOME_REFUSE &&
        (tp_admission_findings_json(admission, findings, sizeof findings, &findings_len) != TP_STATUS_OK ||
         !describe_all(admission, input, input_len, &descriptions_len))) {
        tp_admission_free(admission);
        tp_policy_free(policy);
        agent_error();
        return;
    }
    fputs("{\"accepted\":", stdout);
    if (outcome == TP_OUTCOME_PASS) {
        print_hex(accepted, accepted_len);
        printf(",\"policy\":\"%.*s\",\"record\":%.*s}\n", (int)canonical_len,
               (const char *)canonical, (int)len, (const char *)json);
    } else {
        printf("null,\"policy\":\"%.*s\",\"record\":%.*s,\"findings\":%.*s,\"descriptions\":%.*s}}\n",
               (int)canonical_len, (const char *)canonical, (int)len - 1, (const char *)json, (int)findings_len,
               (const char *)findings, (int)descriptions_len, (const char *)descriptions);
    }
    tp_admission_free(admission);
    tp_policy_free(policy);
}

static void inspect(const char *edition, const char *input_hex) {
    static uint8_t input[MAX_LINE];
    size_t input_len = 0;
    if (!unhex(input_hex, input, &input_len)) {
        agent_error();
        return;
    }
    tp_inspection_request_t request = {
        .version = TP_EXPERIMENTAL_ABI_VERSION,
        .occurrences = 32,
        .occurrences_per_feature = 8,
        .characters = 32,
        .scalars = 32,
        .every_rule = 1,
        .packs = 1,
    };
    TpInspection *inspection = NULL;
    tp_status_t status = tp_inspect_bytes(id(edition), strlen(edition), TP_ENCODING_UTF8, input,
                                          input_len, &request, &options, &inspection);
    if (status == TP_STATUS_UNSUPPORTED) {
        puts("{\"error\":{\"status\":\"unsupported\"}}");
        return;
    }
    size_t len = 0;
    if (status != TP_STATUS_OK ||
        tp_inspection_json(inspection, json, sizeof json, &len) != TP_STATUS_OK) {
        tp_inspection_free(inspection);
        agent_error();
        return;
    }
    printf("{\"record\":%.*s}\n", (int)len, (const char *)json);
    tp_inspection_free(inspection);
}

int main(void) {
    if (!tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR) ||
        tp_experimental_abi_version() != TP_EXPERIMENTAL_ABI_VERSION ||
        tp_options_for_max_input(65536, &options) != TP_STATUS_OK) {
        fputs("ABI mismatch\n", stderr);
        return 1;
    }
    static char line[MAX_LINE];
    while (fgets(line, sizeof line, stdin) != NULL) {
        line[strcspn(line, "\n")] = '\0';
        char *f[MAX_FIELDS];
        int n = 0;
        for (char *cursor = line; n < MAX_FIELDS;) {
            f[n++] = cursor;
            char *tab = strchr(cursor, '\t');
            if (tab == NULL) {
                break;
            }
            *tab = '\0';
            cursor = tab + 1;
        }
        if (n == 1 && strcmp(f[0], "editions") == 0) {
            editions();
        } else if (n == 7 && strcmp(f[0], "build") == 0) {
            build(f + 1);
        } else if (n == 3 && strcmp(f[0], "admit") == 0) {
            admit(f[1], f[2]);
        } else if (n == 3 && strcmp(f[0], "inspect") == 0) {
            inspect(f[1], f[2]);
        } else {
            agent_error();
        }
        fflush(stdout);
    }
    return 0;
}
