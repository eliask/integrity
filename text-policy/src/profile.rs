use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use crate::{
    Budget, Completeness, Counts, Error, Kind, Resource, Rule, Scan, UNICODE_VERSION, UnknownId,
    Utf8, Work, grapheme, push, require, scan,
};

mod destinations;
mod rewrite;
mod x;

use destinations::{Definition, Destination};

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
pub enum RepairConflictCause {
    StillMatches,
    SplitsGrapheme,
    CreatesEmoji,
    ChangesGraphemeSegmentation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Refusal {
    Rule {
        rule: Rule,
        finding: crate::Finding,
    },
    Limits,
    RepairConflict {
        rule: Rule,
        cause: RepairConflictCause,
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
            Self::Rule { rule, finding } => {
                let reason = match finding.kind {
                    Kind::TagPayload if *rule == Rule::Invisibles => {
                        "tag payload outside a valid flag that covers the whole grapheme cluster"
                    }
                    Kind::TagPayload => "tag payload outside a flag or legacy language tag",
                    kind => kind.name(),
                };
                write!(out, "{} matched {reason}", rule.id())?;
                match finding.kind {
                    Kind::StyledCompatibility { scalar, tag } => {
                        write!(out, " (U+{:04X}, {})", u32::from(scalar), tag.name())?;
                    }
                    Kind::Scalar {
                        scalar: scalar @ ('\u{200C}' | '\u{200D}'),
                        ..
                    } if *rule == Rule::Invisibles => {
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
            Self::RepairConflict {
                rule,
                cause,
                sources,
            } => {
                let reason = match cause {
                    RepairConflictCause::StillMatches => "still matches after repair",
                    RepairConflictCause::SplitsGrapheme => "would split a grapheme cluster",
                    RepairConflictCause::ChangesGraphemeSegmentation => {
                        "would change grapheme boundaries across the deletion"
                    }
                    RepairConflictCause::CreatesEmoji => {
                        "would create a new emoji match across the deletion"
                    }
                };
                write!(out, "{} {reason} at source bytes ", rule.id())?;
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
    Incomplete(Resource),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Repair {
    pub rule: Rule,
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
    pub repairs: Vec<Repair>,
    pub exceeded_limits: Vec<LimitExceeded>,
    pub unicode_version: &'static str,
    /// The selected destination preset and the assurance of its checks.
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Action {
    Reject,
    Repair,
}

impl Action {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Reject => "reject",
            Self::Repair => "repair",
        }
    }
}

/// A borrowed rule bundle can be passed directly to `ProfileBuilder::reject`.
pub type RuleSet = [Rule];

#[derive(Clone, Copy, Debug, Default)]
pub struct Rules(u16);

impl From<Rule> for Rules {
    fn from(rule: Rule) -> Self {
        Self(Self::bit(rule))
    }
}

impl From<&RuleSet> for Rules {
    fn from(rules: &RuleSet) -> Self {
        Self(rules.iter().fold(0, |bits, &rule| bits | Self::bit(rule)))
    }
}

impl<const N: usize> From<&[Rule; N]> for Rules {
    fn from(rules: &[Rule; N]) -> Self {
        Self::from(rules.as_slice())
    }
}

impl Rules {
    const fn bit(rule: Rule) -> u16 {
        1 << (rule as u16)
    }

    pub(super) const fn has(self, rule: Rule) -> bool {
        self.0 & Self::bit(rule) != 0
    }

    fn set(&mut self, rule: Rule) {
        self.0 |= Self::bit(rule);
    }

    fn iter(self) -> impl Iterator<Item = Rule> {
        Rule::ALL.into_iter().filter(move |&rule| self.has(rule))
    }
}

const REPAIR_ORDER: [Rule; 3] = [Rule::Cr, Rule::Emoji, Rule::NonNfc];

#[derive(Clone, Debug, Default)]
pub struct ProfileBuilder {
    rejects: Rules,
    repairs: Rules,
    limits: [Option<usize>; 4],
    duplicate_limits: u8,
    preset: Option<Result<&'static Definition, UnknownId>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum BuildError {
    ConflictingActions(Rule),
    NoRepair(Rule),
    DuplicateLimit(Unit),
    UnknownId,
}

impl fmt::Display for BuildError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::ConflictingActions(rule) => {
                write!(out, "{} has both reject and repair actions", rule.id())
            }
            Self::NoRepair(rule) => write!(out, "{} has no repair", rule.id()),
            Self::DuplicateLimit(unit) => write!(out, "repeated {} limit", unit.id()),
            Self::UnknownId => out.write_str("expected a single known destination ID"),
        }
    }
}

impl std::error::Error for BuildError {}

#[allow(clippy::indexing_slicing)] // Unit selects fixed array slots.
impl ProfileBuilder {
    pub fn reject(mut self, rules: impl Into<Rules>) -> Self {
        self.rejects.0 |= rules.into().0;
        self
    }

    pub fn repair(mut self, rule: Rule) -> Self {
        self.repairs.set(rule);
        self
    }

    pub fn limit(mut self, unit: Unit, max: usize) -> Self {
        if self.limits[unit as usize].replace(max).is_some() {
            self.duplicate_limits |= 1 << (unit as u8);
        }
        self
    }

    /// Select one dated preset or an alias for the latest preset.
    /// An unknown ID or a second selection makes `build` return `BuildError::UnknownId`.
    pub fn destination(mut self, id: &str) -> Self {
        self.preset = Some(if self.preset.is_none() {
            destinations::resolve(destinations::ALL, id).ok_or(UnknownId)
        } else {
            Err(UnknownId)
        });
        self
    }

    pub fn build(self) -> Result<Profile, BuildError> {
        let preset = self.preset.transpose().map_err(|_| BuildError::UnknownId)?;
        let mut repairs = self.repairs;
        for &rule in preset.map_or(&[][..], |preset| preset.repairs) {
            repairs.set(rule);
        }
        for rule in repairs.iter() {
            if !rule.repairable() {
                return Err(BuildError::NoRepair(rule));
            }
            if self.rejects.has(rule) {
                return Err(BuildError::ConflictingActions(rule));
            }
        }
        let mut limits = self.limits;
        for unit in Unit::ALL {
            if self.duplicate_limits & (1 << unit as u8) != 0 {
                return Err(BuildError::DuplicateLimit(unit));
            }
        }
        for &(unit, max) in preset.map_or(&[][..], |preset| preset.limits) {
            if limits[unit as usize].replace(max).is_some() {
                return Err(BuildError::DuplicateLimit(unit));
            }
        }

        let mut early = Rules::default();
        let mut late = Rules::default();
        let removes = repairs.has(Rule::Emoji);
        let replaces_cr = repairs.has(Rule::Cr);
        for rule in self.rejects.iter() {
            // A source check stands in for the guard only if the enumerated
            // repairs preserve both its verdict and its finding.
            let affected = match rule {
                Rule::TagPayloads | Rule::StyledAlphanumerics => removes,
                Rule::Invisibles => removes,
                Rule::Controls => replaces_cr,
                Rule::ControlsExceptTabLf | Rule::LineBreaks | Rule::NonNfc => {
                    removes || replaces_cr
                }
                Rule::Cr => removes,
                Rule::Emoji | Rule::BidiControls | Rule::PrivateUse | Rule::Unassigned => false,
            };
            if affected {
                late.set(rule);
            } else {
                early.set(rule);
            }
        }
        Ok(Profile {
            early,
            late,
            repairs,
            limits,
            preset,
            builder: self,
        })
    }
}

/// A reusable set of publication rules, optionally with a dated destination preset.
#[derive(Clone, Debug)]
pub struct Profile {
    early: Rules,
    late: Rules,
    repairs: Rules,
    limits: [Option<usize>; 4],
    preset: Option<&'static Definition>,
    builder: ProfileBuilder,
}

impl Profile {
    pub fn builder() -> ProfileBuilder {
        ProfileBuilder::default()
    }

    /// Resolve a named profile by its permanent ID or an alias for its latest version.
    pub fn named(id: &str) -> Result<Self, BuildError> {
        Self::builder().destination(id).build()
    }

    /// Extend this profile with rules or limits.
    pub fn into_builder(self) -> ProfileBuilder {
        self.builder
    }

    pub fn rules(&self) -> impl Iterator<Item = (Rule, Action)> {
        Rule::ALL.into_iter().filter_map(|rule| {
            if self.repairs.has(rule) {
                Some((rule, Action::Repair))
            } else {
                (self.early.has(rule) || self.late.has(rule)).then_some((rule, Action::Reject))
            }
        })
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
        let rule = self.preset.map(|preset| preset.destination);
        if input.facets.is_some() && !matches!(rule, Some(Destination::Bluesky)) {
            return Err(Error::FacetsRequireBluesky);
        }
        if (input.warning.is_some() || input.quote) && !matches!(rule, Some(Destination::Mastodon))
        {
            return Err(Error::WarningRequiresMastodon);
        }
        if input.tags.is_some() && !matches!(rule, Some(Destination::YouTubeTags)) {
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
            repairs: Vec::new(),
            exceeded_limits: Vec::new(),
            unicode_version: UNICODE_VERSION,
            preset: self.preset.map(|preset| preset.info),
            x_weighted_length: None,
            bluesky_facet_count: None,
            destination_length: None,
            no_fitting_boundary: None,
        };
        let mut candidate = Candidate::None;
        // Emoji removal can fail before the guard, even when a source check
        // already found a match that would survive a successful repair.
        let can_refuse_early = !self.repairs.has(Rule::Emoji)
            && findings
                .refused
                .as_ref()
                .is_some_and(|(rule, _)| self.late.0 & (Rules::bit(*rule) - 1) == 0);
        result.verdict = match (result.scan.completeness, result.scan.utf8) {
            _ if input
                .warning
                .is_some_and(|warning| warning.len() > budget.input_bytes) =>
            {
                Verdict::Incomplete(Resource::InputBytes)
            }
            (Completeness::Incomplete(limit), _) => Verdict::Incomplete(limit),
            (_, Utf8::Invalid) => Verdict::InvalidUtf8,
            _ if can_refuse_early => Verdict::Refuse(
                findings
                    .take_refusal(self.repairs)?
                    .ok_or(Error::Internal)?,
            ),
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
                        match findings.take_refusal(self.repairs)?.or(destination_refusal) {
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
                        rule,
                        cause,
                        sources,
                    }) => Verdict::Refuse(Refusal::RepairConflict {
                        rule,
                        cause,
                        sources,
                    }),
                    Err(rewrite::Failure::Error(error)) => return Err(error),
                }
            }
        };
        findings.finish(&mut result.scan)?;
        Ok((result, candidate))
    }

    #[allow(clippy::indexing_slicing)] // Repair rules select fixed array slots.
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
        let mut selected = REPAIR_ORDER
            .into_iter()
            .filter(|&rule| self.repairs.has(rule));
        let last = selected.next_back();
        let buffers = selected
            .zip(scratch.iter_mut())
            .enumerate()
            .map(|(index, (rule, buffer))| (rule, buffer, Some(index)))
            .chain(last.map(|rule| (rule, &mut *output, None)));
        let mut candidate_in_scratch = None;
        let mut final_checks = self.late;
        for (rule, buffer, scratch_index) in buffers {
            if rule == Rule::NonNfc {
                check_candidate(self.late, candidate, &maps, findings, true, work)?;
                if findings.refused.is_some() {
                    return Ok((Candidate::None, None));
                }
                // The guard covers an unchanged NFC output. Shipped presets
                // have no reject rules, so the guard costs them no work.
                final_checks = Rules::default();
            }
            let changes = apply_repair(
                rule,
                candidate,
                buffer,
                output_limit,
                work,
                &maps,
                &mut result.repairs,
            )?;
            if !changes.is_empty() {
                candidate = buffer;
                candidate_in_scratch = scratch_index;
                if rule == Rule::NonNfc {
                    final_checks = self.builder.rejects;
                    if self.repairs.has(Rule::Emoji) {
                        final_checks.set(Rule::Emoji);
                    }
                }
            }
            maps[repair_slot(rule)?] = changes;
        }
        // CR replacement leaves no CR for subsequent stages to recreate. NFC
        // produces normalized segments at stable boundaries. Emoji removal
        // checks its own output, which NFC can then change.
        // After NFC, report new rule matches. The guard already recorded
        // observations from those matchers before normalization.
        let observe = !self.repairs.has(Rule::NonNfc);
        check_candidate(final_checks, candidate, &maps, findings, observe, work)?;
        let refusal = if findings.refused.is_some() {
            if candidate.len() > output_limit {
                return Ok((Candidate::None, None));
            }
            None
        } else {
            require(candidate.len(), output_limit, Resource::OutputBytes)?;
            if !result.repairs.is_empty() {
                *meter = Meter::new(self.limits);
                meter.run(candidate, work)?;
            }
            meter.limits(&mut result.exceeded_limits, work)?;
            let refusal = if let Some(preset) = self.preset {
                destinations::check(
                    preset.destination,
                    original,
                    candidate,
                    input,
                    meter.counts,
                    &maps,
                    findings,
                    result,
                    work,
                )?
            } else {
                None
            };
            result.counts = Some(meter.counts);
            refusal
        };
        let value = if result.repairs.is_empty() {
            Candidate::Unchanged(original)
        } else {
            // A no-op final repair can leave the candidate in a scratch buffer.
            if let Some(index) = candidate_in_scratch {
                std::mem::swap(output, &mut scratch[index]);
            }
            Candidate::Changed
        };

        Ok((value, refusal))
    }
}

fn check_candidate(
    selected: Rules,
    candidate: &str,
    maps: &[Vec<rewrite::Change>],
    findings: &mut scan::Findings,
    observe: bool,
    work: &mut Work,
) -> Result<(), Error> {
    scan::rules(
        candidate,
        true,
        Some(selected),
        work,
        |span, kind, rule, work| {
            if !observe && rule.is_none() {
                return Ok(());
            }
            let source = rewrite::original_span(span, maps, work)?;
            findings.record(source, kind, rule)
        },
    )
}

fn repair_slot(rule: Rule) -> Result<usize, Error> {
    REPAIR_ORDER
        .iter()
        .position(|&selected| selected == rule)
        .ok_or(Error::Internal)
}

fn apply_repair(
    rule: Rule,
    candidate: &str,
    buffer: &mut String,
    limit: usize,
    work: &mut Work,
    maps: &[Vec<rewrite::Change>],
    repairs: &mut Vec<Repair>,
) -> Result<Vec<rewrite::Change>, rewrite::Failure> {
    let changes = match rewrite::apply(rule, candidate, buffer, limit, work) {
        Err(rewrite::Failure::Conflict {
            rule,
            cause,
            sources,
        }) => {
            let sources = rewrite::original_sources(sources, maps, work)?;
            return Err(rewrite::Failure::Conflict {
                rule,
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
        push(repairs, Repair { rule, source })?;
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
    #![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

    use super::*;
    use unicode_normalization::UnicodeNormalization;

    const FULL: Budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 100,
        output_bytes: 4096,
    };

    #[derive(Debug, PartialEq, Eq)]
    enum StagedRefusal {
        Rule(Rule, Kind),
        Repair(Rule, RepairConflictCause),
    }

    fn matches(rule: Rule, text: &str) -> Vec<(Range<usize>, Kind)> {
        let mut matches = Vec::new();
        scan::rules(
            text,
            true,
            Some(rule.into()),
            &mut Work(FULL.work),
            |span, kind, selected, _| {
                if selected == Some(rule) {
                    matches.push((span, kind));
                }
                Ok(())
            },
        )
        .unwrap();
        matches
    }

    fn clusters(text: &str) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        grapheme::clusters(text, true, &mut Work(FULL.work), |start, cluster, _| {
            ranges.push(start..start + cluster.len());
            Ok::<_, Error>(())
        })
        .unwrap();
        ranges
    }

    fn staged_repair(rule: Rule, text: &str) -> Result<String, StagedRefusal> {
        let edits = matches(rule, text);
        let mut output = String::new();
        let mut end = 0;
        // Copy every byte between independently collected matches verbatim.
        for (span, _) in &edits {
            output.push_str(&text[end..span.start]);
            match rule {
                Rule::Cr => output.push('\n'),
                Rule::Emoji => {}
                Rule::NonNfc => output.extend(text[span.clone()].nfc()),
                _ => panic!("{rule:?} has no repair"),
            }
            end = span.end;
        }

        output.push_str(&text[end..]);
        if rule == Rule::Emoji && !edits.is_empty() {
            let original = clusters(text);
            let deleted: Vec<_> = edits.iter().map(|(span, _)| span).collect();
            if deleted.iter().any(|span| !original.contains(span)) {
                return Err(StagedRefusal::Repair(
                    rule,
                    RepairConflictCause::SplitsGrapheme,
                ));
            }
            let mut surviving = original.iter().filter(|span| !deleted.contains(span));
            let new_match = matches(rule, &output).into_iter().next();
            for cluster in clusters(&output) {
                if new_match
                    .as_ref()
                    .is_some_and(|(span, _)| cluster.contains(&span.start))
                {
                    return Err(StagedRefusal::Repair(
                        rule,
                        RepairConflictCause::CreatesEmoji,
                    ));
                }
                if surviving.next().map(Range::len) != Some(cluster.len()) {
                    return Err(StagedRefusal::Repair(
                        rule,
                        RepairConflictCause::ChangesGraphemeSegmentation,
                    ));
                }
            }
            assert!(surviving.next().is_none());
        }
        Ok(output)
    }

    fn staged_before_nfc(builder: &ProfileBuilder, input: &str) -> Result<String, StagedRefusal> {
        let mut text = input.to_owned();
        for rule in [Rule::Cr, Rule::Emoji] {
            if builder.repairs.has(rule) {
                text = staged_repair(rule, &text)?;
            }
        }
        Ok(text)
    }

    fn staged(builder: &ProfileBuilder, input: &str) -> Result<(String, String), StagedRefusal> {
        let pre_nfc = staged_before_nfc(builder, input)?;
        for rule in builder.rejects.iter() {
            if let Some((_, kind)) = matches(rule, &pre_nfc).first() {
                return Err(StagedRefusal::Rule(rule, *kind));
            }
        }
        let output = if builder.repairs.has(Rule::NonNfc) {
            staged_repair(Rule::NonNfc, &pre_nfc)?
        } else {
            pre_nfc.clone()
        };
        let all_rules = Rules(builder.rejects.0 | builder.repairs.0);
        for rule in all_rules.iter() {
            let Some((_, kind)) = matches(rule, &output).into_iter().next() else {
                continue;
            };
            return Err(if builder.repairs.has(rule) {
                StagedRefusal::Repair(rule, RepairConflictCause::StillMatches)
            } else {
                StagedRefusal::Rule(rule, kind)
            });
        }
        Ok((pre_nfc, output))
    }

    #[test]
    fn passing_profiles_agree_with_staged_checks_and_match_neither_guard_nor_final_rules() {
        let pieces = [
            "a",
            "é",
            "e\u{301}",
            "\u{0344}",
            "\u{2126}",
            "\r",
            "\n",
            "\t",
            "\u{0085}",
            "\u{E000}",
            "\u{0378}",
            "\u{10FFFF}",
            "\u{202E}",
            "\u{1100}",
            "\u{1161}",
            "🇫",
            "🇮",
            "😀",
            "😀\u{301}",
            "①\u{FE0F}",
            "☺\u{FE0E}",
            "#\u{20E3}",
            "ب\u{200C}",
            "\u{064E}",
            "خ",
            "क\u{0301}\u{094D}\u{200D}",
            "ष",
            "\u{E0001}",
            "\u{E0065}\u{E006E}",
            "🏴",
            "\u{E007F}",
        ];
        let mut inputs = vec![
            String::new(),
            "plain text".into(),
            "a😀b".into(),
            "a\r\nb😀ce\u{301}d".into(),
            "\r\n\u{1100}😀\u{1161} e\u{301}".into(),
            "\r😀\n".into(),
            "🇫😀🇮".into(),
            "🇦😀🇦".into(),
            "😀\u{301}".into(),
            "\u{E0001}😀\u{E0065}\u{E006E}".into(),
            "ب\u{200C}\u{064E}😀خ".into(),
            "क\u{0301}\u{094D}\u{200D}ष".into(),
            "a\u{094D}\u{0301}\u{200D}".into(),
        ];
        inputs.extend(pieces.iter().map(|&piece| piece.to_owned()));
        let mut random = 0x9E37_79B9_u32;
        for i in 0..384 {
            inputs.push(
                (0..=(i % 12))
                    .map(|_| {
                        random ^= random << 13;
                        random ^= random >> 17;
                        random ^= random << 5;
                        pieces.get(random as usize % pieces.len()).unwrap()
                    })
                    .copied()
                    .collect(),
            );
            inputs.push(
                (0..=(i % 12))
                    .filter_map(|_| {
                        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        char::from_u32(random % 0x11_0000)
                    })
                    .collect(),
            );
        }

        let repairable: Vec<_> = Rule::ALL
            .iter()
            .copied()
            .filter(|rule| rule.repairable())
            .collect();
        let reject_only: Vec<_> = Rule::ALL
            .iter()
            .copied()
            .filter(|rule| !rule.repairable())
            .collect();
        // Each repairable rule is absent, rejected, or repaired. Exercise each
        // combination alone, with each reject-only rule, and with all of them.
        for selection in 0..3_usize.pow(repairable.len().try_into().unwrap()) {
            let mut builder = Profile::builder();
            let mut actions = selection;
            for &rule in &repairable {
                builder = match actions % 3 {
                    1 => builder.reject(rule),
                    2 => builder.repair(rule),
                    _ => builder,
                };
                actions /= 3;
            }
            for extra in std::iter::once(&[][..])
                .chain(reject_only.iter().map(std::slice::from_ref))
                .chain(std::iter::once(reject_only.as_slice()))
            {
                let selected = builder.clone().reject(extra);
                let optimized = selected.clone().build().unwrap();
                let guard = Profile::builder().reject(selected.rejects).build().unwrap();
                let reject_all = Profile::builder()
                    .reject(Rules(selected.rejects.0 | selected.repairs.0))
                    .build()
                    .unwrap();
                for input in &inputs {
                    let result = optimized.apply(input.as_str(), FULL).unwrap();
                    // Source coordinates are covered by the focused refusal
                    // tests. Compare the deciding rule and the spelling here.
                    let refusal = match result.verdict {
                        Verdict::Pass => None,
                        Verdict::Refuse(Refusal::Rule { rule, finding }) => {
                            Some(StagedRefusal::Rule(rule, finding.kind))
                        }
                        Verdict::Refuse(Refusal::RepairConflict { rule, cause, .. }) => {
                            Some(StagedRefusal::Repair(rule, cause))
                        }
                        verdict => panic!("{input:?}: {verdict:?}"),
                    };
                    let expected = staged(&selected, input);
                    assert_eq!(
                        refusal.as_ref(),
                        expected.as_ref().err(),
                        "{input:?}, {:?}",
                        optimized.rules().collect::<Vec<_>>()
                    );
                    if let Ok((pre_nfc, output)) = expected {
                        assert_eq!(result.output.as_deref(), Some(output.as_str()), "{input:?}");
                        for (reject, spelling) in [(&guard, pre_nfc), (&reject_all, output)] {
                            let checked = reject.apply(spelling.as_str(), FULL).unwrap();
                            assert_eq!(
                                checked.verdict,
                                Verdict::Pass,
                                "{input:?} became {spelling:?}, {:?}",
                                reject.rules().collect::<Vec<_>>()
                            );
                            assert_eq!(checked.output.as_deref(), Some(spelling.as_str()));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unchanged_nfc_preserves_verdicts_at_random_budgets() {
        let pieces = [
            "a",
            "\0",
            "\r",
            "\n",
            "😀",
            "🇫",
            "🇮",
            "\u{301}",
            "\u{0344}",
            "é",
            "각",
            "\u{E000}",
            "\u{0378}",
            "\u{202E}",
            "\u{200D}",
            "\u{E0061}",
            "①",
        ];
        let presets: Vec<_> = destinations::ALL
            .iter()
            .filter(|preset| preset.repairs.is_empty())
            .collect();
        let mut random = 0x327B_23C6_u32;
        let mut next = |bound| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as usize % bound
        };
        for _ in 0..2048 {
            let input: String = (0..next(12)).map(|_| pieces[next(pieces.len())]).collect();
            let mut builder = Profile::builder();
            for rule in Rule::ALL.into_iter().filter(|&rule| rule != Rule::NonNfc) {
                builder = match next(5) {
                    0 => builder.reject(rule),
                    1 | 2 if rule.repairable() => builder.repair(rule),
                    _ => builder,
                };
            }
            builder = match next(4) {
                0 => builder.destination(presets[next(presets.len())].info.id),
                1 => builder.limit(Unit::ALL[next(Unit::ALL.len())], next(input.len() + 1)),
                _ => builder,
            };
            let pre_nfc = staged_before_nfc(&builder, &input);
            if pre_nfc
                .as_ref()
                .is_ok_and(|text| !text.nfc().eq(text.chars()))
            {
                continue;
            }

            let without = builder.clone().build().unwrap();
            let with = builder.repair(Rule::NonNfc).build().unwrap();
            let budget = Budget {
                input_bytes: if next(3) == 0 {
                    next(input.len() + 1)
                } else {
                    FULL.input_bytes
                },
                work: if next(3) == 0 { FULL.work } else { next(192) },
                findings: next(6),
                output_bytes: if next(3) == 0 {
                    FULL.output_bytes
                } else {
                    next(input.len() + 1)
                },
            };
            let plain = without.apply(input.as_str(), budget).unwrap();
            let normalized = with.apply(input.as_str(), budget).unwrap();
            let mut verdict = normalized.verdict;
            let reaches_nfc = match plain.verdict {
                // If a prior repair changes the text, it enforces the output
                // cap itself. Otherwise the cap is checked after NFC.
                Verdict::Incomplete(Resource::OutputBytes) => {
                    pre_nfc.as_deref() == Ok(input.as_str())
                }
                Verdict::Incomplete(_)
                | Verdict::InvalidUtf8
                | Verdict::Refuse(Refusal::Rule { .. } | Refusal::RepairConflict { .. }) => false,
                _ => true,
            };
            if verdict != plain.verdict
                && verdict == Verdict::Incomplete(Resource::Work)
                && reaches_nfc
            {
                // Checking NFC can exhaust work after the guard even when no
                // bytes change. A retry alone can hide a charge if the original
                // budget already covered the segment checks.
                let mut work = Work(FULL.work);
                crate::normalization::segments(
                    pre_nfc.as_deref().unwrap(),
                    true,
                    &mut work,
                    |_, _, _, _| Ok(()),
                )
                .unwrap();
                let nfc_cost = FULL.work - work.0;
                let reduced = Budget {
                    work: budget.work.saturating_sub(nfc_cost),
                    ..budget
                };
                assert_eq!(
                    without.apply(input.as_str(), reduced).unwrap().verdict,
                    Verdict::Incomplete(Resource::Work),
                    "{input:?}, {:?}, {budget:?}, NFC cost {nfc_cost}",
                    without.rules().collect::<Vec<_>>()
                );
                let retry = Budget {
                    work: budget.work + nfc_cost,
                    ..budget
                };
                verdict = with.apply(input.as_str(), retry).unwrap().verdict;
            }
            assert_eq!(
                verdict,
                plain.verdict,
                "{input:?}, {:?}, {budget:?}",
                without.rules().collect::<Vec<_>>()
            );
            for output in [plain.output, normalized.output].into_iter().flatten() {
                assert!(output.len() <= budget.output_bytes);
            }
        }
    }

    #[test]
    fn a_repaired_rule_matching_the_final_candidate_refuses_even_without_retained_findings() {
        let rule = Rule::Emoji;
        let selected = Rules::from(rule);
        let mut findings = scan::Findings::new(0);
        check_candidate(selected, "a😀", &[], &mut findings, false, &mut Work(100)).unwrap();
        assert_eq!(
            findings.take_refusal(selected).unwrap(),
            Some(Refusal::RepairConflict {
                rule,
                cause: RepairConflictCause::StillMatches,
                sources: std::iter::once(1..5).collect(),
            })
        );
    }

    fn assert_repair_exhausts_work(reject: Rule, repair: Rule, input: &str, limit: usize) {
        let profile = Profile::builder()
            .reject(reject)
            .repair(repair)
            .build()
            .unwrap();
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
        assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
        assert_eq!(result.scan.completeness, crate::Completeness::Complete);
        assert!(matches!(candidate, Candidate::None));
        assert_eq!(budget.work.checked_sub(work.0), Some(limit));
    }

    #[test]
    fn nfc_repair_runs_out_of_work_before_decoding() {
        assert_repair_exhausts_work(Rule::Invisibles, Rule::NonNfc, "é", 4);
    }

    #[test]
    fn cr_repair_runs_out_of_work_before_consuming_lf() {
        assert_repair_exhausts_work(Rule::ControlsExceptTabLf, Rule::Cr, "\r\n", 3);
    }
}
