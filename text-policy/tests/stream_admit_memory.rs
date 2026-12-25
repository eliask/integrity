//! Falsifier 6 bounded 1 MiB -> 16 MiB peak-heap verification for `AdmitStream`.
//!
//! Streams 1 MiB and 16 MiB inputs in 64 KiB chunks through `AdmitStream`, asserting
//! `peak_live_bytes <= 512 KiB`, `(peak_16m - peak_1m) <= 64 KiB`, and zero heap allocations
//! on clean UTF-8 ASCII across `source@1`, `prose@1`, and `label@1`.
#![cfg(all(
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-latin-text"
))]
#![allow(unsafe_code)]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use text_policy::stream::{AdmitStream, StreamAdmission, StreamEncoding, StreamOptions};
use text_policy::{
    Action, Edition, OperationError, Policy, PolicyBuilder, PresetId, Repertoire, RuleId,
};

const ONE_MIB: usize = 1024 * 1024;
const SIXTEEN_MIB: usize = 16 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;
const MAX_PEAK_BYTES: usize = 512 * 1024;
const MAX_GROWTH_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Default)]
struct HeapState {
    active: bool,
    allocs: usize,
    live: usize,
    peak: usize,
}

thread_local! {
    static HEAP: Cell<HeapState> = const {
        Cell::new(HeapState { active: false, allocs: 0, live: 0, peak: 0 })
    };
}

struct CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = HEAP.try_with(|c| {
            let mut s = c.get();
            if s.active {
                s.allocs = s.allocs.saturating_add(1);
                s.live = s.live.saturating_add(layout.size());
                s.peak = s.peak.max(s.live);
                c.set(s);
            }
        });
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let _ = HEAP.try_with(|c| {
            let mut s = c.get();
            if s.active {
                s.allocs = s.allocs.saturating_add(1);
                s.live = s.live.saturating_add(layout.size());
                s.peak = s.peak.max(s.live);
                c.set(s);
            }
        });
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = HEAP.try_with(|c| {
            let mut s = c.get();
            if s.active {
                s.live = s.live.saturating_sub(layout.size());
                c.set(s);
            }
        });
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = HEAP.try_with(|c| {
            let mut s = c.get();
            if s.active {
                s.allocs = s.allocs.saturating_add(1);
                s.live = s
                    .live
                    .saturating_sub(layout.size())
                    .saturating_add(new_size);
                s.peak = s.peak.max(s.live);
                c.set(s);
            }
        });
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn measure_stream(
    policy: &Policy,
    encoding: StreamEncoding,
    pattern: &[u8],
    total_bytes: usize,
) -> (StreamAdmission, usize, usize) {
    let mut out_bytes = 0u64;
    let mut cb = |chunk: &[u8]| -> Result<(), OperationError> {
        out_bytes = out_bytes.saturating_add(chunk.len() as u64);
        Ok(())
    };
    let mut chunk_buf = Vec::with_capacity(CHUNK_BYTES);
    while chunk_buf.len() + pattern.len() <= CHUNK_BYTES {
        chunk_buf.extend_from_slice(pattern);
    }
    let opts = StreamOptions::new();

    HEAP.with(|c| {
        c.set(HeapState {
            active: true,
            allocs: 0,
            live: 0,
            peak: 0,
        });
    });

    let mut stream = AdmitStream::new(policy, encoding, opts, &mut cb);
    let mut fed = 0usize;
    while fed < total_bytes {
        let want = (total_bytes - fed).min(chunk_buf.len());
        let aligned = (want / pattern.len()).max(1) * pattern.len();
        let take = aligned.min(total_bytes - fed);
        let take = if take.is_multiple_of(pattern.len()) {
            take
        } else {
            break;
        };
        stream.feed(&chunk_buf[..take]).expect("feed");
        fed += take;
    }
    let adm = stream.finish().expect("finish");

    let stats = HEAP.with(|c| {
        let s = c.get();
        c.set(HeapState::default());
        s
    });
    let _ = out_bytes;
    (adm, stats.allocs, stats.peak)
}

fn check_case(
    name: &str,
    policy: &Policy,
    encoding: StreamEncoding,
    pattern: &[u8],
    expect_zero_alloc: bool,
) {
    let (_, a1, p1) = measure_stream(policy, encoding, pattern, ONE_MIB);
    let (_, a16, p16) = measure_stream(policy, encoding, pattern, SIXTEEN_MIB);
    let growth = p16.saturating_sub(p1);
    println!(
        "{name:32} 1MiB: allocs={a1:8} peak={p1:7} B | 16MiB: allocs={a16:8} peak={p16:7} B | growth={growth:6} B"
    );
    assert!(
        p1 <= MAX_PEAK_BYTES && p16 <= MAX_PEAK_BYTES,
        "{name}: peak exceeded 512 KiB (1MiB={p1}, 16MiB={p16})"
    );
    assert!(
        growth <= MAX_GROWTH_BYTES,
        "{name}: peak grew {growth} B (> 64 KiB) from 1 MiB to 16 MiB"
    );
    if expect_zero_alloc {
        assert_eq!(a1, 0, "{name}: expected 0 allocs at 1 MiB, got {a1}");
        assert_eq!(a16, 0, "{name}: expected 0 allocs at 16 MiB, got {a16}");
    }
}

#[test]
fn stream_admit_bounded_memory_1m_to_16m() {
    let ed = Edition::U18_0_2026;
    let source = PolicyBuilder::new(ed)
        .preset(PresetId::SOURCE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("source");
    let prose = PolicyBuilder::new(ed)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("prose");
    let label = PolicyBuilder::new(ed)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .expect("label");
    let mut all_reject_b = PolicyBuilder::new(ed).repertoire(Repertoire::unrestricted());
    for &rule in RuleId::ALL {
        all_reject_b = all_reject_b.action(rule, Action::Reject);
    }
    let all_reject = all_reject_b.build().expect("all_reject");

    let ascii = b"The quick brown fox jumps over the lazy dog.\n";
    let ascii_label = b"The quick brown fox jumps over the lazy dog.-";
    let c_tabs = b"\tint x = 0;\n\treturn x + 1;\n";
    let cr_run = b"\r";
    let zwsp_run = "\u{200B}".as_bytes();
    let zwnj_run = "\u{200C}".as_bytes();
    let trailing_sp = b"hello world   \n";
    let nbsp_shy = "word\u{00A0}next\u{00AD}part ".as_bytes();
    let combining_run = "\u{0301}".as_bytes();
    let mut utf16_ascii = Vec::new();
    for u in "The quick brown fox jumps over the lazy dog.\n".encode_utf16() {
        utf16_ascii.extend_from_slice(&u.to_le_bytes());
    }

    check_case(
        "clean_ascii source@1",
        &source,
        StreamEncoding::Utf8,
        ascii,
        true,
    );
    check_case(
        "clean_ascii prose@1",
        &prose,
        StreamEncoding::Utf8,
        ascii,
        true,
    );
    check_case(
        "clean_ascii label@1",
        &label,
        StreamEncoding::Utf8,
        ascii_label,
        true,
    );
    check_case(
        "c_tabs source@1",
        &source,
        StreamEncoding::Utf8,
        c_tabs,
        false,
    );
    check_case(
        "c_tabs prose@1",
        &prose,
        StreamEncoding::Utf8,
        c_tabs,
        false,
    );
    check_case(
        "cr_run prose@1",
        &prose,
        StreamEncoding::Utf8,
        cr_run,
        false,
    );
    check_case(
        "zwsp_run prose@1",
        &prose,
        StreamEncoding::Utf8,
        zwsp_run,
        false,
    );
    check_case(
        "zwnj_run prose@1",
        &prose,
        StreamEncoding::Utf8,
        zwnj_run,
        false,
    );
    check_case(
        "trailing_sp prose@1",
        &prose,
        StreamEncoding::Utf8,
        trailing_sp,
        false,
    );
    check_case(
        "nbsp_shy label@1",
        &label,
        StreamEncoding::Utf8,
        nbsp_shy,
        false,
    );
    check_case(
        "combining_marks prose@1",
        &prose,
        StreamEncoding::Utf8,
        combining_run,
        false,
    );
    check_case(
        "all_reject ascii",
        &all_reject,
        StreamEncoding::Utf8,
        ascii,
        false,
    );
    check_case(
        "utf16le_ascii source@1",
        &source,
        StreamEncoding::Utf16Le,
        &utf16_ascii,
        false,
    );
}
