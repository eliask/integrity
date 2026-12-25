//! Chunk-invariance and whole-text parity tests for `text_policy::stream::StreamDecoder` and
//! `MeasureStream`.
#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;

use json::{JcsValue, ParseLimits};
use text_policy::stream::{MeasureCounts, MeasureStream, StreamEncoding, StreamEncodingFailure};
use text_policy::{
    Admission, BomMode, CheckPoint, Edition, Input, Options, PolicyBuilder, Reason, Repertoire,
};

const EDITION: Edition = Edition::U18_0_2026;

/// Independent whole-text reference measurement using `Edition::unicode().grapheme_boundaries()`.
fn reference_counts(text: &str) -> (u64, u64, u64, u64, u64, bool) {
    let mut boundaries = EDITION.unicode().grapheme_boundaries();
    let mut scalars = 0u64;
    let mut utf16 = 0u64;
    let mut graphemes = 0u64;
    let mut feeds = 0u64;
    let mut open = false;
    let mut has_break = false;
    for ch in text.chars() {
        scalars += 1;
        utf16 += ch.len_utf16() as u64;
        if boundaries.starts_cluster(ch) {
            graphemes += 1;
        }
        if ch == '\n' {
            feeds += 1;
            open = false;
            has_break = true;
        } else {
            open = true;
            if ch == '\r' {
                has_break = true;
            }
        }
    }
    (
        text.len() as u64,
        scalars,
        utf16,
        graphemes,
        feeds + u64::from(open),
        has_break,
    )
}

fn run_chunked(
    bytes: &[u8],
    encoding: StreamEncoding,
    bom: BomMode,
    chunk_size: usize,
) -> Result<MeasureCounts, StreamEncodingFailure> {
    let mut stream = MeasureStream::new(EDITION, encoding, bom);
    if chunk_size == 0 || bytes.is_empty() {
        stream.feed(bytes)?;
    } else {
        for chunk in bytes.chunks(chunk_size) {
            stream.feed(chunk)?;
        }
    }
    stream.finish()
}

fn check_invariant(bytes: &[u8], encoding: StreamEncoding, bom: BomMode, label: &str) {
    let whole = run_chunked(bytes, encoding, bom, 0);
    let splits: &[usize] = if bytes.len() <= 128 {
        &[1, 2, 3, 4, 5, 7, 65_536]
    } else {
        &[1, 7, 65_536]
    };
    for &split in splits {
        let got = run_chunked(bytes, encoding, bom, split);
        assert_eq!(
            got, whole,
            "{label}: split={split} enc={encoding:?} bom={bom:?}"
        );
    }

    // Verify exact agreement with whole-text policy ingress and reference counts.
    let policy = PolicyBuilder::new(EDITION)
        .repertoire(Repertoire::unrestricted())
        .bom(bom)
        .build()
        .unwrap();
    let input = match encoding {
        StreamEncoding::Utf8 => Input::utf8_bytes(bytes),
        StreamEncoding::Utf16Le => Input::utf16_le_bytes(bytes),
        StreamEncoding::Utf16Be => Input::utf16_be_bytes(bytes),
        _ => panic!("unexpected encoding: {encoding:?}"),
    };
    let opts = Options::for_max_input(bytes.len().max(1) as u64);
    match (whole, policy.admit(input, &opts).unwrap()) {
        (Ok(measured), Admission::Pass(accepted)) => {
            let expected = reference_counts(accepted.as_str());
            let actual = (
                measured.bytes,
                measured.scalars,
                measured.utf16_units,
                measured.graphemes,
                measured.lines,
                measured.has_line_break,
            );
            assert_eq!(
                actual, expected,
                "{label}: count mismatch enc={encoding:?} bom={bom:?}"
            );
            let exp_sig = accepted
                .ingress()
                .consumed_signature()
                .map(|r| r.start as u64..r.end as u64);
            assert_eq!(
                measured.consumed_signature, exp_sig,
                "{label}: signature mismatch enc={encoding:?} bom={bom:?}"
            );
        }
        (Err(stream_err), Admission::Refuse(refused)) => {
            assert_eq!(refused.at(), CheckPoint::Ingress, "{label}");
            let [violation] = refused.violations() else {
                panic!("{label}: expected one ingress violation, got {refused:?}");
            };
            let Reason::InvalidEncoding(kind) = *violation.reason() else {
                panic!("{label}: expected invalid encoding, got {violation:?}");
            };
            let range = match violation.location() {
                text_policy::Location::Exact(r) => r.start as u64..r.end as u64,
                other => panic!("{label}: expected exact location, got {other:?}"),
            };
            assert_eq!(
                (stream_err.range(), stream_err.kind()),
                (range, kind),
                "{label}: failure mismatch enc={encoding:?} bom={bom:?}"
            );
        }
        (w, a) => panic!("{label}: outcome mismatch stream={w:?} admit={a:?}"),
    }
}

#[test]
fn chunk_invariance_on_pathological_and_boundary_cases() {
    let prepend_ascii = format!("\u{0600}{}", "a".repeat(64));
    let ascii_mark = format!("{}\u{0301}", "a".repeat(40));
    let tab_mark = format!("{}\t\u{0301}{}", "a".repeat(35), "b".repeat(35));
    let lf_mark = format!("{}\n\u{0301}{}", "a".repeat(35), "b".repeat(35));
    let crlf_boundary = "abcdef\r\nghi\r\r\njkl\r";
    let long_marks = format!("a{}", "\u{0301}".repeat(256));
    let zwj_emoji = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}".repeat(4);
    let ri_flags = "\u{1F1FA}\u{1F1F8}\u{1F1EC}\u{1F1E7}\u{1F1EF}\u{1F1F5}\u{1F1E9}\u{1F1EA}\u{1F1EB}\u{1F1F7}";
    let hangul_jamo = "\u{1100}\u{1161}\u{11A8}\u{1102}\u{1162}";
    let indic_conjunct = "\u{0915}\u{094D}\u{0937}\u{094D}\u{0924}".repeat(6);
    let mixed_clean_and_cr = format!(
        "{}\r\n{}\t{}\n",
        "x".repeat(250),
        "y".repeat(260),
        "z".repeat(40)
    );
    let large_crlf = format!("{}a\r\nb{}", "p".repeat(65_534), "q".repeat(100));

    let utf8_cases: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("single_a", b"a"),
        ("single_lf", b"\n"),
        ("single_tab", b"\t"),
        ("single_cr", b"\r"),
        ("crlf", b"\r\n"),
        ("prepend_ascii", prepend_ascii.as_bytes()),
        ("ascii_mark", ascii_mark.as_bytes()),
        ("tab_mark", tab_mark.as_bytes()),
        ("lf_mark", lf_mark.as_bytes()),
        ("crlf_boundary", crlf_boundary.as_bytes()),
        ("long_marks", long_marks.as_bytes()),
        ("zwj_emoji", zwj_emoji.as_bytes()),
        ("ri_flags", ri_flags.as_bytes()),
        ("hangul_jamo", hangul_jamo.as_bytes()),
        ("indic_conjunct", indic_conjunct.as_bytes()),
        ("mixed_clean_and_cr", mixed_clean_and_cr.as_bytes()),
        ("large_crlf", large_crlf.as_bytes()),
        ("bom_only", b"\xEF\xBB\xBF"),
        ("bom_shebang", b"\xEF\xBB\xBF#!"),
        ("bom_shebang_body", b"\xEF\xBB\xBF#!/bin/sh\necho hi\n"),
        ("bom_hash_x", b"\xEF\xBB\xBF#x\n"),
        ("bom_trunc_2", b"\xEF\xBB"),
        ("bom_trunc_1", b"\xEF"),
        ("bom_invalid_tail", b"\xEF\xBB\xBF\xFF"),
        ("bom_shebang_invalid", b"\xEF\xBB\xBF#!\xFF"),
        ("overlong_e0", b"ab\xE0\x80\x80"),
        ("surrogate_ed", b"ab\xED\xA0\x80"),
        ("truncated_3", b"abc\xE2\x82"),
        ("truncated_4", b"abc\xF0\x9F\x98"),
        ("invalid_cont", b"\xE2\x82x"),
    ];
    for &(label, bytes) in utf8_cases {
        check_invariant(bytes, StreamEncoding::Utf8, BomMode::Text, label);
        check_invariant(
            bytes,
            StreamEncoding::Utf8,
            BomMode::StripEncodedSignature,
            label,
        );
    }

    let utf16_cases: &[(&str, StreamEncoding, &[u8])] = &[
        (
            "u16le_bom_shebang",
            StreamEncoding::Utf16Le,
            &[0xFF, 0xFE, 0x23, 0x00, 0x21, 0x00, 0x61, 0x00],
        ),
        (
            "u16le_bom_hash_x",
            StreamEncoding::Utf16Le,
            &[0xFF, 0xFE, 0x23, 0x00, 0x78, 0x00],
        ),
        (
            "u16be_bom_shebang",
            StreamEncoding::Utf16Be,
            &[0xFE, 0xFF, 0x00, 0x23, 0x00, 0x21, 0x00, 0x61],
        ),
        (
            "u16be_bom_hash_x",
            StreamEncoding::Utf16Be,
            &[0xFE, 0xFF, 0x00, 0x23, 0x00, 0x78],
        ),
        (
            "u16be_high_plus_odd",
            StreamEncoding::Utf16Be,
            &[0xFE, 0xFF, 0xD8, 0x00, 0xDC],
        ),
        (
            "u16le_high_plus_odd",
            StreamEncoding::Utf16Le,
            &[0xFF, 0xFE, 0x00, 0xD8, 0xDC],
        ),
        (
            "u16le_odd_only",
            StreamEncoding::Utf16Le,
            &[0x61, 0x00, 0x62],
        ),
        (
            "u16be_low_surrogate",
            StreamEncoding::Utf16Be,
            &[0xDC, 0x00, 0xD8, 0x00],
        ),
        (
            "u16le_surrogate_pair_and_bom",
            StreamEncoding::Utf16Le,
            &[0xFF, 0xFE, 0x3D, 0xD8, 0x00, 0xDE, 0x0A, 0x00],
        ),
        (
            "u16be_surrogate_pair_and_bom",
            StreamEncoding::Utf16Be,
            &[0xFE, 0xFF, 0xD8, 0x3D, 0xDE, 0x00, 0x00, 0x0A],
        ),
        (
            "u16le_double_high",
            StreamEncoding::Utf16Le,
            &[0x00, 0xD8, 0x01, 0xD8],
        ),
    ];
    for &(label, enc, bytes) in utf16_cases {
        check_invariant(bytes, enc, BomMode::Text, label);
        check_invariant(bytes, enc, BomMode::StripEncodedSignature, label);
    }
}

#[test]
fn chunk_invariance_on_conformance_vectors_and_corpora() {
    let raw = include_str!("../spec/vectors/semantic-core-1.json");
    let limits = ParseLimits::new(8 * 1024 * 1024, 32, 100_000, 200_000);
    let doc = JcsValue::parse_with_limits(raw.as_bytes(), limits).unwrap();
    let vectors = doc
        .as_object()
        .unwrap()
        .get("vectors")
        .unwrap()
        .as_array()
        .unwrap();
    for (idx, vec_val) in vectors.iter().enumerate() {
        let obj = vec_val.as_object().unwrap();
        let inp = obj.get("input").unwrap().as_object().unwrap();
        let kind = inp.get("kind").unwrap().as_str().unwrap();
        let (enc, owned): (StreamEncoding, Vec<u8>) = match kind {
            "str" => (
                StreamEncoding::Utf8,
                inp.get("text")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .as_bytes()
                    .to_vec(),
            ),
            "utf8_bytes" | "utf16le_bytes" | "utf16be_bytes" => {
                let bytes: Vec<u8> = inp
                    .get("bytes")
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| u8::try_from(v.as_u64().unwrap()).unwrap())
                    .collect();
                let enc = match kind {
                    "utf8_bytes" => StreamEncoding::Utf8,
                    "utf16le_bytes" => StreamEncoding::Utf16Le,
                    _ => StreamEncoding::Utf16Be,
                };
                (enc, bytes)
            }
            "utf16_units" => continue,
            other => panic!("unexpected input kind {other}"),
        };
        let label = format!("vector-{idx}");
        check_invariant(&owned, enc, BomMode::Text, &label);
        check_invariant(&owned, enc, BomMode::StripEncodedSignature, &label);
    }

    // Built-in attention fixture (bounded to first 128 lines).
    let fixtures = include_str!("../tools/corpus/fixtures/attention-1.jsonl");
    for (idx, line) in fixtures.lines().take(128).enumerate() {
        check_invariant(
            line.as_bytes(),
            StreamEncoding::Utf8,
            BomMode::Text,
            &format!("fixture-{idx}"),
        );
    }

    // Mounted corpora samples (bounded to 256 KiB total so the test stays fast).
    let mut budget = 256 * 1024usize;
    for dir in [
        "/corpora/flores-200/flores200_dataset/dev",
        "/corpora/repo-corpus/values",
    ] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<_> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        paths.sort();
        for path in paths.into_iter().take(16) {
            if budget == 0 {
                break;
            }
            let Ok(data) = std::fs::read(&path) else {
                continue;
            };
            let take = data.len().min(16 * 1024).min(budget);
            // Cut on UTF-8 boundary for clean corpus prefix.
            let mut end = take;
            while end > 0 && std::str::from_utf8(&data[..end]).is_err() {
                end -= 1;
            }
            let slice = &data[..end];
            if !slice.is_empty() {
                check_invariant(
                    slice,
                    StreamEncoding::Utf8,
                    BomMode::Text,
                    &path.to_string_lossy(),
                );
                budget = budget.saturating_sub(slice.len());
            }
        }
    }
    let _: Option<&JcsValue> = None;
}
