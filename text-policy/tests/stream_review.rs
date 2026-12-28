//! Chunk-invariance differential tests for `ReviewStream` (`review@1`).
//!
//! Feeds inputs across six chunking strategies:
//! 1. whole slice
//! 2. 1-byte chunks
//! 3. 7-byte chunks
//! 4. line-feed boundaries (split immediately after `0x0A`)
//! 5. grapheme-cluster boundaries
//! 6. 64 KiB chunks
//!
//! Asserts identical `Review` and byte-identical `write_json(..., ascii = false)` across all six
//! strategies and against `inspection::review::review()` (for both `Medium::File` and
//! `Medium::String`, plus UTF-16LE/BE on representative inputs).
#![cfg(all(
    feature = "edition-u18",
    feature = "anatomy",
    feature = "scalar-names",
    feature = "emoji-data"
))]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;

use std::ops::Range;
use std::path::Path;

use json::{JcsValue, ParseLimits};
use text_policy::inspection::review::{
    Medium, Outcome, Reason, Review, ReviewOutcome, ReviewRequest, ReviewStream, review, write_json,
};
use text_policy::stream::StreamEncoding;
use text_policy::{Edition, Input, Options, RuleId};

const EDITION: Edition = Edition::U18_0_2026;
const MAX_CASE_BYTES: usize = 4 * 1024;
const MAX_VECTOR_STRINGS: usize = 192;
const MAX_VECTOR_BYTES: usize = 24 * 1024;
const MAX_ATTENTION_LINES: usize = 128;

fn splits_fixed(len: usize, step: usize) -> Vec<Range<usize>> {
    if len == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(len.div_ceil(step));
    let mut at = 0;
    while at < len {
        let end = at.saturating_add(step).min(len);
        out.push(at..end);
        at = end;
    }
    out
}

fn splits_after_lf(bytes: &[u8]) -> Vec<Range<usize>> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            out.push(start..idx + 1);
            start = idx + 1;
        }
    }
    if start < bytes.len() {
        out.push(start..bytes.len());
    }
    out
}

fn splits_grapheme(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut boundaries = EDITION.unicode().grapheme_boundaries();
    let mut out = Vec::new();
    let mut cluster_start = 0;
    let mut first = true;
    for (at, ch) in text.char_indices() {
        if boundaries.starts_cluster(ch) {
            if !first {
                out.push(cluster_start..at);
            }
            cluster_start = at;
            first = false;
        }
    }
    out.push(cluster_start..text.len());
    out
}

fn run_stream_utf8(
    request: ReviewRequest,
    options: Options,
    bytes: &[u8],
    splits: &[Range<usize>],
) -> (Review, String) {
    let mut stream = ReviewStream::utf8(request, options);
    for range in splits {
        stream
            .feed(&bytes[range.clone()])
            .expect("ReviewStream::feed failed");
    }
    let outcome = stream.finish().expect("ReviewStream::finish failed");
    let mut json_out = String::new();
    write_json(&mut json_out, &request, &Ok(outcome.clone()), false).expect("write_json failed");
    let ReviewOutcome::Complete(rev) = outcome else {
        panic!("unexpected invalid encoding: {outcome:?}");
    };
    (rev, json_out)
}

fn assert_utf8_chunk_invariant(label: &str, text: &str, medium: Medium, shown: usize) {
    let bytes = text.as_bytes();
    let options = Options::for_max_input((bytes.len() as u64).max(1 << 16));
    let request = ReviewRequest::new(EDITION, medium)
        .expect("request")
        .shown(shown);

    let baseline_outcome =
        review(Input::utf8_bytes(bytes), &request, &options).expect("whole-text review failed");
    let mut baseline_json = String::new();
    write_json(
        &mut baseline_json,
        &request,
        &Ok(baseline_outcome.clone()),
        false,
    )
    .expect("baseline write_json failed");
    let ReviewOutcome::Complete(baseline) = baseline_outcome else {
        panic!("{label}: unexpected invalid encoding");
    };

    let whole_range = 0..bytes.len();
    let whole_splits = if bytes.is_empty() {
        &[][..]
    } else {
        std::slice::from_ref(&whole_range)
    };
    let s1 = splits_fixed(bytes.len(), 1);
    let s7 = splits_fixed(bytes.len(), 7);
    let slf = splits_after_lf(bytes);
    let sgraph = splits_grapheme(text);
    let s64k = splits_fixed(bytes.len(), 65_536);

    for (strategy, splits) in [
        ("whole", whole_splits),
        ("1-byte", s1.as_slice()),
        ("7-byte", s7.as_slice()),
        ("line-feed", slf.as_slice()),
        ("grapheme", sgraph.as_slice()),
        ("64KiB", s64k.as_slice()),
    ] {
        let (rev, json_out) = run_stream_utf8(request, options, bytes, splits);
        assert_eq!(
            rev,
            baseline,
            "Review mismatch for {label} ({strategy}, medium={medium:?}, len={})",
            bytes.len()
        );
        assert_eq!(
            json_out,
            baseline_json,
            "JSON mismatch for {label} ({strategy}, medium={medium:?}, len={})",
            bytes.len()
        );
    }
}

fn trim_utf8_prefix(bytes: &[u8], max_bytes: usize) -> &str {
    let mut end = bytes.len().min(max_bytes);
    while end > 0 && std::str::from_utf8(&bytes[..end]).is_err() {
        end -= 1;
    }
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}

fn pathological_cases() -> Vec<(&'static str, String)> {
    let mut cases = vec![
        ("empty", String::new()),
        ("single_lf", "\n".to_owned()),
        ("single_crlf", "\r\n".to_owned()),
        ("hello_lf", "hello\n".to_owned()),
        ("hello_crlf", "hello\r\n".to_owned()),
        ("three_spaces", "   ".to_owned()),
        ("spaces_and_lf", "  \n  ".to_owned()),
        ("bom_only", "\u{FEFF}".to_owned()),
        ("bom_hash", "\u{FEFF}#".to_owned()),
        ("bom_shebang", "\u{FEFF}#!/bin/sh\necho hi\n".to_owned()),
        ("bom_space_shebang", "\u{FEFF} #!/bin/sh\n".to_owned()),
        ("bom_mid_text", "abc\u{FEFF}def".to_owned()),
        (
            "dir_marks_edges_and_word",
            "\u{200E}a\u{200F}\u{061C}b\u{200E} \u{200F}c\u{061C}".to_owned(),
        ),
        (
            "dir_marks_after_accent",
            "e\u{0301}\u{200F}\u{200E}x\u{061C}1".to_owned(),
        ),
        (
            "braille_mixed",
            "\u{2800} \u{2813}\u{2800}\u{2800}\u{283A} \u{2800}".to_owned(),
        ),
        (
            "ideographic_space_mixed",
            "a\u{3000}b \u{6761}\u{3000}\u{6587}".to_owned(),
        ),
        (
            "zwsp_runs",
            format!("a{}b \u{0E2A}\u{0E21}\u{200B}\u{0E43}\u{0E08}", "\u{200B}".repeat(12)),
        ),
        (
            "zwnj_persian_reach",
            format!(
                "\u{0628}{}\u{0628} \u{0628}{} ",
                "\u{200C}".repeat(10),
                "\u{200C}".repeat(6)
            ),
        ),
        (
            "zwnj_virama_multi",
            "\u{0915}\u{094D}\u{200C}\u{200C} \u{0915}\u{094D}\u{200C}.".to_owned(),
        ),
        (
            "styled_and_cjk_markers",
            "\u{2460}\u{C0C8} \u{2460}\u{0301}\u{C0C8} \u{2460}a 1\u{2460} m\u{00B2} 5\u{00B3} \u{1D41A}pple \u{211D}".to_owned(),
        ),
        (
            "mixed_script_transparent",
            "p\u{00AD}\u{0430}\u{00AD}ypal p\u{2060}\u{0430}\u{2060}ypal p\u{200E}\u{0430}\u{200F}ypal p\u{061C}\u{0430}\u{061C}ypal".to_owned(),
        ),
        (
            "mixed_script_unspaced_fork",
            "ab\u{4E00}\u{4E01}cd ab\u{4E00}\u{4E01} \u{0430}\u{4E00}b".to_owned(),
        ),
        (
            "cross_boundary_wide_1",
            " \u{0301}\u{0316}".to_owned(),
        ),
        (
            "cross_boundary_wide_2",
            "\u{1681}\u{1680} ".to_owned(),
        ),
        (
            "cross_boundary_wide_3",
            " \n \u{1680}\u{1681}".to_owned(),
        ),
        (
            "cross_boundary_wide_4",
            "a  \u{0301}\u{0316}".to_owned(),
        ),
        (
            "cross_boundary_wide_5",
            "\t\n   ".to_owned(),
        ),
        (
            "cross_boundary_wide_6",
            "\u{200B}   ".to_owned(),
        ),
        (
            "tag_runs_and_flags",
            "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}\u{E0069}\u{E0067} \u{1F3F4}\u{E0067}\u{E0061}\u{E0031}\u{E007F} ".to_owned(),
        ),
        (
            "tag_run_over_256",
            "\u{E0061}".repeat(300),
        ),
        (
            "vs_bytes_and_mongolian",
            format!(
                "x\u{FE00}\u{FE01}\u{E0158}\u{E0159} \u{1820}\u{180B}\u{180B} y{}",
                "\u{FE02}".repeat(80)
            ),
        ),
        (
            "c1_and_fffd_and_cr",
            "Syst\u{008A}me \u{008D} \u{FFFD} a\rb\r\nc\r".to_owned(),
        ),
        (
            "emoji_zwj_and_swatch",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \"\u{1F3FB}\" \u{203C}\u{FE0F}".to_owned(),
        ),
        (
            "combining_over_64_ooo",
            format!("a{}{}\u{0301}", "\u{0302}".repeat(70), "\u{0316}".repeat(5)),
        ),
        (
            "ascii_word_into_cyrillic",
            "prefix word123\u{0430} suffix tsconfig.js\u{0441} end.".to_owned(),
        ),
        (
            "boundary_non_joiner_strips_warnings",
            "\u{0628} \u{200C}\u{0628}".to_owned(),
        ),
        (
            "virama_zwnj_trailing_space_eof",
            "\u{0915}\u{094D}\u{200C} ".to_owned(),
        ),
        ("mid_text_repeated_line_end", "abc  \ndef".to_owned()),
        (
            "outer_and_mid_repeated_line_end",
            "  keep  \nend  ".to_owned(),
        ),
        ("outer_ws_lf_nbsp_letter", "  \n  \u{00A0}a".to_owned()),
    ];

    // Word > 256 bytes (triggers too_long WordCapture path).
    let mut long_word = "a".repeat(270);
    long_word.push('\u{0430}');
    cases.push(("long_mixed_word", long_word));

    // Clean ASCII + non-ASCII crossing a 64 KiB boundary.
    let mut cross_64k = "hello world, clean ASCII line 12345.\n".repeat(1800);
    assert!(cross_64k.len() > 65_536);
    cross_64k.push_str("tsconfig.js\u{0441} \u{202E}end\u{200B}!\n");
    cases.push(("cross_64k_boundary", cross_64k));

    cases
}

#[test]
fn chunk_invariance_pathological_and_utf16() {
    for (name, text) in pathological_cases() {
        for medium in [Medium::File, Medium::String] {
            assert_utf8_chunk_invariant(name, &text, medium, 64);
        }
    }
    // Also test shown=0 and shown=2 on a rich mixed input.
    let rich =
        "a\tb\u{200B}\u{200C} p\u{430}ypal \u{202E}x \u{008A} \u{FFFD} \u{1F3F4}\u{E0078}\u{E007F}";
    for shown in [0, 2, 64] {
        assert_utf8_chunk_invariant("rich_shown", rich, Medium::String, shown);
    }

    // UTF-16LE and UTF-16BE chunk invariance (including odd 1-byte and 7-byte splits).
    let utf16_text =
        "\u{1F600}a\u{202E} p\u{00AD}\u{0430}\u{00AD}ypal \u{E0068}\u{E0069} \u{008A}\r\n";
    let le: Vec<u8> = utf16_text
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let be: Vec<u8> = utf16_text
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let options = Options::for_max_input(1 << 16);
    let request = ReviewRequest::new(EDITION, Medium::String).expect("request");
    for (label, enc, bytes, input) in [
        (
            "utf16le",
            StreamEncoding::Utf16Le,
            le.as_slice(),
            Input::utf16_le_bytes(&le),
        ),
        (
            "utf16be",
            StreamEncoding::Utf16Be,
            be.as_slice(),
            Input::utf16_be_bytes(&be),
        ),
    ] {
        let base_out = review(input, &request, &options).expect("whole utf16 review");
        let mut base_json = String::new();
        write_json(&mut base_json, &request, &Ok(base_out.clone()), false).expect("json");
        let ReviewOutcome::Complete(base_rev) = base_out else {
            panic!("{label}: unexpected invalid encoding");
        };
        for step in [1usize, 3, 7, bytes.len()] {
            let mut stream = ReviewStream::new(request, enc, options);
            for chunk in bytes.chunks(step) {
                stream.feed(chunk).expect("utf16 feed");
            }
            let out = stream.finish().expect("utf16 finish");
            let mut got_json = String::new();
            write_json(&mut got_json, &request, &Ok(out.clone()), false).expect("json");
            let ReviewOutcome::Complete(got_rev) = out else {
                panic!("{label}: unexpected invalid encoding at step={step}");
            };
            assert_eq!(got_rev, base_rev, "{label} step={step}");
            assert_eq!(got_json, base_json, "{label} json step={step}");
        }
    }
}

/// A UTF-16 input's review is its UTF-8 review with every location in UTF-16 bytes. `review` is a
/// `ReviewStream` too, so only this checks where the stream says a UTF-16 location is.
#[test]
fn utf16_review_locations_are_the_utf8_ones_in_utf16_bytes() {
    let mut texts = pathological_cases();
    texts.push((
        "astral_and_bmp",
        "\u{1F600}a\u{202E} p\u{00AD}\u{0430}\u{00AD}ypal \u{E0068}\u{E0069} \u{008A}\r\n\u{4E00}\u{200B}\u{1F3F4}\u{E0078}\u{E007F} x\u{0301}\u{0301}"
            .to_owned(),
    ));
    let options = Options::for_max_input(1 << 20);
    let utf16_at = |text: &str, utf8: usize| 2 * text[..utf8].encode_utf16().count();
    for (name, text) in &texts {
        for medium in [Medium::File, Medium::String] {
            let request = ReviewRequest::new(EDITION, medium).expect("request");
            let utf8 = review(Input::utf8_bytes(text.as_bytes()), &request, &options);
            let Ok(ReviewOutcome::Complete(utf8)) = utf8 else {
                panic!("{name}: {utf8:?}");
            };
            let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for (encoding, bytes) in [(StreamEncoding::Utf16Le, le), (StreamEncoding::Utf16Be, be)]
            {
                let label = format!("{name} {medium:?} {encoding:?}");
                let mut stream = ReviewStream::new(request, encoding, options);
                for chunk in bytes.chunks(7) {
                    stream.feed(chunk).expect("feed");
                }
                let Ok(ReviewOutcome::Complete(utf16)) = stream.finish() else {
                    panic!("{label}: not complete");
                };
                assert_eq!(utf16.counts(), utf8.counts(), "{label}");
                let (want, got) = (utf8.locations(), utf16.locations());
                assert_eq!(got.total(), want.total(), "{label}");
                assert_eq!(got.items().len(), want.items().len(), "{label}");
                for (want, got) in want.items().iter().zip(got.items()) {
                    let range = want.location();
                    let expected = utf16_at(text, range.start)..utf16_at(text, range.end);
                    assert_eq!(got.location(), expected, "{label}: {want:?}");
                    assert_eq!(
                        (got.reason(), got.line(), got.column()),
                        (want.reason(), want.line(), want.column()),
                        "{label}"
                    );
                    let letters = |l: &text_policy::inspection::review::ReviewLocation| {
                        l.word().map(|w| {
                            w.odd()
                                .items()
                                .iter()
                                .map(|odd| odd.location())
                                .collect::<Vec<_>>()
                        })
                    };
                    let want_letters = letters(want).map(|odd| {
                        odd.into_iter()
                            .map(|r| utf16_at(text, r.start)..utf16_at(text, r.end))
                            .collect::<Vec<_>>()
                    });
                    assert_eq!(letters(got), want_letters, "{label}: odd letters");
                }
            }
        }
    }
}

#[test]
fn chunk_invariance_vectors_fixtures_and_corpora() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 1. Conformance vectors (semantic-core-1.json), bounded.
    let vec_path = manifest_dir.join("spec/vectors/semantic-core-1.json");
    let vec_raw = std::fs::read_to_string(&vec_path).expect("read semantic-core-1.json");
    let vec_val = JcsValue::parse_with_limits(
        vec_raw.as_bytes(),
        ParseLimits::new(1 << 22, 64, 1 << 16, 1 << 16),
    )
    .expect("parse semantic-core-1.json");
    let mut vec_count = 0usize;
    let mut vec_bytes = 0usize;
    fn collect_strings(
        val: &JcsValue,
        out: &mut Vec<String>,
        count: &mut usize,
        bytes: &mut usize,
    ) {
        if *count >= MAX_VECTOR_STRINGS || *bytes >= MAX_VECTOR_BYTES {
            return;
        }
        match val {
            JcsValue::String(s) if !s.is_empty() && s.len() <= 512 => {
                *count += 1;
                *bytes += s.len();
                out.push(s.clone());
            }
            JcsValue::Array(arr) => {
                for item in arr {
                    collect_strings(item, out, count, bytes);
                }
            }
            JcsValue::Object(obj) => {
                for (_, v) in obj.iter() {
                    collect_strings(v, out, count, bytes);
                }
            }
            _ => {}
        }
    }
    let mut vec_strings = Vec::new();
    collect_strings(&vec_val, &mut vec_strings, &mut vec_count, &mut vec_bytes);
    for (idx, s) in vec_strings.iter().enumerate() {
        assert_utf8_chunk_invariant(&format!("vector[{idx}]"), s, Medium::String, 64);
    }

    // 2. attention-1.jsonl (first 128 lines).
    let attn_path = manifest_dir.join("tools/corpus/fixtures/attention-1.jsonl");
    if attn_path.exists() {
        let content = std::fs::read_to_string(&attn_path).expect("read attention-1.jsonl");
        for (idx, line) in content.lines().take(MAX_ATTENTION_LINES).enumerate() {
            if let Ok(JcsValue::Object(obj)) = JcsValue::parse_with_limits(
                line.as_bytes(),
                ParseLimits::new(1 << 20, 64, 1 << 12, 1 << 12),
            ) && let Some(JcsValue::String(text)) = obj.get("text")
            {
                assert_utf8_chunk_invariant(&format!("attention[{idx}]"), text, Medium::String, 64);
            }
        }
    }

    // 3. Review fixtures (.txt prefixes <= 4 KiB).
    let fix_dir = manifest_dir.join("tests/fixtures");
    if fix_dir.exists() {
        let mut stack = vec![fix_dir];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut paths: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().and_then(|e| e.to_str()) == Some("txt") {
                    let raw = std::fs::read(&p).expect("read fixture");
                    let text = trim_utf8_prefix(&raw, MAX_CASE_BYTES);
                    let label = p.file_name().and_then(|n| n.to_str()).unwrap_or("fixture");
                    assert_utf8_chunk_invariant(label, text, Medium::File, 64);
                }
            }
        }
    }

    // 4. Mounted FLORES-200 samples (skipped gracefully if absent).
    let flores_dir = Path::new("/corpora/flores-200/flores200_dataset/dev");
    if flores_dir.exists() {
        for lang in [
            "eng_Latn.dev",
            "ell_Grek.dev",
            "rus_Cyrl.dev",
            "arb_Arab.dev",
            "hin_Deva.dev",
            "ben_Beng.dev",
            "tha_Thai.dev",
            "jpn_Jpan.dev",
            "kor_Hang.dev",
            "khm_Khmr.dev",
        ] {
            let p = flores_dir.join(lang);
            if p.exists() {
                let raw = std::fs::read(&p).expect("read flores");
                let text = trim_utf8_prefix(&raw, MAX_CASE_BYTES);
                assert_utf8_chunk_invariant(lang, text, Medium::File, 64);
            }
        }
    }

    // 5. Mounted repo-corpus samples (skipped gracefully if absent).
    let values_dir = Path::new("/corpora/repo-corpus/values");
    if values_dir.exists()
        && let Ok(entries) = std::fs::read_dir(values_dir)
    {
        let mut paths: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        paths.sort();
        for p in paths.into_iter().take(4) {
            let raw = std::fs::read(&p).expect("read repo value");
            let text = trim_utf8_prefix(&raw, MAX_CASE_BYTES);
            let label = p.file_name().and_then(|n| n.to_str()).unwrap_or("repo");
            assert_utf8_chunk_invariant(label, text, Medium::File, 64);
        }
    }
}

fn review_checked(label: &str, text: &str, medium: Medium) -> Review {
    assert_utf8_chunk_invariant(label, text, medium, 64);
    let request = ReviewRequest::new(EDITION, medium)
        .expect("request")
        .shown(64);
    let options = Options::for_max_input((text.len() as u64).max(1 << 16));
    match review(Input::Str(text), &request, &options).expect("review") {
        ReviewOutcome::Complete(rev) => rev,
        other @ ReviewOutcome::InvalidEncoding(..) => panic!("{label}: {other:?}"),
    }
}

#[test]
fn tier1_ascii_skim_backs_up_over_emoji_keycap_bases() {
    let prefix = "a".repeat(40);
    for (label, text) in [
        ("room_keycap_1", "Room 1\u{FE0F}\u{20E3}".to_owned()),
        ("keycap_1", "1\u{FE0F}\u{20E3}".to_owned()),
        ("keycap_0_unq", "0\u{20E3}".to_owned()),
        ("hash_fe0f", "#\u{FE0F}".to_owned()),
        ("star_keycap", "*\u{FE0F}\u{20E3}".to_owned()),
        ("prefixed_keycap_1", format!("{prefix}1\u{FE0F}\u{20E3}")),
        ("prefixed_keycap_0_unq", format!("{prefix}0\u{20E3}")),
        ("prefixed_hash_fe0f", format!("{prefix}#\u{FE0F}")),
    ] {
        let rev = review_checked(label, &text, Medium::String);
        assert_eq!(rev.outcome(), Outcome::Clear, "{label}");
        assert_eq!(rev.reason_count(Reason::Emoji), 1, "{label}");
        assert_eq!(rev.reason_count(Reason::VariationSelectors), 0, "{label}");
        let loc = rev
            .locations()
            .items()
            .iter()
            .find(|l| l.reason() == Reason::Emoji)
            .expect("emoji location");
        assert!(loc.possible_bytes().is_none(), "{label}");
    }
}

#[test]
fn tier1_requires_clean_ascii_grapheme_state_after_prepend() {
    let suffix = "a".repeat(40);
    for (label, text) in [
        ("u0600_dash", format!("\u{0600}-{suffix}")),
        ("u0602_space", format!("\u{0602} 245\n{suffix}")),
        ("u110bd_dash", format!("\u{110BD}-{suffix}")),
    ] {
        let rev = review_checked(label, &text, Medium::File);
        // UAX #29 GB9b: Prepend x Any merges the Prepend scalar with the following character.
        assert_eq!(
            rev.counts().graphemes,
            text.chars().count() - 1,
            "{label}: grapheme count"
        );
    }
}

#[test]
fn tier1_classifies_ascii_symbols_as_zwnj_blockers() {
    let prefix = "a".repeat(40);
    for sym in ['$', '+', '<', '=', '>', '^', '`', '|', '~'] {
        let text = format!("{prefix}l {sym} \u{200C}\u{0633}\u{06A9}");
        let label = format!("zwnj_after_{:02X}", sym as u32);
        let rev = review_checked(&label, &text, Medium::File);
        assert_eq!(rev.outcome(), Outcome::Clear, "{label}");
        assert_eq!(rev.reason_count(Reason::BoundaryNonJoiner), 1, "{label}");
        assert_eq!(rev.reason_count(Reason::Joiner), 0, "{label}");
    }
}

#[test]
fn tag_payload_without_ascii_chars_still_emits_empty_tag_text() {
    let cancel_chain = format!("a{}b", "\u{E007F}".repeat(40));
    let lang_chain = format!("a{}b", "\u{E0001}".repeat(40));
    for (label, text) in [
        ("cancel_only", "a\u{E007F}b"),
        ("lang_only", "a\u{E0001}b"),
        ("cancel_chain", cancel_chain.as_str()),
        ("lang_chain", lang_chain.as_str()),
    ] {
        let rev = review_checked(label, text, Medium::String);
        let loc = rev
            .locations()
            .items()
            .iter()
            .find(|l| l.reason() == Reason::TagPayload)
            .expect("tag-payload location");
        let tags = loc.tags().expect("TagText must be present");
        assert_eq!(tags.text(), "", "{label}");
        assert_eq!(tags.length(), 0, "{label}");
        assert!(!tags.is_truncated(), "{label}");
    }
}

#[test]
fn bridged_groups_preserve_intermediate_scalars() {
    let handshake = review_checked(
        "joiner_handshake",
        "\u{1F9D1}\u{1F3FB}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}",
        Medium::File,
    );
    let joiner = handshake
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::Joiner)
        .expect("joiner location");
    assert_eq!(joiner.scalars().total(), 3);
    assert_eq!(
        joiner.scalars().items(),
        &['\u{200D}', '\u{1F91D}', '\u{200D}']
    );
    assert!(!joiner.scalars().is_truncated());

    let detached = review_checked(
        "detached_bridged_by_non_nfc",
        "\u{036F}\u{0374}\u{0387}\u{0483}",
        Medium::File,
    );
    let dm = detached
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::DetachedMark)
        .expect("detached-mark location");
    assert_eq!(dm.scalars().total(), 4);
    assert_eq!(
        dm.scalars().items(),
        &['\u{036F}', '\u{0374}', '\u{0387}', '\u{0483}']
    );
    assert!(!dm.scalars().is_truncated());
}

#[test]
fn open_wide_track_matches_interior_narrow_without_false_trailing_attach() {
    for (label, text) in [
        ("idna_1851", "\u{1851}\u{1F100}\u{0684}"),
        ("idna_0845", "\u{0845}\u{1F107}\u{10F17}"),
    ] {
        let rev = review_checked(label, text, Medium::File);
        assert_eq!(rev.reason_count(Reason::MixedScriptWord), 0, "{label}");
        let styled = rev
            .locations()
            .items()
            .iter()
            .find(|l| l.reason() == Reason::StyledLetter)
            .expect("styled-letter location");
        assert!(
            styled.secondary().contains(Reason::MixedScriptWord),
            "{label}: mixed-script-word must attach to styled-letter"
        );
    }

    let idna_1bf3 = review_checked(
        "idna_1bf3",
        "\u{1BF3}\u{0627}\u{0674}\u{1F106}\u{A841}",
        Medium::File,
    );
    assert_eq!(idna_1bf3.reason_count(Reason::MixedScriptWord), 0);
    assert_eq!(idna_1bf3.reason_count(Reason::DetachedMark), 1);
    let dm = idna_1bf3
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::DetachedMark)
        .expect("detached-mark location");
    assert_eq!(dm.location(), 0..3);
    let styled = idna_1bf3
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::StyledLetter)
        .expect("styled-letter location");
    assert!(styled.secondary().contains(Reason::MixedScriptWord));

    // A trailing styled digit AFTER a mixed-script word must NOT suppress mixed-script-word.
    let trailing = review_checked("trailing_styled_digit", "a\u{0430}\u{1F100} ", Medium::File);
    assert_eq!(trailing.reason_count(Reason::MixedScriptWord), 1);
    assert_eq!(trailing.reason_count(Reason::StyledLetter), 1);
    let msw = trailing
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::MixedScriptWord)
        .expect("mixed-script-word location");
    assert_eq!(msw.location(), 0..3);
    let sl = trailing
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::StyledLetter)
        .expect("styled-letter location");
    assert_eq!(sl.location(), 3..7);
}

#[test]
fn wide_findings_stay_pending_until_narrow_watermark_passes() {
    let ledger4 = review_checked("ledger4_outer_ws", "\r\u{200B} \ta\u{00A0}", Medium::File);
    assert_eq!(ledger4.reason_count(Reason::OuterWhitespace), 0);
    let cr = ledger4
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::LoneCarriageReturn)
        .expect("lone CR location");
    assert!(cr.secondary().contains(Reason::OuterWhitespace));
    assert!(cr.rules().iter().any(|r| r == RuleId::OUTER_WHITESPACE_V1));

    let cat_vs = review_checked(
        "cat_vs_detached_mark",
        "[\u{034F}\u{17B4}\u{17B5}\u{180B}-]",
        Medium::File,
    );
    let vs = cat_vs
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::VariationSelectors)
        .expect("variation-selectors location");
    assert!(vs.secondary().contains(Reason::DetachedMark));
    assert!(vs.rules().iter().any(|r| r == RuleId::DETACHED_MARKS_V1));

    for (label, text, sep_cp) in [
        (
            "cat_sep_u3000",
            "[\u{202F}\u{205F}\u{3000}\u{FEEF}]",
            '\u{3000}',
        ),
        (
            "picker_sep_u1680",
            "[ \u{00A0}\u{1680}\u{180E}]",
            '\u{1680}',
        ),
    ] {
        let rev = review_checked(label, text, Medium::File);
        let sep = rev
            .locations()
            .items()
            .iter()
            .find(|l| {
                l.reason() == Reason::Separator && l.scalars().items().first() == Some(&sep_cp)
            })
            .expect("separator location");
        assert!(sep.secondary().contains(Reason::RepeatedSpaces), "{label}");
        assert!(
            sep.rules().iter().any(|r| r == RuleId::REPEATED_SPACES_V1),
            "{label}"
        );
    }

    let idna_joiner = review_checked(
        "idna_joiner_detached_mark",
        "\u{E012B}\u{1DA64}\u{200D}\u{063E}",
        Medium::File,
    );
    let joiner = idna_joiner
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::Joiner)
        .expect("joiner location");
    assert!(joiner.secondary().contains(Reason::DetachedMark));
    assert!(
        joiner
            .rules()
            .iter()
            .any(|r| r == RuleId::DETACHED_MARKS_V1)
    );
}

#[test]
fn wide_queue_flush_clamps_watermark_and_sorts_before_merging() {
    // Mid-text repeated spaces before U+037E: `PendingOuterWs` holds the repeated-spaces group
    // when `OuterWhitespace` closes without firing, and must hand it to `wide_group` so the
    // retroactive `non-nfc@1` finding merges with it.
    let short = review_checked("mid_text_spaces_non_nfc", "a    \u{037E}z", Medium::File);
    assert_eq!(short.reason_count(Reason::NotNfc), 1);
    assert_eq!(short.reason_count(Reason::RepeatedSpaces), 0);
    let short_nfc = short
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::NotNfc)
        .expect("not-nfc location");
    assert!(short_nfc.secondary().contains(Reason::RepeatedSpaces));

    // 35+ repeated-spaces runs push `wide_queue.len() >= 32`, triggering mid-stream flush while
    // `non-nfc@1` on U+037E is still open and overlapping the final repeated-spaces run.
    let mut text = String::new();
    for _ in 0..36 {
        text.push_str("a  b");
    }
    text.push_str("    \u{037E}z");
    let rev = review_checked("wide_queue_flush_non_nfc_spaces", &text, Medium::File);
    assert_eq!(rev.reason_count(Reason::NotNfc), 1);
    assert_eq!(rev.reason_count(Reason::RepeatedSpaces), 36);
    let nfc = rev
        .locations()
        .items()
        .iter()
        .find(|l| l.reason() == Reason::NotNfc)
        .expect("not-nfc location");
    assert!(nfc.secondary().contains(Reason::RepeatedSpaces));
    assert!(nfc.rules().iter().any(|r| r == RuleId::REPEATED_SPACES_V1));
}

#[test]
fn chunk_invariance_layout_conventions() {
    let crlf_uniform = "key = val\r\n".repeat(12);
    let crlf_mixed = format!(
        "{}\n{}\n{}",
        "a = 1\r\n".repeat(5),
        "b = 2\r\n".repeat(5),
        "c = 3\r\n".repeat(4)
    );
    let tsv = format!("# hdr\n# cmt\n{}", "en\tITEM\tvalue\n".repeat(12));
    let aligned_py = format!("MAP = {{\n{}}}\n", "    'k':  1,  # ok\n".repeat(12));
    let eighth_lines = [1u64, 3, 5, 7, 9, 11, 13, 15, 16, 17, 18, 20];
    let crlf_eighth = (1..=80u64)
        .map(|i| {
            if eighth_lines.contains(&i) {
                format!("k{i}=v\n")
            } else {
                format!("k{i}=v\r\n")
            }
        })
        .collect::<String>();
    let tsv_eighth = (1..=80u64)
        .map(|i| {
            if eighth_lines.contains(&i) {
                format!("# h{i}\n")
            } else {
                format!("a\tb{i}\tc\n")
            }
        })
        .collect::<String>();
    for (label, text) in [
        ("lc_crlf_uniform", crlf_uniform.as_str()),
        ("lc_crlf_mixed", crlf_mixed.as_str()),
        ("lc_crlf_eighth", crlf_eighth.as_str()),
        ("lc_tsv", tsv.as_str()),
        ("lc_tsv_eighth", tsv_eighth.as_str()),
        ("lc_aligned_py", aligned_py.as_str()),
    ] {
        assert_utf8_chunk_invariant(label, text, Medium::File, 64);
        assert_utf8_chunk_invariant(label, text, Medium::File, 0);
    }
}

#[test]
fn chunk_invariance_letter_indices() {
    for (label, text) in [
        ("idx_transpose", "A\u{1D40} + (A+B)\u{1D40}"),
        ("idx_sub_pair", "x\u{1D62}\u{2C7C}=0"),
        ("idx_marks", "e\u{0301}\u{1D40}\u{0301} "),
        (
            "idx_spoof",
            "p\u{1D43}ypal p\u{1D43}\u{02B8}pal payp\u{1D43}_l",
        ),
        (
            "idx_standalone_run",
            " \u{1D43}\u{1D48}\u{1D50}\u{2071}\u{207F} ",
        ),
    ] {
        assert_utf8_chunk_invariant(label, text, Medium::String, 64);
    }
}
