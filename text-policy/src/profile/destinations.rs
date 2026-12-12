use std::ops::Range;

use crate::{Counts, Error, Kind, Rule, Work, push, scan};

use super::{
    Assurance, FacetIssue, Length, LimitExceeded, Preset, ProfileInput, ProfileResult, Refusal,
    Unit, rewrite, x,
};

mod mastodon;

const YOUTUBE_TAG_LIMIT: usize = 500;
const DISCOURSE_BODY_MAX: usize = 32_000;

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
                assurance: Assurance::$assurance,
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
        limits[(Bytes, 32_768)]
    ),
    preset!(
        "telegram-caption@2026-12",
        "telegram-caption",
        AuthoritativeApi,
        Destination::Telegram(false),
        limits[(Bytes, 32_768)]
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
    destination: Destination,
    original: &str,
    text: &str,
    input: ProfileInput<'_>,
    counts: Counts,
    maps: &[Vec<rewrite::Change>],
    findings: &mut scan::Findings,
    result: &mut ProfileResult<'_>,
    work: &mut Work,
) -> Result<Option<Refusal>, Error> {
    let changed = !result.repairs.is_empty();
    let mut tag_ranges = Vec::new();
    let mut input = input;
    match destination {
        Destination::X => return check_x(text, maps, findings, result, work),
        Destination::Bluesky => {
            if let Some(ranges) = input.facets {
                let refusal = check_facets(original, ranges, work)?;
                result.bluesky_facet_count = Some(ranges.len());
                if !changed || refusal.is_some() {
                    return Ok(refusal);
                }
                for range in ranges {
                    work.charge(1)?;
                    match rewrite::candidate_range(range.clone(), maps, work)? {
                        Some(mapped) if !mapped.is_empty() => {}
                        Some(_) => {
                            return Ok(Some(refused(
                                "a repair removed the Bluesky facet text",
                                range.clone(),
                            )));
                        }
                        None => {
                            return Ok(Some(refused(
                                "a repair crosses a Bluesky facet boundary",
                                range.clone(),
                            )));
                        }
                    }
                }
            }
            return Ok(None);
        }
        Destination::YouTubeTags if changed => {
            if let Some(ranges) = input.tags {
                let mut end = 0;
                for range in ranges {
                    work.charge(1)?;
                    if range.start != end || original.get(range.clone()).is_none() {
                        return Err(Error::InvalidTagRanges);
                    }
                    end = range.end;
                    let Some(mapped) = rewrite::candidate_range(range.clone(), maps, work)? else {
                        return Ok(Some(refused(
                            "a repair crosses a YouTube tag boundary",
                            range.clone(),
                        )));
                    };
                    push(&mut tag_ranges, mapped)?;
                }
                if end != original.len() {
                    return Err(Error::InvalidTagRanges);
                }
                input.tags = Some(&tag_ranges);
            }
        }
        _ => {}
    }
    let failure = check_text(destination, text, input, counts, result, work)?;
    if changed && let Some(Refusal::DestinationText { reason, source }) = failure {
        return Ok(Some(refused(
            reason,
            rewrite::original_span(source, maps, work)?,
        )));
    }
    Ok(failure)
}

fn check_x(
    text: &str,
    maps: &[Vec<rewrite::Change>],
    findings: &mut scan::Findings,
    result: &mut ProfileResult<'_>,
    work: &mut Work,
) -> Result<Option<Refusal>, Error> {
    let weighted = x::measure(text, work)?;
    result.x_weighted_length = Some(weighted.total);
    excess(
        result,
        Length::XWeighted,
        weighted.total,
        x::MAX,
        Some(weighted.boundary),
        work,
    )?;
    if let Some((span, scalar)) = weighted.invalid {
        let source = rewrite::original_span(span, maps, work)?;
        findings.record(source.clone(), Kind::XInvalidCharacter { scalar }, None)?;
        Ok(Some(Refusal::InvalidXCharacter { scalar, source }))
    } else {
        Ok((weighted.total == 0).then_some(Refusal::EmptyXPost))
    }
}

fn check_facets(
    text: &str,
    ranges: &[Range<usize>],
    work: &mut Work,
) -> Result<Option<Refusal>, Error> {
    let refusal = |index, range: &Range<usize>, issue| {
        Some(Refusal::BlueskyFacet {
            index,
            range: range.clone(),
            issue,
        })
    };
    let mut sorted = Vec::new();
    let mut ranges = ranges.iter();
    while !ranges.as_slice().is_empty() {
        work.charge(1)?;
        let index = sorted.len();
        let range = ranges.next().ok_or(Error::Internal)?;
        if range.is_empty() {
            return Ok(refusal(index, range, FacetIssue::EmptyOrReversed));
        }
        if range.end > text.len() {
            return Ok(refusal(index, range, FacetIssue::OutOfBounds));
        }
        if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
            return Ok(refusal(index, range, FacetIssue::SplitsScalar));
        }
        push(&mut sorted, (range, index))?;
    }
    let passes = sorted.len().checked_ilog2().unwrap_or(0) + 1;
    work.charge(
        sorted
            .len()
            .saturating_mul(usize::try_from(passes).map_err(|_| Error::Internal)?),
    )?;
    sorted.sort_unstable_by_key(|(range, index)| (range.start, *index));
    let mut end = 0;
    for (range, index) in sorted {
        if range.start < end {
            return Ok(refusal(index, range, FacetIssue::Overlap));
        }
        end = range.end;
    }
    Ok(None)
}

fn check_text(
    rule: Destination,
    text: &str,
    input: ProfileInput<'_>,
    counts: Counts,
    result: &mut ProfileResult<'_>,
    work: &mut Work,
) -> Result<Option<Refusal>, Error> {
    match rule {
        Destination::X | Destination::Bluesky | Destination::Counts => {
            return Ok(None);
        }
        Destination::Minimum(min) => {
            return Ok(minimum(Length::Unit(Scalars), counts.scalars, min));
        }
        _ => work.charge(text.len())?,
    }
    let failure = match rule {
        Destination::Mastodon | Destination::MastodonWarning => {
            let (total, boundary) = if matches!(rule, Destination::Mastodon) {
                mastodon::measure(text, input.warning.unwrap_or_default(), input.quote, work)?
            } else {
                mastodon::warning(text)
            };
            let length = Length::MastodonWeighted;
            result.destination_length = Some((length, total));
            excess(result, length, total, mastodon::MAX, boundary, work)?;
            None
        }
        Destination::DiscourseBody(min) => {
            if ruby_blank(text) {
                minimum(Length::Unit(Scalars), 0, min)
            } else if counts.scalars > DISCOURSE_BODY_MAX {
                None
            } else {
                minimum(
                    Length::Unit(Scalars),
                    discourse_body_length(text, work)?,
                    min,
                )
            }
        }
        Destination::ZulipMessage => {
            let body = text
                .trim_end_matches(python_whitespace)
                .trim_start_matches('\n');
            let failure = body.find('\0').map(|pos| {
                let pos = text.len() - text.trim_start_matches('\n').len() + pos;
                refused("Zulip messages cannot contain U+0000", pos..pos + 1)
            });
            let total = scalar_limit(
                body,
                text.len() - text.trim_start_matches('\n').len(),
                10_000,
                result,
                work,
            )?;
            failure.or_else(|| minimum(Length::Unit(Scalars), total, 1))
        }
        Destination::ZulipTopic => {
            let topic = text.trim_matches(python_whitespace);
            if matches!(topic, "general chat" | "(no topic)" | "") {
                result.destination_length = Some((Length::Unit(Scalars), 0));
                return Ok(None);
            }
            let start = text.len() - text.trim_start_matches(python_whitespace).len();
            let failure = topic
                .char_indices()
                .find(|&(_, c)| {
                    let cp = u32::from(c);
                    c.is_control() || (0xFDD0..=0xFDEF).contains(&cp) || cp & 0xFFFF >= 0xFFFE
                })
                .map(|(pos, c)| {
                    let pos = start + pos;
                    refused(
                        "Zulip topics cannot contain controls or Unicode noncharacters",
                        pos..pos + c.len_utf8(),
                    )
                });
            scalar_limit(topic, start, 60, result, work)?;
            failure
        }
        Destination::Telegram(message) => {
            let max = if message { 4_096 } else { 1_024 };
            let (total, boundary) = telegram_length(text, max, message);
            result.destination_length = Some((Length::TelegramText, total));
            excess(result, Length::TelegramText, total, max, boundary, work)?;
            minimum(Length::TelegramText, total, usize::from(message))
        }
        Destination::YouTubeTags => {
            let (total, boundary, refusal) = youtube_tags(text, input.tags, work)?;
            result.destination_length = Some((Length::YouTubeTags, total));
            excess(
                result,
                Length::YouTubeTags,
                total,
                YOUTUBE_TAG_LIMIT,
                boundary,
                work,
            )?;
            refusal
        }
        Destination::WikiTitle => wiki_title(text),
        Destination::VideoTitle | Destination::VideoDescription => {
            let required = matches!(rule, Destination::VideoTitle);
            character(
                text,
                |c| matches!(c, '<' | '>'),
                "YouTube video metadata cannot contain angle brackets",
            )
            .or_else(|| minimum(Length::Unit(Scalars), counts.scalars, usize::from(required)))
        }
        Destination::IssueTitle => character(
            text,
            |c| matches!(c, '\r' | '\n'),
            "GitHub issue titles must be on one line",
        )
        .or_else(|| blank(text)),
        Destination::HnTitle => blank(text),
        _ => None,
    };
    Ok(failure)
}

fn refused(reason: &'static str, source: Range<usize>) -> Refusal {
    Refusal::DestinationText { reason, source }
}

fn character(
    text: &str,
    predicate: impl Fn(char) -> bool,
    reason: &'static str,
) -> Option<Refusal> {
    text.char_indices()
        .find(|&(_, c)| predicate(c))
        .map(|(at, c)| refused(reason, at..at + c.len_utf8()))
}

fn blank(text: &str) -> Option<Refusal> {
    text.trim()
        .is_empty()
        .then(|| refused("this field requires nonblank text", 0..text.len()))
}

fn minimum(length: Length, actual: usize, min: usize) -> Option<Refusal> {
    (actual < min).then_some(Refusal::DestinationMinimum {
        length,
        min,
        actual,
    })
}

fn excess(
    result: &mut ProfileResult<'_>,
    length: Length,
    total: usize,
    max: usize,
    boundary: Option<usize>,
    work: &mut Work,
) -> Result<(), Error> {
    if total > max {
        work.charge(1)?;
        if boundary.is_none() {
            result.no_fitting_boundary = Some(length);
        }
        push(
            &mut result.exceeded_limits,
            LimitExceeded {
                length,
                max,
                over_by: total - max,
                last_boundary: boundary.unwrap_or_default(),
            },
        )?;
    }
    Ok(())
}

fn python_whitespace(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{001C}'..='\u{001F}')
}

fn scalar_limit(
    trimmed: &str,
    start: usize,
    max: usize,
    result: &mut ProfileResult<'_>,
    work: &mut Work,
) -> Result<usize, Error> {
    let length = Length::Unit(Scalars);
    let mut chars = trimmed.char_indices();
    let excess_start = chars.nth(max);
    let (total, boundary) = if let Some((pos, _)) = excess_start {
        let tail = trimmed.get(pos..).ok_or(Error::Internal)?;
        // Whitespace at the cut is trimmed even when it was internal in the draft.
        let boundary = start + trimmed.len() - tail.trim_start_matches(python_whitespace).len();
        (max + 1 + chars.count(), Some(boundary))
    } else {
        (trimmed.chars().count(), None)
    };
    result.destination_length = Some((length, total));
    excess(result, length, total, max, boundary, work)?;
    Ok(total)
}

fn ruby_edge(c: char) -> bool {
    matches!(c, '\0' | '\t'..='\r' | ' ')
}

fn ruby_blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

fn discourse_body_length(text: &str, work: &mut Work) -> Result<usize, Error> {
    let mut visible = String::new();
    for mut line in text.split_inclusive('\n') {
        while let Some((before, after)) = line.split_once("<!--") {
            let Some((_, rest)) = after.split_once("-->") else {
                break;
            };
            crate::append(&mut visible, before, work, text.len())?;
            line = rest;
        }
        crate::append(&mut visible, line, work, text.len())?;
    }

    let mut total = 0;
    let mut trailing = 0;
    let mut previous = None;
    let visible = visible.trim_start_matches(ruby_edge);
    let mut chars = visible.char_indices().peekable();
    while let Some((pos, c)) = chars.next() {
        if c == ':'
            && let Some(size) = shortcode(visible.get(pos + 1..).ok_or(Error::Internal)?, work)?
        {
            while chars.next_if(|&(at, _)| at <= pos + size).is_some() {}
            previous = None;
            total += 1;
            trailing = 0;
        } else if !matches!(c, '.' | ',') || previous != Some(c) {
            total += 1;
            trailing = if ruby_edge(c) { trailing + 1 } else { 0 };
            previous = Some(c);
        }
    }
    Ok(total - trailing)
}

fn shortcode(after_colon: &str, work: &mut Work) -> Result<Option<usize>, Error> {
    fn part(text: &str, work: &mut Work) -> Result<Option<usize>, Error> {
        for size in 0..text.len() {
            work.charge(1)?;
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

fn telegram_length(text: &str, max: usize, message: bool) -> (usize, Option<usize>) {
    let mut total = 0;
    let mut pending = 0;
    let mut boundary = (!message).then_some(0);
    let mut visible = false;
    for (pos, c) in text.char_indices() {
        if total <= max && (!message || visible) {
            boundary = Some(pos);
        }
        match c {
            '\r' | '\u{030A}' | '\u{0333}' | '\u{033F}' | '\u{2028}'..='\u{202E}' => {}
            '\0'..=' ' => pending += usize::from(total != 0),
            _ => {
                total += pending + 1;
                pending = 0;
                visible |= !matches!(c, '\u{00A0}' | '\u{1680}' | '\u{180E}' |
                    '\u{2000}'..='\u{200F}' | '\u{202F}' | '\u{205F}' | '\u{2800}' |
                    '\u{3000}' | '\u{FEFF}' | '\u{FFFC}' | '\u{E0000}'..='\u{E007F}');
            }
        }
    }
    (if message && !visible { 0 } else { total }, boundary)
}

fn youtube_tags(
    text: &str,
    ranges: Option<&[Range<usize>]>,
    work: &mut Work,
) -> Result<(usize, Option<usize>, Option<Refusal>), Error> {
    let mut total = 0_usize;
    let mut boundary = Some(0);
    let mut offset = 0;
    let mut index = 0;
    let mut entries = Vec::new();
    let mut refusal = None;
    let mut lines = text.split_inclusive('\n');
    let mut ranges = ranges.map(<[_]>::iter);
    while ranges
        .as_ref()
        .map_or(offset < text.len(), |ranges| !ranges.as_slice().is_empty())
    {
        let (tag, end) = if let Some(ranges) = &mut ranges {
            let range = ranges.next().ok_or(Error::Internal)?;
            if range.start != offset {
                return Err(Error::InvalidTagRanges);
            }
            let tag = text.get(range.clone()).ok_or(Error::InvalidTagRanges)?;
            work.charge(1)?;
            (tag, range.end)
        } else {
            work.charge(1)?;
            let line = lines.next().ok_or(Error::Internal)?;
            (line.strip_suffix('\n').unwrap_or(line), offset + line.len())
        };
        let scalars = tag.chars().count();
        total = total
            .saturating_add(usize::from(index != 0) + scalars + 2 * usize::from(tag.contains(' ')));
        if total <= YOUTUBE_TAG_LIMIT {
            if scalars > 100 || (scalars == 1 && tag.starts_with(|c| c <= '\u{FF}')) {
                refusal.get_or_insert_with(|| refused("YouTube drops tags longer than 100 characters and single Latin-1 characters", offset..offset + tag.len()));
            }
            work.charge(tag.len() + 1)?;
            push(&mut entries, (tag, offset))?;
        }
        index += 1;
        offset = end;
        if total <= YOUTUBE_TAG_LIMIT {
            boundary = Some(offset);
        }
    }
    if offset != text.len() {
        return Err(Error::InvalidTagRanges);
    }
    if total > YOUTUBE_TAG_LIMIT {
        return Ok((total, boundary, None));
    }
    // At most 501 entries fit, even when the entries are empty.
    work.charge(text.len().saturating_add(entries.len()).saturating_mul(10))?;
    entries.sort_unstable();
    for pair in entries.windows(2) {
        if let [(left, _), (right, pos)] = pair
            && left == right
        {
            refusal.get_or_insert_with(|| {
                refused("YouTube drops duplicate tags", *pos..*pos + right.len())
            });
            break;
        }
    }
    Ok((total, boundary, refusal))
}

fn wiki_title(text: &str) -> Option<Refusal> {
    let illegal = |c: char| {
        matches!(
            c,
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
        )
    };
    character(text, illegal, "this character is forbidden in a MediaWiki local page name")
        .or_else(|| text.is_empty().then(|| refused("a local page name cannot be empty", 0..0)))
        .or_else(|| {
            text.starts_with(':').then(|| refused("a local page name cannot start with a colon", 0..1))
        })
        .or_else(|| {
            let mut start = 0;
            for part in text.split('/') {
                if matches!(part, "." | "..") {
                    return Some(refused("a local page name cannot contain a relative path component", start..start + part.len()));
                }
                start += part.len() + 1;
            }
            None
        })
        .or_else(|| text.find("~~~").map(|pos| refused("a local page name cannot contain three consecutive tildes", pos..pos + 3)))
        .or_else(|| {
            text.as_bytes().windows(3).position(|bytes| {
                matches!(bytes, [b'%', a, b] if a.is_ascii_hexdigit() && b.is_ascii_hexdigit())
            }).map(|pos| refused("a local page name cannot contain a percent-encoded byte", pos..pos + 3))
        })
        .or_else(|| {
            for (at, after) in text.match_indices('&').map(|(at, _)| (at, text.get(at + 1..).unwrap_or_default())) {
                let size = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b >= 0x80).count();
                if size != 0 && after.as_bytes().get(size) == Some(&b';') {
                    return Some(refused("a local page name cannot contain an unexpanded character reference", at..at + size + 2));
                }
            }
            None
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
