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
use text_policy::inspection::review::{Medium, ReviewRequest, review};
use text_policy::{
    Edition, Input, Options, PackId, PackSet, Policy, PolicyBuilder, PresetId, Repertoire,
};

const EDITION: Edition = Edition::U18_0_2026;
const WORKER_ENV: &str = "INTEGRITY_BUDGET_WORKER";
const CALLGRIND_TIMEOUT: Duration = Duration::from_secs(120);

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
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap()
}

fn label_policy() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)))
        .build()
        .unwrap()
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
    ("clean_ascii_admit", 198_000, 0),
    ("clean_ascii_review", 230_000, 0),
    ("finnish_self_admit", 33_000, 0),
    ("finnish_self_review", 62_000, 0),
    ("multilingual_self_admit", 338_000, 0),
    ("multilingual_self_review", 325_000, 0),
    ("label_12b_x200", 193_000, 0),
    ("finding_dense_admit", 26_377_000, 70),
    ("finding_dense_review", 32_524_000, 82),
    ("tab_html_review", 262_000, 0),
    ("flores_finnish_admit", 471_000, 14),
    ("flores_multilingual_admit", 1_986_000, 11),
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
