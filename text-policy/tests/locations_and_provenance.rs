//! Tests for locations, source metadata, backward attribution, surviving marks, and forward projection.
#![allow(clippy::panic, clippy::unwrap_used)]

use std::collections::HashSet;
use std::ops::Range;

use bounded_unicode::Accounting;
use text_policy::{
    Affinity, Anchor, Attribution, EditBlock, EditMap, EditPass, IngressMap, Offset, OffsetUnit,
    ProjectedSpan, RuleId, SourceEncoding, SourceId, SourceInfo, SourceStage, Span, SpanSet,
};

#[derive(Debug)]
struct BudgetAccounting {
    remaining: usize,
    charged: usize,
    reads: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct BudgetExhausted;

impl BudgetAccounting {
    fn new(limit: usize) -> Self {
        Self {
            remaining: limit,
            charged: 0,
            reads: 0,
        }
    }
}

impl Accounting for BudgetAccounting {
    type Error = BudgetExhausted;

    fn charge(&mut self, steps: usize) -> Result<(), Self::Error> {
        self.remaining = self.remaining.checked_sub(steps).ok_or(BudgetExhausted)?;
        self.charged += steps;
        Ok(())
    }

    fn record_reads(&mut self, units: usize) {
        self.reads += units;
    }

    fn next_char_index(
        &mut self,
        chars: &mut std::str::CharIndices<'_>,
    ) -> Result<Option<(usize, char)>, Self::Error> {
        if chars.as_str().is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        let next = chars.next();
        self.record_reads(next.map_or(0, |(_, c)| c.len_utf8()));
        Ok(next)
    }

    fn next_entry<'a, T>(
        &mut self,
        entries: &mut std::slice::Iter<'a, T>,
    ) -> Result<Option<&'a T>, Self::Error> {
        if entries.as_slice().is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        let next = entries.next();
        self.record_reads(usize::from(next.is_some()));
        Ok(next)
    }
}

const SRC_ORIG: SourceId = SourceId::new(1);
const SRC_DEC: SourceId = SourceId::new(2);
const SRC_OUT: SourceId = SourceId::new(3);

fn utf8_sources() -> (SourceInfo, SourceInfo, SourceInfo) {
    (
        SourceInfo::new(
            SRC_ORIG,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::Original,
        ),
        SourceInfo::new(
            SRC_DEC,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::Decoded,
        ),
        SourceInfo::new(
            SRC_OUT,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::Output,
        ),
    )
}

type PassSpec<'a> = (RuleId, Vec<(Range<usize>, &'a str)>);
type ExpectedRecord = (RuleId, Range<Offset>, Attribution, Option<Range<Offset>>);

fn build_map(text: &str, passes: &[PassSpec<'_>]) -> (EditMap, String) {
    let (orig, dec, out) = utf8_sources();
    let mut map = EditMap::new(orig, dec, out, text.len() as Offset).unwrap();
    let mut current = text.to_owned();
    for (rule, edits) in passes {
        let (pass, next) = EditPass::from_replacements(*rule, &current, edits).unwrap();
        assert!(map.push_pass(pass));
        current = next;
    }
    (map, current)
}

fn span(source: SourceId, start: Offset, end: Offset) -> Span {
    Span::new(source, start, end).unwrap()
}

fn assert_record_table(map: &EditMap, expected: &[ExpectedRecord]) {
    let records = map.compute_surviving_spans();
    assert_eq!(records.len(), expected.len());
    for (rec, (rule, pass_in, attr, surviving)) in records.iter().zip(expected) {
        assert_eq!(rec.rule(), *rule);
        assert_eq!(rec.pass_input(), *pass_in);
        assert_eq!(rec.attribution(), attr);
        assert_eq!(
            rec.surviving(),
            surviving.as_ref().map(|r| span(SRC_OUT, r.start, r.end))
        );
    }
}

#[test]
fn location_type_invariants() {
    let s0 = SourceId::new(10);
    let s1 = SourceId::new(20);
    assert_eq!(s0.raw(), 10);
    assert!(s0 < s1);
    let mut ids = HashSet::new();
    ids.insert(s0);
    ids.insert(s1);
    assert_eq!(ids.len(), 2);

    let info = SourceInfo::new(
        s0,
        SourceEncoding::Utf16Le,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    assert_eq!(info.id(), s0);
    assert_eq!(info.encoding(), SourceEncoding::Utf16Le);
    assert_eq!(info.offset_unit(), OffsetUnit::Bytes);
    assert_eq!(info.stage(), SourceStage::Original);

    assert!(Span::new(s0, 5, 4).is_none());
    let empty = Span::new(s0, 3, 3).unwrap();
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert_eq!(empty.as_usize_range(), Some(3..3));

    let sp = Span::new(s0, 2, 7).unwrap();
    assert!(!sp.is_empty());
    assert_eq!(sp.len(), 5);
    assert_eq!(sp.as_usize_range(), Some(2..7));

    // SpanSet invariants: non-empty, uniform source, sorted, strictly disjoint & non-adjacent.
    assert!(SpanSet::new(vec![]).is_none());
    assert!(SpanSet::new(vec![span(s0, 0, 2), span(s1, 3, 5)]).is_none());
    assert!(SpanSet::new(vec![span(s0, 3, 5), span(s0, 0, 2)]).is_none());
    assert!(SpanSet::new(vec![span(s0, 0, 3), span(s0, 2, 5)]).is_none());
    assert!(SpanSet::new(vec![span(s0, 0, 2), span(s0, 2, 5)]).is_none());

    let set = SpanSet::new(vec![span(s0, 0, 2), span(s0, 4, 7)]).unwrap();
    assert_eq!(set.source(), s0);
    assert_eq!(set.spans().len(), 2);
    assert_eq!(set.covering_span(), span(s0, 0, 7));

    let anchor = Anchor::new(s0, 4, Affinity::Right);
    assert_eq!(anchor.source(), s0);
    assert_eq!(anchor.offset(), 4);
    assert_eq!(anchor.affinity(), Affinity::Right);
}

#[test]
fn worked_ledger_1_prose_zwsp_cr_space_lf() {
    let (map, out) = build_map(
        "a\u{200B}\r \n",
        &[
            (RuleId::CR_V1, vec![(4..5, "\n")]),
            (RuleId::PASTE_DEBRIS_V1, vec![(1..4, "")]),
            (RuleId::LINE_END_WHITESPACE_V1, vec![(2..3, "")]),
        ],
    );
    assert_eq!(out, "a\n\n");
    assert_record_table(
        &map,
        &[
            (
                RuleId::CR_V1,
                4..5,
                Attribution::Exact(span(SRC_ORIG, 4, 5)),
                Some(1..2),
            ),
            (
                RuleId::PASTE_DEBRIS_V1,
                1..4,
                Attribution::Exact(span(SRC_ORIG, 1, 4)),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                2..3,
                Attribution::Exact(span(SRC_ORIG, 5, 6)),
                None,
            ),
        ],
    );
}

#[test]
fn worked_ledger_2_label_tab_nbsp_hyphen_nfd_space_crlf() {
    let (map, out) = build_map(
        "\t\u{00A0}a\u{2010}e\u{0301} \r\n",
        &[
            (RuleId::CR_V1, vec![(11..13, "\n")]),
            (RuleId::SPACE_VARIANTS_V1, vec![(1..3, " ")]),
            (RuleId::HYPHEN_VARIANTS_V1, vec![(3..6, "-")]),
            (RuleId::OUTER_WHITESPACE_V1, vec![(0..2, ""), (7..9, "")]),
            (RuleId::NON_NFC_V1, vec![(2..5, "\u{00E9}")]),
        ],
    );
    assert_eq!(out, "a-\u{00E9}");
    assert_record_table(
        &map,
        &[
            (
                RuleId::CR_V1,
                11..13,
                Attribution::Exact(span(SRC_ORIG, 11, 13)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                1..3,
                Attribution::Exact(span(SRC_ORIG, 1, 3)),
                None,
            ),
            (
                RuleId::HYPHEN_VARIANTS_V1,
                3..6,
                Attribution::Exact(span(SRC_ORIG, 4, 7)),
                Some(1..2),
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                0..2,
                Attribution::Exact(span(SRC_ORIG, 0, 3)),
                None,
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                7..9,
                Attribution::Exact(span(SRC_ORIG, 10, 13)),
                None,
            ),
            (
                RuleId::NON_NFC_V1,
                2..5,
                Attribution::Exact(span(SRC_ORIG, 7, 10)),
                Some(2..4),
            ),
        ],
    );
}

#[test]
fn worked_ledger_3_prose_nbsp_zwsp_thinsp_cr() {
    let (map, out) = build_map(
        "a\u{00A0}\u{200B}\u{2009}\r",
        &[
            (RuleId::CR_V1, vec![(9..10, "\n")]),
            (RuleId::PASTE_DEBRIS_V1, vec![(3..6, "")]),
            (RuleId::SPACE_VARIANTS_V1, vec![(1..3, " "), (3..6, " ")]),
            (RuleId::LINE_END_WHITESPACE_V1, vec![(1..3, "")]),
        ],
    );
    assert_eq!(out, "a\n");
    let disjoint = Attribution::Disjoint(
        SpanSet::new(vec![span(SRC_ORIG, 1, 3), span(SRC_ORIG, 6, 9)]).unwrap(),
    );
    assert_record_table(
        &map,
        &[
            (
                RuleId::CR_V1,
                9..10,
                Attribution::Exact(span(SRC_ORIG, 9, 10)),
                Some(1..2),
            ),
            (
                RuleId::PASTE_DEBRIS_V1,
                3..6,
                Attribution::Exact(span(SRC_ORIG, 3, 6)),
                None,
            ),
            (RuleId::SPACE_VARIANTS_V1, 1..6, disjoint.clone(), None),
            (RuleId::LINE_END_WHITESPACE_V1, 1..3, disjoint, None),
        ],
    );
}

#[test]
fn worked_ledger_4_label_cr_zwsp_sp_tab_a_nbsp() {
    let (map, out) = build_map(
        "\r\u{200B} \ta\u{00A0}",
        &[
            (RuleId::CR_V1, vec![(0..1, "\n")]),
            (RuleId::PASTE_DEBRIS_V1, vec![(1..4, "")]),
            (RuleId::SPACE_VARIANTS_V1, vec![(4..6, " ")]),
            (RuleId::OUTER_WHITESPACE_V1, vec![(0..3, ""), (4..5, "")]),
        ],
    );
    assert_eq!(out, "a");
    let leading_disjoint = Attribution::Disjoint(
        SpanSet::new(vec![span(SRC_ORIG, 0, 1), span(SRC_ORIG, 4, 6)]).unwrap(),
    );
    assert_record_table(
        &map,
        &[
            (
                RuleId::CR_V1,
                0..1,
                Attribution::Exact(span(SRC_ORIG, 0, 1)),
                None,
            ),
            (
                RuleId::PASTE_DEBRIS_V1,
                1..4,
                Attribution::Exact(span(SRC_ORIG, 1, 4)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                4..6,
                Attribution::Exact(span(SRC_ORIG, 7, 9)),
                None,
            ),
            (RuleId::OUTER_WHITESPACE_V1, 0..3, leading_disjoint, None),
            (
                RuleId::OUTER_WHITESPACE_V1,
                4..5,
                Attribution::Exact(span(SRC_ORIG, 7, 9)),
                None,
            ),
        ],
    );
}

#[test]
fn worked_ledger_5_prose_two_lines_nbsp_narrownbsp() {
    let (map, out) = build_map(
        "a\u{00A0}\r \u{202F}\r\n",
        &[
            (RuleId::CR_V1, vec![(3..4, "\n"), (8..10, "\n")]),
            (RuleId::SPACE_VARIANTS_V1, vec![(1..3, " "), (5..8, " ")]),
            (RuleId::LINE_END_WHITESPACE_V1, vec![(1..2, ""), (3..5, "")]),
        ],
    );
    assert_eq!(out, "a\n\n");
    assert_record_table(
        &map,
        &[
            (
                RuleId::CR_V1,
                3..4,
                Attribution::Exact(span(SRC_ORIG, 3, 4)),
                Some(1..2),
            ),
            (
                RuleId::CR_V1,
                8..10,
                Attribution::Exact(span(SRC_ORIG, 8, 10)),
                Some(2..3),
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                1..3,
                Attribution::Exact(span(SRC_ORIG, 1, 3)),
                None,
            ),
            (
                RuleId::SPACE_VARIANTS_V1,
                5..8,
                Attribution::Exact(span(SRC_ORIG, 5, 8)),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                1..2,
                Attribution::Exact(span(SRC_ORIG, 1, 3)),
                None,
            ),
            (
                RuleId::LINE_END_WHITESPACE_V1,
                3..5,
                Attribution::Exact(span(SRC_ORIG, 4, 8)),
                None,
            ),
        ],
    );
}

#[test]
fn worked_ledger_6_space_variants_and_outer_all_ws() {
    let (map, out) = build_map(
        "\u{00A0}\u{2009}",
        &[
            (RuleId::SPACE_VARIANTS_V1, vec![(0..2, " "), (2..5, " ")]),
            (RuleId::OUTER_WHITESPACE_V1, vec![(0..2, "")]),
        ],
    );
    assert_eq!(out, "");
    assert_record_table(
        &map,
        &[
            (
                RuleId::SPACE_VARIANTS_V1,
                0..5,
                Attribution::Exact(span(SRC_ORIG, 0, 5)),
                None,
            ),
            (
                RuleId::OUTER_WHITESPACE_V1,
                0..2,
                Attribution::Exact(span(SRC_ORIG, 0, 5)),
                None,
            ),
        ],
    );
}

#[test]
fn worked_ledger_7_nfc_reorder_common_edges_and_partial_covering() {
    let (map, out) = build_map(
        "q\u{0315}\u{0300}\u{0345}",
        &[(
            RuleId::NON_NFC_V1,
            vec![(0..7, "q\u{0300}\u{0315}\u{0345}")],
        )],
    );
    assert_eq!(out, "q\u{0300}\u{0315}\u{0345}");
    assert_record_table(
        &map,
        &[(
            RuleId::NON_NFC_V1,
            0..7,
            Attribution::Exact(span(SRC_ORIG, 0, 7)),
            Some(0..7),
        )],
    );

    // Querying strictly inside the changed interior block [1, 5) gives Covering([1, 5)).
    assert_eq!(
        map.attribute_output_range(1, 3),
        Attribution::Covering(span(SRC_ORIG, 1, 5))
    );
    // Querying the common suffix [5, 7) maps exactly.
    assert_eq!(
        map.attribute_output_range(5, 7),
        Attribution::Exact(span(SRC_ORIG, 5, 7))
    );
    // Querying the common prefix [0, 1) maps exactly.
    assert_eq!(
        map.attribute_output_range(0, 1),
        Attribution::Exact(span(SRC_ORIG, 0, 1))
    );
    // Querying the full changed interior block [1, 5) maps exactly.
    assert_eq!(
        map.attribute_output_range(1, 5),
        Attribution::Exact(span(SRC_ORIG, 1, 5))
    );
}

#[test]
fn worked_ledger_8_adjacent_nfc_segments() {
    let (map, out) = build_map(
        "e\u{0301}e\u{0301}",
        &[(
            RuleId::NON_NFC_V1,
            vec![(0..3, "\u{00E9}"), (3..6, "\u{00E9}")],
        )],
    );
    assert_eq!(out, "\u{00E9}\u{00E9}");
    assert_record_table(
        &map,
        &[(
            RuleId::NON_NFC_V1,
            0..6,
            Attribution::Exact(span(SRC_ORIG, 0, 6)),
            Some(0..4),
        )],
    );
    // Individual elementary NFC segments remain independently addressable in EditMap.
    assert_eq!(
        map.attribute_output_range(0, 2),
        Attribution::Exact(span(SRC_ORIG, 0, 3))
    );
    assert_eq!(
        map.attribute_output_range(2, 4),
        Attribution::Exact(span(SRC_ORIG, 3, 6))
    );
    assert_eq!(
        map.attribute_output_range(0, 1),
        Attribution::Covering(span(SRC_ORIG, 0, 3))
    );
}

#[test]
fn overlapping_nfc_common_edge_surviving_marks() {
    // "\u{00A0}\u{0315}\u{0300}" -> " \u{0300}\u{0315}"
    // Space replacement survives on the common NFC prefix [0, 1); NFC marks [0, 5).
    let (map, out) = build_map(
        "\u{00A0}\u{0315}\u{0300}",
        &[
            (RuleId::SPACE_VARIANTS_V1, vec![(0..2, " ")]),
            (RuleId::NON_NFC_V1, vec![(0..5, " \u{0300}\u{0315}")]),
        ],
    );
    assert_eq!(out, " \u{0300}\u{0315}");
    assert_record_table(
        &map,
        &[
            (
                RuleId::SPACE_VARIANTS_V1,
                0..2,
                Attribution::Exact(span(SRC_ORIG, 0, 2)),
                Some(0..1),
            ),
            (
                RuleId::NON_NFC_V1,
                0..5,
                Attribution::Exact(span(SRC_ORIG, 0, 6)),
                Some(0..5),
            ),
        ],
    );
}

#[test]
fn empty_span_deletion_boundary_anchors() {
    // Single deletion: "a\u{200B}b" -> "ab" (deletes [1, 4) -> [1, 1))
    let (single_map, _) = build_map("a\u{200B}b", &[(RuleId::PASTE_DEBRIS_V1, vec![(1..4, "")])]);
    assert_eq!(
        single_map.attribute_output_anchor(1, Affinity::Left),
        Some(Anchor::new(SRC_ORIG, 1, Affinity::Left))
    );
    assert_eq!(
        single_map.attribute_output_anchor(1, Affinity::Right),
        Some(Anchor::new(SRC_ORIG, 4, Affinity::Right))
    );
    // Untouched positions preserve offset and affinity.
    assert_eq!(
        single_map.attribute_output_anchor(2, Affinity::Left),
        Some(Anchor::new(SRC_ORIG, 5, Affinity::Left))
    );

    // Nonempty range boundaries at deletion: start takes right edge, end takes left edge.
    assert_eq!(
        single_map.attribute_output_range(0, 1),
        Attribution::Exact(span(SRC_ORIG, 0, 1))
    );
    assert_eq!(
        single_map.attribute_output_range(1, 2),
        Attribution::Exact(span(SRC_ORIG, 4, 5))
    );
    assert_eq!(
        single_map.attribute_output_range(0, 2),
        Attribution::Disjoint(
            SpanSet::new(vec![span(SRC_ORIG, 0, 1), span(SRC_ORIG, 4, 5)]).unwrap()
        )
    );

    // Collapsed adjacent deletions across multiple passes:
    // "a \u{200B}\u{200C}b" (len 9):
    //   Pass 1 (paste-debris): delete [2, 5) ("\u{200B}") -> "a \u{200C}b" (len 6)
    //   Pass 2 (paste-debris): delete [2, 5) ("\u{200C}") -> "a b" (len 3)
    //   Pass 3 (outer/line-end simulation): delete [1, 2) (" ") -> "ab" (len 2)
    // All three deletions ([1, 2), [2, 5), [5, 8)) collapse to point 1 in final output!
    let (collapsed_map, out) = build_map(
        "a \u{200B}\u{200C}b",
        &[
            (RuleId::PASTE_DEBRIS_V1, vec![(2..5, "")]),
            (RuleId::PASTE_DEBRIS_V1, vec![(2..5, "")]),
            (RuleId::LINE_END_WHITESPACE_V1, vec![(1..2, "")]),
        ],
    );
    assert_eq!(out, "ab");
    assert_eq!(
        collapsed_map.attribute_output_anchor(1, Affinity::Left),
        Some(Anchor::new(SRC_ORIG, 1, Affinity::Left))
    );
    assert_eq!(
        collapsed_map.attribute_output_anchor(1, Affinity::Right),
        Some(Anchor::new(SRC_ORIG, 8, Affinity::Right))
    );
    // Empty range [1, 1) at the collapsed deletion boundary widens to cover all collapsed deletions.
    assert_eq!(
        collapsed_map.attribute_output_range(1, 1),
        Attribution::Covering(span(SRC_ORIG, 1, 8))
    );

    // Reverse deletion order: delete [1, 2) first, then [2, 5), then [5, 8).
    let (rev_collapsed_map, rev_out) = build_map(
        "a \u{200B}\u{200C}b",
        &[
            (RuleId::LINE_END_WHITESPACE_V1, vec![(1..2, "")]),
            (RuleId::PASTE_DEBRIS_V1, vec![(1..4, "")]),
            (RuleId::PASTE_DEBRIS_V1, vec![(1..4, "")]),
        ],
    );
    assert_eq!(rev_out, "ab");
    assert_eq!(
        rev_collapsed_map.attribute_output_anchor(1, Affinity::Left),
        Some(Anchor::new(SRC_ORIG, 1, Affinity::Left))
    );
    assert_eq!(
        rev_collapsed_map.attribute_output_anchor(1, Affinity::Right),
        Some(Anchor::new(SRC_ORIG, 8, Affinity::Right))
    );
    assert_eq!(
        rev_collapsed_map.attribute_output_range(1, 1),
        Attribution::Covering(span(SRC_ORIG, 1, 8))
    );

    // Collapsed adjacent deletions inside a single pass (two adjacent elementary deletion blocks).
    let (orig, dec, out_info) = utf8_sources();
    let mut same_pass_map = EditMap::new(orig, dec, out_info, 7).unwrap();
    let pass = EditPass::new(
        RuleId::PASTE_DEBRIS_V1,
        7,
        2,
        vec![
            EditBlock::new(1..3, 1..1).unwrap(),
            EditBlock::new(3..6, 1..1).unwrap(),
        ],
    )
    .unwrap();
    assert!(same_pass_map.push_pass(pass));
    assert_eq!(
        same_pass_map.attribute_output_anchor(1, Affinity::Left),
        Some(Anchor::new(SRC_ORIG, 1, Affinity::Left))
    );
    assert_eq!(
        same_pass_map.attribute_output_anchor(1, Affinity::Right),
        Some(Anchor::new(SRC_ORIG, 6, Affinity::Right))
    );
}

#[test]
fn forward_projection_metered_cases() {
    // "e\u{0301} @name" (9 bytes) -> "\u{00E9} @name" (8 bytes)
    let (map, out) = build_map(
        "e\u{0301} @name",
        &[(RuleId::NON_NFC_V1, vec![(0..3, "\u{00E9}")])],
    );
    assert_eq!(out, "\u{00E9} @name");

    let mut acc = BudgetAccounting::new(100);
    // Facet [4, 9) ("@name") shifts to Exact([3, 8)).
    assert_eq!(
        map.project_span(span(SRC_ORIG, 4, 9), &mut acc).unwrap(),
        ProjectedSpan::Exact(span(SRC_OUT, 3, 8))
    );
    assert!(acc.charged > 0);

    // Whole changed block [0, 3) projects to Exact([0, 2)).
    assert_eq!(
        map.project_span(span(SRC_ORIG, 0, 3), &mut acc).unwrap(),
        ProjectedSpan::Exact(span(SRC_OUT, 0, 2))
    );

    // Boundary strictly inside changed block [0, 3) yields Ambiguous { covering: [0, 2) }.
    assert_eq!(
        map.project_span(span(SRC_ORIG, 1, 3), &mut acc).unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(SRC_OUT, 0, 2)
        }
    );
    assert_eq!(
        map.project_span(span(SRC_ORIG, 1, 6), &mut acc).unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(SRC_OUT, 0, 5)
        }
    );

    // Deleted span -> Deleted(Anchor).
    let (del_map, _) = build_map(
        "  a\u{200B}b",
        &[
            (RuleId::PASTE_DEBRIS_V1, vec![(3..6, "")]),
            (RuleId::OUTER_WHITESPACE_V1, vec![(0..2, "")]),
        ],
    );
    assert_eq!(
        del_map
            .project_span(span(SRC_ORIG, 3, 6), &mut acc)
            .unwrap(),
        ProjectedSpan::Deleted(Anchor::new(SRC_OUT, 1, Affinity::Left))
    );

    // Budget exhaustion -> Err in project_span and Unavailable in try_project_span.
    let mut zero = BudgetAccounting::new(0);
    assert_eq!(
        map.project_span(span(SRC_ORIG, 4, 9), &mut zero),
        Err(BudgetExhausted)
    );
    assert_eq!(
        map.try_project_span(span(SRC_ORIG, 4, 9), &mut zero),
        ProjectedSpan::Unavailable
    );

    // Out-of-bounds or unknown source -> Unavailable.
    assert_eq!(
        map.project_span(span(SRC_ORIG, 4, 100), &mut acc).unwrap(),
        ProjectedSpan::Unavailable
    );
    assert_eq!(
        map.project_span(span(SourceId::new(999), 0, 1), &mut acc)
            .unwrap(),
        ProjectedSpan::Unavailable
    );
}

#[test]
fn ingress_utf16_and_bom_attribution_and_projection() {
    // Spec core-1.md example: decoded "e\u{0301}" -> "\u{00E9}" under UTF-16LE with 2-byte BOM
    // and native UTF-16 without BOM.
    let dec = SourceInfo::new(
        SRC_DEC,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let out = SourceInfo::new(
        SRC_OUT,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );

    // UTF-16LE with 2-byte BOM: FF FE 65 00 01 03 -> original [2, 6) bytes.
    let orig_le = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf16Le,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    let ingress_le = IngressMap::from_decoded_str(orig_le, dec.clone(), "e\u{0301}", 2).unwrap();
    let mut map_le = EditMap::with_ingress(ingress_le, out.clone()).unwrap();
    let (nfc_pass, _) =
        EditPass::from_replacements(RuleId::NON_NFC_V1, "e\u{0301}", &[(0..3, "\u{00E9}")])
            .unwrap();
    assert!(map_le.push_pass(nfc_pass.clone()));

    assert_eq!(
        map_le.attribute_decoded_range(0, 3),
        Attribution::Exact(span(SRC_ORIG, 2, 6))
    );
    assert_eq!(
        map_le.attribute_output_range(0, 2),
        Attribution::Exact(span(SRC_ORIG, 2, 6))
    );

    let mut acc = BudgetAccounting::new(100);
    // Consumed BOM [0, 2) was deleted during ingress.
    assert_eq!(
        map_le.project_span(span(SRC_ORIG, 0, 2), &mut acc).unwrap(),
        ProjectedSpan::Deleted(Anchor::new(SRC_OUT, 0, Affinity::Left))
    );
    // Original [2, 6) projects through decoded [0, 3) -> output [0, 2).
    assert_eq!(
        map_le.project_span(span(SRC_ORIG, 2, 6), &mut acc).unwrap(),
        ProjectedSpan::Exact(span(SRC_OUT, 0, 2))
    );
    // Splitting a UTF-16LE code unit at [3, 4) yields Ambiguous covering [0, 2).
    assert_eq!(
        map_le.project_span(span(SRC_ORIG, 3, 4), &mut acc).unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(SRC_OUT, 0, 2)
        }
    );

    // Native UTF-16: [0, 2) units.
    let orig_native = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf16Native,
        OffsetUnit::Utf16Units,
        SourceStage::Original,
    );
    let ingress_native = IngressMap::from_decoded_str(orig_native, dec, "e\u{0301}", 0).unwrap();
    let mut map_native = EditMap::with_ingress(ingress_native, out).unwrap();
    assert!(map_native.push_pass(nfc_pass));
    assert_eq!(
        map_native.attribute_decoded_range(0, 3),
        Attribution::Exact(span(SRC_ORIG, 0, 2))
    );
    assert_eq!(
        map_native
            .project_span(span(SRC_ORIG, 0, 2), &mut acc)
            .unwrap(),
        ProjectedSpan::Exact(span(SRC_OUT, 0, 2))
    );

    // Empty span splitting an original multi-byte UTF-16LE unit (no repair passes):
    // byte [3, 3) inside 'a' at [2, 4) widens to Ambiguous { covering: [0, 1) }.
    let orig_le_plain = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf16Le,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    let dec_plain = SourceInfo::new(
        SRC_DEC,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let out_plain = SourceInfo::new(
        SRC_OUT,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );
    let ingress_plain = IngressMap::from_decoded_str(orig_le_plain, dec_plain, "a", 2).unwrap();
    let map_plain = EditMap::with_ingress(ingress_plain, out_plain).unwrap();
    assert_eq!(
        map_plain
            .project_span(span(SRC_ORIG, 3, 3), &mut acc)
            .unwrap(),
        ProjectedSpan::Ambiguous {
            covering: span(SRC_OUT, 0, 1)
        }
    );
    // Aligned empty span at [2, 2) stays Exact([0, 0)).
    assert_eq!(
        map_plain
            .project_span(span(SRC_ORIG, 2, 2), &mut acc)
            .unwrap(),
        ProjectedSpan::Exact(span(SRC_OUT, 0, 0))
    );
}

#[test]
fn bom_only_empty_input_projection() {
    let mut acc = BudgetAccounting::new(100);
    let dec = SourceInfo::new(
        SRC_DEC,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let out = SourceInfo::new(
        SRC_OUT,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );

    // UTF-8 BOM-only input (EF BB BF -> decoded "").
    let orig_utf8 = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    let ingress_utf8 = IngressMap::from_decoded_str(orig_utf8, dec.clone(), "", 3).unwrap();
    let map_utf8 = EditMap::with_ingress(ingress_utf8, out.clone()).unwrap();
    assert_eq!(
        map_utf8
            .project_span(span(SRC_ORIG, 0, 3), &mut acc)
            .unwrap(),
        ProjectedSpan::Deleted(Anchor::new(SRC_OUT, 0, Affinity::Left))
    );
    assert_eq!(
        map_utf8
            .project_span(span(SRC_ORIG, 0, 0), &mut acc)
            .unwrap(),
        ProjectedSpan::Deleted(Anchor::new(SRC_OUT, 0, Affinity::Left))
    );
    assert_eq!(
        map_utf8
            .project_span(span(SRC_ORIG, 3, 3), &mut acc)
            .unwrap(),
        ProjectedSpan::Exact(span(SRC_OUT, 0, 0))
    );

    // UTF-16LE BOM-only input (FF FE -> decoded "").
    let orig_le = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf16Le,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    let ingress_le = IngressMap::from_decoded_str(orig_le, dec, "", 2).unwrap();
    let map_le = EditMap::with_ingress(ingress_le, out).unwrap();
    assert_eq!(
        map_le.project_span(span(SRC_ORIG, 0, 2), &mut acc).unwrap(),
        ProjectedSpan::Deleted(Anchor::new(SRC_OUT, 0, Affinity::Left))
    );
    assert_eq!(
        map_le.project_span(span(SRC_ORIG, 1, 2), &mut acc).unwrap(),
        ProjectedSpan::Deleted(Anchor::new(SRC_OUT, 0, Affinity::Left))
    );
}

#[test]
fn duplicate_source_ids_are_rejected() {
    let orig = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Original,
    );
    let dec = SourceInfo::new(
        SRC_DEC,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    let out = SourceInfo::new(
        SRC_OUT,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );

    // Duplicate original == decoded in IngressMap constructors.
    let dup_dec = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Decoded,
    );
    assert!(IngressMap::utf8_identity(orig.clone(), dup_dec.clone(), 3).is_none());
    assert!(IngressMap::from_decoded_str(orig.clone(), dup_dec, "abc", 0).is_none());

    // Duplicate output == original or output == decoded in EditMap::new / with_ingress.
    let dup_out_orig = SourceInfo::new(
        SRC_ORIG,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );
    let dup_out_dec = SourceInfo::new(
        SRC_DEC,
        SourceEncoding::Utf8,
        OffsetUnit::Bytes,
        SourceStage::Output,
    );
    assert!(EditMap::new(orig.clone(), dec.clone(), dup_out_orig.clone(), 3).is_none());
    assert!(EditMap::new(orig.clone(), dec.clone(), dup_out_dec.clone(), 3).is_none());

    let ingress = IngressMap::utf8_identity(orig, dec, 3).unwrap();
    assert!(EditMap::with_ingress(ingress.clone(), dup_out_orig).is_none());
    assert!(EditMap::with_ingress(ingress.clone(), dup_out_dec).is_none());
    assert!(EditMap::with_ingress(ingress, out).is_some());
}
