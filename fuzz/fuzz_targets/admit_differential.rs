#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::Input;
use text_policy_fuzz::{FuzzPolicy, assert_pass_counts, build_options, expand_with_runs};

#[derive(Debug, Arbitrary)]
struct Case {
    policy: FuzzPolicy,
    input_kind: u8,
    tight: bool,
    out_cap: u8,
    stor_cap: u16,
    diagnostic: bool,
    input_cap_tight: bool,
    input_cap: u8,
    bytes: Vec<u8>,
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    let policy = case.policy.build();
    let bytes = expand_with_runs(&mut u, case.bytes);
    let mut options = build_options(
        bytes.len() as u64,
        case.tight,
        case.out_cap,
        case.stor_cap,
        case.diagnostic,
    );
    if case.input_cap_tight {
        options = options.with_input_bytes(u64::from(case.input_cap));
    }

    match case.input_kind % 5 {
        0 => {
            if let Ok(s) = std::str::from_utf8(&bytes) {
                let fast = policy.admit(Input::Str(s), &options);
                let full = policy.admit_unskimmed(Input::Str(s), &options);
                assert_eq!(fast, full, "Str mismatch policy={policy}");
                assert_pass_counts(&fast);
            } else {
                let fast = policy.admit(Input::Utf8Bytes(&bytes), &options);
                let full = policy.admit_unskimmed(Input::Utf8Bytes(&bytes), &options);
                assert_eq!(fast, full, "Utf8Bytes mismatch policy={policy}");
                assert_pass_counts(&fast);
            }
        }
        1 => {
            let fast = policy.admit(Input::Utf8Bytes(&bytes), &options);
            let full = policy.admit_unskimmed(Input::Utf8Bytes(&bytes), &options);
            assert_eq!(fast, full, "Utf8Bytes mismatch policy={policy}");
            assert_pass_counts(&fast);
        }
        2 => {
            let fast = policy.admit(Input::Utf16LeBytes(&bytes), &options);
            let full = policy.admit_unskimmed(Input::Utf16LeBytes(&bytes), &options);
            assert_eq!(fast, full, "Utf16LeBytes mismatch policy={policy}");
            assert_pass_counts(&fast);
        }
        3 => {
            let fast = policy.admit(Input::Utf16BeBytes(&bytes), &options);
            let full = policy.admit_unskimmed(Input::Utf16BeBytes(&bytes), &options);
            assert_eq!(fast, full, "Utf16BeBytes mismatch policy={policy}");
            assert_pass_counts(&fast);
        }
        _ => {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            let fast = policy.admit(Input::Utf16Units(&units), &options);
            let full = policy.admit_unskimmed(Input::Utf16Units(&units), &options);
            assert_eq!(fast, full, "Utf16Units mismatch policy={policy}");
            assert_pass_counts(&fast);
        }
    }
});
