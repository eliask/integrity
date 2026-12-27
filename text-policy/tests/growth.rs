//! Growth-test family over every scaling dimension, judged deterministically by Callgrind
//! instruction counts (`Ir`) and a counting heap allocator (`peak`, `total`, `allocs`) — never by
//! wall time.
//!
//! Each dimension doubles one size at a time across four points (`N`, `2N`, `4N`, `8N`) while
//! holding the other dimensions fixed:
//!
//! 1. Input length (clean ASCII and finding-bearing text)
//! 2. Number of findings (fixed input length, varying injected findings)
//! 3. Findings cap (`--findings` / `ReviewRequest::shown` and `StreamOptions::with_kept_repairs_cap`)
//! 4. Chunk count (fixed input fed in `256..=2048` chunks, UTF-8 and UTF-16LE)
//! 5. Files per batch (`Policy::admit_many` and CLI `--files-from`)
//! 6. Policy-string size (`Policy::parse` and CLI `--policy-string`)
//! 7. Report size (`review::write_json`, CLI `--format json`, `--format text`, `--format sarif`)
//! 8. Number of repairs (fixed input length, varying repair sites, including CLI `--write -`)
//! 9. Skim and handover: long boring runs ending in a cold U+200B, and one long word across
//!    1 KiB chunks (the classes whose memory `worst_case.rs` checks)
//!
//! The known quadratic (review time quadratic in locations kept) lives in
//! `known_quadratic_review_locations_kept` and is `#[ignore]` until the engine fix lands.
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

#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use support::callgrind::{measure_ir, valgrind_or_skip};
use text_policy::inspection::review::{
    Medium, ReviewOutcome, ReviewRequest, ReviewStream, review, write_json,
};
use text_policy::stream::{AdmitStream, StreamEncoding, StreamOptions};
use text_policy::{Edition, Input, Options, Policy, PolicyBuilder, PresetId, Repertoire};

const EDITION: Edition = Edition::U18_0_2026;
const WORKER_ENV: &str = "INTEGRITY_GROWTH_WORKER";
const CALLGRIND_TIMEOUT: Duration = Duration::from_secs(120);
const HEAP_FLOOR: u64 = 65_536;
const ALLOC_FLOOR: u64 = 64;
const IR_FLOOR: u64 = 50_000;
const HEAP_SLACK: f64 = 1.25;
const IR_SLACK: f64 = 1.35;

#[derive(Clone, Copy, Default)]
struct HeapStats {
    active: bool,
    live: u64,
    peak: u64,
    total: u64,
    allocs: u64,
}

thread_local! {
    static HEAP: Cell<HeapStats> = const {
        Cell::new(HeapStats { active: false, live: 0, peak: 0, total: 0, allocs: 0 })
    };
}

struct Counting;

fn note_alloc(bytes: usize) {
    let _ = HEAP.try_with(|cell| {
        let mut s = cell.get();
        if s.active {
            s.live += bytes as u64;
            s.peak = s.peak.max(s.live);
            s.total += bytes as u64;
            s.allocs += 1;
            cell.set(s);
        }
    });
}

fn note_free(bytes: usize) {
    let _ = HEAP.try_with(|cell| {
        let mut s = cell.get();
        if s.active {
            s.live = s.live.saturating_sub(bytes as u64);
            cell.set(s);
        }
    });
}

// SAFETY: Delegates all allocation operations to `System` while tracking thread-local byte and
// call counters with no re-entrant allocation.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_alloc(layout.size());
        // SAFETY: Caller upholds `GlobalAlloc::alloc` contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_alloc(layout.size());
        // SAFETY: Caller upholds `GlobalAlloc::alloc_zeroed` contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note_free(layout.size());
        // SAFETY: Caller upholds `GlobalAlloc::dealloc` contract.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_free(layout.size());
        note_alloc(new_size);
        // SAFETY: Caller upholds `GlobalAlloc::realloc` contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn measure_heap<R>(f: impl FnOnce() -> R) -> (R, HeapStats) {
    HEAP.with(|c| {
        c.set(HeapStats {
            active: true,
            ..HeapStats::default()
        });
    });
    let result = f();
    let stats = HEAP.with(|c| {
        let s = c.get();
        c.set(HeapStats::default());
        s
    });
    (result, stats)
}

fn n_log_n_growth(from: usize, to: usize) -> f64 {
    let (a, b) = (from as f64, to as f64);
    (b * b.log2()) / (a * a.log2())
}

fn pinned(body: &str) -> String {
    let digest = sha256::sha256_hex(body.as_bytes());
    format!("{body}:{}", &digest[..16])
}

fn policy_prose() -> Policy {
    PolicyBuilder::new(EDITION)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap()
}

fn policy_with_explicit_scalars(count: usize) -> String {
    assert!(count <= 64, "MAX_REPERTOIRE_SPANS is 64");
    let mut rep = String::new();
    for i in 0..count {
        if i > 0 {
            rep.push('+');
        }
        let cp = 0x4E00u32 + u32::try_from(i).unwrap() * 2;
        let _ = write!(rep, "u{cp:04x}");
    }
    pinned(&format!("tp1:{}:{rep}:controls@1=reject", EDITION.id()))
}

/// Build a UTF-8 buffer of fixed line structure containing `findings` occurrences of `needle`
/// (one per evenly spaced line) so varying `findings` never changes line length or newline count.
fn spread_findings(lines: usize, line_bytes: usize, findings: usize, needle: &str) -> String {
    assert!(findings <= lines, "findings ({findings}) > lines ({lines})");
    assert!(needle.len() < line_bytes, "needle must fit in a line");
    let mut out = String::with_capacity(lines * line_bytes);
    let mut placed = 0usize;
    for i in 0..lines {
        let should_place = (i + 1) * findings / lines > placed;
        if should_place {
            placed += 1;
            out.push('a');
            out.push_str(needle);
            let fill = line_bytes - 2 - needle.len();
            for _ in 0..fill {
                out.push('b');
            }
            out.push('\n');
        } else {
            for _ in 0..(line_bytes - 1) {
                out.push('a');
            }
            out.push('\n');
        }
    }
    assert_eq!(placed, findings);
    assert_eq!(out.len(), lines * line_bytes);
    out
}

fn zwsp_lines(lines: usize) -> String {
    "a\u{200B}b\n".repeat(lines)
}

/// A skim and handover class of `worst_case.rs`: `prefix`, then `unit` repeated, then a cold
/// U+200B.
struct SkimClass {
    admit_id: &'static str,
    review_id: &'static str,
    prefix: &'static str,
    unit: &'static str,
}

const fn skim(
    admit_id: &'static str,
    review_id: &'static str,
    prefix: &'static str,
    unit: &'static str,
) -> SkimClass {
    SkimClass {
        admit_id,
        review_id,
        prefix,
        unit,
    }
}

const SKIM_CLASSES: [SkimClass; 6] = [
    skim("skim_admit_spaces", "skim_review_spaces", "a", " "),
    skim(
        "skim_admit_cyrillic",
        "skim_review_cyrillic",
        "",
        "\u{0430}",
    ),
    skim("skim_admit_arabic", "skim_review_arabic", "", "\u{0628}"),
    skim("skim_admit_cjk", "skim_review_cjk", "", "\u{4E2D}"),
    skim("skim_admit_hangul", "skim_review_hangul", "", "\u{AC00}"),
    skim(
        "skim_admit_devanagari",
        "skim_review_devanagari",
        "",
        "\u{0915}\u{093E}",
    ),
];

fn skim_text(class: &SkimClass, size: usize) -> String {
    let cold = "\u{200B}";
    let mut text = String::from(class.prefix);
    while text.len() + class.unit.len() + cold.len() <= size {
        text.push_str(class.unit);
    }
    text.push_str(cold);
    text
}

fn long_word(size: usize) -> Vec<u8> {
    let mut word = "d".repeat(size - 1);
    word.push('u');
    word.into_bytes()
}

fn run_stream_admit(policy: &Policy, bytes: &[u8], enc: StreamEncoding, chunks: usize, cap: usize) {
    let opts = StreamOptions::new()
        .with_storage_bytes(32 << 20)
        .with_kept_repairs_cap(cap);
    let mut sink_bytes = 0usize;
    let mut sink = |s: &str| {
        sink_bytes += s.len();
        Ok(())
    };
    let mut stream = AdmitStream::new(policy, enc, opts, &mut sink);
    let step = bytes.len().div_ceil(chunks.max(1)).max(1);
    for chunk in bytes.chunks(step) {
        stream.feed(chunk).unwrap();
    }
    let res = stream.finish().unwrap();
    std::hint::black_box((res, sink_bytes));
}

fn run_stream_review(bytes: &[u8], enc: StreamEncoding, chunks: usize, shown: usize) {
    let req = ReviewRequest::new(EDITION, Medium::File)
        .unwrap()
        .shown(shown);
    let opts = Options::for_max_input(bytes.len().max(1) as u64).with_storage_bytes(32 << 20);
    let mut stream = ReviewStream::new(req, enc, opts);
    let step = bytes.len().div_ceil(chunks.max(1)).max(1);
    for chunk in bytes.chunks(step) {
        stream.feed(chunk).unwrap();
    }
    let out = stream.finish().unwrap();
    std::hint::black_box(out);
}

#[derive(Clone, Copy)]
enum Case {
    // 1. Input length
    InputLenAdmitAscii,
    InputLenAdmitFindings,
    InputLenStreamAdmitAscii,
    InputLenStreamAdmitFindings,
    InputLenReviewAscii,
    InputLenReviewFindings,
    InputLenStreamReviewFindings,
    // 2. Number of findings (fixed 32 KiB)
    FindingsAdmit,
    FindingsStreamAdmit,
    FindingsReview,
    FindingsStreamReview,
    // 3. Findings cap
    CapStreamRepairs,
    CapReviewKnownQuadratic,
    CapStreamReviewKnownQuadratic,
    // 4. Chunk count (fixed 16 KiB)
    ChunksStreamAdmitUtf8,
    ChunksStreamAdmitUtf16Le,
    ChunksStreamReviewUtf8,
    ChunksStreamReviewUtf16Le,
    // 5. Files per batch
    BatchAdmitMany,
    // 6. Policy-string size
    PolicyParse,
    // 7. Report size
    ReportReviewJson,
    // 8. Number of repairs (fixed 32 KiB)
    RepairsAdmit,
    RepairsStreamAdmit,
    // 9. Skim and handover (index into `SKIM_CLASSES`)
    SkimAdmit(usize),
    SkimReview(usize),
    LongWordStreamAdmit,
    LongWordStreamReview,
}

impl Case {
    const fn id(self) -> &'static str {
        match self {
            Self::InputLenAdmitAscii => "input_len_admit_ascii",
            Self::InputLenAdmitFindings => "input_len_admit_findings",
            Self::InputLenStreamAdmitAscii => "input_len_stream_admit_ascii",
            Self::InputLenStreamAdmitFindings => "input_len_stream_admit_findings",
            Self::InputLenReviewAscii => "input_len_review_ascii",
            Self::InputLenReviewFindings => "input_len_review_findings",
            Self::InputLenStreamReviewFindings => "input_len_stream_review_findings",
            Self::FindingsAdmit => "findings_admit",
            Self::FindingsStreamAdmit => "findings_stream_admit",
            Self::FindingsReview => "findings_review",
            Self::FindingsStreamReview => "findings_stream_review",
            Self::CapStreamRepairs => "cap_stream_repairs",
            Self::CapReviewKnownQuadratic => "cap_review_known_quadratic",
            Self::CapStreamReviewKnownQuadratic => "cap_stream_review_known_quadratic",
            Self::ChunksStreamAdmitUtf8 => "chunks_stream_admit_utf8",
            Self::ChunksStreamAdmitUtf16Le => "chunks_stream_admit_utf16le",
            Self::ChunksStreamReviewUtf8 => "chunks_stream_review_utf8",
            Self::ChunksStreamReviewUtf16Le => "chunks_stream_review_utf16le",
            Self::BatchAdmitMany => "batch_admit_many",
            Self::PolicyParse => "policy_parse",
            Self::ReportReviewJson => "report_review_json",
            Self::RepairsAdmit => "repairs_admit",
            Self::RepairsStreamAdmit => "repairs_stream_admit",
            Self::SkimAdmit(class) => SKIM_CLASSES[class].admit_id,
            Self::SkimReview(class) => SKIM_CLASSES[class].review_id,
            Self::LongWordStreamAdmit => "long_word_stream_admit",
            Self::LongWordStreamReview => "long_word_stream_review",
        }
    }

    fn from_id(id: &str) -> Self {
        match id {
            "input_len_admit_ascii" => Self::InputLenAdmitAscii,
            "input_len_admit_findings" => Self::InputLenAdmitFindings,
            "input_len_stream_admit_ascii" => Self::InputLenStreamAdmitAscii,
            "input_len_stream_admit_findings" => Self::InputLenStreamAdmitFindings,
            "input_len_review_ascii" => Self::InputLenReviewAscii,
            "input_len_review_findings" => Self::InputLenReviewFindings,
            "input_len_stream_review_findings" => Self::InputLenStreamReviewFindings,
            "findings_admit" => Self::FindingsAdmit,
            "findings_stream_admit" => Self::FindingsStreamAdmit,
            "findings_review" => Self::FindingsReview,
            "findings_stream_review" => Self::FindingsStreamReview,
            "cap_stream_repairs" => Self::CapStreamRepairs,
            "cap_review_known_quadratic" => Self::CapReviewKnownQuadratic,
            "cap_stream_review_known_quadratic" => Self::CapStreamReviewKnownQuadratic,
            "chunks_stream_admit_utf8" => Self::ChunksStreamAdmitUtf8,
            "chunks_stream_admit_utf16le" => Self::ChunksStreamAdmitUtf16Le,
            "chunks_stream_review_utf8" => Self::ChunksStreamReviewUtf8,
            "chunks_stream_review_utf16le" => Self::ChunksStreamReviewUtf16Le,
            "batch_admit_many" => Self::BatchAdmitMany,
            "policy_parse" => Self::PolicyParse,
            "report_review_json" => Self::ReportReviewJson,
            "repairs_admit" => Self::RepairsAdmit,
            "repairs_stream_admit" => Self::RepairsStreamAdmit,
            "long_word_stream_admit" => Self::LongWordStreamAdmit,
            "long_word_stream_review" => Self::LongWordStreamReview,
            other => SKIM_CLASSES
                .iter()
                .position(|c| c.admit_id == other)
                .map(Self::SkimAdmit)
                .or_else(|| {
                    SKIM_CLASSES
                        .iter()
                        .position(|c| c.review_id == other)
                        .map(Self::SkimReview)
                })
                .unwrap_or_else(|| panic!("unknown growth case: {other}")),
        }
    }
}

/// Prepared input state outside the callgrind-toggled region so setup cost never pollutes `Ir`.
enum Prepared {
    Admit {
        policy: Policy,
        text: String,
        opts: Options,
    },
    StreamAdmit {
        policy: Policy,
        bytes: Vec<u8>,
        enc: StreamEncoding,
        chunks: usize,
        cap: usize,
    },
    Review {
        text: String,
        req: ReviewRequest,
        opts: Options,
    },
    StreamReview {
        bytes: Vec<u8>,
        enc: StreamEncoding,
        chunks: usize,
        shown: usize,
    },
    BatchAdmit {
        policy: Policy,
        items: Vec<String>,
        opts: Options,
    },
    PolicyString(String),
    FormatReviewJson {
        req: ReviewRequest,
        outcome: Result<ReviewOutcome, text_policy::OperationError>,
    },
}

fn prepare(case: &Case, size: usize) -> Prepared {
    match case {
        Case::InputLenAdmitAscii => {
            let text = "hello world ascii line\n".repeat(size / 23 + 1);
            let text = text[..size].to_owned();
            let policy = policy_prose();
            let opts = Options::for_max_input(size as u64).with_storage_bytes(32 << 20);
            Prepared::Admit { policy, text, opts }
        }
        Case::InputLenAdmitFindings => {
            let text = zwsp_lines(size / 6);
            let policy = policy_prose();
            let opts = Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20);
            Prepared::Admit { policy, text, opts }
        }
        Case::InputLenStreamAdmitAscii => {
            let text = "hello world ascii line\n".repeat(size / 23 + 1);
            Prepared::StreamAdmit {
                policy: policy_prose(),
                bytes: text.as_bytes()[..size].to_vec(),
                enc: StreamEncoding::Utf8,
                chunks: 8,
                cap: 64,
            }
        }
        Case::InputLenStreamAdmitFindings => Prepared::StreamAdmit {
            policy: policy_prose(),
            bytes: zwsp_lines(size / 6).into_bytes(),
            enc: StreamEncoding::Utf8,
            chunks: 8,
            cap: 64,
        },
        Case::InputLenReviewAscii => {
            let text = "hello world ascii line\n".repeat(size / 23 + 1);
            let text = text[..size].to_owned();
            Prepared::Review {
                opts: Options::for_max_input(size as u64).with_storage_bytes(32 << 20),
                req: ReviewRequest::new(EDITION, Medium::File).unwrap().shown(64),
                text,
            }
        }
        Case::InputLenReviewFindings => {
            let text = zwsp_lines(size / 6);
            Prepared::Review {
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20),
                req: ReviewRequest::new(EDITION, Medium::File).unwrap().shown(64),
                text,
            }
        }
        Case::InputLenStreamReviewFindings => {
            let text = zwsp_lines(size / 6);
            Prepared::StreamReview {
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: 8,
                shown: 64,
            }
        }
        Case::FindingsAdmit => {
            let text = spread_findings(2_048, 16, size, "\r");
            Prepared::Admit {
                policy: PolicyBuilder::new(EDITION)
                    .preset(PresetId::LABEL_V1)
                    .repertoire(Repertoire::unrestricted())
                    .build()
                    .unwrap(),
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20),
                text,
            }
        }
        Case::FindingsStreamAdmit => {
            let text = spread_findings(2_048, 16, size, "\r");
            Prepared::StreamAdmit {
                policy: PolicyBuilder::new(EDITION)
                    .preset(PresetId::LABEL_V1)
                    .repertoire(Repertoire::unrestricted())
                    .build()
                    .unwrap(),
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: 8,
                cap: 64,
            }
        }
        Case::FindingsReview => {
            let text = spread_findings(2_048, 16, size, "\u{200B}");
            Prepared::Review {
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20),
                req: ReviewRequest::new(EDITION, Medium::File).unwrap().shown(64),
                text,
            }
        }
        Case::FindingsStreamReview => {
            let text = spread_findings(2_048, 16, size, "\u{200B}");
            Prepared::StreamReview {
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: 8,
                shown: 64,
            }
        }
        Case::CapStreamRepairs => {
            let text = spread_findings(4_096, 8, 4_096, "\u{200B}");
            Prepared::StreamAdmit {
                policy: policy_prose(),
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: 8,
                cap: size,
            }
        }
        Case::CapReviewKnownQuadratic => {
            let text = zwsp_lines(10_000);
            Prepared::Review {
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(64 << 20),
                req: ReviewRequest::new(EDITION, Medium::File)
                    .unwrap()
                    .shown(size),
                text,
            }
        }
        Case::CapStreamReviewKnownQuadratic => {
            let text = zwsp_lines(10_000);
            Prepared::StreamReview {
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: 16,
                shown: size,
            }
        }
        Case::ChunksStreamAdmitUtf8 => {
            let text = spread_findings(1_024, 16, 512, "\u{200B}");
            Prepared::StreamAdmit {
                policy: policy_prose(),
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: size,
                cap: 64,
            }
        }
        Case::ChunksStreamAdmitUtf16Le => {
            let text = "Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4} \u{1F600}\u{200B}\r\n".repeat(320);
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            Prepared::StreamAdmit {
                policy: policy_prose(),
                bytes,
                enc: StreamEncoding::Utf16Le,
                chunks: size,
                cap: 64,
            }
        }
        Case::ChunksStreamReviewUtf8 => {
            let text = spread_findings(1_024, 16, 512, "\u{200B}");
            Prepared::StreamReview {
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: size,
                shown: 64,
            }
        }
        Case::ChunksStreamReviewUtf16Le => {
            let text = "Hyv\u{E4}\u{E4} p\u{E4}iv\u{E4}\u{E4} \u{1F600}\u{200B}\r\n".repeat(320);
            let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            Prepared::StreamReview {
                bytes,
                enc: StreamEncoding::Utf16Le,
                chunks: size,
                shown: 64,
            }
        }
        Case::BatchAdmitMany => {
            let items: Vec<String> = (0..size)
                .map(|i| format!("entry {i} with café and \u{200B}text"))
                .collect();
            Prepared::BatchAdmit {
                policy: policy_prose(),
                opts: Options::for_max_input(1024),
                items,
            }
        }
        Case::PolicyParse => Prepared::PolicyString(policy_with_explicit_scalars(size)),
        Case::ReportReviewJson => {
            let text = zwsp_lines(4_096);
            let req = ReviewRequest::new(EDITION, Medium::File)
                .unwrap()
                .shown(size);
            let opts = Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20);
            let outcome = review(Input::Str(&text), &req, &opts);
            Prepared::FormatReviewJson { req, outcome }
        }
        Case::RepairsAdmit => {
            let text = spread_findings(2_048, 16, size, "\u{200B}");
            Prepared::Admit {
                policy: policy_prose(),
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20),
                text,
            }
        }
        Case::RepairsStreamAdmit => {
            let text = spread_findings(2_048, 16, size, "\u{200B}");
            Prepared::StreamAdmit {
                policy: policy_prose(),
                bytes: text.into_bytes(),
                enc: StreamEncoding::Utf8,
                chunks: 8,
                cap: 64,
            }
        }
        Case::SkimAdmit(class) => {
            let text = skim_text(&SKIM_CLASSES[*class], size);
            Prepared::Admit {
                policy: policy_prose(),
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20),
                text,
            }
        }
        Case::SkimReview(class) => {
            let text = skim_text(&SKIM_CLASSES[*class], size);
            Prepared::Review {
                opts: Options::for_max_input(text.len() as u64).with_storage_bytes(32 << 20),
                req: ReviewRequest::new(EDITION, Medium::File).unwrap().shown(64),
                text,
            }
        }
        Case::LongWordStreamAdmit => Prepared::StreamAdmit {
            policy: policy_prose(),
            bytes: long_word(size),
            enc: StreamEncoding::Utf8,
            chunks: size / 1_024,
            cap: 64,
        },
        Case::LongWordStreamReview => Prepared::StreamReview {
            bytes: long_word(size),
            enc: StreamEncoding::Utf8,
            chunks: size / 1_024,
            shown: 64,
        },
    }
}

#[inline(never)]
fn growth_workload_entry(prepared: &Prepared) {
    match prepared {
        Prepared::Admit { policy, text, opts } => {
            let out = policy.admit(Input::Str(text), opts).unwrap();
            std::hint::black_box(out);
        }
        Prepared::StreamAdmit {
            policy,
            bytes,
            enc,
            chunks,
            cap,
        } => {
            run_stream_admit(policy, bytes, *enc, *chunks, *cap);
        }
        Prepared::Review { text, req, opts } => {
            let out = review(Input::Str(text), req, opts).unwrap();
            std::hint::black_box(out);
        }
        Prepared::StreamReview {
            bytes,
            enc,
            chunks,
            shown,
        } => {
            run_stream_review(bytes, *enc, *chunks, *shown);
        }
        Prepared::BatchAdmit {
            policy,
            items,
            opts,
        } => {
            let count = policy
                .admit_many(items.iter().map(|s| Input::Str(s)), opts)
                .count();
            std::hint::black_box(count);
        }
        Prepared::PolicyString(s) => {
            let policy = Policy::parse(s).unwrap();
            std::hint::black_box(policy);
        }
        Prepared::FormatReviewJson { req, outcome } => {
            let mut buf = String::new();
            write_json(&mut buf, req, outcome, true).unwrap();
            std::hint::black_box(buf);
        }
    }
}

/// Dedicated single-case entry point invoked by Callgrind via `--exact growth_worker`.
#[test]
fn growth_worker() {
    let Ok(spec) = std::env::var(WORKER_ENV) else {
        return;
    };
    let (id, size_s) = spec.split_once(':').expect("WORKER_ENV format id:size");
    let size: usize = size_s.parse().expect("size integer");
    let case = Case::from_id(id);
    let prepared = prepare(&case, size);
    growth_workload_entry(&prepared);
}

#[derive(Clone, Copy, Debug)]
struct Point {
    size: usize,
    ir: Option<u64>,
    peak: u64,
    total: u64,
    allocs: u64,
}

fn measure_case_ir(case_id: &str, size: usize) -> Option<u64> {
    static EXE: OnceLock<std::path::PathBuf> = OnceLock::new();
    let exe = EXE.get_or_init(|| std::env::current_exe().expect("current_exe"));
    let spec = format!("{case_id}:{size}");
    measure_ir(
        exe,
        &["--exact", "growth_worker", "--nocapture"],
        &[(WORKER_ENV, &spec)],
        Some("*growth_workload_entry*"),
        None,
        CALLGRIND_TIMEOUT,
        &[0],
    )
    .expect("callgrind run")
}

fn check_series(label: &str, points: &[Point]) {
    eprint!("{label:38}");
    for p in points {
        match p.ir {
            Some(ir) => eprint!("  {}: {:>10} Ir / {:>6} allocs", p.size, ir, p.allocs),
            None => eprint!(
                "  {}: {:>8} B peak / {:>6} allocs",
                p.size, p.peak, p.allocs
            ),
        }
    }
    eprintln!();

    let mut violations = Vec::new();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let bound = n_log_n_growth(a.size, b.size);
        if let (Some(ia), Some(ib)) = (a.ir, b.ir) {
            let ratio = ib.max(IR_FLOOR) as f64 / ia.max(IR_FLOOR) as f64;
            if ratio > bound * IR_SLACK {
                violations.push(format!(
                    "Ir grew {ratio:.2}x from {} to {} ({ia} -> {ib}, limit {:.2}x)",
                    a.size,
                    b.size,
                    bound * IR_SLACK
                ));
            }
        }
        let peak_ratio = b.peak.max(HEAP_FLOOR) as f64 / a.peak.max(HEAP_FLOOR) as f64;
        if peak_ratio > bound * HEAP_SLACK {
            violations.push(format!(
                "peak heap grew {peak_ratio:.2}x from {} to {} ({} -> {}, limit {:.2}x)",
                a.size,
                b.size,
                a.peak,
                b.peak,
                bound * HEAP_SLACK
            ));
        }
        let total_ratio = b.total.max(HEAP_FLOOR) as f64 / a.total.max(HEAP_FLOOR) as f64;
        if total_ratio > bound * HEAP_SLACK {
            violations.push(format!(
                "total heap grew {total_ratio:.2}x from {} to {} ({} -> {}, limit {:.2}x)",
                a.size,
                b.size,
                a.total,
                b.total,
                bound * HEAP_SLACK
            ));
        }
        let alloc_ratio = b.allocs.max(ALLOC_FLOOR) as f64 / a.allocs.max(ALLOC_FLOOR) as f64;
        if alloc_ratio > bound * HEAP_SLACK {
            violations.push(format!(
                "alloc count grew {alloc_ratio:.2}x from {} to {} ({} -> {}, limit {:.2}x)",
                a.size,
                b.size,
                a.allocs,
                b.allocs,
                bound * HEAP_SLACK
            ));
        }
    }
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        let bound = n_log_n_growth(first.size, last.size);
        if let (Some(ia), Some(ib)) = (first.ir, last.ir) {
            let ratio = ib.max(IR_FLOOR) as f64 / ia.max(IR_FLOOR) as f64;
            if ratio > bound * IR_SLACK {
                violations.push(format!(
                    "Ir grew {ratio:.2}x over series {}..{} ({ia} -> {ib}, limit {:.2}x)",
                    first.size,
                    last.size,
                    bound * IR_SLACK
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "{label} grew faster than n log n:\n  {}",
        violations.join("\n  ")
    );
}

fn measure_case_series(case: Case, sizes: &[usize]) -> Vec<Point> {
    let use_cg = valgrind_or_skip().is_some();
    let id = case.id();
    let irs: Vec<Option<u64>> = if use_cg {
        std::thread::scope(|s| {
            let handles: Vec<_> = sizes
                .iter()
                .map(|&size| s.spawn(move || measure_case_ir(id, size)))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    } else {
        vec![None; sizes.len()]
    };
    sizes
        .iter()
        .zip(irs)
        .map(|(&size, ir)| {
            let prepared = prepare(&case, size);
            let (_, heap) = measure_heap(|| growth_workload_entry(&prepared));
            Point {
                size,
                ir,
                peak: heap.peak,
                total: heap.total,
                allocs: heap.allocs,
            }
        })
        .collect()
}

fn cli_ir(args: &[&str], stdin_bytes: Option<&[u8]>, allowed: &[i32]) -> Option<u64> {
    let bin = Path::new(env!("CARGO_BIN_EXE_text-inspect"));
    measure_ir(
        bin,
        args,
        &[],
        None,
        stdin_bytes,
        CALLGRIND_TIMEOUT,
        allowed,
    )
    .expect("cli callgrind run")
}

fn check_cli_series(label: &str, sizes: &[usize], irs: &[Option<u64>]) {
    let points: Vec<Point> = sizes
        .iter()
        .zip(irs)
        .map(|(&size, &ir)| Point {
            size,
            ir,
            peak: 0,
            total: 0,
            allocs: 0,
        })
        .collect();
    if irs.iter().all(Option::is_some) {
        check_series(label, &points);
    } else {
        eprintln!("{label:38}  (skipped: valgrind not available)");
    }
}

type CliJob = (Vec<String>, Option<Vec<u8>>, &'static [i32]);

fn cli_batch(jobs: Vec<CliJob>) -> Vec<Option<u64>> {
    if valgrind_or_skip().is_none() {
        return vec![None; jobs.len()];
    }
    std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .into_iter()
            .map(|(args, stdin_bytes, allowed)| {
                s.spawn(move || {
                    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                    cli_ir(&arg_refs, stdin_bytes.as_deref(), allowed)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    })
}

fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("integrity-growth-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn growth_input_length() {
    let sizes = [4_096, 8_192, 16_384, 32_768];
    for case in [
        Case::InputLenAdmitAscii,
        Case::InputLenAdmitFindings,
        Case::InputLenStreamAdmitAscii,
        Case::InputLenStreamAdmitFindings,
        Case::InputLenReviewAscii,
        Case::InputLenReviewFindings,
        Case::InputLenStreamReviewFindings,
    ] {
        let label = case.id();
        check_series(label, &measure_case_series(case, &sizes));
    }

    let jobs = sizes
        .iter()
        .map(|&n| {
            (
                vec!["--format".into(), "json".into(), "-".into()],
                Some(zwsp_lines(n / 6).into_bytes()),
                &[0, 1][..],
            )
        })
        .collect();
    check_cli_series("cli_input_len_findings", &sizes, &cli_batch(jobs));
}

#[test]
fn growth_findings_count() {
    // Keep at least half the lines clean across all four points so we measure finding-count
    // scaling directly without mixing in the skim-off cliff when every line contains a ZWSP.
    let sizes = [128, 256, 512, 1_024];
    for case in [
        Case::FindingsAdmit,
        Case::FindingsStreamAdmit,
        Case::FindingsReview,
        Case::FindingsStreamReview,
    ] {
        let label = case.id();
        check_series(label, &measure_case_series(case, &sizes));
    }

    let jobs = sizes
        .iter()
        .map(|&n| {
            (
                vec!["--format".into(), "json".into(), "-".into()],
                Some(spread_findings(2_048, 16, n, "\u{200B}").into_bytes()),
                &[0, 1][..],
            )
        })
        .collect();
    check_cli_series("cli_findings_count", &sizes, &cli_batch(jobs));
}

#[test]
fn growth_findings_cap_stream_repairs() {
    let sizes = [256, 512, 1_024, 2_048];
    check_series(
        "cap_stream_repairs",
        &measure_case_series(Case::CapStreamRepairs, &sizes),
    );
}

fn check_marginal_series(label: &str, baseline_ir: Option<u64>, points: &[Point]) {
    let adjusted: Vec<Point> = points
        .iter()
        .map(|p| Point {
            ir: p
                .ir
                .zip(baseline_ir)
                .map(|(v, base)| v.saturating_sub(base)),
            ..*p
        })
        .collect();
    if let Some(base) = baseline_ir {
        eprintln!("{label:38}  baseline(0): {base:>10} Ir (subtracted below)");
    }
    check_series(label, &adjusted);
}

#[test]
#[ignore = "known quadratic in review locations kept; fix is coming"]
fn known_quadratic_review_locations_kept() {
    let sizes = [1_024, 2_048, 4_096, 8_192];
    let base_rev = measure_case_ir(Case::CapReviewKnownQuadratic.id(), 0);
    let rev_pts = measure_case_series(Case::CapReviewKnownQuadratic, &sizes);
    let base_srev = measure_case_ir(Case::CapStreamReviewKnownQuadratic.id(), 0);
    let srev_pts = measure_case_series(Case::CapStreamReviewKnownQuadratic, &sizes);

    let dir = scratch_dir("cli-cap");
    let file = dir.join("zwsp.txt");
    std::fs::write(&file, zwsp_lines(10_000)).unwrap();
    let fstr = file.to_string_lossy().into_owned();
    let base_cli = cli_ir(
        &["--findings", "0", "--format", "json", &fstr],
        None,
        &[0, 1],
    );
    let jobs = sizes
        .iter()
        .map(|&k| {
            (
                vec![
                    "--findings".into(),
                    k.to_string(),
                    "--format".into(),
                    "json".into(),
                    fstr.clone(),
                ],
                None,
                &[0, 1][..],
            )
        })
        .collect();
    let cli_irs = cli_batch(jobs);
    let _ = std::fs::remove_dir_all(&dir);
    let cli_pts: Vec<Point> = sizes
        .iter()
        .zip(cli_irs)
        .map(|(&size, ir)| Point {
            size,
            ir,
            peak: 0,
            total: 0,
            allocs: 0,
        })
        .collect();

    check_marginal_series("cap_review_known_quadratic", base_rev, &rev_pts);
    check_marginal_series("cap_stream_review_known_quadratic", base_srev, &srev_pts);
    if cli_pts.iter().all(|p| p.ir.is_some()) {
        check_marginal_series("cli_findings_cap_known_quadratic", base_cli, &cli_pts);
    }
}

#[test]
fn growth_chunk_count() {
    let sizes = [256, 512, 1_024, 2_048];
    for case in [
        Case::ChunksStreamAdmitUtf8,
        Case::ChunksStreamAdmitUtf16Le,
        Case::ChunksStreamReviewUtf8,
        Case::ChunksStreamReviewUtf16Le,
    ] {
        let label = case.id();
        check_series(label, &measure_case_series(case, &sizes));
    }
}

#[test]
fn growth_files_per_batch() {
    let lib_sizes = [64, 128, 256, 512];
    check_series(
        "batch_admit_many",
        &measure_case_series(Case::BatchAdmitMany, &lib_sizes),
    );

    let cli_sizes = [32, 64, 128, 256];
    let dir = scratch_dir("cli-batch");
    let mut all_paths = Vec::new();
    for i in 0..*cli_sizes.last().unwrap() {
        let p = dir.join(format!("f{i:04}.txt"));
        std::fs::write(&p, format!("file {i} clean text\n")).unwrap();
        all_paths.push(p);
    }
    let mut list_files = Vec::new();
    for &n in &cli_sizes {
        let list_path = dir.join(format!("list-{n}.txt"));
        let content: String = all_paths[..n]
            .iter()
            .map(|p| format!("{}\n", p.display()))
            .collect();
        std::fs::write(&list_path, content).unwrap();
        list_files.push(list_path);
    }
    let jobs = list_files
        .iter()
        .map(|lp| {
            (
                vec![
                    "--files-from".into(),
                    lp.to_string_lossy().into_owned(),
                    "--format".into(),
                    "jsonl".into(),
                ],
                None,
                &[0, 1][..],
            )
        })
        .collect();
    let irs = cli_batch(jobs);
    let _ = std::fs::remove_dir_all(&dir);
    check_cli_series("cli_files_per_batch", &cli_sizes, &irs);
}

#[test]
fn growth_policy_string_size() {
    // `MAX_REPERTOIRE_SPANS` is 64.
    let sizes = [8, 16, 32, 64];
    check_series(
        "policy_parse",
        &measure_case_series(Case::PolicyParse, &sizes),
    );
    let jobs = sizes
        .iter()
        .map(|&n| {
            (
                vec![
                    "--policy-string".into(),
                    policy_with_explicit_scalars(n),
                    "--format".into(),
                    "json".into(),
                    "-".into(),
                ],
                Some(b"hello\n".to_vec()),
                &[0, 1][..],
            )
        })
        .collect();
    check_cli_series("cli_policy_string_size", &sizes, &cli_batch(jobs));
}

#[test]
fn growth_report_size() {
    let sizes = [256, 512, 1_024, 2_048];
    check_series(
        "report_review_json",
        &measure_case_series(Case::ReportReviewJson, &sizes),
    );
    let dir = scratch_dir("cli-report");
    let file = dir.join("rep.txt");
    std::fs::write(&file, zwsp_lines(4_096)).unwrap();
    for fmt in ["json", "text", "sarif"] {
        let jobs = sizes
            .iter()
            .map(|&k| {
                (
                    vec![
                        "--findings".into(),
                        k.to_string(),
                        "--format".into(),
                        fmt.into(),
                        file.to_string_lossy().into_owned(),
                    ],
                    None,
                    &[0, 1][..],
                )
            })
            .collect();
        check_cli_series(&format!("cli_report_{fmt}"), &sizes, &cli_batch(jobs));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn growth_skim_handover() {
    let sizes = [4_096, 8_192, 16_384, 32_768];
    let cases = (0..SKIM_CLASSES.len())
        .flat_map(|class| [Case::SkimAdmit(class), Case::SkimReview(class)])
        .chain([Case::LongWordStreamAdmit, Case::LongWordStreamReview]);
    for case in cases {
        check_series(case.id(), &measure_case_series(case, &sizes));
    }
}

#[test]
fn growth_repairs_count() {
    let sizes = [256, 512, 1_024, 2_048];
    for case in [Case::RepairsAdmit, Case::RepairsStreamAdmit] {
        let label = case.id();
        check_series(label, &measure_case_series(case, &sizes));
    }
    let jobs = sizes
        .iter()
        .map(|&n| {
            (
                vec![
                    "--policy".into(),
                    "prose@1".into(),
                    "--write".into(),
                    "-".into(),
                ],
                Some(spread_findings(2_048, 16, n, "\u{200B}").into_bytes()),
                &[0, 1][..],
            )
        })
        .collect();
    check_cli_series("cli_repairs_write", &sizes, &cli_batch(jobs));
}
