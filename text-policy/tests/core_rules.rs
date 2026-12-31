//! Consolidated `core` rule, pipeline, resource cap, and boundary tests.
#![forbid(unsafe_code)]
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

mod support {
    pub mod coordinates;
    pub mod replay;
}

use support::coordinates::Place;
use support::replay::Replay;

use std::collections::BTreeSet;
use std::ops::Range;

use bounded_unicode::Meter;
use text_policy::Edition;
use text_policy::inspection::{
    DetailRequest, FeatureKind, FeatureSelection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{
    Accepted, Action, Admission, Attribution, BuildError, CheckPoint, Class, ConflictCause,
    DecompositionTag, Direction, Input, LimitBounds, Location, MatchKind, OperationError, Options,
    PackId, PackSet, Policy, PolicyBuilder, PresetId, Reason, Refused, Repertoire, Resource,
    RuleId, Subject, Unit, WITNESSES,
};
use unicode_normalization::UnicodeNormalization;

const LINE_BREAKS: &[char] = &[
    '\n', '\x0B', '\x0C', '\r', '\u{0085}', '\u{2028}', '\u{2029}',
];
const HORIZONTAL: &[char] = &[
    '\t', ' ', '\u{00A0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
    '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}',
    '\u{3000}',
];
const LINE_END_SPACES: &[char] = &[
    '\t', ' ', '\u{00A0}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}',
    '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}', '\u{3000}',
];
const OUTER_WHITESPACE: &[char] = &[
    '\t', '\n', '\r', ' ', '\u{00A0}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
    '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}',
    '\u{3000}',
];

const ALL_REPAIRS: [RuleId; 15] = [
    RuleId::CR,
    RuleId::CONTROLS_EXCEPT_LF,
    RuleId::SOFT_HYPHENS,
    RuleId::DIRECTION_MARKS,
    RuleId::PASTE_DEBRIS,
    RuleId::WORD_JOINERS,
    RuleId::SPACE_VARIANTS,
    RuleId::IDEOGRAPHIC_SPACE,
    RuleId::HYPHEN_VARIANTS,
    RuleId::LINE_END_WHITESPACE,
    RuleId::OUTER_WHITESPACE,
    RuleId::REPEATED_SPACES,
    RuleId::LATIN_LIGATURES,
    RuleId::APOSTROPHE_VARIANTS,
    RuleId::NON_NFC,
];

/// A policy under `Edition::U18` with an unrestricted repertoire and these rule actions,
/// set in the order given.
fn unrestricted_policy(actions: impl IntoIterator<Item = (RuleId, Action)>) -> Policy {
    actions
        .into_iter()
        .fold(
            PolicyBuilder::new(Edition::U18).repertoire(Repertoire::unrestricted()),
            |builder, (rule, action)| builder.action(rule, action),
        )
        .build()
        .unwrap()
}

const FULL: Options = Options::for_max_input(1_048_576);

/// The smallest storage cap under which `admit` completes, searched up to `options`'s cap.
fn smallest_storage<T>(
    options: Options,
    admit: impl Fn(Options) -> Result<T, OperationError>,
) -> u64 {
    let (mut low, mut high) = (0, options.storage_bytes());
    while low < high {
        let mid = low + (high - low) / 2;
        if admit(options.with_storage_bytes(mid)).is_ok() {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    low
}

fn admit<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Admission<'a> {
    policy.admit(input, &FULL).unwrap()
}

/// Whether `policy` accepts `input` under [`FULL`].
fn passes<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> bool {
    matches!(admit(policy, input), Admission::Pass(_))
}

/// The text `policy` accepts, failing the test with the violations if it refuses.
fn accept<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Accepted<'a> {
    match admit(policy, input) {
        Admission::Pass(accepted) => accepted,
        Admission::Refuse(refused) => panic!("refused: {:?}", witnesses(&refused)),
    }
}

/// The refusal of `input` under `options`, failing the test if `policy` accepts it.
fn refuse_with<'a>(policy: &Policy, input: impl Into<Input<'a>>, options: &Options) -> Refused {
    match policy.admit(input, options).unwrap() {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("passed as {:?}", accepted.as_str()),
    }
}

/// The refusal of `input` under [`FULL`], keeping the refused text.
fn refuse<'a>(policy: &Policy, input: impl Into<Input<'a>>) -> Refused {
    refuse_with(policy, input, &FULL.with_diagnostic(true))
}

/// Each kept violation as `SUBJECT LOCATION`, such as `controls E[0,1)`. A repair conflict adds
/// its cause after the rule, and a limit its bound and actual length: `bytes:max=6:8 field`.
fn witnesses(refused: &Refused) -> Vec<String> {
    refused
        .violations()
        .iter()
        .map(|violation| {
            let subject = match *violation.reason() {
                Reason::InvalidEncoding(_) => "encoding".to_owned(),
                Reason::Rule { id, .. } => id.family().to_owned(),
                Reason::OutsideRepertoire { .. } => "repertoire".to_owned(),
                Reason::RepairConflict {
                    id,
                    cause: ConflictCause::StillMatches,
                } => format!("{} still-matches", id.family()),
                Reason::RepairConflict {
                    id,
                    cause: ConflictCause::ChangesGraphemeSegmentation,
                } => format!("{} segmentation", id.family()),
                Reason::Limit {
                    unit,
                    direction,
                    bound,
                    actual,
                } => format!("{}:{}={bound}:{actual}", unit.id(), direction.id()),
                other => panic!("unexpected reason: {other:?}"),
            };
            let span = |span: Range<usize>| format!("[{},{})", span.start, span.end);
            let location = match violation.location() {
                Location::Exact(exact) => format!("E{}", span(exact)),
                Location::Disjoint(spans) => {
                    format!("D{}", spans.iter().map(span).collect::<String>())
                }
                Location::Covering(covering) => format!("C{}", span(covering)),
                Location::WholeField => "field".to_owned(),
            };
            format!("{subject} {location}")
        })
        .collect()
}

/// Assert that `refused` fails `at` with violations of `rule` only, the first at `location` for
/// `kind`: what a policy rejecting `rule` alone reports.
fn assert_rule_refusal(
    refused: &Refused,
    at: CheckPoint,
    rule: RuleId,
    location: Place,
    kind: MatchKind,
    context: &str,
) {
    assert_eq!(refused.at(), at, "{context}");
    assert_eq!(
        refused.count(Subject::Rule(rule)),
        refused.total(),
        "{context}: {:?}",
        witnesses(refused)
    );
    let first = &refused.violations()[0];
    assert_eq!(Place::location(first.location()), location, "{context}");
    assert_eq!(
        first.reason(),
        &Reason::Rule { id: rule, kind },
        "{context}"
    );
}

fn exact(start: usize, end: usize) -> Place {
    Place::Exact(start..end)
}

/// Latin, Greek and Cyrillic.
fn european() -> PackSet {
    PackSet::new([
        PackId::LATIN_TEXT,
        PackId::GREEK_TEXT,
        PackId::CYRILLIC_TEXT,
    ])
    .unwrap()
}

fn scalar_kind(scalar: char) -> MatchKind {
    MatchKind::Scalar {
        scalar,
        classes: Edition::U18.classes(scalar),
    }
}

#[derive(Debug)]
enum MeterErr {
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
}

fn clusters(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    Edition::U18
        .unicode()
        .grapheme_clusters(text, true, |start, cluster| {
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
            .find(|(_, c)| LINE_END_SPACES.contains(c))
        else {
            return false;
        };
        // A U+00A0 directly before a combining mark is the mark's base, not whitespace.
        if is_mark_base(body, last.start + at) {
            return false;
        }
        let end = last.start + at + scalar.len_utf8();
        if end == body.len() {
            return false;
        }
        let start = body[..end].trim_end_matches(LINE_END_SPACES).len();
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
        let start = body.trim_end_matches(LINE_END_SPACES).len();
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
    let edition = Edition::U18.unicode();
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
    let next_ok = rest.chars().find(|&ch| ch != '\u{2060}').is_some_and(|ch| {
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
        // A U+FEFF is debris only where it starts the text.
        let signature = ch == '\u{FEFF}' && at == 0;
        let is_match = match ch {
            '\u{2060}' => true,
            '\u{FEFF}' => signature,
            '\u{200B}' => !is_se_asian_zwsp_context(prev, chars.as_str()),
            _ => false,
        };
        if is_match {
            out.push(at..at + ch.len_utf8());
        }
        if ch != '\u{2060}' && !signature {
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

/// Whether the scalar at byte `at` of `input` is a U+00A0 directly before a combining mark: that
/// mark's base, which no whitespace rule rewrites.
fn is_mark_base(input: &str, at: usize) -> bool {
    input[at..].starts_with('\u{00A0}')
        && input[at + 2..]
            .chars()
            .next()
            .is_some_and(|next| Edition::U18.unicode().is_mark(next))
}

/// The width spaces, and each U+00A0 that is no combining mark's base.
fn independent_space_variants(input: &str) -> Vec<Range<usize>> {
    input
        .char_indices()
        .filter(|&(at, c)| {
            matches!(
                c,
                '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
            ) && !is_mark_base(input, at)
        })
        .map(|(at, c)| at..at + c.len_utf8())
        .collect()
}

/// Each U+3000 that `ideographic-space` reports outside CJK text.
fn independent_ideographic_spaces(input: &str) -> Vec<Range<usize>> {
    inspected_matches(RuleId::IDEOGRAPHIC_SPACE, input)
        .into_iter()
        .map(|(span, _)| span)
        .collect()
}

/// The initial and final runs of edge whitespace; a U+00A0 directly before a combining mark ends
/// the initial run.
fn independent_outer_whitespace(input: &str) -> Vec<Range<usize>> {
    let white_space = |c| OUTER_WHITESPACE.contains(&c);
    let mut start = input.len() - input.trim_start_matches(white_space).len();
    if let Some((at, _)) = input[..start].char_indices().last()
        && is_mark_base(input, at)
    {
        start = at;
    }
    let end = input.trim_end_matches(white_space).len().max(start);
    [0..start, end..input.len()]
        .into_iter()
        .filter(|r| !r.is_empty())
        .collect()
}

/// Each U+00B4 or U+1FFD between two letters: the scalar after it is a letter, and so is the
/// nearest scalar before it that is not a combining mark.
fn independent_apostrophes(input: &str) -> Vec<Range<usize>> {
    let letter = |c: char| {
        matches!(
            Edition::U18.unicode().major_category(c),
            bounded_unicode::MajorCategory::Letter
        )
    };
    let mark = |c: char| Edition::U18.unicode().is_mark(c);
    input
        .char_indices()
        .filter(|&(at, c)| {
            matches!(c, '\u{00B4}' | '\u{1FFD}')
                && input[..at]
                    .chars()
                    .rev()
                    .find(|&b| !mark(b))
                    .is_some_and(letter)
                && input[at + c.len_utf8()..]
                    .chars()
                    .next()
                    .is_some_and(letter)
        })
        .map(|(at, c)| at..at + c.len_utf8())
        .collect()
}

fn independent_rule_matches(rule: RuleId, input: &str) -> Vec<(Range<usize>, MatchKind)> {
    let scalar_findings = |pred: fn(char) -> bool| -> Vec<(Range<usize>, MatchKind)> {
        input
            .char_indices()
            .filter(|&(_, ch)| pred(ch))
            .map(|(at, ch)| (at..at + ch.len_utf8(), scalar_kind(ch)))
            .collect()
    };

    if rule == RuleId::CR {
        return independent_cr_matches(input)
            .into_iter()
            .map(|r| {
                let kind = if r.len() == 2 {
                    MatchKind::CrLf
                } else {
                    MatchKind::Cr
                };
                (r, kind)
            })
            .collect();
    }
    if rule == RuleId::LINE_BREAKS {
        let mut out = Vec::new();
        let mut i = 0;
        let bytes = input.as_bytes();
        while i < bytes.len() {
            let ch = input[i..].chars().next().unwrap();
            if ch == '\r' && bytes.get(i + 1) == Some(&b'\n') {
                out.push((i..i + 2, MatchKind::CrLf));
                i += 2;
            } else if ch == '\r' {
                out.push((i..i + 1, MatchKind::Cr));
                i += 1;
            } else if LINE_BREAKS.contains(&ch) {
                out.push((i..i + ch.len_utf8(), MatchKind::HardBreak { scalar: ch }));
                i += ch.len_utf8();
            } else {
                i += ch.len_utf8();
            }
        }
        return out;
    }
    if rule == RuleId::PASTE_DEBRIS {
        return independent_paste_debris_matches(input)
            .into_iter()
            .map(|r| {
                let ch = input[r.clone()].chars().next().unwrap();
                (r, scalar_kind(ch))
            })
            .collect();
    }
    if rule == RuleId::SPACE_VARIANTS {
        return independent_space_variants(input)
            .into_iter()
            .map(|r| {
                let ch = input[r.clone()].chars().next().unwrap();
                (r, scalar_kind(ch))
            })
            .collect();
    }
    if rule == RuleId::IDEOGRAPHIC_SPACE {
        return independent_ideographic_spaces(input)
            .into_iter()
            .map(|r| (r, MatchKind::IdeographicSpaceContext))
            .collect();
    }
    if rule == RuleId::HYPHEN_VARIANTS {
        return scalar_findings(|c| matches!(c, '\u{2010}' | '\u{2011}'));
    }
    if rule == RuleId::APOSTROPHE_VARIANTS {
        return independent_apostrophes(input)
            .into_iter()
            .map(|r| {
                let ch = input[r.clone()].chars().next().unwrap();
                (r, scalar_kind(ch))
            })
            .collect();
    }
    if rule == RuleId::SOFT_HYPHENS {
        return scalar_findings(|c| c == '\u{00AD}');
    }
    if rule == RuleId::LINE_END_WHITESPACE {
        return independent_line_ends(input)
            .into_iter()
            .map(|r| (r, MatchKind::LineEndWhitespace))
            .collect();
    }
    if rule == RuleId::OUTER_WHITESPACE {
        return independent_outer_whitespace(input)
            .into_iter()
            .map(|r| (r, MatchKind::OuterWhitespace))
            .collect();
    }
    if rule == RuleId::REPEATED_SPACES {
        // A U+00A0 that is a combining mark's base belongs to no run.
        let in_run = |at: usize, c: char| HORIZONTAL.contains(&c) && !is_mark_base(input, at);
        let scalars: Vec<_> = input.char_indices().collect();
        return scalars
            .chunk_by(|&(a_at, a), &(b_at, b)| in_run(a_at, a) == in_run(b_at, b))
            .filter_map(|run| {
                let &(start, first) = run.first()?;
                let &(last, scalar) = run.last()?;
                (run.len() >= 2 && in_run(start, first))
                    .then_some((start..last + scalar.len_utf8(), MatchKind::RepeatedSpaces))
            })
            .collect();
    }
    if rule == RuleId::CONTROLS {
        return scalar_findings(|c| Edition::U18.classes(c).contains(Class::Control));
    }
    if rule == RuleId::SOURCE_CONTROLS {
        // As controls-except-tab-lf, less each form feed that is its line's only character.
        let lines: Vec<Range<usize>> = {
            let mut lines = Vec::new();
            let mut start = 0;
            for (at, ch) in input.char_indices() {
                if ch == '\n' {
                    lines.push(start..at);
                    start = at + 1;
                }
            }
            lines.push(start..input.len());
            lines
        };
        let alone = |at: usize| {
            lines.iter().any(|line| {
                let text = &input[line.clone()];
                line.start == at && (text == "\u{000C}" || text == "\u{000C}\r")
            })
        };
        return independent_rule_matches(RuleId::CONTROLS_EXCEPT_TAB_LF, input)
            .into_iter()
            .filter(|(range, _)| !(input[range.clone()] == *"\u{000C}" && alone(range.start)))
            .collect();
    }
    if rule == RuleId::CONTROLS_EXCEPT_TAB_LF {
        let mut out = Vec::new();
        let mut i = 0;
        let bytes = input.as_bytes();
        while i < bytes.len() {
            let ch = input[i..].chars().next().unwrap();
            if ch == '\r' && bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
            if Edition::U18.classes(ch).contains(Class::Control) && !matches!(ch, '\t' | '\n') {
                out.push((i..i + ch.len_utf8(), scalar_kind(ch)));
            }
            i += ch.len_utf8();
        }
        return out;
    }
    if rule == RuleId::DIRECTION_OVERRIDES {
        return scalar_findings(|c| {
            Edition::U18.classes(c).contains(Class::BidiControl)
                && !matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}')
        });
    }
    if rule == RuleId::DIRECTION_MARKS {
        return scalar_findings(|c| matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}'));
    }
    if rule == RuleId::OBJECT_REPLACEMENTS {
        return scalar_findings(|c| c == '\u{FFFC}');
    }
    if rule == RuleId::BLANK_SUBSTITUTES {
        // The blank glyphs, by the writing that uses each: Braille, Egyptian hieroglyphs and
        // musical notation.
        #[derive(Clone, Copy, PartialEq)]
        enum Writing {
            Braille,
            Egyptian,
            Music,
        }
        let writing = |c: char| match c {
            '\u{2800}' => Some(Writing::Braille),
            '\u{13441}' | '\u{13442}' => Some(Writing::Egyptian),
            '\u{1D159}' => Some(Writing::Music),
            _ => None,
        };
        let beside = |w: Writing, c: Option<&(usize, char)>| {
            c.is_some_and(|&(_, c)| match w {
                Writing::Braille => ('\u{2801}'..='\u{28FF}').contains(&c),
                Writing::Egyptian => matches!(
                    c,
                    '\u{13000}'..='\u{1342F}' | '\u{13443}'..='\u{13446}' | '\u{13460}'..='\u{143FF}'
                ),
                Writing::Music => false,
            })
        };
        let scalars: Vec<_> = input.char_indices().collect();
        let mut out = Vec::new();
        let mut index = 0;
        while index < scalars.len() {
            let Some(w) = writing(scalars[index].1) else {
                index += 1;
                continue;
            };
            let mut end = index + 1;
            while w != Writing::Music && end < scalars.len() && writing(scalars[end].1) == Some(w) {
                end += 1;
            }
            let before = index.checked_sub(1).and_then(|i| scalars.get(i));
            let after = scalars.get(end);
            let used = if w == Writing::Music {
                after.is_some_and(|&(_, c)| unicode_normalization::char::is_combining_mark(c))
            } else {
                beside(w, before) || beside(w, after)
            };
            if !used {
                out.extend(
                    scalars[index..end]
                        .iter()
                        .map(|&(at, c)| (at..at + c.len_utf8(), scalar_kind(c))),
                );
            }
            index = end;
        }
        return out;
    }
    if rule == RuleId::PRIVATE_USE {
        return scalar_findings(|c| Edition::U18.classes(c).contains(Class::PrivateUse));
    }
    if rule == RuleId::UNASSIGNED {
        return scalar_findings(|c| {
            let cl = Edition::U18.classes(c);
            cl.contains(Class::Unassigned) || cl.contains(Class::Noncharacter)
        });
    }
    if rule == RuleId::NON_NFC {
        let nfc: String = input.nfc().collect();
        if nfc == input {
            return Vec::new();
        }
        let mut out = Vec::new();
        Edition::U18
            .unicode()
            .normalization_changes(input, true, &mut NoopMeter, |change, _| {
                let start = change.start();
                out.push((start..start + change.source().len(), MatchKind::NonNfc));
                Ok(())
            })
            .unwrap();
        return out;
    }

    // Complex Unicode-table matchers are probed in isolation, through inspection, so the
    // multi-pass pipeline, the stages, conflicts, NFC boundaries, and limits remain independent
    // of the compiled matcher plan.
    inspected_matches(rule, input)
}

/// The matches of `rule` on `input` that inspection reports.
fn inspected_matches(rule: RuleId, input: &str) -> Vec<(Range<usize>, MatchKind)> {
    let request = InspectionRequest::new(Edition::U18)
        .unwrap()
        .features(FeatureSelection::PROPERTIES.with_rule(rule))
        .detail(DetailRequest::NONE.occurrences(usize::MAX, usize::MAX));
    let InspectionOutcome::Complete(inspection) = inspect(input, &request, &FULL).unwrap() else {
        panic!("{input:?} is valid UTF-8");
    };
    let occurrences = inspection.occurrences();
    assert!(!occurrences.is_truncated());
    occurrences
        .items()
        .iter()
        .filter(|occurrence| occurrence.feature() == FeatureKind::Rule(rule))
        .map(|occurrence| (occurrence.location(), occurrence.kind().unwrap()))
        .collect()
}

/// The number of matches of the repertoire of `packs` alone on `input`: the violations of a
/// policy with that repertoire and no rules.
fn repertoire_matches(policy: &Policy, packs: &PackSet, input: &str) -> u64 {
    let mut builder = PolicyBuilder::new(Edition::U18).repertoire(Repertoire::packs(*packs));
    // Mirror active rules as Reject so conditional delegation matches `policy` without mutating
    // `input` via preliminary repairs.
    for (rule, _) in policy.rules() {
        builder = builder.action(rule, Action::Reject);
    }
    let single = builder.build().unwrap();
    match admit(&single, input) {
        Admission::Pass(_) => 0,
        Admission::Refuse(refused) => {
            assert_eq!(refused.at(), CheckPoint::Candidate);
            refused.count(Subject::Repertoire)
        }
    }
}

struct ReferenceField {
    candidate: String,
    boundaries: Vec<Option<usize>>,
}

/// What the reference admits: the accepted text, or the stage that fails first with every
/// subject that has violations there, in catalogue order, and their number where the reference
/// counts them. It counts every match of a rule, the repertoire and each limit; it does not count
/// the grapheme conflicts of a repair.
#[derive(Debug, PartialEq, Eq)]
enum RefOutcome {
    Pass(String),
    Refuse {
        at: CheckPoint,
        subjects: Vec<(Subject, Option<u64>)>,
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

    /// Apply `rule`'s repair, or fail its stage when it would change grapheme boundaries.
    fn repair(&mut self, rule: RuleId) -> Result<(), CheckPoint> {
        let input = &self.candidate;
        let edits: Vec<Range<usize>> = if rule == RuleId::NON_NFC {
            independent_rule_matches(RuleId::NON_NFC, input)
                .into_iter()
                .map(|(r, _)| r)
                .collect()
        } else if rule == RuleId::CR {
            independent_cr_matches(input)
        } else if rule == RuleId::CONTROLS_EXCEPT_LF {
            independent_scalar_matches(input, |c| c == '\t')
        } else if rule == RuleId::REPEATED_SPACES {
            // Only runs of tabs and space separators other than U+1680 are rewritten.
            independent_rule_matches(RuleId::REPEATED_SPACES, input)
                .into_iter()
                .map(|(r, _)| r)
                .filter(|r| {
                    input[r.clone()].chars().all(|c| {
                        c == '\t'
                            || (c != '\u{1680}'
                                && Edition::U18.unicode().major_category(c)
                                    == bounded_unicode::MajorCategory::Separator
                                && !LINE_BREAKS.contains(&c))
                    })
                })
                .collect()
        } else if rule == RuleId::PASTE_DEBRIS {
            independent_paste_debris_matches(input)
        } else if rule == RuleId::DIRECTION_MARKS {
            independent_scalar_matches(input, |c| matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}'))
        } else if rule == RuleId::SPACE_VARIANTS {
            independent_space_variants(input)
        } else if rule == RuleId::IDEOGRAPHIC_SPACE {
            independent_ideographic_spaces(input)
        } else if rule == RuleId::HYPHEN_VARIANTS {
            independent_scalar_matches(input, |c| matches!(c, '\u{2010}' | '\u{2011}'))
        } else if rule == RuleId::SOFT_HYPHENS {
            independent_scalar_matches(input, |c| c == '\u{00AD}')
        } else if rule == RuleId::LINE_END_WHITESPACE {
            independent_line_ends(input)
        } else if rule == RuleId::OUTER_WHITESPACE {
            independent_outer_whitespace(input)
        } else {
            panic!("unexpected repair rule: {rule}");
        };

        if rule == RuleId::LINE_END_WHITESPACE && line_end_marks_conflict(input) {
            return Err(CheckPoint::Repair(rule));
        }

        let mut next = String::new();
        let mut offsets = vec![None; input.len() + 1];
        let mut end = 0;
        let mut unchanged = Vec::new();
        let (mut original_end, mut revised_end) = (0, 0);

        for edit_span in &edits {
            let replacement = if rule == RuleId::CR {
                "\n".to_owned()
            } else if rule == RuleId::SPACE_VARIANTS
                || rule == RuleId::IDEOGRAPHIC_SPACE
                || rule == RuleId::CONTROLS_EXCEPT_LF
            {
                " ".to_owned()
            } else if rule == RuleId::REPEATED_SPACES {
                if input[edit_span.clone()].chars().all(|c| c == '\u{3000}') {
                    "\u{3000}".to_owned()
                } else {
                    " ".to_owned()
                }
            } else if rule == RuleId::HYPHEN_VARIANTS {
                "-".to_owned()
            } else if rule == RuleId::NON_NFC {
                input[edit_span.clone()].nfc().collect()
            } else {
                String::new()
            };
            unchanged.push((original_end..edit_span.start, revised_end));
            revised_end += edit_span.start - original_end + replacement.len();
            original_end = edit_span.end;

            let (prefix, suffix) = if rule == RuleId::NON_NFC {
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
                return Err(CheckPoint::Repair(rule));
            }
        }
        for boundary in &mut self.boundaries {
            *boundary = boundary.and_then(|old| offsets[old]);
        }
        self.candidate = next;
        Ok(())
    }
}

/// What `policy` admits for `input`, computed independently of the compiled plan: the
/// preliminary repairs in fixed order, the candidate check, NFC, then the output check with the
/// repair postconditions and every length limit. A stage that fails reports every subject with
/// violations there.
fn reference_admit(policy: &Policy, input: &str) -> RefOutcome {
    let mut field = ReferenceField::new(input);
    let has_repair = |r: RuleId| policy.action(r) == Action::Repair;
    let has_reject = |r: RuleId| policy.action(r) == Action::Reject;

    for rule in [
        RuleId::CR,
        RuleId::CONTROLS_EXCEPT_LF,
        RuleId::SOFT_HYPHENS,
        RuleId::PASTE_DEBRIS,
        RuleId::SPACE_VARIANTS,
        RuleId::IDEOGRAPHIC_SPACE,
        RuleId::HYPHEN_VARIANTS,
        RuleId::LINE_END_WHITESPACE,
        RuleId::OUTER_WHITESPACE,
        RuleId::REPEATED_SPACES,
    ] {
        if has_repair(rule)
            && let Err(at) = field.repair(rule)
        {
            return RefOutcome::Refuse {
                at,
                subjects: vec![(Subject::Rule(rule), None)],
            };
        }
    }

    // The rules and repertoire a stage checks that match `text`, in catalogue order, with the
    // repertoire just before `mixed-script-words`.
    let matches = |text: &str, include_repairs: bool| -> Vec<(Subject, Option<u64>)> {
        let mut found = Vec::new();
        for &rule in RuleId::ALL {
            if rule == RuleId::MIXED_SCRIPT_WORDS
                && let Some(packs) = policy.repertoire().pack_set()
            {
                let count = repertoire_matches(policy, packs, text);
                if count > 0 {
                    found.push((Subject::Repertoire, Some(count)));
                }
            }
            // `controls-except-lf` repairs only tabs, so its other matches refuse at the
            // candidate where it repairs.
            let partial = rule == RuleId::CONTROLS_EXCEPT_LF && has_repair(rule);
            if has_reject(rule) || partial || (include_repairs && has_repair(rule)) {
                let count = independent_rule_matches(rule, text).len() as u64;
                if count > 0 {
                    found.push((Subject::Rule(rule), Some(count)));
                }
            }
        }
        found
    };

    let candidate = matches(&field.candidate, false);
    if !candidate.is_empty() {
        return RefOutcome::Refuse {
            at: CheckPoint::Candidate,
            subjects: candidate,
        };
    }

    if has_repair(RuleId::NON_NFC) {
        field
            .repair(RuleId::NON_NFC)
            .unwrap_or_else(|_| panic!("NFC changed grapheme boundaries in {input:?}"));
    }

    let mut output = matches(&field.candidate, true);
    let text = &field.candidate;
    let counts = [
        (Unit::Bytes, text.len() as u64),
        (Unit::Scalars, text.chars().count() as u64),
        (Unit::Utf16Units, text.encode_utf16().count() as u64),
        (Unit::Graphemes, clusters(text).len() as u64),
    ];
    for (unit, actual) in counts {
        if let Some(max) = policy.limit(unit).max
            && actual > max
        {
            let subject = Subject::Limit {
                unit,
                direction: Direction::Max,
            };
            output.push((subject, Some(1)));
        }
    }
    for (unit, actual) in counts {
        if let Some(min) = policy.limit(unit).min
            && actual < min
        {
            let subject = Subject::Limit {
                unit,
                direction: Direction::Min,
            };
            output.push((subject, Some(1)));
        }
    }
    if output.is_empty() {
        RefOutcome::Pass(field.candidate)
    } else {
        RefOutcome::Refuse {
            at: CheckPoint::Output,
            subjects: output,
        }
    }
}

#[test]
fn reference_single_field_matches_compiled_evaluator() {
    let policies = vec![
        PolicyBuilder::new(Edition::U18)
            .preset(PresetId::PROSE)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: None,
                    max: Some(16),
                },
            )
            .build()
            .unwrap(),
        PolicyBuilder::new(Edition::U18)
            .preset(PresetId::LABEL)
            .repertoire(Repertoire::packs(european()))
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
        PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::CR, Action::Repair)
            .action(RuleId::SOFT_HYPHENS, Action::Repair)
            .action(RuleId::PASTE_DEBRIS, Action::Repair)
            .action(RuleId::SPACE_VARIANTS, Action::Repair)
            .action(RuleId::HYPHEN_VARIANTS, Action::Repair)
            .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
            .action(RuleId::OUTER_WHITESPACE, Action::Repair)
            .action(RuleId::NON_NFC, Action::Repair)
            .action(RuleId::TAG_PAYLOADS, Action::Reject)
            .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
            .action(RuleId::INVISIBLES, Action::Reject)
            .action(RuleId::CONTROLS, Action::Reject)
            .action(RuleId::STYLED_ALPHANUMERICS, Action::Reject)
            .action(RuleId::REPEATED_SPACES, Action::Reject)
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
        PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(PackId::EAST_ASIAN_TEXT.into()))
            .action(RuleId::SPACE_VARIANTS, Action::Repair)
            .action(RuleId::NON_NFC, Action::Repair)
            .action(RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject)
            .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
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

    for policy in policies {
        for input in &inputs {
            let expected = reference_admit(&policy, input);
            let actual = match admit(&policy, *input) {
                Admission::Pass(accepted) => RefOutcome::Pass(accepted.as_str().to_owned()),
                Admission::Refuse(refused) => {
                    let counted = !matches!(refused.at(), CheckPoint::Repair(_));
                    RefOutcome::Refuse {
                        at: refused.at(),
                        subjects: refused
                            .counts()
                            .map(|(subject, count)| (subject, counted.then_some(count)))
                            .collect(),
                    }
                }
            };
            assert_eq!(actual, expected, "policy={policy:?}, input={input:?}");
        }
    }
}

#[test]
fn violations_follow_source_position_and_catalogue_order_not_builder_order() {
    for rules in [
        [RuleId::OUTER_WHITESPACE, RuleId::HYPHEN_VARIANTS],
        [RuleId::HYPHEN_VARIANTS, RuleId::OUTER_WHITESPACE],
    ] {
        let profile = unrestricted_policy(rules.map(|rule| (rule, Action::Reject)));
        let refused = refuse(&profile, " \u{2011}");
        assert_eq!(refused.at(), CheckPoint::Candidate);
        assert_eq!(
            witnesses(&refused),
            ["outer-whitespace E[0,1)", "hyphen-variants E[1,4)"]
        );
    }

    for rules in [
        [RuleId::CONTROLS, RuleId::DIRECTION_OVERRIDES],
        [RuleId::DIRECTION_OVERRIDES, RuleId::CONTROLS],
    ] {
        let profile = unrestricted_policy(rules.map(|rule| (rule, Action::Reject)));
        let refused = refuse(&profile, "\0\u{202E}x");
        assert_eq!(refused.at(), CheckPoint::Candidate);
        assert_eq!(
            witnesses(&refused),
            ["controls E[0,1)", "direction-overrides E[1,4)"]
        );
    }
}

#[test]
fn a_run_refusal_is_the_same_beside_a_later_matcher() {
    let tail = " ".repeat(1_000);
    let marks = "\u{0301}".repeat(1_000);
    let latin = Repertoire::packs(PackId::LATIN_TEXT.into());

    let cases = [
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::OUTER_WHITESPACE, Action::Reject)
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::OUTER_WHITESPACE, Action::Reject)
                .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
                .build()
                .unwrap(),
            format!("{tail}p\u{0430}"),
            Subject::Rule(RuleId::OUTER_WHITESPACE),
        ),
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::REPEATED_SPACES, Action::Reject)
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::REPEATED_SPACES, Action::Reject)
                .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
                .build()
                .unwrap(),
            format!("a{tail}p\u{0430}"),
            Subject::Rule(RuleId::REPEATED_SPACES),
        ),
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(latin.clone())
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18)
                .repertoire(latin.clone())
                .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
                .build()
                .unwrap(),
            format!("{marks}a"),
            Subject::Repertoire,
        ),
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(latin.clone())
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18)
                .repertoire(latin)
                .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
                .build()
                .unwrap(),
            format!("a{marks}b"),
            Subject::Repertoire,
        ),
        (
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
                .build()
                .unwrap(),
            PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
                .build()
                .unwrap(),
            format!("p\u{0430}{marks}b"),
            Subject::Rule(RuleId::MIXED_SCRIPT_WORDS),
        ),
    ];

    for (only_policy, both_policy, input, subject) in cases {
        // The run's matcher alone refuses on `subject`, first at an exact span.
        let only = refuse(&only_policy, input.as_str());
        let first = &only.violations()[0];
        assert_eq!(first.reason().subject(), subject, "{subject:?}");
        assert!(
            matches!(first.location(), Location::Exact(_)),
            "{subject:?}"
        );

        // Beside mixed-script-words the run's violations are the same, at the same stage.
        let both = refuse(&both_policy, input.as_str());
        assert_eq!(both.at(), only.at(), "{subject:?}");
        for (counted, count) in only.counts() {
            assert_eq!(both.count(counted), count, "{subject:?}: {counted:?}");
        }
        assert_eq!(
            both.violations()
                .iter()
                .find(|violation| violation.reason().subject() == subject),
            Some(first),
            "{subject:?}"
        );
    }
}

#[test]
fn nfc_reject_and_repair_fit_a_long_combining_run_in_default_storage() {
    let input = "\u{0301}".repeat(100_000);
    let defaults = Options::for_max_input(input.len() as u64);

    for action in [Action::Reject, Action::Repair] {
        let profile = unrestricted_policy([(RuleId::NON_NFC, action)]);
        let admit = |options: Options| profile.admit(Input::str(&input), &options);

        // The already-NFC run passes under the default caps.
        let admission = admit(defaults).unwrap();
        let Admission::Pass(acc) = &admission else {
            panic!("expected Pass on already-NFC combining run, got {admission:?}");
        };
        assert_eq!(acc.as_str(), input);
        assert!(acc.repairs().is_empty());

        // Normalization needs storage; one byte less than it needs refuses with no result.
        let needed = smallest_storage(defaults, admit);
        assert!(needed > 0, "{action:?}");
        assert!(needed < defaults.storage_bytes(), "{action:?}");
        assert_eq!(
            admit(defaults.with_storage_bytes(needed)).unwrap(),
            admission
        );
        assert_eq!(
            admit(defaults.with_storage_bytes(needed - 1)),
            Err(OperationError::Capacity {
                resource: Resource::Storage,
                limit: needed - 1,
            })
        );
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
        (RuleId::NON_NFC, expanding.as_str(), 1u64),
        (RuleId::NON_NFC, generated.as_str(), 8u64),
        (RuleId::CR, "\ra\r", 2u64),
        (RuleId::SOFT_HYPHENS, "a\u{00AD}bc\u{00AD}", 2u64),
        (RuleId::PASTE_DEBRIS, "\u{FEFF}a\u{2060}bc", 2u64),
        (RuleId::SPACE_VARIANTS, "\u{00A0}abc\u{2003}", 3u64),
        (RuleId::HYPHEN_VARIANTS, "\u{2010}abc\u{2011}", 3u64),
        (RuleId::LINE_END_WHITESPACE, "a \nb ", 2u64),
        (RuleId::OUTER_WHITESPACE, " abc ", 2u64),
    ];

    for (rule, input, cap) in cases {
        let profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Repair)
            .build()
            .unwrap();

        let options = Options::for_max_input(input.len() as u64).with_output_bytes(cap);
        assert_eq!(
            profile.admit(Input::str(input), &options),
            Err(OperationError::Capacity {
                resource: Resource::Output,
                limit: cap,
            }),
            "{rule}"
        );
    }
}

#[test]
fn decision_monotonicity_across_input_output_and_storage_caps() {
    let profile = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .limit(
            Unit::Bytes,
            LimitBounds {
                min: None,
                max: Some(8),
            },
        )
        .build()
        .unwrap();

    for input in [
        "ok",
        "e\u{0301}\r ",
        "a\u{202E}b",
        "a \u{0301}\n",
        "123456789",
    ] {
        let input_caps = [0u64, 1, 2, 4, input.len() as u64, 64];
        let output_caps = [0u64, 1, 4, input.len() as u64, 64];
        let storage_caps = [0u64, 128, 512, 2048, 8192, 65_536];

        // Every call that finishes gives this same admission: the decision, the accepted text
        // and its ledger, or the same violations at the same stage.
        let mut expected_final: Option<Admission<'_>> = None;
        let mut decided =
            vec![vec![vec![false; storage_caps.len()]; output_caps.len()]; input_caps.len()];

        for (ii, &ib) in input_caps.iter().enumerate() {
            for (oi, &ob) in output_caps.iter().enumerate() {
                for (si, &st) in storage_caps.iter().enumerate() {
                    let options = Options::for_max_input(ib)
                        .with_output_bytes(ob)
                        .with_storage_bytes(st);
                    let admission = profile.admit(Input::utf8_bytes(input.as_bytes()), &options);
                    let is_decided = match admission {
                        Err(err) => {
                            assert!(
                                matches!(
                                    err,
                                    OperationError::InputTooLarge { limit, .. } if limit == ib
                                ) || err
                                    == OperationError::Capacity {
                                        resource: Resource::Output,
                                        limit: ob,
                                    }
                                    || err
                                        == OperationError::Capacity {
                                            resource: Resource::Storage,
                                            limit: st,
                                        },
                                "{input:?} at {options:?}: {err}"
                            );
                            false
                        }
                        Ok(admission) => {
                            if let Some(prev) = &expected_final {
                                assert_eq!(prev, &admission, "{input:?} at {options:?}");
                            } else {
                                expected_final = Some(admission);
                            }
                            true
                        }
                    };
                    let prev_decided = (ii > 0 && decided[ii - 1][oi][si])
                        || (oi > 0 && decided[ii][oi - 1][si])
                        || (si > 0 && decided[ii][oi][si - 1]);
                    assert!(
                        is_decided || !prev_decided,
                        "monotonicity regression for {input:?} at {options:?}"
                    );
                    decided[ii][oi][si] = is_decided;
                }
            }
        }
        assert!(decided[input_caps.len() - 1][output_caps.len() - 1][storage_caps.len() - 1]);
    }
}

#[test]
fn all_units_measure_the_final_output() {
    // Repaired "e\u{0301} 😀\r\n" -> "é 😀\n": 8 bytes, 4 scalars, 5 utf16, 4 graphemes.
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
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
    let refused = refuse(&profile, "e\u{0301} 😀\r\n");
    assert_eq!(refused.at(), CheckPoint::Output);
    assert_eq!(
        witnesses(&refused),
        [
            "bytes:max=6:8 field",
            "scalars:max=3:4 field",
            "utf16:max=3:5 field",
            "graphemes:max=2:4 field",
        ]
    );
    assert_eq!(refused.diagnostic().unwrap().text(), "\u{E9} 😀\n");
}

#[test]
fn mandatory_refusal_evidence_precedes_optional_reporting() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::DIRECTION_OVERRIDES, Action::Reject)
        .build()
        .unwrap();

    let input = "\r\u{202E}";
    let full = refuse(&profile, input);
    assert_eq!(full.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&full), ["direction-overrides E[1,4)"]);
    assert_eq!(full.diagnostic().unwrap().text(), "\n\u{202E}");

    // At the smallest storage cap that decides without the refused text, asking for it changes
    // neither the refusal nor completion: the refused text draws on no storage.
    let options = Options::for_max_input(16);
    let needed = smallest_storage(options, |options| profile.admit(input, &options));
    let without = refuse_with(&profile, input, &options.with_storage_bytes(needed));
    assert_eq!(without.diagnostic(), None);
    assert_eq!(without.violations(), full.violations());
    let with = options.with_storage_bytes(needed).with_diagnostic(true);
    assert_eq!(refuse_with(&profile, input, &with), full);
}

/// An accent between two letters is an apostrophe, marks on the first letter included; at a
/// word start, after a space, alone or before a mark it is the accent itself.
#[test]
fn apostrophe_variants_repairs_an_accent_only_between_two_letters() {
    let repair = unrestricted_policy([(RuleId::APOSTROPHE_VARIANTS, Action::Repair)]);
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    for (input, accepted) in [
        ("don\u{00B4}t", "don\u{2019}t"),
        ("it\u{00B4}s l\u{00B4}homme", "it\u{2019}s l\u{2019}homme"),
        // A mark on the first letter is part of it, before NFC as after.
        ("e\u{0301}\u{00B4}s", "e\u{0301}\u{2019}s"),
        // U+1FFD is U+00B4 under NFC.
        ("don\u{1FFD}t", "don\u{2019}t"),
        ("\u{0434}\u{00B4}\u{0430}", "\u{0434}\u{2019}\u{0430}"),
    ] {
        assert_eq!(accept(&repair, input).as_str(), accepted, "{input:?}");
        let label_accepted = accept(&label, input);
        assert_eq!(
            label_accepted.as_str(),
            accepted.nfc().collect::<String>(),
            "{input:?}"
        );
        assert!(
            label_accepted
                .repairs()
                .iter()
                .any(|record| record.rule() == RuleId::APOSTROPHE_VARIANTS),
            "{input:?}"
        );
    }
    for input in [
        "\u{00B4}a",
        "a \u{00B4}",
        "a\u{00B4}",
        "\u{00B4}",
        "a \u{00B4} b",
        "a\u{00B4}\u{00B4}b",
        "a\u{00B4}1",
        "1\u{00B4}a",
        "a\u{00B4}\u{0301}b",
        "a\u{200D}\u{00B4}b",
        "`a\u{02BC}b",
    ] {
        assert_eq!(independent_apostrophes(input), [], "{input:?}");
        assert_eq!(accept(&repair, input).as_str(), input, "{input:?}");
    }
    let reject = unrestricted_policy([(RuleId::APOSTROPHE_VARIANTS, Action::Reject)]);
    assert_eq!(
        witnesses(&refuse(&reject, "it\u{00B4}s")),
        ["apostrophe-variants E[2,4)"]
    );
    assert!(passes(&reject, "\u{00B4}a a \u{00B4}"));
}

#[test]
fn copy_paste_repairs_are_opt_in_and_keep_original_ranges() {
    let rules = [
        RuleId::SOFT_HYPHENS,
        RuleId::PASTE_DEBRIS,
        RuleId::SPACE_VARIANTS,
        RuleId::HYPHEN_VARIANTS,
        RuleId::OUTER_WHITESPACE,
    ];
    let repair = unrestricted_policy(rules.map(|rule| (rule, Action::Repair)));
    let reject = unrestricted_policy(rules.map(|rule| (rule, Action::Reject)));

    let input =
        "\u{FEFF}\t hy\u{00AD}phenation:\u{2060} 10\u{00A0}000, call\u{2009}555\u{2011}0123 \n";
    let acc = accept(&repair, input);
    assert_eq!(acc.as_str(), "hyphenation: 10 000, call 555-0123");
    let ledger_pairs: Vec<_> = acc
        .repairs()
        .iter()
        .map(|rec| {
            let Attribution::Exact(sp) = rec.source() else {
                panic!("expected Exact attribution");
            };
            (rec.rule(), &input[sp])
        })
        .collect();
    assert_eq!(
        ledger_pairs,
        [
            (RuleId::SOFT_HYPHENS, "\u{00AD}"),
            (RuleId::PASTE_DEBRIS, "\u{FEFF}"),
            (RuleId::PASTE_DEBRIS, "\u{2060}"),
            (RuleId::SPACE_VARIANTS, "\u{00A0}"),
            (RuleId::SPACE_VARIANTS, "\u{2009}"),
            (RuleId::HYPHEN_VARIANTS, "\u{2011}"),
            (RuleId::OUTER_WHITESPACE, "\t "),
            (RuleId::OUTER_WHITESPACE, " \n"),
        ]
    );

    // Rejected instead, every match refuses at its original span. Without the debris repair the
    // text starts with U+FEFF, so only the trailing whitespace is outer whitespace.
    let refused = refuse(&reject, input);
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(
        witnesses(&refused),
        [
            "paste-debris E[0,3)",
            "soft-hyphens E[7,9)",
            "paste-debris E[19,22)",
            "space-variants E[25,27)",
            "space-variants E[36,39)",
            "hyphen-variants E[42,45)",
            "outer-whitespace E[49,51)",
        ]
    );

    // Single U+200B between Southeast Asian letters/marks is preserved by paste-debris
    // and invisibles, while U+200B beside non-SE-Asian text is deleted/rejected.
    let thai = "สวัสดี\u{200B}ครับ";
    let passthrough = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(accept(&passthrough, thai).as_str(), thai);
    assert_eq!(accept(&repair, thai).as_str(), thai);

    let invisibles = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&invisibles, thai).as_str(), thai);

    let thai_punct = "สวัสดี\u{200B}!";
    let end = "สวัสดี".len();
    let acc_thai = accept(&repair, thai_punct);
    assert_eq!(acc_thai.as_str(), "สวัสดี!");
    assert_eq!(acc_thai.repairs().len(), 1);
    assert_eq!(
        acc_thai.repairs().get(0).unwrap().source(),
        Attribution::Exact(end..end + 3)
    );

    let inv_ref = refuse(&invisibles, thai_punct);
    assert_eq!(inv_ref.at(), CheckPoint::Candidate);
    assert_eq!(
        witnesses(&inv_ref),
        [format!("invisibles E[{end},{})", end + 3)]
    );

    assert_eq!(accept(&repair, "東\u{3000}京").as_str(), "東\u{3000}京");
}

#[test]
fn line_end_whitespace_matches_every_hard_break_and_field_end() {
    let rule = RuleId::LINE_END_WHITESPACE;
    let reject = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Reject)
        .build()
        .unwrap();
    let repair = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(rule, Action::Repair)
        .build()
        .unwrap();

    for line_break in [
        "\n", "\x0B", "\x0C", "\r", "\r\n", "\u{0085}", "\u{2028}", "\u{2029}",
    ] {
        let input = format!("a \t\u{3000}{line_break}\u{3000}b ");
        // Both line ends refuse: the run before the break and the space at the end of the field.
        let end = input.len();
        let refused = refuse(&reject, input.as_str());
        assert_eq!(refused.at(), CheckPoint::Candidate);
        assert_eq!(
            witnesses(&refused),
            [
                "line-end-whitespace E[1,6)".to_owned(),
                format!("line-end-whitespace E[{},{end})", end - 1),
            ]
        );

        let acc = accept(&repair, input.as_str());
        assert_eq!(acc.as_str(), format!("a{line_break}\u{3000}b"));
        let ranges: Vec<_> = acc.repairs().iter().map(|r| r.source()).collect();
        assert_eq!(
            ranges,
            [Attribution::Exact(1..6), Attribution::Exact(end - 1..end)]
        );
    }

    // Horizontal Zs spaces (except U+1680) are trimmed by line-end-whitespace; U+1680 is not.
    for ch in ['\u{00A0}', '\u{2009}', '\u{202F}', '\u{3000}'] {
        let line = format!("a{ch}\n");
        let _ = refuse(&reject, line.as_str());
        assert_eq!(accept(&repair, line.as_str()).as_str(), "a\n", "{ch:?}");
    }
    let ogham_line = "a\u{1680}\n";
    assert!(passes(&reject, ogham_line));
    assert_eq!(accept(&repair, ogham_line).as_str(), ogham_line);

    let outer_reject = unrestricted_policy([(RuleId::OUTER_WHITESPACE, Action::Reject)]);
    let outer_repair = unrestricted_policy([(RuleId::OUTER_WHITESPACE, Action::Repair)]);
    for ch in [
        '\u{000B}', '\u{000C}', '\u{0085}', '\u{1680}', '\u{2028}', '\u{2029}',
    ] {
        let padded = format!("{ch}a{ch}");
        assert!(passes(&outer_reject, padded.as_str()), "{ch:?}");
        assert_eq!(
            accept(&outer_repair, padded.as_str()).as_str(),
            padded,
            "{ch:?}"
        );
    }
    for ch in ['\u{00A0}', '\u{2009}', '\u{202F}', '\u{3000}'] {
        let padded = format!("{ch}a{ch}");
        let _ = refuse(&outer_reject, padded.as_str());
        assert_eq!(
            accept(&outer_repair, padded.as_str()).as_str(),
            "a",
            "{ch:?}"
        );
    }

    let input = "    code\n \n\u{3000}paragraph";
    assert_eq!(
        accept(&repair, input).as_str(),
        "    code\n\n\u{3000}paragraph"
    );
    assert!(passes(&reject, "a \u{0301}\n"));

    // The space ends no line: the mark after it continues its cluster, so the rule never matches.
    let detached_mark = "\u{0600} \u{0301}\n";
    assert_eq!(inspected_matches(rule, detached_mark), []);
    for profile in [reject, repair] {
        let acc = accept(&profile, detached_mark);
        assert_eq!(acc.as_str(), detached_mark);
        assert!(acc.repairs().is_empty());
    }
}

#[test]
fn edge_and_line_end_repairs_do_not_launder_exotic_controls_or_separators() {
    let label_any = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    let label_latin = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    let prose_any = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .build()
        .unwrap();
    let prose_latin = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();

    for input in [
        "\u{000B}a",
        "\u{000C}a",
        "\u{0085}a",
        "\u{2028}a",
        "\u{2029}a",
        "\u{1680}a",
        "a\u{000B}",
        "a\u{000C}",
        "a\u{0085}",
        "a\u{2028}",
        "a\u{2029}",
        "a\u{1680}",
    ] {
        let _ = refuse(&label_any, input);
        let _ = refuse(&label_latin, input);
    }
    for input in [
        "a\u{000B}\n",
        "a\u{000C}\n",
        "a\u{0085}\n",
        "a\u{1680}\n",
        "a\u{2028}\n",
        "a\u{2029}\n",
        "a\u{000B}",
        "a\u{000C}",
        "a\u{0085}",
        "a\u{1680}",
        "a\u{2028}",
        "a\u{2029}",
    ] {
        let _ = refuse(&prose_any, input);
        let _ = refuse(&prose_latin, input);
    }
    // Trailing U+3000 and trailing U+00A0 are trimmed as horizontal spaces (Zs except U+1680).
    assert_eq!(accept(&prose_any, "a\t\n").as_str(), "a\n");
    assert_eq!(accept(&prose_any, "a\u{00A0}\n").as_str(), "a\n");
    assert_eq!(accept(&prose_any, "a\u{00A0}").as_str(), "a");
    assert_eq!(accept(&prose_any, "a\u{3000}\n").as_str(), "a\n");
    assert_eq!(accept(&prose_any, "a\u{3000}").as_str(), "a");
    assert_eq!(accept(&prose_latin, "a\u{00A0}\n").as_str(), "a\n");
    assert_eq!(accept(&prose_latin, "a\u{00A0}").as_str(), "a");
    assert_eq!(accept(&prose_latin, "a\u{3000}\n").as_str(), "a\n");
    assert_eq!(accept(&prose_latin, "a\u{3000}").as_str(), "a");
    assert_eq!(
        accept(&prose_any, "\u{65E5}\u{3000}\n").as_str(),
        "\u{65E5}\n"
    );
    assert_eq!(accept(&label_any, "\u{00A0}a\u{00A0}").as_str(), "a");
    assert_eq!(accept(&label_any, "\u{3000}a\u{3000}").as_str(), "a");
    assert_eq!(accept(&label_latin, "a\u{00A0}").as_str(), "a");
    assert_eq!(accept(&label_latin, "a\u{3000}").as_str(), "a");
}

#[test]
fn preliminary_repairs_expose_later_matches_in_fixed_order() {
    let rules = [
        RuleId::CR,
        RuleId::PASTE_DEBRIS,
        RuleId::SPACE_VARIANTS,
        RuleId::HYPHEN_VARIANTS,
        RuleId::LINE_END_WHITESPACE,
        RuleId::OUTER_WHITESPACE,
    ];
    let reversed: Vec<RuleId> = rules.into_iter().rev().collect();
    let profile = unrestricted_policy(reversed.iter().map(|&rule| (rule, Action::Repair)));

    let acc = accept(
        &profile,
        "\u{FEFF}\t55\u{2011}12\u{00A0}\r\n\u{3000}\u{958B}\u{59CB}\u{3000}",
    );
    // Beside CJK text the ideographic spaces stay for line-end and outer trimming.
    assert_eq!(acc.as_str(), "55-12\n\u{3000}\u{958B}\u{59CB}");
    let ledger_rules: Vec<RuleId> = acc.repairs().iter().map(|r| r.rule()).collect();
    assert_eq!(
        ledger_rules,
        [
            RuleId::CR,
            RuleId::PASTE_DEBRIS,
            RuleId::SPACE_VARIANTS,
            RuleId::HYPHEN_VARIANTS,
            RuleId::LINE_END_WHITESPACE,
            RuleId::LINE_END_WHITESPACE,
            RuleId::OUTER_WHITESPACE,
        ]
    );
}

#[test]
fn policy_builder_rejects_unsupported_actions() {
    for &rule in RuleId::ALL {
        if rule.repair_impact().is_none() {
            assert_eq!(
                PolicyBuilder::new(Edition::U18)
                    .repertoire(Repertoire::unrestricted())
                    .action(rule, Action::Repair)
                    .build(),
                Err(BuildError::NoRepair(rule))
            );
        }
    }
}

#[test]
fn matches_at_one_span_follow_catalogue_order_whatever_the_detail_kept() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Reject)
        .action(RuleId::INVISIBLES, Action::Reject)
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .unwrap();
    let refused = refuse(&profile, "\u{200B}");
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(
        witnesses(&refused),
        ["invisibles E[0,3)", "paste-debris E[0,3)"]
    );
    // Without the refused text the violations are the same.
    let without = refuse_with(&profile, "\u{200B}", &FULL);
    assert_eq!(without.diagnostic(), None);
    assert_eq!(without.violations(), refused.violations());

    let cr_profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::LINE_BREAKS, Action::Reject)
        .action(RuleId::CR, Action::Reject)
        .action(RuleId::CONTROLS, Action::Reject)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject)
        .build()
        .unwrap();
    let refused = refuse(&cr_profile, "\r");
    assert_eq!(
        witnesses(&refused),
        [
            "controls E[0,1)",
            "controls-except-tab-lf E[0,1)",
            "cr E[0,1)",
            "line-breaks E[0,1)",
        ]
    );
}

#[test]
fn scalar_rules_report_distinct_findings() {
    /// The kept violations of a policy rejecting `rule` alone, each with its location, if it
    /// refuses `text`.
    fn eval_rule(rule: RuleId, text: &str) -> Result<(), Vec<(Place, Reason)>> {
        let p = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Reject)
            .build()
            .unwrap();
        match admit(&p, text) {
            Admission::Pass(_) => Ok(()),
            Admission::Refuse(refused) => {
                assert_eq!(refused.at(), CheckPoint::Candidate, "{text:?}");
                Err(refused
                    .violations()
                    .iter()
                    .map(|violation| (Place::location(violation.location()), *violation.reason()))
                    .collect())
            }
        }
    }

    assert!(eval_rule(RuleId::DIRECTION_OVERRIDES, "שלום سلام").is_ok());
    assert_eq!(
        eval_rule(RuleId::DIRECTION_ISOLATES, "é\u{2067}سلام"),
        Err(vec![(
            exact(2, 5),
            Reason::Rule {
                id: RuleId::DIRECTION_ISOLATES,
                kind: scalar_kind('\u{2067}'),
            }
        )])
    );

    assert!(eval_rule(RuleId::CONTROLS_EXCEPT_TAB_LF, "\té\n\r\n").is_ok());
    for (rule, text, range, scalar) in [
        (RuleId::CONTROLS_EXCEPT_TAB_LF, "é\r", 2..3, '\r'),
        (RuleId::CONTROLS_EXCEPT_TAB_LF, "é\rX\n", 2..3, '\r'),
        (
            RuleId::CONTROLS_EXCEPT_TAB_LF,
            "é\u{0085}",
            2..4,
            '\u{0085}',
        ),
        (RuleId::CONTROLS, "é\0", 2..3, '\0'),
        (RuleId::CONTROLS, "é\x03", 2..3, '\x03'),
        (RuleId::CONTROLS, "é\x1B[31m", 2..3, '\x1B'),
        (RuleId::CONTROLS, "é\x7f", 2..3, '\x7f'),
        (RuleId::CONTROLS, "é\r\n", 2..3, '\r'),
        (RuleId::CONTROLS, "\t", 0..1, '\t'),
        (RuleId::CONTROLS, "\n", 0..1, '\n'),
    ] {
        // The refusal lists every match the independent matcher finds, this one first.
        let found = eval_rule(rule, text).unwrap_err();
        assert_eq!(
            found[0],
            (
                exact(range.start, range.end),
                Reason::Rule {
                    id: rule,
                    kind: scalar_kind(scalar),
                }
            ),
            "{text:?}"
        );
        let independent: Vec<(Place, Reason)> = independent_rule_matches(rule, text)
            .into_iter()
            .map(|(range, kind)| {
                (
                    exact(range.start, range.end),
                    Reason::Rule { id: rule, kind },
                )
            })
            .collect();
        assert_eq!(found, independent, "{text:?}");
    }

    for (text, scalar, class, rule, other) in [
        (
            "é\u{E000}",
            '\u{E000}',
            Class::PrivateUse,
            RuleId::PRIVATE_USE,
            RuleId::UNASSIGNED,
        ),
        (
            "é\u{0378}",
            '\u{0378}',
            Class::Unassigned,
            RuleId::UNASSIGNED,
            RuleId::PRIVATE_USE,
        ),
        (
            "é\u{FDD0}",
            '\u{FDD0}',
            Class::Noncharacter,
            RuleId::UNASSIGNED,
            RuleId::PRIVATE_USE,
        ),
        (
            "é\u{10FFFF}",
            '\u{10FFFF}',
            Class::Noncharacter,
            RuleId::UNASSIGNED,
            RuleId::PRIVATE_USE,
        ),
    ] {
        let classes = Edition::U18.classes(scalar);
        assert!(classes.contains(class));
        assert_eq!(
            eval_rule(rule, text),
            Err(vec![(
                exact(2, text.len()),
                Reason::Rule {
                    id: rule,
                    kind: MatchKind::Scalar { scalar, classes },
                }
            )])
        );
        assert!(eval_rule(other, text).is_ok());
    }

    for rule in [RuleId::PRIVATE_USE, RuleId::UNASSIGNED] {
        assert!(eval_rule(rule, "שלום سلام\u{FFFD}").is_ok());
    }
}

#[test]
fn styled_alphanumerics_preserve_scalar_and_decomposition_tag() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::STYLED_ALPHANUMERICS, Action::Reject)
        .build()
        .unwrap();
    assert!(passes(&profile, "ª º ™ ℹ Ĳ ﬁ Ａ ² ₀ ᵉ"));
    // The other letterlike compatibility forms tagged <compat> stay outside the rule: the numero
    // and Celsius signs, a Kangxi radical, the long s, Thai SARA AM, the Armenian ligature ECH
    // YIWN and a CJK telegraph hour.
    assert!(passes(
        &profile,
        "\u{2116} \u{2103} \u{2F00} \u{017F} \u{0E33} \u{0587} \u{3358}"
    ));

    for (text, scalar, tag) in [
        ("𝐀", '𝐀', DecompositionTag::Font),
        ("①", '①', DecompositionTag::Circle),
        ("\u{02B0}", '\u{02B0}', DecompositionTag::Super),
        ("\u{2090}", '\u{2090}', DecompositionTag::Sub),
        ("㊩", '㊩', DecompositionTag::Circle),
        ("㎞", '㎞', DecompositionTag::Square),
        ("\u{2160}", '\u{2160}', DecompositionTag::Compat),
        ("\u{217F}", '\u{217F}', DecompositionTag::Compat),
        // The enclosed and punctuated letters and digits: a parenthesized digit, a digit with a
        // full stop, a parenthesized letter, a digit with a comma and a bracketed capital.
        ("\u{2474}", '\u{2474}', DecompositionTag::Compat),
        ("\u{2488}", '\u{2488}', DecompositionTag::Compat),
        ("\u{249C}", '\u{249C}', DecompositionTag::Compat),
        ("\u{24B5}", '\u{24B5}', DecompositionTag::Compat),
        ("\u{1F101}", '\u{1F101}', DecompositionTag::Compat),
        ("\u{1F12A}", '\u{1F12A}', DecompositionTag::Compat),
    ] {
        // After a section sign, not a letter, so U+00B2 is no unit exponent.
        let draft = format!("\u{00A7}{text}");
        let refused = refuse(&profile, draft.as_str());
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::STYLED_ALPHANUMERICS,
            exact(2, draft.len()),
            MatchKind::StyledCompatibility { scalar, tag },
            &draft,
        );
        assert_eq!(refused.total(), 1, "{draft:?}");
    }
}

#[test]
fn invisibles_respect_complete_emoji_and_joining_context() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();

    let flag = "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    for draft in [
        flag,
        "☺\u{FE0E}",
        "☺\u{FE0F}",
        // One selector ending the cluster after any emoji, registered or not, as emoji pickers
        // add U+FE0F after U+1F99C PARROT.
        "\u{1F99C}\u{FE0F} LangChain",
        "\u{1F99C}\u{FE0E}",
        "\u{1F44D}\u{1F3FD}\u{FE0F}",
        "👩\u{200D}🔬",
        "می\u{200C}خواهم",
        // Persian plural after REH and WAW, which never join to the left.
        "کار\u{200C}ها",
        "تائینو\u{200C}ها",
        "ا\u{200C}ب",
        // A Persian suffix after a number.
        "۱۲\u{200C}ب",
        "ب\u{200C}\u{0640}ب",
        // Syriac is cursive too.
        "\u{0710}\u{200C}\u{0712}",
        "क्\u{200D}ष",
        "क्\u{200C}ष",
        "\u{094D}\u{200D}",
        // Tag payloads are tag-payloads', so a flag's payload without its cancel tag passes.
        &flag[..flag.len() - 4],
    ] {
        assert!(passes(&profile, draft), "{draft:?}");
    }

    for (draft, range, kind) in [
        ("a\u{200C}b", 1..4, scalar_kind('\u{200C}')),
        ("pay\u{200C}pal", 3..6, scalar_kind('\u{200C}')),
        ("ก\u{200C}ข", 3..6, scalar_kind('\u{200C}')),
        ("ب\u{200C}a", 2..5, scalar_kind('\u{200C}')),
        ("\u{0710}\u{200C}ب", 2..5, scalar_kind('\u{200C}')),
        ("ب\u{200C}\u{200C}ب", 2..5, scalar_kind('\u{200C}')),
        // An Arabic vowel mark after a joiner belongs before it (section 9.2, "Joiners").
        (
            "ب\u{064E}\u{200C}\u{0650}ا",
            4..7,
            MatchKind::MarkAfterJoiner { scalar: '\u{200C}' },
        ),
        (
            "ب\u{200C}\u{0650}",
            2..5,
            MatchKind::MarkAfterJoiner { scalar: '\u{200C}' },
        ),
        (
            "ب\u{200D}\u{064E}ب",
            2..5,
            MatchKind::MarkAfterJoiner { scalar: '\u{200D}' },
        ),
        // Beside a space, punctuation or an end of the text, U+200C is paste debris, which
        // this rule refuses too.
        ("\u{060C}\u{200C} ب", 2..5, scalar_kind('\u{200C}')),
        ("ا\u{064B}\u{200C} ب", 4..7, scalar_kind('\u{200C}')),
        ("\u{200C}ب", 0..3, scalar_kind('\u{200C}')),
        // After a virama at the end of a word too: keyboards delete it there.
        (
            "\u{0915}\u{094D}\u{200C} \u{0937}",
            6..9,
            scalar_kind('\u{200C}'),
        ),
        ("👩\u{200C}🔬", 4..7, scalar_kind('\u{200C}')),
        (
            "🏴\u{200C}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
            4..7,
            scalar_kind('\u{200C}'),
        ),
        ("ब्\u{0301}\u{200D}", 8..11, scalar_kind('\u{200D}')),
        ("\u{16D6B}\u{200D}", 4..7, scalar_kind('\u{200D}')),
        ("\u{FE0F}", 0..3, scalar_kind('\u{FE0F}')),
        // A run of selectors, one after a letter, or one inside an unlisted cluster is refused.
        ("\u{1F99C}\u{FE0F}\u{FE0F}", 4..7, scalar_kind('\u{FE0F}')),
        ("\u{1F99C}\u{FE0E}\u{FE0F}", 4..7, scalar_kind('\u{FE0E}')),
        ("a\u{FE0F}", 1..4, scalar_kind('\u{FE0F}')),
        ("\u{1F99C}\u{FE0F}\u{0301}", 4..7, scalar_kind('\u{FE0F}')),
        ("A\u{FE0E}", 1..4, scalar_kind('\u{FE0E}')),
        ("☺\u{FE0E}\u{0301}", 3..6, scalar_kind('\u{FE0E}')),
        ("👩\u{200D}🍏", 4..7, scalar_kind('\u{200D}')),
        ("👩\u{200D}🔬\u{0301}", 4..7, scalar_kind('\u{200D}')),
        ("\u{3164}", 0..3, scalar_kind('\u{3164}')),
        ("\u{206A}", 0..3, scalar_kind('\u{206A}')),
        (
            "\u{E0001}\u{E006A}\u{E0061}",
            0..4,
            scalar_kind('\u{E0001}'),
        ),
        ("\u{E007F}", 0..4, scalar_kind('\u{E007F}')),
        // Tag payloads are tag-payloads' alone; outside a valid flag the cancel tag is
        // invisible.
        (
            "🏴\u{E007A}\u{E007A}\u{E007F}",
            12..16,
            scalar_kind('\u{E007F}'),
        ),
    ] {
        let refused = refuse(&profile, draft);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::INVISIBLES,
            exact(range.start, range.end),
            kind,
            draft,
        );
    }
}

#[test]
fn nfc_can_create_or_remove_an_invisibles_match() {
    let check = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    let policy = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::INVISIBLES, Action::Reject)
        .action(RuleId::NON_NFC, Action::Repair)
        .build()
        .unwrap();
    let profile = policy.clone();
    let nfc_only = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC, Action::Repair)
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
        assert_eq!(accept(&nfc_only, draft).as_str(), normalized);
        assert_eq!(passes(&check, draft), created);
        assert_eq!(passes(&check, normalized), !created);

        // A match NFC creates refuses the output; one it removes refuses the candidate first.
        let refused = refuse(&profile, draft);
        let at = if created {
            CheckPoint::Output
        } else {
            CheckPoint::Candidate
        };
        assert_eq!(refused.at(), at, "{draft:?}");
        assert_eq!(
            witnesses(&refused),
            [format!("invisibles E[{},{})", range.start, range.end)]
        );
        let diagnostic = refused.diagnostic().unwrap();
        assert_eq!(diagnostic.at(), at);
        assert_eq!(diagnostic.text(), if created { normalized } else { draft });
    }

    let with_breaks = policy
        .into_builder()
        .action(RuleId::LINE_BREAKS, Action::Reject)
        .build()
        .unwrap();
    let refused = refuse(&with_breaks, "क\u{0301}\u{094D}\u{200D}\n");
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&refused), ["line-breaks E[11,12)"]);
}

#[test]
fn deleting_zero_width_space_exposes_a_repeated_space_run() {
    let input = "a \u{200B} b";
    let check_only = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::REPEATED_SPACES, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&check_only, input).as_str(), input);

    let repaired = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::REPEATED_SPACES, Action::Reject)
        .build()
        .unwrap();
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();

    let refused = refuse(&repaired, input);
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&refused), ["repeated-spaces D[1,2)[5,6)"]);
    assert_eq!(
        Place::location(refused.violations()[0].location()),
        Place::Disjoint(vec![1..2, 5..6])
    );
    assert_eq!(refused.diagnostic().unwrap().text(), "a  b");
    // `label` repairs the run the deletion exposes.
    assert_eq!(accept(&label, input).as_str(), "a b");
}

#[test]
fn repair_conflicts_preserve_boundaries_at_gaps_and_field_edges() {
    for (rule, input, expected_location) in [
        (
            RuleId::PASTE_DEBRIS,
            "e\u{200B}\u{0301}",
            Place::Disjoint(vec![0..1, 4..6]),
        ),
        (RuleId::OUTER_WHITESPACE, " \u{0301}a", exact(0, 3)),
        (RuleId::OUTER_WHITESPACE, "a\u{0600} ", exact(1, 4)),
        (
            RuleId::LINE_END_WHITESPACE,
            "a \u{0301}\n",
            Place::Disjoint(vec![0..1, 2..4]),
        ),
    ] {
        let profile = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(rule, Action::Repair)
            .build()
            .unwrap();
        // The repair's own stage fails, and keeps no refused text: there is no candidate yet.
        let refused = refuse(&profile, input);
        assert_eq!(refused.at(), CheckPoint::Repair(rule), "{input:?}");
        assert_eq!(refused.total(), 1, "{input:?}");
        let violation = &refused.violations()[0];
        assert_eq!(
            violation.reason(),
            &Reason::RepairConflict {
                id: rule,
                cause: ConflictCause::ChangesGraphemeSegmentation,
            }
        );
        assert_eq!(
            Place::location(violation.location()),
            expected_location,
            "{input:?}"
        );
        assert!(refused.diagnostic().is_none());
    }
}

#[test]
fn multipass_repairs_and_refusals_attribute_to_original_input() {
    let profile_pass = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::CR, Action::Repair)
        .build()
        .unwrap();
    let input = "\r\nx\u{200B}\u{2126}\u{0958}";
    let acc = accept(&profile_pass, input);
    assert_eq!(acc.as_str(), "\nxΩ\u{0915}\u{093C}");
    assert_eq!(
        acc.repairs().replay(input, &profile_pass),
        Ok(acc.as_str().to_owned())
    );
    let attrs: Vec<_> = acc
        .repairs()
        .iter()
        .map(|r| (r.rule(), Place::source(r.source())))
        .collect();
    assert_eq!(
        attrs,
        [
            (RuleId::CR, Place::Exact(0..2)),
            (RuleId::PASTE_DEBRIS, Place::Exact(3..6)),
            (RuleId::NON_NFC, Place::Disjoint(vec![2..3, 6..12])),
        ]
    );

    let profile_refuse = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::REPEATED_SPACES, Action::Reject)
        .build()
        .unwrap();
    let refused = refuse(&profile_refuse, "a\r\nb  c");
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(refused.diagnostic().unwrap().text(), "a\nb  c");
    assert_eq!(witnesses(&refused), ["repeated-spaces E[4,6)"]);
}

#[test]
fn candidate_guard_precedes_nfc() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject)
        .build()
        .unwrap();
    // The candidate check fails before NFC runs, so the refused text is the candidate.
    let refused = refuse(&profile, "\r\0e\u{0301}");
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&refused), ["controls-except-tab-lf E[1,2)"]);
    let diagnostic = refused.diagnostic().unwrap();
    assert_eq!(diagnostic.at(), CheckPoint::Candidate);
    assert_eq!(diagnostic.text(), "\n\0e\u{0301}");
}

#[test]
fn counts_and_limits_apply_to_output_and_use_complete_boundaries() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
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
    // The repaired output "a\n😀e\u{0301}" is 9 bytes, 5 scalars, 6 UTF-16 units and 4
    // graphemes: every maximum is exceeded, each one violation over the whole field.
    let refused = refuse(&profile, "a\r\n😀e\u{0301}");
    assert_eq!(refused.at(), CheckPoint::Output);
    assert_eq!(refused.diagnostic().unwrap().text(), "a\n😀e\u{0301}");
    assert_eq!(
        witnesses(&refused),
        [
            "bytes:max=7:9 field",
            "scalars:max=2:5 field",
            "utf16:max=4:6 field",
            "graphemes:max=2:4 field",
        ]
    );
    for (unit, count) in [
        (Unit::Bytes, 9),
        (Unit::Scalars, 5),
        (Unit::Utf16Units, 6),
        (Unit::Graphemes, 4),
    ] {
        assert!(refused.violations().iter().any(|violation| matches!(
            *violation.reason(),
            Reason::Limit { unit: u, direction: Direction::Max, actual, .. }
                if u == unit && actual == count
        )));
    }

    let cluster_boundary = PolicyBuilder::new(Edition::U18)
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
    // A combining sequence is one grapheme: it alone fits both bounds; the emoji after it
    // exceeds both.
    let refused = refuse(&cluster_boundary, "e\u{0301}😀");
    assert_eq!(
        witnesses(&refused),
        ["bytes:max=4:7 field", "graphemes:max=1:2 field"]
    );
    assert!(passes(&cluster_boundary, "e\u{0301}"));
}

#[test]
fn equivalent_policy_construction_has_identical_string_and_outcome() {
    let p1 = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::LATIN_TEXT, PackId::GREEK_TEXT]).unwrap(),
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

    let p2 = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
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
            PackSet::new([PackId::GREEK_TEXT, PackId::LATIN_TEXT]).unwrap(),
        ))
        .build()
        .unwrap();

    let p3 = p1
        .clone()
        .into_builder()
        .action(RuleId::CR, Action::Permit)
        .action(RuleId::CR, Action::Repair)
        .build()
        .unwrap();

    let p4 = Policy::parse(p1.as_str()).unwrap();

    for p in [&p2, &p3, &p4] {
        assert_eq!(p, &p1);
        assert_eq!(p.as_str(), p1.as_str());
    }

    let profiles = [p1, p2, p3, p4];
    let options = FULL.with_diagnostic(true);
    for input in ["", "Cafe\u{0301}\r\n", "Αθήνα\u{202E}", &"a".repeat(65)] {
        let base = profiles[0].admit(input, &options).unwrap();
        for other in &profiles[1..] {
            assert_eq!(other.admit(input, &options).unwrap(), base);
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

        let profile = PolicyBuilder::new(Edition::U18)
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

        assert!(passes(&profile, exact_text.as_str()), "{unit:?}");
        for (text, direction, actual) in [
            (over_text, Direction::Max, exact + per_atom),
            (under_text, Direction::Min, exact - per_atom),
        ] {
            let refused = refuse(&profile, text.as_str());
            assert_eq!(refused.at(), CheckPoint::Output, "{unit:?}");
            assert_eq!(refused.total(), 1, "{unit:?}");
            assert_eq!(
                refused.violations()[0].reason(),
                &Reason::Limit {
                    unit,
                    direction,
                    bound: exact,
                    actual,
                },
                "{unit:?}"
            );
            assert_eq!(refused.violations()[0].location(), Location::WholeField);
        }
    }
}

#[test]
fn storage_and_input_boundaries_fail_one_byte_before_completion() {
    let profile = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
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
    let options = Options::for_max_input(1024).with_storage_bytes(65_536);
    for (name, bytes, expect_pass) in cases {
        checked.insert(name);
        let admit = |options: Options| profile.admit(Input::utf8_bytes(bytes), &options);
        let needed = smallest_storage(options, admit);
        let admission = admit(options.with_storage_bytes(needed)).unwrap();
        assert_eq!(
            matches!(admission, Admission::Pass(_)),
            expect_pass,
            "{name}"
        );
        if needed > 0 {
            assert_eq!(
                admit(options.with_storage_bytes(needed - 1)),
                Err(OperationError::Capacity {
                    resource: Resource::Storage,
                    limit: needed - 1,
                }),
                "{name}: storage={} must refuse",
                needed - 1
            );
        }

        // An input one byte over the input cap is not decoded, even when it is malformed.
        let limit = (bytes.len() - 1) as u64;
        assert_eq!(
            admit(options.with_input_bytes(limit)),
            Err(OperationError::InputTooLarge {
                limit,
                size: Some(limit + 1)
            }),
            "{name}: one byte over the input cap must refuse"
        );
    }
    assert_eq!(checked.len(), 6);

    // Every repairable rule appears in ALL_REPAIRS.
    assert_eq!(
        ALL_REPAIRS.len(),
        RuleId::ALL
            .iter()
            .filter(|rule| rule.repair_impact().is_some())
            .count()
    );
}

#[test]
fn finding_amplification_refuses_malformed_bytes_and_caps_retained_findings() {
    let profile = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CONTROLS, Action::Reject)
        .build()
        .unwrap();

    // Invalid UTF-8 prefix (\xFF) followed by many NUL bytes refuses at ingress, with no
    // storage, without scanning the tail.
    let mut malformed = b"\xFF".to_vec();
    malformed.extend(std::iter::repeat_n(0u8, 10_000));
    let refused = refuse_with(
        &profile,
        Input::utf8_bytes(&malformed),
        &Options::for_max_input(malformed.len() as u64).with_storage_bytes(0),
    );
    assert_eq!(refused.at(), CheckPoint::Ingress);
    assert_eq!(witnesses(&refused), ["encoding E[0,1)"]);

    // Valid repeated NULs refuse with every match counted and the first ones kept.
    let nuls = "\0".repeat(1_000);
    let options = Options::for_max_input(nuls.len() as u64);
    let refused = refuse_with(&profile, nuls.as_str(), &options);
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(refused.total(), 1_000);
    assert_eq!(refused.count(Subject::Rule(RuleId::CONTROLS)), 1_000);
    assert!(refused.is_truncated());
    assert_eq!(refused.violations().len(), WITNESSES);
    for (at, violation) in (0usize..).zip(refused.violations()) {
        assert_eq!(Place::location(violation.location()), exact(at, at + 1));
    }
}

fn eval_unrestricted_reject(rule: RuleId) -> Policy {
    unrestricted_policy([(rule, Action::Reject)])
}

#[test]
fn source_controls_pass_a_form_feed_alone_on_its_line() {
    let profile = eval_unrestricted_reject(RuleId::SOURCE_CONTROLS);
    for ok in [
        "\u{000C}",
        "\u{000C}\n",
        "a\n\u{000C}",
        "a\n\u{000C}\nb",
        "a\r\n\u{000C}\r\nb",
        "a\n\u{000C}\r\nb",
        "a\r\n\u{000C}\nb",
        "a\n\u{000C}\n\u{000C}\nb",
        "\ta\n",
    ] {
        assert_eq!(accept(&profile, ok).as_str(), ok, "{ok:?}");
    }
    // Indentation, trailing spaces, a second form feed on the line, a lone CR beside it, text on
    // the line and the other controls are refused, as controls-except-tab-lf refuses them.
    for (bad, range, scalar) in [
        (" \u{000C}\n", 1..2, '\u{000C}'),
        ("\u{000C} \n", 0..1, '\u{000C}'),
        ("a\n\t\u{000C}\n", 3..4, '\u{000C}'),
        ("x;\u{000C}\n", 2..3, '\u{000C}'),
        ("\n\u{000C}y", 1..2, '\u{000C}'),
        ("a\r\u{000C}\nb", 1..2, '\r'),
        ("a\n\u{000C}\rb", 2..3, '\u{000C}'),
        ("a\x1Bb", 1..2, '\x1B'),
        ("a\u{0085}b", 1..3, '\u{0085}'),
    ] {
        let refused = refuse(&profile, bad);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::SOURCE_CONTROLS,
            exact(range.start, range.end),
            scalar_kind(scalar),
            bad,
        );
    }
    // Two form feeds on one line are both refused; so is a form feed before a lone CR.
    assert_eq!(refuse(&profile, "\n\u{000C}\u{000C}\n").total(), 2);
    assert_eq!(refuse(&profile, "\n\u{000C}\rb").total(), 2);
    for input in [
        "",
        "a\n\u{000C}\nb",
        " \u{000C}",
        "\u{000C}\u{000C}",
        "a\r\u{000C}\r\n",
    ] {
        assert_eq!(
            independent_rule_matches(RuleId::SOURCE_CONTROLS, input),
            inspected_matches(RuleId::SOURCE_CONTROLS, input),
            "{input:?}"
        );
    }
}

#[test]
fn controls_except_lf_refuses_tab_cr_and_all_cc_except_lf() {
    let profile = eval_unrestricted_reject(RuleId::CONTROLS_EXCEPT_LF);

    for ok in ["", "hello\nworld\n", "a b c"] {
        assert_eq!(accept(&profile, ok).as_str(), ok);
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
        let refused = refuse(&profile, bad);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::CONTROLS_EXCEPT_LF,
            exact(range.start, range.end),
            scalar_kind(scalar),
            bad,
        );
        assert_eq!(refused.total(), 1, "{bad:?}");
    }

    let with_cr = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::CR, Action::Repair)
        .action(RuleId::CONTROLS_EXCEPT_LF, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&with_cr, "a\r\nb\rc").as_str(), "a\nb\nc");
    assert!(!passes(&with_cr, "a\tb"));
}

#[test]
fn nonstandard_separators_checks_ogham_contexts() {
    let profile = eval_unrestricted_reject(RuleId::NONSTANDARD_SEPARATORS);

    // U+3000 is ideographic-space's: nonstandard-separators passes it anywhere.
    for ok in [
        "",
        "plain ascii",
        "ᚁ\u{1680}ᚂ",
        "ᚁ\u{1680}a",
        "a\u{1680}ᚂ",
        "ᚁ\u{0301}\u{1680}a",
        "ᚁ\u{1680}\u{1680}ᚂ",
        "a\u{3000}b",
        "\u{3000}",
    ] {
        assert_eq!(
            accept(&profile, ok).as_str(),
            ok,
            "expected pass for {ok:?}"
        );
    }

    for (bad, range, kind) in [
        (
            "a\u{2028}b",
            1..4,
            MatchKind::Scalar {
                scalar: '\u{2028}',
                classes: Edition::U18.classes('\u{2028}'),
            },
        ),
        (
            "a\u{2029}b",
            1..4,
            MatchKind::Scalar {
                scalar: '\u{2029}',
                classes: Edition::U18.classes('\u{2029}'),
            },
        ),
        (
            "\u{1680}",
            0..3,
            MatchKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18.classes('\u{1680}'),
            },
        ),
        (
            "a\u{1680}b",
            1..4,
            MatchKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18.classes('\u{1680}'),
            },
        ),
        (
            "᚛\u{1680}᚜",
            3..6,
            MatchKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18.classes('\u{1680}'),
            },
        ),
        (
            "ᚁ\u{1680}\u{1680}\u{1680}b",
            6..9,
            MatchKind::Scalar {
                scalar: '\u{1680}',
                classes: Edition::U18.classes('\u{1680}'),
            },
        ),
    ] {
        let refused = refuse(&profile, bad);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::NONSTANDARD_SEPARATORS,
            exact(range.start, range.end),
            kind,
            bad,
        );
    }
}

#[test]
fn ideographic_space_checks_cjk_contexts_with_script_extensions() {
    let profile = eval_unrestricted_reject(RuleId::IDEOGRAPHIC_SPACE);

    for ok in [
        "",
        "plain ascii",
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
        "\u{FF23}\u{3000}\u{FF12}",
        "\u{FF01}\u{3000}a",
        "a\u{3000}\u{FF5E}",
        "\u{FF23}\u{3000}\u{3000}\u{FF12}",
        "a\u{2028}b",
        "a\u{1680}b",
    ] {
        assert_eq!(
            accept(&profile, ok).as_str(),
            ok,
            "expected pass for {ok:?}"
        );
    }

    for (bad, range, kind) in [
        ("\u{3000}", 0..3, MatchKind::IdeographicSpaceContext),
        ("\u{3000}\u{3000}", 0..3, MatchKind::IdeographicSpaceContext),
        (
            "  \u{3000}\u{3000}abc",
            2..5,
            MatchKind::IdeographicSpaceContext,
        ),
        (
            "東\u{3000}\u{0301}\u{3000}a",
            8..11,
            MatchKind::IdeographicSpaceContext,
        ),
        ("a\u{3000}b", 1..4, MatchKind::IdeographicSpaceContext),
        (
            "a\u{3099}\u{3000}b",
            4..7,
            MatchKind::IdeographicSpaceContext,
        ),
        (
            "x\u{3000}\u{3099}",
            1..4,
            MatchKind::IdeographicSpaceContext,
        ),
        ("C\u{3000}2", 1..4, MatchKind::IdeographicSpaceContext),
        (
            "\u{FF00}\u{3000}\u{FF00}",
            3..6,
            MatchKind::IdeographicSpaceContext,
        ),
        (
            "\u{FF5F}\u{3000}\u{FF5F}",
            3..6,
            MatchKind::IdeographicSpaceContext,
        ),
    ] {
        let refused = refuse(&profile, bad);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::IDEOGRAPHIC_SPACE,
            exact(range.start, range.end),
            kind,
            bad,
        );
    }
}

#[test]
fn excessive_marks_refuses_seventh_nfd_mark_with_attribution_and_budget_monotonicity() {
    let profile = eval_unrestricted_reject(RuleId::EXCESSIVE_MARKS);

    for ok in [
        "",
        "a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}",
        "á\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}",
        "ᾧ\u{0301}\u{0302}\u{0303}",
        "\u{09CB}\u{09CB}\u{09CB}",
        "क\u{094D}\u{094D}\u{094D}\u{094D}\u{094D}\u{094D}ष\u{094D}\u{094D}",
    ] {
        assert_eq!(
            accept(&profile, ok).as_str(),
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
        let refused = refuse(&profile, bad);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::EXCESSIVE_MARKS,
            exact(range.start, range.end),
            MatchKind::ExcessiveMarks,
            bad,
        );
        assert_eq!(refused.total(), 1, "{bad:?}");

        let utf16: Vec<u16> = bad.encode_utf16().collect();
        let ref16 = refuse(&profile, Input::utf16_units(&utf16));
        let expected_u16_start = bad[..range.start].encode_utf16().count();
        let expected_u16_end = bad[..range.end].encode_utf16().count();
        assert_rule_refusal(
            &ref16,
            CheckPoint::Candidate,
            RuleId::EXCESSIVE_MARKS,
            exact(expected_u16_start, expected_u16_end),
            MatchKind::ExcessiveMarks,
            bad,
        );
    }

    // Storage monotonicity: every cap below the first refusal gives the storage capacity error,
    // never Pass, and every larger cap gives the same refusal.
    let sample = "b a\u{0301}\u{0302}\u{0303}\u{0304}\u{0305}\u{0306}\u{0307} c";
    let options = Options::for_max_input(sample.len() as u64);
    let full = refuse_with(&profile, sample, &options);
    let mut saw_refuse = false;
    for storage in (0..=4096).step_by(16) {
        match profile.admit(sample, &options.with_storage_bytes(storage)) {
            Err(err) => {
                assert!(!saw_refuse, "storage {storage} reverted to {err}");
                assert_eq!(
                    err,
                    OperationError::Capacity {
                        resource: Resource::Storage,
                        limit: storage,
                    }
                );
            }
            Ok(Admission::Refuse(refused)) => {
                assert_eq!(refused, full, "storage {storage}");
                saw_refuse = true;
            }
            Ok(Admission::Pass(accepted)) => {
                panic!("storage {storage} passed as {:?}", accepted.as_str())
            }
        }
    }
    assert!(saw_refuse);
}

#[test]
fn detached_marks_uses_scalar_stream_handles_myanmar_keycaps_and_resolves_prose_idempotence() {
    let profile = eval_unrestricted_reject(RuleId::DETACHED_MARKS);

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
            accept(&profile, ok).as_str(),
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
        let refused = refuse(&profile, bad);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::DETACHED_MARKS,
            exact(range.start, range.end),
            MatchKind::InvalidMarkSequence,
            bad,
        );
        assert_eq!(refused.total(), 1, "{bad:?}");
    }

    // Unrestricted prose combination: line-end-whitespace + detached-marks
    // refuses "a \u{0301} \n" instead of accepting "a \u{0301}\n".
    let prose_like = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
        .action(RuleId::DETACHED_MARKS, Action::Reject)
        .build()
        .unwrap();
    let refused = refuse(&prose_like, "a \u{0301} \n");
    assert_eq!(refused.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&refused), ["detached-marks E[2,4)"]);

    // Non-Mn/Mc/Me GCB Extend/SpacingMark scalars are refused when detached under unrestricted prose,
    // while valid attached forms pass and stay idempotent.
    let prose_unr = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    for witness in [
        " \u{0E33}\u{3000}",
        "a \u{0EB3} \nb",
        "a \u{FF9E} \n",
        "\u{00A0}\u{1F3FB}\u{2009}",
        " \u{FF9F} \n",
    ] {
        let refused = refuse(&prose_unr, witness);
        assert!(
            refused.count(Subject::Rule(RuleId::DETACHED_MARKS)) > 0,
            "{witness:?}: {:?}",
            witnesses(&refused)
        );
    }
    let ref_ff9f = refuse(&profile, " \u{FF9F}");
    assert_eq!(witnesses(&ref_ff9f), ["detached-marks E[1,4)"]);
    // A skin-tone swatch alone, not after white space, is a symbol of its own.
    for ok in [
        "กำ",
        "ກຳ",
        "ｶﾞ",
        "👍🏻",
        "กำ ",
        "👍🏻\n",
        "\u{1F3FB}",
        "\u{1F3FB} \n",
        "(\u{1F3FB}) ",
    ] {
        let acc1 = accept(&prose_unr, ok);
        let acc2 = accept(&prose_unr, acc1.as_str());
        assert_eq!(acc2.as_str(), acc1.as_str());
        assert!(acc2.repairs().is_empty());
    }
}

#[test]
fn paste_debris_and_invisibles_preserve_se_asian_zwsp_only_between_valid_neighbors() {
    let combined = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    let invis = eval_unrestricted_reject(RuleId::INVISIBLES);
    let debris = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .build()
        .unwrap();

    for ok in [
        "สวัสดี\u{200B}ครับ",
        "สួស្តី\u{200B}កម្ពុជា",
        "ສະບາຍດີ\u{200B}ລາວ",
        "မင်္ဂလာ\u{200B}ပါ",
    ] {
        let acc = accept(&combined, ok);
        assert_eq!(acc.as_str(), ok);
        assert!(acc.repairs().is_empty());
        assert_eq!(accept(&invis, ok).as_str(), ok);
    }

    // A run of U+200B at a word break keeps its first; invisibles refuses the rest as a
    // repeated word break.
    for (input, repaired, repeated) in [
        ("ไทย\u{200B}\u{200B}ลาว", "ไทย\u{200B}ลาว", vec![(12, 15)]),
        (
            "ไทย\u{200B}\u{200B}\u{200B}ลาว",
            "ไทย\u{200B}ลาว",
            vec![(12, 15), (15, 18)],
        ),
    ] {
        assert_eq!(accept(&combined, input).as_str(), repaired, "{input:?}");
        assert_eq!(accept(&combined, repaired).as_str(), repaired, "{input:?}");
        let refused = refuse(&invis, input);
        let kinds: Vec<_> = refused
            .violations()
            .iter()
            .filter_map(
                |violation| match (violation.reason(), violation.location()) {
                    (Reason::Rule { kind, .. }, Location::Exact(range)) => Some((*kind, range)),
                    _ => None,
                },
            )
            .filter(|(kind, _)| matches!(kind, MatchKind::RepeatedWordBreak { .. }))
            .map(|(_, range)| (range.start, range.end))
            .collect();
        assert_eq!(kinds, repeated, "{input:?}");
    }
    // A U+FEFF inside the text ends the run: it stays for invisibles, which refuses it, and
    // the zero-width spaces on either side of it stand beside it, at no word break.
    let refused = refuse(&combined, "ไทย\u{200B}\u{FEFF}\u{200B}ลาว");
    assert_rule_refusal(
        &refused,
        CheckPoint::Candidate,
        RuleId::INVISIBLES,
        exact(12, 15),
        scalar_kind('\u{FEFF}'),
        "ไทย\u{200B}\u{FEFF}\u{200B}ลาว",
    );
    // Before a space the run is no word break, so all of it goes.
    assert_eq!(
        accept(&combined, "ไทย\u{200B}\u{200B} ลาว").as_str(),
        "ไทย ลาว"
    );

    for (input, repaired, first_bad_zwsp) in [
        ("a\u{200B}b", "ab", 1..4),
        ("ส\u{200B}a", "สa", 3..6),
        ("a\u{200B}ส", "aส", 1..4),
        ("\u{200B}ส", "ส", 0..3),
        ("ส\u{200B}", "ส", 3..6),
    ] {
        assert_eq!(accept(&combined, input).as_str(), repaired, "{input:?}");
        let refused = refuse(&invis, input);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::INVISIBLES,
            exact(first_bad_zwsp.start, first_bad_zwsp.end),
            scalar_kind('\u{200B}'),
            input,
        );
    }

    // A BOM that starts the text is deleted even in Thai text, and a word joiner between two
    // letters is word-joiners's and stays. A BOM inside the text is refused. A soft hyphen is
    // not paste debris: it stays, and beside a U+200B it is the neighbour, so that U+200B is no
    // word break.
    assert_eq!(
        accept(&combined, "\u{FEFF}ส\u{00AD}ค\u{2060}กข").as_str(),
        "ส\u{00AD}ค\u{2060}กข"
    );
    refuse(&combined, "ส\u{00AD}ค\u{2060}ก\u{FEFF}ข");
    // With soft-hyphens repaired as well, its pass runs first, so the paste repair sees the
    // Thai letters on both sides of the U+200B.
    let shy_first = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SOFT_HYPHENS, Action::Repair)
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    for (input, kept, removed) in [
        ("ก\u{00AD}\u{200B}ข", "ก\u{00AD}ข", "ก\u{200B}ข"),
        ("ก\u{200B}\u{00AD}ข", "ก\u{00AD}ข", "ก\u{200B}ข"),
        ("\u{FEFF}ก\u{2060}\u{200B}ข", "ก\u{200B}ข", "ก\u{200B}ข"),
        // Once the soft hyphen is gone the two U+200B are one run, which keeps one.
        ("ก\u{200B}\u{00AD}\u{200B}ข", "ก\u{00AD}ข", "ก\u{200B}ข"),
    ] {
        assert_eq!(accept(&combined, input).as_str(), kept, "{input:?}");
        assert_eq!(accept(&shy_first, input).as_str(), removed, "{input:?}");
    }
    // invisibles does not match the soft hyphen, which leaves the U+200B outside a word break.
    let ref_shy_zwsp = refuse(&invis, "ก\u{00AD}\u{200B}ข");
    assert_eq!(witnesses(&ref_shy_zwsp), ["invisibles E[5,8)"]);
    // Refusing soft hyphens as well refuses both, in text order.
    let strict = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SOFT_HYPHENS, Action::Reject)
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        witnesses(&refuse(&strict, "ก\u{00AD}\u{200B}ข")),
        ["soft-hyphens E[3,5)", "invisibles E[5,8)"]
    );

    // Deleting U+200B before a Thai combining mark changes grapheme segmentation.
    let conflict = refuse(&debris, "ส\u{200B}\u{0E35}");
    assert_eq!(conflict.at(), CheckPoint::Repair(RuleId::PASTE_DEBRIS));
    assert!(conflict.violations().iter().all(|violation| {
        violation.reason()
            == &Reason::RepairConflict {
                id: RuleId::PASTE_DEBRIS,
                cause: ConflictCause::ChangesGraphemeSegmentation,
            }
    }));

    // paste-debris runs before outer-whitespace so "\u{200B} a" trims to "a".
    let label_repairs = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::OUTER_WHITESPACE, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(accept(&label_repairs, "\u{200B} a").as_str(), "a");
}

#[test]
fn a_non_joiner_beside_a_space_punctuation_or_text_end_is_paste_debris() {
    let debris = eval_unrestricted_reject(RuleId::PASTE_DEBRIS);
    let detached = eval_unrestricted_reject(RuleId::DETACHED_MARKS);
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();

    // Persian spellings from the corpus pilot: after the Arabic comma, after tanwin before a
    // space, at the start of a word, after a closing guillemet and at the ends of the text.
    // A non-joiner is a format character, not a combining mark, so detached-marks passes
    // over it wherever it stands.
    type Spans = &'static [(usize, usize)];
    let cases: [(&str, Spans, &str); 7] = [
        (
            "\u{0628}\u{060C}\u{200C} \u{0645}",
            &[(4, 7)],
            "\u{0628}\u{060C} \u{0645}",
        ),
        (
            "\u{0627}\u{064B}\u{200C} \u{0628}",
            &[(4, 7)],
            "\u{0627}\u{064B} \u{0628}",
        ),
        (
            "\u{0631}\u{0627} \u{200C}\u{0647}",
            &[(5, 8)],
            "\u{0631}\u{0627} \u{0647}",
        ),
        ("\u{00BB}\u{200C} \u{0648}", &[(2, 5)], "\u{00BB} \u{0648}"),
        ("\u{0645}\u{200C}", &[(2, 5)], "\u{0645}"),
        ("\u{200C}\u{0645}", &[(0, 3)], "\u{0645}"),
        // Every non-joiner and deletable character in a run beside a space goes in one pass.
        (
            "\u{0628}\u{200C}\u{2060}\u{200C}\u{200B} \u{0628}",
            &[(2, 5), (5, 8), (8, 11), (11, 14)],
            "\u{0628} \u{0628}",
        ),
    ];
    for (input, matches, repaired) in cases {
        let refused = refuse(&debris, input);
        assert_eq!(refused.at(), CheckPoint::Candidate, "{input:?}");
        let found: Vec<_> = refused
            .violations()
            .iter()
            .map(|violation| match violation.location() {
                Location::Exact(sp) => (sp.start, sp.end),
                other => panic!("{input:?}: {other:?}"),
            })
            .collect();
        assert_eq!(found, matches, "{input:?}");
        assert!(passes(&detached, input), "{input:?}");
        assert_eq!(accept(&prose, input).as_str(), repaired, "{input:?}");
    }

    // A kept soft hyphen is a neighbour like any other character, so a non-joiner before it is
    // no debris: prose, which keeps soft hyphens, refuses the non-joiner as an invisible.
    // label removes the soft hyphen in an earlier pass and then deletes the non-joiner.
    let shy = "\u{0628}\u{200C}\u{00AD} \u{0628}";
    assert!(passes(&debris, shy));
    assert_eq!(witnesses(&refuse(&prose, shy)), ["invisibles E[2,5)"]);
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(accept(&label, shy).as_str(), "\u{0628} \u{0628}");

    // After a virama that follows a consonant, at the end of a word, it is debris: the NLCI
    // WinScript and Malar keyboards delete a non-joiner typed before a space or punctuation, and
    // a word-final dead consonant shows its virama without one (The Unicode Standard, 12.1).
    let final_virama = "\u{0915}\u{094D}\u{200C} \u{0937}";
    assert_eq!(
        witnesses(&refuse(&debris, final_virama)),
        ["paste-debris E[6,9)"]
    );
    assert_eq!(
        accept(&prose, final_virama).as_str(),
        "\u{0915}\u{094D} \u{0937}"
    );

    // Between letters, or beside anything but a space or punctuation, it is not debris.
    for input in [
        "\u{0645}\u{06CC}\u{200C}\u{062E}",
        "pay\u{200C}pal",
        "\u{1F469}\u{200C}\u{1F52C}",
        "\u{06F1}\u{200C}\u{0628}",
        "\u{0628}\u{200C}\u{200C}\u{0628}",
    ] {
        assert!(passes(&debris, input), "{input:?}");
    }

    // Deleting the non-joiner would leave the prepended number sign attached to the space.
    let conflict = refuse(&prose, "\u{0600}\u{200C} ");
    assert_eq!(conflict.at(), CheckPoint::Repair(RuleId::PASTE_DEBRIS));
    assert_eq!(
        witnesses(&conflict),
        ["paste-debris segmentation D[0,2)[5,6)"]
    );
}

#[test]
fn blank_rule_refuses_whitespace_and_enumerated_blank_fields_but_allows_empty_and_nonblank() {
    let profile = eval_unrestricted_reject(RuleId::BLANK);

    for ok in ["", "\u{2800}x", " x ", "a\u{200B}b"] {
        assert_eq!(accept(&profile, ok).as_str(), ok, "{ok:?}");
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
        let refused = refuse(&profile, blank);
        assert_rule_refusal(
            &refused,
            CheckPoint::Candidate,
            RuleId::BLANK,
            exact(0, blank.len()),
            MatchKind::BlankField,
            blank,
        );
        assert_eq!(refused.total(), 1, "{blank:?}");

        let utf16: Vec<u16> = blank.encode_utf16().collect();
        let ref16 = refuse(&profile, Input::utf16_units(&utf16));
        assert_rule_refusal(
            &ref16,
            CheckPoint::Candidate,
            RuleId::BLANK,
            exact(0, utf16.len()),
            MatchKind::BlankField,
            blank,
        );
    }

    // After outer-whitespace trims "   " to "", blank does not match "".
    let trimmed = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::OUTER_WHITESPACE, Action::Repair)
        .action(RuleId::BLANK, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(accept(&trimmed, "   ").as_str(), "");
    assert!(!passes(&trimmed, "\u{2800}"));
}

#[test]
fn assumption_removal_and_cross_rule_interactions() {
    // 1. Assumption-removal: each structural guard enforces its guarantee under
    //    Repertoire::unrestricted() with no packs and no sibling rules, and removing
    //    that single rule drops only its own guarantee.
    let unrestricted_empty = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    for (rule, witness) in [
        (RuleId::CONTROLS_EXCEPT_LF, "a\tb"),
        (RuleId::NONSTANDARD_SEPARATORS, "a\u{2028}b"),
        (RuleId::IDEOGRAPHIC_SPACE, "  \u{3000}\u{3000}abc"),
        (
            RuleId::EXCESSIVE_MARKS,
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}",
        ),
        (RuleId::DETACHED_MARKS, " \u{0301}"),
        (RuleId::BLANK, "\u{2800}"),
    ] {
        let isolated = eval_unrestricted_reject(rule);
        let refused = refuse(&isolated, witness);
        assert_eq!(refused.at(), CheckPoint::Candidate);
        assert_eq!(
            refused.count(Subject::Rule(rule)),
            refused.total(),
            "{witness:?}"
        );
        assert_eq!(
            accept(&unrestricted_empty, witness).as_str(),
            witness,
            "removing {rule} should stop refusing {witness:?}"
        );
    }

    // 2. Cross-rule interactions:
    // (a) NFC × joiners: reordering can violate or preserve virama-joiner context.
    let nfc_invis = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    let after_nfc = refuse(&nfc_invis, "\u{0915}\u{0301}\u{094D}\u{200D}");
    assert_eq!(after_nfc.at(), CheckPoint::Output);
    assert_eq!(witnesses(&after_nfc), ["invisibles E[8,11)"]);
    let before_nfc = refuse(&nfc_invis, "\u{0915}\u{094D}\u{0334}\u{200D}");
    assert_eq!(before_nfc.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&before_nfc), ["invisibles E[8,11)"]);
    for valid in ["\u{0915}\u{094D}\u{200D}\u{0937}", "می\u{200C}خواهم"] {
        assert_eq!(accept(&nfc_invis, valid).as_str(), valid);
    }

    // (b) NFC × detached marks: "=\u{0338}" passes detached-marks and normalizes to "≠".
    let nfc_detached = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::NON_NFC, Action::Repair)
        .action(RuleId::DETACHED_MARKS, Action::Reject)
        .build()
        .unwrap();
    let eq_acc = accept(&nfc_detached, "=\u{0338}");
    assert_eq!(eq_acc.as_str(), "≠");
    let eq_re = accept(&nfc_detached, eq_acc.as_str());
    assert_eq!(eq_re.as_str(), "≠");
    assert!(eq_re.repairs().is_empty());

    // (c) Variants × detached marks and variation selectors × detached marks.
    let variants_detached = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::SPACE_VARIANTS, Action::Repair)
        .action(RuleId::HYPHEN_VARIANTS, Action::Repair)
        .action(RuleId::DETACHED_MARKS, Action::Reject)
        .action(RuleId::INVISIBLES, Action::Reject)
        .build()
        .unwrap();
    for ok in [
        "‼️",
        "#\u{FE0F}\u{20E3}",
        "1\u{20DD}",
        "=\u{0338}",
        "☺\u{FE0E}",
        // A no-break space is the base of the mark after it, so space-variants keeps it.
        "\u{00A0}\u{0301}",
    ] {
        assert_eq!(accept(&variants_detached, ok).as_str(), ok, "{ok:?}");
    }
    for (bad, mark) in [("\u{2009}\u{0301}", "[3,5)"), ("\u{2010}\u{0301}", "[3,5)")] {
        let refused = refuse(&variants_detached, bad);
        assert_eq!(refused.at(), CheckPoint::Candidate, "{bad:?}");
        assert_eq!(
            witnesses(&refused),
            [format!("detached-marks E{mark}")],
            "{bad:?}"
        );
    }
    // Registered non-emoji standardized and IVD variation sequences pass both
    // detached-marks and invisibles (as well as unrestricted prose and label),
    // while unregistered bases, chained selectors, and trailing marks are still refused.
    let detached_only = eval_unrestricted_reject(RuleId::DETACHED_MARKS);
    let invis_only = eval_unrestricted_reject(RuleId::INVISIBLES);
    for seq in [
        "0\u{FE00}",
        "\u{3402}\u{E0100}",
        "\u{2018}\u{FE00}",
        "\u{1820}\u{180B}",
    ] {
        assert_eq!(accept(&detached_only, seq).as_str(), seq);
        assert_eq!(accept(&invis_only, seq).as_str(), seq);
    }
    for (bad, selector) in [
        ("A\u{FE00}", "[1,4)"),
        ("\u{3402}\u{E0100}\u{E0100}", "[7,11)"),
    ] {
        let refused = refuse(&invis_only, bad);
        assert_eq!(
            witnesses(&refused),
            [format!("invisibles E{selector}")],
            "{bad:?}"
        );
    }
    let ref_trailing = refuse(&detached_only, "\u{2018}\u{FE00}\u{0301}");
    assert_eq!(witnesses(&ref_trailing), ["detached-marks E[6,8)"]);

    // (d) Blank × trimming × min_limit.
    let label_trim_blank_min = PolicyBuilder::new(Edition::U18)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::PASTE_DEBRIS, Action::Repair)
        .action(RuleId::OUTER_WHITESPACE, Action::Repair)
        .action(RuleId::BLANK, Action::Reject)
        .limit(
            text_policy::Unit::Scalars,
            LimitBounds {
                min: Some(1),
                max: None,
            },
        )
        .build()
        .unwrap();
    // The repairs empty these fields; blank does not match the empty output, the minimum does.
    for emptied in ["   ", "\u{200B}"] {
        let refused = refuse(&label_trim_blank_min, emptied);
        assert_eq!(refused.at(), CheckPoint::Output, "{emptied:?}");
        assert_eq!(
            witnesses(&refused),
            ["scalars:min=1:0 field"],
            "{emptied:?}"
        );
    }
    let refused_braille = refuse(&label_trim_blank_min, " \u{2800} ");
    assert_eq!(refused_braille.at(), CheckPoint::Candidate);
    assert_eq!(witnesses(&refused_braille), ["blank E[1,4)"]);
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
        let with_nfc = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap();
        let without_nfc = with_nfc
            .clone()
            .into_builder()
            .action(RuleId::NON_NFC, Action::Permit)
            .build()
            .unwrap();
        (with_nfc, without_nfc)
    };
    // The violation the output check must find: a rule match, or a repair that still matches.
    let invisible = (RuleId::INVISIBLES, None);
    let debris_again = (RuleId::PASTE_DEBRIS, Some(ConflictCause::StillMatches));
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

    let nfc_invisibles = custom(&[RuleId::NON_NFC], &[RuleId::INVISIBLES]);
    let invisibles = custom(&[], &[RuleId::INVISIBLES]);
    let nfc_debris = custom(&[RuleId::PASTE_DEBRIS, RuleId::NON_NFC], &[]);
    let debris = custom(&[RuleId::PASTE_DEBRIS], &[]);
    let (prose, prose_without_nfc) = field(PresetId::PROSE);
    let (label, label_without_nfc) = field(PresetId::LABEL);

    type Expected = (RuleId, Option<ConflictCause>);
    let mut cases: Vec<(&Policy, &Policy, &str, Expected)> = Vec::new();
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

    for (with_nfc, without_nfc, input, (rule, conflict)) in cases {
        assert_eq!(
            accept(without_nfc, input).as_str(),
            input,
            "{input:?} should pass the candidate check unchanged"
        );
        let refused = refuse(with_nfc, input);
        assert_eq!(refused.at(), CheckPoint::Output, "{input:?}");
        let found =
            refused
                .violations()
                .iter()
                .any(|violation| match (*violation.reason(), conflict) {
                    (Reason::Rule { id, .. }, None) => id == rule,
                    (Reason::RepairConflict { id, cause }, Some(expected)) => {
                        id == rule && cause == expected
                    }
                    _ => false,
                });
        assert!(found, "{input:?}: {:?}", witnesses(&refused));
    }
}

#[test]
fn direction_marks_match_everywhere_and_repair_by_removal() {
    let marks = unrestricted_policy([(RuleId::DIRECTION_MARKS, Action::Reject)]);
    let repair = unrestricted_policy([(RuleId::DIRECTION_MARKS, Action::Repair)]);
    let bidi = unrestricted_policy([(RuleId::DIRECTION_OVERRIDES, Action::Reject)]);
    let invisibles = unrestricted_policy([(RuleId::INVISIBLES, Action::Reject)]);
    for mark in ['\u{200E}', '\u{200F}', '\u{061C}'] {
        // At either edge: a leading mark can turn a viewer's paragraph around.
        for (text, span) in [
            (
                format!("\u{05D3}\u{05D5}\u{05D3}{mark}"),
                exact(6, 6 + mark.len_utf8()),
            ),
            (format!("{mark}abc"), exact(0, mark.len_utf8())),
        ] {
            assert_rule_refusal(
                &refuse(&marks, text.as_str()),
                CheckPoint::Candidate,
                RuleId::DIRECTION_MARKS,
                span,
                scalar_kind(mark),
                &text,
            );
        }
        // Inside, it can reorder what is shown: x.exe reads as the start in an RTL context.
        // The repair removes it, so the name shows its stored order.
        let inside = format!("\u{0635}\u{0648}\u{0631}\u{0629} photo.png{mark}x.exe");
        assert_rule_refusal(
            &refuse(&marks, inside.as_str()),
            CheckPoint::Candidate,
            RuleId::DIRECTION_MARKS,
            exact(18, 18 + mark.len_utf8()),
            scalar_kind(mark),
            &inside,
        );
        assert_eq!(
            accept(&repair, inside.as_str()).as_str(),
            "\u{0635}\u{0648}\u{0631}\u{0629} photo.pngx.exe"
        );
        let alone = format!("{mark}{mark}");
        assert_eq!(refuse(&marks, alone.as_str()).total(), 2, "{alone:?}");
        assert_eq!(accept(&repair, alone.as_str()).as_str(), "");
        // The marks belong to this rule alone.
        assert!(passes(&bidi, inside.as_str()), "{inside:?}");
        assert!(passes(&invisibles, inside.as_str()), "{inside:?}");
    }
    // label rejects the rule: a mark controls reading order, so removing it could change what
    // readers see, and the refusal says so. A field that chooses the repair removes it.
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    let refused = refuse(&label, "\u{05D3}\u{05D5}\u{05D3}\u{200F}  ");
    assert_eq!(witnesses(&refused), ["direction-marks E[6,9)"]);
    let findings = refused.findings(Edition::U18);
    let explanation = findings.get(0).unwrap().explanation().unwrap();
    assert!(
        explanation.next_step.contains("controls reading order"),
        "{}",
        explanation.next_step
    );
    assert_eq!(
        witnesses(&refuse(&label, "a\u{200F}b")),
        ["direction-marks E[1,4)"]
    );
    let chosen = label
        .into_builder()
        .action(RuleId::DIRECTION_MARKS, Action::Repair)
        .build()
        .unwrap();
    let accepted = accept(&chosen, "\u{05D3}\u{05D5}\u{05D3}\u{200F}  ");
    assert_eq!(accepted.as_str(), "\u{05D3}\u{05D5}\u{05D3}");
}

#[test]
fn braille_blanks_pass_beside_braille_and_refuse_elsewhere() {
    let blanks = unrestricted_policy([(RuleId::BLANK_SUBSTITUTES, Action::Reject)]);
    for text in [
        "\u{2813}\u{2811}\u{2800}\u{283A}",
        "\u{2813}\u{2800}\u{2800}\u{2800}\u{283A}",
        "\u{2800}\u{2813}",
        "\u{2813}\u{2800}",
        // The null notehead carrying a stem, and blanks inside hieroglyphic text.
        "\u{1D159}\u{1D165}",
        "\u{13000}\u{13441}\u{13442}\u{13001}",
        "\u{13441}\u{13000}",
    ] {
        assert!(passes(&blanks, text), "{text:?}");
    }
    for (text, spans) in [
        ("\u{2800}", vec!["blank-substitutes E[0,3)"]),
        ("a\u{2800}b", vec!["blank-substitutes E[1,4)"]),
        (
            "\u{2800}\u{2800} x",
            vec!["blank-substitutes E[0,3)", "blank-substitutes E[3,6)"],
        ),
        ("\u{2813} \u{2800}", vec!["blank-substitutes E[4,7)"]),
        // A null notehead with no mark to carry, and Egyptian blanks outside hieroglyphs.
        ("ab\u{1D159}cd", vec!["blank-substitutes E[2,6)"]),
        (
            "\u{1D159}\u{1D159}\u{1D165}",
            vec!["blank-substitutes E[0,4)"],
        ),
        (
            "a\u{13441}\u{13442}b",
            vec!["blank-substitutes E[1,5)", "blank-substitutes E[5,9)"],
        ),
    ] {
        assert_eq!(witnesses(&refuse(&blanks, text)), spans, "{text:?}");
        assert_eq!(
            independent_rule_matches(RuleId::BLANK_SUBSTITUTES, text).len(),
            spans.len(),
            "{text:?}"
        );
    }
}

/// The blank-rendering class is whitespace, the default ignorables and the cited blank glyphs.
/// The glyphs are neither of the first two, and the only default ignorable letters, the Hangul
/// fillers, are refused by `invisibles`.
#[test]
fn the_blank_glyphs_are_neither_whitespace_nor_default_ignorable() {
    let edition = Edition::U18;
    for glyph in ['\u{2800}', '\u{1D159}', '\u{13441}', '\u{13442}'] {
        let classes = edition.classes(glyph);
        assert!(!classes.contains(Class::WhiteSpace), "{glyph:?}");
        assert!(!classes.contains(Class::DefaultIgnorable), "{glyph:?}");
    }
    let invisibles = unrestricted_policy([(RuleId::INVISIBLES, Action::Reject)]);
    let blank = unrestricted_policy([(RuleId::BLANK, Action::Reject)]);
    for filler in ['\u{115F}', '\u{1160}', '\u{3164}', '\u{FFA0}'] {
        assert!(edition.classes(filler).contains(Class::DefaultIgnorable));
        let text = format!("a{filler}b");
        assert!(!passes(&invisibles, text.as_str()), "{text:?}");
        assert!(!passes(&blank, filler.to_string().as_str()), "{filler:?}");
    }
    for text in ["\u{1D159}", "\u{13441} \u{2800}", "\u{2063}\u{FE0F}"] {
        assert!(!passes(&blank, text), "{text:?}");
    }
}

#[test]
fn object_replacements_width_forms_and_source_controls_match_their_scalars() {
    let objects = unrestricted_policy([(RuleId::OBJECT_REPLACEMENTS, Action::Reject)]);
    assert_eq!(
        witnesses(&refuse(&objects, "See \u{FFFC} here")),
        ["object-replacements E[4,7)"]
    );
    assert!(passes(&objects, "\u{FFFD}\u{FFFB}"));

    let replacements = unrestricted_policy([(RuleId::REPLACEMENT_CHARACTERS, Action::Reject)]);
    assert_eq!(
        witnesses(&refuse(&replacements, "caf\u{FFFD}")),
        ["replacement-characters E[3,6)"]
    );
    assert!(passes(&replacements, "\u{FFFC}\u{FFFB}"));
    for &preset in PresetId::ALL {
        let policy = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .build()
            .unwrap();
        if preset == PresetId::SOURCE {
            assert!(passes(&policy, "a\u{FFFD}b"), "{preset}");
            let strict = policy
                .into_builder()
                .action(RuleId::REPLACEMENT_CHARACTERS, Action::Reject)
                .build()
                .unwrap();
            assert_eq!(
                witnesses(&refuse(&strict, "a\u{FFFD}b")),
                ["replacement-characters E[1,4)"],
                "{preset} with replacement-characters=reject"
            );
        } else {
            assert_eq!(
                witnesses(&refuse(&policy, "a\u{FFFD}b")),
                ["replacement-characters E[1,4)"],
                "{preset}"
            );
        }
    }

    // Every <wide> and <narrow> form but U+3000 and U+FFA0, the invisible halfwidth Hangul
    // filler, which is invisibles'.
    let width = unrestricted_policy([(RuleId::WIDTH_FORMS, Action::Reject)]);
    assert!(passes(&width, "\u{5C71}\u{7530}\u{3000}\u{592A}\u{90CE}"));
    for scalar in [
        '\u{FF01}', '\u{FF21}', '\u{FF5E}', '\u{FF71}', '\u{FF9E}', '\u{FFE0}', '\u{FFEE}',
    ] {
        let text = format!("a{scalar}");
        assert_rule_refusal(
            &refuse(&width, text.as_str()),
            CheckPoint::Candidate,
            RuleId::WIDTH_FORMS,
            exact(1, 4),
            scalar_kind(scalar),
            &text,
        );
    }
    for scalar in ['\u{FF00}', '\u{FFA0}', '\u{FFEF}', '\u{2460}', '\u{FB01}'] {
        assert!(passes(&width, format!("a{scalar}").as_str()), "{scalar:?}");
    }
}

#[test]
fn source_preset_changes_nothing_and_refuses_hidden_and_terminal_characters() {
    let source = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::SOURCE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    // Layout, LF and CRLF line endings, NFD, typography, Braille and joiners that spelling
    // needs pass unchanged.
    for text in [
        "fn main() {\r\n\tlet x = 1;   \r\n}\n\n",
        "cafe\u{0301} \u{00A0} a  b \u{2011}",
        "\u{2801}\u{2800}\u{2803} \u{FF41} \u{3042}\u{3000}\u{3044}",
        "\u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}",
    ] {
        let accepted = accept(&source, text);
        assert_eq!(accepted.as_str(), text);
        assert!(accepted.repairs().is_empty());
    }
    for (text, refused) in [
        ("x = \"\u{202E}admin\"", "direction-overrides E[5,8)"),
        ("user\u{200B} = 1", "invisibles E[4,7)"),
        ("x\u{E0061}\u{E0062}", "tag-payloads E[1,9)"),
        ("print(\"\u{001B}[31m\")", "source-controls E[7,8)"),
        // Everything a reviewer calls hidden: direction marks, soft hyphens, the JavaScript line
        // terminators, object placeholders, Braille blanks, unassigned code points and
        // noncharacters, and a lone CR.
        ("a\u{200E}b", "direction-marks E[1,4)"),
        // A direction mark at the very start or end, too.
        ("\u{200F}// note", "direction-marks E[0,3)"),
        (
            "\u{05E9}\u{05DC}\u{05D5}\u{05DD}\u{200F}",
            "direction-marks E[8,11)",
        ),
        ("a\u{200F}b", "direction-marks E[1,4)"),
        ("a\u{061C}b", "direction-marks E[1,3)"),
        ("a\u{00AD}b", "soft-hyphens E[1,3)"),
        ("a\u{2028}b", "nonstandard-separators E[1,4)"),
        ("a\u{2029}b", "nonstandard-separators E[1,4)"),
        ("a\u{FFFC}b", "object-replacements E[1,4)"),
        ("a\u{2800}b", "blank-substitutes E[1,4)"),
        ("a\u{0378}b", "unassigned E[1,3)"),
        ("a\u{FFFE}b", "unassigned E[1,4)"),
        ("ok\rfailed", "source-controls E[2,3)"),
    ] {
        assert!(
            witnesses(&refuse(&source, text)).contains(&refused.to_owned()),
            "{text:?}"
        );
    }
}

#[test]
fn detached_marks_pass_over_format_extenders() {
    let detached = unrestricted_policy([(RuleId::DETACHED_MARKS, Action::Reject)]);
    // Tag characters and U+200C extend a cluster but are format characters, which other rules
    // judge; a variation selector and a halfwidth voicing mark are not. An emoji modifier with no
    // base is a skin-tone swatch of its own, as a CLDR annotation key writes it.
    for text in [
        "noon!\u{E0068}\u{E0069}",
        "! \u{E0068}",
        "\u{E0068}",
        "a \u{200C}b",
        "\u{200C}a",
        "\u{1F3FF}",
        "(\u{1F3FB})",
        "cp=\"\u{1F3FB}\"",
        "\u{1F3FB}\u{1F3FC}",
        "\u{1F44B}\u{1F3FD}",
    ] {
        assert!(passes(&detached, text), "{text:?}");
    }
    for (text, span) in [
        ("! \u{0301}", "detached-marks E[2,4)"),
        ("! \u{FE0F}", "detached-marks E[2,5)"),
        (" \u{FF9E}", "detached-marks E[1,4)"),
        // The swatch exemption covers the modifier alone, not a mark or selector before it, and
        // not one directly after white space, whose grapheme cluster it extends.
        (" \u{0301}\u{1F3FB}", "detached-marks E[1,3)"),
        (" \u{1F3FB}", "detached-marks E[1,5)"),
        ("a\u{00A0}\u{1F3FB}", "detached-marks E[3,7)"),
        ("!\u{E0068}\u{0301}", "detached-marks E[5,7)"),
    ] {
        assert_eq!(witnesses(&refuse(&detached, text)), [span], "{text:?}");
    }
    // A field that refuses emoji still refuses the swatch.
    let emoji = unrestricted_policy([(RuleId::EMOJI, Action::Reject)]);
    assert_eq!(witnesses(&refuse(&emoji, "(\u{1F3FB})")), ["emoji E[1,5)"]);
}

/// The 13 prepended concatenation marks (`Prepended_Concatenation_Mark`, PropList.txt) are visible
/// signs that span what follows them, so `invisibles` passes them alone and in context, and every
/// preset keeps them unchanged; their general category stays Cf. U+070F SYRIAC ABBREVIATION MARK
/// is an overline stroke over the letters after it: HarfBuzz draws it with Noto Sans Syriac alone
/// and over two letters, so it is no invisible misuse either.
#[test]
fn prepended_concatenation_marks_are_visible_signs() {
    let marks = [
        '\u{0600}',
        '\u{0601}',
        '\u{0602}',
        '\u{0603}',
        '\u{0604}',
        '\u{0605}',
        '\u{06DD}',
        '\u{070F}',
        '\u{0890}',
        '\u{0891}',
        '\u{08E2}',
        '\u{110BD}',
        '\u{110CD}',
    ];
    let invisibles = eval_unrestricted_reject(RuleId::INVISIBLES);
    for mark in marks {
        assert!(
            Edition::U18.classes(mark).contains(Class::Format),
            "{mark:?}"
        );
        for text in [
            mark.to_string(),
            format!("{mark}\u{0661}\u{0662}\u{0663}"),
            format!("a {mark} b"),
        ] {
            assert!(passes(&invisibles, text.as_str()), "{text:?}");
            assert!(
                inspected_matches(RuleId::INVISIBLES, &text).is_empty(),
                "{text:?}"
            );
        }
    }
    // Every preset keeps them, alone and in context: an Arabic year sign before digits, a Syriac
    // abbreviation over two letters and a Kaithi number sign before a letter.
    for preset in PresetId::ALL {
        let policy = PolicyBuilder::new(Edition::U18)
            .preset(*preset)
            .build()
            .unwrap();
        for text in [
            "\u{0601}\u{0661}\u{0664}\u{0664}\u{0665}",
            "\u{070F}\u{0710}\u{0712}",
            "\u{070F}",
            "\u{110BD}\u{11083}",
        ] {
            assert_eq!(accept(&policy, text).as_str(), text, "{preset} {text:?}");
        }
    }
    // Other format characters are still invisible.
    assert_eq!(
        witnesses(&refuse(&invisibles, "\u{0661}\u{200B}\u{0662}")),
        ["invisibles E[2,5)"]
    );
}

#[test]
fn joiners_pass_where_an_orthography_writes_them_and_nowhere_else() {
    let invisibles = unrestricted_policy([
        (RuleId::INVISIBLES, Action::Reject),
        (RuleId::DETACHED_MARKS, Action::Reject),
    ]);
    for text in [
        // Bengali ra-phala, and ZWJ before the virama after another consonant.
        "\u{09B0}\u{200D}\u{09CD}\u{09AF}",
        "\u{09AC}\u{200D}\u{09CD}\u{09AF}",
        // A Persian suffix after Extended Arabic-Indic and Arabic-Indic digits.
        "\u{06F1}\u{06F2}\u{200C}\u{0645}\u{0627}\u{0647}",
        "\u{0661}\u{200C}\u{0645}",
        // ZWJ after a dual-joining letter at the end of a word or the text.
        "\u{06A9}\u{200D}",
        "\u{06A9}\u{200D} \u{0628}",
        "\u{0628}\u{064E}\u{200D}.",
        // ZWJ between a dual-joining letter and one that joins on its right, which means ZWJ
        // ZWNJ ZWJ: both joined, no ligature.
        "\u{06A9}\u{200D}\u{062A}",
        "\u{0644}\u{064E}\u{200D}\u{0627}",
    ] {
        assert!(passes(&invisibles, text), "{text:?}");
    }
    for (text, refused) in [
        // ZWJ before a Bengali consonant, before another script's virama, or after a Latin
        // letter.
        ("\u{09B0}\u{200D}\u{09AF}", "invisibles E[3,6)"),
        ("a\u{200D}\u{09CD}", "invisibles E[1,4)"),
        // ZWNJ after an ASCII digit, or after an Arabic digit before a Latin letter.
        ("12\u{200C}ab", "invisibles E[2,5)"),
        ("\u{0661}\u{200C}a", "invisibles E[2,5)"),
        // ZWJ before a letter that does not join, between a right-joining letter and a letter,
        // before a Latin letter, after a right-joining letter at a word end, or after a
        // Latin letter.
        ("\u{06A9}\u{200D}\u{0621}", "invisibles E[2,5)"),
        ("\u{062F}\u{200D}\u{0645}", "invisibles E[2,5)"),
        ("\u{06A9}\u{200D}b", "invisibles E[2,5)"),
        ("\u{062F}\u{200D}", "invisibles E[2,5)"),
        ("pay\u{200D}", "invisibles E[3,6)"),
    ] {
        assert_eq!(witnesses(&refuse(&invisibles, text)), [refused], "{text:?}");
    }
    // A doubled ZWJ between joining letters is no ligature control: both are refused.
    assert_eq!(
        witnesses(&refuse(&invisibles, "\u{06A9}\u{200D}\u{200D}\u{062A}")),
        ["invisibles E[2,5)", "invisibles E[5,8)"]
    );
}

#[test]
fn mixed_script_words_join_across_digits_and_admit_greek_symbols() {
    let mixed = unrestricted_policy([(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)]);
    for (text, refused) in [
        ("a1\u{0430}", "mixed-script-words E[0,4)"),
        ("abc2\u{0430} x", "mixed-script-words E[0,6)"),
        // An underscore ends a word, so the mixed word before it is one word.
        ("p\u{0430}y_x", "mixed-script-words E[0,4)"),
        // The word ends at its last letter, not after the digits that follow it.
        ("\u{0430}b12 x", "mixed-script-words E[0,3)"),
        // Omicron looks like o.
        ("g\u{03BF}ogle", "mixed-script-words E[0,7)"),
        // A listed Greek letter counts as Latin, not as Cyrillic.
        ("\u{0394}\u{0434}", "mixed-script-words E[0,4)"),
    ] {
        assert_eq!(witnesses(&refuse(&mixed, text)), [refused], "{text:?}");
    }
    for text in [
        "5\u{03BC}s",
        "\u{0394}t = 5",
        "3\u{03A9}m",
        "2\u{03C0}r",
        "\u{03BB}max",
        "COVID19",
        "\u{0414}\u{043E}\u{043C}2",
        "x_1",
        "v_\u{0430}",
        "\u{03BB}\u{03CC}\u{03B3}\u{03BF}\u{03C2}",
        "hand\u{00AD}book",
    ] {
        assert!(passes(&mixed, text), "{text:?}");
    }
}

#[test]
fn mixed_script_words_see_through_transparent_characters() {
    let prose_any = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .build()
        .unwrap();
    let prose_lat_cyr = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::LATIN_TEXT, PackId::CYRILLIC_TEXT]).unwrap(),
        ))
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .build()
        .unwrap();
    let label_any = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    let label_lat_cyr = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::LATIN_TEXT, PackId::CYRILLIC_TEXT]).unwrap(),
        ))
        .build()
        .unwrap();

    for ch in ['\u{00AD}', '\u{2060}', '\u{200E}', '\u{200F}', '\u{061C}'] {
        let word = format!("p{ch}\u{0430}{ch}ypal");
        let end = word.len();
        let expected = format!("mixed-script-words E[0,{end})");
        assert_eq!(
            witnesses(&refuse(&prose_any, word.as_str())),
            std::slice::from_ref(&expected),
            "{word:?}"
        );
        if ch == '\u{00AD}' {
            assert_eq!(
                witnesses(&refuse(&prose_lat_cyr, word.as_str())),
                [expected],
                "{word:?}"
            );
        } else {
            assert!(
                witnesses(&refuse(&prose_lat_cyr, word.as_str())).contains(&expected),
                "{word:?}"
            );
        }
        assert!(
            refuse(&label_any, word.as_str())
                .violations()
                .iter()
                .any(|v| matches!(
                    v.reason(),
                    Reason::Rule {
                        id: RuleId::MIXED_SCRIPT_WORDS,
                        ..
                    }
                )),
            "label:any should refuse mixed-script-words for {word:?}"
        );
        assert!(
            refuse(&label_lat_cyr, word.as_str())
                .violations()
                .iter()
                .any(|v| matches!(
                    v.reason(),
                    Reason::Rule {
                        id: RuleId::MIXED_SCRIPT_WORDS,
                        ..
                    }
                )),
            "label:lat+cyr should refuse mixed-script-words for {word:?}"
        );
    }

    // Leading and trailing transparent characters do not widen the match span.
    let padded = "\u{00AD}p\u{0430}ypal\u{00AD}";
    assert_eq!(
        witnesses(&refuse(&prose_any, padded)),
        ["mixed-script-words E[2,9)"]
    );
    assert!(passes(&prose_any, "hand\u{00AD}book"));
    assert!(passes(&prose_lat_cyr, "hand\u{00AD}book"));
}

#[test]
fn mixed_script_words_do_not_end_at_digit_after_unspaced_lookalike() {
    let mixed = unrestricted_policy([(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)]);
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    let prose_mixed = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .build()
        .unwrap();

    for (word, label_expected) in [
        ("g\u{101D}1ogle", "mixed-script-words E[0,9)"),
        ("g\u{101D}\u{00AD}ogle", "mixed-script-words D[0,4)[6,10)"),
    ] {
        let expected = format!("mixed-script-words E[0,{})", word.len());
        assert_eq!(
            witnesses(&refuse(&mixed, word)),
            std::slice::from_ref(&expected),
            "{word:?}"
        );
        assert_eq!(
            witnesses(&refuse(&label, word)),
            [label_expected],
            "{word:?}"
        );
        assert_eq!(
            witnesses(&refuse(&prose_mixed, word)),
            [expected],
            "{word:?}"
        );
    }

    // Legitimate boundaries without enclosing same-script letters still pass.
    for text in [
        "\u{0E15}\u{0E49}\u{0E2D}\u{0E07}wfh\u{0E23}\u{0E31}\u{0E1A}",
        "100m\u{3068}200m",
        "\u{0E01}123a",
        // An underscore ends the word before the unspaced letter could sit between Latin ones.
        "p\u{101D}_ypal",
    ] {
        assert!(passes(&mixed, text), "{text:?}");
    }
}

/// A U+00A0 directly before a combining mark is that mark's base, where The Unicode Standard shows
/// a mark alone (section 2.11.4): no whitespace repair rewrites or trims it, so `label` passes what
/// `detached-marks` passes, as in a commit subject naming a Telugu vowel sign.
#[test]
fn label_keeps_a_no_break_space_that_carries_a_mark() {
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    for (text, accepted) in [
        // space-variants keeps the base.
        ("sign \u{00A0}\u{0C3E} here", "sign \u{00A0}\u{0C3E} here"),
        // outer-whitespace ends the leading run before it.
        ("  \u{00A0}\u{0301}x", "\u{00A0}\u{0301}x"),
        ("\u{00A0}\u{0301}", "\u{00A0}\u{0301}"),
        // repeated-spaces ends the run before it.
        ("a  \u{00A0}\u{0301}", "a \u{00A0}\u{0301}"),
        ("a\u{00A0}\u{00A0}\u{0301}", "a \u{00A0}\u{0301}"),
        // Any other no-break space is still a space.
        ("10\u{00A0}000", "10 000"),
    ] {
        assert_eq!(accept(&label, text).as_str(), accepted, "{text:?}");
    }
    // A mark takes U+00A0 as its base only directly after it, so a joiner between them leaves the
    // mark detached, as after any space.
    let refused = refuse(&label, "a\u{00A0}\u{200D}\u{0301}");
    assert!(
        witnesses(&refused)
            .iter()
            .any(|w| w.starts_with("detached-marks")),
        "{:?}",
        witnesses(&refused)
    );
    // prose keeps a trailing no-break space that carries a mark: line-end trimming finds no
    // whitespace before the mark.
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .build()
        .unwrap();
    assert_eq!(
        accept(&prose, "a\u{00A0}\u{0301}\n").as_str(),
        "a\u{00A0}\u{0301}\n"
    );
}

/// A permit on one direction-control rule admits exactly its characters, under a writing-system
/// repertoire too: the repertoire leaves them to the rules, and the other two rules still refuse
/// theirs.
#[test]
fn permitting_embeddings_admits_embeddings_and_nothing_else() {
    for preset in [PresetId::LABEL, PresetId::SOURCE] {
        let policy = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
            .action(RuleId::DIRECTION_EMBEDDINGS, Action::Permit)
            .build()
            .unwrap();
        assert!(passes(&policy, "abc \u{202B}x\u{202C}"), "{preset}");
        assert_eq!(
            witnesses(&refuse(&policy, "abc \u{202E}x")),
            ["direction-overrides E[4,7)"],
            "{preset}"
        );
        assert_eq!(
            witnesses(&refuse(&policy, "abc \u{2067}x\u{2069}")),
            ["direction-isolates E[4,7)", "direction-isolates E[8,11)"],
            "{preset}"
        );
    }
}

/// A repair that moves a U+200C into the cluster before it changes nothing a reader sees, so it
/// is no grapheme conflict: under `label` a stray non-joiner after a tab or a soft hyphen is
/// judged as if the tab or soft hyphen had not been there.
#[test]
fn a_non_joiner_after_a_repaired_tab_or_soft_hyphen_is_judged_where_it_lands() {
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    // Beside the space the tab became, it is paste debris and removed.
    assert_eq!(accept(&label, "ab\t\u{200C}cd").as_str(), "ab cd");
    // Between Persian letters once the soft hyphen is gone, it is the plural's non-joiner.
    assert_eq!(
        accept(
            &label,
            "\u{06A9}\u{0627}\u{0631}\u{00AD}\u{200C}\u{0647}\u{0627}"
        )
        .as_str(),
        "\u{06A9}\u{0627}\u{0631}\u{200C}\u{0647}\u{0627}"
    );
    // Between Latin letters it is an invisible character with no role.
    assert_eq!(
        witnesses(&refuse(&label, "ab\u{00AD}\u{200C}cd")),
        ["invisibles E[4,7)"]
    );
    // A repair that moves a visible mark to another letter still conflicts.
    assert_eq!(
        refuse(&label, "e\u{200B}\u{0301}x").at(),
        CheckPoint::Repair(RuleId::PASTE_DEBRIS)
    );
}

#[test]
fn label_folds_an_ideographic_space_outside_cjk_text_and_permitting_it_keeps_it() {
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    for (text, accepted) in [
        ("John\u{3000}Smith", "John Smith"),
        // Beside fullwidth ASCII forms (U+FF01..=U+FF5E) it stays.
        ("\u{FF2A}\u{3000}\u{FF33}", "\u{FF2A}\u{3000}\u{FF33}"),
        ("\u{FF23}\u{3000}\u{FF12}", "\u{FF23}\u{3000}\u{FF12}"),
        ("\u{FF01}\u{3000}a", "\u{FF01}\u{3000}a"),
        ("a\u{3000}\u{FF5E}", "a\u{3000}\u{FF5E}"),
        // Beside CJK text it stays.
        (
            "\u{7530}\u{4E2D}\u{3000}\u{592A}\u{90CE}",
            "\u{7530}\u{4E2D}\u{3000}\u{592A}\u{90CE}",
        ),
        (
            "Taro\u{3000}\u{7530}\u{4E2D}",
            "Taro\u{3000}\u{7530}\u{4E2D}",
        ),
    ] {
        assert_eq!(accept(&label, text).as_str(), accepted, "{text:?}");
    }
    // Two of them leave two spaces, which label writes as one.
    assert_eq!(accept(&label, "a\u{3000}\u{3000}b").as_str(), "a b");
    // Two beside CJK text stay ideographic, and become one.
    assert_eq!(
        accept(&label, "\u{7530}\u{4E2D}\u{3000}\u{3000}\u{592A}").as_str(),
        "\u{7530}\u{4E2D}\u{3000}\u{592A}"
    );
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .build()
        .unwrap();
    assert_eq!(
        accept(&prose, "\u{FF23}\u{3000}\u{FF12}").as_str(),
        "\u{FF23}\u{3000}\u{FF12}"
    );
    assert_eq!(
        accept(&prose, "\u{FF23}\u{3000}\u{3000}\u{FF12}").as_str(),
        "\u{FF23}\u{3000}\u{3000}\u{FF12}"
    );
    assert_eq!(
        witnesses(&refuse(&prose, "John\u{3000}Smith")),
        ["ideographic-space E[4,7)"]
    );
    assert_eq!(
        witnesses(&refuse(&prose, "C\u{3000}2")),
        ["ideographic-space E[1,4)"]
    );
    // A Japanese forum field permits it and keeps it, in prose and in label; nothing else changes:
    // the Ogham space between Latin words is still refused.
    for preset in [PresetId::PROSE, PresetId::LABEL] {
        let kept = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .action(RuleId::IDEOGRAPHIC_SPACE, Action::Permit)
            .build()
            .unwrap();
        assert_eq!(
            accept(&kept, "Python\u{3000}venv").as_str(),
            "Python\u{3000}venv",
            "{preset}"
        );
        assert!(!passes(&kept, "Python\u{1680}venv"), "{preset}");
    }
    let source = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::SOURCE)
        .build()
        .unwrap();
    assert_eq!(
        accept(&source, "\u{FF23}\u{3000}\u{FF12}").as_str(),
        "\u{FF23}\u{3000}\u{FF12}"
    );
}

/// The joiners and zero-width spaces of spellings that real text uses but no source documents
/// are refused by every preset under a match kind that names the spelling, and no repair deletes
/// them, at the end of a word as anywhere else; each occurrence counts, past the ones a refusal
/// keeps.
#[test]
fn unresolved_spellings_are_refused_never_deleted() {
    let debris = eval_unrestricted_reject(RuleId::PASTE_DEBRIS);
    let cases: [(&str, MatchKind, (usize, usize)); 6] = [
        // Both joiners after a virama are one match, at a word end too.
        (
            "\u{0CB8}\u{0CCD}\u{200D}\u{200C}\u{0C97}",
            MatchKind::ViramaJoinerPair,
            (6, 12),
        ),
        (
            "\u{0CB8}\u{0CCD}\u{200C}\u{200D} \u{0C97}",
            MatchKind::ViramaJoinerPair,
            (6, 12),
        ),
        (
            "\u{0D2E}\u{0D41}\u{0D24}\u{0D7D}\u{200C}",
            MatchKind::ChilluNonJoiner { scalar: '\u{200C}' },
            (12, 15),
        ),
        (
            "\u{0C38}\u{0C4D}\u{200B}\u{0C32}\u{0C4B}",
            MatchKind::ViramaZeroWidthSpace { scalar: '\u{200B}' },
            (6, 9),
        ),
        (
            "\u{1C60}\u{1C5A}\u{200C} \u{1C60}",
            MatchKind::OlChikiNonJoiner { scalar: '\u{200C}' },
            (6, 9),
        ),
        (
            "\u{0DB1}\u{0DD0}\u{200C}\u{200C}\u{0D9F}",
            MatchKind::SinhalaVowelSignNonJoiner { scalar: '\u{200C}' },
            (6, 9),
        ),
    ];
    for (text, kind, (start, end)) in cases {
        assert!(passes(&debris, text), "{text:?}");
        for preset in [PresetId::PROSE, PresetId::LABEL, PresetId::SOURCE] {
            let policy = PolicyBuilder::new(Edition::U18)
                .preset(preset)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap();
            let refused = refuse(&policy, text);
            let first = refused
                .violations()
                .iter()
                .find(|v| {
                    matches!(
                        v.reason(),
                        Reason::Rule {
                            id: RuleId::INVISIBLES,
                            ..
                        }
                    )
                })
                .unwrap_or_else(|| panic!("{preset}: {text:?}: {:?}", witnesses(&refused)));
            assert_eq!(
                first.reason(),
                &Reason::Rule {
                    id: RuleId::INVISIBLES,
                    kind
                },
                "{preset}: {text:?}"
            );
            assert_eq!(
                Place::location(first.location()),
                exact(start, end),
                "{preset}: {text:?}"
            );
        }
    }
    // A run of non-joiners after a Sinhala vowel sign: each is one occurrence of the spelling.
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    assert_eq!(
        witnesses(&refuse(&prose, "\u{0DB1}\u{0DD0}\u{200C}\u{200C}\u{0D9F}")),
        ["invisibles E[6,9)", "invisibles E[9,12)"]
    );
    // Every occurrence counts, past the 64 a refusal keeps, and none is deleted.
    let many = "\u{0D2E}\u{0D41}\u{0D24}\u{0D7D}\u{200C} ".repeat(70);
    let refused = refuse(&prose, many.as_str());
    assert_eq!(refused.total(), 70);
    assert!(refused.is_truncated());
}

/// A non-joiner after a virama at the end of a word is paste debris: the NLCI WinScript keyboards
/// for nine Indic scripts and the Malar keyboards delete one typed before a space or punctuation,
/// and The Unicode Standard (12.1, "Dead Consonants") shows a word-final dead consonant with its
/// virama and no joiner. `prose` and `label` remove it, `source` refuses it, and inside a
/// word, before a consonant, it is the documented explicit virama and passes everywhere.
#[test]
fn a_non_joiner_after_a_word_final_virama_is_removed() {
    let [prose, label, source] =
        [PresetId::PROSE, PresetId::LABEL, PresetId::SOURCE].map(|preset| {
            PolicyBuilder::new(Edition::U18)
                .preset(preset)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap()
        });
    for (text, accepted, (start, end)) in [
        // Kannada at the end of the text, Malayalam before a full stop, Telugu before a space,
        // a run of two in Odia, Nepali before a danda, Bengali before a comma.
        (
            "\u{0C86}\u{0CAB}\u{0CCD}\u{200C}",
            "\u{0C86}\u{0CAB}\u{0CCD}",
            (9, 12),
        ),
        ("\u{0D28}\u{0D4D}\u{200C}.", "\u{0D28}\u{0D4D}.", (6, 9)),
        (
            "\u{0C32}\u{0C4D}\u{200C} \u{0C15}",
            "\u{0C32}\u{0C4D} \u{0C15}",
            (6, 9),
        ),
        (
            "\u{0B28}\u{0B4D}\u{200C}\u{200C} \u{0B15}",
            "\u{0B28}\u{0B4D} \u{0B15}",
            (6, 9),
        ),
        (
            "\u{0915}\u{094D}\u{200C}\u{0964}",
            "\u{0915}\u{094D}\u{0964}",
            (6, 9),
        ),
        (
            "\u{0995}\u{09CD}\u{200C}, \u{0996}",
            "\u{0995}\u{09CD}, \u{0996}",
            (6, 9),
        ),
    ] {
        assert_eq!(accept(&prose, text).as_str(), accepted, "{text:?}");
        assert_eq!(accept(&label, text).as_str(), accepted, "{text:?}");
        let refused = refuse(&source, text);
        let first = refused.violations().first().unwrap();
        assert_eq!(
            first.reason(),
            &Reason::Rule {
                id: RuleId::INVISIBLES,
                kind: scalar_kind('\u{200C}'),
            },
            "{text:?}"
        );
        assert_eq!(
            Place::location(first.location()),
            exact(start, end),
            "{text:?}"
        );
    }
    // Inside a word, before a consonant, a non-joiner after a virama still passes.
    for policy in [&prose, &label, &source] {
        assert!(passes(policy, "\u{0C95}\u{0CCD}\u{200C}\u{0C95}"));
    }
    // Past the 64 places a refusal keeps, every one goes.
    let many = "\u{0C86}\u{0CAB}\u{0CCD}\u{200C} ".repeat(70);
    assert_eq!(
        accept(&prose, many.as_str()).as_str(),
        "\u{0C86}\u{0CAB}\u{0CCD} ".repeat(70).trim_end()
    );
}

/// `paste-debris` keeps one of a run of the same direction mark or of soft hyphens, also across
/// a U+200B or U+2060 it deletes between them, so `prose` repairs the run and its output passes
/// again unchanged; a run of different direction marks stays as written, `label` refuses the
/// mark that is left and `source` refuses every one.
#[test]
fn a_run_of_one_direction_mark_or_of_soft_hyphens_keeps_one() {
    let [prose, label, source] =
        [PresetId::PROSE, PresetId::LABEL, PresetId::SOURCE].map(|preset| {
            PolicyBuilder::new(Edition::U18)
                .preset(preset)
                .repertoire(Repertoire::unrestricted())
                .build()
                .unwrap()
        });
    for (text, accepted) in [
        ("\u{05E9}\u{200F}\u{200F} 5", "\u{05E9}\u{200F} 5"),
        ("a\u{200E}\u{200E}\u{200E}b", "a\u{200E}b"),
        ("\u{0628}\u{061C}\u{061C}1", "\u{0628}\u{061C}1"),
        ("ex\u{00AD}\u{00AD}ample", "ex\u{00AD}ample"),
        // Across what the same pass deletes between them.
        ("a\u{200E}\u{200B}\u{200E}b", "a\u{200E}b"),
        ("ex\u{00AD}\u{2060}\u{00AD}ample", "ex\u{00AD}ample"),
        // Beside a line end, a digit and punctuation.
        ("1\u{200F}\u{200F}\n2", "1\u{200F}\n2"),
        ("(\u{200E}\u{200E})", "(\u{200E})"),
    ] {
        let output = accept(&prose, text);
        assert_eq!(output.as_str(), accepted, "{text:?}");
        assert!(passes(&prose, accepted), "{accepted:?}");
        assert_eq!(
            witnesses(&refuse(&source, text))[0].split(' ').next(),
            Some(if text.contains('\u{00AD}') {
                "soft-hyphens"
            } else {
                "direction-marks"
            }),
            "{text:?}"
        );
    }
    // A run of different marks, or marks apart, stays.
    for text in [
        "a\u{200F}\u{200E}b",
        "a\u{200E}\u{200F}\u{200E}b",
        "a\u{200E}x\u{200E}b",
        "a\u{00AD}\u{200E}\u{00AD}b",
    ] {
        assert!(passes(&prose, text), "{text:?}");
    }
    // label deletes the second and refuses the first.
    assert_eq!(
        witnesses(&refuse(&label, "a\u{200E}\u{200E}b")),
        ["direction-marks E[1,4)"]
    );
}

/// The superscript and subscript digits and the ordinal and modifier letters that the
/// writing-system packs admit pass `styled-alphanumerics`, so `label` accepts them wherever they
/// stand: units, formulas, exponents and ordinals. The other superscript and subscript letters
/// are still refused.
#[test]
fn the_superscripts_and_subscripts_the_packs_admit_pass_label() {
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::unrestricted())
        .build()
        .unwrap();
    for text in [
        "50 m\u{00B2}",
        "5 km\u{00B3}",
        "2\u{00B2}",
        "x\u{2074}",
        "CO\u{2082}",
        "1\u{1D49}\u{02B3}",
        "g\u{02B7}",
        "m\u{00B2}\u{0301}",
    ] {
        assert!(passes(&label, text), "{text:?}");
    }
    for (text, start) in [("x\u{02B0}", 1), ("n\u{207F}", 1), ("a\u{2090}", 1)] {
        assert_eq!(
            witnesses(&refuse(&label, text))
                .iter()
                .filter(|w| w.starts_with("styled-alphanumerics"))
                .map(String::as_str)
                .collect::<Vec<_>>()
                .first()
                .map(|w| w.contains(&format!("[{start},"))),
            Some(true),
            "{text:?}"
        );
    }
}

/// U+180E MONGOLIAN VOWEL SEPARATOR before a word-final A or E passes every preset: The Unicode
/// Standard documents it as the break that tells qana, the wall of a tent, from qana without it
/// (section 13.5, Figure 13-10), after a Hudum letter that may carry a free variation selector.
/// Before a letter, doubled, after a Todo or Latin letter, or before a separated suffix, it stays
/// refused.
#[test]
fn a_mongolian_vowel_separator_before_a_final_vowel_passes() {
    let presets = [PresetId::PROSE, PresetId::LABEL, PresetId::SOURCE].map(|preset| {
        PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap()
    });
    let inspect_rule = eval_unrestricted_reject(RuleId::INVISIBLES);
    for text in [
        "\u{182C}\u{1820}\u{1828}\u{180E}\u{1820}",
        "\u{1832}\u{1823}\u{182D}\u{180E}\u{1820} \u{1820}\u{182A}",
        "\u{182C}\u{1820}\u{1828}\u{180B}\u{180E}\u{1820}\u{1803}",
        "\u{182D}\u{1821}\u{1837}\u{180E}\u{1821}",
        "\u{1887}\u{180E}\u{1820}",
    ] {
        for policy in &presets {
            assert!(passes(policy, text), "{text:?}");
        }
        assert!(passes(&inspect_rule, text), "{text:?}");
    }
    for text in [
        // An A that does not end the word, two separators, a Todo or a Latin letter before it,
        // a final vowel with a selector after it, and a separated suffix.
        "\u{182C}\u{1820}\u{1828}\u{180E}\u{1820}\u{1828}",
        "\u{182C}\u{1820}\u{1828}\u{180E}\u{180E}\u{1820}",
        "\u{1844}\u{1848}\u{180E}\u{1820}",
        "a\u{180E}\u{1820}",
        "\u{182C}\u{1820}\u{1828}\u{180E}\u{1820}\u{180B}",
        "\u{182E}\u{1823}\u{1829}\u{182D}\u{1823}\u{182F}\u{180E}\u{1824}\u{1828}",
        "\u{180E}\u{1820}",
    ] {
        for policy in &presets {
            assert!(
                witnesses(&refuse(policy, text))
                    .iter()
                    .any(|w| w.starts_with("invisibles")),
                "{text:?}"
            );
        }
    }
}

/// The joiners The Unicode Standard and the Marathi contribution L2/07-255 document in Indic
/// scripts pass every preset unchanged, and the same joiners beside other letters are refused.
#[test]
fn documented_indic_joiners_pass_and_their_near_misses_are_refused() {
    let presets = [PresetId::PROSE, PresetId::LABEL, PresetId::SOURCE].map(|preset| {
        PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap()
    });
    for text in [
        // RA ZWJ VIRAMA before a consonant: Devanagari, Telugu and Kannada.
        "\u{0930}\u{200D}\u{094D}\u{092F}",
        "\u{0C30}\u{200D}\u{0C4D}\u{0C2E}",
        "\u{0CB0}\u{200D}\u{0CCD}\u{0C95}",
        // Any consonant, ZWJ, virama, consonant: Oriya half-form, Sinhala touching conjunct.
        "\u{0B19}\u{200D}\u{0B4D}\u{0B15}",
        "\u{0DAF}\u{200D}\u{0DCA}\u{0DB0}",
        // Malayalam traditional and reformed conjuncts.
        "\u{0D15}\u{200D}\u{0D4D}\u{0D30}",
        "\u{0D15}\u{200C}\u{0D4D}\u{0D30}",
        // Bengali consonant-vowel ligatures, requested and blocked, also at a word end.
        "\u{0997}\u{200D}\u{09C1}\u{09A3}",
        "\u{09B9}\u{200C}\u{09C3}",
        "\u{0985}\u{09A8}\u{09C1}\u{0997}\u{200C}\u{09C1}",
        // Bengali jihvamuliya before KA, the Oriya om, and the Marathi A ZWJ CANDRA E.
        "\u{1CF5}\u{200C}\u{0995}",
        "\u{0B13}\u{200D}\u{0B01}",
        "\u{0B13}\u{200C}\u{0B01}",
        "\u{0905}\u{200D}\u{0945}\u{0932}",
    ] {
        for policy in &presets {
            assert_eq!(accept(policy, text).as_str(), text, "{policy}: {text:?}");
        }
    }
    for text in [
        // RA rules take RA only, and the cluster needs a consonant after the virama.
        "\u{0915}\u{200D}\u{094D}\u{092F}",
        "\u{0C15}\u{200D}\u{0C4D}\u{0C2E}",
        "\u{0CB0}\u{200D}\u{0CCD}",
        // ZWNJ before the virama is Malayalam's alone.
        "\u{0B19}\u{200C}\u{0B4D}\u{0B15}",
        // A vowel sign the Bengali ligature list does not name, a ZWJ after jihvamuliya.
        "\u{0997}\u{200D}\u{09C7}",
        "\u{1CF5}\u{200D}\u{0995}",
        "\u{1CF5}\u{200C}\u{1CF5}",
        // A and a vowel sign other than candra E; O and anusvara.
        "\u{0905}\u{200D}\u{0947}",
        "\u{0B13}\u{200D}\u{0B02}",
    ] {
        for policy in &presets {
            assert!(!passes(policy, text), "{policy}: {text:?}");
        }
    }
}

/// Southeast Asian word breaks after the U+FEFF and virama decisions: a zero-width space after a
/// Khmer coeng, a Myanmar virama or a Thai phinthu, all `Canonical_Combining_Class=9`, before a
/// letter of the script is still a word break that every preset keeps, never the unresolved
/// virama boundary; word joiners in a run go and one break stays; a U+FEFF that starts the text
/// goes, and one inside a run ends it and is refused.
#[test]
fn southeast_asian_word_breaks_after_the_feff_and_virama_decisions() {
    let policy = |preset| {
        PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .repertoire(Repertoire::unrestricted())
            .build()
            .unwrap()
    };
    let (prose, label, source) = (
        policy(PresetId::PROSE),
        policy(PresetId::LABEL),
        policy(PresetId::SOURCE),
    );
    for text in [
        "\u{1780}\u{17D2}\u{200B}\u{1781}",
        "\u{1000}\u{1039}\u{200B}\u{1001}",
        "\u{0E01}\u{0E3A}\u{200B}\u{0E02}",
    ] {
        for policy in [&prose, &label, &source] {
            assert_eq!(accept(policy, text).as_str(), text, "{policy}: {text:?}");
        }
    }
    for (text, repaired) in [
        (
            "\u{0E9E}\u{2060}\u{200B}\u{200B}\u{0EA5}",
            "\u{0E9E}\u{200B}\u{0EA5}",
        ),
        (
            "\u{FEFF}\u{0E01}\u{200B}\u{0E02}",
            "\u{0E01}\u{200B}\u{0E02}",
        ),
        (
            "\u{FEFF}\u{1780}\u{200B}\u{200B}\u{1781}",
            "\u{1780}\u{200B}\u{1781}",
        ),
    ] {
        assert_eq!(accept(&prose, text).as_str(), repaired, "{text:?}");
        assert_eq!(accept(&label, text).as_str(), repaired, "{text:?}");
        assert!(!passes(&source, text), "{text:?}");
    }
    for text in [
        "\u{0E01}\u{200B}\u{FEFF}\u{0E02}",
        "\u{1780}\u{FEFF}\u{200B}\u{1781}",
        "\u{1000}\u{200B}\u{FEFF}\u{200B}\u{1001}",
    ] {
        for policy in [&prose, &label, &source] {
            assert!(
                witnesses(&refuse(policy, text))
                    .iter()
                    .any(|w| w.starts_with("invisibles")),
                "{policy}: {text:?}"
            );
        }
    }
}

#[test]
fn refuse_hidden_deletions_refuses_only_hidden_deletions_and_keeps_substitutions() {
    let hidden_deletions = [
        RuleId::DIRECTION_MARKS,
        RuleId::PASTE_DEBRIS,
        RuleId::SOFT_HYPHENS,
        RuleId::WORD_JOINERS,
    ];
    for &preset in PresetId::ALL {
        let base = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .build()
            .unwrap();
        let strict = PolicyBuilder::new(Edition::U18)
            .preset(preset)
            .refuse_hidden_deletions()
            .build()
            .unwrap();
        assert_eq!(strict.bom(), base.bom(), "{preset}");
        assert_eq!(Policy::parse(strict.as_str()).unwrap(), strict);
        for (rule, action) in base.rules() {
            let expected = if action == Action::Repair && hidden_deletions.contains(&rule) {
                Action::Reject
            } else {
                action
            };
            assert_eq!(strict.action(rule), expected, "{preset}: {rule}");
        }
        if preset == PresetId::SOURCE {
            assert_eq!(strict, base);
        }
    }

    // Thin space in a section number passes under label + refuse_hidden_deletions().
    let label_strict = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .refuse_hidden_deletions()
        .build()
        .unwrap();
    assert_eq!(label_strict.action(RuleId::SPACE_VARIANTS), Action::Repair);
    assert_eq!(label_strict.action(RuleId::HYPHEN_VARIANTS), Action::Repair);
    assert_eq!(label_strict.action(RuleId::LATIN_LIGATURES), Action::Repair);
    assert_eq!(
        label_strict.action(RuleId::OUTER_WHITESPACE),
        Action::Repair
    );
    assert_eq!(label_strict.action(RuleId::NON_NFC), Action::Repair);
    assert_eq!(label_strict.action(RuleId::CR), Action::Repair);
    assert_eq!(label_strict.action(RuleId::PASTE_DEBRIS), Action::Reject);
    assert_eq!(label_strict.action(RuleId::SOFT_HYPHENS), Action::Reject);
    assert_eq!(label_strict.action(RuleId::WORD_JOINERS), Action::Reject);
    assert_eq!(
        accept(&label_strict, "12\u{2009}b\u{00A7}").as_str(),
        "12 b\u{00A7}"
    );
    assert_eq!(
        witnesses(&refuse(&label_strict, "hand\u{00AD}book")),
        ["soft-hyphens E[4,6)"]
    );

    // Custom policy repairing direction-marks and soft-hyphens flips both to reject.
    let custom_strict = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .action(RuleId::SOFT_HYPHENS, Action::Repair)
        .action(RuleId::DIRECTION_MARKS, Action::Repair)
        .refuse_hidden_deletions()
        .build()
        .unwrap();
    assert_eq!(custom_strict.action(RuleId::SOFT_HYPHENS), Action::Reject);
    assert_eq!(
        custom_strict.action(RuleId::DIRECTION_MARKS),
        Action::Reject
    );
    assert_eq!(custom_strict.action(RuleId::PASTE_DEBRIS), Action::Reject);
    assert_eq!(custom_strict.action(RuleId::CR), Action::Repair);
    assert_eq!(
        custom_strict.action(RuleId::LINE_END_WHITESPACE),
        Action::Repair
    );
    assert_eq!(custom_strict.action(RuleId::NON_NFC), Action::Repair);
    assert_eq!(
        witnesses(&refuse(&custom_strict, "hand\u{00AD}book")),
        ["soft-hyphens E[4,6)"]
    );
    assert_eq!(accept(&custom_strict, "e\u{0301}").as_str(), "\u{00E9}");

    // Explicit overrides after refuse_hidden_deletions() take effect.
    let keep_shy = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .refuse_hidden_deletions()
        .action(RuleId::SOFT_HYPHENS, Action::Repair)
        .build()
        .unwrap();
    assert_eq!(keep_shy.action(RuleId::SOFT_HYPHENS), Action::Repair);
    assert_eq!(keep_shy.action(RuleId::PASTE_DEBRIS), Action::Reject);
    assert_eq!(accept(&keep_shy, "hand\u{00AD}book").as_str(), "handbook");
    assert_eq!(
        witnesses(&refuse(&keep_shy, "Jo\u{200B}hn")),
        ["invisibles E[2,5)", "paste-debris E[2,5)"]
    );
}

#[test]
fn mixed_script_words_through_alm_with_arabic_script_pack() {
    let edition = Edition::U18;
    let arab_only = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::ARABIC_SCRIPT.into()))
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .build()
        .unwrap();
    // Pure Arabic words (and Arabic-Indic digits) containing U+061C pass.
    for ok in [
        "\u{0633}\u{0644}\u{061C}\u{0627}\u{0645}",
        "\u{0633}\u{0644}\u{061C}\u{0661}\u{0627}",
    ] {
        assert!(passes(&arab_only, ok), "{ok:?}");
    }

    let arab_latin = PolicyBuilder::new(edition)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::ARABIC_SCRIPT, PackId::LATIN_TEXT]).unwrap(),
        ))
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .build()
        .unwrap();
    // U+061C's Script_Extensions (Arab Syrc Thaa) does not trigger a false mix in Latin or Arabic.
    assert!(passes(
        &arab_latin,
        "\u{0633}\u{0644}\u{061C}\u{0627}\u{0645}"
    ));
    assert!(passes(&arab_latin, "pay\u{061C}pal"));
    // Arabic + Latin joined by U+061C is refused as one whole mixed-script word.
    for mixed in ["\u{0633}\u{0644}\u{061C}abc", "a\u{061C}\u{0633}\u{0644}"] {
        let expected = format!("mixed-script-words E[0,{})", mixed.len());
        assert_eq!(
            witnesses(&refuse(&arab_latin, mixed)),
            [expected],
            "{mixed:?}"
        );
    }

    // Under label:arabic-script,latin-text, direction-marks and mixed-script-words
    // both refuse with no duplicate repertoire refusal on U+061C.
    let label_arab_latin = PolicyBuilder::new(edition)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(
            PackSet::new([PackId::ARABIC_SCRIPT, PackId::LATIN_TEXT]).unwrap(),
        ))
        .build()
        .unwrap();
    let label_refused = refuse(&label_arab_latin, "\u{0633}\u{0644}\u{061C}abc");
    assert_eq!(
        witnesses(&label_refused),
        ["mixed-script-words E[0,9)", "direction-marks E[4,6)"]
    );

    // Without invisibles or direction-marks, U+061C is refused by repertoire.
    let no_cf_rule = PolicyBuilder::new(edition)
        .repertoire(Repertoire::packs(PackId::ARABIC_SCRIPT.into()))
        .action(RuleId::MIXED_SCRIPT_WORDS, Action::Reject)
        .build()
        .unwrap();
    assert_eq!(
        witnesses(&refuse(
            &no_cf_rule,
            "\u{0633}\u{0644}\u{061C}\u{0627}\u{0645}"
        )),
        ["repertoire E[4,6)"]
    );
}

/// The Unicode Standard shows a combining mark alone on U+00A0 NO-BREAK SPACE (section 2.11.4)
/// and, in its charts, on U+25CC DOTTED CIRCLE, so `detached-marks` gives the mark its base
/// there; a mark on a hyphen, as a dictionary writes an umlaut plural, is still detached, and so
/// is an emoji modifier on a no-break space.
#[test]
fn a_mark_shown_alone_has_its_base_on_a_no_break_space_or_a_dotted_circle() {
    let prose = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .build()
        .unwrap();
    for text in [
        "U+0301 (\u{00A0}\u{0301})",
        "U+0301 (\u{25CC}\u{0301})",
        "(\u{00A0}\u{0323}\u{0301})",
    ] {
        assert_eq!(accept(&prose, text).as_str(), text);
    }
    assert_eq!(
        witnesses(&refuse(&prose, "Haus, -\u{0308}er")),
        ["detached-marks E[7,9)"]
    );
    assert_eq!(
        witnesses(&refuse(&prose, "a\u{00A0}\u{1F3FB}b")),
        ["detached-marks E[3,7)"]
    );
}

/// An underscore ends a word for `mixed-script-words`, so a file name that joins a word of one
/// writing system to a word of another passes, and a mixed word on either side is still refused.
#[test]
fn an_underscore_ends_a_word_for_mixed_script_words() {
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .build()
        .unwrap();
    let file = "\u{12A0}\u{121B}\u{122D}\u{129B}_notes.txt";
    assert_eq!(accept(&label, file).as_str(), file);
    assert_eq!(
        witnesses(&refuse(&label, "p\u{0430}ypal_login")),
        ["mixed-script-words E[0,7)"]
    );
    assert_eq!(
        witnesses(&refuse(&label, "login_p\u{0430}ypal")),
        ["mixed-script-words E[6,13)"]
    );
}

/// `latin-text` admits U+02B9 and U+02BA, which romanize the Cyrillic soft and hard signs, and
/// still refuses the Cyrillic signs themselves.
#[test]
fn latin_text_admits_the_romanized_soft_and_hard_signs() {
    let label = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::LABEL)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    for name in ["Vladimir Il\u{02B9}ich", "Ob\u{02BA}edinenie"] {
        assert_eq!(accept(&label, name).as_str(), name);
    }
    assert_eq!(
        witnesses(&refuse(&label, "Il\u{044C}ich")),
        ["mixed-script-words E[0,7)", "repertoire E[2,4)"]
    );
}
