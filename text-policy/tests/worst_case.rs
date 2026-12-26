//! Worst-case growth on adversarial inputs: time and memory stay within n log n as the input
//! doubles, and every run completes with the verdict and counts the input implies.
//!
//! Seventeen input classes, each one unit repeated to the target size between a fixed prefix and
//! suffix, run through four entry points: admission with every rule refusing, `prose@1` with an
//! unrestricted repertoire, `label@1` with `latin-text@1`, and inspection facts. Each runs on the text
//! as UTF-8 and as native UTF-16, keeping a refusal's diagnostic, and within the default caps for
//! the 512 KiB operational cap (1 MiB as UTF-16). Every class must complete within them, so the
//! default storage ceiling admits the worst class at the cap. A run of CRs is the densest
//! refusal: five rules match each CR, so admission counts five violations per input byte.
//!
//! Each series is measured at four sizes that double. Two kinds of check apply to each doubling:
//!
//! - Heap use is counted by this test's allocator, so it is the same on every run and machine.
//!   Peak live bytes and total bytes allocated may grow at most 20% more than n log n; amounts
//!   below 64 KiB count as 64 KiB, so fixed allocations are not growth.
//! - CPU time is the measuring thread's own, read from `/proc/thread-self/schedstat`, the best
//!   of several runs taken in turn across the four sizes so load affects all sizes alike. It may
//!   grow at most 60% more than n log n per doubling and over the whole series. A series that
//!   fails is measured again, up to twice, before the check fails: noise passes on a retry, a
//!   quadratic step (four times per doubling, 64 times over the series) does not.
//!
//! `worst_case_growth` runs 4 KiB to 32 KiB in the ordinary gate, in about three seconds. `worst_case_at_the_cap`
//! (ignored; `scripts/gate.sh --full` runs it in release) runs 64 KiB to 512 KiB and adds
//! absolute ceilings at 512 KiB for each entry point. `storage_density_at_the_cap` (ignored too)
//! finds the mandatory storage per input byte of the densest class at 512 KiB by bisection. The
//! extension's WebAssembly inspection has the same checks in
//! `browser-extension/tests/worst-case.mjs`.
#![allow(unsafe_code)] // The counting allocator.
#![allow(
    clippy::cast_precision_loss,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write as _;
use std::time::Duration;

use text_policy::Edition;
use text_policy::inspection::{
    DetailRequest, FeatureKind, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{
    Action, Input, Options, PackId, PackSet, Policy, PolicyBuilder, PresetId, Repertoire, RuleId,
    Subject,
};

#[derive(Clone, Copy, Default)]
struct Heap {
    active: bool,
    live: u64,
    peak: u64,
    total: u64,
}

thread_local! {
    static HEAP: Cell<Heap> = const {
        Cell::new(Heap { active: false, live: 0, peak: 0, total: 0 })
    };
}

/// Counts the heap use of the thread that activated counting.
struct Counting;

fn note_alloc(bytes: usize) {
    let _ = HEAP.try_with(|cell| {
        let mut heap = cell.get();
        if heap.active {
            heap.live += bytes as u64;
            heap.peak = heap.peak.max(heap.live);
            heap.total += bytes as u64;
            cell.set(heap);
        }
    });
}

fn note_free(bytes: usize) {
    let _ = HEAP.try_with(|cell| {
        let mut heap = cell.get();
        if heap.active {
            heap.live = heap.live.saturating_sub(bytes as u64);
            cell.set(heap);
        }
    });
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_alloc(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_alloc(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        note_free(layout.size());
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_free(layout.size());
        note_alloc(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The calling thread's CPU time, or `None` where `/proc/thread-self/schedstat` is missing.
/// Yielding first makes the kernel bring the running total up to date.
fn thread_cpu() -> Option<Duration> {
    std::thread::yield_now();
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let nanos = stat.split_whitespace().next()?.parse().ok()?;
    Some(Duration::from_nanos(nanos))
}

/// One adversarial input class: `prefix`, `unit` repeated to fill the target size, `suffix`.
struct Class {
    name: &'static str,
    prefix: &'static str,
    unit: &'static str,
    suffix: &'static str,
}

const fn class(name: &'static str, prefix: &'static str, unit: &'static str) -> Class {
    Class {
        name,
        prefix,
        unit,
        suffix: "",
    }
}

const CLASSES: [Class; 23] = [
    class("mark-run", "a", "\u{301}"),
    class("unsorted-marks", "a", "\u{301}\u{316}"),
    class("zwsp-every-char", "", "\u{200B}"),
    class("nbsp-repairs", "", "a\u{A0}"),
    class("crlf-lines", "", "a\r\n"),
    class("trailing-spaces", "", "a \n"),
    class("mixed-script-word", "", "a\u{430}"),
    class("rlo-runs", "", "\u{202E}a"),
    class("emoji-zwj-chain", "", "\u{1F468}\u{200D}"),
    class("tag-run", "", "\u{E0061}"),
    class("decomposed-e", "", "e\u{301} "),
    class("hangul-jamo", "", "\u{1100}\u{1161}"),
    class("repeated-spaces", "a", " "),
    // Five rules match each CR: the densest refusal per input byte.
    class("cr-run", "", "\r"),
    // Each space ends a line, so line-end whitespace repairs one record per CR.
    Class {
        name: "spaces-before-crs",
        prefix: "a",
        unit: " \r",
        suffix: "a",
    },
    // The skim reads each run to the invisible and gives all of it back: line feeds on the way
    // in, and letters that decompose in the output that non-nfc@1's repair writes.
    Class {
        name: "lines-before-zwsp",
        prefix: "",
        unit: "\n",
        suffix: "\u{200B}",
    },
    Class {
        name: "precomposed-before-zwsp",
        prefix: "",
        unit: "\u{E9}",
        suffix: "\u{200B}",
    },
    // Adversarial skim/handover classes added by HARDEN-FUZZ: spaces and non-ASCII boring runs
    // across Cyrillic, Arabic, Han, Hangul, and Devanagari ending in a cold U+200B.
    Class {
        name: "spaces-before-zwsp",
        prefix: "a",
        unit: " ",
        suffix: "\u{200B}",
    },
    Class {
        name: "cyrillic-before-zwsp",
        prefix: "",
        unit: "\u{0430}",
        suffix: "\u{200B}",
    },
    Class {
        name: "arabic-before-zwsp",
        prefix: "",
        unit: "\u{0628}",
        suffix: "\u{200B}",
    },
    Class {
        name: "cjk-before-zwsp",
        prefix: "",
        unit: "\u{4E2D}",
        suffix: "\u{200B}",
    },
    Class {
        name: "hangul-before-zwsp",
        prefix: "",
        unit: "\u{AC00}",
        suffix: "\u{200B}",
    },
    Class {
        name: "devanagari-before-zwsp",
        prefix: "",
        unit: "\u{0915}\u{093E}",
        suffix: "\u{200B}",
    },
];

impl Class {
    /// Units that fit in `bytes`, at least one.
    fn units(&self, bytes: usize) -> usize {
        ((bytes - self.prefix.len() - self.suffix.len()) / self.unit.len()).max(1)
    }

    fn text(&self, bytes: usize, encoding: Encoding) -> Text {
        let mut text = String::from(self.prefix);
        text.push_str(&self.unit.repeat(self.units(bytes)));
        text.push_str(self.suffix);
        match encoding {
            Encoding::Utf8 => Text::Utf8(text),
            Encoding::Utf16 => Text::Utf16(text.encode_utf16().collect()),
        }
    }
}

/// The largest input the suite runs, as UTF-8.
const OPERATIONAL_CAP: u64 = 524_288;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16,
}

const ENCODINGS: [Encoding; 2] = [Encoding::Utf8, Encoding::Utf16];

impl Encoding {
    const fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16 => "UTF-16",
        }
    }

    /// The default caps for the operational cap: a text that is 512 KiB as UTF-8 takes up to
    /// 1 MiB as UTF-16, two bytes a unit.
    const fn caps(self) -> Options {
        Options::for_max_input(match self {
            Self::Utf8 => OPERATIONAL_CAP,
            Self::Utf16 => 2 * OPERATIONAL_CAP,
        })
    }
}

/// A class's text in one encoding.
enum Text {
    Utf8(String),
    Utf16(Vec<u16>),
}

impl Text {
    fn input(&self) -> Input<'_> {
        match self {
            Self::Utf8(text) => Input::Str(text),
            Self::Utf16(units) => Input::Utf16Units(units),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// Admission with every catalogue rule refusing.
    Admission,
    /// `prose@1` with an unrestricted repertoire, which repairs.
    Prose,
    /// `label@1` with `latin-text@1`.
    Label,
    /// Inspection facts with four spans per feature, as `text-inspect facts` keeps.
    Facts,
}

const ENTRIES: [Entry; 4] = [Entry::Admission, Entry::Prose, Entry::Label, Entry::Facts];

impl Entry {
    const fn name(self) -> &'static str {
        match self {
            Self::Admission => "admission",
            Self::Prose => "prose@1:any",
            Self::Label => "label@1:latin-text@1",
            Self::Facts => "facts",
        }
    }
}

/// What a complete run reports in either encoding, with its count `per_unit * units + offset`:
/// violations for a refusal, repairs for a pass, and rule matches for facts. A refusal's verdict
/// names the subject of its first violation.
struct Expected {
    class: &'static str,
    entry: Entry,
    verdict: &'static str,
    per_unit: u64,
    offset: i64,
}

const fn expect(
    class: &'static str,
    entry: Entry,
    verdict: &'static str,
    per_unit: u64,
    offset: i64,
) -> Expected {
    Expected {
        class,
        entry,
        verdict,
        per_unit,
        offset,
    }
}

use Entry::{Admission, Facts, Label, Prose};

/// The results the engine gave when each class was added. Each count is linear in the units, so
/// a run that stops early cannot match it.
const EXPECTED: [Expected; 92] = [
    expect("mark-run", Admission, "refuse non-nfc@1", 0, 2),
    expect("mark-run", Prose, "refuse excessive-marks@1", 0, 1),
    expect("mark-run", Label, "refuse repertoire@1", 0, 2),
    expect("mark-run", Facts, "complete", 0, 2),
    expect("unsorted-marks", Admission, "refuse non-nfc@1", 0, 2),
    expect("unsorted-marks", Prose, "refuse excessive-marks@1", 0, 1),
    expect("unsorted-marks", Label, "refuse repertoire@1", 0, 2),
    expect("unsorted-marks", Facts, "complete", 0, 2),
    expect("zwsp-every-char", Admission, "refuse invisibles@1", 2, 1),
    expect("zwsp-every-char", Prose, "pass", 0, 1),
    expect("zwsp-every-char", Label, "pass", 0, 1),
    expect("zwsp-every-char", Facts, "complete", 2, 1),
    expect("nbsp-repairs", Admission, "refuse space-variants@1", 1, 2),
    // prose@1 keeps no-break spaces; only the last one, at the end of the text, is trimmed.
    expect("nbsp-repairs", Prose, "pass", 0, 1),
    expect("nbsp-repairs", Label, "pass", 1, 1),
    expect("nbsp-repairs", Facts, "complete", 1, 2),
    expect("crlf-lines", Admission, "refuse controls@1", 5, 1),
    expect("crlf-lines", Prose, "pass", 1, 0),
    expect("crlf-lines", Label, "refuse line-breaks@1", 1, -1),
    expect("crlf-lines", Facts, "complete", 5, 1),
    expect(
        "trailing-spaces",
        Admission,
        "refuse line-end-whitespace@1",
        3,
        1,
    ),
    expect("trailing-spaces", Prose, "pass", 1, 0),
    expect("trailing-spaces", Label, "refuse line-breaks@1", 1, -1),
    expect("trailing-spaces", Facts, "complete", 3, 1),
    expect(
        "mixed-script-word",
        Admission,
        "refuse mixed-script-words@1",
        0,
        1,
    ),
    expect("mixed-script-word", Prose, "pass", 0, 0),
    expect(
        "mixed-script-word",
        Label,
        "refuse mixed-script-words@1",
        1,
        1,
    ),
    expect("mixed-script-word", Facts, "complete", 0, 1),
    expect("rlo-runs", Admission, "refuse bidi-controls@1", 2, 0),
    expect("rlo-runs", Prose, "refuse bidi-controls@1", 2, 0),
    expect("rlo-runs", Label, "refuse bidi-controls@1", 2, 0),
    expect("rlo-runs", Facts, "complete", 2, 0),
    expect("emoji-zwj-chain", Admission, "refuse emoji@1", 2, 0),
    expect("emoji-zwj-chain", Prose, "refuse invisibles@1", 1, 0),
    expect("emoji-zwj-chain", Label, "refuse repertoire@1", 2, 0),
    expect("emoji-zwj-chain", Facts, "complete", 2, 0),
    expect("tag-run", Admission, "refuse tag-payloads@1", 0, 3),
    expect("tag-run", Prose, "refuse tag-payloads@1", 0, 2),
    expect("tag-run", Label, "refuse tag-payloads@1", 0, 3),
    expect("tag-run", Facts, "complete", 0, 3),
    expect("decomposed-e", Admission, "refuse non-nfc@1", 1, 2),
    expect("decomposed-e", Prose, "pass", 1, 1),
    expect("decomposed-e", Label, "pass", 1, 1),
    expect("decomposed-e", Facts, "complete", 1, 2),
    expect("hangul-jamo", Admission, "refuse non-nfc@1", 1, 0),
    expect("hangul-jamo", Prose, "pass", 0, 1),
    expect("hangul-jamo", Label, "refuse repertoire@1", 2, 0),
    expect("hangul-jamo", Facts, "complete", 1, 0),
    expect(
        "repeated-spaces",
        Admission,
        "refuse line-end-whitespace@1",
        0,
        3,
    ),
    expect("repeated-spaces", Prose, "pass", 0, 1),
    expect("repeated-spaces", Label, "pass", 0, 1),
    expect("repeated-spaces", Facts, "complete", 0, 3),
    // Admission: five rules match each CR, and the run is outer whitespace and a blank field.
    expect("cr-run", Admission, "refuse controls@1", 6, 2),
    expect("cr-run", Prose, "pass", 0, 1),
    expect("cr-run", Label, "pass", 0, 2),
    expect("cr-run", Facts, "complete", 6, 2),
    expect(
        "spaces-before-crs",
        Admission,
        "refuse line-end-whitespace@1",
        7,
        0,
    ),
    expect("spaces-before-crs", Prose, "pass", 2, 0),
    expect("spaces-before-crs", Label, "refuse line-breaks@1", 1, 0),
    expect("spaces-before-crs", Facts, "complete", 7, 0),
    expect("lines-before-zwsp", Admission, "refuse controls@1", 2, 4),
    expect("lines-before-zwsp", Prose, "pass", 0, 1),
    // label@1 trims the line feeds as outer whitespace and deletes the invisible.
    expect("lines-before-zwsp", Label, "pass", 0, 2),
    expect("lines-before-zwsp", Facts, "complete", 2, 4),
    expect(
        "precomposed-before-zwsp",
        Admission,
        "refuse invisibles@1",
        0,
        2,
    ),
    expect("precomposed-before-zwsp", Prose, "pass", 0, 1),
    expect("precomposed-before-zwsp", Label, "pass", 0, 1),
    expect("precomposed-before-zwsp", Facts, "complete", 0, 2),
    expect(
        "spaces-before-zwsp",
        Admission,
        "refuse repeated-spaces@1",
        0,
        3,
    ),
    expect("spaces-before-zwsp", Prose, "pass", 0, 2),
    expect("spaces-before-zwsp", Label, "pass", 0, 2),
    expect("spaces-before-zwsp", Facts, "complete", 0, 3),
    expect(
        "cyrillic-before-zwsp",
        Admission,
        "refuse invisibles@1",
        0,
        2,
    ),
    expect("cyrillic-before-zwsp", Prose, "pass", 0, 1),
    expect("cyrillic-before-zwsp", Label, "refuse repertoire@1", 1, 0),
    expect("cyrillic-before-zwsp", Facts, "complete", 0, 2),
    expect("arabic-before-zwsp", Admission, "refuse invisibles@1", 0, 2),
    expect("arabic-before-zwsp", Prose, "pass", 0, 1),
    expect("arabic-before-zwsp", Label, "refuse repertoire@1", 1, 0),
    expect("arabic-before-zwsp", Facts, "complete", 0, 2),
    expect("cjk-before-zwsp", Admission, "refuse invisibles@1", 0, 2),
    expect("cjk-before-zwsp", Prose, "pass", 0, 1),
    expect("cjk-before-zwsp", Label, "refuse repertoire@1", 1, 0),
    expect("cjk-before-zwsp", Facts, "complete", 0, 2),
    expect("hangul-before-zwsp", Admission, "refuse invisibles@1", 0, 2),
    expect("hangul-before-zwsp", Prose, "pass", 0, 1),
    expect("hangul-before-zwsp", Label, "refuse repertoire@1", 1, 0),
    expect("hangul-before-zwsp", Facts, "complete", 0, 2),
    expect(
        "devanagari-before-zwsp",
        Admission,
        "refuse invisibles@1",
        0,
        2,
    ),
    expect("devanagari-before-zwsp", Prose, "pass", 0, 1),
    expect("devanagari-before-zwsp", Label, "refuse repertoire@1", 1, 0),
    expect("devanagari-before-zwsp", Facts, "complete", 0, 2),
];

/// The compiled entry points.
struct Engine {
    admission: Policy,
    prose: Policy,
    label: Policy,
    facts: InspectionRequest,
}

impl Engine {
    fn new() -> Self {
        let edition = Edition::U18_0_2026;
        let mut builder = PolicyBuilder::new(edition).repertoire(Repertoire::unrestricted());
        for &rule in RuleId::ALL {
            builder = builder.action(rule, Action::Reject);
        }
        let field = |preset, repertoire| {
            PolicyBuilder::new(edition)
                .preset(preset)
                .repertoire(repertoire)
                .build()
                .unwrap()
        };
        Self {
            admission: builder.build().unwrap(),
            prose: field(PresetId::PROSE_V1, Repertoire::unrestricted()),
            label: field(
                PresetId::LABEL_V1,
                Repertoire::packs(PackSet::single(PackId::LATIN_TEXT_V1)),
            ),
            facts: InspectionRequest::new(edition)
                .unwrap()
                .detail(DetailRequest::NONE.occurrences(usize::MAX, 4)),
        }
    }

    /// Run `entry` on `input` within `caps` and describe the result as `verdict count`.
    /// Admission keeps a refusal's diagnostic, the refused text, as well as its counts.
    fn run(&self, entry: Entry, input: Input<'_>, caps: Options) -> (String, u64) {
        let profile = match entry {
            Entry::Admission => &self.admission,
            Entry::Prose => &self.prose,
            Entry::Label => &self.label,
            Entry::Facts => {
                return match inspect(input, &self.facts, &caps) {
                    Ok(InspectionOutcome::Complete(inspection)) => {
                        let matches = inspection
                            .features()
                            .iter()
                            .filter(|feature| matches!(feature.kind(), FeatureKind::Rule(_)))
                            .map(|feature| feature.count())
                            .sum();
                        ("complete".to_owned(), matches)
                    }
                    other => (format!("{other:?}"), 0),
                };
            }
        };
        match profile.admit(input, &caps.with_diagnostic(true)) {
            Ok(text_policy::Admission::Pass(accepted)) => {
                ("pass".to_owned(), accepted.repairs().len() as u64)
            }
            Ok(text_policy::Admission::Refuse(refused)) => {
                let first = match refused.violations()[0].reason().subject() {
                    Subject::Rule(rule) => rule.as_str().to_owned(),
                    Subject::Repertoire => "repertoire@1".to_owned(),
                    other => format!("{other:?}"),
                };
                (format!("refuse {first}"), refused.total())
            }
            Err(error) => (format!("error: {error}"), 0),
        }
    }
}

/// One size's measurement.
#[derive(Clone, Copy)]
struct Sample {
    cpu: Option<Duration>,
    peak: u64,
    total: u64,
}

/// Run `entry` on `text` once, check its result, and count its heap use and CPU time.
fn measure(
    engine: &Engine,
    class: &Class,
    entry: Entry,
    encoding: Encoding,
    bytes: usize,
    text: &Text,
) -> Sample {
    let input = text.input();
    let caps = encoding.caps();
    let start = thread_cpu();
    HEAP.with(|cell| {
        cell.set(Heap {
            active: true,
            ..Heap::default()
        });
    });
    let (verdict, count) = engine.run(entry, input, caps);
    let heap = HEAP.with(|cell| {
        let heap = cell.get();
        cell.set(Heap::default());
        heap
    });
    let cpu = thread_cpu()
        .zip(start)
        .map(|(end, start)| end.saturating_sub(start));
    let expected = EXPECTED
        .iter()
        .find(|e| e.class == class.name && e.entry == entry)
        .unwrap();
    let units = class.units(bytes) as u64;
    assert_eq!(
        (verdict.as_str(), count),
        (
            expected.verdict,
            (expected.per_unit * units)
                .checked_add_signed(expected.offset)
                .unwrap()
        ),
        "{} {} {} at {bytes} bytes ({units} units): result differs",
        class.name,
        entry.name(),
        encoding.name(),
    );
    Sample {
        cpu,
        peak: heap.peak,
        total: heap.total,
    }
}

/// How much n log n grows from `from` to `to` bytes.
fn n_log_n_growth(from: usize, to: usize) -> f64 {
    let (from, to) = (from as f64, to as f64);
    (to * to.log2()) / (from * from.log2())
}

/// Slack over n log n for counted heap bytes, which vary only with allocator rounding.
const HEAP_SLACK: f64 = 1.2;
/// Slack over n log n for CPU time, which varies with load.
const CPU_SLACK: f64 = 1.6;

/// A series of sizes doubling from `first`, measured with the best of `runs` CPU times.
struct Series {
    sizes: Vec<usize>,
    samples: Vec<Sample>,
}

fn measure_series(
    engine: &Engine,
    class: &Class,
    entry: Entry,
    encoding: Encoding,
    sizes: &[usize],
    runs: usize,
) -> Series {
    let texts: Vec<Text> = sizes
        .iter()
        .map(|&bytes| class.text(bytes, encoding))
        .collect();
    let mut samples: Vec<Option<Sample>> = vec![None; sizes.len()];
    // Take the sizes in turn so a change in load affects them alike.
    for _ in 0..runs {
        for ((slot, &bytes), text) in samples.iter_mut().zip(sizes).zip(&texts) {
            let sample = measure(engine, class, entry, encoding, bytes, text);
            *slot = Some(match *slot {
                Some(best) => Sample {
                    cpu: best.cpu.zip(sample.cpu).map(|(a, b)| a.min(b)),
                    ..sample
                },
                None => sample,
            });
        }
    }
    Series {
        sizes: sizes.to_vec(),
        samples: samples.into_iter().map(Option::unwrap).collect(),
    }
}

impl Series {
    /// Growth violations: each doubling for heap and CPU, and the whole series for CPU.
    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        let pairs = self.sizes.windows(2).zip(self.samples.windows(2));
        for (sizes, samples) in pairs {
            let bound = n_log_n_growth(sizes[0], sizes[1]);
            for (what, from, to) in [
                ("peak heap", samples[0].peak, samples[1].peak),
                ("heap allocated", samples[0].total, samples[1].total),
            ] {
                // Fixed allocations below 64 KiB are not growth.
                let ratio = to.max(65_536) as f64 / from.max(65_536) as f64;
                if ratio > bound * HEAP_SLACK {
                    found.push(format!(
                        "{what} grew {ratio:.2}x from {} to {} bytes (limit {:.2}x)",
                        sizes[0],
                        sizes[1],
                        bound * HEAP_SLACK
                    ));
                }
            }
            if let (Some(from), Some(to)) = (samples[0].cpu, samples[1].cpu) {
                let ratio = to.as_secs_f64() / from.as_secs_f64().max(1e-4);
                if ratio > bound * CPU_SLACK {
                    found.push(format!(
                        "CPU time grew {ratio:.2}x from {} to {} bytes (limit {:.2}x)",
                        sizes[0],
                        sizes[1],
                        bound * CPU_SLACK
                    ));
                }
            }
        }
        let (first, last) = (self.samples[0], self.samples[self.samples.len() - 1]);
        if let (Some(from), Some(to)) = (first.cpu, last.cpu) {
            let bound = n_log_n_growth(self.sizes[0], self.sizes[self.sizes.len() - 1]);
            let ratio = to.as_secs_f64() / from.as_secs_f64().max(1e-4);
            if ratio > bound * CPU_SLACK {
                found.push(format!(
                    "CPU time grew {ratio:.1}x over the series (limit {:.1}x)",
                    bound * CPU_SLACK
                ));
            }
        }
        found
    }

    fn describe(&self) -> String {
        let mut line = String::new();
        for (bytes, sample) in self.sizes.iter().zip(&self.samples) {
            let cpu = sample.cpu.map_or_else(
                || "-".to_owned(),
                |cpu| format!("{:.1} ms", cpu.as_secs_f64() * 1e3),
            );
            let _ = write!(
                line,
                "  {bytes}: {cpu}, peak {:.1} MiB",
                sample.peak as f64 / 1_048_576.0
            );
        }
        line
    }
}

/// Measure every class, entry and encoding over `sizes` and check growth, measuring a failing
/// series again up to twice. Returns every series.
fn check_growth(sizes: &[usize], runs: usize) -> Vec<(Entry, String, Series)> {
    let engine = Engine::new();
    let mut failures = Vec::new();
    let mut measured = Vec::new();
    let mut remeasured = Vec::new();
    for class in &CLASSES {
        for entry in ENTRIES {
            for encoding in ENCODINGS {
                let name = format!("{} {}", class.name, encoding.name());
                let mut series = measure_series(&engine, class, entry, encoding, sizes, runs);
                let mut attempt = 1;
                while !series.violations().is_empty() && attempt < 3 {
                    remeasured.push(format!(
                        "{name} {}: {}",
                        entry.name(),
                        series.violations().join("; ")
                    ));
                    attempt += 1;
                    series = measure_series(&engine, class, entry, encoding, sizes, runs * 2);
                }
                let violations = series.violations();
                if !violations.is_empty() {
                    failures.push(format!(
                        "{name} {}: {}\n{}",
                        entry.name(),
                        violations.join("; "),
                        series.describe()
                    ));
                }
                measured.push((entry, name, series));
            }
        }
    }
    if thread_cpu().is_none() {
        eprintln!("CPU time checks skipped: /proc/thread-self/schedstat is not available");
    }
    for line in &remeasured {
        eprintln!("measured again after {line}");
    }
    assert!(
        failures.is_empty(),
        "growth beyond n log n after three measurements:\n{}",
        failures.join("\n")
    );
    measured
}

#[test]
fn worst_case_growth() {
    check_growth(&[4_096, 8_192, 16_384, 32_768], 3);
}

/// Guard chunked `AdmitStream` and `ReviewStream` against super-linear mid-word re-entry when a
/// single long ASCII word (`"d"*N + "u"`) spans multiple 1 KiB chunks.
#[test]
fn chunked_stream_long_word_growth() {
    use text_policy::inspection::review::{Medium, ReviewOutcome, ReviewRequest, ReviewStream};
    use text_policy::stream::{AdmitStream, StreamAdmission, StreamEncoding, StreamOptions};

    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .build()
        .unwrap();
    let req = ReviewRequest::new(Edition::U18_0_2026, Medium::File).unwrap();
    let sizes = [4_096usize, 8_192, 16_384, 32_768];
    let chunk_bytes = 1_024usize;
    let runs = 3usize;

    for target in ["admit_stream", "review_stream"] {
        let mut samples: Vec<Option<Sample>> = vec![None; sizes.len()];
        let texts: Vec<String> = sizes
            .iter()
            .map(|&n| {
                let mut s = "d".repeat(n - 1);
                s.push('u');
                s
            })
            .collect();
        for _ in 0..runs {
            for ((slot, &n), text) in samples.iter_mut().zip(&sizes).zip(&texts) {
                let start = thread_cpu();
                HEAP.with(|cell| {
                    cell.set(Heap {
                        active: true,
                        ..Heap::default()
                    });
                });
                match target {
                    "admit_stream" => {
                        let mut out_len = 0usize;
                        let mut sink = |chunk: &str| -> Result<(), text_policy::OperationError> {
                            out_len += chunk.len();
                            Ok(())
                        };
                        let mut stream = AdmitStream::new(
                            &policy,
                            StreamEncoding::Utf8,
                            StreamOptions::new(),
                            &mut sink,
                        );
                        for chunk in text.as_bytes().chunks(chunk_bytes) {
                            stream.feed(chunk).unwrap();
                        }
                        assert!(matches!(stream.finish().unwrap(), StreamAdmission::Pass(_)));
                        assert_eq!(out_len, n);
                    }
                    _ => {
                        let opts = Options::for_max_input(n as u64);
                        let mut stream = ReviewStream::new(req, StreamEncoding::Utf8, opts);
                        for chunk in text.as_bytes().chunks(chunk_bytes) {
                            stream.feed(chunk).unwrap();
                        }
                        match stream.finish().unwrap() {
                            ReviewOutcome::Complete(review) => {
                                assert_eq!(review.counts().bytes, n);
                            }
                            other @ ReviewOutcome::InvalidEncoding(..) => {
                                panic!("unexpected review outcome: {other:?}")
                            }
                        }
                    }
                }
                let heap = HEAP.with(|cell| {
                    let h = cell.get();
                    cell.set(Heap::default());
                    h
                });
                let cpu = thread_cpu()
                    .zip(start)
                    .map(|(end, start)| end.saturating_sub(start));
                let sample = Sample {
                    cpu,
                    peak: heap.peak,
                    total: heap.total,
                };
                *slot = Some(match *slot {
                    Some(best) => Sample {
                        cpu: best.cpu.zip(sample.cpu).map(|(a, b)| a.min(b)),
                        ..sample
                    },
                    None => sample,
                });
            }
        }
        let series = Series {
            sizes: sizes.to_vec(),
            samples: samples.into_iter().map(Option::unwrap).collect(),
        };
        let violations = series.violations();
        assert!(
            violations.is_empty(),
            "chunked {target} long-word growth beyond n log n:\n{}\n{}",
            violations.join("\n"),
            series.describe()
        );
    }
}

/// CPU and peak heap ceilings at 512 KiB: about four times the CPU time measured in release at
/// low load, and 1.5 times the heap peaks, which load does not change. A quadratic step costs
/// minutes.
const CEILINGS: [(Entry, Duration, u64); 4] = [
    (Entry::Admission, Duration::from_millis(600), 9 << 20),
    (Entry::Prose, Duration::from_millis(400), 37 << 20),
    (Entry::Label, Duration::from_millis(400), 20 << 20),
    (Entry::Facts, Duration::from_millis(500), 9 << 20),
];

#[test]
#[ignore = "about 20 s in release; scripts/gate.sh --full runs it"]
fn worst_case_at_the_cap() {
    let measured = check_growth(&[65_536, 131_072, 262_144, 524_288], 3);
    let mut report = String::from("At 524,288 bytes (best CPU time of three runs, peak heap):\n");
    let mut failures = Vec::new();
    for (entry, cpu_ceiling, heap_ceiling) in CEILINGS {
        let mut worst_cpu = (Duration::ZERO, "");
        let mut worst_heap = (0, "");
        for (_, class, series) in measured.iter().filter(|(e, _, _)| *e == entry) {
            let sample = series.samples[series.samples.len() - 1];
            if let Some(cpu) = sample.cpu
                && cpu > worst_cpu.0
            {
                worst_cpu = (cpu, class.as_str());
            }
            if sample.peak > worst_heap.0 {
                worst_heap = (sample.peak, class.as_str());
            }
        }
        let _ = writeln!(
            report,
            "  {:16} CPU {:6.1} ms ({}; ceiling {} ms), heap {:5.1} MiB ({}; ceiling {} MiB)",
            entry.name(),
            worst_cpu.0.as_secs_f64() * 1e3,
            worst_cpu.1,
            cpu_ceiling.as_millis(),
            worst_heap.0 as f64 / 1_048_576.0,
            worst_heap.1,
            heap_ceiling >> 20,
        );
        if worst_cpu.0 > cpu_ceiling || worst_heap.0 > heap_ceiling {
            failures.push(entry.name());
        }
    }
    eprint!("{report}");
    assert!(failures.is_empty(), "over the ceiling: {failures:?}");
}

/// Two classes of the storage-density check beyond the suite's own, each another white-space
/// character before every CR: a no-break space is the densest as native UTF-16.
const DENSITY_CLASSES: [Class; 2] = [
    Class {
        name: "nbsp-before-crs",
        prefix: "a",
        unit: "\u{A0}\r",
        suffix: "a",
    },
    Class {
        name: "tabs-before-crs",
        prefix: "a",
        unit: "\t\r",
        suffix: "a",
    },
];

/// The densest class in each encoding, the one the measured costs name.
const DENSEST: [(Encoding, &str); 2] = [
    (Encoding::Utf8, "spaces-before-crs"),
    (Encoding::Utf16, "nbsp-before-crs"),
];

impl Text {
    /// The bytes the input cap counts: two per UTF-16 code unit.
    fn input_bytes(&self) -> u64 {
        match self {
            Self::Utf8(text) => text.len() as u64,
            Self::Utf16(units) => 2 * units.len() as u64,
        }
    }
}

/// Every repairable rule repairing and every other rule refusing: the policy that needs the most
/// mandatory storage.
fn repair_everything() -> Policy {
    let edition = Edition::U18_0_2026;
    let mut builder = PolicyBuilder::new(edition).repertoire(Repertoire::unrestricted());
    for &rule in RuleId::ALL {
        let action = if rule.repair_impact().is_some() {
            Action::Repair
        } else {
            Action::Reject
        };
        builder = builder.action(rule, action);
    }
    builder.build().unwrap()
}

/// Whether `policy` completes on `input` with `storage` bytes of mandatory working storage.
fn completes(policy: &Policy, input: Input<'_>, caps: Options, storage: u64) -> bool {
    match policy.admit(input, &caps.with_storage_bytes(storage)) {
        Ok(_) => true,
        Err(text_policy::OperationError::Capacity {
            resource: text_policy::Resource::Storage,
            ..
        }) => false,
        Err(error) => panic!("{error}"),
    }
}

/// The smallest storage cap, to within 64 bytes and rounded up, under which `policy` completes.
fn storage_needed(policy: &Policy, input: Input<'_>, caps: Options) -> u64 {
    let (mut low, mut high) = (0, caps.storage_bytes());
    assert!(
        completes(policy, input, caps, high),
        "over the default storage cap"
    );
    while high - low > 64 {
        let mid = low + (high - low) / 2;
        if completes(policy, input, caps, mid) {
            high = mid;
        } else {
            low = mid;
        }
    }
    high
}

/// Mandatory storage per input byte at 512 KiB, the figures of the measured costs: for each
/// encoding, the smallest storage cap under which the densest class completes under the policy
/// that repairs every repairable rule, found by bisection and within the default cap. Every
/// other class, under that policy and the three admission entry points of the suite, completes
/// within the same storage per input byte, so the named class is the densest.
#[test]
#[ignore = "about 20 s in release; scripts/gate.sh --full runs it"]
fn storage_density_at_the_cap() {
    let engine = Engine::new();
    let policies = [
        ("repair-everything", repair_everything()),
        (Entry::Admission.name(), engine.admission),
        (Entry::Prose.name(), engine.prose),
        (Entry::Label.name(), engine.label),
    ];
    let bytes = usize::try_from(OPERATIONAL_CAP).unwrap();
    let mut report = String::from("Mandatory storage at 524,288 bytes:\n");
    for (encoding, densest) in DENSEST {
        let caps = encoding.caps();
        let classes = || CLASSES.iter().chain(&DENSITY_CLASSES);
        let class = classes().find(|class| class.name == densest).unwrap();
        let text = class.text(bytes, encoding);
        // Under single-pass streaming admission, `repair-everything` refuses `spaces-before-crs`
        // at Candidate (`line-breaks@1=reject`) and prunes output/ledger storage, while `prose@1:any`
        // accepts it and builds both; take the peak density across the tested policies on `densest`.
        let need = policies
            .iter()
            .map(|(_, policy)| storage_needed(policy, text.input(), caps))
            .max()
            .unwrap();
        let _ = writeln!(
            report,
            "  {:6} {densest}: {need} bytes, {:.1} per input byte (default cap {:.1} per input byte)",
            encoding.name(),
            need as f64 / text.input_bytes() as f64,
            caps.storage_bytes() as f64 / text.input_bytes() as f64,
        );
        for class in classes() {
            let other = class.text(bytes, encoding);
            let allowed = u64::try_from(
                (u128::from(need) * u128::from(other.input_bytes()))
                    .div_ceil(u128::from(text.input_bytes())),
            )
            .unwrap();
            for (name, policy) in &policies {
                assert!(
                    completes(policy, other.input(), caps, allowed),
                    "{} {} under {name} needs more storage per input byte than {densest}",
                    encoding.name(),
                    class.name,
                );
            }
        }
    }
    eprint!("{report}");
}
