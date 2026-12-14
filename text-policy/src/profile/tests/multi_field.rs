#![allow(clippy::single_range_in_vec_init)]

use super::*;

const PRECEDENCE: [Rule; 20] = [
    Rule::TagPayloads,
    Rule::Emoji,
    Rule::BidiControls,
    Rule::Invisibles,
    Rule::Controls,
    Rule::ControlsExceptTabLf,
    Rule::StyledAlphanumerics,
    Rule::PrivateUse,
    Rule::Unassigned,
    Rule::NonNfc,
    Rule::Cr,
    Rule::LineBreaks,
    Rule::PasteDebris,
    Rule::SpaceVariants,
    Rule::HyphenVariants,
    Rule::LineEndWhitespace,
    Rule::OuterWhitespace,
    Rule::RepeatedSpaces,
    Rule::Repertoire,
    Rule::MixedScriptWords,
];

const LINE_BREAKS: &[char] = &[
    '\n', '\x0B', '\x0C', '\r', '\u{0085}', '\u{2028}', '\u{2029}',
];
const HORIZONTAL: &[char] = &[
    '\t', ' ', '\u{00A0}', '\u{1680}', '\u{2000}', '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}',
    '\u{2005}', '\u{2006}', '\u{2007}', '\u{2008}', '\u{2009}', '\u{200A}', '\u{202F}', '\u{205F}',
    '\u{3000}',
];

fn line_ends(input: &str) -> Vec<(Range<usize>, Kind)> {
    let mut at = 0;
    let mut spans = Vec::new();
    for line in input.split_inclusive(LINE_BREAKS) {
        let body = line.strip_suffix(LINE_BREAKS).unwrap_or(line);
        let end = body.len();
        let start = body.trim_end_matches(HORIZONTAL).len();
        if start < end {
            spans.push((at + start..at + end, Kind::LineEndWhitespace));
        }
        at += line.len();
    }
    spans
}

fn matches(rule: Rule, input: &str) -> Vec<(Range<usize>, Kind)> {
    let scalars = |table: fn(char) -> bool| {
        input
            .char_indices()
            .filter(|&(_, scalar)| table(scalar))
            .map(|(at, scalar)| {
                let kind = Kind::Scalar {
                    scalar,
                    classes: crate::Classes::of(scalar),
                };
                (at..at + scalar.len_utf8(), kind)
            })
            .collect()
    };
    match rule {
        Rule::PasteDebris => {
            scalars(|c| matches!(c, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}'))
        }
        Rule::SpaceVariants => scalars(|c| {
            matches!(
                c,
                '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
            )
        }),
        Rule::HyphenVariants => scalars(|c| matches!(c, '\u{2010}' | '\u{2011}')),
        Rule::LineEndWhitespace => line_ends(input),
        Rule::OuterWhitespace => {
            let white_space = |c| HORIZONTAL.contains(&c) || LINE_BREAKS.contains(&c);
            let start = input.len() - input.trim_start_matches(white_space).len();
            let end = input.trim_end_matches(white_space).len().max(start);
            [0..start, end..input.len()]
                .into_iter()
                .filter(|span| !span.is_empty())
                .map(|span| (span, Kind::OuterWhitespace))
                .collect()
        }
        Rule::RepeatedSpaces => {
            let scalars: Vec<_> = input.char_indices().collect();
            scalars
                .chunk_by(|&(_, a), &(_, b)| HORIZONTAL.contains(&a) == HORIZONTAL.contains(&b))
                .filter_map(|run| {
                    let &(start, first) = run.first()?;
                    let &(last, scalar) = run.last()?;
                    (run.len() >= 2 && HORIZONTAL.contains(&first))
                        .then_some((start..last + scalar.len_utf8(), Kind::RepeatedSpaces))
                })
                .collect()
        }
        Rule::TagPayloads
        | Rule::Emoji
        | Rule::BidiControls
        | Rule::Invisibles
        | Rule::Controls
        | Rule::ControlsExceptTabLf
        | Rule::StyledAlphanumerics
        | Rule::PrivateUse
        | Rule::Unassigned
        | Rule::NonNfc
        | Rule::Cr
        | Rule::LineBreaks => super::matches(rule, input),
        Rule::Repertoire => panic!("repertoire requires packs"),
        Rule::MixedScriptWords => super::repertoire::mixed_script_words(input),
    }
}

pub(super) struct ReferenceField {
    pub(super) candidate: String,
    boundaries: Vec<Option<usize>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FieldRefusal {
    pub(super) reason: Refusal,
    pub(super) source: Option<Range<usize>>,
}

impl From<Refusal> for FieldRefusal {
    fn from(reason: Refusal) -> Self {
        Self {
            reason,
            source: None,
        }
    }
}

impl ReferenceField {
    fn new(text: &str) -> Self {
        Self {
            candidate: text.to_owned(),
            boundaries: (0..=text.len()).map(Some).collect(),
        }
    }

    fn repair(&mut self, rule: Rule, text: SourceText) -> Result<(), Refusal> {
        let input = &self.candidate;
        let edits = matches(rule, input);
        let conflict = |cause| Refusal::RepairConflict { rule, cause, text };
        if rule == Rule::LineEndWhitespace && line_end_marks_conflict(input) {
            return Err(conflict(RepairConflictCause::ChangesGraphemeSegmentation));
        }
        let mut candidate = String::new();
        let mut offsets = vec![None; input.len() + 1];
        let mut end = 0;
        let mut unchanged = Vec::new();
        let (mut original_end, mut revised_end) = (0, 0);
        for (span, _) in &edits {
            let replacement = match rule {
                Rule::Cr => "\n".to_owned(),
                Rule::Emoji
                | Rule::PasteDebris
                | Rule::LineEndWhitespace
                | Rule::OuterWhitespace => String::new(),
                Rule::SpaceVariants => " ".to_owned(),
                Rule::HyphenVariants => "-".to_owned(),
                Rule::NonNfc => input[span.clone()].nfc().collect(),
                Rule::TagPayloads
                | Rule::BidiControls
                | Rule::Invisibles
                | Rule::Controls
                | Rule::ControlsExceptTabLf
                | Rule::StyledAlphanumerics
                | Rule::PrivateUse
                | Rule::Unassigned
                | Rule::LineBreaks
                | Rule::RepeatedSpaces
                | Rule::Repertoire
                | Rule::MixedScriptWords => panic!("unexpected repair: {rule:?}"),
            };
            unchanged.push((original_end..span.start, revised_end));
            revised_end += span.start - original_end + replacement.len();
            original_end = span.end;
            let (prefix, suffix) = if rule == Rule::NonNfc {
                let old = &input[span.clone()];
                // NFC keeps the byte coordinates of unchanged scalar edges.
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
            let changed = span.start + prefix..span.end - suffix;
            copy_unchanged(self, end..changed.start, &mut candidate, &mut offsets);
            offsets[changed.start] = Some(candidate.len());
            let inserted = &replacement[prefix..replacement.len() - suffix];
            if !inserted.is_empty() {
                candidate.push_str(inserted);
            }
            end = changed.end;
        }
        unchanged.push((original_end..input.len(), revised_end));
        copy_unchanged(self, end..input.len(), &mut candidate, &mut offsets);
        if !edits.is_empty() {
            let original = clusters(input);
            if rule == Rule::Emoji
                && original.iter().any(|cluster| {
                    edits
                        .iter()
                        .any(|(span, _)| cluster.contains(&span.start) && span != cluster)
                })
            {
                return Err(conflict(RepairConflictCause::SplitsGrapheme));
            }
            if segmentation_changed(input, &candidate, &original, unchanged) {
                return Err(conflict(RepairConflictCause::ChangesGraphemeSegmentation));
            }
        }
        for boundary in &mut self.boundaries {
            *boundary = boundary.and_then(|old| offsets[old]);
        }
        self.candidate = candidate;
        Ok(())
    }

    fn check(
        &self,
        selected: Rules,
        builder: &ProfileBuilder,
        text: SourceText,
    ) -> Result<(), FieldRefusal> {
        for rule in PRECEDENCE.into_iter().filter(|&rule| selected.has(rule)) {
            let matches = if rule == Rule::Repertoire {
                let packs = builder
                    .repertoire
                    .as_ref()
                    .or(builder.default_repertoire.as_ref())
                    .and_then(Repertoire::pack_set)
                    .unwrap();
                super::repertoire::matches(packs, &self.candidate)
            } else {
                matches(rule, &self.candidate)
            };
            let Some((span, kind)) = matches.into_iter().next() else {
                continue;
            };
            return Err(if builder.repairs.has(rule) {
                Refusal::RepairConflict {
                    rule,
                    cause: RepairConflictCause::StillMatches,
                    text,
                }
                .into()
            } else {
                let start = self
                    .boundaries
                    .iter()
                    .rposition(|at| at.is_some_and(|at| at <= span.start))
                    .unwrap();
                let end = self
                    .boundaries
                    .iter()
                    .position(|at| at.is_some_and(|at| at >= span.end))
                    .unwrap();
                FieldRefusal {
                    reason: Refusal::Rule { rule, text, kind },
                    source: Some(start..end),
                }
            });
        }
        Ok(())
    }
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

fn segmentation_changed(
    input: &str,
    candidate: &str,
    original: &[Range<usize>],
    unchanged: impl IntoIterator<Item = (Range<usize>, usize)>,
) -> bool {
    let revised = clusters(candidate);
    let starts = |clusters: &[Range<usize>], offset, len| {
        offset == len
            || clusters
                .binary_search_by_key(&offset, |span| span.start)
                .is_ok()
    };
    unchanged
        .into_iter()
        .filter(|(span, _)| !span.is_empty())
        .any(|(span, at)| {
            input[span.clone()]
                .char_indices()
                .chain([(span.len(), '\0')])
                .any(|(offset, _)| {
                    starts(original, span.start + offset, input.len())
                        != starts(&revised, at + offset, candidate.len())
                })
        })
}

fn copy_unchanged(
    field: &ReferenceField,
    span: Range<usize>,
    output: &mut String,
    offsets: &mut [Option<usize>],
) {
    for (delta, offset) in offsets[span.start..=span.end].iter_mut().enumerate() {
        *offset = Some(output.len() + delta);
    }
    output.push_str(&field.candidate[span.clone()]);
}

pub(super) fn before_nfc(
    builder: &ProfileBuilder,
    input: &str,
    text: SourceText,
) -> Result<ReferenceField, Refusal> {
    let mut field = ReferenceField::new(input);
    for rule in [
        Rule::Cr,
        Rule::PasteDebris,
        Rule::SpaceVariants,
        Rule::HyphenVariants,
        Rule::Emoji,
        Rule::LineEndWhitespace,
        Rule::OuterWhitespace,
    ] {
        if builder.repairs.has(rule) {
            field.repair(rule, text)?;
        }
    }
    Ok(field)
}

pub(super) fn reference_field(
    builder: &ProfileBuilder,
    input: &str,
    text: SourceText,
) -> Result<(String, String), FieldRefusal> {
    let (guarded, field) = checked_field(builder, input, text).map_err(|(reason, _)| reason)?;
    Ok((guarded, field.candidate))
}

fn checked_field(
    builder: &ProfileBuilder,
    input: &str,
    text: SourceText,
) -> Result<(String, ReferenceField), (FieldRefusal, Option<String>)> {
    let mut field = before_nfc(builder, input, text).map_err(|reason| (reason.into(), None))?;
    let rejects = builder.effective_rejects();
    if let Err(reason) = field.check(rejects, builder, text) {
        return Err((
            reason,
            (!builder.repairs.has(Rule::NonNfc)).then_some(field.candidate),
        ));
    }
    let guarded = field.candidate.clone();
    if builder.repairs.has(Rule::NonNfc) {
        field
            .repair(Rule::NonNfc, text)
            .map_err(|reason| (reason.into(), None))?;
    }
    if let Err(reason) = field.check(rejects.union(builder.repairs), builder, text) {
        return Err((reason, Some(field.candidate)));
    }
    Ok((guarded, field))
}

#[test]
fn rejected_hyphen_variant_precedes_outer_whitespace() {
    let rule = Rule::HyphenVariants;
    let builder = Profile::builder().reject(&[Rule::OuterWhitespace, rule]);
    let input = " \u{2011}";
    let refusal = Refusal::Rule {
        rule,
        kind: matches(rule, input)[0].1,
        text: SourceText::Input,
    };
    assert_eq!(
        reference_field(&builder, input, SourceText::Input),
        Err(FieldRefusal {
            reason: refusal.clone(),
            source: Some(1..4),
        })
    );
    let result = builder.build().unwrap().apply(input, FULL).unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(refusal));
    assert_eq!(result.refusal_source, Some(1..4));
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    InvalidMastodonWarning,
    InvalidTagRanges,
}

#[derive(Debug, PartialEq, Eq)]
struct ExpectedReport {
    verdict: Verdict,
    refusal_source: Option<Range<usize>>,
    text: Option<String>,
    context: Option<OutputContext<'static>>,
}

impl ExpectedReport {
    fn new(
        decision: Result<(), impl Into<FieldRefusal>>,
        text: Option<String>,
        context: Option<OutputContext<'static>>,
    ) -> Self {
        let (verdict, refusal_source) = match decision {
            Ok(()) => (Verdict::Pass, None),
            Err(refusal) => {
                let refusal = refusal.into();
                (Verdict::Refuse(refusal.reason), refusal.source)
            }
        };
        Self {
            verdict,
            refusal_source,
            text,
            context,
        }
    }
}

type Expected = Result<ExpectedReport, Failure>;

fn validate_facets(input: &str, ranges: &[Range<usize>]) -> Result<(), Refusal> {
    let bad = |index, issue| Refusal::BlueskyFacet {
        index,
        range: ranges[index].clone(),
        issue,
    };
    for (index, span) in ranges.iter().enumerate() {
        let issue = if span.start >= span.end {
            FacetIssue::EmptyOrReversed
        } else if span.end > input.len() {
            FacetIssue::OutOfBounds
        } else if input.get(span.clone()).is_none() {
            FacetIssue::SplitsScalar
        } else {
            continue;
        };
        return Err(bad(index, issue));
    }
    let mut order: Vec<_> = (0..ranges.len()).collect();
    order.sort_by_key(|&index| ranges[index].start);
    for pair in order.windows(2) {
        if ranges[pair[0]].end > ranges[pair[1]].start {
            return Err(bad(pair[1], FacetIssue::Overlap));
        }
    }
    Ok(())
}

fn check_ordinary_limits(
    destination: Destination,
    builder: &ProfileBuilder,
    candidate: &str,
) -> Result<(), Refusal> {
    let counts = [
        candidate.len(),
        candidate.chars().count(),
        candidate.encode_utf16().count(),
        clusters(candidate).len(),
    ];
    for (unit, count) in Unit::ALL.into_iter().zip(counts) {
        let preset = match (destination, unit) {
            (Destination::Bluesky, Unit::Bytes) => Some(3_000),
            (Destination::Bluesky, Unit::Graphemes) => Some(300),
            _ => None,
        };
        if preset
            .or(builder.limits[unit as usize].or(builder.default_limits[unit as usize]))
            .is_some_and(|max| u64::try_from(count).unwrap() > max)
        {
            return Err(Refusal::Limits);
        }
    }
    Ok(())
}

fn reference(
    destination: Destination,
    builder: &ProfileBuilder,
    draft: ProfileInput<'_>,
) -> Expected {
    let (warning, quote) = match draft.context {
        Some(Context::MastodonStatus { warning, quote }) => (warning, quote),
        Some(Context::MastodonStatusBytes { warning, quote }) => (
            Some(std::str::from_utf8(warning).map_err(|_| Failure::InvalidMastodonWarning)?),
            quote,
        ),
        Some(Context::YouTubeTagRanges(_) | Context::BlueskyFacets(_)) | None => (None, false),
    };
    let Ok(input) = std::str::from_utf8(draft.text) else {
        return Ok(ExpectedReport {
            verdict: Verdict::InvalidUtf8,
            refusal_source: None,
            text: None,
            context: None,
        });
    };
    let report = match destination {
        Destination::YouTubeTags => {
            let explicit = match draft.context {
                Some(Context::YouTubeTagRanges(ranges)) if !ranges.is_empty() => Some(ranges),
                _ => None,
            };
            let ranges = if let Some(ranges) = explicit {
                let mut end = 0;
                for range in ranges {
                    if range.start != end || input.get(range.clone()).is_none() {
                        return Err(Failure::InvalidTagRanges);
                    }
                    end = range.end;
                }
                if end != input.len() {
                    return Err(Failure::InvalidTagRanges);
                }
                ranges.to_vec()
            } else {
                let mut start = 0;
                input
                    .split_terminator('\n')
                    .map(|tag| {
                        let range = start..start + tag.len();
                        start = range.end + 1;
                        range
                    })
                    .collect()
            };
            let mut output = String::new();
            let mut adjusted = Vec::new();
            let mut tags = Vec::new();
            let mut edited = false;
            for (index, span) in ranges.into_iter().enumerate() {
                let original = &input[span.clone()];
                let tag = match checked_field(builder, original, SourceText::YouTubeTag(index)) {
                    Ok((_, tag)) => tag.candidate,
                    Err((refusal, _)) => {
                        return Ok(ExpectedReport::new(Err(refusal), None, None));
                    }
                };
                edited |= tag != original;
                let start = output.len();
                output.push_str(&tag);
                adjusted.push(start..output.len());
                if explicit.is_none() && span.end < input.len() {
                    output.push('\n');
                }
                tags.push((tag, index));
            }
            let decision = check_ordinary_limits(destination, builder, &output)
                .and_then(|()| check_tags(tags));
            ExpectedReport::new(
                decision,
                Some(output),
                (explicit.is_some() || edited)
                    .then_some(OutputContext::YouTubeTagRanges(Cow::Owned(adjusted))),
            )
        }
        Destination::Bluesky => {
            let ranges = match draft.context {
                Some(Context::BlueskyFacets(ranges)) => ranges,
                _ => &[],
            };
            if let Err(reason) = validate_facets(input, ranges) {
                return Ok(ExpectedReport::new(Err(reason), None, None));
            }
            let body = match checked_field(builder, input, SourceText::Input) {
                Ok((_, body)) => body,
                Err((refusal, text)) => {
                    return Ok(ExpectedReport::new(Err(refusal), text, None));
                }
            };
            let mapped = check_ordinary_limits(destination, builder, &body.candidate)
                .and_then(|()| map_facets(ranges, &body));
            let (decision, context) = match mapped {
                Ok(ranges) => (
                    Ok(()),
                    Some(OutputContext::BlueskyFacets(Cow::Owned(ranges))),
                ),
                Err(reason) => (Err(reason), None),
            };
            ExpectedReport::new(decision, Some(body.candidate), context)
        }
        Destination::Mastodon => {
            let (body_decision, body) = match checked_field(builder, input, SourceText::Input) {
                Ok((_, body)) => (
                    check_ordinary_limits(destination, builder, &body.candidate)
                        .map_err(FieldRefusal::from),
                    Some(body.candidate),
                ),
                Err((refusal, text)) => (Err(refusal), text),
            };
            let (warning_decision, candidate_warning) = match warning
                .map(|text| checked_field(builder, text, SourceText::MastodonWarning))
                .transpose()
            {
                Ok(field) => (Ok(()), field.map(|(_, field)| field.candidate)),
                Err((refusal, text)) => (Err(refusal), text),
            };
            let decision = body_decision.and(warning_decision).and_then(|()| {
                check_status(
                    body.as_deref().unwrap_or_default(),
                    candidate_warning.as_deref().unwrap_or_default(),
                    quote,
                )
                .map_err(FieldRefusal::from)
            });
            ExpectedReport::new(
                decision,
                body,
                (warning.is_none() || candidate_warning.is_some()).then_some(
                    OutputContext::MastodonStatus {
                        warning: candidate_warning.map(Cow::Owned),
                        quote,
                    },
                ),
            )
        }
        _ => panic!("unexpected destination: {destination:?}"),
    };
    Ok(report)
}

fn check_tags(tags: Vec<(String, usize)>) -> Result<(), Refusal> {
    let total = tags
        .iter()
        .map(|(tag, _)| tag.chars().count() + 2 * usize::from(tag.contains(' ')))
        .sum::<usize>()
        + tags.len().saturating_sub(1);
    if total > 500 {
        return Err(Refusal::Limits);
    }
    for (tag, index) in &tags {
        let scalars = tag.chars().count();
        if scalars > 100 || (scalars == 1 && tag.starts_with(|c| c <= '\u{FF}')) {
            return Err(Refusal::DestinationText {
                reason: "YouTube drops tags longer than 100 characters and single Latin-1 characters",
                text: SourceText::YouTubeTag(*index),
                scalar: None,
            });
        }
    }
    let mut seen = std::collections::BTreeMap::new();
    let mut duplicates = std::collections::BTreeMap::new();
    for (tag, index) in tags {
        if seen.insert(tag.clone(), ()).is_some() {
            duplicates.entry(tag).or_insert(index);
        }
    }
    if let Some((_, index)) = duplicates.first_key_value() {
        return Err(Refusal::DestinationText {
            reason: "YouTube drops duplicate tags",
            text: SourceText::YouTubeTag(*index),
            scalar: None,
        });
    }
    Ok(())
}

fn map_facets(
    ranges: &[Range<usize>],
    body: &ReferenceField,
) -> Result<Vec<Range<usize>>, Refusal> {
    ranges
        .iter()
        .map(|span| {
            let reason = match (body.boundaries[span.start], body.boundaries[span.end]) {
                (Some(start), Some(end)) if start != end => return Ok(start..end),
                (Some(_), Some(_)) => "a repair removed the Bluesky facet text",
                _ => "a repair crosses a Bluesky facet boundary",
            };
            Err(Refusal::DestinationText {
                reason,
                text: SourceText::Input,
                scalar: None,
            })
        })
        .collect()
}

fn check_status(body: &str, warning: &str, quote: bool) -> Result<(), Refusal> {
    // The generated strings contain neither URLs nor remote mentions.
    // Ruby String#strip removes NUL as well as ASCII whitespace.
    let edge = |c| matches!(c, '\0' | '\t'..='\r' | ' ');
    let (body, warning) = if !quote && body.trim().is_empty() && !warning.trim().is_empty() {
        (warning, "")
    } else {
        (body, warning)
    };
    let body = body.trim_matches(edge);
    let body = if body.trim().is_empty() { "" } else { body };
    let joined = format!("{}{body}", warning.trim_matches(edge));
    if clusters(&joined).len() > 500 {
        return Err(Refusal::Limits);
    }
    Ok(())
}

#[test]
fn malformed_mastodon_warning_precedes_body_steps_once_the_warning_fits() {
    let profile = Profile::builder()
        .destination("mastodon")
        .limit(Unit::Bytes, 1)
        .build()
        .unwrap();
    let context = Context::MastodonStatusBytes {
        warning: b"\xFF",
        quote: false,
    };
    for body in [b"ab", b"\xFFa"] {
        let draft = ProfileInput::from(body).with_context(context);
        for input_bytes in 0..=3 {
            for work in 0..=8 {
                let result = profile.apply(
                    draft,
                    Budget {
                        input_bytes,
                        work,
                        ..FULL
                    },
                );
                match (input_bytes, work) {
                    (0, _) => {
                        let result = result.unwrap();
                        assert_eq!(result.verdict, Verdict::Incomplete(Resource::InputBytes));
                        assert_eq!(result.scan.scanned, 0..0);
                    }
                    (_, 0) => {
                        let result = result.unwrap();
                        assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
                        assert_eq!(result.scan.scanned, 0..0);
                    }
                    _ => assert!(matches!(result, Err(Error::InvalidMastodonWarning))),
                }
            }
        }
    }
}

fn compare(
    profile: &Profile,
    draft: ProfileInput<'_>,
    expected: &Expected,
    budget: Budget,
) -> bool {
    let result = match profile.apply(draft, budget) {
        Ok(result) => result,
        Err(error @ (Error::InvalidTagRanges | Error::InvalidMastodonWarning)) => {
            assert_eq!(
                expected,
                &Err(if matches!(error, Error::InvalidTagRanges) {
                    Failure::InvalidTagRanges
                } else {
                    Failure::InvalidMastodonWarning
                }),
                "{draft:?} at {budget:?}"
            );
            return true;
        }
        Err(error) => panic!("unexpected error: {error:?}"),
    };
    let text = result
        .output
        .as_deref()
        .or(result.refused_candidate.as_deref());
    let context = result
        .output_context
        .as_ref()
        .or(result.refused_candidate_context.as_ref());
    let warning_bytes = match context {
        Some(OutputContext::MastodonStatus {
            warning: Some(warning),
            ..
        }) => warning.len(),
        _ => 0,
    };
    assert!(warning_bytes + text.map_or(0, str::len) <= budget.output_bytes);
    if result.verdict == Verdict::Pass {
        assert!(result.refused_candidate.is_none() && result.refused_candidate_context.is_none());
    } else {
        assert!(
            result.output.is_none() && result.output_context.is_none(),
            "nonpassing result exposed accepted output for {draft:?} at {budget:?}"
        );
    }
    if matches!(
        result.verdict,
        Verdict::InvalidUtf8 | Verdict::Incomplete(_)
    ) {
        assert!(
            text.is_none() && context.is_none(),
            "result exposed candidate text or context for {draft:?} at {budget:?}"
        );
    }
    if matches!(result.verdict, Verdict::Incomplete(_)) {
        return false;
    }
    let expected = expected.as_ref().unwrap_or_else(|error| {
        panic!(
            "{error:?} produced {:?} for {draft:?} at {budget:?}",
            result.verdict
        )
    });
    assert_eq!(result.verdict, expected.verdict, "{draft:?} at {budget:?}");
    if expected.refusal_source.is_some()
        && (result.refusal_source.is_some() || result.findings_complete())
    {
        assert_eq!(
            result.refusal_source, expected.refusal_source,
            "{draft:?} at {budget:?}"
        );
    }
    if result.verdict == Verdict::Pass || text.is_some() {
        assert_eq!(text, expected.text.as_deref(), "{draft:?} at {budget:?}");
    }
    let tag_candidate =
        text.is_some() && matches!(expected.context, Some(OutputContext::YouTubeTagRanges(_)));
    if result.verdict == Verdict::Pass || context.is_some() || tag_candidate {
        assert_eq!(
            context,
            expected.context.as_ref(),
            "{draft:?} at {budget:?}"
        );
    }
    true
}

#[test]
fn multi_field_verdicts_agree_with_unlimited_reference_and_are_monotone() {
    const TRIALS_PER_DESTINATION: usize = 512;
    const BUDGETS_PER_TRIAL: usize = 4;
    let mut random = 0x7DCE_E214_u32;
    let mut next = |bound| {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        random as usize % bound
    };
    let pieces = [
        "ab",
        "cd",
        " ",
        "\u{2003}",
        "é",
        "e\u{301}",
        "ệ",
        "e\u{323}\u{302}",
        "e\u{301}\u{301}",
        "\u{301}",
        "\u{1FEF}",
        "\u{037E}",
        "а",
        "pаypal",
        "тї",
        "δός",
        "ι\u{0308}\u{0301}",
        "Tシャツ",
        "漢한",
        "한カ",
        "や\u{3099}　",
        "か\u{3099}　",
        "　각",
        "각",
        "ᆨ",
        "\u{0958}",
        "😀",
        "\u{202E}",
        "😀\u{301}",
        "🇫😀🇮",
        "e\u{200B}\u{0301}",
        " \u{0301}a",
        "\u{FEFF}hy\u{00AD}phen",
        "10\u{00A0}000",
        "555\u{2011}0123",
        "  ",
        "\u{3000}",
        "\0",
        "\r",
        "\r\n",
        "\n",
    ];
    let mut passes = 0;
    let mut refusals = 0;
    let mut exhausted = 0;
    for (id, destination) in [
        ("youtube-tags", Destination::YouTubeTags),
        ("mastodon", Destination::Mastodon),
        ("bluesky", Destination::Bluesky),
    ] {
        for trial in 0..TRIALS_PER_DESTINATION {
            let mut builder = Profile::builder()
                .destination(id)
                .reject(Rule::BidiControls)
                .repair(Rule::Emoji);
            if trial % 5 < 3 {
                builder = builder.repair(Rule::Cr);
            }
            if trial % 2 == 0 {
                builder = builder.repair(Rule::NonNfc);
            }
            if trial % 3 == 0 {
                builder = builder.reject(Rule::ControlsExceptTabLf);
            }
            let mut paste_actions = trial;
            for rule in [
                Rule::PasteDebris,
                Rule::SpaceVariants,
                Rule::HyphenVariants,
                Rule::OuterWhitespace,
                Rule::LineEndWhitespace,
            ] {
                builder = match paste_actions % 3 {
                    1 => builder.repair(rule),
                    2 => builder.reject(rule),
                    _ => builder,
                };
                paste_actions /= 3;
            }
            if trial % 7 < 3 {
                builder = builder.reject(Rule::RepeatedSpaces);
            }
            match (trial / 5) % 7 {
                0 => builder = builder.repertoire(Repertoire::packs(PackId::LATIN_V1.into())),
                1 => {
                    builder = builder.repertoire(Repertoire::packs(PackId::GREEK_LIMITED_V1.into()))
                }
                2 => {
                    builder =
                        builder.repertoire(Repertoire::packs(PackId::CYRILLIC_LIMITED_V1.into()))
                }
                3 => builder = builder.repertoire(Repertoire::packs(PackId::CJK_LIMITED_V1.into())),
                4 => builder = builder.repertoire(Repertoire::packs(PackSet::EUROPEAN_LIMITED)),
                5 => builder = builder.repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED)),
                _ => {}
            }
            if trial % 8 < 6 {
                builder = builder.reject(Rule::MixedScriptWords);
            }
            if trial % 4 == 0 {
                let unit = Unit::ALL[(trial / 4) % Unit::ALL.len()];
                if !matches!(
                    (destination, unit),
                    (Destination::Bluesky, Unit::Bytes | Unit::Graphemes)
                ) {
                    builder = builder.limit(unit, next(12));
                }
            }
            let profile = builder.clone().build().unwrap();
            let field_count = 2 + next(4);
            let mut fields = (0..field_count)
                .map(|_| {
                    (0..next(5))
                        .map(|_| pieces[next(pieces.len())])
                        .collect::<String>()
                })
                .collect::<Vec<_>>();
            if trial % 31 == 0 {
                fields[0].push_str(&"a".repeat(501));
            }
            if trial == 1 {
                fields = vec!["ab😀".to_owned(), "cd".to_owned()];
            }
            let mut ranges = Vec::new();
            let input;
            let empty = match destination {
                Destination::YouTubeTags => Context::YouTubeTagRanges(&[]),
                Destination::Mastodon => Context::MastodonStatus {
                    warning: None,
                    quote: false,
                },
                Destination::Bluesky => Context::BlueskyFacets(&[]),
                _ => panic!("unexpected destination: {destination:?}"),
            };
            let context = match destination {
                Destination::Bluesky => Some(empty),
                Destination::YouTubeTags => (trial % 2 == 0).then_some(empty),
                Destination::Mastodon => match trial % 8 {
                    0 => None,
                    1 => Some(Context::MastodonStatus {
                        warning: None,
                        quote: false,
                    }),
                    2 | 3 => Some(Context::MastodonStatus {
                        warning: Some(&fields[1]),
                        quote: trial % 2 == 0,
                    }),
                    4 | 5 => Some(Context::MastodonStatusBytes {
                        warning: fields[1].as_bytes(),
                        quote: trial % 2 == 0,
                    }),
                    6 => Some(Context::MastodonStatusBytes {
                        warning: b"warn\xFF",
                        quote: false,
                    }),
                    _ => Some(Context::MastodonStatusBytes {
                        warning: b"\xe2\x80",
                        quote: true,
                    }),
                },
                _ => panic!("unexpected destination: {destination:?}"),
            };
            let (body, context) = match context {
                Some(Context::YouTubeTagRanges(_)) => {
                    input = fields.concat();
                    let mut start = 0;
                    for tag in &fields {
                        ranges.push(start..start + tag.len());
                        start += tag.len();
                    }
                    match trial % 13 {
                        1 => ranges.push(input.len()..input.len() + 1),
                        2 => ranges[0].start = 1,
                        3 => {
                            ranges.pop();
                        }
                        4 => ranges.clear(),
                        _ => {}
                    }
                    (input.as_str(), Some(Context::YouTubeTagRanges(&ranges)))
                }
                None if matches!(destination, Destination::YouTubeTags) => {
                    input = fields.join("\n");
                    (input.as_str(), None)
                }
                Some(Context::BlueskyFacets(_)) => {
                    let prefix = format!("😀e\u{301}{}", fields[0]);
                    input = format!("{prefix} world café");
                    ranges.push(prefix.len() + 1..prefix.len() + 6);
                    ranges.push(prefix.len() + 7..input.len());
                    match trial % 13 {
                        0 => ranges.push(0..4),
                        1 => ranges.push(4..5),
                        2 => ranges.push(1..4),
                        3 => ranges.push(input.len()..input.len() + 1),
                        4 => ranges.push(Range { start: 4, end: 3 }),
                        5 => ranges.push(prefix.len() + 2..prefix.len() + 5),
                        6 => ranges.clear(),
                        _ => {}
                    }
                    (input.as_str(), Some(Context::BlueskyFacets(&ranges)))
                }
                Some(Context::MastodonStatus { warning, quote }) => (
                    fields[0].as_str(),
                    Some(Context::MastodonStatus { warning, quote }),
                ),
                Some(Context::MastodonStatusBytes { warning, quote }) => (
                    fields[0].as_str(),
                    Some(Context::MastodonStatusBytes { warning, quote }),
                ),
                None => (fields[0].as_str(), None),
            };
            let mut draft = match trial % 23 {
                7 => ProfileInput::from(b"ab\xff"),
                8 => ProfileInput::from(b"ab\xf0\x9f".as_slice()),
                _ => ProfileInput::from(body),
            };
            if let Some(context) = context {
                draft = draft.with_context(context);
            }
            let expected = reference(destination, &builder, draft);
            assert!(compare(&profile, draft, &expected, FULL));
            let absent = ProfileInput::new(draft.text);
            let explicit = absent.with_context(empty);
            let equivalent = |budget| {
                let left = profile.apply(absent, budget).unwrap();
                let right = profile.apply(explicit, budget).unwrap();
                assert_eq!(
                    (
                        left.verdict,
                        left.output,
                        left.output_context,
                        left.refused_candidate,
                        left.refused_candidate_context,
                    ),
                    (
                        right.verdict,
                        right.output,
                        right.output_context,
                        right.refused_candidate,
                        right.refused_candidate_context,
                    ),
                    "{id}, trial {trial}, {budget:?}",
                );
            };
            equivalent(FULL);
            for _ in 0..BUDGETS_PER_TRIAL {
                let budget = Budget {
                    input_bytes: next(2 * input_bytes(draft) + 1),
                    work: next(600),
                    output_bytes: next(2 * draft.text.len() + 15),
                    findings: next(5),
                };
                equivalent(budget);
                let decided = compare(&profile, draft, &expected, budget);
                assert_eq!(
                    decided,
                    compare(
                        &profile,
                        draft,
                        &expected,
                        Budget {
                            findings: 0,
                            ..budget
                        }
                    ),
                    "finding retention changed the verdict for {draft:?} at {budget:?}",
                );
                match (decided, &expected) {
                    (false, _) => exhausted += 1,
                    (true, Ok(report)) if report.verdict == Verdict::Pass => passes += 1,
                    (true, _) => refusals += 1,
                }
            }
            sweep(&profile, draft, &expected);
        }
    }
    assert!(passes > 100 && refusals > 100 && exhausted > 100);
}

#[test]
fn writing_system_examples_keep_the_same_decision_as_budgets_grow() {
    for (packs, input, passes) in [
        (Pack::GreekLimited.into(), "Καλημε\u{301}ρα σας", true),
        (Pack::CyrillicLimited.into(), "Украі\u{308}нська", true),
        (Pack::CjkLimited.into(), "　か\u{3099}　각。", true),
        (PackSet::EUROPEAN_LIMITED, "A pаypal", false),
        (PackSet::MULTILINGUAL_LIMITED, "Latin　text", false),
        (PackSet::MULTILINGUAL_LIMITED, "Tシャツ iPhone用 K팝", true),
        (PackSet::MULTILINGUAL_LIMITED, "한カ", false),
    ] {
        let builder = Profile::builder()
            .destination("mastodon")
            .repertoire(Repertoire::packs(packs))
            .reject(Rule::MixedScriptWords)
            .repair(Rule::NonNfc);
        let draft = ProfileInput::from(input);
        let expected = reference(Destination::Mastodon, &builder, draft);
        assert_eq!(
            expected.as_ref().unwrap().verdict == Verdict::Pass,
            passes,
            "{input:?}"
        );
        sweep(&builder.build().unwrap(), draft, &expected);
    }
}

#[test]
fn youtube_tag_ordinary_limits_count_the_assembled_repair() {
    let destination = Destination::YouTubeTags;
    let builder = Profile::builder().destination("youtube-tags");
    let draft = ProfileInput::from("ab");
    let limited = builder.clone().limit(Unit::Bytes, 1);
    let expected = reference(destination, &limited, draft);
    assert_eq!(
        expected.as_ref().unwrap().verdict,
        Verdict::Refuse(Refusal::Limits)
    );
    assert!(compare(&limited.build().unwrap(), draft, &expected, FULL));

    let first = "𐐀\u{301}b😀";
    let second = "e\u{301}x";
    let lines = format!("{first}\n{second}");
    let packed = format!("{first}{second}");
    let ranges = [0..first.len(), first.len()..packed.len()];
    let repairs = builder.repair(Rule::Emoji).repair(Rule::NonNfc);
    for (draft, separator) in [
        (ProfileInput::from(lines.as_str()), 1),
        (
            ProfileInput::from(packed.as_str()).with_context(Context::YouTubeTagRanges(&ranges)),
            0,
        ),
    ] {
        for (unit, count) in Unit::ALL.into_iter().zip([10, 5, 6, 4]) {
            for (max, passes) in [(count + separator - 1, false), (count + separator, true)] {
                let builder = repairs.clone().limit(unit, max);
                let expected = reference(destination, &builder, draft);
                let verdict = if passes {
                    Verdict::Pass
                } else {
                    Verdict::Refuse(Refusal::Limits)
                };
                assert_eq!(expected.as_ref().unwrap().verdict, verdict, "{unit:?}");
                assert!(compare(&builder.build().unwrap(), draft, &expected, FULL));
            }
        }
    }
}

fn input_bytes(draft: ProfileInput<'_>) -> usize {
    draft.text.len() + draft.mastodon_status().0.map_or(0, Warning::len)
}

fn sweep(profile: &Profile, draft: ProfileInput<'_>, expected: &Expected) {
    let warning_bytes = draft.mastodon_status().0.map_or(0, Warning::len);
    let total_bytes = input_bytes(draft);
    let mut input_caps = vec![
        0,
        1,
        2,
        4,
        8,
        warning_bytes.saturating_sub(1),
        warning_bytes,
        warning_bytes + 1,
        total_bytes.saturating_sub(1),
        total_bytes,
        FULL.input_bytes,
    ];
    input_caps.sort_unstable();
    input_caps.dedup();
    let mut output_caps = vec![0, 1, 2, 4, 8, draft.text.len(), FULL.output_bytes];
    output_caps.sort_unstable();
    output_caps.dedup();
    let mut decided = vec![vec![false; output_caps.len()]; input_caps.len()];
    for work in [
        0, 1, 3, 7, 14, 32, 64, 128, 256, 512, 1000, 2048, 8192, FULL.work,
    ] {
        for (input_index, &input_bytes) in input_caps.iter().enumerate() {
            let mut less_output = false;
            for (output_index, &output_bytes) in output_caps.iter().enumerate() {
                let budget = Budget {
                    input_bytes,
                    work,
                    output_bytes,
                    findings: 0,
                };
                let less_work = decided[input_index][output_index];
                let less_input = input_index > 0 && decided[input_index - 1][output_index];
                let current = compare(profile, draft, expected, budget);
                assert!(
                    current || !(less_work || less_input || less_output),
                    "lost the decision for {draft:?} at {budget:?}"
                );
                decided[input_index][output_index] = current;
                less_output = current;
            }
        }
    }
    assert_eq!(
        decided.last().and_then(|row| row.last()),
        Some(&true),
        "sweep missed the decision for {draft:?}"
    );
    #[cfg(debug_assertions)]
    for (input_bytes, output_bytes) in input_caps
        .into_iter()
        .flat_map(|input| output_caps.iter().map(move |&output| (input, output)))
    {
        let budget = Budget {
            input_bytes,
            output_bytes,
            findings: 0,
            ..FULL
        };
        let mut work = Work::new(budget.work);
        let run = profile.run(draft, &mut String::new(), budget, &mut work, true);
        assert!(
            work.peak_scratch_bytes <= output_bytes,
            "{draft:?} at {budget:?}"
        );
        let Ok((result, _)) = run else {
            let finished_at = budget.work - work.remaining;
            assert!(work.reads <= Work::read_bound(finished_at));
            for work in finished_at..=finished_at + 8 {
                assert!(compare(profile, draft, expected, Budget { work, ..budget }));
            }
            continue;
        };
        let Some(decided_at) = work.decided_at else {
            assert!(matches!(result.verdict, Verdict::Incomplete(_)));
            continue;
        };
        let report_finished_at = budget.work - work.remaining;
        assert!(work.reads <= Work::read_bound(report_finished_at));
        // Beyond the last charged read, the evaluation and report are identical.
        for work in decided_at..=report_finished_at {
            let budget = Budget { work, ..budget };
            let actual = profile.apply(draft, budget).unwrap();
            assert_eq!(actual.verdict, result.verdict, "{draft:?} at {budget:?}");
        }
    }
}

#[test]
fn generated_cutoffs_follow_boundaries_in_the_returned_text() {
    use destinations::CutBoundary;

    let budget = Budget {
        input_bytes: 524_288,
        output_bytes: 524_288,
        work: 8_388_608,
        findings: 0,
    };
    for preset in destinations::ALL {
        let (boundary, trim) = destinations::cutoff_rules(Some(preset.destination));
        for unit in Unit::ALL {
            let mut builder = Profile::builder().destination(preset.info.id);
            let max = if let Some(&(_, max)) = preset.limits.iter().find(|&&(u, _)| u == unit) {
                max
            } else {
                builder = builder.limit(unit, 12);
                12
            };
            let profile = builder.build().unwrap();
            for prepend in ['\u{0600}', '\u{06DD}'] {
                let edge = format!(" \t {prepend}q");
                let padding = "a".repeat(max - unit.count(crate::measure(&edge, budget).unwrap()));
                let input = format!(" \t{padding} {prepend}q\u{0301}tail \t ");
                let cluster_start = input.find(prepend).unwrap();
                let mark_start = input.find('\u{0301}').unwrap();
                let cluster_end = mark_start + '\u{0301}'.len_utf8();
                let tags = [
                    0..cluster_start,
                    cluster_start..mark_start,
                    mark_start..input.len(),
                ];
                let draft = ProfileInput::from(input.as_str());
                let draft = if boundary == CutBoundary::Tag {
                    draft.with_context(Context::YouTubeTagRanges(&tags))
                } else {
                    draft
                };
                let result = profile.apply(draft, budget).unwrap();
                let limit = result
                    .exceeded_limits
                    .iter()
                    .find(|limit| limit.length == Length::Unit(unit))
                    .unwrap();
                let output = result.refused_candidate.as_deref().unwrap();
                assert_eq!(output, input);
                let end = result.fitting_boundary(limit).unwrap();
                let expected = match (boundary, unit) {
                    (CutBoundary::Tag, Unit::Graphemes) => cluster_start,
                    (_, Unit::Graphemes) => cluster_end,
                    (CutBoundary::Grapheme, _) => cluster_start,
                    _ => mark_start,
                };
                assert_eq!(end, expected, "{} {unit:?} with {prepend:?}", preset.alias);
                assert!(output.is_char_boundary(end));
                if boundary == CutBoundary::Grapheme || unit == Unit::Graphemes {
                    assert!(clusters(output).iter().any(|cluster| cluster.end == end));
                }
                if boundary == CutBoundary::Tag {
                    assert!(tags.iter().any(|tag| tag.end == end));
                }
                assert!(
                    destinations::prefix_is_nonempty(
                        trim,
                        &output[..end],
                        &mut Work::new(budget.work)
                    )
                    .unwrap()
                );
                assert!(unit.count(crate::measure(&output[..end], budget).unwrap()) <= max);

                if boundary == CutBoundary::Url {
                    let input = format!(" \tkeep {prepend}https://example.com/q\u{0301}tail \t ");
                    let result = profile.apply(input.as_str(), budget).unwrap();
                    let expected = if unit == Unit::Graphemes {
                        input.find(prepend)
                    } else {
                        input.find("https://")
                    };
                    assert_eq!(result.refused_candidate.as_deref(), Some(input.as_str()));
                    assert_eq!(
                        result.fitting_boundary(&result.exceeded_limits[0]),
                        expected
                    );
                }
            }
            if !destinations::prefix_is_nonempty(trim, " \t ", &mut Work::new(budget.work)).unwrap()
            {
                let input = format!("{}abc", " ".repeat(max));
                let result = profile.apply(input.as_str(), budget).unwrap();
                let limit = result
                    .exceeded_limits
                    .iter()
                    .find(|limit| limit.length == Length::Unit(unit))
                    .unwrap();
                assert_eq!(
                    result.fitting_boundary(limit),
                    None,
                    "{} {unit:?}",
                    preset.alias
                );
                assert!(!result.fitting_boundary_unavailable(limit));
            }
        }
    }
}

#[test]
fn youtube_grapheme_cutoff_skips_tag_edges_inside_a_cluster() {
    let profile = Profile::builder()
        .destination("youtube-tags")
        .limit(Unit::Graphemes, 3)
        .build()
        .unwrap();
    for prepend in ['\u{0600}', '\u{06DD}'] {
        let input = format!("ok{prepend}https://example.com");
        let ranges = [0..2, 2..4, 4..input.len()];
        let result = profile
            .apply(
                ProfileInput::from(input.as_str()).with_context(Context::YouTubeTagRanges(&ranges)),
                FULL,
            )
            .unwrap();
        assert_eq!(result.refused_candidate.as_deref(), Some(input.as_str()));
        assert_eq!(result.fitting_boundary(&result.exceeded_limits[0]), Some(2));
    }
}

fn bidi(text: SourceText) -> Verdict {
    let scalar = '\u{202E}';
    Verdict::Refuse(Refusal::Rule {
        rule: Rule::BidiControls,
        text,
        kind: Kind::Scalar {
            scalar,
            classes: crate::Classes::of(scalar),
        },
    })
}

#[test]
fn round_four_youtube_budget_regressions() {
    let builder = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls);
    let result = builder
        .clone()
        .build()
        .unwrap()
        .apply(
            "ab\n\u{202E}",
            Budget {
                work: 17,
                output_bytes: 1,
                ..FULL
            },
        )
        .unwrap();
    assert_eq!(result.verdict, bidi(SourceText::YouTubeTag(1)));
    assert_eq!(result.refusal_source, Some(0..3));
    assert!(result.refused_candidate.is_none());

    let profile = builder.repair(Rule::Emoji).build().unwrap();
    let result = profile
        .apply(
            "ab\u{202E}😀\n\u{202E}",
            Budget {
                output_bytes: 4,
                ..FULL
            },
        )
        .unwrap();
    assert_eq!(result.verdict, Verdict::Incomplete(Resource::OutputBytes));
    assert!(result.output.is_none());

    // Between the first verdict and the end of the next tag, exhaustion
    // can stop the scan and must preserve the first verdict.
    let result = Profile::builder()
        .destination("youtube-tags")
        .reject(Rule::BidiControls)
        .build()
        .unwrap()
        .apply(
            "\u{202E}\nab",
            Budget {
                work: 12,
                output_bytes: 1,
                ..FULL
            },
        )
        .unwrap();
    assert_eq!(result.verdict, bidi(SourceText::YouTubeTag(0)));
    assert_eq!(result.refusal_source, Some(0..3));

    // The source match cannot win until the emoji repair is checked.
    let draft = "🇫😀🇮\u{202E}\n\u{202E}";
    for output_bytes in 0..=16 {
        let result = profile
            .apply(
                draft,
                Budget {
                    output_bytes,
                    ..FULL
                },
            )
            .unwrap();
        assert!(
            matches!(
                result.verdict,
                Verdict::Incomplete(Resource::OutputBytes)
                    | Verdict::Refuse(Refusal::RepairConflict {
                        cause: RepairConflictCause::ChangesGraphemeSegmentation,
                        text: SourceText::YouTubeTag(0),
                        ..
                    })
            ),
            "{output_bytes}: {:?}",
            result.verdict,
        );
    }
    let result = profile
        .apply(
            "ab\u{202E}😀\u{301}\n\u{202E}",
            Budget {
                output_bytes: 4,
                ..FULL
            },
        )
        .unwrap();
    assert_eq!(
        result.verdict,
        Verdict::Refuse(Refusal::RepairConflict {
            rule: Rule::Emoji,
            cause: RepairConflictCause::SplitsGrapheme,
            text: SourceText::YouTubeTag(0),
        })
    );
    assert_eq!(result.repair_conflict_sources, [5..11]);
}

#[test]
fn round_four_mastodon_budget_regressions() {
    let draft = |body, warning| {
        ProfileInput::from(body).with_context(Context::MastodonStatus {
            warning: Some(warning),
            quote: false,
        })
    };
    let profile = Profile::builder()
        .destination("mastodon")
        .repair(Rule::Emoji)
        .limit(Unit::Bytes, 2)
        .build()
        .unwrap();
    for warning in ["😀abcd", "abcd"] {
        let result = profile
            .apply(
                draft("abc", warning),
                Budget {
                    output_bytes: 3,
                    ..FULL
                },
            )
            .unwrap();
        assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
        assert_eq!(result.exceeded_limits[0].over_by, 1);
        assert!(result.refused_candidate_context.is_none());
    }
    let profile = Profile::builder()
        .destination("mastodon")
        .reject(Rule::BidiControls)
        .build()
        .unwrap();
    let result = profile
        .apply(
            draft("\u{202E}", "long"),
            Budget {
                output_bytes: 1,
                ..FULL
            },
        )
        .unwrap();
    assert_eq!(result.verdict, bidi(SourceText::Input));
    assert_eq!(result.refusal_source, Some(0..3));
    assert!(result.refused_candidate.is_none());
    assert!(result.refused_candidate_context.is_none());
}

#[test]
fn bluesky_facet_coordinates_follow_repairs_at_the_output_boundary() {
    let builder = Profile::builder()
        .destination("bluesky")
        .repair(Rule::Emoji)
        .repair(Rule::NonNfc);
    let profile = builder.clone().build().unwrap();
    let draft = ProfileInput::from("😀e\u{301}sky").with_context(Context::BlueskyFacets(&[7..10]));
    let expected = reference(Destination::Bluesky, &builder, draft);
    assert_eq!(
        expected,
        Ok(ExpectedReport {
            verdict: Verdict::Pass,
            refusal_source: None,
            text: Some("ésky".to_owned()),
            context: Some(OutputContext::BlueskyFacets(Cow::Owned(vec![2..5]))),
        })
    );
    assert!(compare(
        &profile,
        draft,
        &expected,
        Budget {
            output_bytes: 6,
            ..FULL
        }
    ));
    assert_eq!(
        profile
            .apply(
                draft,
                Budget {
                    output_bytes: 5,
                    ..FULL
                }
            )
            .unwrap()
            .verdict,
        Verdict::Incomplete(Resource::OutputBytes),
    );
}

#[test]
fn round_five_matches_decide_before_the_rest_of_the_field_is_read() {
    let builder = Profile::builder().reject(Rule::BidiControls);
    let status = "a".into();
    for (profile, draft, work, source) in [
        (
            builder.clone().destination("youtube-tags").build().unwrap(),
            ProfileInput::from("\u{202E}x\nab"),
            14,
            SourceText::YouTubeTag(0),
        ),
        (
            builder.destination("mastodon").build().unwrap(),
            ProfileInput::with_context(
                status,
                Context::MastodonStatus {
                    warning: Some("\u{202E}x"),
                    quote: false,
                },
            ),
            3,
            SourceText::MastodonWarning,
        ),
    ] {
        let budget = Budget {
            work,
            findings: 0,
            ..FULL
        };
        assert_eq!(profile.apply(draft, budget).unwrap().verdict, bidi(source));
        assert_eq!(
            profile
                .apply(
                    draft,
                    Budget {
                        work: work - 1,
                        ..budget
                    }
                )
                .unwrap()
                .verdict,
            Verdict::Incomplete(Resource::Work),
        );
    }

    let profile = Profile::builder()
        .reject(&[Rule::Controls, Rule::BidiControls])
        .build()
        .unwrap();
    let text = "\0\u{202E}x";
    let at_match = text.len() + 2;
    assert_eq!(
        profile
            .apply(
                text,
                Budget {
                    work: at_match,
                    ..FULL
                }
            )
            .unwrap()
            .verdict,
        bidi(SourceText::Input),
    );
    assert_eq!(
        profile
            .apply(
                text,
                Budget {
                    work: at_match - 1,
                    ..FULL
                }
            )
            .unwrap()
            .verdict,
        Verdict::Incomplete(Resource::Work),
    );
}

#[test]
fn round_five_field_limits_precede_the_output_cap_with_either_empty_context() {
    let mastodon = Profile::builder()
        .destination("mastodon")
        .limit(Unit::Bytes, 2)
        .build()
        .unwrap();
    let bluesky = Profile::named("bluesky").unwrap();
    let letters = "a".repeat(301);
    for (profile, text, context, output_bytes) in [
        (
            mastodon,
            "abc",
            Context::MastodonStatus {
                warning: None,
                quote: false,
            },
            2,
        ),
        (bluesky, letters.as_str(), Context::BlueskyFacets(&[]), 1),
    ] {
        for input in [
            ProfileInput::from(text),
            ProfileInput::from(text).with_context(context),
        ] {
            let result = profile
                .apply(
                    input,
                    Budget {
                        output_bytes,
                        ..FULL
                    },
                )
                .unwrap();
            assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
            assert!(result.refused_candidate.is_none());
        }
    }
}

#[test]
fn round_five_mastodon_limit_survives_cutoff_exhaustion() {
    let profile = Profile::named("mastodon").unwrap();
    let body = "a".repeat(499);
    let draft = ProfileInput::from(body.as_str()).with_context(Context::MastodonStatus {
        warning: Some("cw"),
        quote: false,
    });
    let short = profile.apply(draft, Budget { work: 1000, ..FULL }).unwrap();
    let full = profile.apply(draft, FULL).unwrap();
    assert_eq!(short.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(short.verdict, full.verdict);
    assert_eq!(
        short.destination_length,
        Some((Length::MastodonWeighted, 501))
    );
    assert_eq!(short.fitting_boundary(&short.exceeded_limits[0]), None);
    assert!(short.fitting_boundary_unavailable(&short.exceeded_limits[0]));
    assert_eq!(full.fitting_boundary(&full.exceeded_limits[0]), Some(498));
}

#[test]
fn round_five_invalid_context_precedes_field_refusals() {
    let builder = Profile::builder().reject(Rule::BidiControls);
    let profile = builder.clone().destination("youtube-tags").build().unwrap();
    let draft =
        ProfileInput::from("\u{202E}a").with_context(Context::YouTubeTagRanges(&[0..3, 3..5]));
    for work in 0..=16 {
        match profile.apply(draft, Budget { work, ..FULL }) {
            Err(Error::InvalidTagRanges) if work >= 7 => {}
            Ok(result) if work < 7 => {
                assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work))
            }
            other => panic!("unexpected result with {work} work: {other:?}"),
        }
    }
    let profile = builder.destination("bluesky").build().unwrap();
    let draft = ProfileInput::from("\u{202E}a").with_context(Context::BlueskyFacets(&[1..3]));
    assert_eq!(
        profile.apply(draft, FULL).unwrap().verdict,
        Verdict::Refuse(Refusal::BlueskyFacet {
            index: 0,
            range: 1..3,
            issue: FacetIssue::SplitsScalar,
        })
    );
}

#[test]
fn round_five_oracle_compares_repaired_tag_ranges_and_ruby_strip() {
    let builder = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::Emoji);
    let draft = "ab😀\ncd".into();
    for (builder, verdict) in [
        (builder.clone(), Verdict::Pass),
        (
            builder.limit(Unit::Bytes, 3),
            Verdict::Refuse(Refusal::Limits),
        ),
    ] {
        let expected = reference(Destination::YouTubeTags, &builder, draft);
        assert_eq!(
            expected,
            Ok(ExpectedReport {
                verdict,
                refusal_source: None,
                text: Some("ab\ncd".to_owned()),
                context: Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
                    0..2,
                    3..5
                ]))),
            })
        );
        let profile = builder.build().unwrap();
        let result = profile.apply(draft, FULL).unwrap();
        if result.verdict == Verdict::Pass {
            assert!(result.output.is_some() && result.output_context.is_some());
        } else {
            assert!(
                result.refused_candidate.is_some() && result.refused_candidate_context.is_some()
            );
        }
        assert!(compare(&profile, draft, &expected, FULL));
    }

    let builder = Profile::builder().destination("mastodon");
    let text = format!("{}\0", "a".repeat(500));
    let draft = text.as_str().into();
    let expected = reference(Destination::Mastodon, &builder, draft);
    assert_eq!(
        expected.as_ref().unwrap().text.as_deref(),
        Some(text.as_str())
    );
    assert!(compare(&builder.build().unwrap(), draft, &expected, FULL));
}

#[test]
fn oracle_requires_repaired_explicit_tag_ranges_for_a_refused_candidate() {
    let builder = Profile::builder()
        .destination("youtube-tags")
        .repair(Rule::Emoji)
        .limit(Unit::Bytes, 3);
    let ranges = [0..6, 6..8];
    let draft = ProfileInput::from("ab😀cd").with_context(Context::YouTubeTagRanges(&ranges));
    let expected = reference(Destination::YouTubeTags, &builder, draft);
    assert_eq!(
        expected,
        Ok(ExpectedReport {
            verdict: Verdict::Refuse(Refusal::Limits),
            refusal_source: None,
            text: Some("abcd".to_owned()),
            context: Some(OutputContext::YouTubeTagRanges(Cow::Owned(vec![
                0..2,
                2..4
            ]))),
        })
    );
    let profile = builder.build().unwrap();
    assert!(!compare(
        &profile,
        draft,
        &expected,
        Budget { work: 0, ..FULL }
    ));
    let result = profile.apply(draft, FULL).unwrap();
    assert_eq!(result.refused_candidate.as_deref(), Some("abcd"));
    assert!(compare(&profile, draft, &expected, FULL));
}

#[test]
fn round_six_decisions_survive_exhaustion_inside_checks() {
    let x = Profile::named("x").unwrap();
    let draft = format!("{}https://example.com", "a ".repeat(130));
    let result = x
        .apply(draft.as_str(), Budget { work: 3163, ..FULL })
        .unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(result.destination_length, Some((Length::XWeighted, 283)));

    let mastodon = Profile::named("mastodon").unwrap();
    let draft = format!("{} http://a", "a".repeat(501));
    let result = mastodon
        .apply(draft.as_str(), Budget { work: 1020, ..FULL })
        .unwrap();
    assert_eq!(result.verdict, Verdict::Refuse(Refusal::Limits));
    assert_eq!(
        result.unavailable_limit_count(),
        Some((Length::MastodonWeighted, 500))
    );

    let bidi = Profile::builder()
        .reject(Rule::BidiControls)
        .repair(Rule::Cr)
        .build()
        .unwrap();
    let result = bidi
        .apply("\r\u{202E}", Budget { work: 14, ..FULL })
        .unwrap();
    let full = bidi.apply("\r\u{202E}", FULL).unwrap();
    assert_eq!(result.verdict, full.verdict);
    assert_eq!(result.refusal_source, None);
    assert_eq!(full.refusal_source, Some(1..4));
    assert!(!result.findings_complete());

    let plain = Profile::builder().build().unwrap();
    let result = plain.apply(b"\xFFa", Budget { work: 1, ..FULL }).unwrap();
    assert_eq!(result.verdict, Verdict::InvalidUtf8);
    assert_eq!(result.scan.scanned, 0..1);
    assert!(!result.findings_complete());
}

#[test]
fn run_refusals_decide_before_the_rest_of_the_run_is_read() {
    let tail = " ".repeat(1000);
    let marks = "\u{0301}".repeat(1000);
    let latin = PackSet::single(PackId::LATIN_V1);
    for (rule, packs, input, limit, kind) in [
        (
            Rule::OuterWhitespace,
            None,
            format!("{tail}a"),
            1,
            Kind::OuterWhitespace,
        ),
        (
            Rule::RepeatedSpaces,
            None,
            format!("a{tail}b"),
            3,
            Kind::RepeatedSpaces,
        ),
        (
            Rule::Repertoire,
            Some(&latin),
            format!("{marks}a"),
            1,
            Kind::InvalidMarkSequence,
        ),
        (
            Rule::Repertoire,
            Some(&latin),
            format!("a{marks}b"),
            4,
            Kind::InvalidMarkSequence,
        ),
        (
            Rule::MixedScriptWords,
            None,
            format!("pа{marks}b"),
            2,
            Kind::MixedScriptWord,
        ),
    ] {
        let mut work = Work::new(limit);
        let mut findings = scan::Findings::new(0, false);
        let result = check_candidate(
            Edition::U18_0_2026,
            rule.into(),
            Rules::default(),
            packs,
            &input,
            &Default::default(),
            &mut findings,
            true,
            DecidingStage::Output,
            0,
            &mut work,
        );
        assert!(matches!(result, Err(Error::Exhausted(Resource::Work))));
        assert_eq!(
            work.decision,
            Some(Verdict::Refuse(Refusal::Rule {
                rule,
                text: SourceText::Input,
                kind,
            }))
        );
        assert!(work.refusal_source.is_none());
    }
}

#[cfg(debug_assertions)]
#[test]
fn round_six_validated_tag_ranges_cannot_be_read_again_for_free() {
    let profile = Profile::named("youtube-tags").unwrap();
    let ranges = vec![0..0; 1_000_000];
    let draft = ProfileInput::from("").with_context(Context::YouTubeTagRanges(&ranges));
    for charged in [ranges.len() - 1, ranges.len(), ranges.len() + 1] {
        let budget = Budget {
            work: charged,
            ..FULL
        };
        let mut work = Work::new(charged);
        let (result, _) = profile
            .run(draft, &mut String::new(), budget, &mut work, true)
            .unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
        assert_eq!(work.reads, charged - work.remaining);
        assert!(work.reads <= charged);
    }
}

#[test]
#[cfg(debug_assertions)]
fn long_combining_run_needs_work_for_comparison_in_both_paths() {
    let input = "\u{0301}".repeat(100_000);
    let mut normalization = Work::new(usize::MAX);
    bounded_unicode::Edition::U18_0_2026
        .normalization_changes(&input, true, &mut normalization, |_, _| {
            Err(Error::Internal)
        })
        .unwrap();
    let before_comparison = usize::MAX - normalization.remaining - input.len();
    let reads_before_comparison = normalization.reads;
    for repair in [false, true] {
        for budget in [16, before_comparison, before_comparison + input.len()] {
            let mut work = Work::new(budget);
            let result = if repair {
                rewrite::apply_for_edition(
                    bounded_unicode::Edition::U18_0_2026,
                    Rule::NonNfc,
                    &input,
                    &mut String::new(),
                    input.len(),
                    SourceText::Input,
                    &mut work,
                )
                .map(|changes| assert!(changes.is_empty()))
                .map_err(|error| match error {
                    rewrite::Failure::Error(error) => error,
                    rewrite::Failure::Conflict(_) => Error::Internal,
                })
            } else {
                scan::rules(
                    &input,
                    true,
                    Some(Rule::NonNfc.into()),
                    &mut work,
                    |_, _, _, _| Err(Error::Internal),
                )
            };
            let charged = budget - work.remaining;
            assert!(work.reads <= Work::read_bound(charged));
            if budget <= before_comparison {
                assert!(matches!(result, Err(Error::Exhausted(Resource::Work))));
                assert!(work.reads <= reads_before_comparison);
            } else {
                result.unwrap();
                assert_eq!(work.reads, normalization.reads);
            }
            assert_eq!(work.peak_scratch_bytes, 0);
        }
    }
}

#[test]
#[cfg(debug_assertions)]
fn repairs_check_the_remaining_cap_before_materializing_replacements() {
    let expanding = "\u{0344}".repeat(50_000);
    let mut generated = String::from("e\u{301}prefix");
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

    for (rule, input, cap, peak) in [
        (Rule::NonNfc, expanding.as_str(), 1, 0),
        (Rule::NonNfc, generated.as_str(), 8, 2),
        (Rule::Cr, "\ra\r", 2, 1),
        (Rule::Emoji, "a😀bc😀", 2, 1),
        (Rule::PasteDebris, "a\u{00AD}bc\u{FEFF}", 2, 1),
        (Rule::SpaceVariants, "\u{00A0}abc\u{2003}", 3, 1),
        (Rule::HyphenVariants, "\u{2010}abc\u{2011}", 3, 1),
        (Rule::OuterWhitespace, " abc ", 2, 0),
    ] {
        let profile = Profile::builder().repair(rule).build().unwrap();
        let budget = Budget {
            input_bytes: input.len(),
            work: 16_000_000,
            findings: 0,
            output_bytes: cap,
        };
        let mut work = Work::new(budget.work);
        let (result, _) = profile
            .run(input.into(), &mut String::new(), budget, &mut work, true)
            .unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(Resource::OutputBytes));
        assert!(work.peak_scratch_bytes <= cap + char::MAX.len_utf8());
        assert_eq!(work.peak_scratch_bytes, peak, "{}", rule.id());
    }
}
