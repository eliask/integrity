//! Bounded native `review@1` worst-case and delayed-snapshot regression tests.
//!
//! Covers all 18 input classes from `browser-extension/tests/worst-case.mjs` (the 14 shared
//! repeated-unit classes plus its 4 many-character classes) up to the extension's 524,288 UTF-16
//! unit cap, checking structural location invariants at every size and exact `AT_CAP`
//! expectations recorded with the pre-step-5 `Classifier::run` implementation. Also tests all
//! sibling delayed-snapshot failure patterns found alongside the emoji ZWJ chain defect.
#![cfg(all(
    feature = "edition-u18",
    feature = "anatomy",
    feature = "scalar-names",
    feature = "emoji-data",
    feature = "ivd-data"
))]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::fmt::Write as _;
use std::ops::Range;
use std::time::Instant;

use text_policy::inspection::review::{
    Medium, Reason, Review, ReviewOutcome, ReviewRequest, ReviewStream, review,
};
use text_policy::{Edition, Input, Options};

const EDITION: Edition = Edition::U18_0_2026;
const MAX_UNITS: usize = 524_288;
const SHOWN: usize = 64;

enum ClassSpec {
    Repeat {
        name: &'static str,
        prefix: &'static str,
        unit: &'static str,
        suffix: &'static str,
    },
    Fill {
        name: &'static str,
        ranges: &'static [(u32, u32)],
        prefix_a: bool,
    },
}

impl ClassSpec {
    const fn name(&self) -> &'static str {
        match *self {
            Self::Repeat { name, .. } | Self::Fill { name, .. } => name,
        }
    }

    fn build(&self, units: usize) -> (String, Vec<u16>) {
        match *self {
            Self::Repeat {
                prefix,
                unit,
                suffix,
                ..
            } => {
                let prefix_units = prefix.encode_utf16().count();
                let unit_units = unit.encode_utf16().count();
                let suffix_units = suffix.encode_utf16().count();
                let avail = units.saturating_sub(prefix_units + suffix_units);
                let repeats = (avail / unit_units).max(1);
                let mut text = String::with_capacity(
                    prefix.len() + unit.len().saturating_mul(repeats) + suffix.len(),
                );
                text.push_str(prefix);
                for _ in 0..repeats {
                    text.push_str(unit);
                }
                text.push_str(suffix);
                let utf16: Vec<u16> = text.encode_utf16().collect();
                (text, utf16)
            }
            Self::Fill {
                ranges, prefix_a, ..
            } => {
                let mut pattern = String::new();
                for &(from, to) in ranges {
                    for cp in from..=to {
                        if let Some(ch) = char::from_u32(cp) {
                            if prefix_a {
                                pattern.push('a');
                            }
                            pattern.push(ch);
                        }
                    }
                }
                let mut utf16 = Vec::with_capacity(units + 2);
                let pat_u16: Vec<u16> = pattern.encode_utf16().collect();
                while utf16.len() < units {
                    let need = units - utf16.len();
                    let take = need.min(pat_u16.len());
                    utf16.extend_from_slice(&pat_u16[..take]);
                }
                if utf16
                    .last()
                    .is_some_and(|&u| (0xD800..=0xDBFF).contains(&u))
                {
                    utf16.pop();
                }
                let text = String::from_utf16(&utf16).expect("valid UTF-16 fill");
                (text, utf16)
            }
        }
    }
}

const CLASSES: [ClassSpec; 18] = [
    ClassSpec::Repeat {
        name: "mark-run",
        prefix: "a",
        unit: "\u{0301}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "unsorted-marks",
        prefix: "a",
        unit: "\u{0301}\u{0316}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "zwsp-every-char",
        prefix: "",
        unit: "\u{200B}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "nbsp-repairs",
        prefix: "",
        unit: "a\u{00A0}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "crlf-lines",
        prefix: "",
        unit: "a\r\n",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "trailing-spaces",
        prefix: "",
        unit: "a \n",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "mixed-script-word",
        prefix: "",
        unit: "a\u{0430}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "rlo-runs",
        prefix: "",
        unit: "\u{202E}a",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "emoji-zwj-chain",
        prefix: "",
        unit: "\u{1F468}\u{200D}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "tag-run",
        prefix: "",
        unit: "\u{E0061}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "decomposed-e",
        prefix: "",
        unit: "e\u{0301} ",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "hangul-jamo",
        prefix: "",
        unit: "\u{1100}\u{1161}",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "repeated-spaces",
        prefix: "a",
        unit: " ",
        suffix: "",
    },
    ClassSpec::Repeat {
        name: "spaces-before-crs",
        prefix: "a",
        unit: " \r",
        suffix: "a",
    },
    ClassSpec::Fill {
        name: "distinct-ideographs",
        ranges: &[(0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0x20000, 0x2A6DF)],
        prefix_a: false,
    },
    ClassSpec::Fill {
        name: "distinct-common",
        ranges: &[(0x2000, 0x2BFF), (0x1D400, 0x1D7FF), (0x1F000, 0x1FBFF)],
        prefix_a: false,
    },
    ClassSpec::Fill {
        name: "distinct-supplementary",
        ranges: &[(0x10000, 0x4FFFF)],
        prefix_a: false,
    },
    ClassSpec::Fill {
        name: "distinct-marks",
        ranges: &[
            (0x0300, 0x036F),
            (0x1AB0, 0x1AFF),
            (0x1DC0, 0x1DFF),
            (0x20D0, 0x20FF),
            (0xFE20, 0xFE2F),
            (0xE0100, 0xE01EF),
        ],
        prefix_a: true,
    },
];

/// Verbatim `AT_CAP` expectations from `browser-extension/tests/worst-case.mjs`.
const AT_CAP: [(&str, &str); 18] = [
    ("mark-run", "attention excessive-marks=1"),
    ("unsorted-marks", "attention excessive-marks=1"),
    ("zwsp-every-char", "attention zero-width-space=524288"),
    ("nbsp-repairs", "clear space-variant=262144"),
    ("crlf-lines", "clear line-ending=174762"),
    (
        "trailing-spaces",
        "clear outer-whitespace=1 line-end-whitespace=174761",
    ),
    ("mixed-script-word", "attention mixed-script-word=1"),
    ("rlo-runs", "attention direction-override=262144"),
    ("emoji-zwj-chain", "attention joiner=174762 emoji=174762"),
    ("tag-run", "attention tag-payload=1"),
    ("decomposed-e", "clear not-nfc=174762 outer-whitespace=1"),
    ("hangul-jamo", "clear not-nfc=262144"),
    ("repeated-spaces", "clear repeated-spaces=1"),
    (
        "spaces-before-crs",
        "attention lone-carriage-return=262143 line-end-whitespace=262143",
    ),
    ("distinct-ideographs", "clear"),
    (
        "distinct-common",
        "attention direction-override=94 direction-embedding=94 direction-isolate=141 direction-terminator=94 joiner=141 zero-width-space=47 invisible=517 styled-letter=48917 detached-mark=47 unassigned=23833 separator=94 direction-mark=94 typography=19071 emoji=54955 not-nfc=188 space-variant=611 hyphen-variant=94",
    ),
    (
        "distinct-supplementary",
        "attention invisible=28 mixed-script-word=6 styled-letter=1303 blank-substitute=1 detached-mark=64 excessive-marks=33 unassigned=145355 typography=196 emoji=1133 not-nfc=8",
    ),
    (
        "distinct-marks",
        "attention variation-selectors=92416 invisible=386 unassigned=11580 not-nfc=7720",
    ),
];

fn describe(rev: &Review) -> String {
    let mut out = String::from(rev.outcome().id());
    for (reason, count) in rev.reason_counts() {
        let _ = write!(out, " {}={count}", reason.id());
    }
    out
}

fn assert_location_invariants_utf8(label: &str, rev: &Review, text: &str) {
    let len = text.len();
    for loc in rev.locations().items() {
        assert!(
            loc.line() >= 1 && loc.column() >= 1,
            "{label}: bad line/col"
        );
        let range = loc.location();
        assert!(
            range.start < range.end && range.end <= len,
            "{label}: bad utf8 span {range:?} (len {len}) for {:?}",
            loc.reason()
        );
        let slice = text.get(range.clone()).unwrap_or_else(|| {
            panic!(
                "{label}: span {range:?} not on UTF-8 boundary for {:?}",
                loc.reason()
            )
        });
        let total = loc.scalars().total();
        let kept = loc.scalars().items();
        assert_eq!(
            kept.len(),
            usize::try_from(total).unwrap_or(usize::MAX).min(8),
            "{label}: kept scalar count mismatch for {:?} at {range:?}",
            loc.reason()
        );
        let actual_count = slice.chars().count() as u64;
        assert_eq!(
            actual_count,
            total,
            "{label}: span scalar count {actual_count} != {total} for {:?} at {range:?}",
            loc.reason()
        );
        for (idx, (&got, want)) in kept.iter().zip(slice.chars()).enumerate() {
            assert_eq!(
                got,
                want,
                "{label}: scalar[{idx}] mismatch for {:?} at {range:?}",
                loc.reason()
            );
        }
    }
}

fn assert_location_invariants_utf16(label: &str, rev: &Review, units: &[u16]) {
    let len = units.len();
    for loc in rev.locations().items() {
        assert!(
            loc.line() >= 1 && loc.column() >= 1,
            "{label}: bad line/col"
        );
        let range = loc.location();
        assert!(
            range.start < range.end && range.end <= len,
            "{label}: bad utf16 span {range:?} (len {len}) for {:?}",
            loc.reason()
        );
        let slice = String::from_utf16(&units[range.clone()]).unwrap_or_else(|e| {
            panic!(
                "{label}: span {range:?} invalid UTF-16 ({e}) for {:?}",
                loc.reason()
            )
        });
        let total = loc.scalars().total();
        let kept = loc.scalars().items();
        assert_eq!(
            kept.len(),
            usize::try_from(total).unwrap_or(usize::MAX).min(8),
            "{label}: kept scalar count mismatch for {:?} at {range:?}",
            loc.reason()
        );
        let actual_count = slice.chars().count() as u64;
        assert_eq!(
            actual_count,
            total,
            "{label}: span scalar count {actual_count} != {total} for {:?} at {range:?}",
            loc.reason()
        );
        for (idx, (&got, want)) in kept.iter().zip(slice.chars()).enumerate() {
            assert_eq!(
                got,
                want,
                "{label}: scalar[{idx}] mismatch for {:?} at {range:?}",
                loc.reason()
            );
        }
    }
}

fn review_request() -> ReviewRequest {
    ReviewRequest::new(EDITION, Medium::String)
        .expect("request")
        .shown(SHOWN)
}

fn run_ladder(sizes: &[usize], check_at_cap: bool) {
    let req = review_request();
    let opts16 = Options::for_max_input((MAX_UNITS * 2) as u64);
    // BMP scalars >= U+0800 take 3 UTF-8 bytes per UTF-16 code unit (e.g. 524,288 U+200B = 1.5 MiB).
    let opts8 = Options::for_max_input((MAX_UNITS * 3) as u64);
    for spec in &CLASSES {
        let name = spec.name();
        for &size in sizes {
            assert!(size <= MAX_UNITS, "size {size} exceeds MAX_UNITS");
            let (text, utf16) = spec.build(size);
            let t0 = Instant::now();
            let ReviewOutcome::Complete(rev16) =
                review(Input::Utf16Units(&utf16), &req, &opts16).expect("utf16 review failed")
            else {
                panic!("{name} utf16 at {size}: unexpected invalid encoding");
            };
            let dt16 = t0.elapsed();
            let t1 = Instant::now();
            let ReviewOutcome::Complete(rev8) =
                review(Input::Str(&text), &req, &opts8).expect("utf8 review failed")
            else {
                panic!("{name} utf8 at {size}: unexpected invalid encoding");
            };
            let dt8 = t1.elapsed();

            let label = format!("{name}@{size}");
            assert_location_invariants_utf16(&format!("{label}:utf16"), &rev16, &utf16);
            assert_location_invariants_utf8(&format!("{label}:utf8"), &rev8, &text);
            let desc16 = describe(&rev16);
            let desc8 = describe(&rev8);
            assert_eq!(desc16, desc8, "{label}: utf16 vs utf8 mismatch");

            if check_at_cap && size == MAX_UNITS {
                let expected = AT_CAP
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|&(_, v)| v)
                    .expect("missing AT_CAP entry");
                assert_eq!(desc16, expected, "{label}: AT_CAP mismatch (utf16)");
                assert_eq!(desc8, expected, "{label}: AT_CAP mismatch (utf8)");
            }
            if check_at_cap {
                eprintln!(
                    "  {name:22} {size:7} units  utf16={:6.1} ms  utf8={:6.1} ms  {desc16}",
                    dt16.as_secs_f64() * 1e3,
                    dt8.as_secs_f64() * 1e3
                );
            }
        }
    }
}

#[test]
fn review_worst_case_small_ladder() {
    run_ladder(&[1_024, 4_096, 16_384, 32_768], false);
}

#[test]
#[ignore = "reviews all 18 classes up to 524,288 UTF-16 units; run in release with timeout"]
fn review_worst_case_at_the_cap() {
    run_ladder(
        &[MAX_UNITS / 8, MAX_UNITS / 4, MAX_UNITS / 2, MAX_UNITS],
        true,
    );
}

fn splits_fixed(len: usize, step: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < len {
        let end = at.saturating_add(step).min(len);
        out.push(at..end);
        at = end;
    }
    out
}

fn splits_grapheme(text: &str) -> Vec<Range<usize>> {
    let mut boundaries = EDITION.unicode().grapheme_boundaries();
    let mut out = Vec::new();
    let mut start = 0;
    let mut first = true;
    for (at, ch) in text.char_indices() {
        if boundaries.starts_cluster(ch) {
            if !first {
                out.push(start..at);
            }
            start = at;
            first = false;
        }
    }
    if !text.is_empty() {
        out.push(start..text.len());
    }
    out
}

fn check_stream_case(label: &str, text: &str, expected_desc: Option<&str>) -> Review {
    let req = review_request();
    let opts = Options::for_max_input((text.len() as u64).max(1 << 16));
    let ReviewOutcome::Complete(base) =
        review(Input::Str(text), &req, &opts).unwrap_or_else(|e| panic!("{label}: {e}"))
    else {
        panic!("{label}: unexpected invalid encoding");
    };
    assert_location_invariants_utf8(label, &base, text);
    if let Some(exp) = expected_desc {
        assert_eq!(describe(&base), exp, "{label}: unexpected summary");
    }
    let bytes = text.as_bytes();
    for (strat, splits) in [
        ("1-byte", splits_fixed(bytes.len(), 1)),
        ("7-byte", splits_fixed(bytes.len(), 7)),
        ("grapheme", splits_grapheme(text)),
    ] {
        let mut stream = ReviewStream::utf8(req, opts);
        for range in splits {
            stream.feed(&bytes[range]).expect("feed");
        }
        let ReviewOutcome::Complete(got) = stream.finish().expect("finish") else {
            panic!("{label} ({strat}): unexpected invalid encoding");
        };
        assert_eq!(got, base, "{label} ({strat}): chunk mismatch");
    }
    base
}

#[test]
fn review_delayed_snap_regression_classes() {
    // 1. Emoji ZWJ chains (1..=20 and 100), double ZWJ, non-RGI tail, skin tone, and distinct chain.
    for n in (1..=20).chain([100]) {
        let s = "\u{1F468}\u{200D}".repeat(n);
        let expected = format!("attention joiner={n} emoji={n}");
        let rev = check_stream_case(&format!("emoji_zwj_{n}"), &s, Some(&expected));
        let first_emoji = rev
            .locations()
            .items()
            .iter()
            .find(|l| l.reason() == Reason::Emoji)
            .expect("emoji location");
        assert_eq!(first_emoji.location(), 0..4, "emoji_zwj_{n}: first span");
        assert_eq!(
            first_emoji.scalars().items().len(),
            1,
            "emoji_zwj_{n}: first scalars"
        );
    }
    check_stream_case(
        "emoji_double_zwj_16",
        &format!("{}\u{200D}", "\u{1F468}\u{200D}".repeat(16)),
        Some("attention joiner=17 emoji=16"),
    );
    check_stream_case(
        "emoji_non_rgi_end_a",
        &format!("{}a", "\u{1F468}\u{200D}".repeat(17)),
        Some("attention joiner=17 emoji=17"),
    );
    check_stream_case(
        "emoji_skin_zwj_17",
        &"\u{1F468}\u{1F3FB}\u{200D}".repeat(17),
        Some("attention joiner=17 emoji=17"),
    );
    let mut distinct_chain = String::new();
    for cp in 0x1F600u32..0x1F632u32 {
        distinct_chain.push(char::from_u32(cp).expect("emoji"));
        distinct_chain.push('\u{200D}');
    }
    check_stream_case(
        "emoji_distinct_zwj_50",
        &distinct_chain,
        Some("attention joiner=50 emoji=50"),
    );

    // 2. Alternating Egyptian blank substitutes.
    check_stream_case(
        "egyp_alt_25",
        &"\u{13441}\u{13442}".repeat(25),
        Some("attention blank-substitute=50"),
    );
    check_stream_case(
        "egyp_alt_25_with_hieroglyph",
        &format!("{}\u{13000}", "\u{13441}\u{13442}".repeat(25)),
        Some("clear"),
    );

    // 3. Alternating ZWSP / WJ and win lookahead.
    check_stream_case(
        "zwsp_wj_alt_25",
        &"\u{200B}\u{2060}".repeat(25),
        Some("attention joiner=25 zero-width-space=25"),
    );
    check_stream_case(
        "thai_zwsp_wj_alt_25",
        &format!("\u{0E2A}{}\u{0E21}", "\u{200B}\u{2060}".repeat(25)),
        Some("attention joiner=25 zero-width-space=24"),
    );
    check_stream_case(
        "wj_then_zwsp_40",
        &format!("a\u{2060}\u{200B}{}b", "\u{2060}".repeat(40)),
        Some("attention joiner=41 zero-width-space=1"),
    );

    // 4. Alternating ZWNJ + ZWSP / WJ / combining mark (Latin and Arabic).
    check_stream_case(
        "zwnj_zwsp_alt_25",
        &format!("a{} ", "\u{200C}\u{200B}".repeat(25)),
        Some("attention joiner=25 zero-width-space=25 outer-whitespace=1"),
    );
    check_stream_case(
        "zwnj_wj_alt_25",
        &format!("a{} ", "\u{200C}\u{2060}".repeat(25)),
        Some("attention joiner=50 outer-whitespace=1"),
    );
    check_stream_case(
        "zwnj2_mark_alt_25",
        &format!("a{} ", "\u{200C}\u{200C}\u{0301}".repeat(25)),
        Some("attention joiner=50 outer-whitespace=1"),
    );
    check_stream_case(
        "arabic_zwnj_zwsp_25",
        &format!("\u{0628}{} ", "\u{200C}\u{200B}".repeat(25)),
        Some("attention joiner=25 zero-width-space=25 outer-whitespace=1"),
    );
    check_stream_case(
        "arabic_zwnj_wj_25",
        &format!("\u{0628}{} ", "\u{200C}\u{2060}".repeat(25)),
        Some("attention joiner=50 outer-whitespace=1"),
    );
    check_stream_case(
        "arabic_zwnj2_mark_25",
        &format!("\u{0628}{} ", "\u{200C}\u{200C}\u{0301}".repeat(25)),
        Some("attention joiner=50 outer-whitespace=1"),
    );

    // 5. Tag payloads adjacent to U+E0001 / U+E007F and broken flag sequences.
    check_stream_case(
        "tag_e0001_then_40",
        &format!("\u{E0001}{}", "\u{E0061}".repeat(40)),
        Some("attention tag-payload=1"),
    );
    check_stream_case(
        "tag_e007f_then_40",
        &format!("\u{E007F}{}", "\u{E0061}".repeat(40)),
        Some("attention tag-payload=1"),
    );
    check_stream_case(
        "flag_broken_40",
        &format!("\u{1F3F4}{}\u{E007F}", "\u{E0061}".repeat(40)),
        Some("attention tag-payload=1 emoji=1"),
    );

    // 6. MixedScriptWordsMachine UnspacedFork and ScalarPrefix clamping.
    let fork_inline = check_stream_case(
        "fork_b_inline",
        &format!("x\na\u{0E01}\u{3042}\u{3105}{} ", "\u{0E01}".repeat(40)),
        Some("attention mixed-script-word=1 outer-whitespace=1"),
    );
    let m1 = fork_inline
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::MixedScriptWord)
        .expect("mixed word");
    assert_eq!(m1.location(), 6..12);
    assert_eq!((m1.line(), m1.column()), (2, 3));
    assert_eq!(m1.scalars().total(), 2);
    assert!(m1.word().is_some());

    let fork_prev = check_stream_case(
        "fork_b_prev",
        &format!("x\na\u{0430}{} ", "\u{0E01}".repeat(90)),
        Some("attention mixed-script-word=1 outer-whitespace=1"),
    );
    let m2 = fork_prev
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::MixedScriptWord)
        .expect("mixed word");
    assert_eq!(m2.location(), 2..5);
    assert_eq!((m2.line(), m2.column()), (2, 1));
    assert_eq!(m2.scalars().total(), 2);
    let word = m2.word().expect("word letters");
    assert_eq!(word.majority().expect("majority").code(), "Latn");
    assert_eq!(word.odd().items().len(), 1);
    assert_eq!(word.odd().items()[0].scalar(), '\u{0430}');

    let digits = check_stream_case(
        "word_trailing_digits",
        "a\u{0430}123 ",
        Some("attention mixed-script-word=1 outer-whitespace=1"),
    );
    let m3 = digits
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::MixedScriptWord)
        .expect("mixed word");
    assert_eq!(m3.scalars().total(), 2);
    assert_eq!(m3.scalars().items().len(), 2);

    // 7. Regressions for the three pre-existing AT_CAP bugs in ReviewStream.
    check_stream_case(
        "nbsp_outer_ws_attaches",
        &"a\u{00A0}".repeat(10),
        Some("clear space-variant=10"),
    );
    check_stream_case(
        "nbsp_nl_repeated_spaces",
        "a\u{00A0}\n  ",
        Some("clear space-variant=1 repeated-spaces=1"),
    );
    check_stream_case(
        "consecutive_styled_numbers",
        "\u{2460}\u{2461}",
        Some("clear typography=2"),
    );
    check_stream_case(
        "consecutive_styled_symbols",
        "\u{1F110}\u{1F111}",
        Some("clear typography=2"),
    );
    let retro_nfc = check_stream_case(
        "retroactive_non_nfc_attaches",
        "\u{2F7FF}\u{2F800}",
        Some("attention unassigned=1"),
    );
    let u = retro_nfc
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::Unassigned)
        .expect("unassigned location");
    assert!(u.secondary().contains(Reason::NotNfc));

    // Exact 2-element RLE fast-flush (repeat_count drops 2 -> 1 -> removed).
    check_stream_case(
        "mvs_pair_rle_flush",
        "\u{182C}\u{1820}\u{1828}\u{180E}\u{180E}\u{1820}",
        Some("attention invisible=2"),
    );
}

#[test]
fn known_quadratic_review_locations_kept() {
    let opts = Options::for_max_input(1 << 20);
    let req = ReviewRequest::new(EDITION, Medium::File)
        .expect("review request")
        .shown(100_000);
    let n_small = 2_000usize;
    let n_large = n_small * 8;
    for (label, pat) in [
        ("zwsp", "a\u{200B}b\n"),
        ("zwsp_mixed", "a\u{200B}\u{0430}\n"),
    ] {
        let small = pat.repeat(n_small);
        let large = pat.repeat(n_large);
        let run = |text: &str| {
            let mut best = std::time::Duration::MAX;
            for _ in 0..3 {
                let t0 = Instant::now();
                let r = match review(Input::str(text), &req, &opts).expect("review ok") {
                    ReviewOutcome::Complete(r) => r,
                    ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid encoding"),
                };
                let elapsed = t0.elapsed();
                if elapsed < best {
                    best = elapsed;
                }
                assert_eq!(r.locations().items().len(), text.matches('\n').count());
            }
            best.as_secs_f64()
        };
        let t_small = run(&small);
        let t_large = run(&large);
        let ratio = t_large / t_small.max(1e-6);
        assert!(
            ratio < 16.0,
            "{label}: 8x kept locations took {ratio:.2}x ({t_small:.4}s -> {t_large:.4}s)"
        );
    }
}

#[test]
fn step3_open_word_cliff_stays_linear() {
    let opts = Options::for_max_input(1 << 20);
    let req = ReviewRequest::new(EDITION, Medium::File)
        .expect("review request")
        .shown(100);
    for (label, sep) in [("clean", "a"), ("zwsp", "\u{200B}"), ("mixed", "\u{0430}")] {
        let small = format!("{}{sep}{}", "a".repeat(2_048), "b".repeat(2_048));
        let large = format!("{}{sep}{}", "a".repeat(16_384), "b".repeat(16_384));
        let run = |text: &str| {
            let mut best = std::time::Duration::MAX;
            for _ in 0..3 {
                let t0 = Instant::now();
                let r = match review(Input::str(text), &req, &opts).expect("review ok") {
                    ReviewOutcome::Complete(r) => r,
                    ReviewOutcome::InvalidEncoding(..) => panic!("unexpected invalid encoding"),
                };
                let elapsed = t0.elapsed();
                if elapsed < best {
                    best = elapsed;
                }
                if label == "mixed" {
                    assert_eq!(r.reason_count(Reason::MixedScriptWord), 1);
                } else if label == "zwsp" {
                    assert_eq!(r.reason_count(Reason::ZeroWidthSpace), 1);
                } else {
                    assert_eq!(r.locations().total(), 0);
                }
            }
            best.as_secs_f64()
        };
        let t_small = run(&small);
        let t_large = run(&large);
        let ratio = t_large / t_small.max(1e-6);
        assert!(
            ratio < 14.0,
            "{label}: 8x open word took {ratio:.2}x ({t_small:.4}s -> {t_large:.4}s)"
        );
    }
}
