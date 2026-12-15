//! Integration tests for canonical coalesced repair ledgers and replay verification.
#![allow(clippy::panic, clippy::unwrap_used)]

use std::ops::Range;

use text_policy::{
    Attribution, Budget, EditMap, Execution, Exhaustion, FieldId, IngressConfig, IngressDecode,
    Input, Limits, Offset, OffsetUnit, Outcome, PackId, PackSet, PolicyBuilder, Profile,
    RawReplayRecord, RepairImpact, RepairLedger, RepairRecord, Repertoire, ReplayError,
    ReportOptions, RuleId, SourceEncoding, SourceId, Span, SpanSet, Workspace, decode_ingress,
};

const FULL: Budget = Budget::new()
    .with_input_bytes(1_000_000)
    .with_work(10_000_000)
    .with_output_bytes(1_000_000);

fn span(source: SourceId, start: Offset, end: Offset) -> Span {
    Span::new(source, start, end).unwrap()
}

type ExpectedLedgerRecord<'a> = (
    RuleId,
    RepairImpact,
    Range<usize>,
    &'a str,
    Attribution,
    Option<Range<Offset>>,
);

fn run_pass<'a>(
    profile: &Profile,
    input: impl Into<Input<'a>>,
    budget: Budget,
) -> (String, String, RepairLedger, EditMap, Option<Span>) {
    let input = input.into();
    let resolved = profile.resolved_policy();
    let decoded = match decode_ingress(
        input,
        resolved.ingress(),
        SourceId::new(1),
        SourceId::new(2),
        budget,
    ) {
        IngressDecode::Decoded(d) => d.text().to_owned(),
        other => panic!("expected Decoded, got {other:?}"),
    };
    let opts = ReportOptions::new().edit_map(true);
    let ev = profile.evaluate_with_options(input, budget, &opts);
    match ev.into_outcome() {
        Outcome::Pass(acc) => {
            let consumed_signature = acc.consumed_signature();
            let edit_map = acc.edit_map().unwrap().clone();
            let ledger = acc.ledger().clone();
            let output = acc.into_cow().into_owned();
            (decoded, output, ledger, edit_map, consumed_signature)
        }
        other => panic!("expected Pass, got {other:?}"),
    }
}

fn assert_ledger_table(
    profile: &Profile,
    input: &str,
    expected_y: &str,
    expected: &[ExpectedLedgerRecord<'_>],
) -> (RepairLedger, EditMap) {
    let (decoded_x, output_y, ledger, edit_map, consumed_signature) =
        run_pass(profile, input, FULL);
    assert_eq!(decoded_x, input);
    assert_eq!(output_y, expected_y);
    assert_eq!(consumed_signature, None);

    let out_id = edit_map.output_source().id();
    assert_eq!(ledger.len(), expected.len());
    assert_eq!(ledger.is_empty(), expected.is_empty());

    for (rec, (rule, impact, pass_range, repl, attr, final_range)) in
        ledger.records().iter().zip(expected)
    {
        assert_eq!(rec.rule(), *rule);
        assert_eq!(rec.impact(), *impact);
        assert_eq!(rec.pass_input_range(), *pass_range);
        assert_eq!(rec.replacement(), *repl);
        assert_eq!(rec.attribution(), attr);
        assert_eq!(
            rec.final_span(),
            final_range.as_ref().map(|r| span(out_id, r.start, r.end))
        );
    }

    let resolved = profile.resolved_policy();
    assert_eq!(ledger.replay(&decoded_x, resolved), Ok(output_y));

    let raw_records: Vec<RawReplayRecord> = ledger.records().iter().map(Into::into).collect();
    assert_eq!(
        RepairLedger::replay_raw(&raw_records, &decoded_x, resolved),
        Ok(expected_y.to_owned())
    );

    (ledger, edit_map)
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

fn label_latin() -> Profile {
    Profile::from_field(
        FieldId::LABEL_V1,
        Repertoire::packs(PackId::LATIN_V1.into()),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap()
}

#[test]
fn worked_ledgers_all_eight_through_real_engine() {
    let orig = SourceId::new(1);
    let mut total_records = 0usize;

    // 1. P, "a\u{200B}\r \n" -> "a\n\n" (3 records)
    let (l1, _) = assert_ledger_table(
        &prose_latin(),
        "a\u{200B}\r \n",
        "a\n\n",
        &[
            (
                RuleId::CR_V1,
                RepairImpact::Spelling,
                4..5,
                "\n",
                Attribution::Exact(span(orig, 4, 5)),
                Some(1..2),
            ),
            (
                RuleId::PASTE_DEBRIS_V1,
                RepairImpact::Layout,
                1..4,
                "",
                Attribution::Exact(span(orig, 1, 4)),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                2..3,
                "",
                Attribution::Exact(span(orig, 5, 6)),
                None,
            ),
        ],
    );
    total_records += l1.len();

    // 2. L, "\t\u{00A0}a\u{2010}e\u{0301} \r\n" -> "a-\u{00E9}" (6 records)
    let (l2, _) = assert_ledger_table(
        &label_latin(),
        "\t\u{00A0}a\u{2010}e\u{0301} \r\n",
        "a-\u{00E9}",
        &[
            (
                RuleId::CR_V1,
                RepairImpact::Spelling,
                11..13,
                "\n",
                Attribution::Exact(span(orig, 11, 13)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                1..3,
                " ",
                Attribution::Exact(span(orig, 1, 3)),
                None,
            ),
            (
                RuleId::HYPHEN_VARIANTS_V1,
                RepairImpact::Layout,
                3..6,
                "-",
                Attribution::Exact(span(orig, 4, 7)),
                Some(1..2),
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                0..2,
                "",
                Attribution::Exact(span(orig, 0, 3)),
                None,
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                7..9,
                "",
                Attribution::Exact(span(orig, 10, 13)),
                None,
            ),
            (
                RuleId::NON_NFC_V1,
                RepairImpact::Spelling,
                2..5,
                "\u{00E9}",
                Attribution::Exact(span(orig, 7, 10)),
                Some(2..4),
            ),
        ],
    );
    total_records += l2.len();

    // 3. P, "a\u{00A0}\u{200B}\u{2009}\r" -> "a\n" (4 records)
    let disjoint_3 =
        Attribution::Disjoint(SpanSet::new(vec![span(orig, 1, 3), span(orig, 6, 9)]).unwrap());
    let (l3, _) = assert_ledger_table(
        &prose_latin(),
        "a\u{00A0}\u{200B}\u{2009}\r",
        "a\n",
        &[
            (
                RuleId::CR_V1,
                RepairImpact::Spelling,
                9..10,
                "\n",
                Attribution::Exact(span(orig, 9, 10)),
                Some(1..2),
            ),
            (
                RuleId::PASTE_DEBRIS_V1,
                RepairImpact::Layout,
                3..6,
                "",
                Attribution::Exact(span(orig, 3, 6)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                1..6,
                "  ",
                disjoint_3.clone(),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                1..3,
                "",
                disjoint_3,
                None,
            ),
        ],
    );
    total_records += l3.len();

    // 4. L, "\r\u{200B} \ta\u{00A0}" -> "a" (5 records)
    let disjoint_4 =
        Attribution::Disjoint(SpanSet::new(vec![span(orig, 0, 1), span(orig, 4, 6)]).unwrap());
    let (l4, _) = assert_ledger_table(
        &label_latin(),
        "\r\u{200B} \ta\u{00A0}",
        "a",
        &[
            (
                RuleId::CR_V1,
                RepairImpact::Spelling,
                0..1,
                "\n",
                Attribution::Exact(span(orig, 0, 1)),
                None,
            ),
            (
                RuleId::PASTE_DEBRIS_V1,
                RepairImpact::Layout,
                1..4,
                "",
                Attribution::Exact(span(orig, 1, 4)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                4..6,
                " ",
                Attribution::Exact(span(orig, 7, 9)),
                None,
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                0..3,
                "",
                disjoint_4,
                None,
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                4..5,
                "",
                Attribution::Exact(span(orig, 7, 9)),
                None,
            ),
        ],
    );
    total_records += l4.len();

    // 5. P, "a\u{00A0}\r \u{202F}\r\n" -> "a\n\n" (6 records)
    let (l5, _) = assert_ledger_table(
        &prose_latin(),
        "a\u{00A0}\r \u{202F}\r\n",
        "a\n\n",
        &[
            (
                RuleId::CR_V1,
                RepairImpact::Spelling,
                3..4,
                "\n",
                Attribution::Exact(span(orig, 3, 4)),
                Some(1..2),
            ),
            (
                RuleId::CR_V1,
                RepairImpact::Spelling,
                8..10,
                "\n",
                Attribution::Exact(span(orig, 8, 10)),
                Some(2..3),
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                1..3,
                " ",
                Attribution::Exact(span(orig, 1, 3)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                5..8,
                " ",
                Attribution::Exact(span(orig, 5, 8)),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                1..2,
                "",
                Attribution::Exact(span(orig, 1, 3)),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                3..5,
                "",
                Attribution::Exact(span(orig, 4, 8)),
                None,
            ),
        ],
    );
    total_records += l5.len();

    // 6. -E space-variants -E outer-whitespace, "\u{00A0}\u{2009}" -> "" (2 records)
    let p6 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::SPACE_VARIANTS_V1, RuleId::OUTER_WHITESPACE_V1])
            .build()
            .unwrap(),
    )
    .unwrap();
    let (l6, _) = assert_ledger_table(
        &p6,
        "\u{00A0}\u{2009}",
        "",
        &[
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                0..5,
                "  ",
                Attribution::Exact(span(orig, 0, 5)),
                None,
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                RepairImpact::DiscardedWhitespace,
                0..2,
                "",
                Attribution::Exact(span(orig, 0, 5)),
                None,
            ),
        ],
    );
    total_records += l6.len();

    // 7. -E non-nfc, "q\u{0315}\u{0300}\u{0345}" -> "q\u{0300}\u{0315}\u{0345}" (1 record)
    let p7 = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::NON_NFC_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let (l7, map7) = assert_ledger_table(
        &p7,
        "q\u{0315}\u{0300}\u{0345}",
        "q\u{0300}\u{0315}\u{0345}",
        &[(
            RuleId::NON_NFC_V1,
            RepairImpact::Spelling,
            0..7,
            "q\u{0300}\u{0315}\u{0345}",
            Attribution::Exact(span(orig, 0, 7)),
            Some(0..7),
        )],
    );
    assert_eq!(
        map7.attribute_output_range(1, 3),
        Attribution::Covering(span(orig, 1, 5))
    );
    assert_eq!(
        map7.attribute_output_range(5, 7),
        Attribution::Exact(span(orig, 5, 7))
    );
    total_records += l7.len();

    // 8. P, "e\u{0301}e\u{0301}" -> "\u{00E9}\u{00E9}" (1 record)
    let (l8, map8) = assert_ledger_table(
        &prose_latin(),
        "e\u{0301}e\u{0301}",
        "\u{00E9}\u{00E9}",
        &[(
            RuleId::NON_NFC_V1,
            RepairImpact::Spelling,
            0..6,
            "\u{00E9}\u{00E9}",
            Attribution::Exact(span(orig, 0, 6)),
            Some(0..4),
        )],
    );
    assert_eq!(
        map8.attribute_output_range(0, 2),
        Attribution::Exact(span(orig, 0, 3))
    );
    assert_eq!(
        map8.attribute_output_range(2, 4),
        Attribution::Exact(span(orig, 3, 6))
    );
    total_records += l8.len();

    assert_eq!(total_records, 28);
}

#[test]
fn overlapping_nfc_common_prefix_surviving_spans_real_engine() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(&[RuleId::SPACE_VARIANTS_V1, RuleId::NON_NFC_V1])
            .build()
            .unwrap(),
    )
    .unwrap();
    let orig = SourceId::new(1);
    assert_ledger_table(
        &profile,
        "\u{00A0}\u{0315}\u{0300}",
        " \u{0300}\u{0315}",
        &[
            (
                RuleId::SPACE_VARIANTS_V1,
                RepairImpact::Layout,
                0..2,
                " ",
                Attribution::Exact(span(orig, 0, 2)),
                Some(0..1),
            ),
            (
                RuleId::NON_NFC_V1,
                RepairImpact::Spelling,
                0..5,
                " \u{0300}\u{0315}",
                Attribution::Exact(span(orig, 0, 6)),
                Some(0..5),
            ),
        ],
    );
}

#[test]
fn three_ingress_encodings_same_nfc_edit_distinct_attributions() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::NON_NFC_V1)
            .ingress(IngressConfig::strip_encoded_signature())
            .build()
            .unwrap(),
    )
    .unwrap();
    let resolved = profile.resolved_policy();

    // 1. UTF-8 bytes
    let (dec_u8, out_u8, led_u8, map_u8, sig_u8) =
        run_pass(&profile, Input::utf8_bytes(b"e\xCC\x81"), FULL);
    assert_eq!(dec_u8, "e\u{0301}");
    assert_eq!(out_u8, "\u{00E9}");
    assert_eq!(sig_u8, None);
    assert_eq!(map_u8.original_source().encoding(), SourceEncoding::Utf8);
    assert_eq!(map_u8.original_source().offset_unit(), OffsetUnit::Bytes);
    assert_eq!(led_u8.len(), 1);
    let rec_u8 = led_u8.records().first().unwrap();
    assert_eq!(rec_u8.pass_input_range(), 0..3);
    assert_eq!(rec_u8.replacement(), "\u{00E9}");
    assert_eq!(
        rec_u8.attribution(),
        &Attribution::Exact(span(map_u8.original_source().id(), 0, 3))
    );
    assert_eq!(
        rec_u8.final_span(),
        Some(span(map_u8.output_source().id(), 0, 2))
    );
    assert_eq!(led_u8.replay(&dec_u8, resolved), Ok(out_u8));

    // 2. Native UTF-16 code units
    let utf16_units = [0x0065u16, 0x0301u16];
    let (dec_u16, out_u16, led_u16, map_u16, sig_u16) =
        run_pass(&profile, Input::utf16_units(&utf16_units), FULL);
    assert_eq!(dec_u16, "e\u{0301}");
    assert_eq!(out_u16, "\u{00E9}");
    assert_eq!(sig_u16, None);
    assert_eq!(
        map_u16.original_source().encoding(),
        SourceEncoding::Utf16Native
    );
    assert_eq!(
        map_u16.original_source().offset_unit(),
        OffsetUnit::Utf16Units
    );
    assert_eq!(led_u16.len(), 1);
    let rec_u16 = led_u16.records().first().unwrap();
    assert_eq!(rec_u16.pass_input_range(), 0..3);
    assert_eq!(rec_u16.replacement(), "\u{00E9}");
    assert_eq!(
        rec_u16.attribution(),
        &Attribution::Exact(span(map_u16.original_source().id(), 0, 2))
    );
    assert_eq!(
        rec_u16.final_span(),
        Some(span(map_u16.output_source().id(), 0, 2))
    );
    assert_eq!(led_u16.replay(&dec_u16, resolved), Ok(out_u16));

    // 3. BOM-prefixed UTF-16LE bytes under BomMode::StripEncodedSignature
    let bom_utf16le = [0xFFu8, 0xFE, 0x65, 0x00, 0x01, 0x03];
    let (dec_le, out_le, led_le, map_le, sig_le) =
        run_pass(&profile, Input::utf16_le_bytes(&bom_utf16le), FULL);
    assert_eq!(dec_le, "e\u{0301}");
    assert_eq!(out_le, "\u{00E9}");
    assert_eq!(sig_le, Some(span(map_le.original_source().id(), 0, 2)));
    assert_eq!(map_le.original_source().encoding(), SourceEncoding::Utf16Le);
    assert_eq!(map_le.original_source().offset_unit(), OffsetUnit::Bytes);
    assert_eq!(led_le.len(), 1);
    let rec_le = led_le.records().first().unwrap();
    assert_eq!(rec_le.pass_input_range(), 0..3);
    assert_eq!(rec_le.replacement(), "\u{00E9}");
    assert_eq!(
        rec_le.attribution(),
        &Attribution::Exact(span(map_le.original_source().id(), 2, 6))
    );
    assert_eq!(
        rec_le.final_span(),
        Some(span(map_le.output_source().id(), 0, 2))
    );
    assert_eq!(led_le.replay(&dec_le, resolved), Ok(out_le));
}

#[test]
fn replay_rejects_all_invalid_ledgers() {
    let policy = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .repair(&[RuleId::CR_V1, RuleId::SPACE_VARIANTS_V1])
        .reject(RuleId::HYPHEN_VARIANTS_V1)
        .build()
        .unwrap();

    let rec = |rule: RuleId, range: Range<usize>, repl: &str| {
        RepairRecord::new(rule, range, repl, Attribution::Unavailable, None).unwrap()
    };

    // Non-repairable rule ID cannot construct a RepairRecord.
    assert!(
        RepairRecord::new(RuleId::EMOJI_V1, 0..1, "", Attribution::Unavailable, None).is_none()
    );

    // Empty ledger passes through decoded_x unchanged.
    assert_eq!(
        RepairLedger::default().replay("abc", &policy),
        Ok("abc".to_owned())
    );

    // UnknownRule via RawReplayRecord
    let err = RepairLedger::replay_raw(
        &[RawReplayRecord::new("unknown-rule@1", 0..1, "")],
        "a",
        &policy,
    )
    .unwrap_err();
    assert_eq!(err, ReplayError::UnknownRule("unknown-rule@1".to_owned()));
    assert!(!err.to_string().is_empty());

    // UnselectedRule: repairable rule not in policy
    let unselected = RepairLedger::from_records(vec![rec(RuleId::PASTE_DEBRIS_V1, 0..3, "")]);
    assert_eq!(
        unselected.replay("\u{200B}", &policy),
        Err(ReplayError::UnselectedRule(RuleId::PASTE_DEBRIS_V1))
    );

    // UnselectedRule: rule selected as Reject rather than Repair
    let rejected_rule =
        RepairLedger::from_records(vec![rec(RuleId::HYPHEN_VARIANTS_V1, 0..3, "-")]);
    assert_eq!(
        rejected_rule.replay("\u{2010}", &policy),
        Err(ReplayError::UnselectedRule(RuleId::HYPHEN_VARIANTS_V1))
    );

    // UnselectedRule: non-repairable rule via RawReplayRecord
    let raw_non_repair =
        RepairLedger::replay_raw(&[RawReplayRecord::new("emoji@1", 0..4, "")], "😀", &policy);
    assert_eq!(
        raw_non_repair,
        Err(ReplayError::UnselectedRule(RuleId::EMOJI_V1))
    );

    // MisorderedOrSplitGroup: lower-priority rule before higher-priority rule
    let misordered = RepairLedger::from_records(vec![
        rec(RuleId::SPACE_VARIANTS_V1, 0..2, " "),
        rec(RuleId::CR_V1, 1..2, "\n"),
    ]);
    assert_eq!(
        misordered.replay("\u{00A0}\r", &policy),
        Err(ReplayError::MisorderedOrSplitGroup(RuleId::CR_V1))
    );

    // MisorderedOrSplitGroup: split group (cr@1, space-variants@1, cr@1)
    let split_group = RepairLedger::from_records(vec![
        rec(RuleId::CR_V1, 0..1, "\n"),
        rec(RuleId::SPACE_VARIANTS_V1, 1..3, " "),
        rec(RuleId::CR_V1, 2..3, "\n"),
    ]);
    assert_eq!(
        split_group.replay("\r\u{00A0}\r", &policy),
        Err(ReplayError::MisorderedOrSplitGroup(RuleId::CR_V1))
    );

    // UncoalescedAdjacentRecords: two adjacent CR edits not coalesced
    let uncoalesced = RepairLedger::from_records(vec![
        rec(RuleId::CR_V1, 0..1, "\n"),
        rec(RuleId::CR_V1, 1..2, "\n"),
    ]);
    assert_eq!(
        uncoalesced.replay("\r\r", &policy),
        Err(ReplayError::UncoalescedAdjacentRecords(RuleId::CR_V1))
    );

    // OutOfOrderOrOverlappingRange: descending
    let descending = RepairLedger::from_records(vec![
        rec(RuleId::CR_V1, 2..3, "\n"),
        rec(RuleId::CR_V1, 0..1, "\n"),
    ]);
    assert_eq!(
        descending.replay("\ra\r", &policy),
        Err(ReplayError::OutOfOrderOrOverlappingRange(RuleId::CR_V1))
    );

    // OutOfOrderOrOverlappingRange: overlapping
    let overlapping = RepairLedger::from_records(vec![
        rec(RuleId::CR_V1, 0..2, "\n"),
        rec(RuleId::CR_V1, 1..3, "\n"),
    ]);
    assert_eq!(
        overlapping.replay("\r\r\r", &policy),
        Err(ReplayError::OutOfOrderOrOverlappingRange(RuleId::CR_V1))
    );

    // OutOfBoundsOrEmptyRange: empty
    let empty_range = RepairLedger::from_records(vec![rec(RuleId::CR_V1, 1..1, "\n")]);
    assert_eq!(
        empty_range.replay("abc", &policy),
        Err(ReplayError::OutOfBoundsOrEmptyRange)
    );

    // OutOfBoundsOrEmptyRange: reversed
    let reversed_range =
        RepairLedger::from_records(vec![rec(RuleId::CR_V1, Range { start: 2, end: 1 }, "\n")]);
    assert_eq!(
        reversed_range.replay("abc", &policy),
        Err(ReplayError::OutOfBoundsOrEmptyRange)
    );

    // OutOfBoundsOrEmptyRange: out of bounds
    let oob_range = RepairLedger::from_records(vec![rec(RuleId::CR_V1, 0..10, "\n")]);
    assert_eq!(
        oob_range.replay("abc", &policy),
        Err(ReplayError::OutOfBoundsOrEmptyRange)
    );

    // SplitsUtf8Scalar: mid-scalar start and mid-scalar end
    let split_start = RepairLedger::from_records(vec![rec(RuleId::CR_V1, 1..2, "\n")]);
    assert_eq!(
        split_start.replay("é", &policy),
        Err(ReplayError::SplitsUtf8Scalar)
    );
    let split_end = RepairLedger::from_records(vec![rec(RuleId::CR_V1, 0..1, "\n")]);
    assert_eq!(
        split_end.replay("é", &policy),
        Err(ReplayError::SplitsUtf8Scalar)
    );

    // Ensure every variant implements Error cleanly.
    let err_ref: &dyn std::error::Error = &ReplayError::AllocationFailed;
    assert!(!err_ref.to_string().is_empty());
}

#[test]
fn coalescing_extremes_ten_thousand_cr_and_separated_a_cr() {
    let profile = Profile::from_resolved_policy(
        PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::CR_V1)
            .build()
            .unwrap(),
    )
    .unwrap();
    let resolved = profile.resolved_policy();

    // 10,000 adjacent \r -> 1 coalesced record
    let adjacent_in = "\r".repeat(10_000);
    let expected_adjacent_out = "\n".repeat(10_000);
    let (dec1, out1, led1, map1, _) = run_pass(&profile, adjacent_in.as_str(), FULL);
    assert_eq!(out1, expected_adjacent_out);
    assert_eq!(led1.len(), 1);
    let r1 = led1.records().first().unwrap();
    assert_eq!(r1.rule(), RuleId::CR_V1);
    assert_eq!(r1.impact(), RepairImpact::Spelling);
    assert_eq!(r1.pass_input_range(), 0..10_000);
    assert_eq!(r1.replacement(), expected_adjacent_out);
    assert_eq!(
        r1.attribution(),
        &Attribution::Exact(span(map1.original_source().id(), 0, 10_000))
    );
    assert_eq!(
        r1.final_span(),
        Some(span(map1.output_source().id(), 0, 10_000))
    );
    assert_eq!(led1.replay(&dec1, resolved), Ok(out1));

    // 100 separated "a\r" -> 100 coalesced records
    let separated_in = "a\r".repeat(100);
    let expected_separated_out = "a\n".repeat(100);
    let (dec2, out2, led2, map2, _) = run_pass(&profile, separated_in.as_str(), FULL);
    assert_eq!(out2, expected_separated_out);
    assert_eq!(led2.len(), 100);
    for (idx, rec) in led2.records().iter().enumerate() {
        let pos = idx * 2 + 1;
        assert_eq!(rec.rule(), RuleId::CR_V1);
        assert_eq!(rec.pass_input_range(), pos..pos + 1);
        assert_eq!(rec.replacement(), "\n");
        assert_eq!(
            rec.attribution(),
            &Attribution::Exact(span(
                map2.original_source().id(),
                pos as Offset,
                (pos + 1) as Offset
            ))
        );
        assert_eq!(
            rec.final_span(),
            Some(span(
                map2.output_source().id(),
                pos as Offset,
                (pos + 1) as Offset
            ))
        );
    }
    assert_eq!(led2.replay(&dec2, resolved), Ok(out2));
}

#[test]
fn ledger_exhaustion_never_returns_pass() {
    let profile = Profile::from_field(
        FieldId::PROSE_V1,
        Repertoire::packs(PackSet::new([PackId::LATIN_V1]).unwrap()),
        Limits::empty(),
        IngressConfig::default(),
    )
    .unwrap();
    let input = "a\u{00A0}\u{200B}\u{2009}\r";

    // Sweep work budgets from 0 upwards and ensure every non-Pass fails closed.
    let mut saw_incomplete = false;
    let mut saw_pass = false;
    let opts = ReportOptions::new().edit_map(true);
    for work in 0..500 {
        let budget = Budget::new()
            .with_input_bytes(1024)
            .with_work(work)
            .with_output_bytes(1024);
        match profile
            .evaluate_with_options(input, budget, &opts)
            .into_outcome()
        {
            Outcome::Incomplete(Exhaustion::Work) => {
                saw_incomplete = true;
            }
            Outcome::Pass(acc) => {
                saw_pass = true;
                assert_eq!(acc.as_str(), "a\n");
                assert_eq!(
                    acc.ledger().replay(input, profile.resolved_policy()),
                    Ok("a\n".to_owned())
                );
                break;
            }
            other => panic!("unexpected outcome at work={work}: {other:?}"),
        }
    }
    assert!(saw_incomplete && saw_pass);
}

fn assert_ledger_matches_edit_map(ledger: &RepairLedger, edit_map: &EditMap) {
    let coalesced = edit_map.compute_surviving_spans();
    assert_eq!(ledger.len(), coalesced.len());
    for (rec, coal) in ledger.records().iter().zip(coalesced.iter()) {
        assert_eq!(rec.rule(), coal.rule());
        assert_eq!(
            rec.pass_input_range(),
            usize::try_from(coal.pass_input().start).unwrap()
                ..usize::try_from(coal.pass_input().end).unwrap()
        );
        assert_eq!(rec.attribution(), coal.attribution());
        assert_eq!(rec.final_span(), coal.surviving());
    }
}

#[test]
fn slice_c_heavy_repair_stress_replay_and_edit_map_parity() {
    let prose = Profile::field("prose@1", PackSet::new([PackId::LATIN_V1]).unwrap()).unwrap();
    let resolved = prose.resolved_policy();
    let opts_with_map = ReportOptions::new().edit_map(true);

    // 1. 1,000 alternating "a\r" repairs (2 KB) pass under default Budget::for_max_input(2_000).
    let sep_1k = "a\r".repeat(1_000);
    let mut exec_1k = Execution::new(Budget::for_max_input(2_000));
    let mut ws_1k = Workspace::new();
    let h_1k = exec_1k.register_source(Input::str(&sep_1k)).unwrap();
    let ev_1k = prose
        .evaluate_into(h_1k, &mut exec_1k, &mut ws_1k, &opts_with_map)
        .unwrap();
    let acc_1k = ev_1k.accepted().unwrap();
    assert_eq!(acc_1k.as_str(), "a\n".repeat(1_000));
    assert_eq!(acc_1k.ledger().len(), 1_000);
    assert_eq!(
        acc_1k.ledger().replay(&sep_1k, resolved),
        Ok(acc_1k.as_str().to_owned())
    );
    assert_ledger_matches_edit_map(acc_1k.ledger(), acc_1k.edit_map().unwrap());

    // 2. 20 KB separated ("a\r" * 10_000) via Execution::evaluate_into with Workspace & EditMap.
    let sep_20k = "a\r".repeat(10_000);
    let mut exec_20k = Execution::new(
        Budget::for_max_input(20_000)
            .with_working_storage_bytes(8 * 1024 * 1024)
            .with_optional_storage_bytes(8 * 1024 * 1024),
    );
    let mut ws_20k = Workspace::new();
    let h_20k = exec_20k.register_source(Input::str(&sep_20k)).unwrap();
    let h_20k_id = h_20k.id();
    let ev_20k = prose
        .evaluate_into(h_20k, &mut exec_20k, &mut ws_20k, &opts_with_map)
        .unwrap();
    let acc_20k = ev_20k.accepted().unwrap();
    assert_eq!(acc_20k.as_str(), "a\n".repeat(10_000));
    assert_eq!(acc_20k.ledger().len(), 10_000);
    assert_eq!(
        acc_20k.ledger().replay(&sep_20k, resolved),
        Ok(acc_20k.as_str().to_owned())
    );
    let map_20k = acc_20k.edit_map().unwrap();
    assert_ledger_matches_edit_map(acc_20k.ledger(), map_20k);
    let out_id_20k = acc_20k.source_id().unwrap();
    drop(ev_20k);
    // Verify multi-step Execution provenance back to original root.
    let attr_sample = exec_20k
        .attribute_to_original(out_id_20k, Span::new(out_id_20k, 19_998, 20_000).unwrap())
        .unwrap();
    assert_eq!(
        attr_sample,
        Attribution::Exact(Span::new(h_20k_id, 19_998, 20_000).unwrap())
    );

    // 3. 10 KB adjacent ("\r" * 10_000) coalesces to 1 record with Box<str> replacement.
    let adj_10k = "\r".repeat(10_000);
    let mut exec_adj = Execution::new(
        Budget::for_max_input(10_000)
            .with_working_storage_bytes(8 * 1024 * 1024)
            .with_optional_storage_bytes(8 * 1024 * 1024),
    );
    let mut ws_adj = Workspace::new();
    let h_adj = exec_adj.register_source(Input::str(&adj_10k)).unwrap();
    let ev_adj = prose
        .evaluate_into(h_adj, &mut exec_adj, &mut ws_adj, &opts_with_map)
        .unwrap();
    let acc_adj = ev_adj.accepted().unwrap();
    assert_eq!(acc_adj.as_str(), "\n".repeat(10_000));
    assert_eq!(acc_adj.ledger().len(), 1);
    assert_ledger_matches_edit_map(acc_adj.ledger(), acc_adj.edit_map().unwrap());
    assert_eq!(
        acc_adj.ledger().replay(&adj_10k, resolved),
        Ok(acc_adj.as_str().to_owned())
    );

    // 4. Multi-pass prelim_repairs + repair_nfc stress (deletions, spaces, CR, NFC, disjoint).
    let multi_in = "cafe\u{0301}\u{00A0}\u{200B}\u{2009}B\r\n".repeat(300)
        + &"a\u{00A0}\u{200B}\u{2009}\re\u{0301}".repeat(200);
    let multi_len = u64::try_from(multi_in.len()).unwrap();
    let mut exec_m = Execution::new(
        Budget::for_max_input(multi_len)
            .with_working_storage_bytes(8 * 1024 * 1024)
            .with_optional_storage_bytes(8 * 1024 * 1024),
    );
    let mut ws_m = Workspace::new();
    let h_m = exec_m.register_source(Input::str(&multi_in)).unwrap();
    let h_m_id = h_m.id();
    let ev_m = prose
        .evaluate_into(h_m, &mut exec_m, &mut ws_m, &opts_with_map)
        .unwrap();
    let acc_m = ev_m.accepted().unwrap();
    assert_eq!(
        acc_m.ledger().replay(&multi_in, resolved),
        Ok(acc_m.as_str().to_owned())
    );
    let map_m = acc_m.edit_map().unwrap();
    assert_ledger_matches_edit_map(acc_m.ledger(), map_m);
    assert!(acc_m.ledger().records().iter().any(|r| {
        matches!(r.attribution(), Attribution::Disjoint(_)) && r.final_span().is_none()
    }));
    // Forward projection sanity across PassReplacements + EditMap.
    let mut meter = text_policy::WorkBudget::new(100_000);
    assert!(matches!(
        map_m.project_span(Span::new(h_m_id, 0, 6).unwrap(), &mut meter),
        Ok(text_policy::ProjectedSpan::Exact(_))
    ));

    // 5. Refusal path with ProvenanceReplayEntries pre-NFC candidate reconstruction.
    let refuse_profile = PolicyBuilder::new()
        .repertoire(Repertoire::packs(PackSet::new([PackId::LATIN_V1]).unwrap()))
        .repair(&[
            RuleId::CR_V1,
            RuleId::PASTE_DEBRIS_V1,
            RuleId::SPACE_VARIANTS_V1,
            RuleId::HYPHEN_VARIANTS_V1,
            RuleId::LINE_END_WHITESPACE_V1,
            RuleId::NON_NFC_V1,
        ])
        .max_limit(text_policy::Unit::Graphemes, 10)
        .compile()
        .unwrap();
    let refuse_in = "cafe\u{0301}\u{00A0}B\r\n".repeat(100);
    let refuse_opts = ReportOptions::new().counts(true).refused_candidate(true);
    let ev_ref = refuse_profile.evaluate_with_options(
        refuse_in.as_str(),
        Budget::for_max_input(u64::try_from(refuse_in.len()).unwrap()),
        &refuse_opts,
    );
    let Outcome::Refuse(refused) = ev_ref.outcome() else {
        panic!("expected Refuse, got {:?}", ev_ref.outcome());
    };
    assert!(refused.diagnostic_candidate().is_some());
    assert!(ev_ref.report().input_counts().is_some());
    assert!(ev_ref.report().candidate_counts().is_some());
    assert!(ev_ref.report().output_counts().is_some());
}

#[test]
fn slice_c_storage_monotonicity_and_zero_leak_multipass_sweep() {
    let prose = Profile::field("prose@1", PackSet::new([PackId::LATIN_V1]).unwrap()).unwrap();
    let payloads = ["a\r".repeat(200), "a\u{00A0}\u{200B}e\u{0301}\r".repeat(60)];

    for payload in &payloads {
        let len = u64::try_from(payload.len()).unwrap();
        let probe_budget = Budget::for_max_input(len).with_working_storage_bytes(4 * 1024 * 1024);
        let mut probe_exec = Execution::new(probe_budget);
        let mut probe_ws = Workspace::new();
        let h_probe = probe_exec.register_source(Input::str(payload)).unwrap();
        let ev_probe = prose
            .evaluate_into(
                h_probe,
                &mut probe_exec,
                &mut probe_ws,
                &ReportOptions::new(),
            )
            .unwrap();
        let expected_acc = ev_probe.accepted().unwrap().as_str().to_owned();
        let expected_ledger = ev_probe.ledger().clone();
        drop(ev_probe);
        let peak = probe_exec.usage().peak_working_storage_bytes();

        let mut saw_incomplete = false;
        let mut saw_pass = false;
        for cap in (0..=peak + 64).step_by(16) {
            let budget = probe_budget.with_working_storage_bytes(cap);
            let mut exec = Execution::new(budget);
            let Ok(h) = exec.register_source(Input::str(payload)) else {
                continue;
            };
            let baseline = exec.usage().live_working_storage_bytes();
            let mut ws = Workspace::new();
            let ev = prose
                .evaluate_into(h, &mut exec, &mut ws, &ReportOptions::new())
                .unwrap();
            match ev.outcome() {
                Outcome::Incomplete(Exhaustion::WorkingStorage) => {
                    assert!(!saw_pass, "regressed from Pass to Incomplete at cap={cap}");
                    drop(ev);
                    ws.reset();
                    ws.release_storage();
                    assert_eq!(exec.usage().live_working_storage_bytes(), baseline);
                    saw_incomplete = true;
                }
                Outcome::Pass(acc) => {
                    assert_eq!(acc.as_str(), expected_acc);
                    assert_eq!(acc.ledger(), &expected_ledger);
                    assert!(exec.usage().peak_working_storage_bytes() <= cap);
                    saw_pass = true;
                }
                other => panic!("unexpected outcome at cap={cap}: {other:?}"),
            }
        }
        assert!(saw_incomplete && saw_pass);
    }
}

#[test]
fn slice_c_repair_record_compact_layout_and_overflow_edges() {
    let attr = Attribution::Exact(span(SourceId::new(1), 0, 2));

    // Inline boundary (20 bytes) vs Owned (21 bytes) + static forms.
    let inline_20 = "é".repeat(10);
    assert_eq!(inline_20.len(), 20);
    let owned_21 = "a".repeat(21);
    for repl in ["", "\n", " ", "-", inline_20.as_str(), owned_21.as_str()] {
        let r = RepairRecord::new(
            RuleId::NON_NFC_V1,
            1..4,
            repl,
            attr.clone(),
            Some(span(SourceId::new(3), 1, 1 + repl.len() as Offset)),
        )
        .unwrap();
        assert_eq!(r.rule(), RuleId::NON_NFC_V1);
        assert_eq!(r.impact(), RepairImpact::Spelling);
        assert_eq!(r.pass_input_range(), 1..4);
        assert_eq!(r.replacement(), repl);
        assert_eq!(r.attribution(), &attr);
        assert_eq!(
            r.final_span(),
            Some(span(SourceId::new(3), 1, 1 + repl.len() as Offset))
        );
        assert_eq!(r.clone(), r);
        assert!(!format!("{r:?}").is_empty());
        let raw = RawReplayRecord::from(&r);
        assert_eq!(raw.replacement(), repl);
    }

    // Reversed range & non-default SourceId(0) / SourceId(u64::MAX) / large u64 span overflow.
    let rev = RepairRecord::new(
        RuleId::CR_V1,
        Range { start: 10, end: 5 },
        "\n",
        Attribution::Unavailable,
        Some(span(SourceId::new(0), 2, 4)),
    )
    .unwrap();
    assert_eq!(rev.pass_input_range(), Range { start: 10, end: 5 });
    assert_eq!(rev.final_span(), Some(span(SourceId::new(0), 2, 4)));

    let big_src = RepairRecord::new(
        RuleId::PASTE_DEBRIS_V1,
        0..3,
        "",
        Attribution::Unavailable,
        Some(span(SourceId::new(u64::MAX), u64::MAX - 5, u64::MAX)),
    )
    .unwrap();
    assert_eq!(
        big_src.final_span(),
        Some(span(SourceId::new(u64::MAX), u64::MAX - 5, u64::MAX))
    );

    #[cfg(target_pointer_width = "64")]
    {
        let huge_start = usize::try_from(u64::from(u32::MAX) + 10).unwrap();
        let huge_end = huge_start + 5;
        let big_range = RepairRecord::new(
            RuleId::SPACE_VARIANTS_V1,
            huge_start..huge_end,
            " ",
            Attribution::Unavailable,
            None,
        )
        .unwrap();
        assert_eq!(big_range.pass_input_range(), huge_start..huge_end);
        assert_eq!(big_range.final_span(), None);
    }
}
