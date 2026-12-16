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

struct EvalDeleter {
    void operator()(TpEvaluation* e) const noexcept { tp_evaluation_free(e); }
};

using PolicyPtr = std::unique_ptr<TpPolicy, PolicyDeleter>;
using BuilderPtr = std::unique_ptr<TpPolicyBuilder, BuilderDeleter>;
using EvalPtr = std::unique_ptr<TpEvaluation, EvalDeleter>;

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
    const std::string edition = "u18.0.0-e18.0-cldr49-r1";
    TpPolicyBuilder* raw_builder = nullptr;
    require(tp_policy_builder_new(bytes(edition), edition.size(), &raw_builder) == TP_STATUS_OK, "builder new");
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

std::string eval_accepted_utf8(const TpEvaluation* ev) {
    const uint8_t* ptr = nullptr;
    size_t len = 0;
    require(tp_evaluation_accepted_utf8(ev, &ptr, &len) == TP_STATUS_OK, "accepted utf8");
    return std::string(reinterpret_cast<const char*>(ptr), len);
}

}  // namespace

int main() {
    require(tp_abi_version() == TP_ABI_VERSION, "ABI version mismatch");

    const std::string editions = read_json_buf(
        [](uint8_t* buf, size_t cap, size_t* len) { return tp_editions_json(buf, cap, len); });
    require(editions.find("u18.0.0-e18.0-cldr49-r1") != std::string::npos, "compiled edition");

    tp_options_t options{};
    require(tp_options_for_max_input(4096, &options) == TP_STATUS_OK, "options init");

    tp_report_options_t opts{};
    require(tp_report_options_default(&opts) == TP_STATUS_OK, "report options init");
    opts.edit_map = 1;

    const PolicyPtr label = preset_policy("label@1");
    const PolicyPtr prose = preset_policy("prose@1");

    // The pinned string parses back to the same policy.
    const std::string pinned = policy_string(label.get());
    require(pinned.rfind("tp1:u18.0.0-e18.0-cldr49-r1:any:", 0) == 0, "pinned string prefix");
    TpPolicy* parsed_raw = nullptr;
    require(
        tp_policy_parse(bytes(pinned), pinned.size(), &parsed_raw, nullptr, 0, nullptr) == TP_STATUS_OK,
        "parse pinned string");
    const PolicyPtr parsed(parsed_raw);
    require(policy_string(parsed.get()) == pinned, "pinned string round trip");

    // UTF-8 repair and ledger under label@1
    const std::string repair_input = "  hi e\xCC\x81  ";
    TpEvaluation* ev_raw = nullptr;
    require(
        tp_evaluate_bytes(
            label.get(),
            TP_ENCODING_UTF8,
            reinterpret_cast<const uint8_t*>(repair_input.data()),
            repair_input.size(),
            &options,
            &opts,
            &ev_raw) == TP_STATUS_OK,
        "evaluate utf8");
    const EvalPtr ev(ev_raw);
    require(tp_evaluation_outcome(ev.get()) == TP_OUTCOME_PASS, "label repair pass");
    require(eval_accepted_utf8(ev.get()) == "hi \xC3\xA9", "repaired utf8 output");

    const std::string ledger = read_json_buf([&](uint8_t* buf, size_t cap, size_t* len) {
        return tp_evaluation_ledger_json(ev.get(), buf, cap, len);
    });
    require(ledger.find("outer-whitespace@1") != std::string::npos, "ledger outer whitespace");
    require(ledger.find("non-nfc@1") != std::string::npos, "ledger non-nfc");

    // Native UTF-16 lone surrogate refusal
    const std::u16string bad_u16 = {u'a', static_cast<char16_t>(0xD800), u'b'};
    TpEvaluation* u16_raw = nullptr;
    require(
        tp_evaluate_utf16(
            prose.get(),
            reinterpret_cast<const uint16_t*>(bad_u16.data()),
            bad_u16.size(),
            &options,
            &opts,
            &u16_raw) == TP_STATUS_OK,
        "evaluate utf16");
    const EvalPtr ev_u16(u16_raw);
    require(tp_evaluation_outcome(ev_u16.get()) == TP_OUTCOME_REFUSE, "lone surrogate refuse");
    require(
        tp_evaluation_refusal_class(ev_u16.get()) == TP_REFUSAL_INVALID_ENCODING,
        "lone surrogate refusal class");

    // Registered non-emoji variation sequences vs unregistered selector under prose@1
    for (const char* valid_vs : {"0\xEF\xB8\x80", "\xE3\x90\x82\xF3\xA0\x84\x80", "\xE2\x80\x98\xEF\xB8\x80"}) {
        TpEvaluation* vs_raw = nullptr;
        require(
            tp_evaluate_bytes(
                prose.get(),
                TP_ENCODING_UTF8,
                reinterpret_cast<const uint8_t*>(valid_vs),
                std::strlen(valid_vs),
                &options,
                &opts,
                &vs_raw) == TP_STATUS_OK,
            "evaluate registered vs");
        const EvalPtr ev_vs(vs_raw);
        require(tp_evaluation_outcome(ev_vs.get()) == TP_OUTCOME_PASS, "registered vs pass");
    }

    const char* bad_vs = "A\xEF\xB8\x80";
    TpEvaluation* bad_vs_raw = nullptr;
    require(
        tp_evaluate_bytes(
            prose.get(),
            TP_ENCODING_UTF8,
            reinterpret_cast<const uint8_t*>(bad_vs),
            std::strlen(bad_vs),
            &options,
            &opts,
            &bad_vs_raw) == TP_STATUS_OK,
        "evaluate unregistered vs");
    const EvalPtr ev_bad_vs(bad_vs_raw);
    require(tp_evaluation_outcome(ev_bad_vs.get()) == TP_OUTCOME_REFUSE, "unregistered vs refuse");
    require(tp_evaluation_refusal_class(ev_bad_vs.get()) == TP_REFUSAL_RULE, "unregistered vs rule");

    // An output cap below the repaired text stops the call with no evaluation.
    tp_options_t short_output = options;
    short_output.output_bytes = 4;
    TpEvaluation* capped_raw = nullptr;
    require(
        tp_evaluate_bytes(
            label.get(),
            TP_ENCODING_UTF8,
            reinterpret_cast<const uint8_t*>(repair_input.data()),
            repair_input.size(),
            &short_output,
            &opts,
            &capped_raw) == TP_STATUS_OUTPUT_CAPACITY,
        "output cap");
    require(capped_raw == nullptr, "no evaluation past the output cap");

    return 0;
}
