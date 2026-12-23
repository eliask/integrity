#include "text_policy.h"

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

namespace {

struct PolicyDeleter {
    void operator()(TpPolicy* p) const noexcept { tp_policy_free(p); }
};

struct BuilderDeleter {
    void operator()(TpPolicyBuilder* b) const noexcept { tp_policy_builder_free(b); }
};

struct AdmissionDeleter {
    void operator()(TpAdmission* a) const noexcept { tp_admission_free(a); }
};

struct InspectionDeleter {
    void operator()(TpInspection* i) const noexcept { tp_inspection_free(i); }
};

using PolicyPtr = std::unique_ptr<TpPolicy, PolicyDeleter>;
using BuilderPtr = std::unique_ptr<TpPolicyBuilder, BuilderDeleter>;
using AdmissionPtr = std::unique_ptr<TpAdmission, AdmissionDeleter>;
using InspectionPtr = std::unique_ptr<TpInspection, InspectionDeleter>;

const std::string kEdition = "u18.0.0-e18.0-cldr49-r1";

void require(bool cond, const char* msg) {
    if (!cond) {
        std::fprintf(stderr, "cpp_smoke failure: %s\n", msg);
        std::abort();
    }
}

template <typename Fn>
std::string read_json_buf(Fn&& fn) {
    size_t len = 0;
    tp_status_t st = fn(nullptr, 0, &len);
    require(st == TP_STATUS_OK || st == TP_STATUS_BUFFER_TOO_SMALL, "size query status");
    std::vector<uint8_t> buf(len);
    st = fn(buf.data(), buf.size(), &len);
    require(st == TP_STATUS_OK, "buffer write status");
    return std::string(reinterpret_cast<const char*>(buf.data()), len);
}

const uint8_t* bytes(const std::string& text) { return reinterpret_cast<const uint8_t*>(text.data()); }

PolicyPtr preset_policy(const std::string& preset) {
    TpPolicyBuilder* raw_builder = nullptr;
    require(tp_policy_builder_new(bytes(kEdition), kEdition.size(), &raw_builder) == TP_STATUS_OK, "builder new");
    const BuilderPtr builder(raw_builder);
    require(tp_policy_builder_preset(builder.get(), bytes(preset), preset.size()) == TP_STATUS_OK, "preset");
    require(tp_policy_builder_repertoire_any(builder.get()) == TP_STATUS_OK, "repertoire any");
    TpPolicy* raw = nullptr;
    std::vector<uint8_t> err(512);
    size_t err_len = 0;
    const tp_status_t st = tp_policy_builder_build(builder.get(), &raw, err.data(), err.size(), &err_len);
    if (st != TP_STATUS_OK) {
        std::fprintf(
            stderr,
            "policy build failed (%u): %.*s\n",
            static_cast<unsigned>(st),
            static_cast<int>(err_len),
            reinterpret_cast<const char*>(err.data()));
        std::abort();
    }
    return PolicyPtr(raw);
}

std::string policy_string(const TpPolicy* policy) {
    const uint8_t* ptr = nullptr;
    size_t len = 0;
    require(tp_policy_string(policy, &ptr, &len) == TP_STATUS_OK, "policy string");
    return std::string(reinterpret_cast<const char*>(ptr), len);
}

AdmissionPtr admit(const TpPolicy* policy, const std::string& text, const tp_options_t& options) {
    TpAdmission* raw = nullptr;
    require(
        tp_admit_bytes(policy, TP_ENCODING_UTF8, bytes(text), text.size(), &options, 0, &raw) == TP_STATUS_OK,
        "admit utf8");
    return AdmissionPtr(raw);
}

std::string accepted_utf8(const TpAdmission* admission) {
    const uint8_t* ptr = nullptr;
    size_t len = 0;
    require(tp_admission_accepted_utf8(admission, &ptr, &len) == TP_STATUS_OK, "accepted utf8");
    return std::string(reinterpret_cast<const char*>(ptr), len);
}

std::string admission_json(const TpAdmission* admission) {
    return read_json_buf([&](uint8_t* buf, size_t cap, size_t* len) {
        return tp_admission_json(admission, buf, cap, len);
    });
}

}  // namespace

int main() {
    require(tp_abi_compatible(tp_abi_version(), TP_ABI_VERSION_MAJOR, TP_ABI_VERSION_MINOR), "ABI version mismatch");
    // Negotiate the experimental calls: the layouts and the result format.
    const std::string format = "inspection-experimental-3";
    require(tp_experimental_abi_version() == TP_EXPERIMENTAL_ABI_VERSION, "experimental ABI version mismatch");
    const uint8_t* tag = nullptr;
    size_t tag_len = 0;
    require(tp_inspection_format(&tag, &tag_len) == TP_STATUS_OK, "inspection format");
    require(std::string(reinterpret_cast<const char*>(tag), tag_len) == format, "inspection format mismatch");

    const std::string editions = read_json_buf(
        [](uint8_t* buf, size_t cap, size_t* len) { return tp_editions_json(buf, cap, len); });
    require(editions.find(kEdition) != std::string::npos, "compiled edition");

    tp_options_t options = TP_OPTIONS_INIT;
    require(tp_options_for_max_input(4096, &options) == TP_STATUS_OK, "options init");

    const PolicyPtr label = preset_policy("label@1");
    const PolicyPtr prose = preset_policy("prose@1");

    // The pinned string parses back to the same policy.
    const std::string pinned = policy_string(label.get());
    require(pinned.rfind("tp1:u18.0.0-e18.0-cldr49-r1:any:", 0) == 0, "pinned string prefix");
    TpPolicy* parsed_raw = nullptr;
    require(
        tp_policy_parse(bytes(pinned), pinned.size(), &parsed_raw, nullptr, nullptr, 0, nullptr) == TP_STATUS_OK,
        "parse pinned string");
    const PolicyPtr parsed(parsed_raw);
    require(policy_string(parsed.get()) == pinned, "pinned string round trip");

    // UTF-8 repairs under label@1.
    const std::string repair_input = "  hi e\xCC\x81  ";
    const AdmissionPtr repaired = admit(label.get(), repair_input, options);
    require(tp_admission_outcome(repaired.get()) == TP_OUTCOME_PASS, "label repair pass");
    require(accepted_utf8(repaired.get()) == "hi \xC3\xA9", "repaired utf8 output");
    const std::string repairs = admission_json(repaired.get());
    require(repairs.find("\"rule\":\"outer-whitespace@1\"") != std::string::npos, "outer whitespace repair");
    require(repairs.find("\"rule\":\"non-nfc@1\"") != std::string::npos, "non-nfc repair");

    // A native UTF-16 lone surrogate is refused at ingress.
    const std::u16string bad_u16 = {u'a', static_cast<char16_t>(0xD800), u'b'};
    TpAdmission* u16_raw = nullptr;
    require(
        tp_admit_utf16(
            prose.get(), reinterpret_cast<const uint16_t*>(bad_u16.data()), bad_u16.size(), &options, 0, &u16_raw)
            == TP_STATUS_OK,
        "admit utf16");
    const AdmissionPtr lone(u16_raw);
    require(tp_admission_outcome(lone.get()) == TP_OUTCOME_REFUSE, "lone surrogate refuse");
    require(
        admission_json(lone.get()).find("\"error\":\"unpaired_high_surrogate\"") != std::string::npos,
        "lone surrogate refusal");

    // Registered non-emoji variation sequences pass prose@1; an unregistered selector does not.
    for (const char* valid_vs : {"0\xEF\xB8\x80", "\xE3\x90\x82\xF3\xA0\x84\x80", "\xE2\x80\x98\xEF\xB8\x80"}) {
        require(
            tp_admission_outcome(admit(prose.get(), valid_vs, options).get()) == TP_OUTCOME_PASS,
            "registered vs pass");
    }
    const AdmissionPtr bad_vs = admit(prose.get(), "A\xEF\xB8\x80", options);
    require(tp_admission_outcome(bad_vs.get()) == TP_OUTCOME_REFUSE, "unregistered vs refuse");
    require(
        admission_json(bad_vs.get()).find("\"rule\":\"invisibles@1\"") != std::string::npos,
        "unregistered vs violates invisibles@1");

    // An output cap below the repaired text stops the call with no admission.
    tp_options_t short_output = options;
    short_output.output_bytes = 4;
    TpAdmission* capped_raw = nullptr;
    require(
        tp_admit_bytes(
            label.get(), TP_ENCODING_UTF8, bytes(repair_input), repair_input.size(), &short_output, 0, &capped_raw)
            == TP_STATUS_OUTPUT_CAPACITY,
        "output cap");
    require(capped_raw == nullptr, "no admission past the output cap");

    // Inspection locates a zero width space in UTF-16 code units.
    const std::u16string zwsp = {u'a', static_cast<char16_t>(0x200B), u'b'};
    tp_inspection_request_t request{};
    request.version = TP_EXPERIMENTAL_ABI_VERSION;
    request.every_rule = 1;
    request.packs = 1;
    request.occurrences = 8;
    request.occurrences_per_feature = 8;
    TpInspection* inspection_raw = nullptr;
    require(
        tp_inspect_utf16(
            bytes(kEdition), kEdition.size(), reinterpret_cast<const uint16_t*>(zwsp.data()), zwsp.size(),
            &request, &options, &inspection_raw) == TP_STATUS_OK,
        "inspect utf16");
    const InspectionPtr inspection(inspection_raw);
    require(tp_inspection_outcome(inspection.get()) == TP_INSPECTION_COMPLETE, "inspection complete");
    const std::string counted = read_json_buf([&](uint8_t* buf, size_t cap, size_t* len) {
        return tp_inspection_json(inspection.get(), buf, cap, len);
    });
    require(
        counted.find("{\"feature\":\"rule/invisibles@1\",\"location\":{\"kind\":\"exact\",\"span\":[1,2]}")
            != std::string::npos,
        "zero width space in code units");
    require(counted.find("\"format\":\"" + format + "\"") != std::string::npos, "result carries the format");

    return 0;
}
