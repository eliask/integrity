//! `Policy::admit_many` gives each input what `Policy::admit` gives it alone: passes, repairs,
//! refusals at every stage and capacity errors, mixed in one batch and in every ingress form.
#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use text_policy::{
    Admission, CheckPoint, Edition, Input, LimitBounds, OperationError, Options, Policy,
    PolicyBuilder, PresetId, Unit,
};

/// `prose@1` with at most 12 graphemes, so a long value is refused at the output.
fn prose_short() -> Policy {
    PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(12),
            },
        )
        .build()
        .unwrap()
}

/// `text` as UTF-16 code units, and as little- and big-endian bytes.
fn utf16(text: &str) -> (Vec<u16>, Vec<u8>, Vec<u8>) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let le = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    let be = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
    (units, le, be)
}

/// Whether `result` is a pass that repaired something.
fn repaired(result: &Result<Admission<'_>, OperationError>) -> bool {
    match result {
        Ok(Admission::Pass(accepted)) => !accepted.repairs().is_empty(),
        _ => false,
    }
}

#[test]
fn each_input_of_a_batch_gets_what_it_gets_alone() {
    let policy = prose_short();
    let options = policy.options_for_input(64);
    let (units, le, be) = utf16("Hyvää päivää");
    let lone_surrogate = [0x61, 0xD800, 0x62];
    let over_cap = "a".repeat(65);
    let inputs = [
        Input::Str("Hyvää päivää"),
        Input::Str("a\r\nb"),
        Input::Str("e\u{301}"),
        Input::Str("a \u{301}"),
        Input::Str("a\u{202E}b"),
        Input::Str("kolmetoista merkkiä"),
        Input::Utf8Bytes(b"ab\xffc"),
        Input::Utf16Units(&lone_surrogate),
        Input::Str(""),
        Input::Str(&over_cap),
        Input::Utf16Units(&units),
        Input::Utf16LeBytes(&le),
        Input::Utf16BeBytes(&be),
        Input::Utf16LeBytes(b"a\x00b"),
    ];
    let alone: Vec<_> = inputs
        .iter()
        .map(|&input| policy.admit(input, &options))
        .collect();
    let batch: Vec<_> = policy.admit_many(inputs, &options).collect();
    assert_eq!(batch, alone);

    // The batch covers a pass with and without repairs, a refusal at every stage and an input
    // over the cap between valid ones.
    let stages: Vec<CheckPoint> = batch
        .iter()
        .filter_map(|result| match result {
            Ok(Admission::Refuse(refused)) => Some(refused.at()),
            _ => None,
        })
        .collect();
    for stage in [
        CheckPoint::Ingress,
        CheckPoint::Candidate,
        CheckPoint::Output,
    ] {
        assert!(stages.contains(&stage), "{stage:?} in {stages:?}");
    }
    assert!(
        stages
            .iter()
            .any(|stage| matches!(stage, CheckPoint::Repair(_))),
        "{stages:?}"
    );
    assert!(batch.iter().any(repaired));
    assert!(matches!(batch[0], Ok(Admission::Pass(_))) && !repaired(&batch[0]));
    assert!(matches!(
        batch[9],
        Err(OperationError::InputTooLarge { .. })
    ));
    assert!(matches!(batch[10], Ok(Admission::Pass(_))));
}

#[test]
fn a_capacity_error_stays_with_its_input() {
    let policy = prose_short();
    // Room for 8 bytes of output: the four-letter values fit, the long one does not.
    let options = policy.options_for_input(64).with_output_bytes(8);
    let inputs = ["abcd", "Hyvää päivää", "", "efgh"];
    let alone: Vec<_> = inputs
        .iter()
        .map(|&input| policy.admit(input, &options))
        .collect();
    let batch: Vec<_> = policy.admit_many(inputs, &options).collect();
    assert_eq!(batch, alone);
    assert!(matches!(batch[1], Err(OperationError::Capacity { .. })));
    assert!(batch.iter().filter(|result| result.is_ok()).count() == 3);
}

#[test]
fn an_empty_batch_gives_nothing() {
    let policy = prose_short();
    let none: [&str; 0] = [];
    assert_eq!(
        policy.admit_many(none, &Options::for_max_input(64)).count(),
        0
    );
}
