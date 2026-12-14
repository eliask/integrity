use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use bounded_unicode::Edition;

use crate::location::SpanComputeError;
use crate::policy::{
    check_rule_enum_feature_for_edition, check_rule_feature_for_edition, field_accepts_parameters,
};
use crate::profile::repertoire::check_repertoire_features;
use crate::{
    BomMode, Budget, Completeness, Counts, DecompositionTag, EditMap, EncodingFailure, Error,
    FieldId, IngressConfig, IngressDecode, Input, Kind, Limits, OffsetUnit, ParseLimits,
    PolicyDocumentError, RepairLedger, RepairRecord, ResolvedPolicy, Resource, Rule, RuleAction,
    RuleEntry, RuleId, Scan, SourceEncoding, SourceId, SourceInfo, SourceStage, SourceText, Span,
    UnknownId, Utf8, Work, decode_ingress_with_accounting, grapheme, push, scan,
};

pub(crate) mod repertoire;
mod rewrite;

pub use repertoire::{Pack, PackId, PackSet, Repertoire};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum Unit {
    Bytes,
    Scalars,
    Utf16Units,
    Graphemes,
}

impl Unit {
    pub(crate) const ALL: [Self; 4] = [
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

/// An ordinary length counting unit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Length {
    Unit(Unit),
}

impl Length {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Unit(unit) => unit.id(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LimitExceeded {
    pub length: Length,
    pub max: usize,
    pub over_by: usize,
    /// Exclusive byte offset of a fitting prefix in the refused candidate, or zero
    /// when no prefix is reported. Use `ProfileResult::fitting_boundary`.
    pub last_boundary: usize,
}

/// Input bytes for legacy profile evaluation.
#[derive(Clone, Copy, Debug)]
pub struct ProfileInput<'a> {
    text: &'a [u8],
    is_raw_bytes: bool,
}

impl<'a> ProfileInput<'a> {
    pub fn new(text: &'a [u8]) -> Self {
        Self {
            text,
            is_raw_bytes: true,
        }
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
        Self {
            text: text.as_bytes(),
            is_raw_bytes: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RepairConflictCause {
    StillMatches,
    SplitsGrapheme,
    ChangesGraphemeSegmentation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Refusal {
    Rule {
        rule: Rule,
        text: SourceText,
        kind: Kind,
    },
    Limits,
    RepairConflict {
        rule: Rule,
        cause: RepairConflictCause,
        text: SourceText,
    },
    MinLimitNotMet {
        unit: Unit,
        min: u64,
        actual: usize,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_with_scalar_names(out, |scalar| crate::scalar_name(scalar).map(Cow::Borrowed))
    }
}

impl Refusal {
    /// Format the refusal with names from the caller. Return `None` from `name`
    /// to display a scalar by code point.
    pub fn fmt_with_scalar_names(
        &self,
        out: &mut fmt::Formatter<'_>,
        name: impl FnOnce(char) -> Option<Cow<'static, str>>,
    ) -> fmt::Result {
        match self {
            Self::Rule { rule, kind, .. } => rule_reason(out, *rule, *kind, name),
            Self::Limits => out.write_str("length limit exceeded"),
            Self::RepairConflict { rule, cause, .. } => {
                let reason = match cause {
                    RepairConflictCause::StillMatches => "still matches after repair",
                    RepairConflictCause::SplitsGrapheme => "would split a grapheme cluster",
                    RepairConflictCause::ChangesGraphemeSegmentation => {
                        "would change grapheme boundaries outside the repaired span"
                    }
                };
                write!(out, "{} {reason}", rule.id())
            }
            Self::MinLimitNotMet { unit, min, actual } => {
                write!(out, "requires {min} or more {}, found {actual}", unit.id())
            }
        }
    }
}

fn rule_reason(
    out: &mut fmt::Formatter<'_>,
    rule: Rule,
    kind: Kind,
    name: impl FnOnce(char) -> Option<Cow<'static, str>>,
) -> fmt::Result {
    write!(out, "{} matched ", rule.id())?;
    if kind == Kind::TagPayload {
        return out.write_str(if rule == Rule::Invisibles {
            "tag payload outside a valid flag that covers the whole grapheme cluster"
        } else {
            "tag payload outside a flag or legacy language tag"
        });
    }
    if let Some(scalar) = kind.scalar() {
        let tag = match kind {
            Kind::StyledCompatibility { tag, .. } => Some(tag),
            _ => None,
        };
        scalar_reason(out, scalar, tag, name)?;
    } else {
        out.write_str(kind.name())?;
    }
    match kind {
        Kind::OutsideRepertoire { .. } => out.write_str(" outside the selected repertoire")?,
        Kind::IdeographicSpaceContext => {
            out.write_str(" without an adjacent CJK letter or listed CJK punctuation")?;
        }
        Kind::Scalar {
            scalar: scalar @ ('\u{200C}' | '\u{200D}'),
            ..
        } if rule == Rule::Invisibles => {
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
    Ok(())
}

fn scalar_reason(
    out: &mut fmt::Formatter<'_>,
    scalar: char,
    tag: Option<DecompositionTag>,
    name: impl FnOnce(char) -> Option<Cow<'static, str>>,
) -> fmt::Result {
    let cp = u32::from(scalar);
    match (name(scalar), tag) {
        (Some(name), Some(tag)) => write!(out, "{name} (U+{cp:04X}, {})", tag.name()),
        (Some(name), None) => write!(out, "{name} (U+{cp:04X})"),
        (None, Some(tag)) => write!(out, "U+{cp:04X} ({})", tag.name()),
        (None, None) => write!(out, "U+{cp:04X}"),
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
    pub text: SourceText,
    /// Byte range in the original text. It can cover an earlier deletion.
    pub source: Range<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ProfileResult<'a> {
    pub verdict: Verdict,
    /// The deciding rule or malformed UTF-8 byte range in the original field.
    /// When source mapping runs out of work, this is `None`.
    pub refusal_source: Option<Range<usize>>,
    /// Original byte ranges involved in a repair conflict, when mapping finished.
    pub repair_conflict_sources: Vec<Range<usize>>,
    /// Text accepted by the profile. Present only on `Verdict::Pass`.
    pub output: Option<Cow<'a, str>>,
    /// Examined candidate text from a refusal, when available. For diagnostics only.
    pub refused_candidate: Option<Cow<'a, str>>,
    pub counts: Option<Counts>,
    pub scan: Scan,
    pub repairs: Vec<Repair>,
    pub exceeded_limits: Vec<LimitExceeded>,
    pub unicode_version: &'static str,
    boundaries: [Boundary; Unit::ALL.len()],
    unavailable_limit_count: Option<(Length, usize)>,
    findings_complete: bool,
    work_remaining: usize,
    edition: Edition,
    field_id: Option<FieldId>,
    policy_digest: Option<[u8; 32]>,
    deciding_limit: Option<(Length, usize)>,
    consumed_signature: Option<Range<usize>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Boundary {
    Fits,
    NoFit,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DecidingStage {
    Candidate,
    Output,
}

impl<'a> ProfileResult<'a> {
    /// Unicode, Emoji, and CLDR edition used for this evaluation.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// Domain-separated SHA-256 hex digest of the edition manifest used for this evaluation.
    pub const fn edition_digest(&self) -> &'static str {
        self.edition.digest()
    }

    /// Catalogue field identity asserted by the profile, if any.
    pub const fn field_id(&self) -> Option<FieldId> {
        self.field_id
    }

    /// Canonical policy digest for a core policy, or `None` if unavailable.
    pub const fn policy_digest(&self) -> Option<[u8; 32]> {
        self.policy_digest
    }

    /// Canonical policy digest as 64 lowercase hexadecimal characters, if available.
    pub fn policy_digest_hex(&self) -> Option<String> {
        self.policy_digest.map(|digest| crate::hex_digest(&digest))
    }

    /// Deciding exceeded maximum limit, when a maximum limit decided the refusal.
    pub const fn deciding_limit(&self) -> Option<(Length, usize)> {
        self.deciding_limit
    }

    /// Original byte range of the consumed byte-order mark signature, when stripped at ingress.
    pub fn consumed_signature(&self) -> Option<Range<usize>> {
        self.consumed_signature.clone()
    }

    /// Work units left after applying the profile, available for processing the result.
    pub fn work_remaining(&self) -> usize {
        self.work_remaining
    }

    /// Exclusive byte offset in the refused candidate for one of this result's exceeded limits.
    pub fn fitting_boundary(&self, limit: &LimitExceeded) -> Option<usize> {
        (self.boundary_status(limit) == Boundary::Fits).then_some(limit.last_boundary)
    }

    /// Whether the candidate or its prefix boundary is unavailable.
    pub fn fitting_boundary_unavailable(&self, limit: &LimitExceeded) -> bool {
        self.boundary_status(limit) == Boundary::Unavailable
    }

    pub(crate) fn boundary_status(&self, limit: &LimitExceeded) -> Boundary {
        let index = self
            .exceeded_limits
            .iter()
            .position(|entry| std::ptr::eq(entry, limit))
            .or_else(|| self.exceeded_limits.iter().position(|entry| entry == limit));
        if let Some(status) = index.and_then(|index| self.boundaries.get(index)) {
            *status
        } else if limit.last_boundary == 0 {
            Boundary::NoFit
        } else {
            Boundary::Fits
        }
    }

    /// The unit and maximum of a proven violation whose count could not finish.
    pub fn unavailable_limit_count(&self) -> Option<(Length, usize)> {
        self.unavailable_limit_count
    }

    /// Whether work was sufficient to collect findings. The findings cap
    /// can still omit findings from a complete collection.
    pub fn findings_complete(&self) -> bool {
        self.findings_complete
    }

    fn finish_boundaries(
        &mut self,
        output: Option<&str>,
        work: &mut Work<'_>,
    ) -> Result<(), Error> {
        for (index, limit) in self.exceeded_limits.iter_mut().enumerate() {
            let status = self.boundaries.get_mut(index).ok_or(Error::Internal)?;
            *status = match (output, *status) {
                (Some(_), Boundary::Fits)
                    if self.counts.is_none()
                        && limit.length == Length::Unit(Unit::Bytes)
                        && limit.max != 0 =>
                {
                    Boundary::Unavailable
                }
                (Some(output), Boundary::Fits) => {
                    match ordinary_cutoff(self.edition, output, limit, work) {
                        Ok(Some(end)) => {
                            limit.last_boundary = end;
                            Boundary::Fits
                        }
                        Ok(None) => Boundary::NoFit,
                        Err(Error::Exhausted(Resource::Work)) => Boundary::Unavailable,
                        Err(error) => return Err(error),
                    }
                }
                _ => Boundary::Unavailable,
            };
            if *status != Boundary::Fits {
                limit.last_boundary = 0;
            }
        }
        Ok(())
    }

    fn set_candidate(&mut self, candidate: Option<Cow<'a, str>>) {
        match self.verdict {
            Verdict::Pass => self.output = candidate,
            Verdict::Refuse(_) => self.refused_candidate = candidate,
            Verdict::InvalidUtf8 | Verdict::Incomplete(_) => {}
        }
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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Rules([bool; Rule::ALL.len()]);

impl From<Rule> for Rules {
    fn from(rule: Rule) -> Self {
        let mut rules = Self::default();
        rules.set(rule);
        rules
    }
}

impl From<RuleId> for Rules {
    fn from(rule: RuleId) -> Self {
        Self::from(rule.as_rule())
    }
}

impl From<&RuleSet> for Rules {
    fn from(rules: &RuleSet) -> Self {
        let mut set = Self::default();
        for &rule in rules {
            set.set(rule);
        }
        set
    }
}

impl<const N: usize> From<&[Rule; N]> for Rules {
    fn from(rules: &[Rule; N]) -> Self {
        Self::from(rules.as_slice())
    }
}

impl From<&[RuleId]> for Rules {
    fn from(rules: &[RuleId]) -> Self {
        let mut set = Self::default();
        for &rule in rules {
            set.set(rule.as_rule());
        }
        set
    }
}

impl<const N: usize> From<&[RuleId; N]> for Rules {
    fn from(rules: &[RuleId; N]) -> Self {
        Self::from(rules.as_slice())
    }
}

impl Rules {
    const fn slot(rule: Rule) -> usize {
        match rule {
            Rule::TagPayloads => 0,
            Rule::Emoji => 1,
            Rule::BidiControls => 2,
            Rule::Invisibles => 3,
            Rule::Controls => 4,
            Rule::ControlsExceptTabLf => 5,
            Rule::StyledAlphanumerics => 6,
            Rule::PrivateUse => 7,
            Rule::Unassigned => 8,
            Rule::NonNfc => 9,
            Rule::Cr => 10,
            Rule::LineBreaks => 11,
            Rule::PasteDebris => 12,
            Rule::SpaceVariants => 13,
            Rule::HyphenVariants => 14,
            Rule::LineEndWhitespace => 15,
            Rule::OuterWhitespace => 16,
            Rule::RepeatedSpaces => 17,
            Rule::Repertoire => 18,
            Rule::MixedScriptWords => 19,
        }
    }

    pub(super) const fn has(self, rule: Rule) -> bool {
        let index = Self::slot(rule);
        let mut cursor = self.0.as_slice();
        let mut at = 0usize;
        while let [head, tail @ ..] = cursor {
            if at == index {
                return *head;
            }
            cursor = tail;
            at += 1;
        }
        false
    }

    pub(crate) const fn set(&mut self, rule: Rule) {
        let index = Self::slot(rule);
        let mut cursor: &mut [bool] = &mut self.0;
        let mut at = 0usize;
        while let [head, tail @ ..] = cursor {
            if at == index {
                *head = true;
                return;
            }
            cursor = tail;
            at += 1;
        }
    }

    pub(super) const fn union(mut self, other: Self) -> Self {
        let mut dst: &mut [bool] = &mut self.0;
        let mut src: &[bool] = &other.0;
        while let ([d, dst_tail @ ..], [s, src_tail @ ..]) = (dst, src) {
            *d |= *s;
            dst = dst_tail;
            src = src_tail;
        }
        self
    }

    pub(super) const fn intersects(self, other: Self) -> bool {
        let mut left: &[bool] = &self.0;
        let mut right: &[bool] = &other.0;
        while let ([l, left_tail @ ..], [r, right_tail @ ..]) = (left, right) {
            if *l && *r {
                return true;
            }
            left = left_tail;
            right = right_tail;
        }
        false
    }

    pub(super) const fn is_empty(self) -> bool {
        let mut cursor: &[bool] = &self.0;
        while let [head, tail @ ..] = cursor {
            if *head {
                return false;
            }
            cursor = tail;
        }
        true
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = Rule> {
        Rule::ALL.into_iter().filter(move |&rule| self.has(rule))
    }
}

const _: () = {
    let mut index = 0usize;
    let mut cursor = Rule::ALL.as_slice();
    while let [rule, rest @ ..] = cursor {
        assert!(Rules::slot(*rule) == index);
        index += 1;
        cursor = rest;
    }
};

const REPAIR_ORDER: [Rule; 8] = [
    Rule::Cr,
    Rule::PasteDebris,
    Rule::SpaceVariants,
    Rule::HyphenVariants,
    Rule::Emoji,
    Rule::LineEndWhitespace,
    Rule::OuterWhitespace,
    Rule::NonNfc,
];

#[derive(Clone, Debug, Default)]
pub struct ProfileBuilder {
    derived: bool,
    base_field: Option<FieldId>,
    base_rejects: Rules,
    base_repairs: Rules,
    removed: Rules,
    rejects: Rules,
    repairs: Rules,
    explicit_reject_repertoire: bool,
    default_edition: Option<Edition>,
    edition: Option<Edition>,
    duplicate_edition: bool,
    default_ingress: Option<IngressConfig>,
    ingress: Option<IngressConfig>,
    duplicate_ingress: bool,
    default_repertoire: Option<Repertoire>,
    repertoire: Option<Repertoire>,
    conflicting_repertoire: bool,
    default_min_limits: [Option<u64>; 4],
    default_limits: [Option<u64>; 4],
    min_limits: [Option<u64>; 4],
    limits: [Option<u64>; 4],
    duplicate_min_limits: u8,
    duplicate_limits: u8,
    field: Option<FieldId>,
    field_set: bool,
    duplicate_field: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum BuildError {
    ConflictingActions(Rule),
    ConflictingRuleAction(RuleId),
    NoRepair(Rule),
    DuplicateLimit(Unit),
    ConflictingLimits(Unit),
    LimitOutOfRange(Unit),
    EmptyPacks,
    ConflictingRepertoire,
    MissingRepertoire,
    DuplicateIngress,
    DuplicateEdition,
    DuplicateField,
    NotInBase(RuleId),
    IncompatiblePolicy,
    UnknownPack,
    UnknownId,
    FeatureDisabled {
        feature: &'static str,
        id: &'static str,
    },
}

impl BuildError {
    /// If this error is [`BuildError::FeatureDisabled`], return `(feature, id)`.
    pub const fn disabled_feature(&self) -> Option<(&'static str, &'static str)> {
        match *self {
            Self::FeatureDisabled { feature, id } => Some((feature, id)),
            _ => None,
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::ConflictingActions(rule) => {
                write!(out, "{} has both reject and repair actions", rule.id())
            }
            Self::ConflictingRuleAction(rule) => {
                write!(out, "{rule} has both reject and repair actions")
            }
            Self::NoRepair(rule) => write!(out, "{} has no repair", rule.id()),
            Self::DuplicateLimit(unit) => write!(out, "repeated {} limit", unit.id()),
            Self::ConflictingLimits(unit) => {
                write!(out, "{} minimum limit exceeds maximum", unit.id())
            }
            Self::LimitOutOfRange(unit) => write!(
                out,
                "{} limit exceeds schema maximum {}",
                unit.id(),
                crate::MAX_POLICY_INT
            ),
            Self::EmptyPacks => out.write_str("select at least one repertoire pack"),
            Self::ConflictingRepertoire => out.write_str("conflicting repertoire selection"),
            Self::MissingRepertoire => out.write_str("missing repertoire selection"),
            Self::DuplicateIngress => out.write_str("repeated ingress configuration"),
            Self::DuplicateEdition => out.write_str("repeated edition selection"),
            Self::DuplicateField => out.write_str("repeated field selection"),
            Self::NotInBase(rule) => write!(out, "{rule} is not in the base rule set"),
            Self::IncompatiblePolicy => {
                out.write_str("policy parameters are incompatible with the selected field")
            }
            Self::UnknownPack => out.write_str("unknown repertoire pack ID"),
            Self::UnknownId => out.write_str("expected a single known profile ID"),
            Self::FeatureDisabled { feature, id } => write!(
                out,
                "{id} requires the `{feature}` crate feature, which is disabled in this build"
            ),
        }
    }
}

impl std::error::Error for BuildError {}

#[allow(clippy::indexing_slicing)] // Unit selects fixed array slots.
impl ProfileBuilder {
    pub fn reject(mut self, rules: impl Into<Rules>) -> Self {
        let incoming = rules.into();
        if incoming.has(Rule::Repertoire) {
            self.explicit_reject_repertoire = true;
        }
        self.rejects = self.rejects.union(incoming);
        self
    }

    pub fn repair(mut self, rule: Rule) -> Self {
        self.repairs.set(rule);
        self
    }

    /// Remove one or more rules from an inherited base rule set.
    pub fn without(mut self, rules: impl Into<Rules>) -> Self {
        self.removed = self.removed.union(rules.into());
        self
    }

    /// Assert a catalogue field for this builder.
    pub fn field(mut self, field: FieldId) -> Self {
        if self.field_set {
            self.duplicate_field = true;
        } else {
            self.field_set = true;
            self.field = Some(field);
        }
        self
    }

    /// Select the Unicode, Emoji, and CLDR edition once.
    pub fn edition(mut self, edition: Edition) -> Self {
        if self.edition.is_some() {
            self.duplicate_edition = true;
        } else {
            self.edition = Some(edition);
        }
        self
    }

    /// Configure the ingress mode and BOM handling once.
    pub fn ingress(mut self, ingress: IngressConfig) -> Self {
        if self.ingress.is_some() {
            self.duplicate_ingress = true;
        } else {
            self.ingress = Some(ingress);
        }
        self
    }

    /// Configure the explicit repertoire for this policy.
    pub fn repertoire(mut self, repertoire: Repertoire) -> Self {
        if self.repertoire.is_some() {
            self.conflicting_repertoire = true;
        } else {
            self.repertoire = Some(repertoire);
        }
        self
    }

    /// Reject text outside the union of the selected packs.
    pub fn allow(self, packs: impl Into<PackSet>) -> Self {
        self.repertoire(Repertoire::packs(packs.into()))
    }

    /// Set the inclusive minimum bound for `unit` once.
    pub fn min_limit(mut self, unit: Unit, min: u64) -> Self {
        if self.min_limits[unit as usize].replace(min).is_some() {
            self.duplicate_min_limits |= 1 << (unit as u8);
        }
        self
    }

    /// Set the inclusive maximum bound for `unit` once.
    pub fn max_limit(mut self, unit: Unit, max: u64) -> Self {
        if self.limits[unit as usize].replace(max).is_some() {
            self.duplicate_limits |= 1 << (unit as u8);
        }
        self
    }

    pub fn limit(self, unit: Unit, max: usize) -> Self {
        self.max_limit(unit, u64::try_from(max).unwrap_or(u64::MAX))
    }

    pub fn build(self) -> Result<Profile, BuildError> {
        if self.duplicate_field {
            return Err(BuildError::DuplicateField);
        }
        if self.duplicate_edition {
            return Err(BuildError::DuplicateEdition);
        }
        if self.duplicate_ingress {
            return Err(BuildError::DuplicateIngress);
        }

        if self.removed.has(Rule::Repertoire) {
            return Err(BuildError::UnknownId);
        }
        for rule in self.removed.iter() {
            if !self.base_rejects.has(rule) && !self.base_repairs.has(rule) {
                let rule_id = rule.as_rule_id().ok_or(BuildError::UnknownId)?;
                return Err(BuildError::NotInBase(rule_id));
            }
        }

        for rule in self.repairs.iter() {
            if !rule.repairable() {
                return Err(BuildError::NoRepair(rule));
            }
            if self.rejects.has(rule) {
                return Err(BuildError::ConflictingActions(rule));
            }
        }

        let mut rejects = Rules::default();
        let mut repairs = Rules::default();
        for rule in Rule::ALL.into_iter().filter(|&r| r != Rule::Repertoire) {
            let in_base_reject = self.base_rejects.has(rule) && !self.removed.has(rule);
            let in_base_repair = self.base_repairs.has(rule) && !self.removed.has(rule);
            let added_reject = self.rejects.has(rule);
            let added_repair = self.repairs.has(rule);
            if (in_base_reject && added_repair) || (in_base_repair && added_reject) {
                return Err(BuildError::ConflictingActions(rule));
            }
            if in_base_reject || added_reject {
                rejects.set(rule);
            }
            if in_base_repair || added_repair {
                repairs.set(rule);
            }
        }

        if self.conflicting_repertoire {
            return Err(BuildError::ConflictingRepertoire);
        }
        let effective_repertoire = self
            .repertoire
            .clone()
            .or_else(|| self.default_repertoire.clone());
        if self.explicit_reject_repertoire {
            match &effective_repertoire {
                None => return Err(BuildError::EmptyPacks),
                Some(rep) if rep.is_unrestricted() => {
                    return Err(BuildError::ConflictingRepertoire);
                }
                Some(_) => {}
            }
        }
        for unit in Unit::ALL {
            if (self.duplicate_limits | self.duplicate_min_limits) & (1 << unit as u8) != 0 {
                return Err(BuildError::DuplicateLimit(unit));
            }
        }

        let edition = match self
            .edition
            .or(self.default_edition)
            .or_else(Edition::latest)
        {
            Some(edition) => edition,
            None => {
                return Err(BuildError::FeatureDisabled {
                    feature: "edition-u18",
                    id: crate::generated_properties::EDITION_ID,
                });
            }
        };
        let ingress = self.ingress.or(self.default_ingress).unwrap_or_default();

        let mut limits = Limits::empty();
        for unit in Unit::ALL {
            let bounds = limits.get_mut(unit);
            bounds.min = self.min_limits[unit as usize].or(self.default_min_limits[unit as usize]);
            bounds.max = self.limits[unit as usize].or(self.default_limits[unit as usize]);
        }
        limits.validate()?;

        if let Some(field_id) = self.field {
            let repertoire = effective_repertoire.ok_or(BuildError::MissingRepertoire)?;
            let mut field_rejects = Rules::default();
            let mut field_repairs = Rules::default();
            for entry in ResolvedPolicy::field_definition_rules(field_id) {
                match entry.action {
                    RuleAction::Reject => field_rejects.set(entry.id.as_rule()),
                    RuleAction::Repair => field_repairs.set(entry.id.as_rule()),
                }
            }
            for rule in rejects.iter().filter(|&r| r != Rule::Repertoire) {
                if !field_rejects.has(rule) {
                    return Err(BuildError::IncompatiblePolicy);
                }
            }
            for rule in repairs.iter() {
                if !field_repairs.has(rule) {
                    return Err(BuildError::IncompatiblePolicy);
                }
            }
            let resolved = ResolvedPolicy::field(edition, field_id, repertoire, limits, ingress)?;
            return Profile::from_resolved_policy(resolved);
        }

        let repertoire = effective_repertoire.unwrap_or_else(Repertoire::unrestricted);
        check_repertoire_features(&repertoire)?;
        for rule in rejects.iter().chain(repairs.iter()) {
            check_rule_enum_feature_for_edition(edition, rule)?;
        }
        if !repairs.has(Rule::Emoji) {
            let mut entries = std::collections::BTreeMap::new();
            for rule in rejects.iter() {
                let rule_id = rule.as_rule_id().ok_or(BuildError::UnknownId)?;
                entries.insert(rule_id, RuleAction::Reject);
            }
            for rule in repairs.iter() {
                let rule_id = rule.as_rule_id().ok_or(BuildError::UnknownId)?;
                if !rule_id.descriptor().is_repairable() {
                    return Err(BuildError::NoRepair(rule));
                }
                if entries.insert(rule_id, RuleAction::Repair).is_some() {
                    return Err(BuildError::ConflictingActions(rule));
                }
            }
            let rules: Vec<RuleEntry> = entries
                .into_iter()
                .map(|(id, action)| RuleEntry::new(id, action))
                .collect();
            let field = match self.base_field {
                Some(field_id) => {
                    let matches_rules =
                        rules.as_slice() == ResolvedPolicy::field_definition_rules(field_id);
                    let matches_params =
                        field_accepts_parameters(field_id, &repertoire, &limits, &ingress);
                    if matches_rules && matches_params {
                        Some(field_id)
                    } else if self.derived {
                        None
                    } else {
                        return Err(BuildError::IncompatiblePolicy);
                    }
                }
                None => None,
            };
            let resolved =
                ResolvedPolicy::from_parts(edition, field, ingress, repertoire, rules, limits);
            return Profile::from_resolved_policy(resolved);
        }

        let builder_base_rejects = rejects;
        let builder_base_repairs = repairs;
        if !repertoire.is_unrestricted() {
            rejects.set(Rule::Repertoire);
        }
        let mut default_min_limits = [None; 4];
        let mut default_limits = [None; 4];
        for unit in Unit::ALL {
            let bounds = limits.get(unit);
            default_min_limits[unit as usize] = bounds.min;
            default_limits[unit as usize] = bounds.max;
        }
        Ok(Profile {
            edition,
            ingress,
            rejects,
            repairs,
            repertoire: repertoire.clone(),
            limits,
            field: None,
            builder: ProfileBuilder {
                derived: true,
                base_field: None,
                base_rejects: builder_base_rejects,
                base_repairs: builder_base_repairs,
                removed: Rules::default(),
                rejects: Rules::default(),
                repairs: Rules::default(),
                explicit_reject_repertoire: false,
                default_edition: Some(edition),
                edition: None,
                duplicate_edition: false,
                default_ingress: Some(ingress),
                ingress: None,
                duplicate_ingress: false,
                default_repertoire: Some(repertoire),
                repertoire: None,
                conflicting_repertoire: false,
                default_min_limits,
                default_limits,
                min_limits: [None; 4],
                limits: [None; 4],
                duplicate_min_limits: 0,
                duplicate_limits: 0,
                field: None,
                field_set: true,
                duplicate_field: false,
            },
            resolved: None,
            policy_digest: None,
        })
    }
}

/// A reusable compiled publication profile with an optional field ID.
#[derive(Clone, Debug)]
pub struct Profile {
    pub(crate) edition: Edition,
    pub(crate) ingress: IngressConfig,
    pub(crate) rejects: Rules,
    pub(crate) repairs: Rules,
    pub(crate) repertoire: Repertoire,
    limits: Limits,
    pub(crate) field: Option<FieldId>,
    builder: ProfileBuilder,
    resolved: Option<ResolvedPolicy>,
    policy_digest: Option<[u8; 32]>,
}

impl Profile {
    pub fn builder() -> ProfileBuilder {
        ProfileBuilder::default()
    }

    /// Resolve a frozen field profile with a non-empty set of writing-system packs.
    pub fn field(id: &str, packs: impl Into<PackSet>) -> Result<Self, BuildError> {
        let field_id = FieldId::from_id(id).ok_or(BuildError::UnknownId)?;
        Self::from_field(
            field_id,
            Repertoire::packs(packs.into()),
            Limits::empty(),
            IngressConfig::default(),
        )
    }

    /// Resolve a catalogue field with explicit repertoire, limits and ingress configuration.
    pub fn from_field(
        field_id: FieldId,
        repertoire: Repertoire,
        limits: Limits,
        ingress: IngressConfig,
    ) -> Result<Self, BuildError> {
        let edition = Edition::latest().ok_or(BuildError::FeatureDisabled {
            feature: "edition-u18",
            id: crate::generated_properties::EDITION_ID,
        })?;
        let resolved = ResolvedPolicy::field(edition, field_id, repertoire, limits, ingress)?;
        Self::from_resolved_policy(resolved)
    }

    /// Construct a [`Profile`] from an already-resolved schema-1 policy.
    #[allow(clippy::indexing_slicing)] // Unit selects fixed array slots.
    pub fn from_resolved_policy(resolved: ResolvedPolicy) -> Result<Self, BuildError> {
        resolved.limits().validate()?;
        check_repertoire_features(resolved.repertoire())?;
        let edition = resolved.edition();
        for entry in resolved.rules() {
            check_rule_feature_for_edition(edition, entry.id)?;
        }
        let field = resolved.field_id();
        let mut base_rejects = Rules::default();
        let mut repairs = Rules::default();
        for entry in resolved.rules() {
            match entry.action {
                RuleAction::Reject => base_rejects.set(entry.id.as_rule()),
                RuleAction::Repair => repairs.set(entry.id.as_rule()),
            }
        }
        let mut rejects = base_rejects;
        if !resolved.repertoire().is_unrestricted() {
            rejects.set(Rule::Repertoire);
        }
        let limits = *resolved.limits();
        let mut default_min_limits = [None; 4];
        let mut default_limits = [None; 4];
        for unit in Unit::ALL {
            let bounds = limits.get(unit);
            default_min_limits[unit as usize] = bounds.min;
            default_limits[unit as usize] = bounds.max;
        }
        let repertoire = resolved.repertoire().clone();
        let policy_digest = Some(resolved.policy_digest());
        let ingress = resolved.ingress();
        let builder = ProfileBuilder {
            derived: true,
            base_field: field,
            base_rejects,
            base_repairs: repairs,
            removed: Rules::default(),
            rejects: Rules::default(),
            repairs: Rules::default(),
            explicit_reject_repertoire: false,
            default_edition: Some(edition),
            edition: None,
            duplicate_edition: false,
            default_ingress: Some(ingress),
            ingress: None,
            duplicate_ingress: false,
            default_repertoire: Some(repertoire.clone()),
            repertoire: None,
            conflicting_repertoire: false,
            default_min_limits,
            default_limits,
            min_limits: [None; 4],
            limits: [None; 4],
            duplicate_min_limits: 0,
            duplicate_limits: 0,
            field: None,
            field_set: true,
            duplicate_field: false,
        };
        Ok(Self {
            edition,
            ingress,
            rejects,
            repairs,
            repertoire,
            limits,
            field,
            builder,
            resolved: Some(resolved),
            policy_digest,
        })
    }

    /// Parse and resolve a schema-1 JSON policy document into a [`Profile`].
    pub fn from_policy_doc(bytes: &[u8]) -> Result<Self, PolicyDocumentError> {
        Self::from_policy_doc_with_limits(bytes, ParseLimits::default())
    }

    /// Parse and resolve a schema-1 JSON policy document with explicit [`ParseLimits`].
    pub fn from_policy_doc_with_limits(
        bytes: &[u8],
        limits: ParseLimits,
    ) -> Result<Self, PolicyDocumentError> {
        let resolved = ResolvedPolicy::from_json_with_limits(bytes, limits)?;
        Self::from_resolved_policy(resolved).map_err(|err| match err {
            BuildError::FeatureDisabled { feature, id } => {
                PolicyDocumentError::FeatureDisabled { feature, id }
            }
            _ => PolicyDocumentError::IncompatiblePolicy,
        })
    }

    /// Return the resolved policy representation for this profile.
    pub fn resolved_policy(&self) -> Result<ResolvedPolicy, BuildError> {
        if let Some(resolved) = &self.resolved {
            resolved.limits().validate()?;
            return Ok(resolved.clone());
        }
        if self.repairs.has(Rule::Emoji) {
            return Err(BuildError::NoRepair(Rule::Emoji));
        }
        Err(BuildError::IncompatiblePolicy)
    }

    /// Unicode, Emoji, and CLDR edition bound to this profile.
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// Domain-separated SHA-256 hex digest of this profile's edition manifest.
    pub const fn edition_digest(&self) -> &'static str {
        self.edition.digest()
    }

    /// Serialize this profile's effective canonical schema-1 JSON policy document.
    pub fn effective_policy(&self) -> Result<String, BuildError> {
        self.resolved_policy()
            .map(|resolved| resolved.to_canonical_json())
    }

    /// Compute the domain-separated policy digest of this profile's effective policy.
    pub fn policy_digest(&self) -> Result<[u8; 32], BuildError> {
        self.resolved_policy()
            .map(|resolved| resolved.policy_digest())
    }

    /// Compute the domain-separated policy digest as 64 lowercase hexadecimal characters.
    pub fn policy_digest_hex(&self) -> Result<String, BuildError> {
        self.resolved_policy()
            .map(|resolved| resolved.policy_digest_hex())
    }

    /// Add a length cap while keeping the profile ID. The lowest cap for each unit applies.
    #[allow(clippy::indexing_slicing)] // Unit selects fixed array slots.
    pub fn limit(mut self, unit: Unit, max: usize) -> Self {
        let max_u64 = u64::try_from(max).unwrap_or(u64::MAX);
        let limit = &mut self.limits.get_mut(unit).max;
        if limit.is_none_or(|current| max_u64 < current) {
            *limit = Some(max_u64);
            self.builder.default_limits[unit as usize] = *limit;
            if let Some(resolved) = &mut self.resolved {
                resolved.limits_mut().get_mut(unit).max = *limit;
                self.policy_digest = resolved
                    .limits()
                    .validate()
                    .is_ok()
                    .then(|| resolved.policy_digest());
            }
        }
        self
    }

    /// Extend this profile with rules or limits, inheriting its effective parameters as defaults.
    pub fn into_builder(self) -> ProfileBuilder {
        self.builder
    }

    pub fn rules(&self) -> impl Iterator<Item = (Rule, Action)> {
        Rule::ALL.into_iter().filter_map(|rule| {
            if self.repairs.has(rule) {
                Some((rule, Action::Repair))
            } else {
                self.rejects.has(rule).then_some((rule, Action::Reject))
            }
        })
    }

    pub fn repertoire(&self) -> &Repertoire {
        &self.repertoire
    }

    pub fn packs(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.repertoire
            .pack_set()
            .into_iter()
            .flat_map(|packs| packs.iter().map(|pack| pack.as_str()))
    }

    pub const fn field_id(&self) -> Option<FieldId> {
        self.field
    }

    pub fn apply<'a>(
        &self,
        input: impl Into<ProfileInput<'a>>,
        budget: Budget,
    ) -> Result<ProfileResult<'a>, Error> {
        self.apply_with_output_counts(input.into(), budget, true)
    }

    /// Apply the profile and leave work for the caller to copy passing output.
    /// Counts needed for the verdict still run. Report-only recounts are skipped on a pass.
    pub fn apply_for_output<'a>(
        &self,
        input: impl Into<ProfileInput<'a>>,
        budget: Budget,
    ) -> Result<ProfileResult<'a>, Error> {
        self.apply_with_output_counts(input.into(), budget, false)
    }

    fn apply_with_output_counts<'a>(
        &self,
        input: ProfileInput<'a>,
        budget: Budget,
        count_passing_output: bool,
    ) -> Result<ProfileResult<'a>, Error> {
        let mut output = String::new();
        let (mut result, candidate) = self.run(
            input,
            &mut output,
            budget,
            &mut Work::new(budget.work()),
            count_passing_output,
        )?;
        result.set_candidate(candidate.take_side(&mut output));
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
        let (mut result, candidate) = self.run(
            input.into(),
            output,
            budget,
            &mut Work::new(budget.work()),
            true,
        )?;
        result.set_candidate(candidate.text(output).map(Cow::Borrowed));
        Ok(result)
    }

    /// Apply a single-field core policy with strict ingress decoding and mandatory coalesced
    /// repair ledger and correspondence map construction.
    pub fn evaluate_with_ledger<'a>(
        &self,
        input: impl Into<Input<'a>>,
        budget: Budget,
    ) -> Result<ProvenanceOutcome<'a>, Error> {
        const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
        const DECODED_SOURCE: SourceId = SourceId::new(2);
        const OUTPUT_SOURCE: SourceId = SourceId::new(3);

        if self.repairs.has(Rule::Emoji) {
            return Err(Error::Internal);
        }
        self.resolved_policy().map_err(|_| Error::Internal)?;

        let mut work = Work::new(budget.work());
        let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
        let output_limit = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
        let decoded_ingress = match decode_ingress_with_accounting(
            input.into(),
            self.ingress,
            ORIGINAL_SOURCE,
            DECODED_SOURCE,
            input_limit,
            output_limit,
            &mut work,
        ) {
            IngressDecode::Decoded(decoded) => decoded,
            IngressDecode::InvalidEncoding(failure) => {
                return Ok(ProvenanceOutcome::InvalidEncoding(failure));
            }
            IngressDecode::Incomplete(resource) => {
                return Ok(ProvenanceOutcome::Incomplete(resource));
            }
        };

        let (decoded, ingress_map, consumed_signature) = decoded_ingress.into_parts();
        let output_info = SourceInfo::new(
            OUTPUT_SOURCE,
            SourceEncoding::Utf8,
            OffsetUnit::Bytes,
            SourceStage::Output,
        );
        let edit_map = EditMap::with_ingress(ingress_map, output_info).ok_or(Error::Internal)?;
        let mut collector = ProvenanceCollector {
            edit_map,
            coalesced_replacements: Vec::new(),
            coalesced_replacements_cap: 0,
            ledger: None,
        };

        let mut output_buf = String::new();
        let mut output_cap = 0usize;
        let mut temporary_buf = String::new();
        let mut temporary_cap = 0usize;
        let borrowed_source = match &decoded {
            Cow::Borrowed(text) => Some(*text),
            Cow::Owned(_) => None,
        };
        let (mut result, candidate) = {
            let decoded_str: &str = decoded.as_ref();
            let (result, candidate) = self.run_inner_tracked(
                ProfileInput::from(decoded_str),
                &mut output_buf,
                &mut output_cap,
                &mut temporary_buf,
                &mut temporary_cap,
                budget,
                &mut work,
                true,
                decoded_str.len(),
                Some(&mut collector),
            )?;
            let owned_candidate =
                take_candidate_owned(candidate, &mut output_buf, borrowed_source, &mut work)?;
            let materialized = ProfileResult {
                verdict: result.verdict,
                refusal_source: result.refusal_source,
                repair_conflict_sources: result.repair_conflict_sources,
                output: None,
                refused_candidate: None,
                counts: result.counts,
                scan: result.scan,
                repairs: result.repairs,
                exceeded_limits: result.exceeded_limits,
                unicode_version: result.unicode_version,
                boundaries: result.boundaries,
                unavailable_limit_count: result.unavailable_limit_count,
                findings_complete: result.findings_complete,
                work_remaining: result.work_remaining,
                edition: result.edition,
                field_id: result.field_id,
                policy_digest: result.policy_digest,
                deciding_limit: result.deciding_limit,
                consumed_signature: consumed_signature.as_ref().and_then(Span::as_usize_range),
            };
            (materialized, owned_candidate)
        };

        match result.verdict {
            Verdict::Pass => {
                let output = candidate.ok_or(Error::Internal)?;
                let ledger = collector.ledger.take().ok_or(Error::Internal)?;
                Ok(ProvenanceOutcome::Pass {
                    decoded,
                    output,
                    ledger,
                    edit_map: collector.edit_map,
                    consumed_signature,
                    result,
                })
            }
            Verdict::Refuse(_) => {
                result.set_candidate(candidate);
                Ok(ProvenanceOutcome::Refuse {
                    decoded,
                    consumed_signature,
                    result,
                })
            }
            Verdict::Incomplete(resource) => Ok(ProvenanceOutcome::Incomplete(resource)),
            Verdict::InvalidUtf8 => Err(Error::Internal),
        }
    }

    fn run<'a>(
        &self,
        input: ProfileInput<'a>,
        output: &mut String,
        budget: Budget,
        work: &mut Work<'_>,
        count_passing_output: bool,
    ) -> Result<(ProfileResult<'a>, Candidate<'a>), Error> {
        let mut output_cap = output.capacity();
        let mut temporary = String::new();
        let mut temporary_cap = 0usize;
        let input_limit = usize::try_from(budget.input_bytes()).unwrap_or(usize::MAX);
        self.run_inner_tracked(
            input,
            output,
            &mut output_cap,
            &mut temporary,
            &mut temporary_cap,
            budget,
            work,
            count_passing_output,
            input_limit,
            None,
        )
    }

    pub(crate) fn is_core_policy(&self) -> bool {
        !self.repairs.has(Rule::Emoji)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_inner_tracked<'a>(
        &self,
        input: ProfileInput<'a>,
        output: &mut String,
        output_cap: &mut usize,
        temporary: &mut String,
        temporary_cap: &mut usize,
        budget: Budget,
        work: &mut Work<'_>,
        count_passing_output: bool,
        input_limit: usize,
        mut provenance: Option<&mut ProvenanceCollector>,
    ) -> Result<(ProfileResult<'a>, Candidate<'a>), Error> {
        let output_limit = usize::try_from(budget.output_bytes()).unwrap_or(usize::MAX);
        let whitespace_rules = Rules::from(&[
            Rule::Cr,
            Rule::LineBreaks,
            Rule::SpaceVariants,
            Rule::LineEndWhitespace,
            Rule::OuterWhitespace,
            Rule::RepeatedSpaces,
        ]);
        let mut findings = scan::Findings::new(
            budget.findings(),
            self.rejects
                .union(self.repairs)
                .intersects(whitespace_rules),
        );
        let mut meter = Meter::new(self.limits, self.edition);
        let mut consumed_signature: Option<Range<usize>> = None;
        let source = (|| {
            let mut body = input.text;
            let mut limit = input_limit;
            if self.ingress.bom == BomMode::StripEncodedSignature
                && input.is_raw_bytes
                && body.starts_with(&[0xEF, 0xBB, 0xBF])
            {
                crate::require(3, limit, Resource::InputBytes)?;
                work.read(3)?;
                consumed_signature = Some(0..3);
                body = body.get(3..).ok_or(Error::Internal)?;
                limit -= 3;
            }
            scan::source(
                body,
                limit,
                work,
                &mut findings,
                &mut meter,
                Some(Rules::default()),
            )
        })();
        let (source, original) = match source {
            Ok(source) => source,
            Err(Error::Exhausted(resource)) => (
                Scan {
                    scanned: 0..0,
                    utf8: Utf8::Undecided,
                    completeness: Completeness::Incomplete(resource),
                    counts: None,
                    findings: Vec::new(),
                    omitted_findings: 0,
                },
                None,
            ),
            Err(error) => return Err(error),
        };
        let mut result = ProfileResult {
            verdict: Verdict::Pass,
            refusal_source: None,
            repair_conflict_sources: Vec::new(),
            output: None,
            refused_candidate: None,
            counts: None,
            scan: source,
            repairs: Vec::new(),
            exceeded_limits: Vec::new(),
            unicode_version: self.edition.unicode_version(),
            boundaries: [Boundary::Fits; Unit::ALL.len()],
            unavailable_limit_count: None,
            findings_complete: false,
            work_remaining: 0,
            edition: self.edition,
            field_id: self.field,
            policy_digest: self.policy_digest,
            deciding_limit: None,
            consumed_signature: consumed_signature.clone(),
        };
        let mut saved_candidate = Candidate::None;
        let evaluated = match result.scan.completeness {
            Completeness::Incomplete(limit) => Err(Error::Exhausted(limit)),
            Completeness::Complete => match original {
                Some(text) => self.evaluate_single_field(
                    text,
                    output,
                    output_cap,
                    temporary,
                    temporary_cap,
                    &mut meter,
                    &mut findings,
                    &mut result,
                    work,
                    output_limit,
                    provenance.as_deref_mut(),
                    &mut saved_candidate,
                ),
                None if work.decision.is_some() => Ok(Candidate::None),
                None => Err(Error::Internal),
            },
        };
        result.findings_complete |= evaluated.is_ok();
        let candidate = match evaluated {
            Ok(candidate) => {
                if work.decision.is_none()
                    && let Some(collector) = provenance
                {
                    match build_repair_ledger(collector, work) {
                        Ok(ledger) => {
                            collector.ledger = Some(ledger);
                            work.decide(Verdict::Pass);
                            candidate
                        }
                        Err(Error::Exhausted(limit)) => {
                            work.decision = Some(Verdict::Incomplete(limit));
                            Candidate::None
                        }
                        Err(error) => return Err(error),
                    }
                } else {
                    work.decide(Verdict::Pass);
                    candidate
                }
            }
            Err(Error::Exhausted(limit)) => {
                if work.decision.is_none() {
                    work.decision = Some(Verdict::Incomplete(limit));
                    Candidate::None
                } else {
                    if let Some((length, max)) = work.exceeded
                        && result
                            .exceeded_limits
                            .iter()
                            .all(|entry| entry.length != length)
                    {
                        result.unavailable_limit_count = Some((length, max));
                    }
                    saved_candidate
                }
            }
            Err(error) => return Err(error),
        };
        result.verdict = work.decision.take().ok_or(Error::Internal)?;
        result.deciding_limit = work.exceeded;
        result.refusal_source = work.refusal_source.take();
        result.repair_conflict_sources = work.take_repair_conflict_sources();
        let candidate = if result.scan.completeness != Completeness::Complete
            || result.scan.utf8 == Utf8::Invalid
        {
            Candidate::None
        } else if matches!(result.verdict, Verdict::Refuse(_)) {
            if candidate
                .text(output)
                .is_some_and(|text| text.len() <= output_limit)
            {
                candidate
            } else {
                Candidate::None
            }
        } else {
            candidate
        };
        let needs_refusal_recount = !work.stop_on_deciding
            || matches!(
                result.verdict,
                Verdict::Refuse(Refusal::Limits | Refusal::MinLimitNotMet { .. })
            );
        if (count_passing_output || (result.verdict != Verdict::Pass && needs_refusal_recount))
            && result.counts.is_none()
            && matches!(candidate, Candidate::Changed)
        {
            if !meter.recount_pending {
                // A rule refusal can expose an edited candidate before length checks.
                meter = Meter::for_edition(self.edition);
            }
            match meter.run(output, work) {
                Ok(()) => meter.report(&mut result)?,
                Err(Error::Exhausted(Resource::Work)) => {}
                Err(error) => return Err(error),
            }
        }
        if !work.stop_on_deciding || !result.exceeded_limits.is_empty() {
            result.finish_boundaries(candidate.text(output), work)?;
        }
        findings.finish(&mut result.scan);
        if let Some(sig) = &consumed_signature {
            let shift = sig.end;
            result.scan.scanned = 0..(shift + result.scan.scanned.end);
            for finding in &mut result.scan.findings {
                if finding.text == SourceText::Input {
                    finding.source.start += shift;
                    finding.source.end += shift;
                }
            }
            for repair in &mut result.repairs {
                if repair.text == SourceText::Input {
                    repair.source.start += shift;
                    repair.source.end += shift;
                }
            }
            let refusal_is_input = match &result.verdict {
                Verdict::InvalidUtf8 => true,
                Verdict::Refuse(refusal) => matches!(
                    refusal,
                    Refusal::Rule {
                        text: SourceText::Input,
                        ..
                    }
                ),
                _ => false,
            };
            if refusal_is_input
                && !work.refusal_source_is_raw
                && let Some(span) = &mut result.refusal_source
            {
                span.start += shift;
                span.end += shift;
            }
            if matches!(
                result.verdict,
                Verdict::Refuse(Refusal::RepairConflict {
                    text: SourceText::Input,
                    ..
                })
            ) {
                for span in &mut result.repair_conflict_sources {
                    span.start += shift;
                    span.end += shift;
                }
            }
        }
        result.work_remaining = usize::try_from(work.remaining).unwrap_or(usize::MAX);
        Ok((result, candidate))
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_single_field<'a>(
        &self,
        text: &'a str,
        output: &mut String,
        output_cap: &mut usize,
        temporary: &mut String,
        temporary_cap: &mut usize,
        meter: &mut Meter,
        findings: &mut scan::Findings,
        result: &mut ProfileResult<'a>,
        work: &mut Work<'_>,
        limit: usize,
        provenance: Option<&mut ProvenanceCollector>,
        saved_candidate: &mut Candidate<'a>,
    ) -> Result<Candidate<'a>, Error> {
        let (candidate, _, _) = self.prepare_text(
            SourceText::Input,
            text,
            output,
            output_cap,
            temporary,
            temporary_cap,
            findings,
            result,
            work,
            limit,
            provenance,
        )?;
        *saved_candidate = candidate;
        result.findings_complete = true;
        if work.decision.is_some() {
            return Ok(candidate);
        }
        let cand_text = candidate.text(output).ok_or(Error::Internal)?;
        if matches!(candidate, Candidate::Changed) {
            meter.start_recount(cand_text.len(), result)?;
            meter.decide_byte_limit(work, cand_text.len());
            if meter.needs_counts() {
                meter.run_checked(cand_text, cand_text.len(), work, true)?;
                meter.report(result)?;
            }
        } else {
            meter.report(result)?;
        }
        meter.decide_limit(work, cand_text.len());
        if work.decision.is_none() {
            crate::require(cand_text.len(), limit, Resource::OutputBytes)?;
            Ok(candidate)
        } else {
            Ok(candidate)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_text<'a>(
        &self,
        source: SourceText,
        original: &'a str,
        output: &mut String,
        output_cap: &mut usize,
        temporary: &mut String,
        temporary_cap: &mut usize,
        findings: &mut scan::Findings,
        result: &mut ProfileResult<'_>,
        work: &mut Work<'_>,
        limit: usize,
        provenance: Option<&mut ProvenanceCollector>,
    ) -> Result<(Candidate<'a>, RepairMaps, bool), Error> {
        findings.text = source;
        let checked = self.repair_text(
            original,
            output,
            output_cap,
            temporary,
            temporary_cap,
            findings,
            &mut result.repairs,
            work,
            limit,
            provenance,
        );
        findings.text = SourceText::Input;
        checked
    }

    #[allow(clippy::too_many_arguments)]
    fn repair_text<'a>(
        &self,
        original: &'a str,
        output: &mut String,
        output_cap: &mut usize,
        temporary: &mut String,
        temporary_cap: &mut usize,
        findings: &mut scan::Findings,
        repairs: &mut Vec<Repair>,
        work: &mut Work<'_>,
        limit: usize,
        mut provenance: Option<&mut ProvenanceCollector>,
    ) -> Result<(Candidate<'a>, RepairMaps, bool), Error> {
        let mut maps: RepairMaps = Default::default();
        temporary.clear();
        let mut candidate = original;
        for (index, rule) in REPAIR_ORDER.into_iter().enumerate() {
            if rule == Rule::NonNfc {
                let pass_idx = provenance
                    .as_deref()
                    .map_or(0, |c| c.edit_map.passes().len());
                let matched = check_candidate(
                    self.edition,
                    self.rejects,
                    self.repairs,
                    self.repertoire.pack_set(),
                    candidate,
                    &maps,
                    findings,
                    true,
                    DecidingStage::Candidate,
                    pass_idx,
                    work,
                )?;
                if matched {
                    let body = if self.repairs.has(rule) {
                        Candidate::None
                    } else {
                        finish_repair(
                            original,
                            output,
                            output_cap,
                            &maps,
                            temporary,
                            temporary_cap,
                        )
                    };
                    return Ok((body, maps, true));
                }
            }
            if !self.repairs.has(rule) {
                continue;
            }

            // Alternate buffers so the caller's buffer holds the last edit.
            let Some(changes) = apply_repair(
                self.edition,
                rule,
                candidate,
                output,
                output_cap,
                limit,
                work,
                &maps,
                repairs,
                findings.text,
            )?
            else {
                return Ok((Candidate::None, Default::default(), false));
            };
            if !changes.is_empty() {
                if let Some(collector) = provenance.as_deref_mut() {
                    record_pass_provenance(collector, rule, candidate, output, &changes, work)?;
                }
                std::mem::swap(output, temporary);
                std::mem::swap(output_cap, temporary_cap);
                candidate = temporary.as_str();
                *maps.get_mut(index).ok_or(Error::Internal)? = changes;
            }
        }
        let mut selected = if maps.last().is_some_and(|map| !map.is_empty()) {
            self.rejects
        } else {
            Rules::default()
        };
        // NFC guarantees its own result, and later stages cannot add a CR.
        for rule in self
            .repairs
            .iter()
            .filter(|rule| !matches!(rule, Rule::Cr | Rule::NonNfc))
        {
            selected.set(rule);
        }
        let output_pass_idx = provenance
            .as_deref()
            .map_or(0, |c| c.edit_map.passes().len());
        check_candidate(
            self.edition,
            selected,
            self.repairs,
            self.repertoire.pack_set(),
            candidate,
            &maps,
            findings,
            false,
            DecidingStage::Output,
            output_pass_idx,
            work,
        )?;
        let body = finish_repair(
            original,
            output,
            output_cap,
            &maps,
            temporary,
            temporary_cap,
        );
        Ok((
            body,
            maps,
            !self.rejects.is_empty() || !self.repairs.is_empty(),
        ))
    }
}

type RepairMaps = [Vec<rewrite::Change>; REPAIR_ORDER.len()];

/// Outcome of single-field evaluation with strict ingress, repair ledger, and edit map.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ProvenanceOutcome<'a> {
    Pass {
        decoded: Cow<'a, str>,
        output: Cow<'a, str>,
        ledger: RepairLedger,
        edit_map: EditMap,
        consumed_signature: Option<Span>,
        result: ProfileResult<'a>,
    },
    InvalidEncoding(EncodingFailure),
    Refuse {
        decoded: Cow<'a, str>,
        consumed_signature: Option<Span>,
        result: ProfileResult<'a>,
    },
    Incomplete(Resource),
}

pub(crate) struct ProvenanceCollector {
    pub(crate) edit_map: EditMap,
    pub(crate) coalesced_replacements: Vec<Vec<String>>,
    pub(crate) coalesced_replacements_cap: usize,
    pub(crate) ledger: Option<RepairLedger>,
}

fn record_pass_provenance(
    collector: &mut ProvenanceCollector,
    rule: Rule,
    pass_input: &str,
    pass_output: &str,
    changes: &[rewrite::Change],
    work: &mut Work<'_>,
) -> Result<(), Error> {
    let rule_id = rule
        .as_rule_id()
        .filter(|id| id.repair_impact().is_some())
        .ok_or(Error::Internal)?;
    let (pass, replacements) =
        rewrite::build_pass_provenance(rule_id, pass_input, pass_output, changes, work)?;
    if !collector
        .edit_map
        .try_push_pass_tracked(pass, work.mandatory_storage.as_deref_mut())
        .map_err(|sf| work.map_storage_fail(sf))?
    {
        return Err(Error::Internal);
    }
    work.push_tracked(
        &mut collector.coalesced_replacements,
        &mut collector.coalesced_replacements_cap,
        replacements,
    )
}

pub(crate) fn build_repair_ledger(
    collector: &ProvenanceCollector,
    work: &mut Work<'_>,
) -> Result<RepairLedger, Error> {
    let coalesced = {
        let (mut meter, storage) = work.split_meter_and_storage();
        collector
            .edit_map
            .compute_surviving_spans_tracked(&mut meter, storage)
            .map_err(|err| match err {
                SpanComputeError::Meter(error) => error,
                SpanComputeError::AllocationFailed => {
                    work.map_storage_fail(crate::execution::StorageFail::AllocationFailed)
                }
                SpanComputeError::WorkingStorage => {
                    work.map_storage_fail(crate::execution::StorageFail::WorkingStorage)
                }
            })?
    };
    let total_replacements: usize = collector.coalesced_replacements.iter().map(Vec::len).sum();
    if coalesced.len() != total_replacements {
        return Err(Error::Internal);
    }

    let mut records = Vec::new();
    let mut records_cap = 0usize;
    work.reserve_tracked_vec(&mut records, &mut records_cap, coalesced.len(), false)?;

    let mut repl_iter = collector.coalesced_replacements.iter().flatten();
    for rec in coalesced {
        work.charge(1)?;
        let repl = repl_iter.next().ok_or(Error::Internal)?;
        let start = usize::try_from(rec.pass_input().start).map_err(|_| Error::Internal)?;
        let end = usize::try_from(rec.pass_input().end).map_err(|_| Error::Internal)?;
        let mut owned = String::new();
        let mut owned_cap = 0usize;
        work.push_str_tracked(&mut owned, &mut owned_cap, repl)?;
        let record = RepairRecord::new(
            rec.rule(),
            start..end,
            owned,
            rec.attribution().clone(),
            rec.surviving(),
        )
        .ok_or(Error::Internal)?;
        records.push(record);
    }

    Ok(RepairLedger::from_records(records))
}

pub(crate) fn take_candidate_owned<'a>(
    candidate: Candidate<'_>,
    buffer: &mut String,
    borrowed_source: Option<&'a str>,
    work: &mut Work<'_>,
) -> Result<Option<Cow<'a, str>>, Error> {
    Ok(match candidate {
        Candidate::None => None,
        Candidate::Unchanged(text) => match borrowed_source {
            Some(src) => Some(Cow::Borrowed(src)),
            None => {
                let mut owned = String::new();
                let mut owned_cap = 0usize;
                work.push_str_tracked(&mut owned, &mut owned_cap, text)?;
                Some(Cow::Owned(owned))
            }
        },
        Candidate::Changed => Some(Cow::Owned(std::mem::take(buffer))),
    })
}

fn finish_repair<'a>(
    original: &'a str,
    output: &mut String,
    output_cap: &mut usize,
    maps: &RepairMaps,
    temporary: &mut String,
    temporary_cap: &mut usize,
) -> Candidate<'a> {
    if maps.iter().all(Vec::is_empty) {
        Candidate::Unchanged(original)
    } else {
        std::mem::swap(output, temporary);
        std::mem::swap(output_cap, temporary_cap);
        Candidate::Changed
    }
}

#[allow(clippy::too_many_arguments)]
fn check_candidate(
    edition: Edition,
    selected: Rules,
    repairs: Rules,
    packs: Option<&PackSet>,
    candidate: &str,
    maps: &RepairMaps,
    findings: &mut scan::Findings,
    observe: bool,
    stage: DecidingStage,
    pass_index: usize,
    work: &mut Work<'_>,
) -> Result<bool, Error> {
    // Each matcher can continue collecting findings once its first match decides, unless
    // `work.stop_on_deciding` requests immediate short-circuit once deciding evidence is saved.
    let mut matched = false;
    for rule in selected.iter() {
        if work.stop_on_deciding && work.decision.is_some() {
            return Ok(true);
        }
        let mut deciding = false;
        let emit = |span: Option<Range<usize>>,
                    kind: Kind,
                    selected: Option<Rule>,
                    work: &mut Work<'_>| {
            let text = findings.text;
            let conflict = repairs.has(rule);
            if selected.is_some() && !matched {
                deciding = work.refuse(if conflict {
                    Refusal::RepairConflict {
                        rule,
                        cause: RepairConflictCause::StillMatches,
                        text,
                    }
                } else {
                    Refusal::Rule { rule, text, kind }
                });
                if deciding {
                    work.deciding_stage = Some(stage);
                    work.deciding_pass_index = Some(pass_index);
                }
            }
            matched |= selected.is_some();
            if let Some(span) = span.filter(|_| observe || selected.is_some()) {
                let source = rewrite::original_span(span.clone(), maps, work)?;
                let recorded_deciding = deciding;
                if deciding {
                    deciding = false;
                    work.deciding_pass_span = Some(span);
                    if conflict {
                        work.push_repair_conflict_source(source.clone())?;
                    } else {
                        work.refusal_source = Some(source.clone());
                    }
                }
                findings.add(source, kind, selected, work)?;
                if work.stop_on_deciding && recorded_deciding {
                    return Err(Error::Decided);
                }
            }
            Ok(())
        };
        let res = if rule == Rule::Repertoire {
            let mut emit = emit;
            let packs = packs.ok_or(Error::Internal)?;
            repertoire::matches(edition, packs, candidate, work, |span, kind, work| {
                emit(span, kind, Some(rule), work)
            })
        } else {
            scan::rules_for_edition(edition, candidate, true, Some(rule.into()), work, emit)
        };
        match res {
            Ok(()) => {}
            Err(Error::Decided) if work.stop_on_deciding => return Ok(true),
            Err(error) => return Err(error),
        }
    }
    Ok(matched)
}

#[allow(clippy::too_many_arguments)]
fn apply_repair(
    edition: Edition,
    rule: Rule,
    candidate: &str,
    buffer: &mut String,
    buffer_cap: &mut usize,
    limit: usize,
    work: &mut Work<'_>,
    maps: &[Vec<rewrite::Change>],
    repairs: &mut Vec<Repair>,
    text: SourceText,
) -> Result<Option<Vec<rewrite::Change>>, Error> {
    let deciding = work.decision.is_none();
    let changes = match rewrite::apply_for_edition(
        edition, rule, candidate, buffer, buffer_cap, limit, text, work,
    ) {
        Err(rewrite::Failure::Conflict(mut sources)) => {
            if deciding {
                let (vec, cap) = rewrite::original_sources(sources, maps, work)?;
                work.repair_conflict_sources = vec;
                work.repair_conflict_sources_cap = cap;
            } else {
                sources.release(work);
            }
            return Ok(None);
        }
        Err(rewrite::Failure::Error(error)) => return Err(error),
        Ok(changes) => changes,
    };
    if !work.stop_on_deciding {
        let mut iter = changes.iter();
        while let Some(change) = work.next_entry(&mut iter)? {
            let source = rewrite::original_span(change.edited.clone(), maps, work)?;
            work.push_repair(repairs, Repair { rule, text, source })?;
        }
    }
    Ok(Some(changes))
}

fn ordinary_cutoff(
    edition: Edition,
    output: &str,
    limit: &LimitExceeded,
    _work: &mut Work<'_>,
) -> Result<Option<usize>, Error> {
    let cap = limit.last_boundary;
    if cap == 0 {
        return Ok(None);
    }
    let Length::Unit(unit) = limit.length;
    let prefix = output.get(..cap).ok_or(Error::Internal)?;
    #[cfg(debug_assertions)]
    if unit == Unit::Graphemes
        && let Some(next_scalar) = output.get(cap..).and_then(|tail| tail.chars().next())
    {
        let mut boundaries = edition.grapheme_boundaries();
        for scalar in prefix.chars() {
            let _ = boundaries.starts_cluster(scalar);
        }
        debug_assert!(boundaries.starts_cluster(next_scalar));
    }
    let _ = (edition, unit, prefix);
    Ok(Some(cap))
}

#[derive(Clone, Copy)]
pub(crate) enum Candidate<'a> {
    None,
    Unchanged(&'a str),
    Changed,
}

impl<'a> Candidate<'a> {
    pub(crate) fn take_side(self, scratch: &mut String) -> Option<Cow<'a, str>> {
        match self {
            Self::None => None,
            Self::Unchanged(text) => Some(Cow::Borrowed(text)),
            Self::Changed => Some(Cow::Owned(std::mem::take(scratch))),
        }
    }

    pub(crate) fn text<'b>(&self, output: &'b str) -> Option<&'b str>
    where
        'a: 'b,
    {
        match self {
            Self::None => None,
            Self::Unchanged(text) => Some(text),
            Self::Changed => Some(output),
        }
    }
}

pub(super) struct Meter {
    pub(super) counts: Counts,
    pub(crate) edition: Edition,
    boundaries: grapheme::Boundaries,
    max_limits: [Option<u64>; 4],
    min_limits: [Option<u64>; 4],
    caps: [usize; 4],
    recount_pending: bool,
}

#[cfg(feature = "edition-u18")]
impl Default for Meter {
    fn default() -> Self {
        Self::for_edition(Edition::LATEST)
    }
}

#[allow(clippy::indexing_slicing)] // Unit selects fixed array slots.
impl Meter {
    pub(crate) fn for_edition(edition: Edition) -> Self {
        Self::new(Limits::empty(), edition)
    }

    fn new(limits: Limits, edition: Edition) -> Self {
        let mut max_limits = [None; 4];
        let mut min_limits = [None; 4];
        for unit in Unit::ALL {
            let bounds = limits.get(unit);
            max_limits[unit as usize] = bounds.max;
            min_limits[unit as usize] = bounds.min;
        }
        Self {
            counts: Counts {
                unicode_version: edition.unicode_version(),
                ..Counts::default()
            },
            edition,
            boundaries: grapheme::Boundaries::for_edition(edition),
            max_limits,
            min_limits,
            caps: [0; 4],
            recount_pending: false,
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
        if self.max_limits[unit as usize]
            .is_some_and(|max| u64::try_from(unit.count(self.counts)).unwrap_or(u64::MAX) <= max)
        {
            self.caps[unit as usize] = end;
        }
    }

    pub(super) fn reset_boundary(&mut self) {
        self.boundaries = grapheme::Boundaries::for_edition(self.edition);
    }

    pub(super) fn run(&mut self, text: &str, work: &mut Work<'_>) -> Result<(), Error> {
        self.run_checked(text, text.len(), work, false)
    }

    fn needs_counts(&self) -> bool {
        Unit::ALL.into_iter().enumerate().any(|(i, unit)| {
            unit != Unit::Bytes
                && (self.max_limits[i].is_some() || self.min_limits[i].is_some_and(|min| min > 0))
        })
    }

    fn start_recount(&mut self, bytes: usize, result: &mut ProfileResult<'_>) -> Result<(), Error> {
        self.counts = Counts {
            unicode_version: self.edition.unicode_version(),
            ..Counts::default()
        };
        self.boundaries = grapheme::Boundaries::for_edition(self.edition);
        self.caps = [0; 4];
        self.recount_pending = true;
        if let Some(max) = self.byte_limit(bytes) {
            push(
                &mut result.exceeded_limits,
                LimitExceeded {
                    length: Length::Unit(Unit::Bytes),
                    max,
                    over_by: bytes - max,
                    last_boundary: 0,
                },
            )?;
        }
        Ok(())
    }

    fn byte_limit(&self, bytes: usize) -> Option<usize> {
        let bytes_u64 = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.max_limits[Unit::Bytes as usize]
            .filter(|&max| bytes_u64 > max)
            .and_then(|max| usize::try_from(max).ok())
    }

    fn decide_byte_limit(&self, work: &mut Work<'_>, bytes: usize) {
        if let Some(max) = self.byte_limit(bytes) {
            if work.decision.is_none() {
                work.partial_limit_actual = Some(bytes);
            }
            work.exceed(Length::Unit(Unit::Bytes), max);
        }
    }

    fn run_checked(
        &mut self,
        text: &str,
        total_bytes: usize,
        work: &mut Work<'_>,
        decide: bool,
    ) -> Result<(), Error> {
        let base = self.counts.bytes;
        let mut chars = text.char_indices();
        while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
            self.scalar(base + offset, scalar);
            if decide && work.decision.is_none() {
                self.decide_max_limits(work, total_bytes, false);
            }
        }
        Ok(())
    }

    fn decide_max_limits(&self, work: &mut Work<'_>, total_bytes: usize, finished: bool) {
        let remaining_bytes = total_bytes.saturating_sub(self.counts.bytes);
        for (unit, max) in Unit::ALL.into_iter().zip(self.max_limits) {
            let Some(max) = max else {
                continue;
            };
            let actual = if unit == Unit::Bytes {
                total_bytes
            } else {
                unit.count(self.counts)
            };
            let actual_u64 = u64::try_from(actual).unwrap_or(u64::MAX);
            if actual_u64 > max {
                if let Ok(max_usize) = usize::try_from(max) {
                    if work.decision.is_none() {
                        work.partial_limit_actual = Some(actual);
                    }
                    work.exceed(Length::Unit(unit), max_usize);
                }
                break;
            }
            // Do not decide a lower-priority unit early while a higher-priority unit can still exceed.
            if !finished && unit != Unit::Bytes {
                let upper_bound =
                    actual_u64.saturating_add(u64::try_from(remaining_bytes).unwrap_or(u64::MAX));
                if upper_bound > max {
                    break;
                }
            }
        }
    }

    fn decide_min_limits(&self, work: &mut Work<'_>, total_bytes: usize) {
        for (unit, min) in Unit::ALL.into_iter().zip(self.min_limits) {
            let Some(min) = min else {
                continue;
            };
            let actual = if unit == Unit::Bytes {
                total_bytes
            } else {
                unit.count(self.counts)
            };
            if u64::try_from(actual).unwrap_or(u64::MAX) < min {
                work.refuse(Refusal::MinLimitNotMet { unit, min, actual });
                break;
            }
        }
    }

    fn decide_limit(&self, work: &mut Work<'_>, total_bytes: usize) {
        self.decide_max_limits(work, total_bytes, true);
        if work.decision.is_none() {
            self.decide_min_limits(work, total_bytes);
        }
    }

    fn report(&mut self, result: &mut ProfileResult<'_>) -> Result<(), Error> {
        for ((unit, max), cap) in Unit::ALL.into_iter().zip(self.max_limits).zip(self.caps) {
            let actual = unit.count(self.counts);
            if let Some(max) = max.filter(|&max| u64::try_from(actual).unwrap_or(u64::MAX) > max) {
                let max_usize = usize::try_from(max).unwrap_or(usize::MAX);
                let length = Length::Unit(unit);
                if unit == Unit::Bytes && self.recount_pending {
                    result
                        .exceeded_limits
                        .first_mut()
                        .ok_or(Error::Internal)?
                        .last_boundary = cap;
                } else {
                    push(
                        &mut result.exceeded_limits,
                        LimitExceeded {
                            length,
                            max: max_usize,
                            over_by: actual - max_usize,
                            last_boundary: cap,
                        },
                    )?;
                }
            }
        }
        result.counts = Some(self.counts);
        self.recount_pending = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

    use super::*;
    #[cfg(all(
        feature = "edition-u18",
        any(
            all(feature = "emoji-data", feature = "pack-latin"),
            all(
                feature = "pack-latin",
                feature = "pack-greek",
                feature = "pack-cyrillic",
                feature = "pack-cjk"
            )
        )
    ))]
    use unicode_normalization::UnicodeNormalization;

    #[cfg(all(
        feature = "edition-u18",
        any(
            feature = "emoji-data",
            all(
                feature = "pack-latin",
                feature = "pack-greek",
                feature = "pack-cyrillic",
                feature = "pack-cjk"
            )
        )
    ))]
    const FULL: Budget = Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_findings(100)
        .with_output_bytes(4096);

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    fn matches(rule: Rule, text: &str) -> Vec<(Range<usize>, Kind)> {
        let mut matches = Vec::new();
        scan::rules(
            text,
            true,
            Some(rule.into()),
            &mut Work::new(u64::MAX),
            |span, kind, selected, _| {
                if let Some(span) = span.filter(|_| selected == Some(rule)) {
                    matches.push((span, kind));
                }
                Ok(())
            },
        )
        .unwrap();
        matches
    }

    #[cfg(all(
        feature = "edition-u18",
        any(
            feature = "emoji-data",
            all(
                feature = "pack-latin",
                feature = "pack-greek",
                feature = "pack-cyrillic",
                feature = "pack-cjk"
            )
        )
    ))]
    fn clusters(text: &str) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        Edition::U18_0_2026
            .grapheme_clusters(text, true, &mut Work::new(u64::MAX), |start, cluster, _| {
                ranges.push(start..start + cluster.len());
                Ok::<_, Error>(())
            })
            .unwrap();
        ranges
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    pub(super) fn repair_inputs() -> Vec<String> {
        let pieces = [
            "a",
            "é",
            "e\u{301}",
            "e\u{323}\u{302}",
            "\u{1FEF}",
            "\u{037E}",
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
            "\u{00AD}",
            "\u{200B}",
            "\u{2060}",
            "\u{FEFF}",
            "\u{00A0}",
            "\u{2000}",
            "\u{2001}",
            "\u{2002}",
            "\u{2003}",
            "\u{2004}",
            "\u{2005}",
            "\u{2006}",
            "\u{2007}",
            "\u{2008}",
            "\u{2009}",
            "\u{200A}",
            "\u{202F}",
            "\u{205F}",
            "\u{2010}",
            "\u{2011}",
            "\u{3000}",
            "  ",
            "\u{0600}",
            " \u{0301}",
            "\u{0301}",
        ];
        let mut inputs = vec![
            String::new(),
            "plain text".into(),
            "a😀b".into(),
            "a\n\u{0301}x".into(),
            "a\r\u{0301}x".into(),
            "a\u{0085}\u{0301}x".into(),
            "a\u{2028}\u{0301}x".into(),
            "a\u{2029}\u{0301}x".into(),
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
            "e\u{200B}\u{0301}".into(),
            " \u{0301}a".into(),
            "a \u{0301}\n".into(),
            "\u{0600} \u{0301}\n".into(),
            "a\u{0600} \u{0301}\nword \t\n".into(),
            "a\u{0600} ".into(),
            "\u{FEFF}\t hy\u{00AD}phenation: 10\u{00A0}000, 555\u{2011}0123 \n".into(),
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
        inputs
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    #[test]
    fn successful_repairs_edit_exactly_the_rule_matches() {
        let inputs = repair_inputs();
        for rule in Rule::ALL.iter().copied().filter(|rule| rule.repairable()) {
            let profile = Profile::builder().repair(rule).build().unwrap();
            let mut edited = false;
            for input in &inputs {
                let result = profile.apply(input.as_str(), FULL).unwrap();
                if matches!(
                    result.verdict,
                    Verdict::Refuse(Refusal::RepairConflict { .. })
                ) {
                    continue;
                }
                assert_eq!(result.verdict, Verdict::Pass, "{rule:?}, {input:?}");
                let expected: Vec<_> = matches(rule, input)
                    .into_iter()
                    .map(|(span, _)| span)
                    .collect();
                let actual: Vec<_> = result.repairs.into_iter().map(|edit| edit.source).collect();
                assert_eq!(actual, expected, "{rule:?}, {input:?}");
                edited |= !actual.is_empty();
            }
            assert!(edited, "{rule:?} had no successful edits in the corpus");
        }
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "pack-latin"
    ))]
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
                    0 if rule == Rule::Repertoire => {
                        builder.repertoire(Repertoire::packs(PackId::LATIN_V1.into()))
                    }
                    0 => builder.reject(rule),
                    1 | 2 if rule.repairable() => builder.repair(rule),
                    _ => builder,
                };
            }
            if next(3) == 0 {
                builder = builder.limit(Unit::ALL[next(Unit::ALL.len())], next(input.len() + 1));
            }
            let without = builder.clone().build().unwrap();
            let pre_nfc_res = without.apply(input.as_str(), FULL).unwrap();
            let pre_nfc = match &pre_nfc_res.verdict {
                Verdict::Pass => pre_nfc_res.output.as_deref(),
                Verdict::Refuse(Refusal::Limits | Refusal::MinLimitNotMet { .. }) => {
                    pre_nfc_res.refused_candidate.as_deref()
                }
                _ => None,
            };
            if pre_nfc.is_some_and(|text| !text.nfc().eq(text.chars())) {
                continue;
            }

            let with = builder.repair(Rule::NonNfc).build().unwrap();
            let budget = Budget::new()
                .with_input_bytes(if next(3) == 0 {
                    next(input.len() + 1) as u64
                } else {
                    FULL.input_bytes()
                })
                .with_work(if next(3) == 0 {
                    FULL.work()
                } else {
                    next(192) as u64
                })
                .with_findings(next(6))
                .with_output_bytes(if next(3) == 0 {
                    FULL.output_bytes()
                } else {
                    next(input.len() + 1) as u64
                });
            let mut baseline_work = Work::new(budget.work());
            let mut plain_output = String::new();
            let (plain, plain_candidate) = without
                .run(
                    input.as_str().into(),
                    &mut plain_output,
                    budget,
                    &mut baseline_work,
                    true,
                )
                .unwrap();
            let normalized = with.apply(input.as_str(), budget).unwrap();
            let mut verdict = normalized.verdict;
            let reaches_nfc = match plain.verdict {
                Verdict::Incomplete(Resource::OutputBytes) => pre_nfc == Some(input.as_str()),
                Verdict::Incomplete(_)
                | Verdict::InvalidUtf8
                | Verdict::Refuse(Refusal::Rule { .. } | Refusal::RepairConflict { .. }) => false,
                _ => pre_nfc.is_some(),
            };
            if reaches_nfc {
                let mut work = Work::new(FULL.work());
                Edition::U18_0_2026
                    .normalization_changes(pre_nfc.unwrap(), true, &mut work, |_, _| {
                        panic!("the generated input is already NFC")
                    })
                    .unwrap();
                let nfc_cost = FULL.work() - work.remaining;
                let minimum = budget.work() - baseline_work.remaining;
                let exact_work = minimum + nfc_cost;
                if verdict != plain.verdict && verdict == Verdict::Incomplete(Resource::Work) {
                    assert!(budget.work() < exact_work, "{input:?}, {budget:?}");
                    verdict = plain.verdict.clone();
                }
                let retry = budget.with_work(exact_work);
                assert_eq!(
                    with.apply(input.as_str(), retry).unwrap().verdict,
                    plain.verdict,
                    "{input:?}, {:?}, {retry:?}, baseline {minimum}, NFC cost {nfc_cost}",
                    without.rules().collect::<Vec<_>>()
                );
            }
            assert_eq!(
                verdict,
                plain.verdict,
                "{input:?}, {:?}, {budget:?}",
                without.rules().collect::<Vec<_>>()
            );
            for output in [
                plain_candidate.text(&plain_output),
                normalized.output.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                assert!(u64::try_from(output.len()).unwrap() <= budget.output_bytes());
            }
        }
    }

    #[cfg(feature = "edition-u18")]
    mod normalization_conformance;
    #[cfg(all(
        feature = "edition-u18",
        feature = "pack-latin",
        feature = "pack-greek",
        feature = "pack-cyrillic",
        feature = "pack-cjk"
    ))]
    mod repertoire;

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    #[test]
    fn a_repaired_rule_matching_the_final_candidate_refuses_even_without_retained_findings() {
        let rule = Rule::Emoji;
        let selected = Rules::from(rule);
        let mut findings = scan::Findings::new(0, false);
        let mut work = Work::new(100);
        assert!(
            check_candidate(
                Edition::U18_0_2026,
                selected,
                selected,
                None,
                "a😀",
                &Default::default(),
                &mut findings,
                false,
                DecidingStage::Output,
                0,
                &mut work
            )
            .unwrap()
        );
        assert_eq!(
            work.decision,
            Some(Verdict::Refuse(Refusal::RepairConflict {
                rule,
                cause: RepairConflictCause::StillMatches,
                text: SourceText::Input,
            }))
        );
        assert_eq!(
            work.repair_conflict_sources.as_slice(),
            std::slice::from_ref(&(1..5))
        );
    }

    #[cfg(feature = "edition-u18")]
    fn assert_repair_exhausts_work(reject: Rule, repair: Rule, input: &str, limit: u64) {
        let profile = Profile::builder()
            .reject(reject)
            .repair(repair)
            .build()
            .unwrap();
        let budget = Budget::new()
            .with_input_bytes(input.len() as u64)
            .with_work(limit)
            .with_findings(0)
            .with_output_bytes(input.len() as u64);
        let mut work = Work::new(budget.work());
        let (result, candidate) = profile
            .run(input.into(), &mut String::new(), budget, &mut work, true)
            .unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
        assert_eq!(result.scan.completeness, crate::Completeness::Complete);
        assert!(matches!(candidate, Candidate::None));
        assert_eq!(budget.work().checked_sub(work.remaining), Some(limit));
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    #[test]
    fn nfc_repair_runs_out_of_work_before_decoding() {
        assert_repair_exhausts_work(Rule::Invisibles, Rule::NonNfc, "é", 4);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn cr_repair_runs_out_of_work_before_consuming_lf() {
        assert_repair_exhausts_work(Rule::ControlsExceptTabLf, Rule::Cr, "\r\n", 3);
    }

    #[test]
    fn rules_storage_tracks_every_rule_without_u32_cap() {
        let mut all = Rules::default();
        assert!(all.is_empty());
        assert_eq!(all.0.len(), Rule::ALL.len());
        for &rule in &Rule::ALL {
            assert!(!all.has(rule));
            all.set(rule);
            assert!(all.has(rule));
        }
        assert!(!all.is_empty());
        assert_eq!(all.iter().collect::<Vec<_>>(), Rule::ALL);
    }
}
