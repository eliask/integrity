#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::{Edition, Policy};
use text_policy_fuzz::{FuzzPolicy, pinned_with_checksum};

#[derive(Debug, Arbitrary)]
struct Case {
    mode: u8,
    raw: String,
    policy: FuzzPolicy,
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    let edition = Edition::U18_0_2026;

    match case.mode % 3 {
        0 => {
            // Mode A: arbitrary raw bytes to both parsers.
            if let Ok(p) = Policy::parse(case.raw.as_bytes()) {
                let canon = p.to_string();
                assert_eq!(canon, case.raw, "parse accepted non-canonical string");
                assert_eq!(Policy::parse(&canon), Ok(p.clone()));
                assert_eq!(Policy::parse_or_expand(&canon, edition), Ok(p));
            }
            if let Ok(p) = Policy::parse_or_expand(case.raw.as_bytes(), edition) {
                let canon = p.to_string();
                let reparsed = Policy::parse(&canon)
                    .expect("parse_or_expand output must parse as canonical tp1");
                assert_eq!(reparsed, p);
                assert_eq!(reparsed.to_string(), canon);
                assert_eq!(Policy::parse_or_expand(&canon, edition), Ok(p));
            }
        }
        1 => {
            // Mode B: forge a valid tp1: checksum so the fuzzer explores past ChecksumMismatch.
            let body = if case.raw.starts_with("tp1:") {
                case.raw.clone()
            } else {
                format!("tp1:{}:{}", edition.id(), case.raw)
            };
            let forged = pinned_with_checksum(&body);
            if let Ok(p) = Policy::parse(&forged) {
                let canon = p.to_string();
                assert_eq!(canon, forged, "forged parse accepted non-canonical string");
                assert_eq!(Policy::parse(&canon), Ok(p.clone()));
                assert_eq!(Policy::parse_or_expand(&canon, edition), Ok(p));
            }
            let _ = Policy::parse_or_expand(&forged, edition);
        }
        _ => {
            // Mode C: structured policy round-trip.
            let policy = case.policy.build();
            let canon = policy.to_string();
            let reparsed = Policy::parse(&canon).expect("built policy must round-trip via parse");
            assert_eq!(reparsed, policy);
            assert_eq!(reparsed.to_string(), canon);
            let expanded = Policy::parse_or_expand(&canon, edition)
                .expect("built policy must round-trip via parse_or_expand");
            assert_eq!(expanded, policy);
            assert_eq!(expanded.to_string(), canon);
        }
    }
});
