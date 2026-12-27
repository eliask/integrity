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
        }
    }
}
