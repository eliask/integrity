//! Integration tests for infallible `core@1` evaluation, refusal, measurement, and report types.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::borrow::Cow;

use text_policy::Edition;
use text_policy::{
    Action, Attribution, BomMode, BuildError, Class, DecidingTarget, EncodingErrorKind,
    FindingKind, FitBoundary, Input, LimitBounds, MeasureOutcome, Offset, OffsetUnit,
    OperationError, Options, Outcome, PackId, Policy, PolicyBuilder, PolicyMatcher, PresetId,
    RefusalClass, RefusalReason, RepairConflictCause, RepairImpact, Repertoire, ReportOptions,
    Resource, RuleId, SectionState, SourceEncoding, SourceId, Span, SpanSet, Unit, inspect_input,
    measure_input,
};

const ORIG: SourceId = SourceId::new(1);

const FULL: Options = Options::for_max_input(1_000_000);

fn span(source: SourceId, start: Offset, end: Offset) -> Span {
    Span::new(source, start, end).unwrap()
}

fn nfc_profile(strip_bom: bool) -> Policy {
    let bom = if strip_bom {
        BomMode::StripEncodedSignature
    } else {
        BomMode::Text
    };
    PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .bom(bom)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap()
}

fn prose_latin() -> Policy {
    PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .build()
        .unwrap()
}

#[test]
fn pass_across_all_five_ingress_forms() {
    let profile_strip = nfc_profile(true);
    let profile_text = nfc_profile(false);
    let opts = ReportOptions::new().edit_map(true).observations(16);

    // 1. &str: "e\u{0301} @name" -> "é @name"
    let ev_str = profile_text
        .evaluate_with_options("e\u{0301} @name", FULL, &opts)
        .unwrap();
    assert_eq!(ev_str.edition(), Edition::U18_0_2026);
    let acc_str = ev_str.accepted().unwrap();
    assert_eq!(acc_str.as_str(), "é @name");
    assert_eq!(acc_str.consumed_signature(), None);
    assert_eq!(acc_str.edition(), ev_str.edition());
    assert_eq!(acc_str.ledger().len(), 1);
    assert_eq!(acc_str.ledger().records()[0].rule(), RuleId::NON_NFC_V1);
    assert_eq!(
        acc_str.ledger().records()[0].impact(),
        RepairImpact::Spelling
    );

    assert_eq!(ev_str.report().edit_map_state(), SectionState::Complete);
    assert_eq!(ev_str.report().counts_state(), SectionState::Complete);
    assert_eq!(ev_str.report().input_counts().unwrap().bytes, 9);
    assert_eq!(ev_str.report().output_counts().unwrap().bytes, 8);
    assert_eq!(ev_str.report().observations().len(), 1);
    assert_eq!(ev_str.report().observations()[0].scalar(), Some(' '));

    // Zero-copy borrowed check for unchanged &str and UTF-8 &[u8]
    let unchanged_str = "hello";
    let ev_borrow_str = profile_text
        .evaluate_with_options(unchanged_str, FULL, &ReportOptions::default())
        .unwrap();
    let cow_str = match ev_borrow_str.into_outcome() {
        Outcome::Pass(acc) => acc.into_cow(),
        other @ Outcome::Refuse(_) => panic!("expected Pass, got {other:?}"),
    };
    assert!(matches!(cow_str, Cow::Borrowed(_)));
    assert_eq!(cow_str.as_ptr(), unchanged_str.as_ptr());

    let unchanged_bytes = b"hello";
    let ev_borrow_bytes = profile_text
        .evaluate_with_options(unchanged_bytes.as_slice(), FULL, &ReportOptions::default())
        .unwrap();
    let cow_bytes = match ev_borrow_bytes.into_outcome() {
        Outcome::Pass(acc) => acc.into_cow(),
        other @ Outcome::Refuse(_) => panic!("expected Pass, got {other:?}"),
    };
    assert!(matches!(cow_bytes, Cow::Borrowed(_)));
    assert_eq!(cow_bytes.as_ptr(), unchanged_bytes.as_ptr());

    // 2. UTF-8 bytes with BOM: EF BB BF + "e\u{0301} @name"
    let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
    utf8_bom.extend_from_slice("e\u{0301} @name".as_bytes());
    let ev_utf8 = profile_strip
        .evaluate_with_options(Input::utf8_bytes(&utf8_bom), FULL, &opts)
        .unwrap();
    let acc_utf8 = ev_utf8.accepted().unwrap();
    assert_eq!(acc_utf8.as_str(), "é @name");
    assert_eq!(acc_utf8.consumed_signature(), Some(span(ORIG, 0, 3)));
    assert_eq!(
        acc_utf8.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 3, 6))
    );

    // 3. UTF-16LE + BOM: FF FE + "e\u{0301} @name"
    let mut le_bytes = vec![0xFF, 0xFE];
    for u in "e\u{0301} @name".encode_utf16() {
        le_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let ev_le = profile_strip
        .evaluate_with_options(Input::utf16_le_bytes(&le_bytes), FULL, &opts)
        .unwrap();
    let acc_le = ev_le.accepted().unwrap();
    assert_eq!(acc_le.as_str(), "é @name");
    assert_eq!(acc_le.consumed_signature(), Some(span(ORIG, 0, 2)));
    assert_eq!(
        acc_le.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 2, 6))
    );

    // 4. UTF-16BE (no BOM): "e\u{0301} @name"
    let mut be_bytes = Vec::new();
    for u in "e\u{0301} @name".encode_utf16() {
        be_bytes.extend_from_slice(&u.to_be_bytes());
    }
    let ev_be = profile_text
        .evaluate_with_options(Input::utf16_be_bytes(&be_bytes), FULL, &opts)
        .unwrap();
    let acc_be = ev_be.accepted().unwrap();
    assert_eq!(acc_be.as_str(), "é @name");
    assert_eq!(acc_be.consumed_signature(), None);
    assert_eq!(
        acc_be.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 0, 4))
    );

    // 5. Native UTF-16 units: "e\u{0301} @name"
    let units: Vec<u16> = "e\u{0301} @name".encode_utf16().collect();
    let ev_units = profile_text
        .evaluate_with_options(Input::utf16_units(&units), FULL, &opts)
        .unwrap();
    let acc_units = ev_units.accepted().unwrap();
    assert_eq!(acc_units.as_str(), "é @name");
    assert_eq!(acc_units.consumed_signature(), None);
    assert_eq!(
        acc_units.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 0, 2))
    );
    assert_eq!(
        ev_units.report().sources()[0].offset_unit(),
        OffsetUnit::Utf16Units
    );

    // Default ReportOptions omits the edit-map section.
    let ev_default = profile_text
        .evaluate_with_options("e\u{0301} @name", FULL, &ReportOptions::default())
        .unwrap();
    assert_eq!(ev_default.report().edit_map_state(), SectionState::Omitted);

    // An input over the input cap is not evaluated.
    assert_eq!(
        profile_text.evaluate_with_options(
            "hello",
            Options::for_max_input(0),
            &ReportOptions::default()
        ),
        Err(OperationError::InputTooLarge { limit: 0 })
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

    // 1. UTF-8 ill-formed sequence: "a\xFFb" -> [1, 2)
    let ev_u8 = profile_strip
        .evaluate_with_options(b"a\xFFb".as_slice(), FULL, &ReportOptions::default())
        .unwrap();
    match ev_u8.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::InvalidEncoding
            );
            assert_eq!(refused.deciding_refusal().target(), &DecidingTarget::Absent);
            assert_eq!(refused.deciding_refusal().source(), ORIG);
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 1, 2)));
            assert_eq!(refused.consumed_signature(), None);
            assert_eq!(refused.diagnostic_candidate(), None);
            match refused.reason() {
                RefusalReason::InvalidEncoding(f) => {
                    assert_eq!(f.kind(), EncodingErrorKind::InvalidUtf8);
                    assert_eq!(f.span(), span(ORIG, 1, 2));
                }
                other => panic!("unexpected reason: {other:?}"),
            }
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    // 2. UTF-16LE odd trailing byte with BOM: FF FE 61 00 62 -> sig [0, 2), error [4, 5)
    let le_odd = [0xFF, 0xFE, 0x61, 0x00, 0x62];
    let ev_le = profile_strip
        .evaluate_with_options(
            Input::utf16_le_bytes(&le_odd),
            FULL,
            &ReportOptions::default(),
        )
        .unwrap();
    match ev_le.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::InvalidEncoding
            );
            assert_eq!(refused.deciding_refusal().target(), &DecidingTarget::Absent);
            assert_eq!(refused.consumed_signature(), Some(span(ORIG, 0, 2)));
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 4, 5)));
            match refused.reason() {
                RefusalReason::InvalidEncoding(f) => {
                    assert_eq!(f.kind(), EncodingErrorKind::OddUtf16ByteLength);
                    assert_eq!(f.span(), span(ORIG, 4, 5));
                }
                other => panic!("unexpected reason: {other:?}"),
            }
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    // 3. UTF-16BE high surrogate followed by single byte: FE FF D8 00 DC -> sig [0, 2), error [2, 4)
    let be_surrogate = [0xFE, 0xFF, 0xD8, 0x00, 0xDC];
    let ev_be = profile_strip
        .evaluate_with_options(
            Input::utf16_be_bytes(&be_surrogate),
            FULL,
            &ReportOptions::default(),
        )
        .unwrap();
    match ev_be.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::InvalidEncoding
            );
            assert_eq!(refused.consumed_signature(), Some(span(ORIG, 0, 2)));
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 2, 4)));
            match refused.reason() {
                RefusalReason::InvalidEncoding(f) => {
                    assert_eq!(f.kind(), EncodingErrorKind::UnpairedHighSurrogate);
                    assert_eq!(f.span(), span(ORIG, 2, 4));
                }
                other => panic!("unexpected reason: {other:?}"),
            }
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    // 4. Native UTF-16 unpaired low surrogate: [0x0061, 0xDC00] -> [1, 2) in Utf16Units
    let native_bad = [0x0061u16, 0xDC00];
    let ev_native = profile_strip
        .evaluate_with_options(
            Input::utf16_units(&native_bad),
            FULL,
            &ReportOptions::default(),
        )
        .unwrap();
    match ev_native.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::InvalidEncoding
            );
            assert_eq!(refused.consumed_signature(), None);
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 1, 2)));
            match refused.reason() {
                RefusalReason::InvalidEncoding(f) => {
                    assert_eq!(f.kind(), EncodingErrorKind::UnpairedLowSurrogate);
                    assert_eq!(f.span(), span(ORIG, 1, 2));
                }
                other => panic!("unexpected reason: {other:?}"),
            }
            assert_eq!(
                ev_native.report().sources()[0].encoding(),
                SourceEncoding::Utf16Native
            );
            assert_eq!(
                ev_native.report().sources()[0].offset_unit(),
                OffsetUnit::Utf16Units
            );
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }
}

#[test]
fn rule_conflict_and_limit_refusals_with_fit_boundaries() {
    // 1. Rule refusal + PolicyFindings (separated from TextObservations)
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let opts = ReportOptions::new()
        .findings(10)
        .observations(10)
        .refused_candidate(true);
    let ev_rule = profile
        .evaluate_with_options("\x03a\u{202E}", FULL, &opts)
        .unwrap();
    match ev_rule.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
            );
            assert_eq!(refused.deciding_refusal().source(), ORIG);
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 2, 5)));
            assert_eq!(refused.diagnostic_candidate(), Some("\x03a\u{202E}"));
            assert!(matches!(
                refused.reason(),
                RefusalReason::Rule {
                    matcher: PolicyMatcher::Rule(RuleId::BIDI_CONTROLS_V1),
                    ..
                }
            ));
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }
    assert_eq!(ev_rule.report().findings_state(), SectionState::Complete);
    assert_eq!(ev_rule.report().findings().len(), 4);
    assert_eq!(
        ev_rule.report().findings()[0].matcher(),
        PolicyMatcher::Rule(RuleId::BIDI_CONTROLS_V1)
    );
    assert_eq!(
        ev_rule.report().findings()[1].matcher(),
        PolicyMatcher::Rule(RuleId::CONTROLS_V1)
    );
    assert_eq!(
        ev_rule.report().findings()[2].matcher(),
        PolicyMatcher::Repertoire
    );
    assert_eq!(
        ev_rule.report().findings()[3].matcher(),
        PolicyMatcher::Repertoire
    );
    assert_eq!(ev_rule.report().observations().len(), 2);

    // 2. Repertoire refusal on pre-NFC candidate "\u{212A}" (Kelvin sign)
    let p_latin = prose_latin();
    let ev_rep = p_latin
        .evaluate_with_options("\u{212A}", FULL, &opts)
        .unwrap();
    match ev_rep.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Repertoire
            );
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 0, 3)));
            assert_eq!(refused.diagnostic_candidate(), Some("\u{212A}"));
            assert!(matches!(
                refused.reason(),
                RefusalReason::Rule {
                    matcher: PolicyMatcher::Repertoire,
                    kind: FindingKind::OutsideRepertoire { scalar: '\u{212A}' }
                }
            ));
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    // 3. RepairConflict(ChangesGraphemeSegmentation) with Disjoint attribution
    let ev_conflict = p_latin
        .evaluate_with_options("a \u{0301}", FULL, &ReportOptions::default())
        .unwrap();
    match ev_conflict.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation)
            );
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::Rule(RuleId::LINE_END_WHITESPACE_V1)
            );
            assert_eq!(
                refused.attribution(),
                &Attribution::Disjoint(
                    SpanSet::new(vec![span(ORIG, 0, 1), span(ORIG, 2, 4)]).unwrap()
                )
            );
            assert_eq!(
                refused.reason(),
                &RefusalReason::RepairConflict {
                    rule: RuleId::LINE_END_WHITESPACE_V1,
                    cause: RepairConflictCause::ChangesGraphemeSegmentation,
                }
            );
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    // 4a. MaxLimitExceeded with FitBoundary::FitsThrough
    let lim_fits = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(5),
            },
        )
        .build()
        .unwrap();
    let ev_fits = lim_fits
        .evaluate_with_options("a😀b", FULL, &ReportOptions::default())
        .unwrap();
    match ev_fits.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::MaxLimitExceeded
            );
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::MaxLimit {
                    unit: Unit::Bytes,
                    bound: 5
                }
            );
            match refused.reason() {
                RefusalReason::MaxLimitExceeded(v) => {
                    assert_eq!(v.unit(), Unit::Bytes);
                    assert_eq!(v.max(), 5);
                    assert_eq!(v.over_by(), 1);
                    assert_eq!(v.fit_boundary(), FitBoundary::FitsThrough(5));
                }
                other => panic!("unexpected reason: {other:?}"),
            }
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }
    assert_eq!(ev_fits.report().limits().len(), 1);
    assert_eq!(ev_fits.report().limits()[0].actual(), Some(6));
    assert_eq!(
        ev_fits.report().limits()[0].fit_boundary(),
        FitBoundary::FitsThrough(5)
    );

    // 4b. MaxLimitExceeded with FitBoundary::NoFit (both max=0 and scalar larger than max)
    let lim_zero = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(0),
            },
        )
        .build()
        .unwrap();
    let ev_nofit = lim_zero
        .evaluate_with_options("a", FULL, &ReportOptions::default())
        .unwrap();
    match ev_nofit.outcome() {
        Outcome::Refuse(refused) => match refused.reason() {
            RefusalReason::MaxLimitExceeded(v) => {
                assert_eq!(v.max(), 0);
                assert_eq!(v.over_by(), 1);
                assert_eq!(v.fit_boundary(), FitBoundary::NoFit);
            }
            other => panic!("unexpected reason: {other:?}"),
        },
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    let lim_two = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(2),
            },
        )
        .build()
        .unwrap();
    let ev_nofit_emoji = lim_two
        .evaluate_with_options("😀", FULL, &ReportOptions::default())
        .unwrap();
    match ev_nofit_emoji.outcome() {
        Outcome::Refuse(refused) => match refused.reason() {
            RefusalReason::MaxLimitExceeded(v) => {
                assert_eq!(v.max(), 2);
                assert_eq!(v.over_by(), 2);
                assert_eq!(v.fit_boundary(), FitBoundary::NoFit);
            }
            other => panic!("unexpected reason: {other:?}"),
        },
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }

    // 5. MinLimitNotMet
    let lim_min = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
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
    let ev_min = lim_min
        .evaluate_with_options("a", FULL, &ReportOptions::default())
        .unwrap();
    match ev_min.outcome() {
        Outcome::Refuse(refused) => {
            assert_eq!(
                refused.deciding_refusal().class(),
                RefusalClass::MinLimitNotMet
            );
            assert_eq!(
                refused.deciding_refusal().target(),
                &DecidingTarget::MinLimit {
                    unit: Unit::Scalars,
                    bound: 2
                }
            );
            assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 0, 1)));
            match refused.reason() {
                RefusalReason::MinLimitNotMet(v) => {
                    assert_eq!(v.unit(), Unit::Scalars);
                    assert_eq!(v.min(), 2);
                    assert_eq!(v.actual(), 1);
                }
                other => panic!("unexpected reason: {other:?}"),
            }
        }
        other @ Outcome::Pass(_) => panic!("expected Refuse, got {other:?}"),
    }
}

#[test]
fn report_options_never_alter_verdict_or_deciding_refusal() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(5),
            },
        )
        .build()
        .unwrap();

    let option_sets = [
        ReportOptions::new()
            .counts(false)
            .findings(0)
            .observations(0)
            .refused_candidate(false)
            .edit_map(false),
        ReportOptions::new()
            .counts(true)
            .findings(1)
            .observations(1)
            .refused_candidate(true)
            .edit_map(true),
        ReportOptions::new()
            .counts(true)
            .findings(100)
            .observations(100)
            .refused_candidate(true)
            .edit_map(true),
    ];

    for input in ["e\u{0301} ok", "a😀b", "\x03\u{202E}x", "a \u{0301}"] {
        for storage in (0..=4096).step_by(64) {
            let options = Options::for_max_input(64).with_storage_bytes(storage);
            let baseline = profile.evaluate_with_options(input, options, &option_sets[0]);
            for opts in &option_sets[1..] {
                let varied = profile.evaluate_with_options(input, options, opts);
                match (&baseline, &varied) {
                    (Ok(a), Ok(b)) => match (a.outcome(), b.outcome()) {
                        (Outcome::Pass(a), Outcome::Pass(b)) => {
                            assert_eq!(a.as_str(), b.as_str());
                            assert_eq!(a.ledger(), b.ledger());
                        }
                        (Outcome::Refuse(a), Outcome::Refuse(b)) => {
                            assert_eq!(a.deciding_refusal(), b.deciding_refusal());
                            assert_eq!(a.reason(), b.reason());
                            assert_eq!(a.attribution(), b.attribution());
                        }
                        (a, b) => panic!(
                            "ReportOptions altered verdict at storage={storage} for {input:?}: {a:?} vs {b:?}"
                        ),
                    },
                    (Err(a), Err(b)) => assert_eq!(a, b),
                    (a, b) => panic!(
                        "ReportOptions altered completion at storage={storage} for {input:?}: {a:?} vs {b:?}"
                    ),
                }
            }
        }
    }
}

#[test]
fn infallible_measure_and_inspect_across_all_ingress_forms() {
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

    let obs_opts = ReportOptions::new().counts(true).observations(16);
    let no_obs_opts = ReportOptions::new().counts(false).observations(0);

    for (idx, input) in inputs.into_iter().enumerate() {
        match measure_input(Edition::U18_0_2026, input, FULL).unwrap() {
            MeasureOutcome::Complete(report) => {
                let c = report.counts().unwrap();
                assert_eq!(c.bytes, 8, "case {idx}");
                assert_eq!(c.scalars, 3, "case {idx}");
                assert_eq!(c.utf16_units, 4, "case {idx}");
                assert_eq!(c.graphemes, 3, "case {idx}");
                assert_eq!(report.counts_state(), SectionState::Complete);
                assert_eq!(report.observations_state(), SectionState::Omitted);
                assert!(report.observations().is_empty());
                assert_eq!(report.edition(), Edition::U18_0_2026);
            }
            other @ MeasureOutcome::InvalidEncoding(_) => {
                panic!("expected Complete, got {other:?}")
            }
        }

        match inspect_input(Edition::U18_0_2026, input, FULL, &obs_opts).unwrap() {
            MeasureOutcome::Complete(report) => {
                assert_eq!(report.counts_state(), SectionState::Complete);
                assert_eq!(report.observations_state(), SectionState::Complete);
                assert_eq!(report.observations().len(), 1);
                let obs = &report.observations()[0];
                assert_eq!(obs.scalar(), Some('\u{202E}'));
                assert!(obs.classes().contains(Class::BidiControl));
                let expected_attr = match input {
                    Input::Str(_) | Input::Utf8Bytes(_) => Attribution::Exact(span(ORIG, 1, 4)),
                    Input::Utf16LeBytes(_) | Input::Utf16BeBytes(_) => {
                        Attribution::Exact(span(ORIG, 2, 4))
                    }
                    Input::Utf16Units(_) => Attribution::Exact(span(ORIG, 1, 2)),
                };
                assert_eq!(obs.attribution(), &expected_attr);
            }
            other @ MeasureOutcome::InvalidEncoding(_) => {
                panic!("expected Complete, got {other:?}")
            }
        }

        match inspect_input(Edition::U18_0_2026, input, FULL, &no_obs_opts).unwrap() {
            MeasureOutcome::Complete(report) => {
                assert_eq!(report.counts_state(), SectionState::Omitted);
                assert!(report.counts().is_none());
                assert_eq!(report.observations_state(), SectionState::Omitted);
                assert!(report.observations().is_empty());
            }
            other @ MeasureOutcome::InvalidEncoding(_) => {
                panic!("expected Complete, got {other:?}")
            }
        }
    }

    // InvalidEncoding in measure_input & inspect_input
    assert!(matches!(
        measure_input(Edition::U18_0_2026, Input::utf8_bytes(b"\xFF"), FULL).unwrap(),
        MeasureOutcome::InvalidEncoding(f) if f.kind() == EncodingErrorKind::InvalidUtf8
    ));
    assert!(matches!(
        inspect_input(Edition::U18_0_2026, Input::utf16_units(&[0xD800]), FULL, &obs_opts).unwrap(),
        MeasureOutcome::InvalidEncoding(f) if f.kind() == EncodingErrorKind::UnpairedHighSurrogate
    ));

    // The output cap bounds UTF-16 transcoding in measure_input.
    assert_eq!(
        measure_input(
            Edition::U18_0_2026,
            Input::utf16_units(&[0x00E9]),
            Options::for_max_input(100).with_output_bytes(1)
        ),
        Err(OperationError::Capacity {
            resource: Resource::Output,
            limit: 1,
        })
    );
}

#[test]
fn deciding_refusal_is_monotonic_across_storage_caps_and_report_options() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Reject)
        .build()
        .unwrap();
    let disabled = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false);
    let default_opts = ReportOptions::new();
    let full_opts = ReportOptions::new()
        .counts(true)
        .findings(64)
        .observations(64)
        .refused_candidate(true)
        .edit_map(true);

    for (label, opts) in [
        ("disabled", &disabled),
        ("default", &default_opts),
        ("full", &full_opts),
    ] {
        let mut saw_refuse = false;
        for storage in (0..=4096).step_by(16) {
            let options = Options::for_max_input(64).with_storage_bytes(storage);
            match profile.evaluate_with_options("a\r\u{0344}", options, opts) {
                Err(err) => {
                    assert!(
                        !saw_refuse,
                        "{label}: storage={storage} regressed from Refuse to {err}"
                    );
                    assert_eq!(
                        err,
                        OperationError::Capacity {
                            resource: Resource::Storage,
                            limit: storage,
                        }
                    );
                }
                Ok(ev) => {
                    let Outcome::Refuse(refused) = ev.outcome() else {
                        panic!("{label}: unexpected outcome at storage={storage}: {ev:?}");
                    };
                    assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
                    assert_eq!(
                        refused.deciding_refusal().target(),
                        &DecidingTarget::Rule(RuleId::CONTROLS_V1)
                    );
                    assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 1, 2)));
                    saw_refuse = true;
                }
            }
        }
        assert!(
            saw_refuse,
            "{label}: expected a refusal by the largest storage cap"
        );
    }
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
        let opts = ReportOptions::new()
            .counts(false)
            .findings(0)
            .observations(0);

        for (form_name, input) in forms {
            let mut decided_snapshot: Option<String> = None;
            for storage in (0..=4096).step_by(16) {
                let options = Options::for_max_input(256).with_storage_bytes(storage);
                let ev = match profile.evaluate_with_options(input, options, &opts) {
                    Err(err) => {
                        assert!(
                            decided_snapshot.is_none(),
                            "{name}/{form_name}: regressed to {err} at storage={storage}"
                        );
                        assert_eq!(
                            err,
                            OperationError::Capacity {
                                resource: Resource::Storage,
                                limit: storage,
                            }
                        );
                        continue;
                    }
                    Ok(ev) => ev,
                };
                let snap = match ev.outcome() {
                    Outcome::Pass(acc) => format!("Pass({:?}, {:?})", acc.as_str(), acc.ledger()),
                    Outcome::Refuse(refused) => format!(
                        "Refuse({:?}, {:?}, {:?})",
                        refused.deciding_refusal(),
                        refused.reason(),
                        refused.attribution()
                    ),
                };
                if let Some(prev) = &decided_snapshot {
                    assert_eq!(prev, &snap, "{name}/{form_name} at storage={storage}");
                } else {
                    decided_snapshot = Some(snap);
                }
            }
            assert!(
                decided_snapshot.is_some(),
                "{name}/{form_name}: expected a decision by the largest storage cap"
            );
        }
    }
}

#[test]
fn retained_detail_draws_on_no_storage_and_keeps_exact_totals() {
    let spaces = " ".repeat(65_536);
    let obs_only = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(1);

    // 1. inspect_input keeps one observation of 65_536 and counts the rest.
    let truncated = inspect_input(
        Edition::U18_0_2026,
        spaces.as_str(),
        Options::for_max_input(65_536),
        &obs_only,
    )
    .unwrap();
    match truncated {
        MeasureOutcome::Complete(report) => {
            assert_eq!(report.observations_state(), SectionState::Truncated);
            assert_eq!(report.observations().len(), 1);
            assert_eq!(report.observations()[0].scalar(), Some(' '));
            assert_eq!(report.omitted_observations(), 65_535);
        }
        other @ MeasureOutcome::InvalidEncoding(_) => {
            panic!("expected Complete report, got {other:?}")
        }
    }

    // A notable scalar at the very end of 64 KiB plain ASCII text is found.
    let mut with_tail_bidi = "a".repeat(65_535);
    with_tail_bidi.push('\u{202E}');
    let len = with_tail_bidi.len() as u64;
    let tail_complete = inspect_input(
        Edition::U18_0_2026,
        with_tail_bidi.as_str(),
        Options::for_max_input(len),
        &obs_only,
    )
    .unwrap();
    match tail_complete {
        MeasureOutcome::Complete(report) => {
            assert_eq!(report.observations_state(), SectionState::Complete);
            assert_eq!(report.observations().len(), 1);
            assert_eq!(report.observations()[0].scalar(), Some('\u{202E}'));
        }
        other @ MeasureOutcome::InvalidEncoding(_) => {
            panic!("expected Complete report, got {other:?}")
        }
    }

    // 2. Requesting detail from evaluate_with_options needs no more storage than the verdict.
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let probe_disabled = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false);
    let options = Options::for_max_input(65_536);
    let completes = |storage| {
        profile
            .evaluate_with_options(
                spaces.as_str(),
                options.with_storage_bytes(storage),
                &probe_disabled,
            )
            .is_ok()
    };
    let (mut low, mut high) = (0, options.storage_bytes());
    while low < high {
        let mid = low + (high - low) / 2;
        if completes(mid) {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    let ev_tight = profile
        .evaluate_with_options(spaces.as_str(), options.with_storage_bytes(low), &obs_only)
        .unwrap();
    assert!(matches!(ev_tight.outcome(), Outcome::Pass(_)));
    // The scan finishes; one space is kept and the rest are counted.
    assert_eq!(
        ev_tight.report().observations_state(),
        SectionState::Truncated
    );
    assert_eq!(ev_tight.report().observations().len(), 1);
    assert_eq!(ev_tight.report().omitted_observations(), 65_535);
}

#[test]
fn exclude_plain_ascii_whitespace_skips_space_and_lf_while_keeping_special_scalars() {
    let mut text = "a b\nc ".repeat(300);
    text.push_str("\u{00A0}\u{200B}\u{202E}\t");

    let filtered = ReportOptions::new()
        .observations(64)
        .exclude_plain_ascii_whitespace(true);
    let MeasureOutcome::Complete(report) = inspect_input(
        Edition::U18_0_2026,
        text.as_str(),
        Options::for_max_input(16_384),
        &filtered,
    )
    .unwrap() else {
        panic!("expected Complete report for filtered inspect_input");
    };
    assert_eq!(report.observations_state(), SectionState::Complete);
    assert_eq!(report.omitted_observations(), 0);
    let scalars: Vec<Option<char>> = report
        .observations()
        .iter()
        .map(text_policy::TextObservation::scalar)
        .collect();
    assert_eq!(
        scalars,
        vec![
            Some('\u{00A0}'),
            Some('\u{200B}'),
            Some('\u{202E}'),
            Some('\t'),
        ]
    );

    let MeasureOutcome::Complete(default_report) = inspect_input(
        Edition::U18_0_2026,
        "a \n\u{200B}",
        Options::for_max_input(16_384),
        &ReportOptions::new().observations(64),
    )
    .unwrap() else {
        panic!("expected Complete report for default inspect_input");
    };
    let default_scalars: Vec<Option<char>> = default_report
        .observations()
        .iter()
        .map(text_policy::TextObservation::scalar)
        .collect();
    assert_eq!(
        default_scalars,
        vec![Some(' '), Some('\n'), Some('\u{200B}')]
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
        profile.evaluate_with_options(Input::str("a"), zero, &ReportOptions::default()),
        Err(OperationError::InputTooLarge { limit: 0 })
    );
}

#[test]
fn utf16_output_bytes_count_decoded_and_repaired_utf8() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false);
    let with_output = |input, limit| {
        profile.evaluate_with_options(
            input,
            Options::for_max_input(64).with_output_bytes(limit),
            &opts,
        )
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
    let ev = with_output(Input::utf16_le_bytes(&unchanged_bytes), 4).unwrap();
    assert_eq!(ev.accepted().unwrap().as_str(), "a\u{00E9}b");

    // One byte short of the decoded UTF-8 length fails with the output capacity error.
    assert_eq!(
        with_output(Input::utf16_le_bytes(&unchanged_bytes), 3),
        short(3)
    );

    // Repaired UTF-16LE ("a\rb" -> 3 decoded UTF-8 bytes, then 3 repaired UTF-8 bytes): the cap
    // bounds each text, not their sum.
    let repaired_le: Vec<u16> = "a\rb".encode_utf16().collect();
    let repaired_bytes: Vec<u8> = repaired_le.iter().flat_map(|u| u.to_le_bytes()).collect();
    let ev = with_output(Input::utf16_le_bytes(&repaired_bytes), 3).unwrap();
    assert_eq!(ev.accepted().unwrap().as_str(), "a\nb");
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
    let with_output = |limit| Options::for_max_input(64).with_output_bytes(limit);
    // 5 decoded UTF-8 bytes ("ok\u{202E}"), whether decoded from UTF-16 or copied for the candidate.
    let opts_cand = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .refused_candidate(true);
    let candidate = |input, options| {
        let ev = profile
            .evaluate_with_options(input, options, &opts_cand)
            .unwrap();
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse, got {:?}", ev.outcome());
        };
        assert_eq!(ev.report().counts_state(), SectionState::Complete);
        refused.diagnostic_candidate().map(str::to_owned)
    };
    for input in [utf16, borrowed] {
        assert_eq!(
            candidate(input, with_output(5)).as_deref(),
            Some("ok\u{202E}")
        );
    }

    // Over the output cap, the candidate is left out and the refusal stands; decoding UTF-16
    // needs the cap itself.
    assert_eq!(candidate(borrowed, with_output(4)), None);
    assert_eq!(
        profile.evaluate_with_options(utf16, with_output(4), &opts_cand),
        Err(OperationError::Capacity {
            resource: Resource::Output,
            limit: 4,
        })
    );

    // When refused_candidate=false, a borrowed input materializes no output.
    let opts_no_cand = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .refused_candidate(false);
    let ev = profile
        .evaluate_with_options(borrowed, with_output(0), &opts_no_cand)
        .unwrap();
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse, got {:?}", ev.outcome());
    };
    assert_eq!(refused.diagnostic_candidate(), None);
    assert_eq!(ev.report().counts_state(), SectionState::Complete);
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
        } as u64;
        if supplied > self.input_bytes {
            return Ok(FieldOutcome::OverAllowance);
        }
        self.input_bytes -= supplied;
        let caps = Options::for_max_input(supplied).with_output_bytes(self.output_bytes);
        let ev = policy.evaluate_with_options(input, caps, &ReportOptions::new())?;
        Ok(match ev.outcome() {
            Outcome::Pass(accepted) => {
                self.output_bytes -= accepted.as_str().len() as u64;
                FieldOutcome::Accepted(accepted.as_str().to_owned())
            }
            Outcome::Refuse(refused) => FieldOutcome::Refused(match refused.reason() {
                RefusalReason::Rule {
                    matcher: PolicyMatcher::Rule(rule),
                    ..
                } => Some(*rule),
                _ => None,
            }),
        })
    }
}

#[test]
fn two_fields_share_one_host_allowance_through_options_alone() {
    let field1 = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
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
