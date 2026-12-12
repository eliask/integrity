use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::{
    Budget, Completeness, Counts, Edit, Error, Kind, Limit, Policy, Scan, UNICODE_VERSION,
    UnknownId, Utf8, Work, grapheme, push, require, scan,
};

mod destinations;
mod rewrite;
mod x;

use destinations::{Definition, Rule};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Unit {
    Bytes,
    Scalars,
    Utf16Units,
    Graphemes,
}

impl Unit {
    const ALL: [Self; 4] = [
        Self::Bytes,
        Self::Scalars,
        Self::Utf16Units,
        Self::Graphemes,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Scalars => "scalars",
            Self::Utf16Units => "utf16",
            Self::Graphemes => "graphemes",
        }
    }

    pub const fn count(self, counts: Counts) -> usize {
        match self {
            Self::Bytes => counts.bytes,
            Self::Scalars => counts.scalars,
            Self::Utf16Units => counts.utf16_units,
            Self::Graphemes => counts.graphemes,
        }
    }
}

impl std::str::FromStr for Unit {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|unit| unit.id() == id)
            .ok_or(UnknownId)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Assurance {
    PublishedSpec = 0,
    PinnedReferenceImplementation = 1,
    AuthoritativeApi = 2,
    Empirical = 3,
    ReferenceApproximation = 4,
}

impl Assurance {
    pub const fn id(self) -> &'static str {
        match self {
            Self::PublishedSpec => "published-spec",
            Self::PinnedReferenceImplementation => "pinned-reference-implementation",
            Self::ReferenceApproximation => "reference-approximation",
            Self::AuthoritativeApi => "authoritative-api",
            Self::Empirical => "empirical",
        }
    }
}

impl fmt::Display for Assurance {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::PublishedSpec => "published specification",
            Self::PinnedReferenceImplementation => "pinned reference implementation",
            Self::ReferenceApproximation => "reference approximation",
            Self::AuthoritativeApi => "authoritative API",
            Self::Empirical => "empirical",
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preset {
    pub id: &'static str,
    pub assurance: Assurance,
}

/// An ordinary counting unit or a length defined by a specific destination.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Length {
    Unit(Unit),
    XWeighted,
    MastodonWeighted,
    TelegramText,
    YouTubeTags,
}

impl Length {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Unit(unit) => unit.id(),
            Self::XWeighted => "x-weighted",
            Self::MastodonWeighted => "mastodon-weighted",
            Self::TelegramText => "telegram-text",
            Self::YouTubeTags => "youtube-tags",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LimitExceeded {
    pub length: Length,
    pub max: usize,
    pub over_by: usize,
    /// Exclusive byte offset of the fitting prefix in the output.
    /// For X, this is the longest fitting prefix ending at a counted boundary.
    /// When no prefix fits, this is zero. Use `ProfileResult::fitting_boundary`
    /// to distinguish that case from a fitting empty prefix.
    pub last_boundary: usize,
}

/// A draft and any additional fields or entry ranges for its destination.
#[derive(Clone, Copy, Debug)]
pub struct ProfileInput<'a> {
    text: &'a [u8],
    facets: Option<&'a [Range<usize>]>,
    warning: Option<&'a str>,
    quote: bool,
    tags: Option<&'a [Range<usize>]>,
}

impl<'a> ProfileInput<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        Self {
            text,
            facets: None,
            warning: None,
            quote: false,
            tags: None,
        }
    }

    /// Ranges are half-open UTF-8 byte offsets, with one range per facet.
    pub fn bluesky_facets(mut self, ranges: &'a [Range<usize>]) -> Self {
        self.facets = Some(ranges);
        self
    }

    /// Include the content warning in a Mastodon status's combined count.
    /// The result's text and source offsets still describe the status body.
    pub fn mastodon_warning(mut self, warning: &'a str) -> Self {
        self.warning = Some(warning);
        self
    }

    /// Check a quote post, which keeps its warning in a separate field
    /// even when the body is blank.
    pub fn mastodon_quote(mut self) -> Self {
        self.quote = true;
        self
    }

    /// Supply the original tag boundaries instead of LF-delimited lines.
    /// The ranges must partition the draft in order at UTF-8 boundaries.
    /// An empty tag uses an empty range. Offsets refer to the unmodified draft.
    pub fn youtube_tag_ranges(mut self, ranges: &'a [Range<usize>]) -> Self {
        self.tags = Some(ranges);
        self
    }
}

impl<'a> From<&'a [u8]> for ProfileInput<'a> {
    fn from(text: &'a [u8]) -> Self {
        Self::new(text)
    }
}

impl<'a, const N: usize> From<&'a [u8; N]> for ProfileInput<'a> {
    fn from(text: &'a [u8; N]) -> Self {
        Self::new(text)
    }
}

impl<'a> From<&'a str> for ProfileInput<'a> {
    fn from(text: &'a str) -> Self {
        Self::new(text.as_bytes())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum FacetIssue {
    EmptyOrReversed,
    OutOfBounds,
    SplitsScalar,
    Overlap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum EditConflictCause {
    SplitsGrapheme,
    CreatesEmoji,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Refusal {
    Check {
        policy: Policy,
        finding: crate::Finding,
    },
    Limits,
    EditConflict {
        edit: Edit,
        cause: EditConflictCause,
        sources: Vec<Range<usize>>,
    },
    BlueskyFacet {
        index: usize,
        range: Range<usize>,
        issue: FacetIssue,
    },
    EmptyXPost,
    InvalidXCharacter {
        scalar: char,
        source: Range<usize>,
    },
    DestinationMinimum {
        length: Length,
        min: usize,
        actual: usize,
    },
    DestinationText {
        reason: &'static str,
        source: Range<usize>,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Check { policy, finding } => {
                let reason = match finding.kind {
                    Kind::TagPayload if *policy == Policy::NoInvisible => {
                        "tag payload outside a valid flag that covers the whole grapheme cluster"
                    }
                    Kind::TagPayload => "tag payload outside a flag or legacy language tag",
                    kind => kind.name(),
                };
                write!(out, "{} check failed for {reason}", policy.id())?;
                match finding.kind {
                    Kind::StyledCompatibility { scalar, tag } => {
                        write!(out, " (U+{:04X}, {})", u32::from(scalar), tag.name())?;
                    }
                    Kind::Scalar {
                        scalar: scalar @ ('\u{200C}' | '\u{200D}'),
                        ..
                    } if *policy == Policy::NoInvisible => {
                        out.write_str(concat!(
                            " (requires a listed emoji spelling covering the whole grapheme cluster",
                            " or an immediately preceding character with Canonical_Combining_Class=Virama (9)",
                        ))?;
                        if scalar == '\u{200C}' {
                            out.write_str(" or the RFC 5892 joining context")?;
                        }
                        out.write_str(")")?;
                    }
                    _ => {}
                }
                write!(
                    out,
                    " at source bytes {}..{}",
                    finding.source.start, finding.source.end
                )
            }
            Self::Limits => out.write_str("length limit exceeded"),
            Self::EditConflict {
                edit,
                cause,
                sources,
            } => {
                let reason = match cause {
                    EditConflictCause::SplitsGrapheme => "would split a grapheme cluster",
                    EditConflictCause::CreatesEmoji => {
                        "would create a new emoji match across the deletion"
                    }
                };
                write!(out, "{} {reason} at source bytes ", edit.id())?;
                for (i, span) in sources.iter().enumerate() {
                    if i != 0 {
                        out.write_str(", ")?;
                    }
                    write!(out, "{}..{}", span.start, span.end)?;
                }
                Ok(())
            }
            Self::BlueskyFacet {
                index,
                range,
                issue,
            } => {
                let reason = match issue {
                    FacetIssue::EmptyOrReversed => "has an empty or reversed range",
                    FacetIssue::OutOfBounds => "extends outside the post text",
                    FacetIssue::SplitsScalar => "splits a UTF-8 character",
                    FacetIssue::Overlap => "overlaps another facet",
                };
                write!(
                    out,
                    "Bluesky facet {index} at bytes {}..{} {reason}",
                    range.start, range.end
                )
            }
            Self::EmptyXPost => out.write_str("an X post requires text"),
            Self::InvalidXCharacter { scalar, source } => write!(
                out,
                "X refuses U+{:04X} at source bytes {}..{}",
                u32::from(*scalar),
                source.start,
                source.end
            ),
            Self::DestinationMinimum {
                length,
                min,
                actual,
            } => {
                let unit = match length {
                    Length::Unit(Unit::Scalars) => "Unicode scalars",
                    Length::TelegramText => "Unicode scalars after Telegram cleanup",
                    _ => length.id(),
                };
                write!(out, "requires {min} or more {unit}, found {actual}")
            }
            Self::DestinationText { reason, source } => write!(
                out,
                "{reason} at source bytes {}..{}",
                source.start, source.end
            ),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Verdict {
    Pass,
    Refuse(Refusal),
    InvalidUtf8,
    Incomplete(Limit),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppliedEdit {
    pub edit: Edit,
    /// Byte range in the original input. It can cover an earlier deletion.
    pub source: Range<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ProfileResult<'a> {
    pub verdict: Verdict,
    /// Candidate text, including a candidate refused after editing or counting.
    /// Submit only on `Verdict::Pass`.
    pub output: Option<Cow<'a, str>>,
    pub counts: Option<Counts>,
    pub scan: Scan,
    pub edits: Vec<AppliedEdit>,
    pub exceeded_limits: Vec<LimitExceeded>,
    pub unicode_version: &'static str,
    pub preset: Option<Preset>,
    pub x_weighted_length: Option<usize>,
    pub bluesky_facet_count: Option<usize>,
    /// The count when a destination uses its own unit or a counting copy.
    pub destination_length: Option<(Length, usize)>,
    no_fitting_boundary: Option<Length>,
}

impl ProfileResult<'_> {
    /// Exclusive output byte offset for one of this result's exceeded limits.
    pub fn fitting_boundary(&self, limit: &LimitExceeded) -> Option<usize> {
        (self.no_fitting_boundary != Some(limit.length)).then_some(limit.last_boundary)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Policies(u16);

impl Policies {
    const ALL: [Policy; 11] = [
        Policy::HiddenContent,
        Policy::NoEmoji,
        Policy::NoBidiControls,
        Policy::NoInvisible,
        Policy::NoControls,
        Policy::TextControls,
        Policy::NoStyledAlphanumerics,
        Policy::AssignedText,
        Policy::Nfc,
        Policy::Lf,
        Policy::SingleLine,
    ];

    // The policy enum follows the table order. Lower bits take precedence.
    pub(super) const fn bit(policy: Policy) -> u16 {
        1 << (policy as u16)
    }

    pub(super) const fn has(self, policy: Policy) -> bool {
        self.0 & Self::bit(policy) != 0
    }

    fn set(&mut self, policy: Policy) {
        self.0 |= Self::bit(policy);
    }
}

const EDIT_ORDER: [Edit; 3] = [Edit::ToLf, Edit::RemoveEmoji, Edit::ToNfc];

const fn edit_slot(edit: Edit) -> usize {
    match edit {
        Edit::ToLf => 0,
        Edit::RemoveEmoji => 1,
        Edit::ToNfc => 2,
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProfileBuilder {
    checks: Policies,
    edits: [bool; 3],
    limits: [Option<usize>; 4],
    error: Option<BuildError>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum BuildError {
    DuplicateCheck(Policy),
    DuplicateEdit(Edit),
    DuplicateLimit(Unit),
    RedundantChecks { implied: Policy, by: Policy },
    RedundantCheck { check: Policy, edit: Edit },
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::DuplicateCheck(check) => write!(f, "repeated check {}", check.id()),
            Self::DuplicateEdit(edit) => write!(f, "repeated edit {}", edit.id()),
            Self::DuplicateLimit(unit) => write!(f, "repeated {} limit", unit.id()),
            Self::RedundantChecks { implied, by } => {
                write!(f, "{} already requires {}", by.id(), implied.id())
            }
            Self::RedundantCheck { check, edit } => {
                write!(f, "{} and {} are redundant together", check.id(), edit.id())
            }
        }
    }
}

impl std::error::Error for BuildError {}

#[allow(clippy::indexing_slicing)] // Unit and Edit select fixed array slots.
impl ProfileBuilder {
    pub fn check(mut self, check: Policy) -> Self {
        if self.checks.has(check) {
            self.error.get_or_insert(BuildError::DuplicateCheck(check));
        }
        self.checks.set(check);
        self
    }

    pub fn edit(mut self, edit: Edit) -> Self {
        if std::mem::replace(&mut self.edits[edit_slot(edit)], true) {
            self.error.get_or_insert(BuildError::DuplicateEdit(edit));
        }
        self
    }

    pub fn limit(mut self, unit: Unit, max: usize) -> Self {
        if self.limits[unit as usize].replace(max).is_some() {
            self.error.get_or_insert(BuildError::DuplicateLimit(unit));
        }
        self
    }

    pub fn build(self) -> Result<Profile, BuildError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        for (implied, by) in [
            (Policy::Lf, Policy::SingleLine),
            (Policy::HiddenContent, Policy::NoInvisible),
            (Policy::NoBidiControls, Policy::NoInvisible),
            (Policy::TextControls, Policy::NoControls),
            (Policy::Lf, Policy::NoControls),
        ] {
            if self.checks.has(implied) && self.checks.has(by) {
                return Err(BuildError::RedundantChecks { implied, by });
            }
        }
        for (check, edit) in [
            (Policy::Lf, Edit::ToLf),
            (Policy::SingleLine, Edit::ToLf),
            (Policy::NoControls, Edit::ToLf),
            (Policy::NoEmoji, Edit::RemoveEmoji),
            (Policy::Nfc, Edit::ToNfc),
        ] {
            if self.checks.has(check) && self.edits[edit_slot(edit)] {
                return Err(BuildError::RedundantCheck { check, edit });
            }
        }

        let mut early = Policies::default();
        let mut late = Policies::default();
        for check in Policies::ALL.into_iter().filter(|&p| self.checks.has(p)) {
            // A source check must keep both its verdict and its finding.
            let removes = self.edits[edit_slot(Edit::RemoveEmoji)];
            let affected = match check {
                Policy::HiddenContent
                | Policy::SingleLine
                | Policy::Lf
                | Policy::NoStyledAlphanumerics => removes,
                Policy::NoEmoji => self.edits[edit_slot(Edit::ToNfc)],
                Policy::NoInvisible => removes || self.edits[edit_slot(Edit::ToNfc)],
                Policy::TextControls => removes || self.edits[edit_slot(Edit::ToLf)],
                Policy::NoBidiControls | Policy::NoControls | Policy::AssignedText => false,
                Policy::Nfc => removes || self.edits[edit_slot(Edit::ToLf)],
            };
            if affected {
                late.set(check);
            } else {
                early.set(check);
            }
        }
        Ok(Profile {
            early,
            late,
            edits: self.edits,
            limits: self.limits,
            preset: None,
        })
    }
}

/// A reusable set of publication rules, or a dated destination preset.
#[derive(Clone, Debug)]
pub struct Profile {
    early: Policies,
    late: Policies,
    edits: [bool; 3],
    limits: [Option<usize>; 4],
    preset: Option<Definition>,
}

#[allow(clippy::indexing_slicing)] // Unit and Edit select fixed array slots.
impl Profile {
    pub fn builder() -> ProfileBuilder {
        ProfileBuilder::default()
    }

    /// Resolve a permanent ID or an alias for the latest preset.
    pub fn preset(id: &str) -> Result<Self, UnknownId> {
        let preset = destinations::resolve(destinations::ALL, id).ok_or(UnknownId)?;
        let mut profile = Self {
            early: Policies::default(),
            late: Policies::default(),
            edits: [false; 3],
            limits: [None; 4],
            preset: Some(preset),
        };
        match preset.rule {
            Rule::X => profile.edits[edit_slot(Edit::ToNfc)] = true,
            Rule::Bluesky => {
                profile.limits[Unit::Bytes as usize] = Some(3_000);
                profile.limits[Unit::Graphemes as usize] = Some(300);
            }
            Rule::Telegram(_) => profile.limits[Unit::Bytes as usize] = Some(32_768),
            Rule::DiscourseBody(_) => profile.limits[Unit::Scalars as usize] = Some(32_000),
            Rule::Limit(unit, max, _) => profile.limits[unit as usize] = Some(max),
            _ => {}
        }
        Ok(profile)
    }

    /// List the latest aliases with their permanent IDs and assurance.
    pub fn presets() -> impl Iterator<Item = (&'static str, Preset)> {
        destinations::latest(destinations::ALL)
    }

    pub fn apply<'a>(
        &self,
        input: impl Into<ProfileInput<'a>>,
        budget: Budget,
    ) -> Result<ProfileResult<'a>, Error> {
        let mut output = String::new();
        let (mut result, candidate) =
            self.run(input.into(), &mut output, budget, &mut Work(budget.work))?;
        result.output = match candidate {
            Candidate::None => None,
            Candidate::Unchanged(text) => Some(Cow::Borrowed(text)),
            Candidate::Changed => Some(Cow::Owned(output)),
        };
        Ok(result)
    }

    /// Reuse a caller's string for changed output. The buffer is scratch
    /// space, including on refusal or exhaustion. Read the result's output.
    pub fn apply_to<'a>(
        &self,
        input: impl Into<ProfileInput<'a>>,
        output: &'a mut String,
        budget: Budget,
    ) -> Result<ProfileResult<'a>, Error> {
        let (mut result, candidate) =
            self.run(input.into(), output, budget, &mut Work(budget.work))?;
        result.output = match candidate {
            Candidate::None => None,
            Candidate::Unchanged(text) => Some(Cow::Borrowed(text)),
            Candidate::Changed => Some(Cow::Borrowed(output)),
        };
        Ok(result)
    }

    fn run<'a>(
        &self,
        input: ProfileInput<'a>,
        output: &mut String,
        budget: Budget,
        work: &mut Work,
    ) -> Result<(ProfileResult<'a>, Candidate<'a>), Error> {
        let rule = self.preset.map(|preset| preset.rule);
        if input.facets.is_some() && !matches!(rule, Some(Rule::Bluesky)) {
            return Err(Error::FacetsRequireBluesky);
        }
        if (input.warning.is_some() || input.quote) && !matches!(rule, Some(Rule::Mastodon)) {
            return Err(Error::WarningRequiresMastodon);
        }
        if input.tags.is_some() && !matches!(rule, Some(Rule::YouTubeTags)) {
            return Err(Error::TagRangesRequireYouTube);
        }
        let mut findings = scan::Findings::new(budget.findings);
        let mut meter = Meter::new(self.limits);
        let (source, original) = scan::source(
            input.text,
            budget
                .input_bytes
                .saturating_sub(input.warning.map_or(0, str::len)),
            work,
            &mut findings,
            &mut meter,
            Some(self.early),
        )?;
        let mut result = ProfileResult {
            verdict: Verdict::Pass,
            output: None,
            counts: None,
            scan: source,
            edits: Vec::new(),
            exceeded_limits: Vec::new(),
            unicode_version: UNICODE_VERSION,
            preset: self.preset.map(|preset| preset.info),
            x_weighted_length: None,
            bluesky_facet_count: None,
            destination_length: None,
            no_fitting_boundary: None,
        };
        let mut candidate = Candidate::None;
        let can_refuse_early = findings
            .refused
            .as_ref()
            .is_some_and(|(policy, _)| self.late.0 & (Policies::bit(*policy) - 1) == 0);
        result.verdict = match (result.scan.completeness, result.scan.utf8) {
            _ if input
                .warning
                .is_some_and(|warning| warning.len() > budget.input_bytes) =>
            {
                Verdict::Incomplete(Limit::InputBytes)
            }
            (Completeness::Incomplete(limit), _) => Verdict::Incomplete(limit),
            (_, Utf8::Invalid) => Verdict::InvalidUtf8,
            _ if can_refuse_early => {
                Verdict::Refuse(findings.take_refusal().ok_or(Error::Internal)?)
            }
            _ => {
                match self.prepare(
                    original.ok_or(Error::Internal)?,
                    input,
                    output,
                    &mut meter,
                    &mut findings,
                    &mut result,
                    work,
                    budget.output_bytes,
                ) {
                    Ok((value, destination_refusal)) => {
                        candidate = value;
                        match findings.take_refusal().or(destination_refusal) {
                            Some(reason) => Verdict::Refuse(reason),
                            None if !result.exceeded_limits.is_empty() => {
                                Verdict::Refuse(Refusal::Limits)
                            }
                            None => Verdict::Pass,
                        }
                    }
                    Err(rewrite::Failure::Error(Error::Exhausted(limit))) => {
                        Verdict::Incomplete(limit)
                    }
                    Err(rewrite::Failure::Conflict {
                        edit,
                        cause,
                        sources,
                    }) => {
                        Verdict::Refuse(findings.take_refusal().unwrap_or(Refusal::EditConflict {
                            edit,
                            cause,
                            sources,
                        }))
                    }
                    Err(rewrite::Failure::Error(error)) => return Err(error),
                }
            }
        };
        findings.finish(&mut result.scan)?;
        Ok((result, candidate))
    }

    fn prepare<'a>(
        &self,
        original: &'a str,
        input: ProfileInput<'a>,
        output: &mut String,
        meter: &mut Meter,
        findings: &mut scan::Findings,
        result: &mut ProfileResult<'_>,
        work: &mut Work,
        output_limit: usize,
    ) -> Result<(Candidate<'a>, Option<Refusal>), rewrite::Failure> {
        let mut candidate = original;
        let mut maps: [Vec<rewrite::Change>; 3] = Default::default();
        let mut scratch = [String::new(), String::new()];
        let mut selected = EDIT_ORDER
            .into_iter()
            .zip(self.edits)
            .filter_map(|(edit, selected)| selected.then_some(edit));
        let last = selected.next_back();
        let buffers = selected
            .zip(scratch.iter_mut())
            .chain(last.zip(Some(output)));
        for (edit, buffer) in buffers {
            let changes = match apply_edit(
                edit,
                candidate,
                buffer,
                output_limit,
                work,
                &maps,
                &mut result.edits,
            ) {
                Err(error @ rewrite::Failure::Conflict { .. }) => {
                    self.check_candidate(candidate, &maps, findings, work)?;
                    return Err(error);
                }
                result => result?,
            };
            if !changes.is_empty() {
                candidate = buffer;
            } else if Some(edit) == last && !result.edits.is_empty() {
                buffer.clear();
                crate::append(buffer, candidate, work, output_limit)?;
                candidate = buffer;
            }
            maps[edit_slot(edit)] = changes;
        }
        require(candidate.len(), output_limit, Limit::OutputBytes)?;
        self.check_candidate(candidate, &maps, findings, work)?;
        if !result.edits.is_empty() {
            *meter = Meter::new(self.limits);
            meter.run(candidate, work)?;
        }
        meter.limits(&mut result.exceeded_limits, work)?;
        let mut refusal = None;
        if let Some(preset) = self.preset {
            refusal =
                destinations::check(preset.rule, candidate, input, meter.counts, result, work)?;
        }
        if matches!(self.preset.map(|preset| preset.rule), Some(Rule::X)) {
            let weighted = x::measure(candidate, work)?;
            result.x_weighted_length = Some(weighted.total);
            if let Some(over_by) = weighted.total.checked_sub(x::MAX).filter(|&over| over != 0) {
                work.charge(1)?;
                push(
                    &mut result.exceeded_limits,
                    LimitExceeded {
                        length: Length::XWeighted,
                        max: x::MAX,
                        over_by,
                        last_boundary: weighted.boundary,
                    },
                )?;
            }
            if let Some((span, scalar)) = weighted.invalid {
                let source = rewrite::original_span(span, &maps, work)?;
                findings.add(source.clone(), Kind::XInvalidCharacter { scalar }, true)?;
                refusal = Some(Refusal::InvalidXCharacter { scalar, source });
            } else if weighted.total == 0 {
                refusal = Some(Refusal::EmptyXPost);
            }
        }
        if let Some(ranges) = input.facets {
            refusal = check_facets(original, ranges, work)?;
            result.bluesky_facet_count = Some(ranges.len());
        }
        result.counts = Some(meter.counts);

        let candidate = if result.edits.is_empty() {
            Candidate::Unchanged(original)
        } else {
            Candidate::Changed
        };
        Ok((candidate, refusal))
    }

    fn check_candidate(
        &self,
        candidate: &str,
        maps: &[Vec<rewrite::Change>],
        findings: &mut scan::Findings,
        work: &mut Work,
    ) -> Result<(), Error> {
        scan::rules(
            candidate,
            true,
            Some(self.late),
            work,
            |span, kind, refusal, work| {
                let source = rewrite::original_span(span, maps, work)?;
                findings.record(source, kind, refusal)
            },
        )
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

fn apply_edit(
    edit: Edit,
    candidate: &str,
    buffer: &mut String,
    limit: usize,
    work: &mut Work,
    maps: &[Vec<rewrite::Change>],
    edits: &mut Vec<AppliedEdit>,
) -> Result<Vec<rewrite::Change>, rewrite::Failure> {
    let changes = match rewrite::apply(edit, candidate, buffer, limit, work) {
        Err(rewrite::Failure::Conflict {
            edit,
            cause,
            sources,
        }) => {
            let sources = rewrite::original_sources(sources, maps, work)?;
            return Err(rewrite::Failure::Conflict {
                edit,
                cause,
                sources,
            });
        }
        result => result?,
    };
    let mut iter = changes.iter();
    while !iter.as_slice().is_empty() {
        work.charge(1)?;
        let change = iter.next().ok_or(Error::Internal)?;
        let source = rewrite::original_span(change.edited.clone(), maps, work)?;
        push(edits, AppliedEdit { edit, source })?;
    }
    Ok(changes)
}

enum Candidate<'a> {
    None,
    Unchanged(&'a str),
    Changed,
}

#[derive(Default)]
pub(super) struct Meter {
    pub(super) counts: Counts,
    boundaries: grapheme::Boundaries,
    limits: [Option<usize>; 4],
    fits: [usize; 4],
}

#[allow(clippy::indexing_slicing)] // Unit selects fixed array slots.
impl Meter {
    fn new(limits: [Option<usize>; 4]) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    pub(super) fn scalar(&mut self, offset: usize, scalar: char) {
        let boundary = self.boundaries.starts_cluster(scalar);
        if boundary {
            self.retain(Unit::Graphemes, offset);
            self.counts.graphemes += 1;
        }
        let end = offset + scalar.len_utf8();
        self.counts.bytes = end;
        self.counts.scalars += 1;
        self.counts.utf16_units += scalar.len_utf16();
        for unit in [Unit::Bytes, Unit::Scalars, Unit::Utf16Units] {
            self.retain(unit, end);
        }
    }

    fn retain(&mut self, unit: Unit, end: usize) {
        if self.limits[unit as usize].is_some_and(|max| unit.count(self.counts) <= max) {
            self.fits[unit as usize] = end;
        }
    }

    pub(super) fn reset_boundary(&mut self) {
        self.boundaries = grapheme::Boundaries::default();
    }

    pub(super) fn run(&mut self, text: &str, work: &mut Work) -> Result<(), Error> {
        let mut chars = text.char_indices();
        while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
            self.scalar(offset, scalar);
        }
        Ok(())
    }

    fn limits(&self, violations: &mut Vec<LimitExceeded>, work: &mut Work) -> Result<(), Error> {
        for ((unit, max), last_boundary) in Unit::ALL.into_iter().zip(self.limits).zip(self.fits) {
            if let Some(max) = max.filter(|&max| unit.count(self.counts) > max) {
                work.charge(1)?;
                push(
                    violations,
                    LimitExceeded {
                        length: Length::Unit(unit),
                        max,
                        over_by: unit.count(self.counts) - max,
                        last_boundary,
                    },
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn assert_edit_exhausts_work(policy: Policy, edit: Edit, input: &str, limit: usize) {
        let profile = Profile::builder().check(policy).edit(edit).build().unwrap();
        let budget = Budget {
            input_bytes: input.len(),
            work: limit,
            findings: 0,
            output_bytes: input.len(),
        };
        let mut work = Work(budget.work);
        let (result, candidate) = profile
            .run(input.into(), &mut String::new(), budget, &mut work)
            .unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(Limit::Work));
        assert_eq!(result.scan.completeness, crate::Completeness::Complete);
        assert!(matches!(candidate, Candidate::None));
        assert_eq!(budget.work.checked_sub(work.0), Some(limit));
    }

    #[test]
    fn nfc_edit_runs_out_of_work_before_decoding() {
        assert_edit_exhausts_work(Policy::NoInvisible, Edit::ToNfc, "é", 2);
    }

    #[test]
    fn line_edit_runs_out_of_work_before_consuming_lf() {
        assert_edit_exhausts_work(Policy::TextControls, Edit::ToLf, "\r\n", 3);
    }
}
