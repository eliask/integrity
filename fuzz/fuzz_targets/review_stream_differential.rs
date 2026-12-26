#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::inspection::review::{Medium, ReviewOutcome, ReviewRequest, ReviewStream, review};
use text_policy::stream::StreamEncoding;
use text_policy::{Edition, Input, OperationError, Options};
use text_policy_fuzz::{FuzzEncoding, expand_with_runs, split_by_cuts};

#[derive(Debug, Arbitrary)]
struct Case {
    medium_file: bool,
    shown_idx: u8,
    encoding: FuzzEncoding,
    tight: bool,
    stor_cap: u16,
    cuts: Vec<u8>,
    bytes: Vec<u8>,
}

fn run_review(
    req: ReviewRequest,
    enc: StreamEncoding,
    opts: Options,
    skim: bool,
    chunks: &[&[u8]],
) -> Result<ReviewOutcome, OperationError> {
    let mut s = ReviewStream::new(req, enc, opts);
    if !skim {
        s = s.without_skim();
    }
    for chunk in chunks {
        s.feed(chunk)?;
    }
    s.finish()
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    let medium = if case.medium_file {
        Medium::File
    } else {
        Medium::String
    };
    let shown = match case.shown_idx % 4 {
        0 => 0,
        1 => 1,
        2 => 4,
        _ => 64,
    };
    let Ok(req) = ReviewRequest::new(Edition::U18_0_2026, medium) else {
        return;
    };
    let req = req.shown(shown);
    let bytes = expand_with_runs(&mut u, case.bytes);
    let enc = case.encoding.stream_encoding();
    let chunks = split_by_cuts(&bytes, &case.cuts);

    let opts = if case.tight {
        Options::for_max_input(bytes.len().max(64) as u64)
            .with_storage_bytes(u64::from(case.stor_cap) * 64)
    } else {
        Options::for_max_input(bytes.len().max(1024) as u64)
    };

    let unskim_whole = run_review(req, enc, opts, false, &[&bytes]);
    let skim_whole = run_review(req, enc, opts, true, &[&bytes]);
    let skim_chunked = run_review(req, enc, opts, true, &chunks);
    let unskim_chunked = run_review(req, enc, opts, false, &chunks);

    // The skim can pass a clean combining mark with zero normalization scratch, whereas the
    // unskimmed path asks StorageAccount for scratch and hits `Err(Capacity { Storage, .. })`
    // under tight storage caps (see commit 2495a01).
    let tight_skim_scratch =
        |a: &Result<ReviewOutcome, OperationError>, b: &Result<ReviewOutcome, OperationError>| {
            case.tight
                && matches!(
                    a,
                    Ok(ReviewOutcome::Complete(_) | ReviewOutcome::InvalidEncoding(..))
                )
                && matches!(b, Err(OperationError::Capacity { .. }))
        };
    if !tight_skim_scratch(&skim_whole, &unskim_whole) {
        assert_eq!(
            skim_whole, unskim_whole,
            "ReviewStream skim whole vs unskimmed whole mismatch enc={enc:?} medium={medium:?} shown={shown}"
        );
    }
    if !tight_skim_scratch(&skim_chunked, &unskim_chunked) {
        assert_eq!(
            skim_chunked, unskim_chunked,
            "ReviewStream skim chunked vs unskimmed chunked mismatch enc={enc:?} medium={medium:?} shown={shown}"
        );
    }
    // When a tight storage cap runs with invalid UTF-8 in a later chunk, chunked mode can hit
    // `Err(Capacity)` on the valid prefix before decoding sees the later invalid byte, whereas
    // whole-text mode sees `InvalidEncoding` first. Every other case must match identically.
    let tight_enc_order = case.tight
        && ((matches!(unskim_chunked, Err(OperationError::Capacity { .. }))
            && matches!(unskim_whole, Ok(ReviewOutcome::InvalidEncoding(..))))
            || (matches!(unskim_whole, Err(OperationError::Capacity { .. }))
                && matches!(unskim_chunked, Ok(ReviewOutcome::InvalidEncoding(..)))));
    if !tight_enc_order {
        assert_eq!(
            unskim_chunked, unskim_whole,
            "ReviewStream unskimmed chunked vs whole mismatch enc={enc:?} medium={medium:?} shown={shown}"
        );
    }

    let input = match enc {
        StreamEncoding::Utf8 => Input::Utf8Bytes(&bytes),
        StreamEncoding::Utf16Le => Input::Utf16LeBytes(&bytes),
        StreamEncoding::Utf16Be => Input::Utf16BeBytes(&bytes),
        _ => return,
    };
    let whole_api = review(input, &req, &opts);
    if !tight_skim_scratch(&whole_api, &unskim_whole) {
        assert_eq!(
            whole_api, unskim_whole,
            "review() vs ReviewStream unskimmed whole mismatch enc={enc:?} medium={medium:?} shown={shown}"
        );
    }
});
