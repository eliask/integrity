//! Integration tests for infallible `core@1` evaluation, refusal, measurement, and report types.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use std::borrow::Cow;

use bounded_unicode::{Edition, Meter};
use text_policy::{
    Attribution, Budget, BuildError, Class, DecidingTarget, EncodingErrorKind, Exhaustion, FieldId,
    FindingKind, FitBoundary, IngressConfig, Input, Limits, MeasureOutcome, Offset, OffsetUnit,
    Outcome, PackId, PolicyBuilder, PolicyMatcher, Profile, ProjectedSpan, RefusalClass,
    RefusalReason, RepairConflictCause, RepairImpact, Repertoire, ReportOptions, RuleId,
    SectionState, SourceEncoding, SourceId, Span, SpanSet, Unit, inspect_input, measure_input,
};

const ORIG: SourceId = SourceId::new(1);

fn full_budget() -> Budget {
    Budget::new()
        .with_input_bytes(1_000_000)
        .with_work(10_000_000)
        .with_output_bytes(1_000_000)
}

fn span(source: SourceId, start: Offset, end: Offset) -> Span {
    Span::new(source, start, end).unwrap()
}

struct TestAccounting {
    remaining: usize,
}

#[derive(Debug)]
struct Exhausted;

impl TestAccounting {
    fn new(limit: usize) -> Self {
        Self { remaining: limit }
    }
}

impl Meter for TestAccounting {
    type Error = Exhausted;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        let steps = usize::try_from(units).map_err(|_| Exhausted)?;
        self.remaining = self.remaining.checked_sub(steps).ok_or(Exhausted)?;
        Ok(())
    }
}

fn nfc_profile(strip_bom: bool) -> Profile {
    let ingress = if strip_bom {
        IngressConfig::strip_encoded_signature()
    } else {
        IngressConfig::strict_text()
    };
    let resolved = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .allow(PackId::LATIN_V1)
        .ingress(ingress)
        .repair(RuleId::NON_NFC_V1)
        .build()
        .unwrap();
    Profile::from_resolved_policy(resolved).unwrap()
}

fn prose_latin() -> Profile {
    Profile::from_field(
        FieldId::PROSE_V1,
        Repertoire::packs(PackId::LATIN_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap()
}

#[test]
fn pass_across_all_five_ingress_forms_with_edit_map_projection() {
    let profile_strip = nfc_profile(true);
    let profile_text = nfc_profile(false);
    let opts = ReportOptions::new().edit_map(true).observations(16);

    // 1. &str: "e\u{0301} @name" -> "é @name"
    let ev_str = profile_text.evaluate_with_options("e\u{0301} @name", full_budget(), &opts);
    assert_eq!(ev_str.policy().edition(), Edition::U18_0_2026);
    assert_eq!(
        ev_str.policy().edition_digest(),
        Edition::U18_0_2026.digest()
    );
    assert!(ev_str.policy().policy_digest().is_some());
    assert_eq!(
        ev_str.policy().policy_digest_hex().as_deref(),
        Some(profile_text.policy_digest_hex().unwrap().as_str())
    );
    let acc_str = ev_str.accepted().unwrap();
    assert_eq!(acc_str.as_str(), "é @name");
    assert_eq!(acc_str.consumed_signature(), None);
    assert_eq!(acc_str.policy(), ev_str.policy());
    assert_eq!(acc_str.ledger().len(), 1);
    assert_eq!(acc_str.ledger().records()[0].rule(), RuleId::NON_NFC_V1);
    assert_eq!(
        acc_str.ledger().records()[0].impact(),
        RepairImpact::Spelling
    );

    let edit_map = acc_str.edit_map().unwrap();
    let out_id = edit_map.output_source().id();
    let mut accounting = TestAccounting::new(100);
    // Facet "@name" at [4, 9) in original UTF-8 projects to [3, 8) in output.
    assert_eq!(
        edit_map
            .project_span(span(ORIG, 4, 9), &mut accounting)
            .unwrap(),
        ProjectedSpan::Exact(span(out_id, 3, 8))
    );
    // Splitting NFC interior [0, 3) at [0, 1) projects to Ambiguous covering [0, 2).
    assert_eq!(
        edit_map
            .project_span(span(ORIG, 0, 1), &mut accounting)
            .unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(out_id, 0, 2)
        }
    );
    assert_eq!(ev_str.report().edit_map_state(), SectionState::Complete);
    assert!(ev_str.report().edit_map().is_some());
    assert_eq!(ev_str.report().counts_state(), SectionState::Complete);
    assert_eq!(ev_str.report().input_counts().unwrap().bytes, 9);
    assert_eq!(ev_str.report().output_counts().unwrap().bytes, 8);
    assert_eq!(ev_str.report().observations().len(), 1);
    assert_eq!(ev_str.report().observations()[0].scalar(), Some(' '));

    // Zero-copy borrowed check for unchanged &str and UTF-8 &[u8]
    let unchanged_str = "hello";
    let ev_borrow_str =
        profile_text.evaluate_with_options(unchanged_str, full_budget(), &ReportOptions::default());
    let cow_str = match ev_borrow_str.into_outcome() {
        Outcome::Pass(acc) => acc.into_cow(),
        other => panic!("expected Pass, got {other:?}"),
    };
    assert!(matches!(cow_str, Cow::Borrowed(_)));
    assert_eq!(cow_str.as_ptr(), unchanged_str.as_ptr());

    let unchanged_bytes = b"hello";
    let ev_borrow_bytes = profile_text.evaluate_with_options(
        unchanged_bytes.as_slice(),
        full_budget(),
        &ReportOptions::default(),
    );
    let cow_bytes = match ev_borrow_bytes.into_outcome() {
        Outcome::Pass(acc) => acc.into_cow(),
        other => panic!("expected Pass, got {other:?}"),
    };
    assert!(matches!(cow_bytes, Cow::Borrowed(_)));
    assert_eq!(cow_bytes.as_ptr(), unchanged_bytes.as_ptr());

    // 2. UTF-8 bytes with BOM: EF BB BF + "e\u{0301} @name"
    let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
    utf8_bom.extend_from_slice("e\u{0301} @name".as_bytes());
    let ev_utf8 =
        profile_strip.evaluate_with_options(Input::utf8_bytes(&utf8_bom), full_budget(), &opts);
    let acc_utf8 = ev_utf8.accepted().unwrap();
    assert_eq!(acc_utf8.as_str(), "é @name");
    assert_eq!(acc_utf8.consumed_signature(), Some(span(ORIG, 0, 3)));
    assert_eq!(
        acc_utf8.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 3, 6))
    );
    let map_utf8 = acc_utf8.edit_map().unwrap();
    assert_eq!(
        map_utf8
            .project_span(span(ORIG, 7, 12), &mut accounting)
            .unwrap(),
        ProjectedSpan::Exact(span(map_utf8.output_source().id(), 3, 8))
    );

    // 3. UTF-16LE + BOM: FF FE + "e\u{0301} @name"
    let mut le_bytes = vec![0xFF, 0xFE];
    for u in "e\u{0301} @name".encode_utf16() {
        le_bytes.extend_from_slice(&u.to_le_bytes());
    }
    let ev_le =
        profile_strip.evaluate_with_options(Input::utf16_le_bytes(&le_bytes), full_budget(), &opts);
    let acc_le = ev_le.accepted().unwrap();
    assert_eq!(acc_le.as_str(), "é @name");
    assert_eq!(acc_le.consumed_signature(), Some(span(ORIG, 0, 2)));
    assert_eq!(
        acc_le.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 2, 6))
    );
    let map_le = acc_le.edit_map().unwrap();
    assert_eq!(
        map_le
            .project_span(span(ORIG, 8, 18), &mut accounting)
            .unwrap(),
        ProjectedSpan::Exact(span(map_le.output_source().id(), 3, 8))
    );

    // 4. UTF-16BE (no BOM): "e\u{0301} @name"
    let mut be_bytes = Vec::new();
    for u in "e\u{0301} @name".encode_utf16() {
        be_bytes.extend_from_slice(&u.to_be_bytes());
    }
    let ev_be =
        profile_text.evaluate_with_options(Input::utf16_be_bytes(&be_bytes), full_budget(), &opts);
    let acc_be = ev_be.accepted().unwrap();
    assert_eq!(acc_be.as_str(), "é @name");
    assert_eq!(acc_be.consumed_signature(), None);
    assert_eq!(
        acc_be.ledger().records()[0].attribution(),
        &Attribution::Exact(span(ORIG, 0, 4))
    );
    let map_be = acc_be.edit_map().unwrap();
    assert_eq!(
        map_be
            .project_span(span(ORIG, 6, 16), &mut accounting)
            .unwrap(),
        ProjectedSpan::Exact(span(map_be.output_source().id(), 3, 8))
    );

    // 5. Native UTF-16 units: "e\u{0301} @name"
    let units: Vec<u16> = "e\u{0301} @name".encode_utf16().collect();
    let ev_units =
        profile_text.evaluate_with_options(Input::utf16_units(&units), full_budget(), &opts);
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
    let map_units = acc_units.edit_map().unwrap();
    assert_eq!(
        map_units
            .project_span(span(ORIG, 3, 8), &mut accounting)
            .unwrap(),
        ProjectedSpan::Exact(span(map_units.output_source().id(), 3, 8))
    );

    // Default ReportOptions omits EditMap.
    let ev_default = profile_text.evaluate_with_options(
        "e\u{0301} @name",
        full_budget(),
        &ReportOptions::default(),
    );
    assert!(ev_default.accepted().unwrap().edit_map().is_none());
    assert!(ev_default.report().edit_map().is_none());
    assert_eq!(ev_default.report().edit_map_state(), SectionState::Omitted);

    // Incomplete outcome on exhausted budget.
    let zero = Budget::new()
        .with_input_bytes(0)
        .with_work(0)
        .with_output_bytes(0);
    let ev_inc = profile_text.evaluate_with_options("hello", zero, &ReportOptions::default());
    assert!(ev_inc.accepted().is_none());
    assert_eq!(
        ev_inc.outcome(),
        &Outcome::Incomplete(Exhaustion::InputBytes)
    );

    // Unsupported repair(emoji@1) is rejected by PolicyBuilder with NoRepair.
    assert!(matches!(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::EMOJI_V1)
            .build(),
        Err(BuildError::NoRepair(_))
    ));
}

#[test]
fn invalid_encoding_refusals_across_utf8_and_utf16() {
    let profile_strip = nfc_profile(true);

    // 1. UTF-8 ill-formed sequence: "a\xFFb" -> [1, 2)
    let ev_u8 = profile_strip.evaluate_with_options(
        b"a\xFFb".as_slice(),
        full_budget(),
        &ReportOptions::default(),
    );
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
        other => panic!("expected Refuse, got {other:?}"),
    }

    // 2. UTF-16LE odd trailing byte with BOM: FF FE 61 00 62 -> sig [0, 2), error [4, 5)
    let le_odd = [0xFF, 0xFE, 0x61, 0x00, 0x62];
    let ev_le = profile_strip.evaluate_with_options(
        Input::utf16_le_bytes(&le_odd),
        full_budget(),
        &ReportOptions::default(),
    );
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
        other => panic!("expected Refuse, got {other:?}"),
    }

    // 3. UTF-16BE high surrogate followed by single byte: FE FF D8 00 DC -> sig [0, 2), error [2, 4)
    let be_surrogate = [0xFE, 0xFF, 0xD8, 0x00, 0xDC];
    let ev_be = profile_strip.evaluate_with_options(
        Input::utf16_be_bytes(&be_surrogate),
        full_budget(),
        &ReportOptions::default(),
    );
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
        other => panic!("expected Refuse, got {other:?}"),
    }

    // 4. Native UTF-16 unpaired low surrogate: [0x0061, 0xDC00] -> [1, 2) in Utf16Units
    let native_bad = [0x0061u16, 0xDC00];
    let ev_native = profile_strip.evaluate_with_options(
        Input::utf16_units(&native_bad),
        full_budget(),
        &ReportOptions::default(),
    );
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
        other => panic!("expected Refuse, got {other:?}"),
    }
}

#[test]
fn rule_conflict_and_limit_refusals_with_fit_boundaries() {
    // 1. Rule refusal + PolicyFindings (separated from TextObservations)
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .reject(RuleId::BIDI_CONTROLS_V1)
            .reject(RuleId::CONTROLS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let opts = ReportOptions::new()
        .findings(10)
        .observations(10)
        .refused_candidate(true);
    let ev_rule = profile.evaluate_with_options("\x03a\u{202E}", full_budget(), &opts);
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
        other => panic!("expected Refuse, got {other:?}"),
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
    let ev_rep = p_latin.evaluate_with_options("\u{212A}", full_budget(), &opts);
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
        other => panic!("expected Refuse, got {other:?}"),
    }

    // 3. RepairConflict(ChangesGraphemeSegmentation) with Disjoint attribution
    let ev_conflict =
        p_latin.evaluate_with_options("a \u{0301}", full_budget(), &ReportOptions::default());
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
        other => panic!("expected Refuse, got {other:?}"),
    }

    // 4a. MaxLimitExceeded with FitBoundary::FitsThrough
    let lim_fits = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .max_limit(Unit::Bytes, 5)
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev_fits = lim_fits.evaluate_with_options("a😀b", full_budget(), &ReportOptions::default());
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
        other => panic!("expected Refuse, got {other:?}"),
    }
    assert_eq!(ev_fits.report().limits().len(), 1);
    assert_eq!(ev_fits.report().limits()[0].actual(), Some(6));
    assert_eq!(
        ev_fits.report().limits()[0].fit_boundary(),
        FitBoundary::FitsThrough(5)
    );

    // 4b. MaxLimitExceeded with FitBoundary::NoFit (both max=0 and scalar larger than max)
    let lim_zero = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .max_limit(Unit::Bytes, 0)
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev_nofit = lim_zero.evaluate_with_options("a", full_budget(), &ReportOptions::default());
    match ev_nofit.outcome() {
        Outcome::Refuse(refused) => match refused.reason() {
            RefusalReason::MaxLimitExceeded(v) => {
                assert_eq!(v.max(), 0);
                assert_eq!(v.over_by(), 1);
                assert_eq!(v.fit_boundary(), FitBoundary::NoFit);
            }
            other => panic!("unexpected reason: {other:?}"),
        },
        other => panic!("expected Refuse, got {other:?}"),
    }

    let lim_two = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .max_limit(Unit::Bytes, 2)
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev_nofit_emoji =
        lim_two.evaluate_with_options("😀", full_budget(), &ReportOptions::default());
    match ev_nofit_emoji.outcome() {
        Outcome::Refuse(refused) => match refused.reason() {
            RefusalReason::MaxLimitExceeded(v) => {
                assert_eq!(v.max(), 2);
                assert_eq!(v.over_by(), 2);
                assert_eq!(v.fit_boundary(), FitBoundary::NoFit);
            }
            other => panic!("unexpected reason: {other:?}"),
        },
        other => panic!("expected Refuse, got {other:?}"),
    }

    // 4c. MaxLimitExceeded with FitBoundary::Unavailable when work runs out during recount
    let lim_recount = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .repair(RuleId::CR_V1)
            .max_limit(Unit::Scalars, 4)
            .max_limit(Unit::Utf16Units, 1)
            .build()
            .unwrap(),
    )
    .unwrap();
    // Find the exact tight budget where Utf16Units max=1 decides early at the second scalar,
    // before the 4th scalar exhausts work during recount.
    let input = "ab\rc";
    let mut found_unavailable = false;
    for w in 1..64 {
        let b = Budget::new()
            .with_input_bytes(64)
            .with_work(w)
            .with_output_bytes(64);
        let ev = lim_recount.evaluate_with_options(input, b, &ReportOptions::default());
        if let Outcome::Refuse(refused) = ev.outcome()
            && let RefusalReason::MaxLimitExceeded(v) = refused.reason()
            && v.fit_boundary() == FitBoundary::Unavailable
        {
            assert_eq!(v.unit(), Unit::Utf16Units);
            assert_eq!(v.max(), 1);
            assert!(v.over_by() >= 1);
            found_unavailable = true;
            break;
        }
    }
    assert!(
        found_unavailable,
        "expected tight budget to yield MaxLimitExceeded with FitBoundary::Unavailable"
    );

    // 5. MinLimitNotMet
    let lim_min = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .allow(PackId::LATIN_V1)
            .min_limit(Unit::Scalars, 2)
            .min_limit(Unit::Graphemes, 2)
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev_min = lim_min.evaluate_with_options("a", full_budget(), &ReportOptions::default());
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
        other => panic!("expected Refuse, got {other:?}"),
    }
}

#[test]
fn report_options_never_alter_verdict_or_deciding_refusal() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .field(FieldId::PROSE_V1)
            .allow(PackId::LATIN_V1)
            .max_limit(Unit::Bytes, 5)
            .build()
            .unwrap(),
    )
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
        for work_limit in 0..80 {
            let budget = Budget::new()
                .with_input_bytes(64)
                .with_work(work_limit)
                .with_output_bytes(64);
            let baseline = profile.evaluate_with_options(input, budget, &option_sets[0]);
            for opts in &option_sets[1..] {
                let varied = profile.evaluate_with_options(input, budget, opts);
                match (baseline.outcome(), varied.outcome()) {
                    (Outcome::Pass(a), Outcome::Pass(b)) => {
                        assert_eq!(a.as_str(), b.as_str());
                        assert_eq!(a.ledger(), b.ledger());
                    }
                    (Outcome::Refuse(a), Outcome::Refuse(b)) => {
                        assert_eq!(a.deciding_refusal(), b.deciding_refusal());
                        assert_eq!(a.reason(), b.reason());
                        assert_eq!(a.attribution(), b.attribution());
                    }
                    (Outcome::Incomplete(a), Outcome::Incomplete(b)) => {
                        assert_eq!(a, b);
                    }
                    (a, b) => panic!(
                        "ReportOptions altered verdict at work={work_limit} for {input:?}: {a:?} vs {b:?}"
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
        match measure_input(input, full_budget()) {
            MeasureOutcome::Complete(report) => {
                let c = report.counts().unwrap();
                assert_eq!(c.bytes, 8, "case {idx}");
                assert_eq!(c.scalars, 3, "case {idx}");
                assert_eq!(c.utf16_units, 4, "case {idx}");
                assert_eq!(c.graphemes, 3, "case {idx}");
                assert_eq!(report.counts_state(), SectionState::Complete);
                assert_eq!(report.observations_state(), SectionState::Omitted);
                assert!(report.observations().is_empty());
                assert_eq!(report.edition(), Edition::LATEST);
            }
            other => panic!("expected Complete, got {other:?}"),
        }

        match inspect_input(input, full_budget(), &obs_opts) {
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
            other => panic!("expected Complete, got {other:?}"),
        }

        match inspect_input(input, full_budget(), &no_obs_opts) {
            MeasureOutcome::Complete(report) => {
                assert_eq!(report.counts_state(), SectionState::Omitted);
                assert!(report.counts().is_none());
                assert_eq!(report.observations_state(), SectionState::Omitted);
                assert!(report.observations().is_empty());
            }
            other => panic!("expected Complete, got {other:?}"),
        }
    }

    // InvalidEncoding in measure_input & inspect_input
    assert!(matches!(
        measure_input(Input::utf8_bytes(b"\xFF"), full_budget()),
        MeasureOutcome::InvalidEncoding(f) if f.kind() == EncodingErrorKind::InvalidUtf8
    ));
    assert!(matches!(
        inspect_input(Input::utf16_units(&[0xD800]), full_budget(), &obs_opts),
        MeasureOutcome::InvalidEncoding(f) if f.kind() == EncodingErrorKind::UnpairedHighSurrogate
    ));

    // Incomplete in measure_input & inspect_input
    let zero_work = Budget::new()
        .with_input_bytes(100)
        .with_work(0)
        .with_output_bytes(100);
    assert_eq!(
        measure_input("abc", zero_work),
        MeasureOutcome::Incomplete(Exhaustion::Work)
    );
    assert_eq!(
        inspect_input(Input::utf16_units(&[0x0061]), zero_work, &obs_opts),
        MeasureOutcome::Incomplete(Exhaustion::Work)
    );

    let tiny_out = Budget::new()
        .with_input_bytes(100)
        .with_work(100)
        .with_output_bytes(1);
    assert_eq!(
        measure_input(Input::utf16_units(&[0x00E9]), tiny_out),
        MeasureOutcome::Incomplete(Exhaustion::OutputBytes)
    );
}

#[test]
fn evaluate_short_circuits_after_deciding_refusal_without_monotonicity_regression() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .reject(&[RuleId::CONTROLS_V1, RuleId::NON_NFC_V1])
            .build()
            .unwrap(),
    )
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
        let mut saw_incomplete = false;
        let mut saw_refuse = false;
        for work in 0..=64 {
            let budget = Budget::new()
                .with_input_bytes(64)
                .with_output_bytes(64)
                .with_work(work);
            let ev = profile.evaluate_with_options("a\r\u{0344}", budget, opts);
            match ev.outcome() {
                Outcome::Incomplete(Exhaustion::Work) => {
                    assert!(
                        !saw_refuse,
                        "{label}: work={work} regressed from Refuse back to Incomplete(Work)"
                    );
                    saw_incomplete = true;
                }
                Outcome::Refuse(refused) => {
                    assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
                    assert_eq!(
                        refused.deciding_refusal().target(),
                        &DecidingTarget::Rule(RuleId::CONTROLS_V1)
                    );
                    assert_eq!(refused.attribution(), &Attribution::Exact(span(ORIG, 1, 2)));
                    saw_refuse = true;
                }
                other => panic!("{label}: unexpected outcome at work={work}: {other:?}"),
            }
        }
        assert!(
            saw_incomplete && saw_refuse,
            "{label}: expected transition from Incomplete(Work) to Refuse"
        );
    }
}

#[test]
fn evaluate_work_monotonicity_across_all_ingress_encodings() {
    let profile_refuse = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .reject(&[RuleId::CONTROLS_V1, RuleId::NON_NFC_V1])
            .max_limit(Unit::Graphemes, 2)
            .build()
            .unwrap(),
    )
    .unwrap();
    let profile_pass = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::CR_V1, RuleId::NON_NFC_V1])
            .max_limit(Unit::Scalars, 16)
            .build()
            .unwrap(),
    )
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
            let mut saw_incomplete = false;
            for work in 0..=256 {
                let budget = Budget::new()
                    .with_input_bytes(256)
                    .with_output_bytes(256)
                    .with_work(work);
                let ev = profile.evaluate_with_options(input, budget, &opts);
                match ev.outcome() {
                    Outcome::Incomplete(Exhaustion::Work) => {
                        assert!(
                            decided_snapshot.is_none(),
                            "{name}/{form_name}: regressed to Incomplete(Work) at work={work}"
                        );
                        saw_incomplete = true;
                    }
                    Outcome::Pass(acc) => {
                        let snap = format!("Pass({:?}, {:?})", acc.as_str(), acc.ledger());
                        if let Some(prev) = &decided_snapshot {
                            assert_eq!(prev, &snap, "{name}/{form_name} at work={work}");
                        } else {
                            decided_snapshot = Some(snap);
                        }
                    }
                    Outcome::Refuse(refused) => {
                        let snap = format!(
                            "Refuse({:?}, {:?}, {:?})",
                            refused.deciding_refusal(),
                            refused.reason(),
                            refused.attribution()
                        );
                        if let Some(prev) = &decided_snapshot {
                            assert_eq!(prev, &snap, "{name}/{form_name} at work={work}");
                        } else {
                            decided_snapshot = Some(snap);
                        }
                    }
                    other @ Outcome::Incomplete(_) => {
                        panic!("{name}/{form_name}: unexpected {other:?} at work={work}")
                    }
                }
            }
            assert!(
                saw_incomplete && decided_snapshot.is_some(),
                "{name}/{form_name}: expected incomplete -> decided transition"
            );
        }
    }
}

#[test]
fn optional_reporting_draws_only_authorized_budget_without_implicit_fuel() {
    let spaces = " ".repeat(65_536);
    let obs_only = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(1);

    // 1. inspect_input with work=1 and optional_work=None cannot walk 65_536 scalars.
    let limited = inspect_input(
        spaces.as_str(),
        Budget::new().with_input_bytes(65_536).with_work(1),
        &obs_only,
    );
    match limited {
        MeasureOutcome::Complete(report) => {
            assert_eq!(
                report.observations_state(),
                SectionState::Incomplete(Exhaustion::Work)
            );
            assert!(report.observations().is_empty());
        }
        other => panic!("expected Complete report with incomplete observations, got {other:?}"),
    }

    // With an explicit optional_work pool, inspect_input completes the observation scan.
    let with_opt_pool = inspect_input(
        spaces.as_str(),
        Budget::new()
            .with_input_bytes(65_536)
            .with_work(1)
            .with_optional_work(1_000_000),
        &obs_only,
    );
    match with_opt_pool {
        MeasureOutcome::Complete(report) => {
            assert_eq!(report.observations_state(), SectionState::Truncated);
            assert_eq!(report.observations().len(), 1);
            assert_eq!(report.observations()[0].scalar(), Some(' '));
            assert_eq!(report.omitted_observations(), 65_535);
        }
        other => panic!("expected Complete report, got {other:?}"),
    }

    // Also verify with a trailing notable scalar at the very end of 64 KiB plain ASCII text.
    let mut with_tail_bidi = "a".repeat(65_535);
    with_tail_bidi.push('\u{202E}');
    let len = with_tail_bidi.len() as u64;
    let tail_limited = inspect_input(
        with_tail_bidi.as_str(),
        Budget::new().with_input_bytes(len).with_work(1),
        &obs_only,
    );
    match tail_limited {
        MeasureOutcome::Complete(report) => {
            assert_eq!(
                report.observations_state(),
                SectionState::Incomplete(Exhaustion::Work)
            );
            assert!(report.observations().is_empty());
        }
        other => panic!("expected Complete report, got {other:?}"),
    }
    let tail_complete = inspect_input(
        with_tail_bidi.as_str(),
        Budget::new()
            .with_input_bytes(len)
            .with_work(1)
            .with_optional_work(1_000_000),
        &obs_only,
    );
    match tail_complete {
        MeasureOutcome::Complete(report) => {
            assert_eq!(report.observations_state(), SectionState::Complete);
            assert_eq!(report.observations().len(), 1);
            assert_eq!(report.observations()[0].scalar(), Some('\u{202E}'));
        }
        other => panic!("expected Complete report, got {other:?}"),
    }

    // 2. Profile::evaluate / evaluate_with_options never manufacture optional work outside Budget.
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .reject(RuleId::CONTROLS_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let ev_one = profile.evaluate_with_options(
        spaces.as_str(),
        Budget::new()
            .with_input_bytes(65_536)
            .with_output_bytes(65_536)
            .with_work(1),
        &obs_only,
    );
    assert_eq!(ev_one.outcome(), &Outcome::Incomplete(Exhaustion::Work));

    // Probe exact mandatory work without optional reporting.
    let probe_disabled = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false);
    let ev_probe = profile.evaluate_with_options(
        spaces.as_str(),
        Budget::for_max_input(65_536),
        &probe_disabled,
    );
    assert!(matches!(ev_probe.outcome(), Outcome::Pass(_)));
    let min_work = ev_probe.report().usage().work();

    let ev_tight = profile.evaluate_with_options(
        spaces.as_str(),
        Budget::new()
            .with_input_bytes(65_536)
            .with_output_bytes(65_536)
            .with_work(min_work),
        &obs_only,
    );
    assert!(
        matches!(ev_tight.outcome(), Outcome::Pass(_)),
        "expected Pass at min_work={min_work}, got {:?}",
        ev_tight.outcome()
    );
    assert_eq!(
        ev_tight.report().observations_state(),
        SectionState::Incomplete(Exhaustion::Work)
    );
    assert!(ev_tight.report().observations().is_empty());

    // Even with optional_work=None, increasing caller work budget satisfies optional reporting.
    let ev_more_work = profile.evaluate_with_options(
        spaces.as_str(),
        Budget::new()
            .with_input_bytes(65_536)
            .with_output_bytes(65_536)
            .with_work(1_000_000),
        &obs_only,
    );
    assert!(matches!(ev_more_work.outcome(), Outcome::Pass(_)));
    // The scan finishes; one space is kept and the rest are counted.
    assert_eq!(
        ev_more_work.report().observations_state(),
        SectionState::Truncated
    );
    assert_eq!(ev_more_work.report().omitted_observations(), 65_535);

    // Or keeping tight mandatory work and adding explicit optional_work succeeds cleanly.
    let ev_opt = profile.evaluate_with_options(
        spaces.as_str(),
        Budget::new()
            .with_input_bytes(65_536)
            .with_output_bytes(65_536)
            .with_work(min_work)
            .with_optional_work(1_000_000),
        &obs_only,
    );
    assert!(matches!(ev_opt.outcome(), Outcome::Pass(_)));
    assert_eq!(
        ev_opt.report().observations_state(),
        SectionState::Truncated
    );
}

#[test]
fn exclude_plain_ascii_whitespace_skips_space_and_lf_while_keeping_special_scalars() {
    let mut text = "a b\nc ".repeat(300);
    text.push_str("\u{00A0}\u{200B}\u{202E}\t");

    let filtered = ReportOptions::new()
        .observations(64)
        .exclude_plain_ascii_whitespace(true);
    let MeasureOutcome::Complete(report) =
        inspect_input(text.as_str(), Budget::for_max_input(16_384), &filtered)
    else {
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
        "a \n\u{200B}",
        Budget::for_max_input(16_384),
        &ReportOptions::new().observations(64),
    ) else {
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
    let zero = Budget::zero();
    assert_eq!(zero.input_bytes(), 0);
    assert_eq!(zero.output_bytes(), 0);
    assert_eq!(zero.working_storage_bytes(), 0);
    assert_eq!(zero.work(), 0);
    assert_eq!(zero.optional_work(), Some(0));
    assert_eq!(zero.optional_storage_bytes(), Some(0));

    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .compile()
        .unwrap();
    let non_empty = profile.evaluate_with_options(Input::str("a"), zero, &ReportOptions::default());
    assert!(matches!(
        non_empty.outcome(),
        Outcome::Incomplete(Exhaustion::InputBytes)
    ));
}

#[test]
fn utf16_output_bytes_count_decoded_and_repaired_utf8() {
    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .repair(RuleId::CR_V1)
        .compile()
        .unwrap();
    let opts = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false);

    // Unchanged UTF-16LE ("a\u{00E9}b" -> 4 decoded UTF-8 bytes, 6 UTF-16LE input bytes).
    let unchanged_le: Vec<u16> = "a\u{00E9}b".encode_utf16().collect();
    let unchanged_bytes: Vec<u8> = unchanged_le.iter().flat_map(|u| u.to_le_bytes()).collect();
    let exact_unchanged = Budget::for_max_input(64).with_output_bytes(4);
    let ev = profile.evaluate_with_options(
        Input::utf16_le_bytes(&unchanged_bytes),
        exact_unchanged,
        &opts,
    );
    assert_eq!(ev.accepted().unwrap().as_str(), "a\u{00E9}b");
    assert_eq!(ev.report().usage().output_bytes(), 4);

    // One byte short of the decoded UTF-8 length fails with OutputBytes.
    let short_unchanged = Budget::for_max_input(64).with_output_bytes(3);
    assert_eq!(
        profile
            .evaluate_with_options(
                Input::utf16_le_bytes(&unchanged_bytes),
                short_unchanged,
                &opts
            )
            .outcome(),
        &Outcome::Incomplete(Exhaustion::OutputBytes)
    );

    // Repaired UTF-16LE ("a\rb" -> 3 decoded UTF-8 bytes and 3 repaired UTF-8 bytes).
    let repaired_le: Vec<u16> = "a\rb".encode_utf16().collect();
    let repaired_bytes: Vec<u8> = repaired_le.iter().flat_map(|u| u.to_le_bytes()).collect();
    let ev = profile.evaluate_with_options(
        Input::utf16_le_bytes(&repaired_bytes),
        Budget::for_max_input(64).with_output_bytes(6),
        &opts,
    );
    assert_eq!(ev.accepted().unwrap().as_str(), "a\nb");
    assert_eq!(ev.report().usage().output_bytes(), 6);
}

#[test]
fn refused_candidate_is_charged_once_to_optional_storage() {
    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::BIDI_CONTROLS_V1)
        .compile()
        .unwrap();
    let utf16_units: Vec<u16> = "ok\u{202E}".encode_utf16().collect();
    let utf16_bytes: Vec<u8> = utf16_units.iter().flat_map(|u| u.to_le_bytes()).collect();
    // 5 decoded UTF-8 bytes ("ok\u{202E}"), single 64-byte tracked String capacity in optional pool.
    let tight_budget = Budget::for_max_input(64)
        .with_output_bytes(5)
        .with_optional_storage_bytes(64);
    let opts_cand = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .refused_candidate(true);
    for input in [
        Input::utf16_le_bytes(&utf16_bytes),
        Input::str("ok\u{202E}"),
    ] {
        let ev = profile.evaluate_with_options(input, tight_budget, &opts_cand);
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse, got {:?}", ev.outcome());
        };
        assert_eq!(refused.diagnostic_candidate(), Some("ok\u{202E}"));
        assert_eq!(ev.report().counts_state(), SectionState::Complete);
    }

    // When refused_candidate=false, counts do not allocate from optional_storage_bytes.
    let zero_opt_budget = Budget::for_max_input(64).with_optional_storage_bytes(0);
    let opts_no_cand = ReportOptions::new()
        .counts(true)
        .findings(0)
        .observations(0)
        .refused_candidate(false);
    let ev =
        profile.evaluate_with_options(Input::str("ok\u{202E}"), zero_opt_budget, &opts_no_cand);
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse, got {:?}", ev.outcome());
    };
    assert_eq!(refused.diagnostic_candidate(), None);
    assert_eq!(ev.report().counts_state(), SectionState::Complete);
    assert_eq!(ev.report().usage().peak_optional_storage_bytes(), 0);
}
