//! Admission results across the five ingress forms: passes, encoding, rule, conflict and limit
//! refusals with their original locations, and the caps and kept detail that never change a
//! result. Also the inspection counts and characters each ingress form gives.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod coordinates;
}

use std::borrow::Cow;

use support::coordinates::Place;

#[cfg(feature = "anatomy")]
use text_policy::Class;
use text_policy::Edition;
#[cfg(feature = "anatomy")]
use text_policy::inspection::{
    DetailRequest, Inspection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{
    Accepted, Action, Admission, Attribution, BomMode, BuildError, CheckPoint, ConflictCause,
    Direction, EncodingErrorKind, Input, LimitBounds, MatchKind, OffsetUnit, OperationError,
    Options, PackId, Policy, PolicyBuilder, PresetId, Reason, Refused, RepairImpact, Repertoire,
    Resource, RuleId, SourceEncoding, Subject, Unit,
};

const FULL: Options = Options::for_max_input(1_000_000);

fn exact(start: usize, end: usize) -> Place {
    Place::Exact(start..end)
}

fn nfc_profile(strip_bom: bool) -> Policy {
    let bom = if strip_bom {
        BomMode::StripEncodedSignature
    } else {
        BomMode::Text
    };
    PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .bom(bom)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap()
}

fn prose_latin() -> Policy {
    PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .build()
        .unwrap()
}

fn passed<'a>(policy: &Policy, input: impl Into<Input<'a>>, options: &Options) -> Accepted<'a> {
    match policy.admit(input, options).unwrap() {
        Admission::Pass(accepted) => accepted,
        Admission::Refuse(refused) => panic!("expected a pass, got {refused:?}"),
    }
}

fn refused<'a>(policy: &Policy, input: impl Into<Input<'a>>, options: &Options) -> Refused {
    match policy.admit(input, options).unwrap() {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("expected a refusal, got {:?}", accepted.as_str()),
    }
}

/// Each violation's reason and location, in order.
fn witnesses(refused: &Refused) -> Vec<(Reason, Place)> {
    refused
        .violations()
        .iter()
        .map(|violation| (*violation.reason(), Place::location(violation.location())))
        .collect()
}

fn scalar_kind(scalar: char) -> MatchKind {
    MatchKind::Scalar {
        scalar,
        classes: Edition::U18_0_2026.classes(scalar),
    }
}

fn limit(unit: Unit, direction: Direction, bound: u64, actual: u64) -> (Reason, Place) {
    (
        Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        },
        Place::WholeField,
    )
}

fn max_bytes(max: u64) -> Policy {
    PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(max),
            },
        )
        .build()
        .unwrap()
}

#[test]
fn pass_across_all_five_ingress_forms() {
    let profile_strip = nfc_profile(true);
    let profile_text = nfc_profile(false);

    // 1. &str: "e\u{0301} @name" -> "é @name"
    let acc_str = passed(&profile_text, "e\u{0301} @name", &FULL);
    assert_eq!(acc_str.as_str(), "é @name");
    assert_eq!(acc_str.ingress().consumed_signature(), None);
    assert_eq!(acc_str.ingress().encoding(), SourceEncoding::Utf8);
    assert_eq!(acc_str.repairs().len(), 1);
    assert_eq!(acc_str.repairs().get(0).unwrap().rule(), RuleId::NON_NFC_V1);
    assert_eq!(
        acc_str.repairs().get(0).unwrap().rule().repair_impact(),
        Some(RepairImpact::Spelling)
    );
    assert_eq!(acc_str.counts().bytes, 8);
    assert_eq!(
        acc_str.counts().unicode_version,
        Edition::U18_0_2026.unicode_version()
    );

    // Zero-copy borrowed check for unchanged &str and UTF-8 &[u8]
    let unchanged_str = "hello";
    let cow_str = passed(&profile_text, unchanged_str, &FULL).into_cow();
    assert!(matches!(cow_str, Cow::Borrowed(_)));
    assert_eq!(cow_str.as_ptr(), unchanged_str.as_ptr());

    let unchanged_bytes = b"hello";
    let cow_bytes = passed(&profile_text, unchanged_bytes.as_slice(), &FULL).into_cow();
    assert!(matches!(cow_bytes, Cow::Borrowed(_)));
    assert_eq!(cow_bytes.as_ptr(), unchanged_bytes.as_ptr());

    // 2. UTF-8 bytes with BOM: EF BB BF + "e\u{0301} @name"
    let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
    utf8_bom.extend_from_slice("e\u{0301} @name".as_bytes());
    let acc_utf8 = passed(&profile_strip, Input::utf8_bytes(&utf8_bom), &FULL);
    assert_eq!(acc_utf8.as_str(), "é @name");
    assert_eq!(acc_utf8.ingress().consumed_signature(), Some(0..3));
    assert_eq!(
        acc_utf8.repairs().get(0).unwrap().source(),
        Attribution::Exact(3..6)
    );

    // 3. UTF-16LE + BOM: FF FE + "e\u{0301} @name"
    let mut le_bytes = vec![0xFF, 0xFE];
    for u in "e\u{0301} @name".encode_utf16() {
        le_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let acc_le = passed(&profile_strip, Input::utf16_le_bytes(&le_bytes), &FULL);
    assert_eq!(acc_le.as_str(), "é @name");
    assert_eq!(acc_le.ingress().consumed_signature(), Some(0..2));
    assert_eq!(
        acc_le.repairs().get(0).unwrap().source(),
        Attribution::Exact(2..6)
    );

    // 4. UTF-16BE (no BOM): "e\u{0301} @name"
    let mut be_bytes = Vec::new();
    for u in "e\u{0301} @name".encode_utf16() {
        be_bytes.extend_from_slice(&u.to_be_bytes());
    }
    let acc_be = passed(&profile_text, Input::utf16_be_bytes(&be_bytes), &FULL);
    assert_eq!(acc_be.as_str(), "é @name");
    assert_eq!(acc_be.ingress().consumed_signature(), None);
    assert_eq!(
        acc_be.repairs().get(0).unwrap().source(),
        Attribution::Exact(0..4)
    );

    // 5. Native UTF-16 units: "e\u{0301} @name"
    let units: Vec<u16> = "e\u{0301} @name".encode_utf16().collect();
    let acc_units = passed(&profile_text, Input::utf16_units(&units), &FULL);
    assert_eq!(acc_units.as_str(), "é @name");
    assert_eq!(acc_units.ingress().consumed_signature(), None);
    assert_eq!(
        acc_units.repairs().get(0).unwrap().source(),
        Attribution::Exact(0..2)
    );
    assert_eq!(acc_units.ingress().offset_unit(), OffsetUnit::Utf16Units);

    // An input over the input cap is not evaluated.
    assert_eq!(
        profile_text.admit("hello", &Options::for_max_input(0)),
        Err(OperationError::InputTooLarge {
            limit: 0,
            size: Some(5)
        })
    );

    // Unsupported repair(emoji@1) is rejected by PolicyBuilder with NoRepair.
    assert!(matches!(
        PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::EMOJI_V1, Action::Repair)
            .build(),
        Err(BuildError::NoRepair(_))
    ));
}

#[test]
fn invalid_encoding_refusals_across_utf8_and_utf16() {
    let profile_strip = nfc_profile(true);
    // Ingress refuses with the first encoding error alone, and has no refused text to keep.
    let options = FULL.with_diagnostic(true);
    let invalid = |input: Input<'_>, kind: EncodingErrorKind, start: usize, end: usize| {
        let refusal = refused(&profile_strip, input, &options);
        assert_eq!(refusal.at(), CheckPoint::Ingress, "{input:?}");
        assert_eq!(
            witnesses(&refusal),
            [(Reason::InvalidEncoding(kind), exact(start, end))],
            "{input:?}"
        );
        assert_eq!(refusal.count(Subject::Encoding), 1);
        assert_eq!(refusal.diagnostic(), None);
        refusal
    };

    // 1. UTF-8 ill-formed sequence: "a\xFFb" -> [1, 2)
    let refusal = invalid(
        Input::utf8_bytes(b"a\xFFb"),
        EncodingErrorKind::InvalidUtf8,
        1,
        2,
    );
    assert_eq!(refusal.ingress().consumed_signature(), None);

    // 2. UTF-16LE odd trailing byte with BOM: FF FE 61 00 62 -> sig [0, 2), error [4, 5)
    let refusal = invalid(
        Input::utf16_le_bytes(&[0xFF, 0xFE, 0x61, 0x00, 0x62]),
        EncodingErrorKind::OddUtf16ByteLength,
        4,
        5,
    );
    assert_eq!(refusal.ingress().consumed_signature(), Some(0..2));

    // 3. UTF-16BE high surrogate followed by single byte: FE FF D8 00 DC -> sig [0, 2), error [2, 4)
    let refusal = invalid(
        Input::utf16_be_bytes(&[0xFE, 0xFF, 0xD8, 0x00, 0xDC]),
        EncodingErrorKind::UnpairedHighSurrogate,
        2,
        4,
    );
    assert_eq!(refusal.ingress().consumed_signature(), Some(0..2));

    // 4. Native UTF-16 unpaired low surrogate: [0x0061, 0xDC00] -> [1, 2) in Utf16Units
    let refusal = invalid(
        Input::utf16_units(&[0x0061u16, 0xDC00]),
        EncodingErrorKind::UnpairedLowSurrogate,
        1,
        2,
    );
    assert_eq!(refusal.ingress().consumed_signature(), None);
    assert_eq!(refusal.ingress().encoding(), SourceEncoding::Utf16Native);
    assert_eq!(refusal.ingress().offset_unit(), OffsetUnit::Utf16Units);
}

#[test]
fn rule_conflict_and_limit_refusals_locate_every_violation() {
    let options = FULL.with_diagnostic(true);

    // 1. Every rule and repertoire match of the failing stage, by start, end and catalogue order.
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let refusal = refused(&profile, "\x03a\u{202E}", &options);
    assert_eq!(refusal.at(), CheckPoint::Candidate);
    assert_eq!(
        witnesses(&refusal),
        [
            (
                Reason::Rule {
                    id: RuleId::CONTROLS_V1,
                    kind: scalar_kind('\x03'),
                },
                exact(0, 1)
            ),
            (
                Reason::OutsideRepertoire {
                    kind: MatchKind::OutsideRepertoire { scalar: '\x03' }
                },
                exact(0, 1)
            ),
            (
                Reason::Rule {
                    id: RuleId::BIDI_CONTROLS_V1,
                    kind: scalar_kind('\u{202E}'),
                },
                exact(2, 5)
            ),
            (
                Reason::OutsideRepertoire {
                    kind: MatchKind::OutsideRepertoire { scalar: '\u{202E}' }
                },
                exact(2, 5)
            ),
        ]
    );
    let diagnostic = refusal.diagnostic().unwrap();
    assert_eq!(diagnostic.at(), CheckPoint::Candidate);
    assert_eq!(diagnostic.text(), "\x03a\u{202E}");

    // 2. Repertoire refusal on the pre-NFC candidate "\u{212A}" (Kelvin sign)
    let p_latin = prose_latin();
    let refusal = refused(&p_latin, "\u{212A}", &options);
    assert_eq!(refusal.at(), CheckPoint::Candidate);
    assert_eq!(
        witnesses(&refusal),
        [(
            Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar: '\u{212A}' }
            },
            exact(0, 3)
        )]
    );
    assert_eq!(refusal.diagnostic().unwrap().text(), "\u{212A}");

    // 3. A repair conflict that would change grapheme boundaries, at disjoint original spans
    let refusal = refused(&p_latin, "a \u{0301}", &FULL);
    assert_eq!(
        refusal.at(),
        CheckPoint::Repair(RuleId::LINE_END_WHITESPACE_V1)
    );
    assert_eq!(
        witnesses(&refusal),
        [(
            Reason::RepairConflict {
                id: RuleId::LINE_END_WHITESPACE_V1,
                cause: ConflictCause::ChangesGraphemeSegmentation,
            },
            Place::Disjoint(vec![0..1, 2..4])
        )]
    );

    // 4. A maximum gives its bound and the actual length, over the whole field.
    let refusal = refused(&max_bytes(5), "a😀b", &FULL);
    assert_eq!(refusal.at(), CheckPoint::Output);
    assert_eq!(
        witnesses(&refusal),
        [limit(Unit::Bytes, Direction::Max, 5, 6)]
    );
    assert_eq!(
        witnesses(&refused(&max_bytes(0), "a", &FULL)),
        [limit(Unit::Bytes, Direction::Max, 0, 1)]
    );
    assert_eq!(
        witnesses(&refused(&max_bytes(2), "😀", &FULL)),
        [limit(Unit::Bytes, Direction::Max, 2, 4)]
    );

    // 5. Every minimum the output misses, in unit order.
    let lim_min = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(2),
                max: None,
            },
        )
        .build()
        .unwrap();
    let refusal = refused(&lim_min, "a", &FULL);
    assert_eq!(refusal.at(), CheckPoint::Output);
    assert_eq!(
        witnesses(&refusal),
        [
            limit(Unit::Scalars, Direction::Min, 2, 1),
            limit(Unit::Graphemes, Direction::Min, 2, 1),
        ]
    );
}

/// `a` and `b` are the same admission, apart from a refusal's diagnostic.
fn same_admission(a: &Admission<'_>, b: &Admission<'_>) -> bool {
    match (a, b) {
        (Admission::Pass(a), Admission::Pass(b)) => a == b,
        (Admission::Refuse(a), Admission::Refuse(b)) => {
            a.at() == b.at()
                && a.violations() == b.violations()
                && a.total() == b.total()
                && a.counts().eq(b.counts())
                && a.ingress() == b.ingress()
        }
        _ => false,
    }
}

#[test]
fn the_diagnostic_never_alters_the_admission_or_whether_it_completes() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(5),
            },
        )
        .build()
        .unwrap();

    for input in ["e\u{0301} ok", "a😀b", "\x03\u{202E}x", "a \u{0301}"] {
        for storage in (0..=4096).step_by(64) {
            for output in [0, 4, 256] {
                let options = Options::for_max_input(64)
                    .with_storage_bytes(storage)
                    .with_output_bytes(output);
                let without = profile.admit(input, &options);
                let with = profile.admit(input, &options.with_diagnostic(true));
                let context = format!("{input:?} storage={storage} output={output}");
                match (&without, &with) {
                    (Ok(a), Ok(b)) => {
                        assert!(same_admission(a, b), "{context}: {a:?} vs {b:?}");
                    }
                    (Err(a), Err(b)) => assert_eq!(a, b, "{context}"),
                    (a, b) => {
                        panic!("the diagnostic altered completion at {context}: {a:?} vs {b:?}")
                    }
                }
                if let Ok(Admission::Refuse(refusal)) = &without {
                    assert_eq!(refusal.diagnostic(), None, "{context}");
                }
            }
        }
    }
}

#[cfg(feature = "anatomy")]
fn inspect_complete(
    input: Input<'_>,
    request: &InspectionRequest,
    options: &Options,
) -> Inspection {
    match inspect(input, request, options).unwrap() {
        InspectionOutcome::Complete(inspection) => inspection,
        other @ InspectionOutcome::InvalidEncoding(..) => panic!("{input:?}: {other:?}"),
    }
}

#[cfg(feature = "anatomy")]
fn with_characters(characters: usize, skip_plain_whitespace: bool) -> InspectionRequest {
    InspectionRequest::new(Edition::U18_0_2026).unwrap().detail(
        DetailRequest::NONE
            .characters(characters)
            .skip_plain_whitespace(skip_plain_whitespace),
    )
}

#[cfg(feature = "anatomy")]
#[test]
fn inspection_counts_and_locates_characters_across_all_ingress_forms() {
    let text = "a\u{202E}😀";
    let utf8_bytes = text.as_bytes();
    let utf16_units: Vec<u16> = text.encode_utf16().collect();
    let mut utf16_le = Vec::new();
    let mut utf16_be = Vec::new();
    for u in &utf16_units {
        utf16_le.extend_from_slice(&u.to_le_bytes());
        utf16_be.extend_from_slice(&u.to_be_bytes());
    }

    let inputs = [
        Input::str(text),
        Input::utf8_bytes(utf8_bytes),
        Input::utf16_le_bytes(&utf16_le),
        Input::utf16_be_bytes(&utf16_be),
        Input::utf16_units(&utf16_units),
    ];

    let counts_only = InspectionRequest::new(Edition::U18_0_2026).unwrap();
    let characters = with_characters(16, false);

    for (idx, input) in inputs.into_iter().enumerate() {
        let inspection = inspect_complete(input, &counts_only, &FULL);
        let c = inspection.counts();
        assert_eq!(c.bytes, 8, "case {idx}");
        assert_eq!(c.scalars, 3, "case {idx}");
        assert_eq!(c.utf16_units, 4, "case {idx}");
        assert_eq!(c.graphemes, 3, "case {idx}");
        assert!(inspection.characters().items().is_empty());
        assert_eq!(inspection.edition(), Edition::U18_0_2026);

        let inspection = inspect_complete(input, &characters, &FULL);
        assert_eq!(inspection.counts(), c, "case {idx}");
        assert_eq!(inspection.characters().items().len(), 1, "case {idx}");
        assert!(!inspection.characters().is_truncated());
        let character = &inspection.characters().items()[0];
        assert_eq!(character.scalar(), '\u{202E}');
        assert!(character.classes().contains(Class::BidiControl));
        let expected = match input {
            Input::Str(_) | Input::Utf8Bytes(_) => 1..4,
            Input::Utf16LeBytes(_) | Input::Utf16BeBytes(_) => 2..4,
            Input::Utf16Units(_) => 1..2,
            _ => panic!("the cases construct only these forms"),
        };
        assert_eq!(character.location(), expected, "case {idx}");
    }

    // Invalid encoding is an outcome, not an error.
    assert!(matches!(
        inspect(Input::utf8_bytes(b"\xFF"), &counts_only, &FULL).unwrap(),
        InspectionOutcome::InvalidEncoding(f, _) if f.kind() == EncodingErrorKind::InvalidUtf8
    ));
    assert!(matches!(
        inspect(Input::utf16_units(&[0xD800]), &characters, &FULL).unwrap(),
        InspectionOutcome::InvalidEncoding(f, _) if f.kind() == EncodingErrorKind::UnpairedHighSurrogate
    ));

    // The output cap bounds UTF-16 transcoding.
    assert_eq!(
        inspect(
            Input::utf16_units(&[0x00E9]),
            &counts_only,
            &Options::for_max_input(100).with_output_bytes(1)
        ),
        Err(OperationError::Capacity {
            resource: Resource::Output,
            limit: 1,
        })
    );
}

#[test]
fn evaluate_storage_monotonicity_across_all_ingress_encodings() {
    let profile_refuse = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Reject)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(2),
            },
        )
        .build()
        .unwrap();
    let profile_pass = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(16),
            },
        )
        .build()
        .unwrap();

    for (name, text, profile) in [
        ("refuse_cr_controls", "a\r\u{0344}", &profile_refuse),
        ("refuse_limit", "x\re\u{0301}z", &profile_refuse),
        ("pass_repaired", "a\re\u{0301}b", &profile_pass),
    ] {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut le = Vec::new();
        let mut be = Vec::new();
        for u in &units {
            le.extend_from_slice(&u.to_le_bytes());
            be.extend_from_slice(&u.to_be_bytes());
        }
        let forms = [
            ("str", Input::str(text)),
            ("utf8", Input::utf8_bytes(text.as_bytes())),
            ("utf16le", Input::utf16_le_bytes(&le)),
            ("utf16be", Input::utf16_be_bytes(&be)),
            ("utf16", Input::utf16_units(&units)),
        ];

        for (form_name, input) in forms {
            let mut decided: Option<Admission<'_>> = None;
            for storage in (0..=4096).step_by(16) {
                let options = Options::for_max_input(256).with_storage_bytes(storage);
                match profile.admit(input, &options) {
                    Err(err) => {
                        assert!(
                            decided.is_none(),
                            "{name}/{form_name}: regressed to {err} at storage={storage}"
                        );
                        assert_eq!(
                            err,
                            OperationError::Capacity {
                                resource: Resource::Storage,
                                limit: storage,
                            }
                        );
                    }
                    Ok(admission) => match &decided {
                        Some(prev) => {
                            assert_eq!(prev, &admission, "{name}/{form_name} at storage={storage}");
                        }
                        None => decided = Some(admission),
                    },
                }
            }
            let Some(decided) = decided else {
                panic!("{name}/{form_name}: expected a decision by the largest storage cap");
            };
            if name == "refuse_cr_controls" {
                // The repaired LF is a control and U+0344 is not NFC, both on the candidate.
                let Admission::Refuse(refusal) = &decided else {
                    panic!("{name}/{form_name}: expected a refusal, got {decided:?}");
                };
                assert_eq!(refusal.at(), CheckPoint::Candidate);
                let subjects: Vec<Subject> = refusal
                    .violations()
                    .iter()
                    .map(|violation| violation.reason().subject())
                    .collect();
                assert_eq!(
                    subjects,
                    [
                        Subject::Rule(RuleId::CONTROLS_V1),
                        Subject::Rule(RuleId::NON_NFC_V1)
                    ],
                    "{name}/{form_name}"
                );
                if form_name == "str" {
                    assert_eq!(
                        Place::location(refusal.violations()[0].location()),
                        exact(1, 2)
                    );
                }
            }
        }
    }
}

#[cfg(feature = "anatomy")]
#[test]
fn retained_detail_draws_on_no_storage_and_keeps_exact_totals() {
    let spaces = " ".repeat(65_536);
    let options = Options::for_max_input(65_536);
    let counts_only = InspectionRequest::new(Edition::U18_0_2026).unwrap();
    let one_character = with_characters(1, false);

    /// The smallest storage cap under which `call` completes.
    fn smallest_storage<T, E>(options: Options, call: impl Fn(Options) -> Result<T, E>) -> u64 {
        let (mut low, mut high) = (0, options.storage_bytes());
        while low < high {
            let mid = low + (high - low) / 2;
            if call(options.with_storage_bytes(mid)).is_ok() {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        low
    }

    // 1. Inspection keeps one character of 65_536, counts them all, and needs no more storage
    // than the counts alone.
    let low = smallest_storage(options, |options| {
        inspect(spaces.as_str(), &counts_only, &options)
    });
    let tight = options.with_storage_bytes(low);
    let bare = inspect_complete(Input::str(&spaces), &counts_only, &tight);
    let kept = inspect_complete(Input::str(&spaces), &one_character, &tight);
    assert_eq!(kept.counts(), bare.counts());
    assert_eq!(kept.features(), bare.features());
    assert_eq!(kept.characters().items().len(), 1);
    assert_eq!(kept.characters().items()[0].scalar(), ' ');
    assert_eq!(kept.characters().total(), 65_536);
    assert!(kept.characters().is_truncated());

    // A notable scalar at the very end of 64 KiB plain ASCII text is found.
    let mut with_tail_bidi = "a".repeat(65_535);
    with_tail_bidi.push('\u{202E}');
    let len = with_tail_bidi.len() as u64;
    let tail = inspect_complete(
        Input::str(&with_tail_bidi),
        &one_character,
        &Options::for_max_input(len),
    );
    assert!(!tail.characters().is_truncated());
    assert_eq!(tail.characters().items().len(), 1);
    assert_eq!(tail.characters().items()[0].scalar(), '\u{202E}');

    // 2. Keeping the refused text needs no more storage than the refusal.
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let refused_text = format!("{}\x03", &spaces[1..]);
    let low = smallest_storage(options, |options| {
        profile.admit(refused_text.as_str(), &options)
    });
    let tight = options.with_storage_bytes(low);
    let without = refused(&profile, refused_text.as_str(), &tight);
    let with = refused(
        &profile,
        refused_text.as_str(),
        &tight.with_diagnostic(true),
    );
    assert_eq!(with.violations(), without.violations());
    assert_eq!(with.diagnostic().unwrap().text(), refused_text);
}

#[cfg(feature = "anatomy")]
#[test]
fn skipping_plain_whitespace_leaves_out_space_and_lf_but_keeps_special_scalars() {
    let mut text = "a b\nc ".repeat(300);
    text.push_str("\u{00A0}\u{200B}\u{202E}\t");
    let options = Options::for_max_input(16_384);
    let scalars = |text: &str, request: &InspectionRequest| -> Vec<char> {
        let inspection = inspect_complete(Input::str(text), request, &options);
        assert!(!inspection.characters().is_truncated());
        inspection
            .characters()
            .items()
            .iter()
            .map(text_policy::inspection::CharacterInfo::scalar)
            .collect()
    };

    assert_eq!(
        scalars(&text, &with_characters(64, true)),
        ['\u{00A0}', '\u{200B}', '\u{202E}', '\t']
    );
    assert_eq!(
        scalars("a \n\u{200B}", &with_characters(64, false)),
        [' ', '\n', '\u{200B}']
    );
}

#[test]
fn budget_zero_fails_closed() {
    let zero = Options::for_max_input(0).with_storage_bytes(0);
    assert_eq!(zero.input_bytes(), 0);
    assert_eq!(zero.output_bytes(), 0);
    assert_eq!(zero.storage_bytes(), 0);

    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(
        profile.admit(Input::str("a"), &zero),
        Err(OperationError::InputTooLarge {
            limit: 0,
            size: Some(1)
        })
    );
}

/// Text offsets are 32-bit, so a larger input or output cap stands for 4 GiB less one byte.
#[test]
fn caps_above_four_gib_stand_for_the_largest_text() {
    let largest = u64::from(u32::MAX);
    let huge = Options::for_max_input(u64::MAX);
    assert_eq!(huge.input_bytes(), largest);
    assert_eq!(huge.output_bytes(), largest);
    assert_eq!(huge.with_input_bytes(largest + 1).input_bytes(), largest);
    assert_eq!(huge.with_output_bytes(largest + 1).output_bytes(), largest);
    let below = Options::for_max_input(1 << 30);
    assert_eq!(below.input_bytes(), 1 << 30);
    assert_eq!(below.output_bytes(), largest);
}

#[test]
fn utf16_output_bytes_count_decoded_and_repaired_utf8() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();
    let with_output =
        |input, limit| profile.admit(input, &Options::for_max_input(64).with_output_bytes(limit));
    let accepted = |input, limit| match with_output(input, limit).unwrap() {
        Admission::Pass(accepted) => accepted.as_str().to_owned(),
        Admission::Refuse(refused) => panic!("expected a pass, got {refused:?}"),
    };
    let short = |limit| {
        Err(OperationError::Capacity {
            resource: Resource::Output,
            limit,
        })
    };

    // Unchanged UTF-16LE ("a\u{00E9}b" -> 4 decoded UTF-8 bytes, 6 UTF-16LE input bytes).
    let unchanged_le: Vec<u16> = "a\u{00E9}b".encode_utf16().collect();
    let unchanged_bytes: Vec<u8> = unchanged_le.iter().flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(
        accepted(Input::utf16_le_bytes(&unchanged_bytes), 4),
        "a\u{00E9}b"
    );

    // One byte short of the decoded UTF-8 length fails with the output capacity error.
    assert_eq!(
        with_output(Input::utf16_le_bytes(&unchanged_bytes), 3),
        short(3)
    );

    // Repaired UTF-16LE ("a\rb" -> 3 decoded UTF-8 bytes, then 3 repaired UTF-8 bytes): the cap
    // bounds each text, not their sum.
    let repaired_le: Vec<u16> = "a\rb".encode_utf16().collect();
    let repaired_bytes: Vec<u8> = repaired_le.iter().flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(accepted(Input::utf16_le_bytes(&repaired_bytes), 3), "a\nb");
    assert_eq!(
        with_output(Input::utf16_le_bytes(&repaired_bytes), 2),
        short(2)
    );
}

#[test]
fn refused_candidate_is_charged_once_and_omitted_over_the_output_cap() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let utf16_units: Vec<u16> = "ok\u{202E}".encode_utf16().collect();
    let utf16_bytes: Vec<u8> = utf16_units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let utf16 = Input::utf16_le_bytes(&utf16_bytes);
    let borrowed = Input::str("ok\u{202E}");
    let with_output = |limit| {
        Options::for_max_input(64)
            .with_output_bytes(limit)
            .with_diagnostic(true)
    };
    // 5 decoded UTF-8 bytes ("ok\u{202E}"), whether decoded from UTF-16 or copied for the
    // diagnostic.
    let diagnostic = |input, options: Options| {
        let refusal = refused(&profile, input, &options);
        assert_eq!(refusal.at(), CheckPoint::Candidate);
        assert_eq!(
            refusal.violations()[0].reason().subject(),
            Subject::Rule(RuleId::BIDI_CONTROLS_V1)
        );
        refusal.diagnostic().map(|kept| kept.text().to_owned())
    };
    for input in [utf16, borrowed] {
        assert_eq!(
            diagnostic(input, with_output(5)).as_deref(),
            Some("ok\u{202E}")
        );
    }

    // Over the output cap, the diagnostic is left out and the refusal stands; decoding UTF-16
    // needs the cap itself.
    assert_eq!(diagnostic(borrowed, with_output(4)), None);
    assert_eq!(
        profile.admit(utf16, &with_output(4)),
        Err(OperationError::Capacity {
            resource: Resource::Output,
            limit: 4,
        })
    );

    // Without the diagnostic, a borrowed input materializes no output.
    assert_eq!(
        diagnostic(borrowed, with_output(0).with_diagnostic(false)),
        None
    );
}

/// What a host returns for one field of a request.
#[derive(Clone, Debug, PartialEq)]
enum FieldOutcome {
    Accepted(String),
    Refused(Option<RuleId>),
    OverAllowance,
}

/// One request's input and output allowance, shared by its fields. Host state: the library sees
/// only the caps of each call.
struct Allowance {
    input_bytes: u64,
    output_bytes: u64,
}

impl Allowance {
    fn admit(&mut self, policy: &Policy, input: Input<'_>) -> Result<FieldOutcome, OperationError> {
        let supplied = match input {
            Input::Utf8Bytes(bytes) | Input::Utf16LeBytes(bytes) | Input::Utf16BeBytes(bytes) => {
                bytes.len()
            }
            Input::Str(text) => text.len(),
            Input::Utf16Units(units) => units.len() * 2,
            _ => panic!("the requests use only these forms"),
        } as u64;
        if supplied > self.input_bytes {
            return Ok(FieldOutcome::OverAllowance);
        }
        self.input_bytes -= supplied;
        let caps = Options::for_max_input(supplied).with_output_bytes(self.output_bytes);
        Ok(match policy.admit(input, &caps)? {
            Admission::Pass(accepted) => {
                self.output_bytes -= accepted.as_str().len() as u64;
                FieldOutcome::Accepted(accepted.as_str().to_owned())
            }
            // A host showing one reason shows the first violation.
            Admission::Refuse(refused) => {
                FieldOutcome::Refused(match refused.violations()[0].reason().subject() {
                    Subject::Rule(rule) => Some(rule),
                    _ => None,
                })
            }
        })
    }
}

#[test]
fn two_fields_share_one_host_allowance_through_options_alone() {
    let field1 = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .bom(BomMode::StripEncodedSignature)
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let field2 = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(128),
            },
        )
        .build()
        .unwrap();
    let mut raw1 = vec![0xEF, 0xBB, 0xBF];
    raw1.extend_from_slice("e\u{0301} @alice".as_bytes());
    let accepted1 = FieldOutcome::Accepted("\u{e9} @alice".into());

    for (raw2, evaluated2) in [
        ("ok\rline", FieldOutcome::Accepted("ok\nline".into())),
        (
            "bad\u{202E}txt",
            FieldOutcome::Refused(Some(RuleId::BIDI_CONTROLS_V1)),
        ),
    ] {
        let exact = (raw1.len() + raw2.len()) as u64;
        for (input_bytes, want2) in [
            (exact, evaluated2.clone()),
            (exact - 1, FieldOutcome::OverAllowance),
        ] {
            let mut request = Allowance {
                input_bytes,
                output_bytes: 1024,
            };
            let first = request.admit(&field1, Input::Utf8Bytes(&raw1));
            let second = request.admit(&field2, Input::Str(raw2));
            assert_eq!(first, Ok(accepted1.clone()));
            assert_eq!(second, Ok(want2), "{raw2:?} with {input_bytes} bytes");
        }
    }

    // An output allowance the first field used up stops the second with a capacity error.
    let mut request = Allowance {
        input_bytes: 1 << 16,
        output_bytes: 9,
    };
    assert_eq!(
        request.admit(&field1, Input::Utf8Bytes(&raw1)),
        Ok(accepted1)
    );
    assert_eq!(
        request.admit(&field2, Input::Str("ok\rline")),
        Err(OperationError::Capacity {
            resource: Resource::Output,
            limit: 0,
        })
    );
}

/// The input and output caps stop at 4,294,967,295 bytes, the most the engine's 32-bit offsets
/// address, however they are set; the storage cap does not. An input over the input cap is not
/// evaluated, and the error reports the cap.
#[test]
fn input_and_output_caps_clamp_to_the_32_bit_ceiling() {
    const CEILING: u64 = 4_294_967_295;
    let largest = Options::for_max_input(u64::MAX);
    assert_eq!(
        (
            largest.input_bytes(),
            largest.output_bytes(),
            largest.storage_bytes()
        ),
        (CEILING, CEILING, CEILING * 72 + 65_536)
    );
    assert_eq!(Options::for_max_input(CEILING + 1), largest);
    assert_eq!(Options::for_max_input(CEILING), largest);
    // The output cap is four times the input cap, up to the ceiling.
    let quarter = Options::for_max_input(1 << 30);
    assert_eq!(
        (quarter.input_bytes(), quarter.output_bytes()),
        (1 << 30, CEILING)
    );
    let below = Options::for_max_input((1 << 30) - 1);
    assert_eq!(below.output_bytes(), 4 * ((1 << 30) - 1));

    for bytes in [CEILING + 1, 1 << 40, u64::MAX] {
        let caps = Options::for_max_input(16)
            .with_input_bytes(bytes)
            .with_output_bytes(bytes)
            .with_storage_bytes(bytes);
        assert_eq!(
            (
                caps.input_bytes(),
                caps.output_bytes(),
                caps.storage_bytes()
            ),
            (CEILING, CEILING, bytes),
            "{bytes}"
        );
    }
    for bytes in [0, CEILING - 1, CEILING] {
        let caps = Options::for_max_input(16)
            .with_input_bytes(bytes)
            .with_output_bytes(bytes);
        assert_eq!((caps.input_bytes(), caps.output_bytes()), (bytes, bytes));
    }

    // Native UTF-16 counts two bytes a code unit.
    let any = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let caps = largest.with_input_bytes(5);
    let too_large = |size| {
        Err(OperationError::InputTooLarge {
            limit: 5,
            size: Some(size),
        })
    };
    assert!(any.admit("abcde", &caps).is_ok());
    assert_eq!(any.admit("abcdef", &caps), too_large(6));
    assert!(any.admit(Input::utf16_units(&[0x61; 2]), &caps).is_ok());
    assert_eq!(
        any.admit(Input::utf16_units(&[0x61; 3]), &caps),
        too_large(6)
    );
}

#[cfg(feature = "scalar-names")]
#[test]
fn the_escape_and_label_helpers_are_display_and_debug() {
    fn both(value: impl std::fmt::Display + std::fmt::Debug) -> (String, String) {
        (value.to_string(), format!("{value:?}"))
    }
    let (shown, debug) = both(text_policy::escape(b"a\\\xE2\x80\x8Bb\xFF"));
    assert_eq!(shown, r"a\\\u{200B}b\xFF");
    assert!(!debug.is_empty());
    let edition = text_policy::Edition::U18_0_2026;
    let (shown, _) = both(text_policy::describe::scalar_label(edition, '\u{200B}'));
    assert_eq!(shown, "U+200B ZERO WIDTH SPACE");
}
