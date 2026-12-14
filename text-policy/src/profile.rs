use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use bounded_unicode::Edition;

use crate::location::SpanComputeError;
use crate::policy::check_rule_feature_for_edition;
use crate::profile::repertoire::check_repertoire_features;
use crate::{
    Completeness, Counts, EditMap, Error, FieldId, FindingKind, IngressConfig, Limits, ParseLimits,
    PolicyDocumentError, RepairLedger, RepairRecord, ResolvedPolicy, Resource, Rule, RuleAction,
    RuleId, Scan, SourceText, UnknownId, Utf8, Work, grapheme, push, scan,
};

pub(crate) mod repertoire;
mod rewrite;

pub use repertoire::{PackId, PackSet, Repertoire};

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Length {
    Unit(Unit),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LimitExceeded {
    pub(crate) length: Length,
    pub(crate) max: usize,
    pub(crate) over_by: usize,
    pub(crate) last_boundary: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RepairConflictCause {
    StillMatches,
    SplitsGrapheme,
    ChangesGraphemeSegmentation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Refusal {
    Rule {
        rule: Rule,
        text: SourceText,
        kind: FindingKind,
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Verdict {
    Pass,
    Refuse(Refusal),
    InvalidUtf8,
    Incomplete(Resource),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProfileResult<'a> {
    pub(crate) verdict: Verdict,
    pub(crate) repair_conflict_sources: Vec<Range<usize>>,
    pub(crate) counts: Option<Counts>,
    pub(crate) scan: Scan,
    pub(crate) exceeded_limits: Vec<LimitExceeded>,
    boundaries: [Boundary; Unit::ALL.len()],
    unavailable_limit_count: Option<(Length, usize)>,
    edition: Edition,
    deciding_limit: Option<(Length, usize)>,
    _phantom: std::marker::PhantomData<&'a ()>,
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

impl ProfileResult<'_> {
    pub(crate) const fn deciding_limit(&self) -> Option<(Length, usize)> {
        self.deciding_limit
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

    pub(crate) fn unavailable_limit_count(&self) -> Option<(Length, usize)> {
        self.unavailable_limit_count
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
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct Rules([bool; Rule::ALL.len()]);

impl From<Rule> for Rules {
    fn from(rule: Rule) -> Self {
        let mut rules = Self::default();
        rules.set(rule);
        rules
    }
}

impl From<&[Rule]> for Rules {
    fn from(rules: &[Rule]) -> Self {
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

const REPAIR_ORDER: [Rule; 7] = [
    Rule::Cr,
    Rule::PasteDebris,
    Rule::SpaceVariants,
    Rule::HyphenVariants,
    Rule::LineEndWhitespace,
    Rule::OuterWhitespace,
    Rule::NonNfc,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum BuildError {
    ConflictingRuleAction(RuleId),
    NoRepair(RuleId),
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
            Self::ConflictingRuleAction(rule) => {
                write!(out, "{rule} has both reject and repair actions")
            }
            Self::NoRepair(rule) => write!(out, "{rule} has no repair"),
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
    resolved: ResolvedPolicy,
    policy_digest: [u8; 32],
}

impl Profile {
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
    pub fn from_resolved_policy(resolved: ResolvedPolicy) -> Result<Self, BuildError> {
        resolved.limits().validate()?;
        check_repertoire_features(resolved.repertoire())?;
        let edition = resolved.edition();
        for entry in resolved.rules() {
            check_rule_feature_for_edition(edition, entry.id)?;
        }
        let field = resolved.field_id();
        let mut rejects = Rules::default();
        let mut repairs = Rules::default();
        for entry in resolved.rules() {
            match entry.action {
                RuleAction::Reject => rejects.set(entry.id.as_rule()),
                RuleAction::Repair => repairs.set(entry.id.as_rule()),
            }
        }
        if !resolved.repertoire().is_unrestricted() {
            rejects.set(Rule::Repertoire);
        }
        let limits = *resolved.limits();
        let repertoire = resolved.repertoire().clone();
        let policy_digest = resolved.policy_digest();
        let ingress = resolved.ingress();
        Ok(Self {
            edition,
            ingress,
            rejects,
            repairs,
            repertoire,
            limits,
            field,
            resolved,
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
    pub const fn resolved_policy(&self) -> &ResolvedPolicy {
        &self.resolved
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
        Ok(self.resolved.to_canonical_json())
    }

    /// Compute the domain-separated policy digest of this profile's effective policy.
    pub fn policy_digest(&self) -> Result<[u8; 32], BuildError> {
        Ok(self.policy_digest)
    }

    /// Compute the domain-separated policy digest as 64 lowercase hexadecimal characters.
    pub fn policy_digest_hex(&self) -> Result<String, BuildError> {
        Ok(crate::hex_digest(&self.policy_digest))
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

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_inner_tracked<'a>(
        &self,
        input: &'a str,
        output: &mut String,
        output_cap: &mut usize,
        temporary: &mut String,
        temporary_cap: &mut usize,
        output_bytes: u64,
        work: &mut Work<'_>,
        count_passing_output: bool,
        mut provenance: Option<&mut ProvenanceCollector>,
    ) -> Result<(ProfileResult<'a>, Candidate<'a>), Error> {
        let output_limit = usize::try_from(output_bytes).unwrap_or(usize::MAX);
        let whitespace_rules = Rules::from(&[
            Rule::Cr,
            Rule::LineBreaks,
            Rule::SpaceVariants,
            Rule::LineEndWhitespace,
            Rule::OuterWhitespace,
            Rule::RepeatedSpaces,
        ]);
        let mut findings = scan::Findings::new(
            0,
            self.rejects
                .union(self.repairs)
                .intersects(whitespace_rules),
        );
        let mut meter = Meter::new(self.limits, self.edition);
        let source = scan::source(
            input.as_bytes(),
            input.len(),
            work,
            &mut findings,
            &mut meter,
            Some(Rules::default()),
        );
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
            repair_conflict_sources: Vec::new(),
            counts: None,
            scan: source,
            exceeded_limits: Vec::new(),
            boundaries: [Boundary::Fits; Unit::ALL.len()],
            unavailable_limit_count: None,
            edition: self.edition,
            deciding_limit: None,
            _phantom: std::marker::PhantomData,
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
                    &mut findings,
                    &mut meter,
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
        findings: &mut scan::Findings,
        meter: &mut Meter,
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
            work,
            limit,
            provenance,
        )?;
        *saved_candidate = candidate;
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
                    kind: FindingKind,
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
    #[cfg(feature = "edition-u18")]
    use crate::{Budget, PolicyBuilder};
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
    use crate::{Outcome, ReportOptions};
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
        .with_output_bytes(4096);

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    fn matches(rule: RuleId, text: &str) -> Vec<(Range<usize>, FindingKind)> {
        let mut matches = Vec::new();
        let legacy = rule.as_rule();
        scan::rules(
            text,
            true,
            Some(legacy.into()),
            &mut Work::new(u64::MAX),
            |span, kind, selected, _| {
                if let Some(span) = span.filter(|_| selected == Some(legacy)) {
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
        for rule in RuleId::ALL
            .iter()
            .copied()
            .filter(|rule| rule.descriptor().is_repairable())
        {
            let profile = PolicyBuilder::new()
                .repertoire(Repertoire::unrestricted())
                .repair(rule)
                .compile()
                .unwrap();
            let mut edited = false;
            for input in &inputs {
                let eval = profile.evaluate(input.as_str(), FULL);
                match eval.outcome() {
                    Outcome::Refuse(refused)
                        if matches!(
                            refused.reason(),
                            crate::RefusalReason::RepairConflict { .. }
                        ) =>
                    {
                        continue;
                    }
                    Outcome::Pass(accepted) => {
                        let expected: Vec<_> = matches(rule, input)
                            .into_iter()
                            .map(|(span, _)| span)
                            .collect();
                        let actual: Vec<Range<usize>> = accepted
                            .ledger()
                            .records()
                            .iter()
                            .filter_map(|rec| match rec.attribution() {
                                crate::Attribution::Exact(span) => span.as_usize_range(),
                                _ => None,
                            })
                            .collect();
                        // Adjacent matches coalesce in the ledger; verify every non-adjacent
                        // match is covered and replay reproduces the accepted text.
                        assert_eq!(
                            accepted
                                .ledger()
                                .replay(input.as_str(), profile.resolved_policy())
                                .unwrap(),
                            accepted.as_str()
                        );
                        for exp in &expected {
                            assert!(
                                actual
                                    .iter()
                                    .any(|a| a.start <= exp.start && exp.end <= a.end),
                                "{rule}, {input:?}: missing match {exp:?} in {actual:?}"
                            );
                        }
                        edited |= !actual.is_empty();
                    }
                    other => panic!("{rule}, {input:?}: unexpected outcome {other:?}"),
                }
            }
            assert!(edited, "{rule} had no successful edits in the corpus");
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
        let eval_verdict_tag = |eval: &crate::Evaluation<'_>| -> u8 {
            match eval.outcome() {
                Outcome::Pass(_) => 0,
                Outcome::Refuse(_) => 1,
                Outcome::Incomplete(_) => 2,
            }
        };
        for _ in 0..2048 {
            let input: String = (0..next(12)).map(|_| pieces[next(pieces.len())]).collect();
            let mut builder = PolicyBuilder::new();
            let mut has_repertoire = false;
            for &rule in RuleId::ALL
                .iter()
                .filter(|&&rule| rule != RuleId::NON_NFC_V1)
            {
                builder = match next(5) {
                    0 => builder.reject(rule),
                    1 | 2 if rule.descriptor().is_repairable() => builder.repair(rule),
                    _ => builder,
                };
            }
            if next(5) == 0 {
                has_repertoire = true;
                builder = builder.repertoire(Repertoire::packs(PackId::LATIN_V1.into()));
            }
            if !has_repertoire {
                builder = builder.repertoire(Repertoire::unrestricted());
            }
            if next(3) == 0 {
                builder = builder.max_limit(
                    Unit::ALL[next(Unit::ALL.len())],
                    u64::try_from(next(input.len() + 1)).unwrap(),
                );
            }
            let without = builder.clone().compile().unwrap();
            let full_opts = ReportOptions::new().refused_candidate(true);
            let pre_nfc_eval = without.evaluate_with_options(input.as_str(), FULL, &full_opts);
            let pre_nfc = match pre_nfc_eval.outcome() {
                Outcome::Pass(acc) => Some(acc.as_str().to_owned()),
                Outcome::Refuse(refused)
                    if matches!(
                        refused.reason(),
                        crate::RefusalReason::MaxLimitExceeded(_)
                            | crate::RefusalReason::MinLimitNotMet(_)
                    ) =>
                {
                    refused.diagnostic_candidate().map(str::to_owned)
                }
                _ => None,
            };
            if pre_nfc
                .as_deref()
                .is_some_and(|text| !text.nfc().eq(text.chars()))
            {
                continue;
            }

            let with = builder.repair(RuleId::NON_NFC_V1).compile().unwrap();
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
                .with_output_bytes(if next(3) == 0 {
                    FULL.output_bytes()
                } else {
                    next(input.len() + 1) as u64
                });
            let plain_eval = without.evaluate_with_options(input.as_str(), budget, &full_opts);
            let norm_eval = with.evaluate_with_options(input.as_str(), budget, &full_opts);
            let reaches_nfc = match plain_eval.outcome() {
                Outcome::Incomplete(crate::Exhaustion::OutputBytes) => {
                    pre_nfc.as_deref() == Some(input.as_str())
                }
                Outcome::Incomplete(_) => false,
                Outcome::Refuse(refused)
                    if matches!(
                        refused.reason(),
                        crate::RefusalReason::Rule { .. }
                            | crate::RefusalReason::RepairConflict { .. }
                            | crate::RefusalReason::InvalidEncoding(_)
                    ) =>
                {
                    false
                }
                _ => pre_nfc.is_some(),
            };
            if reaches_nfc {
                let mut exec = crate::Execution::new(
                    FULL.with_input_bytes(budget.input_bytes())
                        .with_output_bytes(budget.output_bytes()),
                );
                let src = exec
                    .register_source(crate::Input::str(input.as_str()))
                    .unwrap();
                let _ = without
                    .evaluate_in(
                        src,
                        &mut exec,
                        &ReportOptions::new().counts(false).findings(0),
                    )
                    .unwrap();
                let baseline_used = exec.usage().work();
                let mut work = Work::new(FULL.work());
                Edition::U18_0_2026
                    .normalization_changes(pre_nfc.as_deref().unwrap(), true, &mut work, |_, _| {
                        panic!("the generated input is already NFC")
                    })
                    .unwrap();
                let nfc_cost = FULL.work() - work.remaining;
                let exact_work = baseline_used + nfc_cost;
                let retry = budget.with_work(exact_work);
                let retry_eval = with.evaluate_with_options(input.as_str(), retry, &full_opts);
                assert_eq!(
                    eval_verdict_tag(&retry_eval),
                    eval_verdict_tag(&plain_eval),
                    "{input:?}, {:?}, {retry:?}, baseline {baseline_used}, NFC cost {nfc_cost}",
                    without.resolved_policy().rules()
                );
            } else {
                assert_eq!(
                    eval_verdict_tag(&norm_eval),
                    eval_verdict_tag(&plain_eval),
                    "{input:?}, {:?}, {budget:?}",
                    without.resolved_policy().rules()
                );
            }
            for output in [
                plain_eval.accepted().map(|a| a.as_str()),
                norm_eval.accepted().map(|a| a.as_str()),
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
        let rule = Rule::PasteDebris;
        let selected = Rules::from(rule);
        let mut findings = scan::Findings::new(0, false);
        let mut work = Work::new(100);
        assert!(
            check_candidate(
                Edition::U18_0_2026,
                selected,
                selected,
                None,
                "a\u{200B}",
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
            std::slice::from_ref(&(1..4))
        );
    }

    #[cfg(feature = "edition-u18")]
    fn assert_repair_exhausts_work(reject: RuleId, repair: RuleId, input: &str, limit: u64) {
        let profile = PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .reject(reject)
            .repair(repair)
            .compile()
            .unwrap();
        let budget = Budget::new()
            .with_input_bytes(input.len() as u64)
            .with_work(limit)
            .with_output_bytes(input.len() as u64);
        let mut work = Work::new(budget.work());
        let (result, candidate) = profile
            .run_inner_tracked(
                input,
                &mut String::new(),
                &mut 0,
                &mut String::new(),
                &mut 0,
                budget.output_bytes(),
                &mut work,
                true,
                None,
            )
            .unwrap();
        assert_eq!(result.verdict, Verdict::Incomplete(Resource::Work));
        assert_eq!(result.scan.completeness, crate::Completeness::Complete);
        assert!(matches!(candidate, Candidate::None));
        assert_eq!(budget.work().checked_sub(work.remaining), Some(limit));
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    #[test]
    fn nfc_repair_runs_out_of_work_before_decoding() {
        assert_repair_exhausts_work(RuleId::INVISIBLES_V1, RuleId::NON_NFC_V1, "é", 4);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn cr_repair_runs_out_of_work_before_consuming_lf() {
        assert_repair_exhausts_work(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, RuleId::CR_V1, "\r\n", 3);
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
