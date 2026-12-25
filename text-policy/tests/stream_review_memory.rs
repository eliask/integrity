//! Falsifier 5 bounded 16 MiB peak-heap verification for `ReviewStream`.
//!
//! Streams 16 MiB in 64 KiB chunks through `ReviewStream::utf8` for clean ASCII, noisy review
//! input, and pathological runs, asserting `peak_live_bytes <= 512 KiB` on every case and
//! zero allocations on clean ASCII.
#![cfg(all(
    feature = "edition-u18",
    feature = "anatomy",
    feature = "scalar-names",
    feature = "emoji-data"
))]
#![allow(unsafe_code)]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use text_policy::inspection::review::{
    Medium, Outcome, ReviewOutcome, ReviewRequest, ReviewStream,
};
use text_policy::{Edition, Options};

const SIXTEEN_MIB: usize = 16 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;
const MAX_PEAK_BYTES: usize = 512 * 1024;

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

fn run_16mib(
    name: &str,
    prefix: &str,
    unit: &str,
    suffix: &str,
    expect_outcome: Outcome,
    expect_zero_alloc: bool,
) {
    let request = ReviewRequest::new(Edition::U18_0_2026, Medium::File).expect("request");
    let options = Options::for_max_input((SIXTEEN_MIB + 1024) as u64);

    // Pre-build a 64 KiB repeating chunk outside the allocation measurement window.
    let repeats_per_chunk = (CHUNK_BYTES / unit.len()).max(1);
    let body_chunk = unit.repeat(repeats_per_chunk);
    let total_body = SIXTEEN_MIB.saturating_sub(prefix.len() + suffix.len());

    HEAP.with(|c| {
        c.set(HeapState {
            active: true,
            allocs: 0,
            live: 0,
            peak: 0,
        });
    });

    let outcome = {
        let mut stream = ReviewStream::utf8(request, options);
        if !prefix.is_empty() {
            stream.feed_str(prefix).expect("feed prefix");
        }
        let mut fed = 0usize;
        while fed < total_body {
            let rem = total_body - fed;
            let take = rem.min(body_chunk.len());
            // Trim to a unit boundary so UTF-8 stays valid.
            let aligned = (take / unit.len()) * unit.len();
            if aligned == 0 {
                break;
            }
            stream.feed_str(&body_chunk[..aligned]).expect("feed chunk");
            fed += aligned;
        }
        if !suffix.is_empty() {
            stream.feed_str(suffix).expect("feed suffix");
        }
        stream.finish().expect("finish")
    };

    let stats = HEAP.with(|c| {
        let s = c.get();
        c.set(HeapState {
            active: false,
            allocs: 0,
            live: 0,
            peak: 0,
        });
        s
    });

    let ReviewOutcome::Complete(rev) = outcome else {
        panic!("{name}: unexpected invalid encoding: {outcome:?}");
    };
    assert_eq!(rev.outcome(), expect_outcome, "{name}");
    assert!(
        stats.peak <= MAX_PEAK_BYTES,
        "{name}: peak heap {} bytes exceeded 512 KiB ({MAX_PEAK_BYTES} bytes)",
        stats.peak
    );
    if expect_zero_alloc {
        assert_eq!(
            stats.allocs, 0,
            "{name}: expected 0 allocations on clean ASCII, got {} (peak {})",
            stats.allocs, stats.peak
        );
    }
    eprintln!(
        "{name:28}: peak={:6} B  allocs={:6}  total_locs={}  warnings={}",
        stats.peak,
        stats.allocs,
        rev.locations().total(),
        rev.warnings()
    );
}

#[test]
fn peak_heap_under_512kib_on_16mib_inputs() {
    run_16mib(
        "review_noisy",
        "",
        "a\tb\u{202E}c\u{200B}d\u{200C} p\u{0430}ypal \u{008A} \u{FFFD} \u{1D41A}b \u{00A0} e\u{0301}\r\n",
        "",
        Outcome::Attention,
        false,
    );
    run_16mib(
        "clean_ascii",
        "",
        "The quick brown fox jumps over the lazy dog.\n",
        "end",
        Outcome::Clear,
        true,
    );
    run_16mib("zwsp_run", "", "\u{200B}", "", Outcome::Attention, false);
    run_16mib(
        "zwnj_run",
        "\u{0628}",
        "\u{200C}",
        " ",
        Outcome::Attention,
        false,
    );
    run_16mib(
        "dir_marks_alternating",
        "a",
        "\u{200E}\u{200F}",
        "b",
        Outcome::Attention,
        false,
    );
    run_16mib(
        "trailing_ws_lines",
        "hello",
        " \n",
        "end",
        Outcome::Clear,
        false,
    );
    run_16mib("tabs_run", "a", "\t", "\n", Outcome::Clear, false);
    run_16mib(
        "mixed_script_with_dir_marks",
        "",
        "a\u{200F}",
        "\u{0430}",
        Outcome::Attention,
        false,
    );
    run_16mib(
        "variation_selectors_run",
        "x",
        "\u{FE01}",
        "y",
        Outcome::Attention,
        false,
    );
    run_16mib("tag_run", "", "\u{E0061}", "", Outcome::Attention, false);
    run_16mib(
        "braille_blank_run",
        "",
        "\u{2800}",
        "",
        Outcome::Attention,
        false,
    );
    run_16mib(
        "ideographic_space_run",
        "",
        "\u{3000}",
        "",
        Outcome::Attention,
        false,
    );
}
