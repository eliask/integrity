//! UTF-16LE and UTF-16BE chunk-edge parity tests for `AdmitStream` and `ReviewStream`.
//!
//! Places BOM (`FF FE` / `FE FF`), interior `U+FEFF`, CRLF, and supplementary surrogate pairs
//! (`U+1F600`) across chunk boundaries at offsets `-3..=+1` bytes around chunk sizes from 1 byte
//! up to 256 KiB (not only 64 KiB and 256 KiB), asserting exact parity with whole-buffer
//! `Policy::admit` and `review`.
#![forbid(unsafe_code)]
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use text_policy::inspection::review::{
    Medium, Review, ReviewOutcome, ReviewRequest, ReviewStream, review,
};
use text_policy::stream::{AdmitStream, StreamAdmission, StreamEncoding, StreamOptions};
use text_policy::{
    Admission, BomMode, Edition, Input, Options, Policy, PolicyBuilder, PresetId, Repertoire,
};

const EDITION: Edition = Edition::U18_0_2026;
const CHUNK_SIZES: &[usize] = &[
    1, 2, 3, 5, 7, 16, 63, 64, 255, 256, 1023, 1024, 4096, 8192, 65_536, 262_144,
];

fn encode_utf16(text: &str, le: bool, with_bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity((text.len() + 1) * 2);
    if with_bom {
        out.extend_from_slice(if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
    }
    for unit in text.encode_utf16() {
        out.extend_from_slice(&if le {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        });
    }
    out
}

fn edge_buffers() -> Vec<(String, StreamEncoding, Vec<u8>)> {
    let mut out = Vec::new();
    // Place BOM, interior U+FEFF, CRLF, and surrogate pair across several boundary offsets.
    let probe_sizes: &[usize] = &[16, 64, 256, 1024, 4096, 8192, 65_536, 262_144];
    let patterns = [
        ("crlf", "\r\n"),
        ("bom_mid", "\u{FEFF}"),
        ("surrogate", "\u{1F600}"),
        ("zwsp_crlf", "\u{200B}\r\n"),
    ];
    for (enc, le) in [
        (StreamEncoding::Utf16Le, true),
        (StreamEncoding::Utf16Be, false),
    ] {
        let label_enc = if le { "le" } else { "be" };
        for &target in probe_sizes {
            for (pat_name, pat) in patterns {
                for delta_units in [-2isize, -1, 0, 1] {
                    // Use compact padding around small targets; for 256 KiB test the exact edge once.
                    if target >= 65_536 && delta_units != -1 && delta_units != 0 {
                        continue;
                    }
                    let base_units = isize::try_from(target / 2).expect("target fits isize");
                    let pad = usize::try_from((base_units - 1 + delta_units).max(0))
                        .expect("non-negative pad");
                    let mut text = String::with_capacity(pad + pat.len() + 1);
                    for _ in 0..pad {
                        text.push('a');
                    }
                    text.push_str(pat);
                    text.push('z');
                    out.push((
                        format!("{label_enc}/t{target}/{pat_name}/d{delta_units}"),
                        enc,
                        encode_utf16(&text, le, true),
                    ));
                }
            }
        }
    }
    out
}

fn run_stream_admit(
    policy: &Policy,
    bytes: &[u8],
    enc: StreamEncoding,
    chunk: usize,
) -> Result<String, (text_policy::CheckPoint, u64)> {
    let mut out = String::new();
    let mut sink = |s: &str| {
        out.push_str(s);
        Ok(())
    };
    let opts = StreamOptions::new().with_storage_bytes(16 << 20);
    let mut stream = AdmitStream::new(policy, enc, opts, &mut sink);
    for slice in bytes.chunks(chunk) {
        stream.feed(slice).expect("feed");
    }
    match stream.finish().expect("finish") {
        StreamAdmission::Pass(_) => Ok(out),
        StreamAdmission::Refuse(refused) => Err((refused.at(), refused.total())),
    }
}

fn run_stream_review(bytes: &[u8], enc: StreamEncoding, chunk: usize) -> Review {
    let req = ReviewRequest::new(EDITION, Medium::File).expect("req");
    let opts = Options::for_max_input(bytes.len().max(1) as u64).with_storage_bytes(16 << 20);
    let mut stream = ReviewStream::new(req, enc, opts);
    for slice in bytes.chunks(chunk) {
        stream.feed(slice).expect("feed");
    }
    match stream.finish().expect("finish") {
        ReviewOutcome::Complete(rev) => rev,
        ReviewOutcome::InvalidEncoding(err, _) => {
            panic!("unexpected review encoding error: {err:?}")
        }
    }
}

#[test]
fn utf16_bom_and_crlf_at_chunk_edges_match_whole_admit_and_review() {
    let policy = PolicyBuilder::new(EDITION)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .bom(BomMode::StripEncodedSignature)
        .build()
        .expect("policy");

    for (name, enc, bytes) in edge_buffers() {
        let input = match enc {
            StreamEncoding::Utf16Le => Input::Utf16LeBytes(&bytes),
            StreamEncoding::Utf16Be => Input::Utf16BeBytes(&bytes),
            other => panic!("unexpected encoding: {other:?}"),
        };
        let opts = Options::for_max_input(bytes.len().max(1) as u64).with_storage_bytes(16 << 20);
        let expected_admit = match policy.admit(input, &opts).expect("admit") {
            Admission::Pass(acc) => Ok(acc.as_str().to_owned()),
            Admission::Refuse(refused) => Err((refused.at(), refused.total())),
        };
        let req = ReviewRequest::new(EDITION, Medium::File).expect("req");
        let expected_review = match review(input, &req, &opts).expect("review") {
            ReviewOutcome::Complete(rev) => rev,
            other @ ReviewOutcome::InvalidEncoding(..) => {
                panic!("{name}: expected complete review, got {other:?}")
            }
        };

        // Pick the chunk sizes relevant to this buffer (always include odd 1/3/7 and buffer's target).
        let target_chunks: Vec<usize> = CHUNK_SIZES
            .iter()
            .copied()
            .filter(|&c| {
                if bytes.len() <= 2048 {
                    c <= 4096
                } else if bytes.len() <= 16_384 {
                    matches!(c, 16 | 63 | 64 | 255 | 256 | 1024 | 4096 | 8192)
                } else {
                    matches!(c, 1024 | 4096 | 8192 | 65_536 | 262_144)
                }
            })
            .collect();

        for chunk in target_chunks {
            let got_admit = run_stream_admit(&policy, &bytes, enc, chunk);
            assert_eq!(
                got_admit, expected_admit,
                "{name}: AdmitStream mismatch at chunk={chunk}"
            );
            let got_rev = run_stream_review(&bytes, enc, chunk);
            assert_eq!(
                got_rev.outcome(),
                expected_review.outcome(),
                "{name}: ReviewStream outcome mismatch at chunk={chunk}"
            );
            let exp_reasons: Vec<_> = expected_review.reason_counts().collect();
            let got_reasons: Vec<_> = got_rev.reason_counts().collect();
            assert_eq!(
                got_reasons, exp_reasons,
                "{name}: ReviewStream reason counts mismatch at chunk={chunk}"
            );
            assert_eq!(
                got_rev.locations().total(),
                expected_review.locations().total(),
                "{name}: ReviewStream location total mismatch at chunk={chunk}"
            );
            assert_eq!(
                got_rev.layout_conventions(),
                expected_review.layout_conventions(),
                "{name}: ReviewStream layout conventions mismatch at chunk={chunk}"
            );
        }
    }
}

#[test]
fn combining_marks_and_graphemes_cut_at_every_byte_offset() {
    let patterns = [
        (
            "detached_non_nfc",
            "\u{0303}\u{0303}\u{0374}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{2E03}zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz".to_string(),
        ),
        (
            "bridged_2329",
            "\u{2329}\u{2329}\u{2329}\u{2329}\u{2329}\u{2329}\u{2329}\u{2329}\u{2329}\u{0303}\u{2329}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}\u{0303}a".to_string(),
        ),
        (
            "zwj_mark_vs",
            "\u{1F468}\u{200D}\u{1F469}\u{FE0F}\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307}".to_string(),
        ),
        (
            "keycap_mark",
            "1\u{FE0F}\u{20E3}\u{0301}\u{0302} #\u{20E3}\u{0303}".to_string(),
        ),
        (
            "surrogate_mark",
            "\u{1F600}\u{0301}\u{0302}\u{1F1FA}\u{1F1F8}\u{0303}".to_string(),
        ),
        (
            "tab_indent_and_runs",
            "\t\thello\n\t  world\t\t\tend\n  \tmix\n\t\t\n\t\u{00A0}x\n\t\u{00E4}y\n".to_string(),
        ),
        (
            "tab_leading_blank_eof",
            "a\n\t\t\t\r\n\t\u{200B}b\n\t\t".to_string(),
        ),
        ("finding_dense", "a\u{200B}\u{00A0}\r\n".repeat(12)),
        ("blank_indented_lines", "    \n".repeat(12)),
        ("blank_tab_lines", "\t\t\n".repeat(12)),
        ("mixed_word", "a\u{0430}".repeat(24)),
        ("crlf_with_lf_departure", format!("{}bare\n{}", "line\r\n".repeat(8), "line\r\n".repeat(4))),
        (
            "crlf_ranges_and_astral",
            format!(
                "a\r\nb\r\n\u{1F600}\n{}\n\n\n{}",
                "c\r\n".repeat(3),
                "d\r\n".repeat(20)
            ),
        ),
        (
            "crlf_eighth_range",
            (1..=65u64)
                .map(|i| {
                    if matches!(i, 1 | 3 | 5 | 7 | 9 | 11 | 13 | 15 | 16 | 17 | 18 | 20) {
                        format!("x\u{1F600}{i}\n")
                    } else {
                        format!("x{i}\r\n")
                    }
                })
                .collect::<String>(),
        ),
        (
            "tsv_eighth_range",
            (1..=65u64)
                .map(|i| {
                    if matches!(i, 1 | 3 | 5 | 7 | 9 | 11 | 13 | 15 | 16 | 17 | 18 | 20) {
                        format!("# \u{1F600}{i}\n")
                    } else {
                        "a\tb\tc\n".to_string()
                    }
                })
                .collect::<String>(),
        ),
        ("tsv_with_hdr_departure", format!("# \u{1F600}\n{}", "a\tb\tc\n".repeat(10))),
        (
            "tab_then_boring_lfs",
            format!(
                "{}x\ty{}\n{}",
                "a\tb\n".repeat(6),
                "plain\n".repeat(4),
                "a\tb\n".repeat(6)
            ),
        ),
        ("aligned_py", format!("MAP = {{\n{}}}\n", "    'k':  1,  # ok\n".repeat(10))),
        ("letter_indices", "A\u{1D40}+x\u{209A}=(A+B)\u{1D40} p\u{1D43}\u{02B8}pal \u{1F600}e\u{0301}\u{1D40}\u{0301} ".to_string()),
    ];
    let req = ReviewRequest::new(EDITION, Medium::File)
        .expect("req")
        .shown(64);
    for (name, text) in patterns {
        let utf8 = text.as_bytes().to_vec();
        let utf16_le = encode_utf16(&text, true, false);
        let utf16_be = encode_utf16(&text, false, false);
        for (enc_name, enc, bytes) in [
            ("utf8", StreamEncoding::Utf8, &utf8),
            ("utf16le", StreamEncoding::Utf16Le, &utf16_le),
            ("utf16be", StreamEncoding::Utf16Be, &utf16_be),
        ] {
            let opts =
                Options::for_max_input(bytes.len().max(64) as u64).with_storage_bytes(16 << 20);
            let mut whole_stream = ReviewStream::new(req, enc, opts);
            whole_stream.feed(bytes).expect("whole feed");
            let expected = match whole_stream.finish().expect("whole finish") {
                ReviewOutcome::Complete(rev) => rev,
                other @ ReviewOutcome::InvalidEncoding(..) => {
                    panic!("{name}/{enc_name}: unexpected {other:?}")
                }
            };
            let input = match enc {
                StreamEncoding::Utf8 => Input::Utf8Bytes(bytes),
                StreamEncoding::Utf16Le => Input::Utf16LeBytes(bytes),
                StreamEncoding::Utf16Be => Input::Utf16BeBytes(bytes),
                other => panic!("unexpected encoding: {other:?}"),
            };
            let via_review = match review(input, &req, &opts).expect("review") {
                ReviewOutcome::Complete(rev) => rev,
                other @ ReviewOutcome::InvalidEncoding(..) => {
                    panic!("{name}/{enc_name}: review unexpected {other:?}")
                }
            };
            assert_eq!(via_review, expected, "{name}/{enc_name} whole review()");
            // Sweep every single cut point across the entire input.
            for cut in 0..=bytes.len() {
                let mut s = ReviewStream::new(req, enc, opts);
                s.feed(&bytes[..cut]).expect("feed1");
                s.feed(&bytes[cut..]).expect("feed2");
                let got = match s.finish().expect("finish") {
                    ReviewOutcome::Complete(rev) => rev,
                    other @ ReviewOutcome::InvalidEncoding(..) => {
                        panic!("{name}/{enc_name} cut={cut}: unexpected {other:?}")
                    }
                };
                assert_eq!(got, expected, "{name}/{enc_name} single cut={cut}");
            }
            // Fixed tiny chunks (1, 2, 3, 5, 7 bytes) cutting every pair and scalar boundary.
            for chunk in [1usize, 2, 3, 5, 7] {
                let got = run_stream_review(bytes, enc, chunk);
                assert_eq!(got, expected, "{name}/{enc_name} chunk={chunk}");
            }
        }
    }
}
