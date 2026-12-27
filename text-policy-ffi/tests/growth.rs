//! Growth tests for the C FFI surface (`text-policy-ffi`) across input length, findings count,
//! findings cap, batch size (`tp_admit_many`), policy-string size, report JSON serialization, and
//! repair count, judged deterministically by Callgrind `Ir` and a counting allocator.
#![allow(unsafe_code)] // Calling the C ABI and the counting allocator.
#![allow(
    clippy::cast_precision_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

#[path = "../../text-policy/tests/support/callgrind.rs"]
mod callgrind;

#[allow(dead_code)]
#[path = "../../text-policy/src/sha256.rs"]
mod sha256;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write as _;
use std::ptr;
use std::sync::OnceLock;
use std::time::Duration;

use callgrind::{measure_ir, valgrind_or_skip};
use text_policy_ffi::*;

const EDITION: &str = "u18.0.0-e18.0-cldr49-r1";
const WORKER_ENV: &str = "INTEGRITY_FFI_GROWTH_WORKER";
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

// SAFETY: Delegates to `System` while tracking thread-local allocation counters.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_alloc(layout.size());
        // SAFETY: Caller upholds `GlobalAlloc::alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_alloc(layout.size());
        // SAFETY: Caller upholds `GlobalAlloc::alloc_zeroed`.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note_free(layout.size());
        // SAFETY: Caller upholds `GlobalAlloc::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_free(layout.size());
        note_alloc(new_size);
        // SAFETY: Caller upholds `GlobalAlloc::realloc`.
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
    let r = f();
    let s = HEAP.with(|c| {
        let s = c.get();
        c.set(HeapStats::default());
        s
    });
    (r, s)
}

fn pinned(body: &str) -> String {
    let digest = sha256::sha256_hex(body.as_bytes());
    format!("{body}:{}", &digest[..16])
}

fn policy_with_scalars(count: usize) -> String {
    assert!(count <= 64, "MAX_REPERTOIRE_SPANS is 64");
    let mut rep = String::new();
    for i in 0..count {
        if i > 0 {
            rep.push('+');
        }
        let cp = 0x4E00u32 + u32::try_from(i).unwrap() * 2;
        let _ = write!(rep, "u{cp:04x}");
    }
    pinned(&format!("tp1:{EDITION}:{rep}:controls@1=reject"))
}

fn parse_policy(s: &str) -> *mut TpPolicy {
    let mut policy: *mut TpPolicy = ptr::null_mut();
    let mut err = tp_policy_error_t::default();
    // SAFETY: Valid slice and output pointers.
    let status = unsafe {
        tp_policy_parse(
            s.as_ptr(),
            s.len(),
            &raw mut policy,
            &raw mut err,
            ptr::null_mut(),
        )
    };
    assert_eq!(status, TP_STATUS_OK);
    policy
}

fn options_for(max_input: u64) -> tp_options_t {
    let mut opts = tp_options_t::default();
    // SAFETY: Valid pointer to `tp_options_t`.
    let status = unsafe { tp_options_for_max_input(max_input, &raw mut opts) };
    assert_eq!(status, TP_STATUS_OK);
    opts.storage_bytes = 64 << 20;
    opts
}

fn spread_findings(lines: usize, line_bytes: usize, findings: usize, needle: &str) -> String {
    let mut out = String::with_capacity(lines * line_bytes);
    let mut placed = 0usize;
    for i in 0..lines {
        if (i + 1) * findings / lines > placed {
            placed += 1;
            out.push('a');
            out.push_str(needle);
            for _ in 0..(line_bytes - 2 - needle.len()) {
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
    out
}

fn read_admission_json(handle: *const TpAdmission) -> Vec<u8> {
    let mut needed = 0usize;
    // SAFETY: Measuring buffer size with NULL/0.
    let s = unsafe { tp_admission_json(handle, ptr::null_mut(), 0, &raw mut needed) };
    assert!(s == TP_STATUS_BUFFER_TOO_SMALL || s == TP_STATUS_OK);
    let mut buf = vec![0u8; needed];
    let mut written = 0usize;
    // SAFETY: Valid output buffer of exact required length.
    let s2 = unsafe { tp_admission_json(handle, buf.as_mut_ptr(), buf.len(), &raw mut written) };
    assert_eq!(s2, TP_STATUS_OK);
    buf.truncate(written);
    buf
}

fn read_review_json(handle: *const TpReview) -> Vec<u8> {
    let mut needed = 0usize;
    // SAFETY: Measuring buffer size with NULL/0.
    let s = unsafe { tp_review_json(handle, ptr::null_mut(), 0, &raw mut needed) };
    assert!(s == TP_STATUS_BUFFER_TOO_SMALL || s == TP_STATUS_OK);
    let mut buf = vec![0u8; needed];
    let mut written = 0usize;
    // SAFETY: Valid output buffer of exact required length.
    let s2 = unsafe { tp_review_json(handle, buf.as_mut_ptr(), buf.len(), &raw mut written) };
    assert_eq!(s2, TP_STATUS_OK);
    buf.truncate(written);
    buf
}

struct OwnedPolicy(*mut TpPolicy);
impl Drop for OwnedPolicy {
    fn drop(&mut self) {
        // SAFETY: Handle came from `tp_policy_parse` and is freed once.
        unsafe { tp_policy_free(self.0) };
    }
}

struct OwnedReview(*mut TpReview);
impl Drop for OwnedReview {
    fn drop(&mut self) {
        // SAFETY: Handle came from `tp_review_bytes` and is freed once.
        unsafe { tp_review_free(self.0) };
    }
}

enum Prepared {
    Admit {
        policy: OwnedPolicy,
        bytes: Vec<u8>,
        opts: tp_options_t,
    },
    AdmitMany {
        policy: OwnedPolicy,
        items: Vec<Vec<u8>>,
        opts: tp_options_t,
    },
    Review {
        bytes: Vec<u8>,
        opts: tp_options_t,
        shown: u32,
    },
    PolicyParse(String),
    ReviewJson(OwnedReview),
    AdmissionJson(*mut TpAdmission),
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if let Self::AdmissionJson(h) = self {
            // SAFETY: Owned handle freed once.
            unsafe { tp_admission_free(*h) };
        }
    }
}

fn build_prose() -> *mut TpPolicy {
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    // SAFETY: Valid edition slice and output slot.
    assert_eq!(
        unsafe { tp_policy_builder_new(EDITION.as_ptr(), EDITION.len(), &raw mut builder) },
        TP_STATUS_OK
    );
    let preset = "prose@1";
    // SAFETY: Valid builder and preset ID slice.
    assert_eq!(
        unsafe { tp_policy_builder_preset(builder, preset.as_ptr(), preset.len()) },
        TP_STATUS_OK
    );
    // SAFETY: Valid builder.
    assert_eq!(
        unsafe { tp_policy_builder_repertoire_any(builder) },
        TP_STATUS_OK
    );
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Valid builder and output slot.
    assert_eq!(
        unsafe { tp_policy_builder_build(builder, &raw mut policy) },
        TP_STATUS_OK
    );
    // SAFETY: Builder freed once.
    unsafe { tp_policy_builder_free(builder) };
    policy
}

fn build_label_any() -> *mut TpPolicy {
    let mut builder: *mut TpPolicyBuilder = ptr::null_mut();
    // SAFETY: Valid edition slice and output slot.
    assert_eq!(
        unsafe { tp_policy_builder_new(EDITION.as_ptr(), EDITION.len(), &raw mut builder) },
        TP_STATUS_OK
    );
    let preset = "label@1";
    // SAFETY: Valid builder and preset ID slice.
    assert_eq!(
        unsafe { tp_policy_builder_preset(builder, preset.as_ptr(), preset.len()) },
        TP_STATUS_OK
    );
    // SAFETY: Valid builder.
    assert_eq!(
        unsafe { tp_policy_builder_repertoire_any(builder) },
        TP_STATUS_OK
    );
    let mut policy: *mut TpPolicy = ptr::null_mut();
    // SAFETY: Valid builder and output slot.
    assert_eq!(
        unsafe { tp_policy_builder_build(builder, &raw mut policy) },
        TP_STATUS_OK
    );
    // SAFETY: Builder freed once.
    unsafe { tp_policy_builder_free(builder) };
    policy
}

fn prepare(id: &str, size: usize) -> Prepared {
    match id {
        "ffi_input_len_admit" => Prepared::Admit {
            policy: OwnedPolicy(build_prose()),
            bytes: "a\u{200B}b\n".repeat(size / 6).into_bytes(),
            opts: options_for(size as u64),
        },
        "ffi_input_len_review" => Prepared::Review {
            bytes: "a\u{200B}b\n".repeat(size / 6).into_bytes(),
            opts: options_for(size as u64),
            shown: 64,
        },
        "ffi_findings_admit" => {
            let bytes = spread_findings(2_048, 16, size, "\r").into_bytes();
            Prepared::Admit {
                policy: OwnedPolicy(build_label_any()),
                opts: options_for(bytes.len() as u64),
                bytes,
            }
        }
        "ffi_repairs_admit" => {
            let bytes = spread_findings(2_048, 16, size, "\u{200B}").into_bytes();
            Prepared::Admit {
                policy: OwnedPolicy(build_prose()),
                opts: options_for(bytes.len() as u64),
                bytes,
            }
        }
        "ffi_admit_many" => Prepared::AdmitMany {
            policy: OwnedPolicy(build_prose()),
            items: (0..size)
                .map(|i| format!("row {i} with \u{200B}text").into_bytes())
                .collect(),
            opts: options_for(1024),
        },
        "ffi_policy_parse" => Prepared::PolicyParse(policy_with_scalars(size)),
        "ffi_review_json" => {
            let bytes = "a\u{200B}b\n".repeat(4_096).into_bytes();
            let opts = options_for(bytes.len() as u64);
            let mut rev: *mut TpReview = ptr::null_mut();
            // SAFETY: Valid input and option pointers.
            let st = unsafe {
                tp_review_bytes(
                    EDITION.as_ptr(),
                    EDITION.len(),
                    TP_ENCODING_UTF8,
                    bytes.as_ptr(),
                    bytes.len(),
                    TP_MEDIUM_FILE,
                    u32::try_from(size).unwrap(),
                    &raw const opts,
                    &raw mut rev,
                )
            };
            assert_eq!(st, TP_STATUS_OK);
            Prepared::ReviewJson(OwnedReview(rev))
        }
        "ffi_admission_json" => {
            let bytes = spread_findings(2_048, 16, size, "\u{200B}").into_bytes();
            let policy = OwnedPolicy(build_prose());
            let opts = options_for(bytes.len() as u64);
            let mut adm: *mut TpAdmission = ptr::null_mut();
            // SAFETY: Valid input and option pointers.
            let st = unsafe {
                tp_admit_bytes(
                    policy.0,
                    TP_ENCODING_UTF8,
                    bytes.as_ptr(),
                    bytes.len(),
                    &raw const opts,
                    0,
                    &raw mut adm,
                )
            };
            assert_eq!(st, TP_STATUS_OK);
            Prepared::AdmissionJson(adm)
        }
        "ffi_cap_review_known_quadratic" => Prepared::Review {
            bytes: "a\u{200B}b\n".repeat(10_000).into_bytes(),
            opts: options_for(60_000),
            shown: u32::try_from(size).unwrap(),
        },
        other => panic!("unknown ffi growth case: {other}"),
    }
}

#[inline(never)]
fn ffi_growth_workload_entry(prepared: &Prepared) {
    match prepared {
        Prepared::Admit {
            policy,
            bytes,
            opts,
        } => {
            let mut adm: *mut TpAdmission = ptr::null_mut();
            // SAFETY: Valid pointers from `prepare`.
            let st = unsafe {
                tp_admit_bytes(
                    policy.0,
                    TP_ENCODING_UTF8,
                    bytes.as_ptr(),
                    bytes.len(),
                    opts,
                    0,
                    &raw mut adm,
                )
            };
            assert_eq!(st, TP_STATUS_OK);
            // SAFETY: Handle freed once.
            unsafe { tp_admission_free(adm) };
        }
        Prepared::AdmitMany {
            policy,
            items,
            opts,
        } => {
            let entries: Vec<tp_input_t> = items
                .iter()
                .map(|b| tp_input_t {
                    encoding: TP_ENCODING_UTF8,
                    ptr: b.as_ptr().cast(),
                    len: b.len(),
                })
                .collect();
            let mut handles = vec![ptr::null_mut(); entries.len()];
            let mut statuses = vec![0u32; entries.len()];
            // SAFETY: Valid non-overlapping slices of length `entries.len()`.
            let st = unsafe {
                tp_admit_many(
                    policy.0,
                    entries.as_ptr(),
                    entries.len(),
                    opts,
                    0,
                    handles.as_mut_ptr(),
                    statuses.as_mut_ptr(),
                )
            };
            assert_eq!(st, TP_STATUS_OK);
            for (h, &s) in handles.into_iter().zip(&statuses) {
                assert_eq!(s, TP_STATUS_OK);
                // SAFETY: Handle returned by `tp_admit_many`.
                unsafe { tp_admission_free(h) };
            }
        }
        Prepared::Review { bytes, opts, shown } => {
            let mut rev: *mut TpReview = ptr::null_mut();
            // SAFETY: Valid input and option pointers.
            let st = unsafe {
                tp_review_bytes(
                    EDITION.as_ptr(),
                    EDITION.len(),
                    TP_ENCODING_UTF8,
                    bytes.as_ptr(),
                    bytes.len(),
                    TP_MEDIUM_FILE,
                    *shown,
                    opts,
                    &raw mut rev,
                )
            };
            assert_eq!(st, TP_STATUS_OK);
            // SAFETY: Handle returned by `tp_review_bytes`.
            unsafe { tp_review_free(rev) };
        }
        Prepared::PolicyParse(s) => {
            let p = parse_policy(s);
            // SAFETY: Handle returned by `tp_policy_parse`.
            unsafe { tp_policy_free(p) };
        }
        Prepared::ReviewJson(rev) => {
            let buf = read_review_json(rev.0);
            std::hint::black_box(buf);
        }
        Prepared::AdmissionJson(adm) => {
            let buf = read_admission_json(*adm);
            std::hint::black_box(buf);
        }
    }
}

#[test]
fn ffi_growth_worker() {
    let Ok(spec) = std::env::var(WORKER_ENV) else {
        return;
    };
    let (id, size_s) = spec.split_once(':').expect("id:size");
    let size: usize = size_s.parse().expect("size");
    let prepared = prepare(id, size);
    ffi_growth_workload_entry(&prepared);
}

fn n_log_n_growth(from: usize, to: usize) -> f64 {
    let (a, b) = (from as f64, to as f64);
    (b * b.log2()) / (a * a.log2())
}

fn check_ffi_case(id: &str, sizes: &[usize]) {
    let use_cg = valgrind_or_skip().is_some();
    static EXE: OnceLock<std::path::PathBuf> = OnceLock::new();
    let exe = EXE.get_or_init(|| std::env::current_exe().expect("current_exe"));
    let irs: Vec<Option<u64>> = if use_cg {
        std::thread::scope(|s| {
            let handles: Vec<_> = sizes
                .iter()
                .map(|&size| {
                    s.spawn(move || {
                        let spec = format!("{id}:{size}");
                        measure_ir(
                            exe,
                            &["--exact", "ffi_growth_worker", "--nocapture"],
                            &[(WORKER_ENV, &spec)],
                            Some("*ffi_growth_workload_entry*"),
                            None,
                            CALLGRIND_TIMEOUT,
                            &[0],
                        )
                        .expect("callgrind run")
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    } else {
        vec![None; sizes.len()]
    };

    let points: Vec<(usize, Option<u64>, HeapStats)> = sizes
        .iter()
        .zip(irs)
        .map(|(&size, ir)| {
            let prepared = prepare(id, size);
            let (_, heap) = measure_heap(|| ffi_growth_workload_entry(&prepared));
            (size, ir, heap)
        })
        .collect();

    eprint!("{id:34}");
    for &(size, ir, heap) in &points {
        match ir {
            Some(v) => eprint!("  {size}: {v:>10} Ir / {:>5} allocs", heap.allocs),
            None => eprint!(
                "  {size}: {:>8} B peak / {:>5} allocs",
                heap.peak, heap.allocs
            ),
        }
    }
    eprintln!();

    let mut violations = Vec::new();
    for pair in points.windows(2) {
        let ((sa, ia, ha), (sb, ib, hb)) = (pair[0], pair[1]);
        let bound = n_log_n_growth(sa, sb);
        if let (Some(a), Some(b)) = (ia, ib) {
            let r = b.max(IR_FLOOR) as f64 / a.max(IR_FLOOR) as f64;
            if r > bound * IR_SLACK {
                violations.push(format!("Ir {r:.2}x from {sa} to {sb} ({a} -> {b})"));
            }
        }
        let pr = hb.peak.max(HEAP_FLOOR) as f64 / ha.peak.max(HEAP_FLOOR) as f64;
        if pr > bound * HEAP_SLACK {
            violations.push(format!("peak {pr:.2}x from {sa} to {sb}"));
        }
        let tr = hb.total.max(HEAP_FLOOR) as f64 / ha.total.max(HEAP_FLOOR) as f64;
        if tr > bound * HEAP_SLACK {
            violations.push(format!("total {tr:.2}x from {sa} to {sb}"));
        }
        let ar = hb.allocs.max(ALLOC_FLOOR) as f64 / ha.allocs.max(ALLOC_FLOOR) as f64;
        if ar > bound * HEAP_SLACK {
            violations.push(format!("allocs {ar:.2}x from {sa} to {sb}"));
        }
    }
    assert!(
        violations.is_empty(),
        "{id} grew faster than n log n:\n  {}",
        violations.join("\n  ")
    );
}

#[test]
fn ffi_growth_suite() {
    check_ffi_case("ffi_input_len_admit", &[4_096, 8_192, 16_384, 32_768]);
    check_ffi_case("ffi_input_len_review", &[4_096, 8_192, 16_384, 32_768]);
    check_ffi_case("ffi_findings_admit", &[256, 512, 1_024, 2_048]);
    check_ffi_case("ffi_repairs_admit", &[256, 512, 1_024, 2_048]);
    check_ffi_case("ffi_admit_many", &[64, 128, 256, 512]);
    check_ffi_case("ffi_policy_parse", &[8, 16, 32, 64]);
    check_ffi_case("ffi_review_json", &[256, 512, 1_024, 2_048]);
    check_ffi_case("ffi_admission_json", &[256, 512, 1_024, 2_048]);
}

#[test]
#[ignore = "known quadratic in review locations kept; fix is coming"]
fn ffi_known_quadratic_review_locations_kept() {
    // Compare marginal cost above `shown = 0` so the fixed scan cost does not mask O(K^2).
    let use_cg = valgrind_or_skip().is_some();
    let base_ir = if use_cg {
        let exe = std::env::current_exe().expect("current_exe");
        measure_ir(
            &exe,
            &["--exact", "ffi_growth_worker", "--nocapture"],
            &[(WORKER_ENV, "ffi_cap_review_known_quadratic:0")],
            Some("*ffi_growth_workload_entry*"),
            None,
            CALLGRIND_TIMEOUT,
            &[0],
        )
        .expect("callgrind baseline")
    } else {
        None
    };
    let sizes = [1_024, 2_048, 4_096, 8_192];
    let exe = std::env::current_exe().expect("current_exe");
    let irs: Vec<Option<u64>> = if use_cg {
        std::thread::scope(|s| {
            let handles: Vec<_> = sizes
                .iter()
                .map(|&size| {
                    let exe = exe.clone();
                    s.spawn(move || {
                        let spec = format!("ffi_cap_review_known_quadratic:{size}");
                        measure_ir(
                            &exe,
                            &["--exact", "ffi_growth_worker", "--nocapture"],
                            &[(WORKER_ENV, &spec)],
                            Some("*ffi_growth_workload_entry*"),
                            None,
                            CALLGRIND_TIMEOUT,
                            &[0],
                        )
                        .expect("callgrind run")
                        .zip(base_ir)
                        .map(|(v, b)| v.saturating_sub(b))
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    } else {
        vec![None; sizes.len()]
    };
    if let Some(base) = base_ir {
        eprintln!("ffi_cap_review_known_quadratic    baseline(0): {base:>10} Ir (subtracted)");
    }
    eprint!("ffi_cap_review_known_quadratic    ");
    for (size, ir) in sizes.iter().zip(&irs) {
        if let Some(v) = ir {
            eprint!("  {size}: {v:>10} Ir");
        }
    }
    eprintln!();
    if let (Some(Some(first)), Some(Some(last))) = (irs.first(), irs.last()) {
        let ratio = (*last).max(IR_FLOOR) as f64 / (*first).max(IR_FLOOR) as f64;
        let limit = n_log_n_growth(sizes[0], sizes[sizes.len() - 1]) * IR_SLACK;
        assert!(
            ratio <= limit,
            "ffi_cap_review_known_quadratic marginal Ir grew {ratio:.2}x over {}..{} ({first} -> {last}, limit {limit:.2}x)",
            sizes[0],
            sizes[sizes.len() - 1]
        );
    }
}
