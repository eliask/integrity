#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::stream::{AdmitStream, StreamAdmission, StreamEncoding, StreamOptions};
use text_policy::{Admission, Input, OperationError, Options, Policy, Resource};
use text_policy_fuzz::{
    FuzzEncoding, FuzzPolicy, assert_kept_repairs_match, assert_stream_pass_counts,
    expand_with_runs, split_by_cuts, stream_record, whole_record,
};

#[derive(Debug, Arbitrary)]
struct Case {
    policy: FuzzPolicy,
    encoding: FuzzEncoding,
    tight: bool,
    out_cap: u8,
    stor_cap: u16,
    kept_repairs_cap: u8,
    cuts: Vec<u8>,
    bytes: Vec<u8>,
}

fn run_stream(
    policy: &Policy,
    encoding: StreamEncoding,
    opts: StreamOptions,
    chunks: &[&[u8]],
) -> (Result<StreamAdmission, OperationError>, Vec<u8>) {
    let mut output = Vec::new();
    let mut sink = |chunk: &str| -> Result<(), OperationError> {
        output.extend_from_slice(chunk.as_bytes());
        Ok(())
    };
    let mut stream = AdmitStream::new(policy, encoding, opts, &mut sink);
    for chunk in chunks {
        if let Err(err) = stream.feed(chunk) {
            return (Err(err), output);
        }
    }
    let res = stream.finish();
    (res, output)
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    let policy = case.policy.build();
    let bytes = expand_with_runs(&mut u, case.bytes);
    let enc = case.encoding.stream_encoding();
    let chunks = split_by_cuts(&bytes, &case.cuts);

    let stream_opts = if case.tight {
        StreamOptions::new()
            .with_output_bytes(u64::from(case.out_cap))
            .with_storage_bytes(u64::from(case.stor_cap) * 64)
            .with_kept_repairs_cap(usize::from(case.kept_repairs_cap))
    } else {
        StreamOptions::new().with_kept_repairs_cap(usize::from(case.kept_repairs_cap))
    };

    let (whole_res, whole_out) = run_stream(&policy, enc, stream_opts, &[&bytes]);
    let (chunk_res, chunk_out) = run_stream(&policy, enc, stream_opts, &chunks);

    // When a tight output/storage cap runs alongside invalid UTF-8 in a later chunk, chunked mode
    // can hit `Err(Capacity)` on the valid prefix before decoding sees the later invalid byte,
    // whereas whole-text mode sees `InvalidEncoding` first.
    let tight_enc_order = case.tight
        && ((matches!(chunk_res, Err(OperationError::Capacity { .. }))
            && matches!(
                whole_res,
                Ok(StreamAdmission::Refuse(ref r)) if r.at() == text_policy::CheckPoint::Ingress
            ))
            || (matches!(whole_res, Err(OperationError::Capacity { .. }))
                && matches!(
                    chunk_res,
                    Ok(StreamAdmission::Refuse(ref r)) if r.at() == text_policy::CheckPoint::Ingress
                )));
    // A normalization segment that a chunk boundary, or the decoder's 512-byte UTF-16 batch,
    // splits is held in working storage until it ends, so under a tight storage cap either
    // feeding can stop on storage where the other goes on.
    let tight_storage = case.tight
        && [&whole_res, &chunk_res].into_iter().any(|res| {
            matches!(
                res,
                Err(OperationError::Capacity {
                    resource: Resource::Storage,
                    ..
                })
            )
        });
    if !tight_enc_order && !tight_storage {
        assert_eq!(
            whole_res, chunk_res,
            "AdmitStream whole vs chunked mismatch policy={policy} enc={enc:?}"
        );
    }
    // Tentative output emitted before `finish()` must be discarded on Refuse/Err, so emitted bytes
    // only have to agree when the stream passes.
    if matches!(
        (&whole_res, &chunk_res),
        (Ok(StreamAdmission::Pass(_)), Ok(StreamAdmission::Pass(_)))
    ) {
        assert_eq!(
            whole_out, chunk_out,
            "AdmitStream emitted bytes mismatch policy={policy} enc={enc:?}"
        );
    }
    if let Ok(StreamAdmission::Pass(accepted)) = &whole_res {
        assert_stream_pass_counts(accepted, &whole_out);
    }

    if !case.tight {
        let input = match enc {
            StreamEncoding::Utf8 => Input::Utf8Bytes(&bytes),
            StreamEncoding::Utf16Le => Input::Utf16LeBytes(&bytes),
            StreamEncoding::Utf16Be => Input::Utf16BeBytes(&bytes),
            _ => return,
        };
        let opts = Options::for_max_input(bytes.len().max(1024) as u64);
        if let (Ok(s_adm), Ok(w_adm)) = (whole_res, policy.admit_unskimmed(input, &opts)) {
            assert_eq!(
                stream_record(&s_adm, whole_out),
                whole_record(&w_adm),
                "AdmitStream vs admit_unskimmed mismatch policy={policy} enc={enc:?}"
            );
            if let (StreamAdmission::Pass(s), Admission::Pass(w)) = (&s_adm, &w_adm) {
                assert_kept_repairs_match(s, w);
            }
        }
    }
});
