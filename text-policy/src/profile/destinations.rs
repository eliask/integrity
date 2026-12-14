use std::{borrow::Cow, ops::Range};

use bounded_unicode::Edition;

use crate::{Counts, Error, Kind, Resource, Rule, SourceText, Work, push, scan};

use super::{
    Boundary, DestinationAssurance, FacetIssue, Length, LimitExceeded, OutputContext, Preset,
    ProfileResult, Refusal, Unit, rewrite, x,
};

mod mastodon;

const YOUTUBE_TAG_LIMIT: usize = 500;
const DISCOURSE_BODY_MAX: usize = 32_000;
const TELEGRAM_BYTES_MAX: usize = 32_768;
const NONBLANK_REQUIRED: &str = "this field requires nonblank text";

#[derive(Clone, Copy, Debug)]
pub(super) enum Destination {
    X,
    Bluesky,
    Mastodon,
    MastodonWarning,
    DiscourseBody(usize),
    ZulipMessage,
    ZulipTopic,
    Telegram(bool),
    YouTubeTags,
    Counts,
    Minimum(usize),
    WikiTitle,
    VideoTitle,
    VideoDescription,
    IssueTitle,
    HnTitle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CutBoundary {
    Scalar,
    Grapheme,
    Url,
    Tag,
}

#[derive(Clone, Copy)]
pub(super) struct Trim {
    edge: bool,
    nonblank: bool,
}

impl Trim {
    fn edge(edge: bool) -> Self {
        Self {
            edge,
            nonblank: !edge,
        }
    }
}

type TrimFn = fn(char) -> Trim;

pub(super) fn cutoff_rules(destination: Option<Destination>) -> (CutBoundary, Option<TrimFn>) {
    use CutBoundary::{Grapheme, Scalar, Tag, Url};
    match destination {
        Some(Destination::X) => (Url, None),
        Some(Destination::Bluesky) => (Grapheme, None),
        Some(Destination::Mastodon | Destination::MastodonWarning) => {
            (Grapheme, Some(|c| Trim::edge(ruby_strip_edge(c))))
        }
        Some(Destination::DiscourseBody(_)) => (Scalar, Some(discourse_trim)),
        Some(Destination::ZulipMessage | Destination::ZulipTopic) => (Scalar, Some(python_trim)),
        Some(Destination::Telegram(true)) => (Scalar, Some(telegram_trim::<true>)),
        Some(Destination::Telegram(false)) => (Scalar, Some(telegram_trim::<false>)),
        Some(Destination::YouTubeTags) => (Tag, None),
        Some(
            Destination::Counts
            | Destination::Minimum(_)
            | Destination::WikiTitle
            | Destination::VideoTitle
            | Destination::VideoDescription
            | Destination::IssueTitle
            | Destination::HnTitle,
        )
        | None => (Scalar, None),
    }
}

pub(super) fn cutoff(
    edition: Edition,
    destination: Option<Destination>,
    output: &str,
    spans: &[Range<usize>],
    status: (Option<&str>, bool),
    limit: &LimitExceeded,
    work: &mut Work<'_>,
) -> Result<Option<usize>, Error> {
    let cap = limit.last_boundary;
    if cap == 0 {
        return Ok(None);
    }
    let (boundary, trim) = cutoff_rules(destination);
    let graphemes = boundary == CutBoundary::Grapheme || limit.length == Length::Unit(Graphemes);
    let recount = limit.length == Length::XWeighted
        || (limit.length == Length::MastodonWeighted
            && matches!(destination, Some(Destination::Mastodon)));
    let spans = match boundary {
        CutBoundary::Url | CutBoundary::Tag => spans,
        _ => &[],
    };
    let mut end = cap;
    let mut earlier = Vec::new();
    // The meter's grapheme cap is already aligned unless we move it to a span edge.
    if (graphemes && limit.length != Length::Unit(Graphemes)) || !spans.is_empty() || recount {
        let mut spans = spans.iter();
        let mut span = work.next_entry(&mut spans)?;
        let mut clusters = edition.grapheme_boundaries();
        let mut chars = output.char_indices();
        end = 0;
        // Inspect the scalar at the cap too: its cluster can start before the cap.
        while chars.offset() <= cap {
            let next = work.next_char_index(&mut chars)?;
            let pos = next.map_or(output.len(), |(pos, _)| pos);
            while span.is_some_and(|span| span.end <= pos) {
                span = work.next_entry(&mut spans)?;
            }
            if (!graphemes || next.is_none_or(|(_, scalar)| clusters.starts_cluster(scalar)))
                && span.is_none_or(|span| pos <= span.start)
            {
                if recount && end != 0 {
                    work.charge(1)?;
                    push(&mut earlier, end)?;
                }
                end = pos;
            }
            if next.is_none() {
                break;
            }
        }
    }
    while end != 0 {
        let prefix = output.get(..end).ok_or(Error::Internal)?;
        if !prefix_is_nonempty(trim, prefix, work)? {
            break;
        }
        // Removing the tail can change URL and emoji matches and Mastodon's
        // mention substitutions. Verify the count in the prefix itself.
        let measured = match (destination, limit.length) {
            (Some(Destination::X), Length::XWeighted) => x::weight(prefix, work)?,
            (Some(Destination::Mastodon), Length::MastodonWeighted) => {
                let (warning, quote) = status;
                mastodon::count(
                    edition,
                    prefix,
                    warning.unwrap_or_default(),
                    quote,
                    work,
                    |_, _| {},
                )?
                .total
            }
            _ => return Ok(Some(end)),
        };
        if (1..=limit.max).contains(&measured) {
            return Ok(Some(end));
        }
        work.charge(1)?;
        end = earlier.pop().unwrap_or_default();
    }
    Ok(None)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Definition {
    pub(super) info: Preset,
    pub(super) alias: &'static str,
    pub(super) destination: Destination,
    pub(super) limits: &'static [(Unit, usize)],
    pub(super) repairs: &'static [Rule],
}

macro_rules! preset {
    (
        $field:literal, $alias:literal, $assurance:ident, $destination:expr
        $(, limits [$($limit:expr),*])?
        $(, repair $repair:expr)?
    ) => {
        Definition {
            info: Preset {
                id: $field,
                destination_assurance: DestinationAssurance::$assurance,
            },
            alias: $alias,
            destination: $destination,
            limits: &[$($($limit),*)?],
            repairs: &[$($repair)?],
        }
    };
}

use Unit::{Bytes, Graphemes, Scalars, Utf16Units};

pub(super) const ALL: &[Definition] = &[
    preset!(
        "x-post@2026-12",
        "x",
        PinnedReferenceImplementation,
        Destination::X,
        repair Rule::NonNfc
    ),
    preset!(
        "bluesky-post@2026-12",
        "bluesky",
        PublishedSpec,
        Destination::Bluesky,
        limits [(Bytes, 3_000), (Graphemes, 300)]
    ),
    preset!(
        "mastodon-status@2026-12",
        "mastodon",
        ReferenceApproximation,
        Destination::Mastodon
    ),
    preset!(
        "mastodon-content-warning@2026-12",
        "mastodon-content-warning",
        ReferenceApproximation,
        Destination::MastodonWarning
    ),
    preset!(
        "discourse-topic-title@2026-12",
        "discourse-topic-title",
        PinnedReferenceImplementation,
        Destination::Minimum(15),
        limits[(Scalars, 255)]
    ),
    preset!(
        "discourse-pm-title@2026-12",
        "discourse-pm-title",
        PinnedReferenceImplementation,
        Destination::Minimum(2),
        limits[(Scalars, 255)]
    ),
    preset!(
        "discourse-first-post@2026-12",
        "discourse-first-post",
        PinnedReferenceImplementation,
        Destination::DiscourseBody(20),
        limits[(Scalars, DISCOURSE_BODY_MAX)]
    ),
    preset!(
        "discourse-reply@2026-12",
        "discourse-reply",
        PinnedReferenceImplementation,
        Destination::DiscourseBody(20),
        limits[(Scalars, DISCOURSE_BODY_MAX)]
    ),
    preset!(
        "discourse-pm-body@2026-12",
        "discourse-pm-body",
        PinnedReferenceImplementation,
        Destination::DiscourseBody(10),
        limits[(Scalars, DISCOURSE_BODY_MAX)]
    ),
    preset!(
        "zulip-message@2026-12",
        "zulip-message",
        PinnedReferenceImplementation,
        Destination::ZulipMessage
    ),
    preset!(
        "zulip-topic@2026-12",
        "zulip-topic",
        PinnedReferenceImplementation,
        Destination::ZulipTopic
    ),
    preset!(
        "mediawiki-title@2026-12",
        "mediawiki-title",
        PinnedReferenceImplementation,
        Destination::WikiTitle,
        limits[(Bytes, 255)]
    ),
    preset!(
        "telegram-message@2026-12",
        "telegram-message",
        AuthoritativeApi,
        Destination::Telegram(true),
        limits[(Bytes, TELEGRAM_BYTES_MAX)]
    ),
    preset!(
        "telegram-caption@2026-12",
        "telegram-caption",
        AuthoritativeApi,
        Destination::Telegram(false),
        limits[(Bytes, TELEGRAM_BYTES_MAX)]
    ),
    preset!(
        "youtube-title@2026-12",
        "youtube-title",
        AuthoritativeApi,
        Destination::VideoTitle,
        limits[(Scalars, 100)]
    ),
    preset!(
        "youtube-description@2026-12",
        "youtube-description",
        AuthoritativeApi,
        Destination::VideoDescription,
        limits[(Bytes, 5_000)]
    ),
    preset!(
        "youtube-tags@2026-12",
        "youtube-tags",
        AuthoritativeApi,
        Destination::YouTubeTags
    ),
    preset!(
        "github-issue-title@2026-12",
        "github-issue-title",
        Empirical,
        Destination::IssueTitle,
        limits[(Bytes, 256)]
    ),
    preset!(
        "github-issue-body@2026-12",
        "github-issue-body",
        Empirical,
        Destination::Counts,
        limits[(Scalars, 65_536)]
    ),
    preset!(
        "github-issue-edit-body@2026-12",
        "github-issue-edit-body",
        Empirical,
        Destination::Counts,
        limits[(Bytes, 262_144)]
    ),
    preset!(
        "github-pr-title@2026-12",
        "github-pr-title",
        AuthoritativeApi,
        Destination::Counts
    ),
    preset!(
        "github-pr-body@2026-12",
        "github-pr-body",
        Empirical,
        Destination::Counts,
        limits[(Scalars, 65_536)]
    ),
    preset!(
        "github-comment@2026-12",
        "github-comment",
        AuthoritativeApi,
        Destination::Counts
    ),
    preset!(
        "github-review-comment@2026-12",
        "github-review-comment",
        AuthoritativeApi,
        Destination::Counts
    ),
    preset!(
        "hacker-news-title@2026-12",
        "hn-title",
        Empirical,
        Destination::HnTitle,
        limits[(Utf16Units, 80)]
    ),
    preset!(
        "hacker-news-show-body@2026-12",
        "hn-show-body",
        Empirical,
        Destination::Counts,
        limits[(Bytes, 3_799)]
    ),
    preset!(
        "hacker-news-ask-body@2026-12",
        "hn-ask-body",
        Empirical,
        Destination::Counts,
        limits[(Bytes, 3_799)]
    ),
    preset!(
        "hacker-news-tell-body@2026-12",
        "hn-tell-body",
        Empirical,
        Destination::Counts,
        limits[(Bytes, 3_799)]
    ),
    preset!(
        "hacker-news-comment@2026-12",
        "hn-comment",
        Empirical,
        Destination::Counts
    ),
    preset!(
        "hacker-news-about@2026-12",
        "hn-about",
        Empirical,
        Destination::Counts
    ),
    preset!(
        "hacker-news-url@2026-12",
        "hn-url",
        Empirical,
        Destination::Counts
    ),
    preset!(
        "linkedin-post@2026-12",
        "linkedin-post",
        Empirical,
        Destination::Counts,
        limits[(Utf16Units, 3_000)]
    ),
    preset!(
        "linkedin-comment@2026-12",
        "linkedin-comment",
        Empirical,
        Destination::Counts
    ),
];

pub(super) fn resolve<'a>(definitions: &'a [Definition], id: &str) -> Option<&'a Definition> {
    if id.contains('@') {
        definitions.iter().find(|preset| preset.info.id == id)
    } else {
        definitions
            .iter()
            .filter(|preset| preset.alias == id)
            // IDs use sortable YYYY-MM dates.
            .max_by_key(|preset| preset.info.id.rsplit_once('@').map(|(_, date)| date))
    }
}

pub(super) fn latest(definitions: &[Definition]) -> impl Iterator<Item = (&'static str, Preset)> {
    definitions.iter().filter_map(|preset| {
        let latest = resolve(definitions, preset.alias)?;
        (latest.info.id == preset.info.id).then_some((preset.alias, preset.info))
    })
}

pub(super) fn check(
    edition: Edition,
    destination: Destination,
    text: &str,
    counts: Counts,
    maps: &[Vec<rewrite::Change>],
    findings: &mut scan::Findings,
    result: &mut ProfileResult<'_>,
    cut_spans: &mut Vec<Range<usize>>,
    work: &mut Work<'_>,
) -> Result<(), Error> {
    if matches!(destination, Destination::X) {
        return check_x(text, maps, findings, result, cut_spans, work);
    }
    if let Some(failure) = check_text(edition, destination, text, counts, result, work)? {
        failure.decide(maps, work)?;
    }
    Ok(())
}

fn check_x(
    text: &str,
    maps: &[Vec<rewrite::Change>],
    findings: &mut scan::Findings,
    result: &mut ProfileResult<'_>,
    cut_spans: &mut Vec<Range<usize>>,
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let length = Length::XWeighted;
    result.boundaries.fill(Boundary::Unavailable);
    let (weighted, cap) = x::measure(
        text,
        work,
        |span, scalar, work| {
            let deciding = work.refuse(Refusal::InvalidXCharacter { scalar });
            let source = rewrite::original_span(span, maps, work)?;
            if deciding {
                work.refusal_source = Some(source.clone());
            }
            findings.add(source, Kind::XInvalidCharacter { scalar }, None, work)
        },
        !result.exceeded_limits.is_empty(),
        cut_spans,
    )?;
    result.boundaries.fill(Boundary::Fits);
    result.findings_complete = true;
    result.destination_length = Some((length, weighted));
    excess(result, length, weighted, x::MAX, cap)?;
    if weighted == 0 {
        work.refuse(Refusal::EmptyXPost);
    }
    Ok(())
}

pub(super) fn adjust_facets<'a>(
    ranges: &'a [Range<usize>],
    maps: &[Vec<rewrite::Change>],
    consumed_bom: usize,
    work: &mut Work<'_>,
) -> Result<Option<OutputContext<'a>>, Error> {
    let ranges = if consumed_bom == 0 && maps.iter().all(Vec::is_empty) {
        Cow::Borrowed(ranges)
    } else {
        let bom_pass = [rewrite::Change {
            edited: 0..consumed_bom,
            before: 0..consumed_bom,
            after: 0..0,
        }];
        let bom_slice = (consumed_bom > 0).then_some(bom_pass.as_slice());
        let mut adjusted = Vec::new();
        let mut entries = ranges.iter();
        while let Some(range) = work.next_entry(&mut entries)? {
            let reason = if consumed_bom > 0 && range.start < consumed_bom {
                if range.end <= consumed_bom {
                    "an ingress signature removal removed the Bluesky facet text"
                } else {
                    "an ingress signature removal crosses a Bluesky facet boundary"
                }
            } else {
                match rewrite::candidate_range(
                    range.clone(),
                    bom_slice.into_iter().chain(maps.iter().map(Vec::as_slice)),
                    work,
                )? {
                    Some(mapped) if !mapped.is_empty() => {
                        push(&mut adjusted, mapped)?;
                        continue;
                    }
                    Some(_) => "a repair removed the Bluesky facet text",
                    None => "a repair crosses a Bluesky facet boundary",
                }
            };
            refused(reason, range.clone()).decide(&[], work)?;
            work.refusal_source_is_raw = consumed_bom > 0;
            return Ok(None);
        }
        Cow::Owned(adjusted)
    };
    Ok(Some(OutputContext::BlueskyFacets(ranges)))
}

pub(super) fn validate_facets(
    text: &str,
    ranges: &[Range<usize>],
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let mut sorted = Vec::new();
    let mut ranges = ranges.iter();
    while let Some(range) = work.next_entry(&mut ranges)? {
        let index = sorted.len();
        let issue = if range.is_empty() {
            Some(FacetIssue::EmptyOrReversed)
        } else if range.end > text.len() {
            Some(FacetIssue::OutOfBounds)
        } else {
            // Each endpoint check inspects at most one byte.
            work.record_reads(2);
            (!text.is_char_boundary(range.start) || !text.is_char_boundary(range.end))
                .then_some(FacetIssue::SplitsScalar)
        };
        if let Some(issue) = issue {
            work.refuse(Refusal::BlueskyFacet {
                index,
                range: range.clone(),
                issue,
            });
            return Ok(());
        }
        push(&mut sorted, (range, index))?;
    }
    // Precharge sorting and one pass over the sorted entries.
    let passes = sorted.len().checked_ilog2().unwrap_or(0) + 1;
    work.charge(
        sorted
            .len()
            .saturating_mul(usize::try_from(passes).map_err(|_| Error::Internal)?),
    )?;
    sorted.sort_unstable_by_key(|(range, index)| (range.start, *index));
    let mut end = 0;
    for (range, index) in sorted {
        work.record_reads(1);
        if range.start < end {
            work.refuse(Refusal::BlueskyFacet {
                index,
                range: range.clone(),
                issue: FacetIssue::Overlap,
            });
            break;
        }
        end = range.end;
    }
    Ok(())
}

fn check_text(
    edition: Edition,
    rule: Destination,
    text: &str,
    counts: Counts,
    result: &mut ProfileResult<'_>,
    work: &mut Work<'_>,
) -> Result<Option<TextRefusal>, Error> {
    match rule {
        Destination::X | Destination::Bluesky | Destination::Counts => {
            return Ok(None);
        }
        Destination::Minimum(min) => {
            check_minimum(Length::Unit(Scalars), counts.scalars, min, work);
            return Ok(None);
        }
        _ => work.read(text.len())?,
    }
    let failure = match rule {
        Destination::MastodonWarning => {
            let (total, cap) = mastodon::warning(edition, text, work);
            let length = Length::MastodonWeighted;
            result.destination_length = Some((length, total));
            excess(result, length, total, mastodon::MAX, cap)?;
            None
        }
        Destination::DiscourseBody(min) => {
            let actual = if counts.scalars > DISCOURSE_BODY_MAX {
                if text.chars().all(|c| !discourse_trim(c).nonblank) {
                    0
                } else {
                    counts.scalars
                }
            } else {
                discourse_body_length(text, work)?
            };
            check_minimum(Length::Unit(Scalars), actual, min, work);
            None
        }
        Destination::ZulipMessage | Destination::ZulipTopic => {
            check_zulip(text, matches!(rule, Destination::ZulipTopic), result, work)?
        }
        Destination::Telegram(message) => {
            let max = if message { 4_096 } else { 1_024 };
            let (total, cap) = if message {
                telegram_length::<true>(text, max, work)
            } else {
                telegram_length::<false>(text, max, work)
            };
            result.destination_length = Some((Length::TelegramText, total));
            excess(result, Length::TelegramText, total, max, cap)?;
            check_minimum(Length::TelegramText, total, usize::from(message), work);
            None
        }
        Destination::WikiTitle => wiki_title(text),
        Destination::VideoTitle | Destination::VideoDescription => {
            let required = matches!(rule, Destination::VideoTitle);
            let failure = character(
                text,
                |c| matches!(c, '<' | '>'),
                "YouTube video metadata cannot contain angle brackets",
            );
            if failure.is_none() {
                check_minimum(
                    Length::Unit(Scalars),
                    usize::from(!text.is_empty()),
                    usize::from(required),
                    work,
                );
            }
            failure
        }
        Destination::IssueTitle => {
            let mut nonblank = false;
            for (at, c) in text.char_indices() {
                if matches!(c, '\r' | '\n') {
                    return Ok(Some(refused_character(
                        "GitHub issue titles must be on one line",
                        at,
                        c,
                    )));
                }
                nonblank |= !c.is_whitespace();
            }
            (!nonblank).then(|| refused(NONBLANK_REQUIRED, 0..text.len()))
        }
        Destination::HnTitle => blank(text),
        _ => None,
    };
    Ok(failure)
}

pub(super) fn check_status(
    edition: Edition,
    body: &str,
    warning: Option<&str>,
    quote: bool,
    result: &mut ProfileResult<'_>,
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let length = Length::MastodonWeighted;
    let count = mastodon::count(
        edition,
        body,
        warning.unwrap_or_default(),
        quote,
        work,
        |total, work| {
            if total > mastodon::MAX {
                work.exceed(length, mastodon::MAX);
            }
        },
    )?;
    result.warning_examined |= warning.is_some();
    result.destination_length = Some((length, count.total));
    excess(result, length, count.total, mastodon::MAX, count.cap)
}

struct TextRefusal {
    reason: &'static str,
    text: SourceText,
    source: Range<usize>,
    scalar: Option<char>,
}

impl TextRefusal {
    fn decide(self, maps: &[Vec<rewrite::Change>], work: &mut Work<'_>) -> Result<(), Error> {
        if work.refuse(Refusal::DestinationText {
            reason: self.reason,
            text: self.text,
            scalar: self.scalar,
        }) {
            work.refusal_source = Some(rewrite::original_span(self.source, maps, work)?);
        }
        Ok(())
    }
}

fn refused(reason: &'static str, source: Range<usize>) -> TextRefusal {
    TextRefusal {
        reason,
        text: SourceText::Input,
        source,
        scalar: None,
    }
}

fn refused_character(reason: &'static str, at: usize, scalar: char) -> TextRefusal {
    TextRefusal {
        scalar: Some(scalar),
        ..refused(reason, at..at + scalar.len_utf8())
    }
}

fn character(
    text: &str,
    predicate: impl Fn(char) -> bool,
    reason: &'static str,
) -> Option<TextRefusal> {
    text.char_indices()
        .find(|&(_, c)| predicate(c))
        .map(|(at, c)| refused_character(reason, at, c))
}

fn blank(text: &str) -> Option<TextRefusal> {
    text.trim()
        .is_empty()
        .then(|| refused(NONBLANK_REQUIRED, 0..text.len()))
}

fn check_minimum(length: Length, actual: usize, min: usize, work: &mut Work<'_>) {
    if actual < min {
        work.refuse(Refusal::DestinationMinimum {
            length,
            min,
            actual,
        });
    }
}

fn excess(
    result: &mut ProfileResult<'_>,
    length: Length,
    total: usize,
    max: usize,
    cap: usize,
) -> Result<(), Error> {
    if total > max {
        push(
            &mut result.exceeded_limits,
            LimitExceeded {
                length,
                max,
                over_by: total - max,
                last_boundary: cap,
            },
        )?;
    }
    Ok(())
}

fn python_trim(c: char) -> Trim {
    Trim::edge(c.is_whitespace() || matches!(c, '\u{001C}'..='\u{001F}'))
}

fn check_zulip(
    text: &str,
    topic: bool,
    result: &mut ProfileResult<'_>,
    work: &mut Work<'_>,
) -> Result<Option<TextRefusal>, Error> {
    let length = Length::Unit(Scalars);
    let max = if topic { 60 } else { 10_000 };
    let mut start = None;
    let mut end = 0;
    let mut total = 0;
    let mut trimmed_total = 0;
    let mut cap = None;
    let mut pending = None;
    let mut invalid = None;
    for (pos, scalar) in text.char_indices() {
        let edge = python_trim(scalar).edge;
        if start.is_none() && if topic { edge } else { scalar == '\n' } {
            continue;
        }
        start.get_or_insert(pos);
        total += 1;
        let cp = u32::from(scalar);
        let forbidden = if topic {
            scalar.is_control() || (0xFDD0..=0xFDEF).contains(&cp) || cp & 0xFFFF >= 0xFFFE
        } else {
            scalar == '\0'
        };
        if forbidden {
            pending.get_or_insert((pos, scalar));
        }
        if !edge {
            // Cutting before this scalar trims the intervening whitespace.
            if (1..=max).contains(&trimmed_total) && total > max {
                cap.get_or_insert(pos);
            }
            end = pos + scalar.len_utf8();
            trimmed_total = total;
            if invalid.is_none() {
                invalid = pending.take();
            }
        }
    }
    if topic
        && (trimmed_total == 0
            || matches!(
                text.get(start.unwrap_or_default()..end),
                Some("general chat" | "(no topic)")
            ))
    {
        result.destination_length = Some((length, 0));
        return Ok(None);
    }
    let failure = invalid.map(|(at, scalar)| {
        refused_character(
            if topic {
                "Zulip topics cannot contain controls or Unicode noncharacters"
            } else {
                "Zulip messages cannot contain U+0000"
            },
            at,
            scalar,
        )
    });
    if failure.is_none() && trimmed_total > max {
        work.exceed(length, max);
    }
    result.destination_length = Some((length, trimmed_total));
    excess(result, length, trimmed_total, max, cap.unwrap_or_default())?;
    if failure.is_none() {
        check_minimum(length, trimmed_total, usize::from(!topic), work);
    }
    Ok(failure)
}

fn ruby_strip_edge(c: char) -> bool {
    matches!(c, '\0' | '\t'..='\r' | ' ')
}

fn discourse_trim(c: char) -> Trim {
    Trim {
        edge: ruby_strip_edge(c),
        nonblank: !c.is_whitespace(),
    }
}

pub(super) fn prefix_is_nonempty(
    trim: Option<TrimFn>,
    prefix: &str,
    work: &mut Work<'_>,
) -> Result<bool, Error> {
    let Some(trim) = trim else {
        return Ok(!prefix.is_empty());
    };
    let mut content = false;
    let mut nonblank = false;
    let mut chars = prefix.char_indices();
    while let Some((_, scalar)) = work.next_char_index(&mut chars)? {
        let trim = trim(scalar);
        content |= !trim.edge;
        nonblank |= trim.nonblank;
        if content && nonblank {
            return Ok(true);
        }
    }
    Ok(false)
}

fn discourse_body_length(text: &str, work: &mut Work<'_>) -> Result<usize, Error> {
    // Remove only complete comments on the same line. The source pass was
    // charged by the field check. Keep bytes from unterminated comments.
    let mut visible = String::new();
    visible
        .try_reserve(text.len())
        .map_err(|_| Error::Internal)?;
    let mut comment = None;
    let mut nonblank = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        nonblank |= discourse_trim(c).nonblank;
        let tail = chars.as_str();
        if let Some(start) = comment {
            if c == '\n' {
                comment = None;
            } else if c == '-' && tail.starts_with("->") {
                visible.truncate(start);
                comment = None;
                chars.next();
                chars.next();
                continue;
            }
        } else if c == '<' && tail.starts_with("!--") {
            comment = Some(visible.len());
            // The opener cannot also be part of the closing delimiter.
            visible.push_str("<!--");
            chars.next();
            chars.next();
            chars.next();
            continue;
        }
        visible.push(c);
    }
    if !nonblank {
        return Ok(0);
    }
    work.read(visible.len())?;
    let mut total = 0;
    let mut trailing = 0;
    let mut previous = None;
    let mut chars = visible.char_indices();
    while let Some((pos, c)) = chars.next() {
        let edge = discourse_trim(c).edge;
        if total == 0 && edge {
            continue;
        }
        if c == ':'
            && let Some(size) = shortcode(visible.get(pos + 1..).ok_or(Error::Internal)?, work)?
        {
            while chars.offset() <= pos + size {
                chars.next();
            }
            previous = None;
            total += 1;
            trailing = 0;
        } else if !matches!(c, '.' | ',') || previous != Some(c) {
            total += 1;
            trailing = if edge { trailing + 1 } else { 0 };
            previous = Some(c);
        }
    }
    Ok(total - trailing)
}

fn shortcode(after_colon: &str, work: &mut Work<'_>) -> Result<Option<usize>, Error> {
    fn part(text: &str, work: &mut Work<'_>) -> Result<Option<usize>, Error> {
        for size in 0..text.len() {
            work.read(1)?;
            let &byte = text.as_bytes().get(size).ok_or(Error::Internal)?;
            if !(byte.is_ascii_alphanumeric() || byte == b'_') {
                return Ok((size != 0 && byte == b':').then_some(size + 1));
            }
        }
        Ok(None)
    }
    let Some(first) = part(after_colon, work)? else {
        return Ok(None);
    };
    let second = part(after_colon.get(first..).ok_or(Error::Internal)?, work)?.unwrap_or(0);
    Ok(Some(first + second))
}

fn telegram_length<const MESSAGE: bool>(
    text: &str,
    max: usize,
    work: &mut Work<'_>,
) -> (usize, usize) {
    let mut total = 0;
    let mut pending = 0;
    let mut cap = 0;
    let mut visible = false;
    for (pos, c) in text.char_indices() {
        if (1..=max).contains(&total) && visible {
            cap = pos;
        }
        if telegram_ignored(c) {
            continue;
        }
        let trim = telegram_trim::<MESSAGE>(c);
        if trim.edge {
            pending += usize::from(total != 0);
        } else {
            total += pending + 1;
            pending = 0;
            visible |= trim.nonblank;
            if total > max && visible {
                work.exceed(Length::TelegramText, max);
            }
        }
    }
    (if visible { total } else { 0 }, cap)
}

fn telegram_trim<const MESSAGE: bool>(c: char) -> Trim {
    let edge = c <= ' ' || telegram_ignored(c);
    Trim {
        edge,
        nonblank: !edge && (!MESSAGE || telegram_visible(c)),
    }
}

fn telegram_ignored(c: char) -> bool {
    matches!(
        c,
        '\r' | '\u{030A}' | '\u{0333}' | '\u{033F}' | '\u{2028}'..='\u{202E}'
    )
}

fn telegram_visible(c: char) -> bool {
    !matches!(c, '\u{00A0}' | '\u{1680}' | '\u{180E}' |
        '\u{2000}'..='\u{200F}' | '\u{202F}' | '\u{205F}' | '\u{2800}' |
        '\u{3000}' | '\u{FEFF}' | '\u{FFFC}' | '\u{E0000}'..='\u{E007F}')
}

pub(super) struct Tag<'a> {
    pub(super) index: usize,
    pub(super) original: &'a str,
    pub(super) repaired: Option<String>,
    has_separator: bool,
}

impl Tag<'_> {
    pub(super) fn text(&self) -> &str {
        self.repaired.as_deref().unwrap_or(self.original)
    }

    pub(super) fn separator(&self) -> &'static str {
        if self.has_separator { "\n" } else { "" }
    }

    fn refusal(&self, reason: &'static str) -> TextRefusal {
        TextRefusal {
            reason,
            text: SourceText::YouTubeTag(self.index),
            source: 0..self.original.len(),
            scalar: None,
        }
    }
}

pub(super) fn validate_tags(
    text: &str,
    ranges: &[Range<usize>],
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let mut end = 0;
    let mut ranges = ranges.iter();
    while let Some(range) = work.next_entry(&mut ranges)? {
        if end != range.start || range.end < end || range.end > text.len() {
            return Err(Error::InvalidTagRanges);
        }
        if range.end != end && range.end < text.len() {
            work.read(1)?;
            if !text.is_char_boundary(range.end) {
                return Err(Error::InvalidTagRanges);
            }
        }
        end = range.end;
    }
    if end == text.len() {
        Ok(())
    } else {
        Err(Error::InvalidTagRanges)
    }
}

pub(super) struct Tags<'a> {
    text: &'a str,
    ranges: Option<Cow<'a, [Range<usize>]>>,
    offset: usize,
    index: usize,
}

impl<'a> Tags<'a> {
    pub(super) fn new(text: &'a str, ranges: Option<&'a [Range<usize>]>) -> Self {
        Self {
            text,
            ranges: ranges.map(Cow::Borrowed),
            offset: 0,
            index: 0,
        }
    }

    pub(super) fn set_ranges(&mut self, ranges: Vec<Range<usize>>) {
        self.ranges = Some(Cow::Owned(ranges));
    }

    pub(super) fn index(&self) -> usize {
        self.index
    }

    pub(super) fn next(&mut self, work: &mut Work<'_>) -> Result<Option<Tag<'a>>, Error> {
        let (text, end) = if let Some(ranges) = &self.ranges {
            let Some(range) = ranges.get(self.index) else {
                return Ok(None);
            };
            work.read(1)?;
            (
                self.text.get(range.clone()).ok_or(Error::Internal)?,
                range.end,
            )
        } else if self.offset < self.text.len() {
            work.charge(1)?;
            let rest = self.text.get(self.offset..).ok_or(Error::Internal)?;
            let covered = rest
                .len()
                .min(usize::try_from(work.remaining).unwrap_or(usize::MAX));
            work.charge(covered)?;
            let bytes = rest.as_bytes().get(..covered).ok_or(Error::Internal)?;
            if let Some(lf) = bytes.iter().position(|&byte| byte == b'\n') {
                work.remaining += u64::try_from(covered - (lf + 1)).unwrap_or(u64::MAX);
                work.record_reads(lf + 1);
                (rest.get(..lf).ok_or(Error::Internal)?, self.offset + lf + 1)
            } else {
                work.record_reads(covered);
                if covered != rest.len() {
                    return Err(Error::Exhausted(Resource::Work));
                }
                (rest, self.text.len())
            }
        } else {
            return Ok(None);
        };
        let tag = Tag {
            index: self.index,
            original: text,
            repaired: None,
            has_separator: end != self.offset + text.len(),
        };
        self.index += 1;
        self.offset = end;
        Ok(Some(tag))
    }
}

pub(super) fn check_youtube(
    tags: &[Tag<'_>],
    bytes: usize,
    result: &mut ProfileResult<'_>,
    cut_spans: &mut Vec<Range<usize>>,
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let length = Length::YouTubeTags;
    let mut total = 0_usize;
    let mut cap = 0;
    let mut fitting = 0;
    let mut refusal = None;
    let mut preserves_lf_boundaries = true;
    let mut offset = 0;
    let mut entries = Vec::new();
    result.boundaries.fill(Boundary::Unavailable);
    let mut fields = tags.iter();
    while let Some(field) = work.next_entry(&mut fields)? {
        let tag = field.text();
        let separator = field.separator();
        let (mut scalars, mut has_space, mut first) = (0, false, None);
        total = total.saturating_add(usize::from(field.index != 0));
        if total > YOUTUBE_TAG_LIMIT {
            work.exceed(length, YOUTUBE_TAG_LIMIT);
        }
        let mut chars = tag.char_indices();
        while let Some((_, scalar)) = work.next_char_index(&mut chars)? {
            first.get_or_insert(scalar);
            scalars += 1;
            total = total.saturating_add(1 + 2 * usize::from(scalar == ' ' && !has_space));
            has_space |= scalar == ' ';
            preserves_lf_boundaries &= scalar != '\n';
            if total > YOUTUBE_TAG_LIMIT {
                work.exceed(length, YOUTUBE_TAG_LIMIT);
            }
        }
        result.examined_tags = result.examined_tags.max(field.index + 1);
        let tag_end = offset + tag.len();
        if !result.exceeded_limits.is_empty() && !tag.is_empty() {
            work.charge(1)?;
            push(cut_spans, offset..tag_end)?;
        }
        offset = tag_end + separator.len();
        preserves_lf_boundaries &= !separator.is_empty() || (!tag.is_empty() && offset == bytes);
        if total <= YOUTUBE_TAG_LIMIT {
            if scalars > 100 || (scalars == 1 && first.is_some_and(|c| c <= '\u{FF}')) {
                refusal.get_or_insert_with(|| field.refusal("YouTube drops tags longer than 100 characters and single Latin-1 characters"));
            }
            push(&mut entries, (tag, field))?;
            fitting += 1;
            cap = offset;
        }
    }
    result.destination_length = Some((length, total));
    result.tag_list_examined = true;
    result.youtube_tags_preserve_lf_boundaries = Some(preserves_lf_boundaries);
    result.boundaries.fill(Boundary::Fits);
    if total > YOUTUBE_TAG_LIMIT {
        excess(result, length, total, YOUTUBE_TAG_LIMIT, cap)?;
        result.fitting_tags = Some(fitting);
        return Ok(());
    } else if let Some(refusal) = refusal {
        return refusal.decide(&[], work);
    } else if work.decision.is_some() {
        return Ok(());
    }
    // Counting already gathered the at most 501 sortable entries.
    let sort_work = cap.saturating_add(entries.len()).saturating_mul(10);
    work.charge(sort_work)?;
    entries.sort_unstable_by_key(|(text, field)| (*text, field.index));
    for pair in entries.windows(2) {
        work.record_reads(2);
        if let [(left, _), (right, field)] = pair
            && left == right
        {
            return field
                .refusal("YouTube drops duplicate tags")
                .decide(&[], work);
        }
    }
    Ok(())
}

fn wiki_title(text: &str) -> Option<TextRefusal> {
    let mut part_start = 0;
    let mut relative = None;
    let mut tilde = None;
    let mut percent = None;
    let mut entity = None;
    let mut after_ampersand = None;
    for (at, scalar) in text.char_indices() {
        if matches!(
            scalar,
            '\0'..='\u{001F}'
                | '\u{007F}'
                | '\u{FFFD}'
                | '<'
                | '>'
                | '['
                | ']'
                | '|'
                | '{'
                | '}'
                | '#'
        ) {
            return Some(refused_character(
                "this character is forbidden in a MediaWiki local page name",
                at,
                scalar,
            ));
        }
        match scalar {
            '/' => {
                if relative.is_none() && matches!(text.get(part_start..at), Some("." | "..")) {
                    relative = Some(part_start..at);
                }
                part_start = at + 1;
            }
            '~' if tilde.is_none() && text.as_bytes().get(at + 1..at + 3) == Some(b"~~") => {
                tilde = Some(at..at + 3);
            }
            '%' if percent.is_none()
                && text
                    .as_bytes()
                    .get(at + 1..at + 3)
                    .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)) =>
            {
                percent = Some(at..at + 3);
            }
            _ => {}
        }
        if scalar == '&' {
            after_ampersand = Some(at);
        } else if scalar.is_ascii()
            && !scalar.is_ascii_alphanumeric()
            && let Some(start) = after_ampersand.take()
            && scalar == ';'
            && at > start + 1
        {
            entity.get_or_insert(start..at + 1);
        }
    }
    if text.is_empty() {
        return Some(refused("a local page name cannot be empty", 0..0));
    }
    if text.starts_with(':') {
        return Some(refused_character(
            "a local page name cannot start with a colon",
            0,
            ':',
        ));
    }
    if relative.is_none() && matches!(text.get(part_start..), Some("." | "..")) {
        relative = Some(part_start..text.len());
    }
    relative
        .map(|span| {
            refused(
                "a local page name cannot contain a relative path component",
                span,
            )
        })
        .or_else(|| {
            tilde.map(|span| {
                refused(
                    "a local page name cannot contain three consecutive tildes",
                    span,
                )
            })
        })
        .or_else(|| {
            percent.map(|span| {
                refused(
                    "a local page name cannot contain a percent-encoded byte",
                    span,
                )
            })
        })
        .or_else(|| {
            entity.map(|span| {
                refused(
                    "a local page name cannot contain an unexpanded character reference",
                    span,
                )
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_uses_latest_release_independently_of_registry_order() {
        let earlier = preset!(
            "example-post@2026-12",
            "example",
            PublishedSpec,
            Destination::Counts
        );
        let later = preset!(
            "example-post@2027-01",
            "example",
            PublishedSpec,
            Destination::Counts
        );
        for definitions in [[earlier, later], [later, earlier]] {
            assert_eq!(
                resolve(&definitions, "example").map(|p| p.info),
                Some(later.info)
            );
            assert_eq!(
                resolve(&definitions, earlier.info.id).map(|p| p.info),
                Some(earlier.info)
            );
            assert_eq!(
                resolve(&definitions, later.info.id).map(|p| p.info),
                Some(later.info)
            );
            assert!(latest(&definitions).eq([("example", later.info)]));
        }
    }
}
#[test]
fn lf_delimiter_search_charges_only_covered_bytes_through_the_first_lf() {
    let input = format!("é\n{}", "a".repeat(100_000));
    let mut tags = Tags::new(&input, None);
    let mut work = Work::new(5);
    assert!(matches!(tags.next(&mut work), Ok(Some(tag))
            if tag.original == "é" && tag.separator() == "\n"));
    assert_eq!(work.remaining, 1);
    assert!(matches!(
        tags.next(&mut work),
        Err(Error::Exhausted(Resource::Work))
    ));
}
