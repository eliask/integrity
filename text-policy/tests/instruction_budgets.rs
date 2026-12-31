//! Deterministic instruction-count (Callgrind `Ir`) and allocation-count budgets for the five
//! main workloads: clean ASCII, Finnish, multilingual, a 12-byte label call, and a finding-dense
//! input. With `INTEGRITY_CORPORA` set to the corpora directory, slices of FLORES-200 dev
//! (`flores-200/flores200_dataset/dev/` under it) add real Finnish and multilingual text.
//!
//! Each budget is set from the measured value + 10% margin, and every run prints measured vs
//! budget. When `valgrind` is absent (and `INTEGRITY_REQUIRE_CALLGRIND` is unset), the
//! deterministic allocation-count checks still run.
#![allow(unsafe_code)] // The counting allocator.
#![allow(
    clippy::cast_precision_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

mod support {
    pub mod callgrind;
}

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::PathBuf;
use std::time::Duration;

use support::callgrind::{measure_ir, valgrind_or_skip};
use text_policy::inspection::review::{Medium, RULES as REVIEW_RULES, ReviewRequest, review};
use text_policy::{
    Action, Edition, Input, Options, PackId, PackSet, Policy, PolicyBuilder, PresetId, Repertoire,
    RuleId,
};

const EDITION: Edition = Edition::U18;
const WORKER_ENV: &str = "INTEGRITY_BUDGET_WORKER";
const RATIO_WORKER_ENV: &str = "INTEGRITY_RATIO_WORKER";
const CALLGRIND_TIMEOUT: Duration = Duration::from_secs(120);
// Fixed setup/call overhead allowed above `2 * matching_admit_ir` in the ratio check.
const RATIO_SLACK_IR: u64 = 250_000;

#[derive(Clone, Copy, Default)]
struct Heap {
    active: bool,
    allocs: u64,
}

thread_local! {
    static HEAP: Cell<Heap> = const { Cell::new(Heap { active: false, allocs: 0 }) };
}

struct Counting;

// SAFETY: Delegates directly to `System` while incrementing a thread-local counter.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = HEAP.try_with(|c| {
            let mut h = c.get();
            if h.active {
                h.allocs += 1;
                c.set(h);
            }
        });
        // SAFETY: Caller upholds `GlobalAlloc::alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = HEAP.try_with(|c| {
            let mut h = c.get();
            if h.active {
                h.allocs += 1;
                c.set(h);
            }
        });
        // SAFETY: Caller upholds `GlobalAlloc::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller upholds `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = HEAP.try_with(|c| {
            let mut h = c.get();
            if h.active {
                h.allocs += 1;
                c.set(h);
            }
        });
        // SAFETY: Caller upholds `GlobalAlloc::realloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn prose_policy() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap()
}

fn label_policy() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .build()
        .unwrap()
}

fn matching_admit_policy() -> Policy {
    let mut b = PolicyBuilder::new(EDITION).repertoire(Repertoire::unrestricted());
    for rule in REVIEW_RULES {
        b = b.action(rule, Action::Reject);
    }
    b.action(RuleId::CONTROLS_EXCEPT_LF, Action::Reject)
        .build()
        .unwrap()
}

fn mixed_word_sample() -> String {
    "a\u{0430}".repeat(4000)
}

fn finnish_sample() -> String {
    "Hyvää päivää! Äänekoski, Jyväskylä ja Oulu ovat suomalaisia kaupunkeja. \
     Tekstin eheyden tarkistus löytää piilotetut merkit nopeasti ja luotettavasti.\n"
        .repeat(64)
}

fn multilingual_sample() -> String {
    "English plain sentence with punctuation, numbers 12345, and words. \
     Suomi: Hyvää yötä ja kiitos. \
     Ελληνικά: Καλημέρα κόσμε. \
     Русский: Привет, мир! \
     العربية: مرحبا بالعالم. \
     हिन्दी: नमस्ते दुनिया। \
     中文：你好，世界！ \
     日本語：こんにちは世界。 \
     한국어: 안녕하세요 세계. \
     ไทย: สวัสดีชาวโลก.\n"
        .repeat(20)
}

fn clean_ascii() -> String {
    "The quick brown fox jumps over the lazy dog while scanning clean ASCII text lines.\n"
        .repeat(790)
}

fn tab_html_sample() -> String {
    let sentences = [
        "Hyv\u{00E4}\u{00E4} p\u{00E4}iv\u{00E4}\u{00E4}! \u{00C4}\u{00E4}nekoski, Jyv\u{00E4}skyl\u{00E4} ja Oulu ovat suomalaisia kaupunkeja.",
        "Tekstin eheyden tarkistus l\u{00F6}yt\u{00E4}\u{00E4} piilotetut merkit nopeasti ja luotettavasti.",
        "Sarkaimella sisennetty rakenne s\u{00E4}ilytt\u{00E4}\u{00E4} tekstin luettavuuden ja rakenteen selke\u{00E4}n\u{00E4}.",
        "K\u{00E4}sittely on deterministist\u{00E4} sek\u{00E4} tavu- ett\u{00E4} merkkijonotasolla jokaisella koneella.",
    ];
    let mut out = String::from("<!DOCTYPE html>\n<html>\n\t<body>\n");
    for sec in 0..24 {
        out.push_str("\t\t<div class=\"section\">\n");
        out.push_str("\t\t\t<div class=\"inner\">\n");
        out.push_str("\t\t\t\t<ul>\n");
        for j in 0..6 {
            let s = sentences[(sec + j) % sentences.len()];
            out.push_str("\t\t\t\t\t<li>\n");
            out.push_str("\t\t\t\t\t\t<p>");
            out.push_str(s);
            out.push_str("</p>\n");
            if j % 2 == 0 {
                let s2 = sentences[(sec + j + 1) % sentences.len()];
                out.push_str("\t\t\t\t\t\t<div class=\"note\">\n");
                out.push_str("\t\t\t\t\t\t\t<div>\n");
                out.push_str("\t\t\t\t\t\t\t\t<p>");
                out.push_str(s2);
                out.push_str("</p>\n");
                out.push_str("\t\t\t\t\t\t\t</div>\n");
                out.push_str("\t\t\t\t\t\t</div>\n");
            }
            out.push_str("\t\t\t\t\t</li>\n");
        }
        out.push_str("\t\t\t\t</ul>\n");
        out.push_str("\t\t\t</div>\n");
        out.push_str("\t\t</div>\n");
    }
    out.push_str("\t</body>\n</html>\n");
    out
}

fn finding_dense() -> String {
    "a\u{200B}\u{00A0}\r\n".repeat(1200)
}

fn flores_slice(files: &[&str], per_file_limit: usize) -> Option<Vec<u8>> {
    let dir = PathBuf::from(std::env::var_os("INTEGRITY_CORPORA")?)
        .join("flores-200/flores200_dataset/dev");
    let mut out = Vec::new();
    for file in files {
        let path = dir.join(file);
        let data = std::fs::read(&path).ok()?;
        let mut end = data.len().min(per_file_limit);
        while end > 0 && (data[end - 1] & 0xC0) == 0x80 {
            end -= 1;
        }
        if end > 0 && end < data.len() && data[end - 1] >= 0xC0 {
            end -= 1;
        }
        out.extend_from_slice(&data[..end]);
    }
    Some(out)
}

const CUSTOM_TP1_PIN: &str = "tp1:u18.0r1:any:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,graphemes=..200,ideographic-space@1=reject,invisibles@1=reject,line-end-whitespace@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject,replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject:9112864ecd0ba58b";

fn custom_policy_a() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::PROSE)
        .action(RuleId::EMOJI, Action::Reject)
        .build()
        .unwrap()
}

fn custom_policy_b() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .action(RuleId::EMOJI, Action::Reject)
        .build()
        .unwrap()
}

enum BuildCase {
    First,
    Repeat,
    Second,
    ParseTp1,
}

#[allow(clippy::large_enum_variant)]
enum Prepared {
    Admit {
        policy: Policy,
        bytes: Vec<u8>,
        opts: Options,
        iters: usize,
    },
    Review {
        bytes: Vec<u8>,
        req: ReviewRequest,
        opts: Options,
    },
    BuildPolicy(BuildCase),
}

fn prepare(id: &str) -> Option<Prepared> {
    let make_opts =
        |len: usize| Options::for_max_input(len.max(64) as u64).with_storage_bytes(32 << 20);
    Some(match id {
        "clean_ascii_admit" => {
            let bytes = clean_ascii().into_bytes();
            Prepared::Admit {
                policy: prose_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 1,
            }
        }
        "clean_ascii_review" => {
            let bytes = clean_ascii().into_bytes();
            Prepared::Review {
                req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
                opts: make_opts(bytes.len()),
                bytes,
            }
        }
        "finnish_self_admit" => {
            let bytes = finnish_sample().into_bytes();
            Prepared::Admit {
                policy: prose_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 1,
            }
        }
        "finnish_self_review" => {
            let bytes = finnish_sample().into_bytes();
            Prepared::Review {
                req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
                opts: make_opts(bytes.len()),
                bytes,
            }
        }
        "multilingual_self_admit" => {
            let bytes = multilingual_sample().into_bytes();
            Prepared::Admit {
                policy: prose_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 1,
            }
        }
        "multilingual_self_review" => {
            let bytes = multilingual_sample().into_bytes();
            Prepared::Review {
                req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
                opts: make_opts(bytes.len()),
                bytes,
            }
        }
        "label_12b_x200" => {
            let bytes = b"Hello, world".to_vec();
            Prepared::Admit {
                policy: label_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 200,
            }
        }
        "finding_dense_admit" => {
            let bytes = finding_dense().into_bytes();
            Prepared::Admit {
                policy: prose_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 1,
            }
        }
        "finding_dense_review" => {
            let bytes = finding_dense().into_bytes();
            Prepared::Review {
                req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
                opts: make_opts(bytes.len()),
                bytes,
            }
        }
        "tab_html_review" => {
            let bytes = tab_html_sample().into_bytes();
            Prepared::Review {
                req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
                opts: make_opts(bytes.len()),
                bytes,
            }
        }
        "mixed_word_review" => {
            let bytes = mixed_word_sample().into_bytes();
            Prepared::Review {
                req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
                opts: make_opts(bytes.len()),
                bytes,
            }
        }
        "flores_finnish_admit" => {
            let bytes = flores_slice(&["fin_Latn.dev"], 32_768)?;
            Prepared::Admit {
                policy: prose_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 1,
            }
        }
        "flores_multilingual_admit" => {
            let bytes = flores_slice(
                &[
                    "eng_Latn.dev",
                    "fin_Latn.dev",
                    "ell_Grek.dev",
                    "rus_Cyrl.dev",
                    "arb_Arab.dev",
                    "hin_Deva.dev",
                    "zho_Hans.dev",
                    "jpn_Jpan.dev",
                    "kor_Hang.dev",
                    "tha_Thai.dev",
                ],
                3_200,
            )?;
            Prepared::Admit {
                policy: prose_policy(),
                opts: make_opts(bytes.len()),
                bytes,
                iters: 1,
            }
        }
        "policy_build_first" => Prepared::BuildPolicy(BuildCase::First),
        "policy_build_repeat" => {
            std::hint::black_box(custom_policy_a());
            Prepared::BuildPolicy(BuildCase::Repeat)
        }
        "policy_build_second" => {
            std::hint::black_box(custom_policy_a());
            Prepared::BuildPolicy(BuildCase::Second)
        }
        "policy_parse_tp1" => {
            std::hint::black_box(custom_policy_a());
            Prepared::BuildPolicy(BuildCase::ParseTp1)
        }
        other => panic!("unknown budget workload: {other}"),
    })
}

#[inline(never)]
fn budget_workload_entry(prepared: &Prepared) {
    match prepared {
        Prepared::Admit {
            policy,
            bytes,
            opts,
            iters,
        } => {
            for _ in 0..*iters {
                let res = policy.admit(Input::Utf8Bytes(bytes), opts).unwrap();
                std::hint::black_box(res);
            }
        }
        Prepared::Review { bytes, req, opts } => {
            let res = review(Input::Utf8Bytes(bytes), req, opts).unwrap();
            std::hint::black_box(res);
        }
        Prepared::BuildPolicy(case) => {
            let policy = match case {
                BuildCase::First | BuildCase::Repeat => custom_policy_a(),
                BuildCase::Second => custom_policy_b(),
                BuildCase::ParseTp1 => Policy::parse(CUSTOM_TP1_PIN).unwrap(),
            };
            std::hint::black_box(policy);
        }
    }
}

#[test]
fn budget_worker() {
    let Ok(id) = std::env::var(WORKER_ENV) else {
        return;
    };
    let prepared = prepare(&id).expect("workload data available");
    budget_workload_entry(&prepared);
}

// (id, max_ir, max_allocs): measured Callgrind Ir on x86-64 with AVX2 + 10% margin (rounded up to
// 1,000 Ir), and measured allocations + 10% (rounded up).
const BUDGETS: &[(&str, u64, u64)] = &[
    ("policy_build_first", 91_000, 11),
    ("policy_build_repeat", 15_000, 4),
    ("policy_build_second", 105_000, 8),
    ("policy_parse_tp1", 130_000, 10),
    ("clean_ascii_admit", 198_000, 0),
    ("clean_ascii_review", 230_000, 0),
    ("finnish_self_admit", 33_000, 0),
    ("finnish_self_review", 61_000, 0),
    ("multilingual_self_admit", 337_000, 0),
    ("multilingual_self_review", 324_000, 0),
    ("label_12b_x200", 193_000, 0),
    ("finding_dense_admit", 26_377_000, 70),
    ("finding_dense_review", 1_932_000, 82),
    ("tab_html_review", 261_000, 0),
    ("mixed_word_review", 446_000, 14),
    ("flores_finnish_admit", 471_000, 14),
    ("flores_multilingual_admit", 1_966_000, 11),
];

#[test]
fn instruction_and_allocation_budgets() {
    let exe = std::env::current_exe().expect("current_exe");
    let use_cg = valgrind_or_skip().is_some();
    let mut failures = Vec::new();

    for &(id, max_ir, max_allocs) in BUDGETS {
        let Some(prepared) = prepare(id) else {
            eprintln!("NATIVE_BUDGET {id:28}  (INTEGRITY_CORPORA unset or missing FLORES-200)");
            continue;
        };
        HEAP.with(|c| {
            c.set(Heap {
                active: true,
                allocs: 0,
            })
        });
        budget_workload_entry(&prepared);
        let allocs = HEAP.with(|c| {
            let h = c.get();
            c.set(Heap::default());
            h.allocs
        });
        let ir = if use_cg {
            measure_ir(
                &exe,
                &["--exact", "budget_worker", "--nocapture"],
                &[(WORKER_ENV, id)],
                Some("*budget_workload_entry*"),
                None,
                CALLGRIND_TIMEOUT,
                &[0],
            )
            .expect("callgrind run")
        } else {
            None
        };
        if let Some(v) = ir {
            let pct = 100.0 * v as f64 / max_ir as f64;
            eprintln!(
                "NATIVE_BUDGET {id:28} {v:>12} / {max_ir:>12} Ir ({pct:5.1}%), {allocs:>4} / {max_allocs:>4} allocs"
            );
            if v > max_ir {
                failures.push(format!("{id}: {v} Ir exceeds budget {max_ir} Ir"));
            }
        } else {
            eprintln!("NATIVE_BUDGET {id:28} (no valgrind) {allocs:>4} / {max_allocs:>4} allocs");
        }
        if allocs > max_allocs {
            failures.push(format!(
                "{id}: {allocs} allocs exceeds budget {max_allocs} allocs"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "instruction/allocation budget(s) exceeded:\n{}",
        failures.join("\n")
    );
}

fn shape_repeat(prefix: &str, unit: &str, suffix: &str, size: usize) -> Vec<u8> {
    let mut out = String::from(prefix);
    while out.len() + unit.len() + suffix.len() <= size {
        out.push_str(unit);
    }
    out.push_str(suffix);
    out.into_bytes()
}

fn shape_halves(separator: &str, size: usize) -> Vec<u8> {
    let half = (size - separator.len()) / 2;
    format!("{}{separator}{}", "a".repeat(half), "b".repeat(half)).into_bytes()
}

const RATIO_SHAPE_NAMES: &[&str] = &[
    "clean_lines",
    "spaces_then_exception",
    "cyrillic_then_exception",
    "arabic_then_exception",
    "cjk_then_exception",
    "hangul_then_exception",
    "devanagari_then_exception",
    "alternating_zwsp",
    "finding_dense_16k",
    "latin1_every_few_bytes",
    "one_long_word",
    "long_word_split_by_a",
    "long_word_split_by_zwsp",
    "long_word_turning_cyrillic",
    "long_word_with_zwsp",
    "long_mixed_script_word",
    "mixed_script_pairs",
    "mixed_script_digits",
    "failed_word_non_boring",
    "word_turning_mixed_at_end",
    "trailing_spaces",
    "indented_json",
    "one_leading_run",
    "blank_indented_lines",
    "tab_indentation",
    "tab_indented_html",
    "mixed_tab_space_indent",
    "blank_tab_lines",
    "interior_tab_runs",
    "combining_marks",
    "mixed_word",
    "clean_ascii",
    "finnish_self",
    "multilingual_self",
    "finding_dense",
    "flores_multilingual",
    "flores_hin_Deva",
];

fn ratio_shape_bytes(name: &str) -> Option<Vec<u8>> {
    let size = 16 << 10;
    let zwsp = "\u{200B}";
    Some(match name {
        "clean_lines" => shape_repeat(
            "",
            "The quick brown fox jumps over the lazy dog.\n",
            "",
            size,
        ),
        "spaces_then_exception" => shape_repeat("a", " ", zwsp, size),
        "cyrillic_then_exception" => shape_repeat("", "\u{0430}", zwsp, size),
        "arabic_then_exception" => shape_repeat("", "\u{0628}", zwsp, size),
        "cjk_then_exception" => shape_repeat("", "\u{4E2D}", zwsp, size),
        "hangul_then_exception" => shape_repeat("", "\u{AC00}", zwsp, size),
        "devanagari_then_exception" => shape_repeat("", "\u{0915}\u{093E}", zwsp, size),
        "alternating_zwsp" => shape_repeat("", "a\u{200B}b\n", "", size),
        "finding_dense_16k" => shape_repeat("", "a\u{200B}\u{00A0}\r\n", "", size),
        "latin1_every_few_bytes" => shape_repeat("", "p\u{00E4}iv\u{00E4} ", "", size),
        "one_long_word" => shape_repeat("", "d", "u", size),
        "long_word_split_by_a" => shape_halves("a", size),
        "long_word_split_by_zwsp" => shape_halves(zwsp, size),
        "long_word_turning_cyrillic" => shape_halves("\u{0430}", size),
        "long_word_with_zwsp" => shape_repeat("", "dddddddd\u{200B}", "", size),
        "long_mixed_script_word" => shape_repeat("", "a\u{0430}", "", size),
        "mixed_script_pairs" => shape_repeat("", "aa\u{0430}\u{0430}", "", size),
        "mixed_script_digits" => shape_repeat("", "a\u{0430}11111", "", size),
        "failed_word_non_boring" => shape_repeat("a\u{0430}", "\u{0430}\u{0301}", "\u{0431}", size),
        "word_turning_mixed_at_end" => shape_repeat("", "a", "\u{0430}", size),
        "trailing_spaces" => shape_repeat("x", " ", "", size),
        "indented_json" => shape_repeat("{\n", "    \"key\": \"value\",\n", "}\n", size),
        "one_leading_run" => shape_repeat("x\n", " ", "x\n", size),
        "blank_indented_lines" => shape_repeat("", "        \n", "", size),
        "tab_indentation" => shape_repeat("", "\t\tx = 1;\n", "", size),
        "tab_indented_html" => shape_repeat(
            "<html>\n",
            "\t\t<div>\n\t\t\t<p>Teksti\u{00E4} rivill\u{00E4}.</p>\n\t\t</div>\n",
            "</html>\n",
            size,
        ),
        "mixed_tab_space_indent" => shape_repeat("a\n", "\t  x = 1;\n  \ty = 2;\n", "", size),
        "blank_tab_lines" => shape_repeat("", "\t\t\n", "", size),
        "interior_tab_runs" => shape_repeat("", "a\t\t\tb\n", "", size),
        "combining_marks" => shape_repeat("e", "\u{0301}", "", size),
        "mixed_word" => mixed_word_sample().into_bytes(),
        "clean_ascii" => clean_ascii().into_bytes(),
        "finnish_self" => finnish_sample().into_bytes(),
        "multilingual_self" => multilingual_sample().into_bytes(),
        "finding_dense" => finding_dense().into_bytes(),
        "flores_multilingual" => flores_slice(
            &[
                "eng_Latn.dev",
                "fin_Latn.dev",
                "ell_Grek.dev",
                "rus_Cyrl.dev",
                "arb_Arab.dev",
                "hin_Deva.dev",
                "zho_Hans.dev",
                "jpn_Jpan.dev",
                "kor_Hang.dev",
                "tha_Thai.dev",
            ],
            3_200,
        )?,
        "flores_hin_Deva" => flores_slice(&["hin_Deva.dev"], 32_768)?,
        other => panic!("unknown ratio shape: {other}"),
    })
}

#[inline(never)]
fn ratio_workload_entry(prepared: &Prepared) {
    match prepared {
        Prepared::Admit {
            policy,
            bytes,
            opts,
            iters,
        } => {
            for _ in 0..*iters {
                let res = policy.admit(Input::Utf8Bytes(bytes), opts).unwrap();
                std::hint::black_box(res);
            }
        }
        Prepared::Review { bytes, req, opts } => {
            let res = review(Input::Utf8Bytes(bytes), req, opts).unwrap();
            std::hint::black_box(res);
        }
        Prepared::BuildPolicy(_) => panic!("build workload used in ratio check"),
    }
}

#[test]
fn ratio_worker() {
    let Ok(spec) = std::env::var(RATIO_WORKER_ENV) else {
        return;
    };
    let (mode, name) = spec.split_once(':').expect("mode:name");
    let bytes = ratio_shape_bytes(name).expect("ratio shape available");
    let opts = Options::for_max_input(bytes.len().max(64) as u64).with_storage_bytes(32 << 20);
    let prepared = match mode {
        "review" => Prepared::Review {
            req: ReviewRequest::new(EDITION, Medium::File).unwrap(),
            opts,
            bytes,
        },
        "match" => Prepared::Admit {
            policy: matching_admit_policy(),
            opts,
            bytes,
            iters: 1,
        },
        other => panic!("unknown ratio mode: {other}"),
    };
    ratio_workload_entry(&prepared);
}

#[test]
fn review_costs_at_most_twice_matching_admission() {
    let Some(_) = valgrind_or_skip() else {
        return;
    };
    let exe = std::env::current_exe().expect("current_exe");
    let mut failures = Vec::new();

    for &name in RATIO_SHAPE_NAMES {
        let Some(bytes) = ratio_shape_bytes(name) else {
            eprintln!("REVIEW_RATIO {name:28} (INTEGRITY_CORPORA unset or missing FLORES-200)");
            continue;
        };
        let rev_ir = measure_ir(
            &exe,
            &["--exact", "ratio_worker", "--nocapture"],
            &[(RATIO_WORKER_ENV, &format!("review:{name}"))],
            Some("*ratio_workload_entry*"),
            None,
            CALLGRIND_TIMEOUT,
            &[0],
        )
        .expect("callgrind review")
        .expect("callgrind summary");
        let match_ir = measure_ir(
            &exe,
            &["--exact", "ratio_worker", "--nocapture"],
            &[(RATIO_WORKER_ENV, &format!("match:{name}"))],
            Some("*ratio_workload_entry*"),
            None,
            CALLGRIND_TIMEOUT,
            &[0],
        )
        .expect("callgrind match")
        .expect("callgrind summary");
        let len = bytes.len().max(1) as f64;
        let ratio = rev_ir as f64 / match_ir.max(1) as f64;
        eprintln!(
            "REVIEW_RATIO {name:28} rev={rev_ir:>10} ({:6.2} Ir/B) match={match_ir:>10} ({:6.2} Ir/B) ratio={ratio:5.2}x",
            rev_ir as f64 / len,
            match_ir as f64 / len,
        );
        let limit = match_ir.saturating_mul(2).saturating_add(RATIO_SLACK_IR);
        if rev_ir > limit {
            failures.push(format!(
                "{name}: review {rev_ir} Ir > 2 * match {match_ir} + {RATIO_SLACK_IR} ({limit} Ir, ratio {ratio:.2}x)"
            ));
        }
        if name == "mixed_word" && rev_ir > 130u64.saturating_mul(bytes.len() as u64) {
            failures.push(format!(
                "mixed_word: review {rev_ir} Ir ({:.2} Ir/B) > 130 Ir/B",
                rev_ir as f64 / len
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "review/match ratio budget(s) exceeded (RATIO_SLACK_IR={RATIO_SLACK_IR}):\n{}",
        failures.join("\n")
    );
}
