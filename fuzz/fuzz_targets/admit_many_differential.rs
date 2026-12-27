#![no_main]

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use text_policy::Input;
use text_policy_fuzz::{FuzzPolicy, build_options};

#[derive(Debug, Arbitrary)]
struct Item {
    kind: u8,
    bytes: Vec<u8>,
}

#[derive(Debug, Arbitrary)]
struct Case {
    policy: FuzzPolicy,
    tight: bool,
    out_cap: u8,
    stor_cap: u16,
    diagnostic: bool,
    items: Vec<Item>,
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(case) = Case::arbitrary(&mut u) else {
        return;
    };
    let policy = case.policy.build();
    let max_len = case
        .items
        .iter()
        .take(16)
        .map(|it| it.bytes.len() as u64)
        .max()
        .unwrap_or(0);
    let options = build_options(
        max_len,
        case.tight,
        case.out_cap,
        case.stor_cap,
        case.diagnostic,
    );

    let utf16_bufs: Vec<Vec<u16>> = case
        .items
        .iter()
        .take(16)
        .map(|it| {
            it.bytes
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect()
        })
        .collect();

    let inputs: Vec<Input<'_>> = case
        .items
        .iter()
        .take(16)
        .zip(utf16_bufs.iter())
        .map(|(it, units)| match it.kind % 5 {
            0 => match std::str::from_utf8(&it.bytes) {
                Ok(s) => Input::Str(s),
                Err(_) => Input::Utf8Bytes(&it.bytes),
            },
            1 => Input::Utf8Bytes(&it.bytes),
            2 => Input::Utf16LeBytes(&it.bytes),
            3 => Input::Utf16BeBytes(&it.bytes),
            _ => Input::Utf16Units(units.as_slice()),
        })
        .collect();

    let batched: Vec<_> = policy
        .admit_many(inputs.iter().copied(), &options)
        .collect();
    assert_eq!(batched.len(), inputs.len());
    for (idx, (&inp, batch_res)) in inputs.iter().zip(batched.iter()).enumerate() {
        let single = policy.admit(inp, &options);
        let unskimmed = policy.admit_unskimmed(inp, &options);
        assert_eq!(
            batch_res, &single,
            "admit_many vs admit mismatch at {idx} policy={policy}"
        );
        assert_eq!(
            batch_res, &unskimmed,
            "admit_many vs admit_unskimmed mismatch at {idx} policy={policy}"
        );
    }
});
