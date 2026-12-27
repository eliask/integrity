#![no_main]

use std::ops::Range;

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::stream::{StreamDecoder, StreamEncoding, StreamEncodingFailure};
use text_policy::{
    Admission, BomMode, CheckPoint, Edition, EncodingErrorKind, Input, Location, Options,
    PolicyBuilder, Reason,
};
use text_policy_fuzz::{FuzzEncoding, split_by_cuts};

#[derive(Debug, Arbitrary)]
struct Case {
    encoding: FuzzEncoding,
    strip_bom: bool,
    prepend_kind: u8,
    cuts: Vec<u8>,
    bytes: Vec<u8>,
}

fn run_decoder(
    enc: StreamEncoding,
    bom: BomMode,
    chunks: &[&[u8]],
) -> Result<(String, Option<Range<u64>>), StreamEncodingFailure> {
    let mut dec = StreamDecoder::new(enc, bom);
    let mut out = String::new();
    for chunk in chunks {
        dec.feed(chunk, |s| out.push_str(s))?;
    }
    let sig = dec.finish(|s| out.push_str(s))?;
    Ok((out, sig))
}

fn build_input_bytes(kind: u8, raw: &[u8]) -> Vec<u8> {
    let prefix: &[u8] = match kind % 10 {
        0 => &[],
        1 => &[0xEF, 0xBB, 0xBF],
        2 => &[0xEF, 0xBB, 0xBF, b'#', b'!'],
        3 => &[0xFF, 0xFE],
        4 => &[0xFF, 0xFE, b'#', 0x00, b'!', 0x00],
        5 => &[0xFE, 0xFF],
        6 => &[0xFE, 0xFF, 0x00, b'#', 0x00, b'!'],
        7 => &[0x00, 0xD8, 0x00, 0xDC], // valid surrogate pair LE
        8 => &[0xD8, 0x00, 0xDC, 0x00], // valid surrogate pair BE
        _ => &[0x00, 0xD8, 0x61, 0x00], // lone high surrogate LE
    };
    let mut out = Vec::with_capacity(prefix.len() + raw.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(raw);
    out
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    let enc = case.encoding.stream_encoding();
    let bom = if case.strip_bom {
        BomMode::StripEncodedSignature
    } else {
        BomMode::Text
    };
    let bytes = build_input_bytes(case.prepend_kind, &case.bytes);
    let chunks = split_by_cuts(&bytes, &case.cuts);
    let byte_chunks: Vec<&[u8]> = bytes.chunks(1).collect();

    let whole = run_decoder(enc, bom, &[&bytes]);
    let chunked = run_decoder(enc, bom, &chunks);
    let by_byte = run_decoder(enc, bom, &byte_chunks);

    assert_eq!(
        chunked, whole,
        "StreamDecoder chunked vs whole mismatch enc={enc:?} bom={bom:?}"
    );
    assert_eq!(
        by_byte, whole,
        "StreamDecoder 1-byte vs whole mismatch enc={enc:?} bom={bom:?}"
    );

    // Cross-check against decode_ingress via cached permit-all policies with matching BomMode.
    static TEXT_POLICY: std::sync::OnceLock<text_policy::Policy> = std::sync::OnceLock::new();
    static STRIP_POLICY: std::sync::OnceLock<text_policy::Policy> = std::sync::OnceLock::new();
    let policy = match bom {
        BomMode::Text => TEXT_POLICY.get_or_init(|| {
            PolicyBuilder::new(Edition::U18_0_2026)
                .bom(BomMode::Text)
                .build()
                .expect("permit-all text policy builds")
        }),
        BomMode::StripEncodedSignature => STRIP_POLICY.get_or_init(|| {
            PolicyBuilder::new(Edition::U18_0_2026)
                .bom(BomMode::StripEncodedSignature)
                .build()
                .expect("permit-all strip policy builds")
        }),
        _ => return,
    };
    let opts = Options::for_max_input(bytes.len().max(1024) as u64);
    let input = match enc {
        StreamEncoding::Utf8 => Input::Utf8Bytes(&bytes),
        StreamEncoding::Utf16Le => Input::Utf16LeBytes(&bytes),
        StreamEncoding::Utf16Be => Input::Utf16BeBytes(&bytes),
        _ => return,
    };
    let adm = policy
        .admit(input, &opts)
        .expect("permit-all admit within caps");
    match (&whole, adm) {
        (Ok((text, sig)), Admission::Pass(acc)) => {
            assert_eq!(acc.as_str(), text.as_str(), "decoder vs ingress text");
            let expected_sig = sig.as_ref().map(|r| r.start as usize..r.end as usize);
            assert_eq!(
                acc.ingress().consumed_signature(),
                expected_sig,
                "decoder vs ingress signature"
            );
        }
        (Err(fail), Admission::Refuse(refused)) => {
            assert_eq!(refused.at(), CheckPoint::Ingress);
            let v = &refused.violations()[0];
            assert_eq!(*v.reason(), Reason::InvalidEncoding(fail.kind()));
            assert_eq!(
                v.location(),
                Location::Exact(fail.start() as usize..fail.end() as usize)
            );
        }
        (w, a) => {
            panic!("decoder/ingress verdict mismatch enc={enc:?} bom={bom:?}: {w:?} vs {a:?}")
        }
    }

    // Independent stdlib oracle for BomMode::Text.
    if bom == BomMode::Text {
        match enc {
            StreamEncoding::Utf8 => match (std::str::from_utf8(&bytes), &whole) {
                (Ok(s), Ok((got, None))) => assert_eq!(got, s),
                (Err(_), Err(f)) => assert_eq!(f.kind(), EncodingErrorKind::InvalidUtf8),
                (r, g) => panic!("utf8 stdlib mismatch: {r:?} vs {g:?}"),
            },
            StreamEncoding::Utf16Le | StreamEncoding::Utf16Be => {
                if bytes.len() % 2 == 1 {
                    if let Ok(_) = &whole {
                        panic!(
                            "odd UTF-16 byte length must fail: enc={enc:?} len={}",
                            bytes.len()
                        );
                    }
                } else {
                    let units: Vec<u16> = bytes
                        .chunks_exact(2)
                        .map(|p| {
                            if enc == StreamEncoding::Utf16Le {
                                u16::from_le_bytes([p[0], p[1]])
                            } else {
                                u16::from_be_bytes([p[0], p[1]])
                            }
                        })
                        .collect();
                    let oracle: Result<String, _> = char::decode_utf16(units).collect();
                    match (oracle, &whole) {
                        (Ok(s), Ok((got, None))) => assert_eq!(got, &s),
                        (Err(_), Err(_)) => {}
                        (r, g) => panic!("utf16 stdlib mismatch enc={enc:?}: {r:?} vs {g:?}"),
                    }
                }
            }
            _ => {}
        }
    }
});
