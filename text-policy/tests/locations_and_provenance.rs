//! The coordinate views that repairs and refusals carry: ranges in the original input's units,
//! and lists of disjoint ranges borrowed from the result.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::ops::Range;

use text_policy::{
    Admission, Attribution, Edition, Input, Location, OffsetUnit, Options, PackId, PackSet,
    PolicyBuilder, PresetId, Repertoire, RuleId, SourceEncoding, Spans,
};

const OPTIONS: Options = Options::for_max_input(4096);

/// The view's ranges hold the invariants of a disjoint location: two or more, ordered, with a gap
/// before each, read the same forwards, backwards and by covering range.
fn check_disjoint(spans: Spans<'_>, expected: &[Range<usize>]) {
    assert!(expected.len() >= 2);
    assert!(expected.windows(2).all(|pair| pair[0].end < pair[1].start));
    assert_eq!(spans.iter().collect::<Vec<_>>(), expected);
    assert_eq!(spans.iter().len(), expected.len());
    assert!(spans.iter().rev().eq(expected.iter().rev().cloned()));
    assert_eq!(
        spans.covering(),
        expected[0].start..expected[expected.len() - 1].end
    );
    assert_eq!(format!("{spans:?}"), format!("{expected:?}"));
}

#[test]
fn location_type_invariants() {
    // label@1 deletes the ZWSP and then the leading LF, space and tab: the outer whitespace
    // repair's source is the CR and the space and tab, on either side of the ZWSP.
    let label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap();
    let text = "\r\u{200B} \ta\u{00A0}";
    let units: Vec<u16> = text.encode_utf16().collect();
    let le: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    for (input, encoding, unit, expected) in [
        (
            Input::str(text),
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            [0..1, 4..6],
        ),
        (
            Input::utf16_units(&units),
            SourceEncoding::Utf16Native,
            OffsetUnit::Utf16Units,
            [0..1, 2..4],
        ),
        (
            Input::utf16_le_bytes(&le),
            SourceEncoding::Utf16Le,
            OffsetUnit::Bytes,
            [0..2, 4..8],
        ),
    ] {
        let Admission::Pass(accepted) = label.admit(input, &OPTIONS).unwrap() else {
            panic!("{input:?} is accepted");
        };
        assert_eq!(accepted.as_str(), "a");
        assert_eq!(accepted.ingress().encoding(), encoding);
        assert_eq!(accepted.ingress().offset_unit(), unit);
        let disjoint: Vec<_> = accepted
            .repairs()
            .iter()
            .filter_map(|repair| match repair.source() {
                Attribution::Disjoint(spans) => Some((repair.rule(), spans)),
                _ => None,
            })
            .collect();
        let [(rule, spans)] = disjoint.as_slice() else {
            panic!("{:?}", accepted.repairs());
        };
        assert_eq!(*rule, RuleId::OUTER_WHITESPACE_V1);
        check_disjoint(*spans, &expected);
    }

    // The deleted U+FEFF splits the mixed-script word's original location in two.
    let european = PackSet::new([
        PackId::LATIN_TEXT_V1,
        PackId::GREEK_TEXT_V1,
        PackId::CYRILLIC_TEXT_V1,
    ])
    .unwrap();
    let label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(european))
        .build()
        .unwrap();
    let Admission::Refuse(refused) = label.admit("x\u{FEFF}\u{E9}\u{430}", &OPTIONS).unwrap()
    else {
        panic!("a mixed-script word is refused");
    };
    let [violation] = refused.violations() else {
        panic!("{:?}", refused.violations());
    };
    let Location::Disjoint(spans) = violation.location() else {
        panic!("{violation:?}");
    };
    check_disjoint(spans, &[0..1, 4..8]);
}
