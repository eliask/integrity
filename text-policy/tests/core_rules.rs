//! Consolidated `core@1` rule, pipeline, metering, and boundary tests.
#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod replay;
}

use support::replay::Replay;

use std::collections::BTreeSet;
use std::ops::Range;

use bounded_unicode::Meter;
use text_policy::Edition;
use text_policy::{
    Action, Attribution, Budget, BuildError, Class, DecidingTarget, DecompositionTag, Exhaustion,
    FindingKind, FitBoundary, Input, LimitBounds, Offset, Outcome, PackId, PackSet, Policy,
    PolicyBuilder, PolicyMatcher, PresetId, RefusalClass, RefusalReason, RepairConflictCause,
    RepairLedger, Repertoire, ReportOptions, RuleId, SourceId, Span, SpanSet, Unit,
};
use unicode_normalization::UnicodeNormalization;

const ORIG: SourceId = SourceId::new(1);

const LINE_BREAKS: &[char] = &[
    '\n', '\x0B', '\x0C', '\r', '\u{0085}', '\u{2028}', '\u{2029}',
];
const HORIZONTAL: &[char] = &[
    '\t', ' ', '\u{00A0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
    '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}',
    '\u{3000}',
];

const ALL_REPAIRS: [RuleId; 7] = [
    RuleId::CR_V1,
    RuleId::PASTE_DEBRIS_V1,
    RuleId::SPACE_VARIANTS_V1,
    RuleId::HYPHEN_VARIANTS_V1,
    RuleId::LINE_END_WHITESPACE_V1,
    RuleId::OUTER_WHITESPACE_V1,
    RuleId::NON_NFC_V1,
];

/// A policy under `Edition::U18_0_2026` with an unrestricted repertoire and these rule actions,
/// set in the order given.
fn unrestricted_policy(actions: impl IntoIterator<Item = (RuleId, Action)>) -> Policy {
    actions
        .into_iter()
        .fold(
            PolicyBuilder::new(Edition::U18_0_2026).repertoire(Repertoire::unrestricted()),
            |builder, (rule, action)| builder.action(rule, action),
        )
        .build()
        .unwrap()
}

fn full_budget() -> Budget {
    Budget::new()
        .with_input_bytes(1_048_576)
        .with_output_bytes(1_048_576)
        .with_work(16_777_216)
}

fn minimal_options() -> ReportOptions {
    ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .refused_candidate(false)
        .edit_map(false)
}

fn full_options() -> ReportOptions {
    ReportOptions::new()
        .counts(true)
        .findings(64)
        .observations(64)
        .refused_candidate(true)
        .edit_map(true)
}

fn span(start: Offset, end: Offset) -> Span {
    Span::new(ORIG, start, end).unwrap()
}

fn scalar_kind(scalar: char) -> FindingKind {
    FindingKind::Scalar {
        scalar,
        classes: Edition::U18_0_2026.classes(scalar),
    }
}

#[derive(Debug)]
enum MeterErr {
    Exhausted,
    Unicode,
}

impl From<bounded_unicode::grapheme::InvalidCluster> for MeterErr {
    fn from(_: bounded_unicode::grapheme::InvalidCluster) -> Self {
        Self::Unicode
    }
}

impl From<bounded_unicode::normalization::NormalizationError> for MeterErr {
    fn from(_: bounded_unicode::normalization::NormalizationError) -> Self {
        Self::Unicode
    }
}

struct NoopMeter;

impl Meter for NoopMeter {
    type Error = MeterErr;

    fn charge(&mut self, _units: u64) -> Result<(), Self::Error> {
        Ok(())
    }
}

struct CountingMeter {
    remaining: u64,
    charged: u64,
    calls: u64,
}

impl CountingMeter {
    fn new(budget: u64) -> Self {
        Self {
            remaining: budget,
            charged: 0,
            calls: 0,
        }
    }
}

impl Meter for CountingMeter {
    type Error = MeterErr;

    fn charge(&mut self, units: u64) -> Result<(), Self::Error> {
        self.calls += 1;
        self.remaining = self
            .remaining
            .checked_sub(units)
            .ok_or(MeterErr::Exhausted)?;
        self.charged += units;
        Ok(())
    }
}

fn clusters(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    Edition::U18_0_2026
        .grapheme_clusters(text, true, &mut NoopMeter, |start, cluster, _| {
            out.push(start..start + cluster.len());
            Ok::<(), MeterErr>(())
        })
        .unwrap();
    out
}

fn segmentation_changed(
    input: &str,
    candidate: &str,
    original: &[Range<usize>],
    unchanged: impl IntoIterator<Item = (Range<usize>, usize)>,
) -> bool {
    let revised = clusters(candidate);
    let starts = |spans: &[Range<usize>], offset, len| {
        offset == len || spans.binary_search_by_key(&offset, |s| s.start).is_ok()
    };
    unchanged
        .into_iter()
        .filter(|(s, _)| !s.is_empty())
        .any(|(s, at)| {
            input[s.clone()]
                .char_indices()
                .chain([(s.len(), '\0')])
                .any(|(offset, _)| {
                    starts(original, s.start + offset, input.len())
                        != starts(&revised, at + offset, candidate.len())
                })
        })
}

fn line_end_marks_conflict(input: &str) -> bool {
    input.split_inclusive(LINE_BREAKS).any(|line| {
        let body = line.strip_suffix(LINE_BREAKS).unwrap_or(line);
        let original = clusters(body);
        let Some(last) = original.last() else {
            return false;
        };
        let Some((at, scalar)) = body[last.clone()]
            .char_indices()
            .rev()
            .find(|(_, c)| HORIZONTAL.contains(c))
        else {
            return false;
        };
        let end = last.start + at + scalar.len_utf8();
        if end == body.len() {
            return false;
        }
        let start = body[..end].trim_end_matches(HORIZONTAL).len();
        let trimmed = [&body[..start], &body[end..]].concat();
        segmentation_changed(
            body,
            &trimmed,
            &original,
            [(0..start, 0), (end..body.len(), start)],
        )
    })
}

fn independent_line_ends(input: &str) -> Vec<Range<usize>> {
    let mut at = 0;
    let mut spans = Vec::new();
    for line in input.split_inclusive(LINE_BREAKS) {
        let body = line.strip_suffix(LINE_BREAKS).unwrap_or(line);
        let end = body.len();
        let start = body.trim_end_matches(HORIZONTAL).len();
        if start < end {
            spans.push(at + start..at + end);
        }
        at += line.len();
    }
    spans
}

fn independent_cr_matches(input: &str) -> Vec<Range<usize>> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if bytes.get(i + 1) == Some(&b'\n') {
                out.push(i..i + 2);
                i += 2;
            } else {
                out.push(i..i + 1);
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}

fn is_se_asian_zwsp_context(prev: Option<char>, rest: &str) -> bool {
    let edition = Edition::U18_0_2026;
    let se_asian = edition
        .script_set_from_names(&["Thai", "Khmr", "Laoo", "Mymr"])
        .unwrap();
    let prev_ok = prev.is_some_and(|ch| {
        edition
            .letter_scripts(ch)
            .is_some_and(|s| s.intersects(se_asian))
            || edition
                .mark_scripts(ch)
                .is_some_and(|s| s.intersects(se_asian))
    });
    let next_ok = rest
        .chars()
        .find(|&ch| !matches!(ch, '\u{00AD}' | '\u{2060}' | '\u{FEFF}'))
        .is_some_and(|ch| {
            edition
                .letter_scripts(ch)
                .is_some_and(|s| s.intersects(se_asian))
        });
    prev_ok && next_ok
}

fn independent_paste_debris_matches(input: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut prev = None;
    let mut chars = input.char_indices();
    while let Some((at, ch)) = chars.next() {
        let is_match = match ch {
            '\u{00AD}' | '\u{2060}' | '\u{FEFF}' => true,
            '\u{200B}' => !is_se_asian_zwsp_context(prev, chars.as_str()),
            _ => false,
        };
        if is_match {
            out.push(at..at + ch.len_utf8());
        }
        if !matches!(ch, '\u{00AD}' | '\u{2060}' | '\u{FEFF}') {
            prev = Some(ch);
        }
    }
    out
}

fn independent_scalar_matches(input: &str, pred: impl Fn(char) -> bool) -> Vec<Range<usize>> {
    input
        .char_indices()
        .filter(|&(_, ch)| pred(ch))
        .map(|(at, ch)| at..at + ch.len_utf8())
        .collect()
}

fn independent_rule_matches(rule: RuleId, input: &str) -> Vec<(Range<usize>, FindingKind)> {
    let scalar_findings = |pred: fn(char) -> bool| -> Vec<(Range<usize>, FindingKind)> {
        input
            .char_indices()
            .filter(|&(_, ch)| pred(ch))
            .map(|(at, ch)| (at..at + ch.len_utf8(), scalar_kind(ch)))
            .collect()
    };

    if rule == RuleId::CR_V1 {
        return independent_cr_matches(input)
            .into_iter()
            .map(|r| {
                let kind = if r.len() == 2 {
                    FindingKind::CrLf
                } else {
                    FindingKind::Cr
                };
                (r, kind)
            })
            .collect();
    }
    if rule == RuleId::LINE_BREAKS_V1 {
        let mut out = Vec::new();
        let mut i = 0;
        let bytes = input.as_bytes();
        while i < bytes.len() {
            let ch = input[i..].chars().next().unwrap();
            if ch == '\r' && bytes.get(i + 1) == Some(&b'\n') {
                out.push((i..i + 2, FindingKind::CrLf));
                i += 2;
            } else if ch == '\r' {
                out.push((i..i + 1, FindingKind::Cr));
                i += 1;
            } else if LINE_BREAKS.contains(&ch) {
                out.push((i..i + ch.len_utf8(), FindingKind::HardBreak { scalar: ch }));
                i += ch.len_utf8();
            } else {
                i += ch.len_utf8();
            }
        }
        return out;
    }
    if rule == RuleId::PASTE_DEBRIS_V1 {
        return independent_paste_debris_matches(input)
            .into_iter()
            .map(|r| {
                let ch = input[r.clone()].chars().next().unwrap();
                (r, scalar_kind(ch))
            })
            .collect();
    }
    if rule == RuleId::SPACE_VARIANTS_V1 {
        return scalar_findings(|c| {
            matches!(
                c,
                '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
            )
        });
    }
    if rule == RuleId::HYPHEN_VARIANTS_V1 {
        return scalar_findings(|c| matches!(c, '\u{2010}' | '\u{2011}'));
    }
    if rule == RuleId::LINE_END_WHITESPACE_V1 {
        return independent_line_ends(input)
            .into_iter()
            .map(|r| (r, FindingKind::LineEndWhitespace))
            .collect();
    }
    if rule == RuleId::OUTER_WHITESPACE_V1 {
        let white_space = |c| HORIZONTAL.contains(&c) || LINE_BREAKS.contains(&c);
        let start = input.len() - input.trim_start_matches(white_space).len();
        let end = input.trim_end_matches(white_space).len().max(start);
        return [0..start, end..input.len()]
            .into_iter()
            .filter(|r| !r.is_empty())
            .map(|r| (r, FindingKind::OuterWhitespace))
            .collect();
    }
    if rule == RuleId::REPEATED_SPACES_V1 {
        let scalars: Vec<_> = input.char_indices().collect();
        return scalars
            .chunk_by(|&(_, a), &(_, b)| HORIZONTAL.contains(&a) == HORIZONTAL.contains(&b))
            .filter_map(|run| {
                let &(start, first) = run.first()?;
                let &(last, scalar) = run.last()?;
                (run.len() >= 2 && HORIZONTAL.contains(&first))
                    .then_some((start..last + scalar.len_utf8(), FindingKind::RepeatedSpaces))
            })
            .collect();
    }
    if rule == RuleId::CONTROLS_V1 {
        return scalar_findings(|c| Edition::U18_0_2026.classes(c).contains(Class::Control));
    }
    if rule == RuleId::CONTROLS_EXCEPT_TAB_LF_V1 {
        let mut out = Vec::new();
        let mut i = 0;
        let bytes = input.as_bytes();
        while i < bytes.len() {
            let ch = input[i..].chars().next().unwrap();
            if ch == '\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if Edition::U18_0_2026.classes(ch).contains(Class::Control)
                && !matches!(ch, '\t' | '\n')
            {
                out.push((i..i + ch.len_utf8(), scalar_kind(ch)));
            }
            i += ch.len_utf8();
        }
        return out;
    }
    if rule == RuleId::BIDI_CONTROLS_V1 {
        return scalar_findings(|c| Edition::U18_0_2026.classes(c).contains(Class::BidiControl));
    }
    if rule == RuleId::PRIVATE_USE_V1 {
        return scalar_findings(|c| Edition::U18_0_2026.classes(c).contains(Class::PrivateUse));
    }
    if rule == RuleId::UNASSIGNED_V1 {
        return scalar_findings(|c| {
            let cl = Edition::U18_0_2026.classes(c);
            cl.contains(Class::Unassigned) || cl.contains(Class::Noncharacter)
        });
    }
    if rule == RuleId::NON_NFC_V1 {
        let nfc: String = input.nfc().collect();
        if nfc == input {
            return Vec::new();
        }
        let mut out = Vec::new();
        Edition::U18_0_2026
            .normalization_changes(input, true, &mut NoopMeter, |change, _| {
                let start = change.start();
                out.push((start..start + change.source().len(), FindingKind::NonNfc));
                Ok(())
            })
            .unwrap();
        return out;
    }

    // Complex Unicode-table matchers probed in isolation so the multi-pass
    // pipeline, matcher priority, conflicts, NFC boundaries, and limits remain
    // independent of the compiled matcher plan.
    let single = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Reject)
        .build()
        .unwrap();
    let ev = single.evaluate_with_options(input, full_budget(), &full_options());
    ev.report()
        .findings()
        .iter()
        .filter(|f| f.matcher() == PolicyMatcher::Rule(rule))
        .map(|f| {
            let range = match f.attribution() {
                Attribution::Exact(sp) => {
                    usize::try_from(sp.start()).unwrap()..usize::try_from(sp.end()).unwrap()
                }
                other => panic!("unexpected single-rule attribution: {other:?}"),
            };
            (range, f.kind())
        })
        .collect()
}

fn independent_repertoire_matches(
    packs: &PackSet,
    input: &str,
) -> Vec<(Range<usize>, FindingKind)> {
    let single = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::packs(*packs))
        .build()
        .unwrap();
    let ev = single.evaluate_with_options(input, full_budget(), &full_options());
    ev.report()
        .findings()
        .iter()
        .filter(|f| f.matcher() == PolicyMatcher::Repertoire)
        .map(|f| {
            let range = match f.attribution() {
                Attribution::Exact(sp) => {
                    usize::try_from(sp.start()).unwrap()..usize::try_from(sp.end()).unwrap()
                }
                other => panic!("unexpected repertoire attribution: {other:?}"),
            };
            (range, f.kind())
        })
        .collect()
}

struct ReferenceField {
    candidate: String,
    boundaries: Vec<Option<usize>>,
}

#[derive(Debug, PartialEq, Eq)]
enum RefOutcome {
    Pass(String),
    Refuse {
        class: RefusalClass,
        target: DecidingTarget,
    },
}

impl ReferenceField {
    fn new(text: &str) -> Self {
        Self {
            candidate: text.to_owned(),
            boundaries: (0..=text.len()).map(Some).collect(),
        }
    }

    fn copy_unchanged(
        &self,
        span_range: Range<usize>,
        output: &mut String,
        offsets: &mut [Option<usize>],
    ) {
        for (delta, offset) in offsets[span_range.start..=span_range.end]
            .iter_mut()
            .enumerate()
        {
            *offset = Some(output.len() + delta);
        }
        output.push_str(&self.candidate[span_range]);
    }

    fn repair(&mut self, rule: RuleId) -> Result<(), (RefusalClass, DecidingTarget)> {
        let input = &self.candidate;
        let edits: Vec<Range<usize>> = if rule == RuleId::NON_NFC_V1 {
            independent_rule_matches(RuleId::NON_NFC_V1, input)
                .into_iter()
                .map(|(r, _)| r)
                .collect()
        } else if rule == RuleId::CR_V1 {
            independent_cr_matches(input)
        } else if rule == RuleId::PASTE_DEBRIS_V1 {
            independent_paste_debris_matches(input)
        } else if rule == RuleId::SPACE_VARIANTS_V1 {
            independent_scalar_matches(input, |c| {
                matches!(
                    c,
                    '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
                )
            })
        } else if rule == RuleId::HYPHEN_VARIANTS_V1 {
            independent_scalar_matches(input, |c| matches!(c, '\u{2010}' | '\u{2011}'))
        } else if rule == RuleId::LINE_END_WHITESPACE_V1 {
            independent_line_ends(input)
        } else if rule == RuleId::OUTER_WHITESPACE_V1 {
            let white_space = |c| HORIZONTAL.contains(&c) || LINE_BREAKS.contains(&c);
            let start = input.len() - input.trim_start_matches(white_space).len();
            let end = input.trim_end_matches(white_space).len().max(start);
            [0..start, end..input.len()]
                .into_iter()
                .filter(|r| !r.is_empty())
                .collect()
        } else {
            panic!("unexpected repair rule: {rule}");
        };

        if rule == RuleId::LINE_END_WHITESPACE_V1 && line_end_marks_conflict(input) {
            return Err((
                RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation),
                DecidingTarget::Rule(rule),
            ));
        }

        let mut next = String::new();
        let mut offsets = vec![None; input.len() + 1];
        let mut end = 0;
        let mut unchanged = Vec::new();
        let (mut original_end, mut revised_end) = (0, 0);

        for edit_span in &edits {
            let replacement = if rule == RuleId::CR_V1 {
                "\n".to_owned()
            } else if rule == RuleId::SPACE_VARIANTS_V1 {
                " ".to_owned()
            } else if rule == RuleId::HYPHEN_VARIANTS_V1 {
                "-".to_owned()
            } else if rule == RuleId::NON_NFC_V1 {
                input[edit_span.clone()].nfc().collect()
            } else {
                String::new()
            };
            unchanged.push((original_end..edit_span.start, revised_end));
            revised_end += edit_span.start - original_end + replacement.len();
            original_end = edit_span.end;

            let (prefix, suffix) = if rule == RuleId::NON_NFC_V1 {
                let old = &input[edit_span.clone()];
                let prefix = old
                    .chars()
                    .zip(replacement.chars())
                    .take_while(|(a, b)| a == b)
                    .map(|(c, _)| c.len_utf8())
                    .sum();
                let suffix = old[prefix..]
                    .chars()
                    .rev()
                    .zip(replacement[prefix..].chars().rev())
                    .take_while(|(a, b)| a == b)
                    .map(|(c, _)| c.len_utf8())
                    .sum();
                (prefix, suffix)
            } else {
                (0, 0)
            };

            let changed = edit_span.start + prefix..edit_span.end - suffix;
            self.copy_unchanged(end..changed.start, &mut next, &mut offsets);
            offsets[changed.start] = Some(next.len());
            let inserted = &replacement[prefix..replacement.len() - suffix];
            if !inserted.is_empty() {
                next.push_str(inserted);
            }
            end = changed.end;
        }
        unchanged.push((original_end..input.len(), revised_end));
        self.copy_unchanged(end..input.len(), &mut next, &mut offsets);

        if !edits.is_empty() {
            let original = clusters(input);
            if segmentation_changed(input, &next, &original, unchanged) {
                return Err((
                    RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation),
                    DecidingTarget::Rule(rule),
                ));
            }
        }
        for boundary in &mut self.boundaries {
            *boundary = boundary.and_then(|old| offsets[old]);
        }
        self.candidate = next;
        Ok(())
    }
}

/// Every matcher from highest to lowest priority, as `core-1.md` "Matcher order" lists them.
const MATCHER_ORDER: [PolicyMatcher; 25] = [
    PolicyMatcher::Rule(RuleId::TAG_PAYLOADS_V1),
    PolicyMatcher::Rule(RuleId::EMOJI_V1),
    PolicyMatcher::Rule(RuleId::BIDI_CONTROLS_V1),
    PolicyMatcher::Rule(RuleId::INVISIBLES_V1),
    PolicyMatcher::Rule(RuleId::CONTROLS_V1),
    PolicyMatcher::Rule(RuleId::CONTROLS_EXCEPT_TAB_LF_V1),
    PolicyMatcher::Rule(RuleId::CONTROLS_EXCEPT_LF_V1),
    PolicyMatcher::Rule(RuleId::STYLED_ALPHANUMERICS_V1),
    PolicyMatcher::Rule(RuleId::PRIVATE_USE_V1),
    PolicyMatcher::Rule(RuleId::UNASSIGNED_V1),
    PolicyMatcher::Rule(RuleId::NON_NFC_V1),
    PolicyMatcher::Rule(RuleId::CR_V1),
    PolicyMatcher::Rule(RuleId::LINE_BREAKS_V1),
    PolicyMatcher::Rule(RuleId::PASTE_DEBRIS_V1),
    PolicyMatcher::Rule(RuleId::SPACE_VARIANTS_V1),
    PolicyMatcher::Rule(RuleId::HYPHEN_VARIANTS_V1),
    PolicyMatcher::Rule(RuleId::NONSTANDARD_SEPARATORS_V1),
    PolicyMatcher::Rule(RuleId::LINE_END_WHITESPACE_V1),
    PolicyMatcher::Rule(RuleId::OUTER_WHITESPACE_V1),
    PolicyMatcher::Rule(RuleId::REPEATED_SPACES_V1),
    PolicyMatcher::Rule(RuleId::DETACHED_MARKS_V1),
    PolicyMatcher::Rule(RuleId::EXCESSIVE_MARKS_V1),
    PolicyMatcher::Rule(RuleId::BLANK_V1),
    PolicyMatcher::Repertoire,
    PolicyMatcher::Rule(RuleId::MIXED_SCRIPT_WORDS_V1),
];

fn matcher_rank(matcher: &PolicyMatcher) -> usize {
    MATCHER_ORDER
        .iter()
        .position(|candidate| candidate == matcher)
        .unwrap()
}

fn reference_evaluate(policy: &Policy, input: &str) -> RefOutcome {
    let mut field = ReferenceField::new(input);
    let has_repair = |r: RuleId| policy.action(r) == Action::Repair;
    let has_reject = |r: RuleId| policy.action(r) == Action::Reject;

    for rule in [
        RuleId::CR_V1,
        RuleId::PASTE_DEBRIS_V1,
        RuleId::SPACE_VARIANTS_V1,
        RuleId::HYPHEN_VARIANTS_V1,
        RuleId::LINE_END_WHITESPACE_V1,
        RuleId::OUTER_WHITESPACE_V1,
    ] {
        if has_repair(rule)
            && let Err((class, target)) = field.repair(rule)
        {
            return RefOutcome::Refuse { class, target };
        }
    }

    let check_guard =
        |candidate: &str, include_repairs: bool| -> Option<(RefusalClass, DecidingTarget)> {
            let mut matchers: Vec<PolicyMatcher> = RuleId::ALL
                .iter()
                .copied()
                .filter(|&r| has_reject(r) || (include_repairs && has_repair(r)))
                .map(PolicyMatcher::Rule)
                .collect();
            if policy.repertoire().pack_set().is_some() {
                matchers.push(PolicyMatcher::Repertoire);
            }
            matchers.sort_by_key(matcher_rank);

            for matcher in matchers {
                match matcher {
                    PolicyMatcher::Rule(rule) => {
                        if !independent_rule_matches(rule, candidate).is_empty() {
                            if include_repairs && has_repair(rule) {
                                return Some((
                                    RefusalClass::RepairConflict(RepairConflictCause::StillMatches),
                                    DecidingTarget::Rule(rule),
                                ));
                            }
                            return Some((RefusalClass::Rule, DecidingTarget::Rule(rule)));
                        }
                    }
                    PolicyMatcher::Repertoire => {
                        let packs = policy.repertoire().pack_set().unwrap();
                        if !independent_repertoire_matches(packs, candidate).is_empty() {
                            return Some((RefusalClass::Rule, DecidingTarget::Repertoire));
                        }
                    }
                    other => panic!("unexpected PolicyMatcher: {other:?}"),
                }
            }
            None
        };

    if let Some((class, target)) = check_guard(&field.candidate, false) {
        return RefOutcome::Refuse { class, target };
    }

    if has_repair(RuleId::NON_NFC_V1)
        && let Err((class, target)) = field.repair(RuleId::NON_NFC_V1)
    {
        return RefOutcome::Refuse { class, target };
    }

    if let Some((class, target)) = check_guard(&field.candidate, true) {
        return RefOutcome::Refuse { class, target };
    }

    let output = &field.candidate;
    let counts = [
        (Unit::Bytes, output.len() as u64),
        (Unit::Scalars, output.chars().count() as u64),
        (Unit::Utf16Units, output.encode_utf16().count() as u64),
        (Unit::Graphemes, clusters(output).len() as u64),
    ];
    for (unit, actual) in counts {
        if let Some(max) = policy.limit(unit).max
            && actual > max
        {
            return RefOutcome::Refuse {
                class: RefusalClass::MaxLimitExceeded,
                target: DecidingTarget::MaxLimit { unit, bound: max },
            };
        }
    }
    for (unit, actual) in counts {
        if let Some(min) = policy.limit(unit).min
            && actual < min
        {
            return RefOutcome::Refuse {
                class: RefusalClass::MinLimitNotMet,
                target: DecidingTarget::MinLimit { unit, bound: min },
            };
        }
    }

    RefOutcome::Pass(field.candidate)
}

#[test]
fn reference_single_field_matches_compiled_evaluator() {
    let policies = vec![
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::PROSE_V1)
            .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: None,
                    max: Some(16),
                },
            )
            .build()
            .unwrap(),
        PolicyBuilder::new(Edition::U18_0_2026)
            .preset(PresetId::LABEL_V1)
            .repertoire(Repertoire::packs(PackSet::EUROPEAN_LIMITED))
            .limit(
                Unit::Scalars,
                LimitBounds {
                    min: Some(1),
                    max: None,
                },
            )
            .limit(
                Unit::Bytes,
                LimitBounds {
                    min: None,
                    max: Some(24),
                },
            )
            .build()
            .unwrap(),
        PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::CR_V1, Action::Repair)
            .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
            .action(RuleId::SPACE_VARIANTS_V1, Action::Repair)
            .action(RuleId::HYPHEN_VARIANTS_V1, Action::Repair)
            .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
            .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .action(RuleId::TAG_PAYLOADS_V1, Action::Reject)
            .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
            .action(RuleId::INVISIBLES_V1, Action::Reject)
            .action(RuleId::CONTROLS_V1, Action::Reject)
            .action(RuleId::STYLED_ALPHANUMERICS_V1, Action::Reject)
            .action(RuleId::REPEATED_SPACES_V1, Action::Reject)
            .limit(
                Unit::Utf16Units,
                LimitBounds {
                    min: Some(1),
                    max: None,
                },
            )
            .limit(
                Unit::Scalars,
                LimitBounds {
                    min: None,
                    max: Some(20),
                },
            )
            .build()
            .unwrap(),
        PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(PackId::CJK_LIMITED_V1.into()))
            .action(RuleId::SPACE_VARIANTS_V1, Action::Repair)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .action(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, Action::Reject)
            .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
            .build()
            .unwrap(),
    ];

    let inputs = [
        "",
        "   ",
        "hello",
        "\t\u{00A0}hy\u{00AD}phen\u{2011}e\u{0301} \r\n",
        "a \u{200B} b",
        "a\r\n😀e\u{0301}",
        "e\u{200B}\u{0301}",
        "a \u{0301}\n",
        "pаypal",
        "Latin\u{3000}text",
        "　「おはよう」",
        "क\u{0301}\u{094D}\u{200D}ष",
        "a\u{094D}\u{0301}\u{200D}",
        "\0\u{202E}x",
        "a\u{1F469}\u{200D}\u{1F52C}",
        "🏴\u{E0067}\u{E0062}\u{E007F}",
        "x\u{212A}",
        "1234567890123456789012345",
    ];

    for policy in &policies {
        let profile = policy.clone();
        for input in &inputs {
            let expected = reference_evaluate(policy, input);
            let ev = profile.evaluate_with_options(*input, full_budget(), &full_options());
            let actual = match ev.outcome() {
                Outcome::Pass(acc) => RefOutcome::Pass(acc.as_str().to_owned()),
                Outcome::Refuse(r) => RefOutcome::Refuse {
                    class: r.deciding_refusal().class(),
                    target: *r.deciding_refusal().target(),
                },
                Outcome::Incomplete(ex) => panic!("unexpected Incomplete({ex}) on {input:?}"),
            };
            assert_eq!(actual, expected, "policy={policy:?}, input={input:?}");
        }
    }
}

#[test]
fn matcher_priority_beats_source_position_and_builder_order() {
    for rules in [
        [RuleId::OUTER_WHITESPACE_V1, RuleId::HYPHEN_VARIANTS_V1],
        [RuleId::HYPHEN_VARIANTS_V1, RuleId::OUTER_WHITESPACE_V1],
    ] {
        let profile = unrestricted_policy(rules.map(|rule| (rule, Action::Reject)));
        let ev = profile.evaluate_with_options(" \u{2011}", full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse");
        };
        assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::HYPHEN_VARIANTS_V1)
        );
        assert_eq!(refused.attribution(), &Attribution::Exact(span(1, 4)));
    }

    for rules in [
        [RuleId::CONTROLS_V1, RuleId::BIDI_CONTROLS_V1],
        [RuleId::BIDI_CONTROLS_V1, RuleId::CONTROLS_V1],
    ] {
        let profile = unrestricted_policy(rules.map(|rule| (rule, Action::Reject)));
        let ev = profile.evaluate_with_options("\0\u{202E}x", full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse");
        };
        assert_eq!(refused.deciding_refusal().class(), RefusalClass::Rule);
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
        );
        assert_eq!(refused.attribution(), &Attribution::Exact(span(1, 4)));
    }
}

#[test]
fn provisional_run_match_stops_after_required_evidence() {
    let tail = " ".repeat(1_000);
    let marks = "\u{0301}".repeat(1_000);
    let latin = Repertoire::packs(PackId::LATIN_V1.into());

    let cases = [
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::OUTER_WHITESPACE_V1, Action::Reject)
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::OUTER_WHITESPACE_V1, Action::Reject)
                .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
                .build()
                .unwrap(),
            format!("{tail}p\u{0430}"),
            DecidingTarget::Rule(RuleId::OUTER_WHITESPACE_V1),
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::REPEATED_SPACES_V1, Action::Reject)
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::REPEATED_SPACES_V1, Action::Reject)
                .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
                .build()
                .unwrap(),
            format!("a{tail}p\u{0430}"),
            DecidingTarget::Rule(RuleId::REPEATED_SPACES_V1),
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(latin.clone())
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(latin.clone())
                .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
                .build()
                .unwrap(),
            format!("{marks}a"),
            DecidingTarget::Repertoire,
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(latin.clone())
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(latin)
                .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
                .build()
                .unwrap(),
            format!("a{marks}b"),
            DecidingTarget::Repertoire,
        ),
        (
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18_0_2026)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
                .build()
                .unwrap(),
            format!("p\u{0430}{marks}b"),
            DecidingTarget::Rule(RuleId::MIXED_SCRIPT_WORDS_V1),
        ),
    ];

    for (only_policy, both_policy, input, target) in cases {
        let p_only = only_policy;
        let p_both = both_policy;

        // Low work below run completion stays Incomplete (never falls through to lower-priority
        // matchers, and never emits a partial refusal without its deciding span).
        for w in [1u64, 8, 32] {
            let budget = Budget::new()
                .with_input_bytes(input.len() as u64)
                .with_output_bytes(input.len() as u64)
                .with_work(w);
            assert_eq!(
                p_both
                    .evaluate_with_options(Input::str(&input), budget, &minimal_options())
                    .outcome(),
                &Outcome::Incomplete(Exhaustion::Work)
            );
        }

        // At generous work, both policies refuse on `target` with identical mandatory work
        // (proving lower-priority matchers did not execute).
        let ev_only =
            p_only.evaluate_with_options(Input::str(&input), full_budget(), &minimal_options());
        let Outcome::Refuse(r_only) = ev_only.outcome() else {
            panic!("expected Refuse on p_only");
        };
        assert_eq!(r_only.deciding_refusal().target(), &target);
        assert!(matches!(r_only.attribution(), Attribution::Exact(_)));

        let ev_both =
            p_both.evaluate_with_options(Input::str(&input), full_budget(), &minimal_options());
        let Outcome::Refuse(r_both) = ev_both.outcome() else {
            panic!("expected Refuse on p_both");
        };
        assert_eq!(r_both.deciding_refusal(), r_only.deciding_refusal());
        assert_eq!(r_both.attribution(), r_only.attribution());
        assert_eq!(
            ev_both.report().usage().work(),
            ev_only.report().usage().work()
        );
    }
}

#[test]
fn nfc_reject_and_repair_meter_long_combining_run_comparison() {
    let input = "\u{0301}".repeat(100_000);
    let mut meter = CountingMeter::new(u64::MAX);
    Edition::U18_0_2026
        .normalization_changes(&input, true, &mut meter, |_, _| Err(MeterErr::Unicode))
        .unwrap();
    let total_norm_work = meter.charged;
    let before_comparison = total_norm_work - input.len() as u64;
    assert!(before_comparison > 0);
    assert!(meter.calls > 0);

    for action in [Action::Reject, Action::Repair] {
        let profile = unrestricted_policy([(RuleId::NON_NFC_V1, action)]);

        for work in [16, before_comparison] {
            let budget = Budget::new()
                .with_input_bytes(input.len() as u64)
                .with_output_bytes(input.len() as u64)
                .with_working_storage_bytes(4 * 1024 * 1024)
                .with_work(work);
            let ev = profile.evaluate_with_options(Input::str(&input), budget, &minimal_options());
            assert_eq!(ev.outcome(), &Outcome::Incomplete(Exhaustion::Work));
        }

        let generous = Budget::new()
            .with_input_bytes(input.len() as u64)
            .with_output_bytes(input.len() as u64)
            .with_working_storage_bytes(4 * 1024 * 1024)
            .with_work(16_777_216);
        let ev = profile.evaluate_with_options(Input::str(&input), generous, &minimal_options());
        let acc = ev.accepted().unwrap_or_else(|| {
            panic!(
                "expected Pass on already-NFC combining run, got {:?}",
                ev.outcome()
            )
        });
        assert_eq!(acc.as_str(), input);
        assert!(acc.ledger().is_empty());
        assert_eq!(ev.report().usage().output_bytes(), 0);
        let exact_work = ev.report().usage().work();
        assert!(exact_work >= total_norm_work);
        assert!(ev.report().usage().peak_working_storage_bytes() > 0);

        let just_below = Budget::new()
            .with_input_bytes(input.len() as u64)
            .with_output_bytes(input.len() as u64)
            .with_working_storage_bytes(4 * 1024 * 1024)
            .with_work(exact_work - 1);
        let ev_below =
            profile.evaluate_with_options(Input::str(&input), just_below, &minimal_options());
        assert_eq!(ev_below.outcome(), &Outcome::Incomplete(Exhaustion::Work));
    }
}

#[test]
fn repairs_preflight_output_capacity_before_materialization() {
    let expanding = "\u{0344}".repeat(50_000);
    let mut generated = String::from("e\u{0301}prefix");
    let mut state = 1u32;
    for _ in 0..50_000 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        generated.push(match state >> 30 {
            0 => '\u{0301}',
            1 => '\u{0315}',
            2 => '\u{0327}',
            _ => '\u{0344}',
        });
    }

    let cases = [
        (RuleId::NON_NFC_V1, expanding.as_str(), 1u64),
        (RuleId::NON_NFC_V1, generated.as_str(), 8u64),
        (RuleId::CR_V1, "\ra\r", 2u64),
        (RuleId::PASTE_DEBRIS_V1, "a\u{00AD}bc\u{FEFF}", 2u64),
        (RuleId::SPACE_VARIANTS_V1, "\u{00A0}abc\u{2003}", 3u64),
        (RuleId::HYPHEN_VARIANTS_V1, "\u{2010}abc\u{2011}", 3u64),
        (RuleId::LINE_END_WHITESPACE_V1, "a \nb ", 2u64),
        (RuleId::OUTER_WHITESPACE_V1, " abc ", 2u64),
    ];

    for (rule, input, cap) in cases {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Repair)
            .build()
            .unwrap();

        let budget = Budget::for_max_input(input.len() as u64)
            .with_output_bytes(cap)
            .with_work(16_000_000);
        let ev = profile.evaluate_with_options(Input::str(input), budget, &minimal_options());
        assert_eq!(
            ev.outcome(),
            &Outcome::Incomplete(Exhaustion::OutputBytes),
            "{rule}"
        );
        assert_eq!(ev.report().usage().output_bytes(), 0, "{rule}");
    }
}

#[test]
fn decision_monotonicity_across_input_output_work_and_storage_caps() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(8),
            },
        )
        .build()
        .unwrap();

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Snap {
        Pass(String, RepairLedger),
        Refuse(RefusalClass, DecidingTarget),
    }

    for input in [
        "ok",
        "e\u{0301}\r ",
        "a\u{202E}b",
        "a \u{0301}\n",
        "123456789",
    ] {
        let input_caps = [0u64, 1, 2, 4, input.len() as u64, 64];
        let output_caps = [0u64, 1, 4, input.len() as u64, 64];
        let work_caps = [0u64, 1, 4, 12, 24, 64, 256, 2048];
        let storage_caps = [0u64, 128, 512, 2048, 8192, 65_536];

        let mut expected_final: Option<Snap> = None;
        let mut decided =
            vec![
                vec![vec![vec![false; storage_caps.len()]; work_caps.len()]; output_caps.len()];
                input_caps.len()
            ];

        for (ii, &ib) in input_caps.iter().enumerate() {
            for (oi, &ob) in output_caps.iter().enumerate() {
                for (wi, &wk) in work_caps.iter().enumerate() {
                    for (si, &st) in storage_caps.iter().enumerate() {
                        let budget = Budget::new()
                            .with_input_bytes(ib)
                            .with_output_bytes(ob)
                            .with_work(wk)
                            .with_working_storage_bytes(st);
                        let ev = profile.evaluate_with_options(
                            Input::utf8_bytes(input.as_bytes()),
                            budget,
                            &minimal_options(),
                        );
                        let is_decided = match ev.outcome() {
                            Outcome::Incomplete(_) => false,
                            Outcome::Pass(acc) => {
                                let snap =
                                    Snap::Pass(acc.as_str().to_owned(), acc.ledger().clone());
                                if let Some(prev) = &expected_final {
                                    assert_eq!(prev, &snap, "{input:?} at {budget:?}");
                                } else {
                                    expected_final = Some(snap);
                                }
                                true
                            }
                            Outcome::Refuse(r) => {
                                let snap = Snap::Refuse(
                                    r.deciding_refusal().class(),
                                    *r.deciding_refusal().target(),
                                );
                                if let Some(prev) = &expected_final {
                                    assert_eq!(prev, &snap, "{input:?} at {budget:?}");
                                } else {
                                    expected_final = Some(snap);
                                }
                                true
                            }
                        };
                        let prev_decided = (ii > 0 && decided[ii - 1][oi][wi][si])
                            || (oi > 0 && decided[ii][oi - 1][wi][si])
                            || (wi > 0 && decided[ii][oi][wi - 1][si])
                            || (si > 0 && decided[ii][oi][wi][si - 1]);
                        assert!(
                            is_decided || !prev_decided,
                            "monotonicity regression for {input:?} at {budget:?}"
                        );
                        decided[ii][oi][wi][si] = is_decided;
                    }
                }
            }
        }
        assert!(
            decided[input_caps.len() - 1][output_caps.len() - 1][work_caps.len() - 1]
                [storage_caps.len() - 1]
        );
    }
}

#[test]
fn all_units_measure_final_output_and_fit_complete_prefixes() {
    // Repaired "e\u{0301} 😀\r\n" -> "é 😀\n": 8 bytes, 4 scalars, 5 utf16, 4 graphemes.
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(6),
            },
        )
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(3),
            },
        )
        .limit(
            Unit::Utf16Units,
            LimitBounds {
                min: None,
                max: Some(3),
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(2),
            },
        )
        .build()
        .unwrap();
    let ev = profile.evaluate_with_options("e\u{0301} 😀\r\n", full_budget(), &full_options());
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().class(),
        RefusalClass::MaxLimitExceeded
    );
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::MaxLimit {
            unit: Unit::Bytes,
            bound: 6,
        }
    );
    let limits = ev.report().limits();
    assert_eq!(limits.len(), 4);
    // Output "é 😀\n" = [0..2) 'é', [2..3) ' ', [3..7) '😀', [7..8) '\n'.
    // Byte max 6 fits through "é " (3 bytes) because '😀' ends at byte 7.
    assert_eq!(limits[0].unit(), Unit::Bytes);
    assert_eq!(limits[0].actual(), Some(8));
    assert_eq!(limits[0].fit_boundary(), FitBoundary::FitsThrough(3));
    assert_eq!(limits[1].unit(), Unit::Scalars);
    assert_eq!(limits[1].actual(), Some(4));
    assert_eq!(limits[1].fit_boundary(), FitBoundary::FitsThrough(7));
    assert_eq!(limits[2].unit(), Unit::Utf16Units);
    assert_eq!(limits[2].actual(), Some(5));
    assert_eq!(limits[2].fit_boundary(), FitBoundary::FitsThrough(3));
    assert_eq!(limits[3].unit(), Unit::Graphemes);
    assert_eq!(limits[3].actual(), Some(4));
    assert_eq!(limits[3].fit_boundary(), FitBoundary::FitsThrough(3));
}

#[test]
fn mandatory_refusal_evidence_precedes_optional_reporting() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();

    let input = "\r\u{202E}";
    let full = profile.evaluate_with_options(input, full_budget(), &full_options());
    let Outcome::Refuse(full_refused) = full.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(full_refused.attribution(), &Attribution::Exact(span(1, 4)));

    // Find the first work budget that establishes the refusal; even with full optional
    // reporting requested and optional_work=None, mandatory refusal wins cleanly while
    // optional sections report Incomplete(Work) rather than altering the verdict.
    let mut saw_refusal_with_incomplete_optional = false;
    for w in 0..=32u64 {
        let budget = Budget::new()
            .with_input_bytes(16)
            .with_output_bytes(16)
            .with_work(w);
        let ev = profile.evaluate_with_options(input, budget, &full_options());
        if let Outcome::Refuse(refused) = ev.outcome() {
            assert_eq!(refused.deciding_refusal(), full_refused.deciding_refusal());
            if ev.report().counts_state() != text_policy::SectionState::Complete
                || ev.report().findings_state() != text_policy::SectionState::Complete
            {
                saw_refusal_with_incomplete_optional = true;
            }
        }
    }
    assert!(saw_refusal_with_incomplete_optional);
}

#[test]
fn copy_paste_repairs_are_opt_in_and_keep_original_ranges() {
    let rules = [
        RuleId::PASTE_DEBRIS_V1,
        RuleId::SPACE_VARIANTS_V1,
        RuleId::HYPHEN_VARIANTS_V1,
        RuleId::OUTER_WHITESPACE_V1,
    ];
    let repair = unrestricted_policy(rules.map(|rule| (rule, Action::Repair)));
    let reject = unrestricted_policy(rules.map(|rule| (rule, Action::Reject)));

    let input =
        "\u{FEFF}\t hy\u{00AD}phenation\u{2060}: 10\u{00A0}000, call\u{2009}555\u{2011}0123 \n";
    let ev = repair.evaluate_with_options(input, full_budget(), &full_options());
    let acc = ev.accepted().unwrap();
    assert_eq!(acc.as_str(), "hyphenation: 10 000, call 555-0123");
    let ledger_pairs: Vec<_> = acc
        .ledger()
        .records()
        .iter()
        .map(|rec| {
            let Attribution::Exact(sp) = rec.attribution() else {
                panic!("expected Exact attribution");
            };
            (
                rec.rule(),
                &input[usize::try_from(sp.start()).unwrap()..usize::try_from(sp.end()).unwrap()],
            )
        })
        .collect();
    assert_eq!(
        ledger_pairs,
        [
            (RuleId::PASTE_DEBRIS_V1, "\u{FEFF}"),
            (RuleId::PASTE_DEBRIS_V1, "\u{00AD}"),
            (RuleId::PASTE_DEBRIS_V1, "\u{2060}"),
            (RuleId::SPACE_VARIANTS_V1, "\u{00A0}"),
            (RuleId::SPACE_VARIANTS_V1, "\u{2009}"),
            (RuleId::HYPHEN_VARIANTS_V1, "\u{2011}"),
            (RuleId::OUTER_WHITESPACE_V1, "\t "),
            (RuleId::OUTER_WHITESPACE_V1, " \n"),
        ]
    );

    let ev_rej = reject.evaluate_with_options(input, full_budget(), &minimal_options());
    let Outcome::Refuse(refused) = ev_rej.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::PASTE_DEBRIS_V1)
    );
    assert_eq!(refused.attribution(), &Attribution::Exact(span(0, 3)));

    // Single U+200B between Southeast Asian letters/marks is preserved by paste-debris@1
    // and invisibles@1, while U+200B beside non-SE-Asian text is deleted/rejected.
    let thai = "สวัสดี\u{200B}ครับ";
    let passthrough = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(
        passthrough
            .evaluate_with_options(thai, full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        thai
    );
    assert_eq!(
        repair
            .evaluate_with_options(thai, full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        thai
    );

    let invisibles = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        invisibles
            .evaluate_with_options(thai, full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        thai
    );

    let thai_punct = "สวัสดี\u{200B}!";
    let end = "สวัสดี".len() as u64;
    let ev_thai =
        repair.evaluate_with_options(thai_punct, full_budget(), &ReportOptions::default());
    let acc_thai = ev_thai.accepted().unwrap();
    assert_eq!(acc_thai.as_str(), "สวัสดี!");
    assert_eq!(acc_thai.ledger().len(), 1);
    assert_eq!(
        acc_thai.ledger().records()[0].attribution(),
        &Attribution::Exact(span(end, end + 3))
    );

    let ev_inv =
        invisibles.evaluate_with_options(thai_punct, full_budget(), &ReportOptions::default());
    let Outcome::Refuse(inv_ref) = ev_inv.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        inv_ref.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
    );
    assert_eq!(
        inv_ref.attribution(),
        &Attribution::Exact(span(end, end + 3))
    );

    assert_eq!(
        repair
            .evaluate_with_options("東\u{3000}京", full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        "東\u{3000}京"
    );
}

#[test]
fn line_end_whitespace_matches_every_hard_break_and_field_end() {
    let rule = RuleId::LINE_END_WHITESPACE_V1;
    let reject = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Reject)
        .build()
        .unwrap();
    let repair = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Repair)
        .build()
        .unwrap();

    for line_break in [
        "\n", "\x0B", "\x0C", "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}",
    ] {
        let input = format!("a \t\u{3000}{line_break}\u{3000}b ");
        let ev_rej =
            reject.evaluate_with_options(input.as_str(), full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev_rej.outcome() else {
            panic!("expected Refuse");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(rule)
        );
        assert_eq!(refused.attribution(), &Attribution::Exact(span(1, 6)));

        let ev =
            repair.evaluate_with_options(input.as_str(), full_budget(), &ReportOptions::default());
        let acc = ev.accepted().unwrap();
        assert_eq!(acc.as_str(), format!("a{line_break}\u{3000}b"));
        let ranges: Vec<_> = acc
            .ledger()
            .records()
            .iter()
            .map(|r| r.attribution().clone())
            .collect();
        let end = input.len() as u64;
        assert_eq!(
            ranges,
            [
                Attribution::Exact(span(1, 6)),
                Attribution::Exact(span(end - 1, end))
            ]
        );
    }

    let input = "    code\n \n\u{3000}paragraph";
    assert_eq!(
        repair
            .evaluate_with_options(input, full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        "    code\n\n\u{3000}paragraph"
    );
    assert!(
        reject
            .evaluate_with_options("a \u{0301}\n", full_budget(), &ReportOptions::default())
            .accepted()
            .is_some()
    );

    let detached_mark = "\u{0600} \u{0301}\n";
    for profile in [reject, repair] {
        let ev = profile.evaluate_with_options(detached_mark, full_budget(), &full_options());
        let acc = ev.accepted().unwrap();
        assert_eq!(acc.as_str(), detached_mark);
        assert!(acc.ledger().is_empty());
        assert!(
            ev.report()
                .findings()
                .iter()
                .all(|f| f.matcher() != PolicyMatcher::Rule(rule))
        );
    }
}

#[test]
fn preliminary_repairs_expose_later_matches_in_fixed_order() {
    let rules = [
        RuleId::CR_V1,
        RuleId::PASTE_DEBRIS_V1,
        RuleId::SPACE_VARIANTS_V1,
        RuleId::HYPHEN_VARIANTS_V1,
        RuleId::LINE_END_WHITESPACE_V1,
        RuleId::OUTER_WHITESPACE_V1,
    ];
    let reversed: Vec<RuleId> = rules.into_iter().rev().collect();
    let profile = unrestricted_policy(reversed.iter().map(|&rule| (rule, Action::Repair)));

    let ev = profile.evaluate_with_options(
        "\t\u{FEFF}55\u{2011}12\u{00A0}\r\n\u{3000}Start\u{3000}",
        full_budget(),
        &ReportOptions::default(),
    );
    let acc = ev.accepted().unwrap();
    assert_eq!(acc.as_str(), "55-12\n\u{3000}Start");
    let ledger_rules: Vec<RuleId> = acc.ledger().records().iter().map(|r| r.rule()).collect();
    assert_eq!(
        ledger_rules,
        [
            RuleId::CR_V1,
            RuleId::PASTE_DEBRIS_V1,
            RuleId::SPACE_VARIANTS_V1,
            RuleId::HYPHEN_VARIANTS_V1,
            RuleId::LINE_END_WHITESPACE_V1,
            RuleId::LINE_END_WHITESPACE_V1,
            RuleId::OUTER_WHITESPACE_V1,
        ]
    );
}

#[test]
fn policy_builder_rejects_unsupported_actions() {
    for &rule in RuleId::ALL {
        if !rule.descriptor().is_repairable() {
            assert_eq!(
                PolicyBuilder::new(Edition::U18_0_2026)
                    .repertoire(Repertoire::unrestricted())
                    .action(rule, Action::Repair)
                    .build(),
                Err(BuildError::NoRepair(rule))
            );
        }
    }

    assert_eq!(
        PolicyBuilder::new(Edition::U18_0_2026)
            .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
            .build(),
        Err(BuildError::MissingRepertoire)
    );
}

#[test]
fn retention_does_not_change_matcher_precedence() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();

    for cap in [0usize, 1, 64] {
        let opts = ReportOptions::new().findings(cap);
        let ev = profile.evaluate_with_options("\u{2067}", full_budget(), &opts);
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
        );
        assert_eq!(refused.attribution(), &Attribution::Exact(span(0, 3)));
        if cap == 64 {
            let matchers: Vec<PolicyMatcher> =
                ev.report().findings().iter().map(|f| f.matcher()).collect();
            assert_eq!(
                matchers,
                [
                    PolicyMatcher::Rule(RuleId::BIDI_CONTROLS_V1),
                    PolicyMatcher::Rule(RuleId::INVISIBLES_V1),
                ]
            );
        }
    }

    let cr_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::LINE_BREAKS_V1, Action::Reject)
        .action(RuleId::CR_V1, Action::Reject)
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, Action::Reject)
        .build()
        .unwrap();
    let ev = cr_profile.evaluate_with_options("\r", full_budget(), &full_options());
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::CONTROLS_V1)
    );
    let matchers: Vec<PolicyMatcher> = ev.report().findings().iter().map(|f| f.matcher()).collect();
    assert_eq!(
        matchers,
        [
            PolicyMatcher::Rule(RuleId::CONTROLS_V1),
            PolicyMatcher::Rule(RuleId::CONTROLS_EXCEPT_TAB_LF_V1),
            PolicyMatcher::Rule(RuleId::CR_V1),
            PolicyMatcher::Rule(RuleId::LINE_BREAKS_V1),
        ]
    );
}

#[test]
fn scalar_rules_report_distinct_findings() {
    fn eval_rule(rule: RuleId, text: &str) -> Result<(), (Attribution, RefusalReason)> {
        let p = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Reject)
            .build()
            .unwrap();
        let ev = p.evaluate_with_options(text, full_budget(), &minimal_options());
        match ev.outcome() {
            Outcome::Pass(_) => Ok(()),
            Outcome::Refuse(r) => Err((r.attribution().clone(), r.reason().clone())),
            Outcome::Incomplete(ex) => panic!("unexpected Incomplete({ex})"),
        }
    }

    assert!(eval_rule(RuleId::BIDI_CONTROLS_V1, "שלום سلام").is_ok());
    let (attr, reason) = eval_rule(RuleId::BIDI_CONTROLS_V1, "é\u{2067}سلام").unwrap_err();
    assert_eq!(attr, Attribution::Exact(span(2, 5)));
    assert_eq!(
        reason,
        RefusalReason::Rule {
            matcher: PolicyMatcher::Rule(RuleId::BIDI_CONTROLS_V1),
            kind: scalar_kind('\u{2067}'),
        }
    );

    assert!(eval_rule(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, "\té\n\r\n").is_ok());
    for (rule, text, range, scalar) in [
        (RuleId::CONTROLS_EXCEPT_TAB_LF_V1, "é\r", 2..3, '\r'),
        (RuleId::CONTROLS_EXCEPT_TAB_LF_V1, "é\rX\n", 2..3, '\r'),
        (
            RuleId::CONTROLS_EXCEPT_TAB_LF_V1,
            "é\u{0085}",
            2..4,
            '\u{0085}',
        ),
        (RuleId::CONTROLS_V1, "é\0", 2..3, '\0'),
        (RuleId::CONTROLS_V1, "é\x03", 2..3, '\x03'),
        (RuleId::CONTROLS_V1, "é\x1B[31m", 2..3, '\x1B'),
        (RuleId::CONTROLS_V1, "é\x7f", 2..3, '\x7f'),
        (RuleId::CONTROLS_V1, "é\r\n", 2..3, '\r'),
        (RuleId::CONTROLS_V1, "\t", 0..1, '\t'),
        (RuleId::CONTROLS_V1, "\n", 0..1, '\n'),
    ] {
        let (attr, reason) = eval_rule(rule, text).unwrap_err();
        assert_eq!(attr, Attribution::Exact(span(range.start, range.end)));
        assert_eq!(
            reason,
            RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(rule),
                kind: scalar_kind(scalar),
            }
        );
    }

    for (text, scalar, class, rule, other) in [
        (
            "é\u{E000}",
            '\u{E000}',
            Class::PrivateUse,
            RuleId::PRIVATE_USE_V1,
            RuleId::UNASSIGNED_V1,
        ),
        (
            "é\u{0378}",
            '\u{0378}',
            Class::Unassigned,
            RuleId::UNASSIGNED_V1,
            RuleId::PRIVATE_USE_V1,
        ),
        (
            "é\u{FDD0}",
            '\u{FDD0}',
            Class::Noncharacter,
            RuleId::UNASSIGNED_V1,
            RuleId::PRIVATE_USE_V1,
        ),
        (
            "é\u{10FFFF}",
            '\u{10FFFF}',
            Class::Noncharacter,
            RuleId::UNASSIGNED_V1,
            RuleId::PRIVATE_USE_V1,
        ),
    ] {
        let classes = Edition::U18_0_2026.classes(scalar);
        assert!(classes.contains(class));
        let (attr, reason) = eval_rule(rule, text).unwrap_err();
        assert_eq!(attr, Attribution::Exact(span(2, text.len() as u64)));
        assert_eq!(
            reason,
            RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(rule),
                kind: FindingKind::Scalar { scalar, classes },
            }
        );
        assert!(eval_rule(other, text).is_ok());
    }

    for rule in [RuleId::PRIVATE_USE_V1, RuleId::UNASSIGNED_V1] {
        assert!(eval_rule(rule, "שלום سلام\u{FFFD}").is_ok());
    }
}

#[test]
fn styled_alphanumerics_preserve_scalar_and_decomposition_tag() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::STYLED_ALPHANUMERICS_V1, Action::Reject)
        .build()
        .unwrap();
    assert!(
        profile
            .evaluate_with_options("ª º ™ ℹ Ĳ ﬁ Ａ", full_budget(), &ReportOptions::default())
            .accepted()
            .is_some()
    );

    for (text, scalar, tag) in [
        ("𝐀", '𝐀', DecompositionTag::Font),
        ("①", '①', DecompositionTag::Circle),
        ("²", '²', DecompositionTag::Super),
        ("₀", '₀', DecompositionTag::Sub),
        ("㊩", '㊩', DecompositionTag::Circle),
        ("㎞", '㎞', DecompositionTag::Square),
    ] {
        let draft = format!("é{text}");
        let ev = profile.evaluate_with_options(draft.as_str(), full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {draft:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::STYLED_ALPHANUMERICS_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(2, draft.len() as u64))
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::STYLED_ALPHANUMERICS_V1),
                kind: FindingKind::StyledCompatibility { scalar, tag },
            }
        );
    }
}

#[test]
fn invisibles_respect_complete_emoji_and_joining_context() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .build()
        .unwrap();

    let flag = "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    for draft in [
        flag,
        "☺\u{FE0E}",
        "☺\u{FE0F}",
        "👩\u{200D}🔬",
        "می\u{200C}خواهم",
        "ب\u{064E}\u{200C}\u{0650}ا",
        // Persian plural after REH and WAW, which never join to the left.
        "کار\u{200C}ها",
        "تائینو\u{200C}ها",
        "ا\u{200C}ب",
        "ب\u{200C}\u{0640}ب",
        // Syriac is cursive too.
        "\u{0710}\u{200C}\u{0712}",
        "क्\u{200D}ष",
        "क्\u{200C}ष",
        "\u{094D}\u{200D}",
    ] {
        assert!(
            profile
                .evaluate_with_options(draft, full_budget(), &ReportOptions::default())
                .accepted()
                .is_some(),
            "{draft:?}"
        );
    }

    for (draft, range, kind) in [
        ("a\u{200C}b", 1..4, scalar_kind('\u{200C}')),
        ("pay\u{200C}pal", 3..6, scalar_kind('\u{200C}')),
        ("ก\u{200C}ข", 3..6, scalar_kind('\u{200C}')),
        ("ب\u{200C}a", 2..5, scalar_kind('\u{200C}')),
        ("\u{0710}\u{200C}ب", 2..5, scalar_kind('\u{200C}')),
        ("ب\u{200C}\u{200C}ب", 2..5, scalar_kind('\u{200C}')),
        ("۱۲\u{200C}ب", 4..7, scalar_kind('\u{200C}')),
        // Beside a space, punctuation or an end of the text, U+200C is paste debris, which
        // this rule refuses too.
        ("ب\u{200C}\u{0650}", 2..5, scalar_kind('\u{200C}')),
        ("\u{060C}\u{200C} ب", 2..5, scalar_kind('\u{200C}')),
        ("ا\u{064B}\u{200C} ب", 4..7, scalar_kind('\u{200C}')),
        ("\u{200C}ب", 0..3, scalar_kind('\u{200C}')),
        ("क्\u{200C} ष", 6..9, scalar_kind('\u{200C}')),
        ("👩\u{200C}🔬", 4..7, scalar_kind('\u{200C}')),
        (
            "🏴\u{200C}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            4..7,
            scalar_kind('\u{200C}'),
        ),
        ("ब्\u{0301}\u{200D}", 8..11, scalar_kind('\u{200D}')),
        ("\u{16D6B}\u{200D}", 4..7, scalar_kind('\u{200D}')),
        ("\u{FE0F}", 0..3, scalar_kind('\u{FE0F}')),
        ("A\u{FE0E}", 1..4, scalar_kind('\u{FE0E}')),
        ("☺\u{FE0E}\u{0301}", 3..6, scalar_kind('\u{FE0E}')),
        ("👩\u{200D}🍏", 4..7, scalar_kind('\u{200D}')),
        ("👩\u{200D}🔬\u{0301}", 4..7, scalar_kind('\u{200D}')),
        ("\u{0600}1", 0..2, scalar_kind('\u{0600}')),
        ("\u{3164}", 0..3, scalar_kind('\u{3164}')),
        ("\u{206A}", 0..3, scalar_kind('\u{206A}')),
        (
            "\u{E0001}\u{E006A}\u{E0061}",
            0..4,
            scalar_kind('\u{E0001}'),
        ),
        ("\u{E007F}", 0..4, scalar_kind('\u{E007F}')),
        (&flag[..flag.len() - 4], 4..24, FindingKind::TagPayload),
        (
            "🏴\u{E007A}\u{E007A}\u{E007F}",
            4..12,
            FindingKind::TagPayload,
        ),
    ] {
        let ev = profile.evaluate_with_options(draft, full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {draft:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{draft:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::INVISIBLES_V1),
                kind,
            },
            "{draft:?}"
        );
    }
}

#[test]
fn nfc_can_create_or_remove_an_invisibles_match() {
    let check = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .build()
        .unwrap();
    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();
    let profile = policy.clone();
    let nfc_only = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .build()
        .unwrap();

    for (created, draft, normalized, range) in [
        (
            true,
            "क\u{0301}\u{094D}\u{200D}ष",
            "क\u{094D}\u{0301}\u{200D}ष",
            8..11,
        ),
        (
            false,
            "a\u{094D}\u{0301}\u{200D}",
            "á\u{094D}\u{200D}",
            6..9,
        ),
    ] {
        assert_eq!(
            nfc_only
                .evaluate_with_options(draft, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            normalized
        );
        assert_eq!(
            check
                .evaluate_with_options(draft, full_budget(), &ReportOptions::default())
                .accepted()
                .is_some(),
            created
        );
        assert_eq!(
            check
                .evaluate_with_options(normalized, full_budget(), &ReportOptions::default())
                .accepted()
                .is_some(),
            !created
        );

        let ev = profile.evaluate_with_options(draft, full_budget(), &full_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {draft:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end))
        );
        assert_eq!(ev.report().output_counts().is_some(), created);
        assert_eq!(
            refused.diagnostic_candidate(),
            Some(if created { normalized } else { draft })
        );
    }

    let with_breaks = policy
        .into_builder()
        .action(RuleId::LINE_BREAKS_V1, Action::Reject)
        .build()
        .unwrap();
    let ev = with_breaks.evaluate_with_options(
        "क\u{0301}\u{094D}\u{200D}\n",
        full_budget(),
        &full_options(),
    );
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::LINE_BREAKS_V1)
    );
    assert_eq!(refused.attribution(), &Attribution::Exact(span(11, 12)));
    assert!(ev.report().output_counts().is_none());
}

#[test]
fn deleting_zero_width_space_exposes_a_repeated_space_run() {
    let input = "a \u{200B} b";
    let check_only = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::REPEATED_SPACES_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        check_only
            .evaluate_with_options(input, full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        input
    );

    let repaired = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::REPEATED_SPACES_V1, Action::Reject)
        .build()
        .unwrap();
    let label = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .build()
        .unwrap();

    for profile in [repaired, label] {
        let ev = profile.evaluate_with_options(input, full_budget(), &full_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::REPEATED_SPACES_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Disjoint(SpanSet::new(vec![span(1, 2), span(5, 6)]).unwrap())
        );
        assert_eq!(refused.diagnostic_candidate(), Some("a  b"));
    }
}

#[test]
fn repair_conflicts_preserve_boundaries_at_gaps_and_field_edges() {
    for (rule, input, expected_attr) in [
        (
            RuleId::PASTE_DEBRIS_V1,
            "e\u{200B}\u{0301}",
            Attribution::Disjoint(SpanSet::new(vec![span(0, 1), span(4, 6)]).unwrap()),
        ),
        (
            RuleId::OUTER_WHITESPACE_V1,
            " \u{0301}a",
            Attribution::Exact(span(0, 3)),
        ),
        (
            RuleId::OUTER_WHITESPACE_V1,
            "a\u{0600} ",
            Attribution::Exact(span(1, 4)),
        ),
        (
            RuleId::LINE_END_WHITESPACE_V1,
            "a \u{0301}\n",
            Attribution::Disjoint(SpanSet::new(vec![span(0, 1), span(2, 4)]).unwrap()),
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Repair)
            .build()
            .unwrap();
        let ev = profile.evaluate_with_options(input, full_budget(), &full_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {input:?}");
        };
        assert_eq!(
            refused.deciding_refusal().class(),
            RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation)
        );
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(rule)
        );
        assert_eq!(refused.attribution(), &expected_attr);
        assert!(refused.diagnostic_candidate().is_none());
    }
}

#[test]
fn multipass_repairs_and_refusals_attribute_to_original_input() {
    let profile_pass = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();
    let input = "\r\nx\u{200B}\u{2126}\u{0958}";
    let ev = profile_pass.evaluate_with_options(input, full_budget(), &full_options());
    let acc = ev.accepted().unwrap();
    assert_eq!(acc.as_str(), "\nxΩ\u{0915}\u{093C}");
    assert_eq!(
        acc.ledger().replay(input, &profile_pass),
        Ok(acc.as_str().to_owned())
    );
    let attrs: Vec<_> = acc
        .ledger()
        .records()
        .iter()
        .map(|r| (r.rule(), r.attribution().clone()))
        .collect();
    assert_eq!(
        attrs,
        [
            (RuleId::CR_V1, Attribution::Exact(span(0, 2))),
            (RuleId::PASTE_DEBRIS_V1, Attribution::Exact(span(3, 6))),
            (
                RuleId::NON_NFC_V1,
                Attribution::Disjoint(SpanSet::new(vec![span(2, 3), span(6, 12)]).unwrap()),
            ),
        ]
    );

    let profile_refuse = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::REPEATED_SPACES_V1, Action::Reject)
        .build()
        .unwrap();
    let ev_ref = profile_refuse.evaluate_with_options("a\r\nb  c", full_budget(), &full_options());
    let Outcome::Refuse(refused) = ev_ref.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(refused.diagnostic_candidate(), Some("a\nb  c"));
    assert_eq!(refused.attribution(), &Attribution::Exact(span(4, 6)));
}

#[test]
fn candidate_guard_precedes_nfc() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, Action::Reject)
        .build()
        .unwrap();
    let ev = profile.evaluate_with_options("\r\0e\u{0301}", full_budget(), &full_options());
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::CONTROLS_EXCEPT_TAB_LF_V1)
    );
    assert_eq!(refused.attribution(), &Attribution::Exact(span(1, 2)));
    // Candidate guard stopped before NFC ran: output_counts is None and diagnostic_candidate is pre-NFC.
    assert!(ev.report().output_counts().is_none());
    assert_eq!(refused.diagnostic_candidate(), Some("\n\0e\u{0301}"));
    assert!(ev.ledger().is_empty());
}

#[test]
fn counts_and_limits_apply_to_output_and_use_complete_boundaries() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(7),
            },
        )
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(2),
            },
        )
        .limit(
            Unit::Utf16Units,
            LimitBounds {
                min: None,
                max: Some(4),
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(2),
            },
        )
        .build()
        .unwrap();
    let ev = profile.evaluate_with_options("a\r\n😀e\u{0301}", full_budget(), &full_options());
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::MaxLimit {
            unit: Unit::Bytes,
            bound: 7,
        }
    );
    assert_eq!(refused.diagnostic_candidate(), Some("a\n😀e\u{0301}"));
    let counts = ev.report().output_counts().unwrap();
    assert_eq!(
        (
            counts.bytes,
            counts.scalars,
            counts.utf16_units,
            counts.graphemes
        ),
        (9, 5, 6, 4)
    );
    let actual_limits: Vec<_> = ev
        .report()
        .limits()
        .iter()
        .map(|l| (l.unit(), l.max(), l.actual(), l.fit_boundary()))
        .collect();
    assert_eq!(
        actual_limits,
        [
            (Unit::Bytes, Some(7), Some(9), FitBoundary::FitsThrough(7)),
            (Unit::Scalars, Some(2), Some(5), FitBoundary::FitsThrough(2)),
            (
                Unit::Utf16Units,
                Some(4),
                Some(6),
                FitBoundary::FitsThrough(6)
            ),
            (
                Unit::Graphemes,
                Some(2),
                Some(4),
                FitBoundary::FitsThrough(2)
            ),
        ]
    );

    let cluster_boundary = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(1),
            },
        )
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(4),
            },
        )
        .build()
        .unwrap();
    let ev2 = cluster_boundary.evaluate_with_options("e\u{0301}😀", full_budget(), &full_options());
    assert_eq!(
        ev2.report().limits()[0].fit_boundary(),
        FitBoundary::FitsThrough(3)
    );
    assert_eq!(
        ev2.report().limits()[1].fit_boundary(),
        FitBoundary::FitsThrough(3)
    );
    assert!(
        cluster_boundary
            .evaluate_with_options("e\u{0301}", full_budget(), &ReportOptions::default())
            .accepted()
            .is_some()
    );
}

#[test]
fn equivalent_policy_construction_has_identical_string_and_outcome() {
    let p1 = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::LATIN_V1, PackId::GREEK_LIMITED_V1]).unwrap(),
        ))
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(64),
            },
        )
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();

    let p2 = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(64),
            },
        )
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::GREEK_LIMITED_V1, PackId::LATIN_V1]).unwrap(),
        ))
        .build()
        .unwrap();

    let p3 = p1
        .clone()
        .into_builder()
        .action(RuleId::CR_V1, Action::Permit)
        .action(RuleId::CR_V1, Action::Repair)
        .build()
        .unwrap();

    let p4 = Policy::parse(p1.as_str()).unwrap();

    for p in [&p2, &p3, &p4] {
        assert_eq!(p, &p1);
        assert_eq!(p.as_str(), p1.as_str());
    }

    let profiles = [p1, p2, p3, p4];
    for input in ["", "Cafe\u{0301}\r\n", "Αθήνα\u{202E}", &"a".repeat(65)] {
        let base = profiles[0].evaluate_with_options(input, full_budget(), &full_options());
        for other in &profiles[1..] {
            assert_eq!(
                other.evaluate_with_options(input, full_budget(), &full_options()),
                base
            );
        }
    }
}

#[test]
fn inclusive_minima_and_maxima_use_configured_units() {
    for (unit, atom, exact) in [
        (Unit::Bytes, "é", 6u64),
        (Unit::Scalars, "😀", 3u64),
        (Unit::Utf16Units, "😀", 4u64),
        (Unit::Graphemes, "e\u{0301}", 3u64),
    ] {
        let per_atom = match unit {
            Unit::Bytes => atom.len() as u64,
            Unit::Scalars => 1,
            Unit::Utf16Units => atom.encode_utf16().count() as u64,
            Unit::Graphemes => 1,
            other => panic!("unexpected Unit: {other:?}"),
        };
        let count = usize::try_from(exact / per_atom).unwrap();
        let exact_text = atom.repeat(count);
        let over_text = atom.repeat(count + 1);
        let under_text = atom.repeat(count - 1);

        let profile = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .limit(
                unit,
                LimitBounds {
                    min: Some(exact),
                    max: Some(exact),
                },
            )
            .build()
            .unwrap();

        assert!(
            profile
                .evaluate_with_options(
                    exact_text.as_str(),
                    full_budget(),
                    &ReportOptions::default()
                )
                .accepted()
                .is_some(),
            "{unit:?}"
        );
        let ev_over = profile.evaluate_with_options(
            over_text.as_str(),
            full_budget(),
            &ReportOptions::default(),
        );
        let Outcome::Refuse(over_ref) = ev_over.outcome() else {
            panic!("expected MaxLimitExceeded for {unit:?}");
        };
        assert_eq!(
            over_ref.deciding_refusal().target(),
            &DecidingTarget::MaxLimit { unit, bound: exact }
        );
        let ev_under = profile.evaluate_with_options(
            under_text.as_str(),
            full_budget(),
            &ReportOptions::default(),
        );
        let Outcome::Refuse(under_ref) = ev_under.outcome() else {
            panic!("expected MinLimitNotMet for {unit:?}");
        };
        assert_eq!(
            under_ref.deciding_refusal().target(),
            &DecidingTarget::MinLimit { unit, bound: exact }
        );
    }
}

#[test]
fn accounting_boundaries_fail_one_unit_before_completion() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
        .limit(
            Unit::Scalars,
            LimitBounds {
                min: None,
                max: Some(12),
            },
        )
        .build()
        .unwrap();

    let cases: [(&str, &[u8], bool); 6] = [
        ("clean", b"hello world", true),
        ("malformed", b"a\xFFb", false),
        ("matched_rule", b"a\xE2\x80\xAEb".as_slice(), false),
        ("normalized", b"cafe\xCC\x81", true),
        ("rewritten", b"a\xE2\x80\x8B\r \n", true),
        ("limit_refused", b"1234567890123", false),
    ];

    let mut checked = BTreeSet::new();
    for (name, bytes, expect_pass) in cases {
        checked.insert(name);
        let mut first_decided_work = None;
        for w in 0..=512u64 {
            let budget = Budget::new()
                .with_input_bytes(1024)
                .with_output_bytes(1024)
                .with_working_storage_bytes(65_536)
                .with_work(w);
            let ev =
                profile.evaluate_with_options(Input::utf8_bytes(bytes), budget, &minimal_options());
            if !matches!(ev.outcome(), Outcome::Incomplete(Exhaustion::Work)) {
                first_decided_work = Some((w, ev.accepted().is_some()));
                break;
            }
        }
        let (exact_work, passed) = first_decided_work.unwrap();
        assert_eq!(passed, expect_pass, "{name}");
        assert!(exact_work > 0, "{name}");

        let one_short = Budget::new()
            .with_input_bytes(1024)
            .with_output_bytes(1024)
            .with_working_storage_bytes(65_536)
            .with_work(exact_work - 1);
        assert_eq!(
            profile
                .evaluate_with_options(Input::utf8_bytes(bytes), one_short, &minimal_options())
                .outcome(),
            &Outcome::Incomplete(Exhaustion::Work),
            "{name}: work={} must be Incomplete",
            exact_work - 1
        );

        let short_input = if name == "malformed" {
            1
        } else {
            (bytes.len() - 1) as u64
        };
        let input_short = Budget::new()
            .with_input_bytes(short_input)
            .with_output_bytes(1024)
            .with_working_storage_bytes(65_536)
            .with_work(exact_work + 100);
        assert_eq!(
            profile
                .evaluate_with_options(Input::utf8_bytes(bytes), input_short, &minimal_options())
                .outcome(),
            &Outcome::Incomplete(Exhaustion::InputBytes),
            "{name}: input_bytes short must be Incomplete"
        );
    }
    assert_eq!(checked.len(), 6);

    // Ensure all 7 repair rules appear in ALL_REPAIRS constant.
    assert_eq!(ALL_REPAIRS.len(), 7);
}

#[test]
fn finding_amplification_refuses_malformed_bytes_and_caps_retained_findings() {
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();

    // Invalid UTF-8 prefix (\xFF) followed by many NUL bytes refuses at ingress without
    // scanning the tail or retaining optional findings.
    let mut malformed = b"\xFF".to_vec();
    malformed.extend(std::iter::repeat_n(0u8, 10_000));
    let ev_malformed = profile.evaluate_with_options(
        Input::utf8_bytes(&malformed),
        Budget::new()
            .with_input_bytes(malformed.len() as u64)
            .with_output_bytes(malformed.len() as u64)
            .with_work(16),
        &ReportOptions::new().counts(false).findings(0),
    );
    let Outcome::Refuse(refused_malformed) = ev_malformed.outcome() else {
        panic!(
            "expected Refuse for malformed prefix, got {:?}",
            ev_malformed.outcome()
        );
    };
    assert_eq!(
        refused_malformed.deciding_refusal().class(),
        RefusalClass::InvalidEncoding
    );

    // Valid repeated NULs under a tight findings retention cap still produce a known refusal
    // while bounding retained findings to the configured cap.
    let nuls = "\0".repeat(1_000);
    let budget = Budget::for_max_input(nuls.len() as u64);

    let ev_zero = profile.evaluate_with_options(
        nuls.as_str(),
        budget,
        &ReportOptions::new().counts(false).findings(0),
    );
    let Outcome::Refuse(refused_zero) = ev_zero.outcome() else {
        panic!("expected Refuse at zero findings cap");
    };
    assert_eq!(
        refused_zero.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::CONTROLS_V1)
    );
    assert!(ev_zero.report().findings().is_empty());
    assert_eq!(
        ev_zero.report().findings_state(),
        text_policy::SectionState::Omitted
    );

    let ev_capped = profile.evaluate_with_options(
        nuls.as_str(),
        budget,
        &ReportOptions::new().counts(false).findings(2),
    );
    let Outcome::Refuse(refused_capped) = ev_capped.outcome() else {
        panic!("expected Refuse at capped findings");
    };
    assert_eq!(
        refused_capped.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::CONTROLS_V1)
    );
    assert_eq!(ev_capped.report().findings().len(), 2);
    assert_eq!(ev_capped.report().omitted_findings(), 998);
    assert_eq!(
        ev_capped.report().findings_state(),
        text_policy::SectionState::Truncated
    );
}

fn eval_unrestricted_reject(rule: RuleId) -> Policy {
    unrestricted_policy([(rule, Action::Reject)])
}

#[test]
fn controls_except_lf_refuses_tab_cr_and_all_cc_except_lf() {
    let profile = eval_unrestricted_reject(RuleId::CONTROLS_EXCEPT_LF_V1);

    for ok in ["", "hello\nworld\n", "a b c"] {
        assert_eq!(
            profile
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok
        );
    }

    for (bad, range, scalar) in [
        ("a\tb", 1..2, '\t'),
        ("a\rb", 1..2, '\r'),
        ("a\r\nb", 1..2, '\r'),
        ("a\0b", 1..2, '\0'),
        ("a\x0Bb", 1..2, '\x0B'),
        ("a\u{0085}b", 1..3, '\u{0085}'),
        ("a\u{009F}b", 1..3, '\u{009F}'),
    ] {
        let ev = profile.evaluate_with_options(bad, full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::CONTROLS_EXCEPT_LF_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end))
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::CONTROLS_EXCEPT_LF_V1),
                kind: FindingKind::Scalar {
                    scalar,
                    classes: Edition::U18_0_2026.classes(scalar),
                },
            }
        );
    }

    let with_cr = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR_V1, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_LF_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        with_cr
            .evaluate_with_options("a\r\nb\rc", full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        "a\nb\nc"
    );
    assert!(
        with_cr
            .evaluate_with_options("a\tb", full_budget(), &ReportOptions::default())
            .accepted()
            .is_none()
    );
}

#[test]
fn nonstandard_separators_checks_ogham_and_cjk_contexts_with_script_extensions() {
    let profile = eval_unrestricted_reject(RuleId::NONSTANDARD_SEPARATORS_V1);

    for ok in [
        "",
        "plain ascii",
        "ᚁ\u{1680}ᚂ",
        "ᚁ\u{1680}a",
        "a\u{1680}ᚂ",
        "ᚁ\u{0301}\u{1680}a",
        "ᚁ\u{1680}\u{1680}ᚂ",
        "東\u{3000}京",
        "𠮷\u{3000}田",
        "〇\u{3000}x",
        "x\u{3000}〇",
        "、\u{3000}x",
        "x\u{3000}。",
        "か\u{3099}\u{3000}x",
        "が\u{3000}x",
        "x\u{3000}か\u{3099}",
        "\u{1100}\u{1161}\u{3000}x",
        "x\u{3000}\u{1100}\u{1161}",
        "ㄅ\u{3000}x",
        "東\u{3000}\u{3000}京",
        "\u{3000}\u{3000}日",
        "\u{3000}\u{3000}\u{3000}日",
        "日\u{3000}\u{3000}a",
        "、\u{3000}\u{3000}a",
        "〇\u{3000}\u{3000}a",
        "a\u{3000}\u{3000}。",
        "東\u{0301}\u{3000}\u{3000}a",
    ] {
        assert_eq!(
            profile
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok,
            "expected pass for {ok:?}"
        );
    }

    for (bad, range, kind) in [
        (
            "a\u{2028}b",
            1..4,
            FindingKind::Scalar {
                scalar: '\u{2028}',
                classes: Edition::U18_0_2026.classes('\u{2028}'),
            },
        ),
        (
            "a\u{2029}b",
            1..4,
            FindingKind::Scalar {
                scalar: '\u{2029}',
                classes: Edition::U18_0_2026.classes('\u{2029}'),
            },
        ),
        (
            "\u{1680}",
            0..3,
            FindingKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18_0_2026.classes('\u{1680}'),
            },
        ),
        (
            "a\u{1680}b",
            1..4,
            FindingKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18_0_2026.classes('\u{1680}'),
            },
        ),
        (
            "᚛\u{1680}᚜",
            3..6,
            FindingKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18_0_2026.classes('\u{1680}'),
            },
        ),
        (
            "ᚁ\u{1680}\u{1680}\u{1680}b",
            6..9,
            FindingKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18_0_2026.classes('\u{1680}'),
            },
        ),
        ("\u{3000}", 0..3, FindingKind::IdeographicSpaceContext),
        (
            "\u{3000}\u{3000}",
            0..3,
            FindingKind::IdeographicSpaceContext,
        ),
        (
            "  \u{3000}\u{3000}abc",
            2..5,
            FindingKind::IdeographicSpaceContext,
        ),
        (
            "東\u{3000}\u{0301}\u{3000}a",
            8..11,
            FindingKind::IdeographicSpaceContext,
        ),
        ("a\u{3000}b", 1..4, FindingKind::IdeographicSpaceContext),
        (
            "a\u{3099}\u{3000}b",
            4..7,
            FindingKind::IdeographicSpaceContext,
        ),
        (
            "x\u{3000}\u{3099}",
            1..4,
            FindingKind::IdeographicSpaceContext,
        ),
    ] {
        let ev = profile.evaluate_with_options(bad, full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::NONSTANDARD_SEPARATORS_V1),
            "{bad:?}"
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{bad:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::NONSTANDARD_SEPARATORS_V1),
                kind,
            },
            "{bad:?}"
        );
    }
}

#[test]
fn excessive_marks_refuses_seventh_nfd_mark_with_attribution_and_budget_monotonicity() {
    let profile = eval_unrestricted_reject(RuleId::EXCESSIVE_MARKS_V1);

    for ok in [
        "",
        "a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}",
        "á\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}",
        "ᾧ\u{0301}\u{0302}\u{0303}",
        "\u{09CB}\u{09CB}\u{09CB}",
        "क\u{094D}\u{094D}\u{094D}\u{094D}\u{094D}\u{094D}ष\u{094D}\u{094D}",
    ] {
        assert_eq!(
            profile
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok,
            "expected pass for {ok:?}"
        );
    }

    for (bad, range) in [
        (
            "a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307}",
            1usize..15usize,
        ),
        ("á\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307}", 0..14),
        ("ᾧ\u{0301}\u{0302}\u{0303}\u{0304}", 0..11),
        ("\u{09CB}\u{09CB}\u{09CB}\u{09CB}", 0..12),
        (
            "b a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307} c",
            3..17,
        ),
    ] {
        let ev = profile.evaluate_with_options(bad, full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::EXCESSIVE_MARKS_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start as u64, range.end as u64)),
            "{bad:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::EXCESSIVE_MARKS_V1),
                kind: FindingKind::ExcessiveMarks,
            }
        );

        let utf16: Vec<u16> = bad.encode_utf16().collect();
        let ev16 = profile.evaluate_with_options(
            Input::utf16_units(&utf16),
            full_budget(),
            &minimal_options(),
        );
        let Outcome::Refuse(ref16) = ev16.outcome() else {
            panic!("expected UTF-16 Refuse on {bad:?}");
        };
        let expected_u16_start = bad[..range.start].encode_utf16().count() as u64;
        let expected_u16_end = bad[..range.end].encode_utf16().count() as u64;
        assert_eq!(
            ref16.attribution(),
            &Attribution::Exact(Span::new(ORIG, expected_u16_start, expected_u16_end).unwrap())
        );
    }

    // Budget monotonicity: tight work budgets yield Incomplete(Work), never Pass,
    // and every larger budget preserves the deciding refusal.
    let sample = "b a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307} c";
    let mut saw_incomplete = false;
    let mut saw_refuse = false;
    for work in 0..=80u64 {
        let budget = Budget::new()
            .with_input_bytes(sample.len() as u64)
            .with_output_bytes(sample.len() as u64)
            .with_work(work);
        match profile
            .evaluate_with_options(sample, budget, &minimal_options())
            .outcome()
        {
            Outcome::Incomplete(Exhaustion::Work) => {
                assert!(!saw_refuse, "work {work} reverted to Incomplete");
                saw_incomplete = true;
            }
            Outcome::Refuse(refused) => {
                assert_eq!(
                    refused.deciding_refusal().target(),
                    &DecidingTarget::Rule(RuleId::EXCESSIVE_MARKS_V1)
                );
                saw_refuse = true;
            }
            other => panic!("unexpected outcome at work {work}: {other:?}"),
        }
    }
    assert!(saw_incomplete && saw_refuse);
}

#[test]
fn detached_marks_uses_scalar_stream_handles_myanmar_keycaps_and_resolves_prose_idempotence() {
    let profile = eval_unrestricted_reject(RuleId::DETACHED_MARKS_V1);

    for ok in [
        "",
        "ကာ",
        "#\u{FE0F}\u{20E3}",
        "#\u{20E3}",
        "1\u{FE0F}\u{20E3}",
        "1\u{20E3}",
        "‼️",
        "⁉️",
        "〰️",
        "〽️",
        "e\u{0301}",
        "e\u{0301}\u{0302}",
        "=\u{0338}",
        "≠",
        "1\u{20DD}",
        "☺\u{FE0F}",
        "☺\u{FE0E}",
        "①\u{FE0F}",
        "🏳\u{FE0F}\u{200D}🌈",
        "👩\u{200D}🔬",
        "क\u{094D}\u{200D}ष",
        "می\u{200C}خواهم",
        "שָׁלֹום",
        "عَرَبِيّ",
        "བོད་ཡིག",
        "tiếng Việt",
        "กรุงเทพฯ",
        "กำ",
        "ກຳ",
        "ｶﾞ",
        "👍🏻",
    ] {
        assert_eq!(
            profile
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok,
            "expected pass for {ok:?}"
        );
    }

    for (bad, range) in [
        ("\u{0301}", 0..2),
        (" \u{0301}", 1..3),
        (" ာ", 1..4),
        ("a \u{0301}\n", 2..4),
        ("!\u{0301}", 1..3),
        ("#\u{0301}", 1..3),
        ("*\u{0301}", 1..3),
        ("#\u{FE0F}\u{0301}", 4..6),
        ("#\u{FE0F}\u{20E3}\u{0301}", 7..9),
        ("1\u{FE0F}\u{20E3}\u{0301}", 7..9),
        ("‼️\u{0301}", 6..8),
        ("‼\u{0301}", 3..5),
        ("\t\u{0301}", 1..3),
        ("\u{200B}\u{0301}", 3..5),
        ("\u{200D}\u{0301}", 3..5),
    ] {
        let ev = profile.evaluate_with_options(bad, full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1),
            "{bad:?}"
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(range.start, range.end)),
            "{bad:?}"
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::DETACHED_MARKS_V1),
                kind: FindingKind::InvalidMarkSequence,
            }
        );
    }

    // Unrestricted prose@1 combination: line-end-whitespace@1 + detached-marks@1
    // refuses "a \u{0301} \n" instead of accepting "a \u{0301}\n".
    let prose_like = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
        .action(RuleId::DETACHED_MARKS_V1, Action::Reject)
        .build()
        .unwrap();
    let ev =
        prose_like.evaluate_with_options("a \u{0301} \n", full_budget(), &ReportOptions::default());
    let Outcome::Refuse(refused) = ev.outcome() else {
        panic!("expected Refuse");
    };
    assert_eq!(
        refused.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1)
    );
    assert_eq!(refused.attribution(), &Attribution::Exact(span(2, 4)));

    // Non-Mn/Mc/Me GCB Extend/SpacingMark scalars are refused when detached under unrestricted prose@1,
    // while valid attached forms pass and stay idempotent.
    let prose_unr = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    for witness in [
        " \u{0E33}\u{3000}",
        "a \u{0EB3} \nb",
        "a \u{FF9E} \n",
        "\u{00A0}\u{1F3FB}\u{2009}",
        "\u{1F3FB}",
        " \u{FF9F} \n",
    ] {
        let ev = prose_unr.evaluate_with_options(witness, full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected detached-marks@1 Refuse on {witness:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1),
            "{witness:?}"
        );
    }
    let ev_detached_ff9f =
        profile.evaluate_with_options(" \u{FF9F}", full_budget(), &ReportOptions::default());
    let Outcome::Refuse(ref_ff9f) = ev_detached_ff9f.outcome() else {
        panic!("expected detached-marks@1 Refuse on leading space + FF9F");
    };
    assert_eq!(
        ref_ff9f.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1)
    );
    for ok in ["กำ", "ກຳ", "ｶﾞ", "👍🏻", "กำ ", "👍🏻\n"] {
        let ev1 = prose_unr.evaluate_with_options(ok, full_budget(), &ReportOptions::default());
        let acc1 = ev1.accepted().unwrap();
        let ev2 = prose_unr.evaluate_with_options(
            acc1.as_str(),
            full_budget(),
            &ReportOptions::default(),
        );
        let acc2 = ev2.accepted().unwrap();
        assert_eq!(acc2.as_str(), acc1.as_str());
        assert!(acc2.ledger().is_empty());
    }
}

#[test]
fn paste_debris_and_invisibles_preserve_se_asian_zwsp_only_between_valid_neighbors() {
    let combined = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .build()
        .unwrap();
    let invis = eval_unrestricted_reject(RuleId::INVISIBLES_V1);
    let debris = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .build()
        .unwrap();

    for ok in [
        "สวัสดี\u{200B}ครับ",
        "สួស្តី\u{200B}កម្ពុជា",
        "ສະບາຍດີ\u{200B}ລາວ",
        "မင်္ဂလာ\u{200B}ပါ",
    ] {
        let acc = combined
            .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .clone();
        assert_eq!(acc.as_str(), ok);
        assert!(acc.ledger().is_empty());
        assert_eq!(
            invis
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok
        );
    }

    for (input, repaired, first_bad_zwsp) in [
        ("ไทย\u{200B}\u{200B}ลาว", "ไทยลาว", 9..12),
        ("a\u{200B}b", "ab", 1..4),
        ("ส\u{200B}a", "สa", 3..6),
        ("a\u{200B}ส", "aส", 1..4),
        ("\u{200B}ส", "ส", 0..3),
        ("ส\u{200B}", "ส", 3..6),
    ] {
        assert_eq!(
            combined
                .evaluate_with_options(input, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            repaired,
            "{input:?}"
        );
        let ev_invis = invis.evaluate_with_options(input, full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev_invis.outcome() else {
            panic!("expected invisibles@1 Refuse on {input:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(first_bad_zwsp.start, first_bad_zwsp.end))
        );
    }

    // Soft hyphen, word joiner, BOM are still deleted even in Thai text,
    // while skipping them when testing U+200B neighbor context.
    assert_eq!(
        combined
            .evaluate_with_options(
                "ส\u{00AD}ค\u{2060}ก\u{FEFF}ข",
                full_budget(),
                &ReportOptions::default()
            )
            .accepted()
            .unwrap()
            .as_str(),
        "สคกข"
    );
    for (input, expected) in [
        ("ก\u{00AD}\u{200B}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{200B}ข"),
        ("ก\u{2060}\u{200B}\u{FEFF}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{00AD}\u{200B}ข", "กข"),
    ] {
        assert_eq!(
            combined
                .evaluate_with_options(input, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            expected,
            "{input:?}"
        );
    }
    let ev_shy_zwsp = invis.evaluate_with_options(
        "ก\u{00AD}\u{200B}ข",
        full_budget(),
        &ReportOptions::new().findings(10),
    );
    let Outcome::Refuse(ref_shy_zwsp) = ev_shy_zwsp.outcome() else {
        panic!("expected invisibles@1 Refuse on U+00AD");
    };
    assert_eq!(ref_shy_zwsp.attribution(), &Attribution::Exact(span(3, 5)));
    assert_eq!(ev_shy_zwsp.report().findings().len(), 1);

    // Deleting U+200B before a Thai combining mark changes grapheme segmentation.
    let ev_conflict = debris.evaluate_with_options(
        "ส\u{200B}\u{0E35}",
        full_budget(),
        &ReportOptions::default(),
    );
    let Outcome::Refuse(conflict) = ev_conflict.outcome() else {
        panic!("expected RepairConflict");
    };
    assert_eq!(
        conflict.deciding_refusal().class(),
        RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation)
    );

    // paste-debris@1 runs before outer-whitespace@1 so "\u{200B} a" trims to "a".
    let label_repairs = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(
        label_repairs
            .evaluate_with_options("\u{200B} a", full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        "a"
    );
}

#[test]
fn a_non_joiner_beside_a_space_punctuation_or_text_end_is_paste_debris() {
    let debris = eval_unrestricted_reject(RuleId::PASTE_DEBRIS_V1);
    let detached = eval_unrestricted_reject(RuleId::DETACHED_MARKS_V1);
    let prose = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    // Persian spellings from the corpus pilot: after the Arabic comma, after tanwin before a
    // space, at the start of a word, after a closing guillemet and at the ends of the text.
    // After a space or punctuation the non-joiner is also a detached mark; the repair removes
    // that match too, so prose@1 accepts the text.
    type Spans = &'static [(Offset, Offset)];
    let cases: [(&str, Spans, bool, &str); 8] = [
        (
            "\u{0628}\u{060C}\u{200C} \u{0645}",
            &[(4, 7)],
            true,
            "\u{0628}\u{060C} \u{0645}",
        ),
        (
            "\u{0627}\u{064B}\u{200C} \u{0628}",
            &[(4, 7)],
            false,
            "\u{0627}\u{064B} \u{0628}",
        ),
        (
            "\u{0631}\u{0627} \u{200C}\u{0647}",
            &[(5, 8)],
            true,
            "\u{0631}\u{0627} \u{0647}",
        ),
        (
            "\u{00BB}\u{200C} \u{0648}",
            &[(2, 5)],
            true,
            "\u{00BB} \u{0648}",
        ),
        ("\u{0645}\u{200C}", &[(2, 5)], false, "\u{0645}"),
        ("\u{200C}\u{0645}", &[(0, 3)], true, "\u{0645}"),
        // Every non-joiner and deletable character in a run beside a space goes in one pass.
        (
            "\u{0628}\u{200C}\u{00AD}\u{200C}\u{200B} \u{0628}",
            &[(2, 5), (5, 7), (7, 10), (10, 13)],
            true,
            "\u{0628} \u{0628}",
        ),
        (
            "\u{0915}\u{094D}\u{200C} \u{0937}",
            &[(6, 9)],
            false,
            "\u{0915}\u{094D} \u{0937}",
        ),
    ];
    for (input, matches, detached_before, repaired) in cases {
        let found: Vec<_> = debris
            .evaluate_with_options(input, full_budget(), &full_options())
            .report()
            .findings()
            .iter()
            .map(|finding| match finding.attribution() {
                Attribution::Exact(sp) => (sp.start(), sp.end()),
                other => panic!("{input:?}: {other:?}"),
            })
            .collect();
        assert_eq!(found, matches, "{input:?}");
        assert_eq!(
            detached
                .evaluate_with_options(input, full_budget(), &ReportOptions::default())
                .accepted()
                .is_none(),
            detached_before,
            "{input:?}"
        );
        let ev = prose.evaluate_with_options(input, full_budget(), &ReportOptions::default());
        let accepted = ev
            .accepted()
            .unwrap_or_else(|| panic!("{input:?}: {:?}", ev.outcome()));
        assert_eq!(accepted.as_str(), repaired, "{input:?}");
    }

    // Between letters, or beside anything but a space or punctuation, it is not debris.
    for input in [
        "\u{0645}\u{06CC}\u{200C}\u{062E}",
        "pay\u{200C}pal",
        "\u{1F469}\u{200C}\u{1F52C}",
        "\u{06F1}\u{200C}\u{0628}",
        "\u{0628}\u{200C}\u{200C}\u{0628}",
    ] {
        assert!(
            debris
                .evaluate_with_options(input, full_budget(), &ReportOptions::default())
                .accepted()
                .is_some(),
            "{input:?}"
        );
    }

    // Deleting the non-joiner would leave the prepended number sign attached to the space.
    let ev = prose.evaluate_with_options(
        "\u{0600}\u{200C} ",
        full_budget(),
        &ReportOptions::default(),
    );
    let Outcome::Refuse(conflict) = ev.outcome() else {
        panic!("expected RepairConflict");
    };
    assert_eq!(
        conflict.deciding_refusal().class(),
        RefusalClass::RepairConflict(RepairConflictCause::ChangesGraphemeSegmentation)
    );
}

#[test]
fn blank_rule_refuses_whitespace_and_enumerated_blank_fields_but_allows_empty_and_nonblank() {
    let profile = eval_unrestricted_reject(RuleId::BLANK_V1);

    for ok in ["", "\u{2800}x", " x ", "a\u{200B}b"] {
        assert_eq!(
            profile
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok,
            "{ok:?}"
        );
    }

    for blank in [
        "   ",
        "\t\n",
        "\u{2800}",
        "\u{3164}",
        "\u{115F}\u{1160}\u{FFA0}",
        "\u{180E}\u{034F}",
        "\u{200B}\u{200C}\u{200D}\u{2060}\u{FEFF}",
        " \u{2800}\u{200B}",
    ] {
        let ev = profile.evaluate_with_options(blank, full_budget(), &minimal_options());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected Refuse on {blank:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::BLANK_V1)
        );
        assert_eq!(
            refused.attribution(),
            &Attribution::Exact(span(0, blank.len() as u64))
        );
        assert_eq!(
            refused.reason(),
            &RefusalReason::Rule {
                matcher: PolicyMatcher::Rule(RuleId::BLANK_V1),
                kind: FindingKind::BlankField,
            }
        );

        let utf16: Vec<u16> = blank.encode_utf16().collect();
        let ev16 = profile.evaluate_with_options(
            Input::utf16_units(&utf16),
            full_budget(),
            &minimal_options(),
        );
        let Outcome::Refuse(ref16) = ev16.outcome() else {
            panic!("expected UTF-16 Refuse on {blank:?}");
        };
        assert_eq!(
            ref16.attribution(),
            &Attribution::Exact(Span::new(ORIG, 0, utf16.len() as u64).unwrap())
        );
    }

    // After outer-whitespace@1 trims "   " to "", blank@1 does not match "".
    let trimmed = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
        .action(RuleId::BLANK_V1, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        trimmed
            .evaluate_with_options("   ", full_budget(), &ReportOptions::default())
            .accepted()
            .unwrap()
            .as_str(),
        ""
    );
    assert!(
        trimmed
            .evaluate_with_options("\u{2800}", full_budget(), &ReportOptions::default())
            .accepted()
            .is_none()
    );
}

#[test]
fn assumption_removal_and_cross_rule_interactions() {
    // 1. Assumption-removal: each structural guard enforces its guarantee under
    //    Repertoire::unrestricted() with no packs and no sibling rules, and removing
    //    that single rule drops only its own guarantee.
    let unrestricted_empty = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    for (rule, witness) in [
        (RuleId::CONTROLS_EXCEPT_LF_V1, "a\tb"),
        (RuleId::NONSTANDARD_SEPARATORS_V1, "  \u{3000}\u{3000}abc"),
        (
            RuleId::EXCESSIVE_MARKS_V1,
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
        ),
        (RuleId::DETACHED_MARKS_V1, " \u{0301}"),
        (RuleId::BLANK_V1, "\u{2800}"),
    ] {
        let isolated = eval_unrestricted_reject(rule);
        let ev = isolated.evaluate_with_options(witness, full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("isolated {rule} should refuse {witness:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(rule)
        );
        assert_eq!(
            unrestricted_empty
                .evaluate_with_options(witness, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            witness,
            "removing {rule} should stop refusing {witness:?}"
        );
    }

    // 2. Cross-rule interactions:
    // (a) NFC × joiners: reordering can violate or preserve virama-joiner context.
    let nfc_invis = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .build()
        .unwrap();
    let ev_after_nfc = nfc_invis.evaluate_with_options(
        "\u{0915}\u{0301}\u{094D}\u{200D}",
        full_budget(),
        &ReportOptions::default(),
    );
    let Outcome::Refuse(after_nfc) = ev_after_nfc.outcome() else {
        panic!("expected post-NFC invisibles@1 refusal");
    };
    assert_eq!(
        after_nfc.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
    );
    let ev_before_nfc = nfc_invis.evaluate_with_options(
        "\u{0915}\u{094D}\u{0334}\u{200D}",
        full_budget(),
        &ReportOptions::default(),
    );
    let Outcome::Refuse(before_nfc) = ev_before_nfc.outcome() else {
        panic!("expected pre-NFC invisibles@1 refusal");
    };
    assert_eq!(
        before_nfc.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
    );
    for valid in ["\u{0915}\u{094D}\u{200D}\u{0937}", "می\u{200C}خواهم"] {
        assert_eq!(
            nfc_invis
                .evaluate_with_options(valid, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            valid
        );
    }

    // (b) NFC × detached marks: "=\u{0338}" passes detached-marks@1 and normalizes to "≠".
    let nfc_detached = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .action(RuleId::DETACHED_MARKS_V1, Action::Reject)
        .build()
        .unwrap();
    let eq_acc = nfc_detached
        .evaluate_with_options("=\u{0338}", full_budget(), &ReportOptions::default())
        .accepted()
        .unwrap()
        .clone();
    assert_eq!(eq_acc.as_str(), "≠");
    let eq_re = nfc_detached
        .evaluate_with_options(eq_acc.as_str(), full_budget(), &ReportOptions::default())
        .accepted()
        .unwrap()
        .clone();
    assert_eq!(eq_re.as_str(), "≠");
    assert!(eq_re.ledger().is_empty());

    // (c) Variants × detached marks and variation selectors × detached marks.
    let variants_detached = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SPACE_VARIANTS_V1, Action::Repair)
        .action(RuleId::HYPHEN_VARIANTS_V1, Action::Repair)
        .action(RuleId::DETACHED_MARKS_V1, Action::Reject)
        .action(RuleId::INVISIBLES_V1, Action::Reject)
        .build()
        .unwrap();
    for ok in [
        "‼️",
        "#\u{FE0F}\u{20E3}",
        "1\u{20DD}",
        "=\u{0338}",
        "☺\u{FE0E}",
    ] {
        assert_eq!(
            variants_detached
                .evaluate_with_options(ok, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            ok,
            "{ok:?}"
        );
    }
    for bad in ["\u{00A0}\u{0301}", "\u{2010}\u{0301}"] {
        let ev =
            variants_detached.evaluate_with_options(bad, full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected detached-marks@1 Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1),
            "{bad:?}"
        );
    }
    // Registered non-emoji standardized and IVD variation sequences pass both
    // detached-marks@1 and invisibles@1 (as well as unrestricted prose@1 and label@1),
    // while unregistered bases, chained selectors, and trailing marks are still refused.
    let detached_only = eval_unrestricted_reject(RuleId::DETACHED_MARKS_V1);
    let invis_only = eval_unrestricted_reject(RuleId::INVISIBLES_V1);
    for seq in [
        "0\u{FE00}",
        "\u{3402}\u{E0100}",
        "\u{2018}\u{FE00}",
        "\u{1820}\u{180B}",
    ] {
        assert_eq!(
            detached_only
                .evaluate_with_options(seq, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            seq
        );
        assert_eq!(
            invis_only
                .evaluate_with_options(seq, full_budget(), &ReportOptions::default())
                .accepted()
                .unwrap()
                .as_str(),
            seq
        );
    }
    for bad in ["A\u{FE00}", "\u{3402}\u{E0100}\u{E0100}"] {
        let ev = invis_only.evaluate_with_options(bad, full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected invisibles@1 Refuse on {bad:?}");
        };
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(RuleId::INVISIBLES_V1)
        );
    }
    let ev_trailing_mark = detached_only.evaluate_with_options(
        "\u{2018}\u{FE00}\u{0301}",
        full_budget(),
        &ReportOptions::default(),
    );
    let Outcome::Refuse(ref_trailing) = ev_trailing_mark.outcome() else {
        panic!("expected detached-marks@1 Refuse on trailing mark after variation sequence");
    };
    assert_eq!(
        ref_trailing.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::DETACHED_MARKS_V1)
    );

    // (d) Blank × trimming × min_limit.
    let label_trim_blank_min = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
        .action(RuleId::OUTER_WHITESPACE_V1, Action::Repair)
        .action(RuleId::BLANK_V1, Action::Reject)
        .limit(
            text_policy::Unit::Scalars,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();
    for emptied in ["   ", "\u{200B}"] {
        let ev = label_trim_blank_min.evaluate_with_options(
            emptied,
            full_budget(),
            &ReportOptions::default(),
        );
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!("expected MinLimitNotMet on {emptied:?}");
        };
        assert_eq!(
            refused.deciding_refusal().class(),
            RefusalClass::MinLimitNotMet
        );
    }
    let ev_braille = label_trim_blank_min.evaluate_with_options(
        " \u{2800} ",
        full_budget(),
        &ReportOptions::default(),
    );
    let Outcome::Refuse(refused_braille) = ev_braille.outcome() else {
        panic!("expected blank@1 Refuse on trimmed braille blank");
    };
    assert_eq!(
        refused_braille.deciding_refusal().target(),
        &DecidingTarget::Rule(RuleId::BLANK_V1)
    );
}

/// NFC can break the context that exempts a joiner after a virama, or a zero width space between
/// Southeast Asian letters: canonical reordering moves the context mark away, or canonical
/// composition absorbs it. Each input passes the same policy without NFC unchanged, so only the
/// output check after NFC refuses it. A pipeline that judged once before NFC would accept output
/// that the same policy refuses, or repairs again, when it is admitted a second time. The inputs
/// are the minimal counterexamples from an exhaustive search of strings up to four scalars.
#[test]
fn nfc_can_break_a_joiner_or_word_break_exemption_so_the_output_is_checked_again() {
    let custom = |repairs: &[RuleId], rejects: &[RuleId]| {
        unrestricted_policy(
            repairs
                .iter()
                .map(|&rule| (rule, Action::Repair))
                .chain(rejects.iter().map(|&rule| (rule, Action::Reject))),
        )
    };
    let field = |preset: PresetId| {
        let with_nfc = PolicyBuilder::new(Edition::U18_0_2026)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let without_nfc = with_nfc
            .clone()
            .into_builder()
            .action(RuleId::NON_NFC_V1, Action::Permit)
            .build()
            .unwrap();
        (with_nfc, without_nfc)
    };
    let invisible = (RefusalClass::Rule, RuleId::INVISIBLES_V1);
    let debris_again = (
        RefusalClass::RepairConflict(RepairConflictCause::StillMatches),
        RuleId::PASTE_DEBRIS_V1,
    );
    // A joiner after a virama: reordering puts a mark of a higher class after the virama, or
    // composition absorbs the Sinhala virama (U+0DD9 U+0DCA is U+0DDA).
    let virama: &[&str] = &[
        "\u{0301}\u{094D}\u{200D}",
        "\u{0303}\u{094D}\u{200D}",
        "\u{0308}\u{094D}\u{200D}",
        "\u{0316}\u{094D}\u{200D}",
        "\u{0344}\u{094D}\u{200D}",
        "\u{0345}\u{094D}\u{200D}",
        "\u{0E48}\u{094D}\u{200D}",
        "\u{0DD9}\u{0DCA}\u{200D}",
    ];
    // A zero width space before a Thai letter: reordering puts a mark without Thai in its script
    // extensions last, or composition absorbs U+0303, whose script extensions include Thai.
    let word_break: &[&str] = &[
        "a\u{0303}\u{200B}\u{0E01}",
        "e\u{0303}\u{200B}\u{0E01}",
        "\u{0301}\u{0E48}\u{200B}\u{0E01}",
        "\u{0308}\u{0E48}\u{200B}\u{0E01}",
        "\u{0316}\u{0E48}\u{200B}\u{0E01}",
        "\u{0344}\u{0E48}\u{200B}\u{0E01}",
        "\u{0345}\u{0E48}\u{200B}\u{0E01}",
        "\u{0345}\u{0303}\u{200B}\u{0E01}",
    ];

    let nfc_invisibles = custom(&[RuleId::NON_NFC_V1], &[RuleId::INVISIBLES_V1]);
    let invisibles = custom(&[], &[RuleId::INVISIBLES_V1]);
    let nfc_debris = custom(&[RuleId::PASTE_DEBRIS_V1, RuleId::NON_NFC_V1], &[]);
    let debris = custom(&[RuleId::PASTE_DEBRIS_V1], &[]);
    let (prose, prose_without_nfc) = field(PresetId::PROSE_V1);
    let (label, label_without_nfc) = field(PresetId::LABEL_V1);

    let mut cases: Vec<(&Policy, &Policy, &str, (RefusalClass, RuleId))> = Vec::new();
    for &input in virama.iter().chain(word_break) {
        cases.push((&nfc_invisibles, &invisibles, input, invisible));
    }
    for &input in word_break {
        cases.push((&nfc_debris, &debris, input, debris_again));
    }
    // The named fields refuse a leading mark, so these start with a letter.
    for input in [
        "\u{0915}\u{0301}\u{094D}\u{200D}",
        "\u{0915}\u{0301}\u{094D}\u{200C}\u{0915}",
        "\u{0D9A}\u{0DD9}\u{0DCA}\u{200D}",
        "\u{0E01}\u{0300}\u{0E48}\u{200B}\u{0E01}",
        "a\u{0303}\u{200B}\u{0E01}",
    ] {
        cases.push((&prose, &prose_without_nfc, input, invisible));
        cases.push((&label, &label_without_nfc, input, invisible));
    }

    for (with_nfc, without_nfc, input, (class, rule)) in cases {
        assert_eq!(
            without_nfc
                .evaluate_with_options(input, full_budget(), &ReportOptions::default())
                .accepted()
                .map(|accepted| accepted.as_str()),
            Some(input),
            "{input:?} should pass the candidate check unchanged"
        );
        let ev = with_nfc.evaluate_with_options(input, full_budget(), &ReportOptions::default());
        let Outcome::Refuse(refused) = ev.outcome() else {
            panic!(
                "{input:?} should be refused after NFC, got {:?}",
                ev.outcome()
            );
        };
        assert_eq!(refused.deciding_refusal().class(), class, "{input:?}");
        assert_eq!(
            refused.deciding_refusal().target(),
            &DecidingTarget::Rule(rule),
            "{input:?}"
        );
    }
}
