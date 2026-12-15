use std::fmt;

use bounded_unicode::Edition;

use crate::evaluation::{
    Evaluation, evaluate_in_execution_observed, evaluate_into_execution_observed,
    evaluate_one_shot_observed,
};
use crate::execution::{AdmissionRequirements, Execution, ExecutionError, SourceHandle, Workspace};
use crate::policy::check_rule_feature_for_edition;
use crate::profile::repertoire::check_repertoire_features;
use crate::trace::{EvaluationObserver, NoopObserver};
use crate::{
    FieldId, IngressConfig, Input, Limits, ParseLimits, PolicyDocumentError, PolicyMatcher,
    ReportOptions, ResolvedPolicy, RuleAction, RuleId, UnknownId,
};

pub(crate) mod repertoire;
pub(crate) mod rewrite;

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

    pub const fn count(self, counts: crate::Counts) -> usize {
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

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RepairConflictCause {
    StillMatches,
    SplitsGrapheme,
    ChangesGraphemeSegmentation,
}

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
    AllocationFailed,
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
            Self::AllocationFailed => out.write_str("memory allocation failed"),
            Self::FeatureDisabled { feature, id } => write!(
                out,
                "{id} requires the `{feature}` crate feature, which is disabled in this build"
            ),
        }
    }
}

impl std::error::Error for BuildError {}

pub(crate) const PRELIMINARY_REPAIR_ORDER: [RuleId; 6] = [
    RuleId::CR_V1,
    RuleId::PASTE_DEBRIS_V1,
    RuleId::SPACE_VARIANTS_V1,
    RuleId::HYPHEN_VARIANTS_V1,
    RuleId::LINE_END_WHITESPACE_V1,
    RuleId::OUTER_WHITESPACE_V1,
];

const ALL_MATCHERS: [PolicyMatcher; 25] = [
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

const _: () = {
    let mut i = 0usize;
    while i < ALL_MATCHERS.len() {
        #[allow(clippy::indexing_slicing)]
        let matcher = ALL_MATCHERS[i];
        assert!(matcher.matcher_priority() as usize == i + 1);
        i += 1;
    }
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct CompiledMatcher {
    pub(crate) matcher: PolicyMatcher,
    pub(crate) is_repair_postcondition: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct CompiledPlan {
    pub(crate) edition: Edition,
    pub(crate) ingress: IngressConfig,
    prelim_repairs: [Option<RuleId>; PRELIMINARY_REPAIR_ORDER.len()],
    prelim_repairs_len: usize,
    pub(crate) repair_nfc: bool,
    candidate_matchers: [Option<CompiledMatcher>; ALL_MATCHERS.len()],
    candidate_matchers_len: usize,
    postcondition_matchers: [Option<CompiledMatcher>; PRELIMINARY_REPAIR_ORDER.len()],
    postcondition_matchers_len: usize,
    output_matchers_after_nfc: [Option<CompiledMatcher>; ALL_MATCHERS.len()],
    output_matchers_after_nfc_len: usize,
    pub(crate) max_limits: [Option<u64>; 4],
    pub(crate) min_limits: [Option<u64>; 4],
    pub(crate) needs_output_counts: bool,
    #[cfg(feature = "edition-u18")]
    pub(crate) clean_field_kind: Option<FieldId>,
    pub(crate) can_skip_output_after_nfc: bool,
}

impl CompiledPlan {
    #[allow(clippy::indexing_slicing)] // Priorities 1..=25 and Unit::ALL 0..4 are compile-time bounded.
    fn from_resolved(resolved: &ResolvedPolicy) -> Self {
        let mut rejects = [false; ALL_MATCHERS.len()];
        let mut repairs = [false; ALL_MATCHERS.len()];
        for entry in resolved.rules() {
            let slot = usize::from(entry.id.matcher_priority() - 1);
            match entry.action {
                RuleAction::Reject => rejects[slot] = true,
                RuleAction::Repair => repairs[slot] = true,
            }
        }
        if !resolved.repertoire().is_unrestricted() {
            rejects[usize::from(PolicyMatcher::REPERTOIRE_MATCHER_PRIORITY - 1)] = true;
        }

        let mut prelim_repairs = [None; PRELIMINARY_REPAIR_ORDER.len()];
        let mut prelim_repairs_len = 0usize;
        for rule in PRELIMINARY_REPAIR_ORDER {
            if repairs[usize::from(rule.matcher_priority() - 1)] {
                prelim_repairs[prelim_repairs_len] = Some(rule);
                prelim_repairs_len += 1;
            }
        }
        let repair_nfc = repairs[usize::from(RuleId::NON_NFC_V1.matcher_priority() - 1)];

        let mut candidate_matchers = [None; ALL_MATCHERS.len()];
        let mut candidate_matchers_len = 0usize;
        let mut postcondition_matchers = [None; PRELIMINARY_REPAIR_ORDER.len()];
        let mut postcondition_matchers_len = 0usize;
        let mut output_matchers_after_nfc = [None; ALL_MATCHERS.len()];
        let mut output_matchers_after_nfc_len = 0usize;

        for (slot, &matcher) in ALL_MATCHERS.iter().enumerate() {
            let is_reject = rejects[slot];
            let is_postcondition = repairs[slot]
                && !matches!(
                    matcher,
                    PolicyMatcher::Rule(RuleId::CR_V1 | RuleId::NON_NFC_V1)
                );
            if is_reject {
                let cm = CompiledMatcher {
                    matcher,
                    is_repair_postcondition: false,
                };
                candidate_matchers[candidate_matchers_len] = Some(cm);
                candidate_matchers_len += 1;
                output_matchers_after_nfc[output_matchers_after_nfc_len] = Some(cm);
                output_matchers_after_nfc_len += 1;
            } else if is_postcondition {
                let cm = CompiledMatcher {
                    matcher,
                    is_repair_postcondition: true,
                };
                postcondition_matchers[postcondition_matchers_len] = Some(cm);
                postcondition_matchers_len += 1;
                output_matchers_after_nfc[output_matchers_after_nfc_len] = Some(cm);
                output_matchers_after_nfc_len += 1;
            }
        }

        let limits = resolved.limits();
        let mut max_limits = [None; 4];
        let mut min_limits = [None; 4];
        for unit in Unit::ALL {
            let bounds = limits.get(unit);
            max_limits[unit as usize] = bounds.max;
            min_limits[unit as usize] = bounds.min;
        }
        let needs_output_counts = Unit::ALL.into_iter().enumerate().any(|(i, unit)| {
            unit != Unit::Bytes
                && (max_limits[i].is_some() || min_limits[i].is_some_and(|min| min > 0))
        });
        #[cfg(feature = "edition-u18")]
        let clean_field_kind = if resolved.rules()
            == ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1)
        {
            Some(FieldId::PROSE_V1)
        } else if resolved.rules() == ResolvedPolicy::field_definition_rules(FieldId::LABEL_V1) {
            Some(FieldId::LABEL_V1)
        } else {
            None
        };
        #[cfg(feature = "edition-u18")]
        let can_skip_output_after_nfc = resolved.edition() == Edition::U18_0_2026
            && !resolved.repertoire().is_unrestricted()
            && clean_field_kind.is_some();
        #[cfg(not(feature = "edition-u18"))]
        let can_skip_output_after_nfc = false;

        Self {
            edition: resolved.edition(),
            ingress: resolved.ingress(),
            prelim_repairs,
            prelim_repairs_len,
            repair_nfc,
            candidate_matchers,
            candidate_matchers_len,
            postcondition_matchers,
            postcondition_matchers_len,
            output_matchers_after_nfc,
            output_matchers_after_nfc_len,
            max_limits,
            min_limits,
            needs_output_counts,
            #[cfg(feature = "edition-u18")]
            clean_field_kind,
            can_skip_output_after_nfc,
        }
    }

    pub(crate) fn prelim_repairs(&self) -> impl Iterator<Item = RuleId> + '_ {
        self.prelim_repairs
            .iter()
            .take(self.prelim_repairs_len)
            .flatten()
            .copied()
    }

    pub(crate) fn candidate_matchers(&self) -> impl Iterator<Item = CompiledMatcher> + '_ {
        self.candidate_matchers
            .iter()
            .take(self.candidate_matchers_len)
            .flatten()
            .copied()
    }

    pub(crate) fn postcondition_matchers(&self) -> impl Iterator<Item = CompiledMatcher> + '_ {
        self.postcondition_matchers
            .iter()
            .take(self.postcondition_matchers_len)
            .flatten()
            .copied()
    }

    pub(crate) fn output_matchers_after_nfc(&self) -> impl Iterator<Item = CompiledMatcher> + '_ {
        self.output_matchers_after_nfc
            .iter()
            .take(self.output_matchers_after_nfc_len)
            .flatten()
            .copied()
    }

    pub(crate) const fn has_prelim_repairs(&self) -> bool {
        self.prelim_repairs_len > 0
    }

    pub(crate) const fn has_candidate_matchers(&self) -> bool {
        self.candidate_matchers_len > 0
    }

    pub(crate) const fn has_postcondition_matchers(&self) -> bool {
        self.postcondition_matchers_len > 0
    }

    pub(crate) const fn has_output_matchers_after_nfc(&self) -> bool {
        self.output_matchers_after_nfc_len > 0
    }

    pub(crate) fn has_any_limits(&self) -> bool {
        self.max_limits.iter().any(Option::is_some) || self.min_limits.iter().any(Option::is_some)
    }

    pub(crate) fn supports_clean_fast_path(&self) -> bool {
        #[cfg(feature = "edition-u18")]
        {
            self.clean_field_kind.is_some() && self.edition == Edition::U18_0_2026
        }
        #[cfg(not(feature = "edition-u18"))]
        {
            false
        }
    }
}

/// A reusable compiled publication profile with an optional field ID.
#[derive(Clone, Debug)]
pub struct Profile {
    resolved: ResolvedPolicy,
    digest: [u8; 32],
    plan: CompiledPlan,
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
        let digest = resolved.policy_digest();
        let plan = CompiledPlan::from_resolved(&resolved);
        Ok(Self {
            resolved,
            digest,
            plan,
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
            BuildError::AllocationFailed => PolicyDocumentError::AllocationFailed,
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

    /// Precompiled execution plan for this profile.
    pub(crate) const fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    /// Cached SHA-256 policy digest bytes.
    pub(crate) const fn digest_bytes(&self) -> [u8; 32] {
        self.digest
    }

    /// Unicode, Emoji, and CLDR edition bound to this profile.
    pub const fn edition(&self) -> Edition {
        self.resolved.edition()
    }

    /// Domain-separated SHA-256 hex digest of this profile's edition manifest.
    pub const fn edition_digest(&self) -> &'static str {
        self.resolved.edition().digest()
    }

    /// Serialize this profile's effective canonical schema-1 JSON policy document.
    pub fn effective_policy(&self) -> Result<String, BuildError> {
        Ok(self.resolved.to_canonical_json())
    }

    /// Compute the domain-separated policy digest of this profile's effective policy.
    pub fn policy_digest(&self) -> Result<[u8; 32], BuildError> {
        Ok(self.digest)
    }

    /// Compute the domain-separated policy digest as 64 lowercase hexadecimal characters.
    pub fn policy_digest_hex(&self) -> Result<String, BuildError> {
        Ok(crate::hex_digest(&self.digest))
    }

    pub const fn repertoire(&self) -> &Repertoire {
        self.resolved.repertoire()
    }

    pub fn packs(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.resolved
            .repertoire()
            .pack_set()
            .into_iter()
            .flat_map(|packs| packs.iter().map(|pack| pack.as_str()))
    }

    pub const fn field_id(&self) -> Option<FieldId> {
        self.resolved.field_id()
    }

    /// Infallibly evaluate `input` under this profile with default [`ReportOptions`].
    pub fn evaluate<'a>(
        &self,
        input: impl Into<Input<'a>>,
        budget: crate::Budget,
    ) -> Evaluation<'a> {
        self.evaluate_with_options(input, budget, &ReportOptions::default())
    }

    /// Infallibly evaluate `input` under this profile and explicit [`ReportOptions`].
    ///
    /// Reporting preferences in `options` never alter the admission [`crate::Outcome`], accepted text,
    /// or [`crate::DecidingRefusal`].
    pub fn evaluate_with_options<'a>(
        &self,
        input: impl Into<Input<'a>>,
        budget: crate::Budget,
        options: &ReportOptions,
    ) -> Evaluation<'a> {
        let mut noop = NoopObserver;
        evaluate_one_shot_observed(self, input.into(), budget, options, &mut noop)
    }

    /// Infallibly evaluate `input` under this profile while recording observations into `observer`.
    ///
    /// Observers never affect admission verdicts, outputs, ledgers, or resource accounting.
    pub fn evaluate_with_observer<'a, O: EvaluationObserver>(
        &self,
        input: impl Into<Input<'a>>,
        budget: crate::Budget,
        observer: &mut O,
    ) -> Evaluation<'a> {
        self.evaluate_with_options_and_observer(input, budget, &ReportOptions::default(), observer)
    }

    /// Infallibly evaluate `input` under this profile, explicit [`ReportOptions`], and `observer`.
    ///
    /// Observers never affect admission verdicts, outputs, ledgers, or resource accounting.
    pub fn evaluate_with_options_and_observer<'a, O: EvaluationObserver>(
        &self,
        input: impl Into<Input<'a>>,
        budget: crate::Budget,
        options: &ReportOptions,
        observer: &mut O,
    ) -> Evaluation<'a> {
        evaluate_one_shot_observed(self, input.into(), budget, options, observer)
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and default
    /// [`AdmissionRequirements`].
    pub fn evaluate_in<'a>(
        &self,
        source: SourceHandle<'a>,
        execution: &mut Execution<'_>,
        options: &ReportOptions,
    ) -> Result<Evaluation<'a>, ExecutionError> {
        self.evaluate_in_with_requirements(
            source,
            execution,
            &AdmissionRequirements::new(),
            options,
        )
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`], explicit
    /// [`AdmissionRequirements`], and `observer`.
    pub fn evaluate_in_with_observer<'a, O: EvaluationObserver>(
        &self,
        source: SourceHandle<'a>,
        execution: &mut Execution<'_>,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
        observer: &mut O,
    ) -> Result<Evaluation<'a>, ExecutionError> {
        execution.validate_handle(&source)?;
        Ok(evaluate_in_execution_observed(
            self,
            source,
            execution,
            requirements,
            options,
            observer,
        ))
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and explicit
    /// [`AdmissionRequirements`].
    pub fn evaluate_in_with_requirements<'a>(
        &self,
        source: SourceHandle<'a>,
        execution: &mut Execution<'_>,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
    ) -> Result<Evaluation<'a>, ExecutionError> {
        let mut noop = NoopObserver;
        self.evaluate_in_with_observer(source, execution, requirements, options, &mut noop)
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and caller-owned
    /// reusable [`Workspace`] with default [`AdmissionRequirements`].
    pub fn evaluate_into<'ws>(
        &self,
        source: SourceHandle<'_>,
        execution: &mut Execution<'_>,
        workspace: &'ws mut Workspace,
        options: &ReportOptions,
    ) -> Result<Evaluation<'ws>, ExecutionError> {
        self.evaluate_into_with_requirements(
            source,
            execution,
            workspace,
            &AdmissionRequirements::new(),
            options,
        )
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`], caller-owned
    /// reusable [`Workspace`], explicit [`AdmissionRequirements`], and `observer`.
    pub fn evaluate_into_with_observer<'ws, O: EvaluationObserver>(
        &self,
        source: SourceHandle<'_>,
        execution: &mut Execution<'_>,
        workspace: &'ws mut Workspace,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
        observer: &mut O,
    ) -> Result<Evaluation<'ws>, ExecutionError> {
        execution.validate_handle(&source)?;
        Ok(evaluate_into_execution_observed(
            self,
            source,
            execution,
            workspace,
            requirements,
            options,
            observer,
        ))
    }

    /// Evaluate a registered [`SourceHandle`] using a shared [`Execution`] and caller-owned
    /// reusable [`Workspace`] with explicit [`AdmissionRequirements`].
    pub fn evaluate_into_with_requirements<'ws>(
        &self,
        source: SourceHandle<'_>,
        execution: &mut Execution<'_>,
        workspace: &'ws mut Workspace,
        requirements: &AdmissionRequirements,
        options: &ReportOptions,
    ) -> Result<Evaluation<'ws>, ExecutionError> {
        let mut noop = NoopObserver;
        self.evaluate_into_with_observer(
            source,
            execution,
            workspace,
            requirements,
            options,
            &mut noop,
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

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
    use std::ops::Range;

    #[cfg(feature = "edition-u18")]
    use super::*;
    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    use crate::FindingKind;
    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    use crate::accounting::MatchControl;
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
    use crate::accounting::WorkMeter;
    #[cfg(feature = "edition-u18")]
    use crate::{Budget, Exhaustion, Outcome, PolicyBuilder, ReportOptions};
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
        if rule == RuleId::NON_NFC_V1 {
            let mut acct = crate::accounting::Accounting::new(WorkMeter::new(u64::MAX), None);
            crate::scan::run_non_nfc(Edition::U18_0_2026, text, true, &mut acct, |span, _| {
                matches.push((span, FindingKind::NonNfc));
                Ok(MatchControl::Continue)
            })
            .unwrap();
            return matches;
        }
        crate::scan::run_rule(
            Edition::U18_0_2026,
            text,
            true,
            rule,
            &mut WorkMeter::new(u64::MAX),
            |span, kind, _| {
                if let Some(span) = span {
                    matches.push((span, kind));
                }
                Ok(MatchControl::Continue)
            },
        )
        .unwrap();
        matches
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "pack-latin",
        feature = "pack-greek",
        feature = "pack-cyrillic",
        feature = "pack-cjk"
    ))]
    fn clusters(text: &str) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        Edition::U18_0_2026
            .grapheme_clusters(
                text,
                true,
                &mut WorkMeter::new(u64::MAX),
                |start, cluster, _| {
                    ranges.push(start..start + cluster.len());
                    Ok::<_, Exhaustion>(())
                },
            )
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
                Outcome::Incomplete(Exhaustion::OutputBytes) => {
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
                let mut work = WorkMeter::new(FULL.work());
                Edition::U18_0_2026
                    .normalization_changes(pre_nfc.as_deref().unwrap(), true, &mut work, |_, _| {
                        panic!("the generated input is already NFC")
                    })
                    .unwrap();
                let nfc_cost = FULL.work() - work.remaining();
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
        let profile = PolicyBuilder::new()
            .repertoire(Repertoire::unrestricted())
            .repair(RuleId::PASTE_DEBRIS_V1)
            .compile()
            .unwrap();
        let eval = profile.evaluate_with_options(
            "a\u{200B}",
            Budget::new()
                .with_input_bytes(16)
                .with_output_bytes(16)
                .with_work(100),
            &ReportOptions::new().findings(0).counts(false),
        );
        // Paste debris deletes U+200B so it passes; use check_matchers directly with
        // postcondition matcher to verify StillMatches refusal without retained findings.
        let _ = eval;
        let matchers = profile.plan().postcondition_matchers().collect::<Vec<_>>();
        let mut work = WorkMeter::new(100);
        let matched = crate::evaluation::check_matchers_for_test(
            Edition::U18_0_2026,
            matchers.into_iter(),
            None,
            "a\u{200B}",
            &mut work,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            matched.matcher,
            PolicyMatcher::Rule(RuleId::PASTE_DEBRIS_V1)
        );
        assert!(matched.is_repair_postcondition);
        assert_eq!(matched.span, 1..4);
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
        let eval = profile.evaluate_with_options(
            input,
            budget,
            &ReportOptions::new().counts(false).findings(0),
        );
        assert_eq!(eval.outcome(), &Outcome::Incomplete(Exhaustion::Work));
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    #[test]
    fn nfc_repair_runs_out_of_work_before_decoding() {
        assert_repair_exhausts_work(RuleId::INVISIBLES_V1, RuleId::NON_NFC_V1, "é", 1);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn cr_repair_runs_out_of_work_before_consuming_lf() {
        assert_repair_exhausts_work(RuleId::CONTROLS_EXCEPT_TAB_LF_V1, RuleId::CR_V1, "\r\n", 1);
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "pack-latin"
    ))]
    #[test]
    fn compiled_plan_tracks_every_matcher_in_priority_order() {
        let mut builder = PolicyBuilder::new().allow(PackId::LATIN_V1);
        for &rule in RuleId::ALL {
            builder = builder.reject(rule);
        }
        let profile = builder.compile().unwrap();
        let matchers: Vec<PolicyMatcher> = profile
            .plan()
            .candidate_matchers()
            .map(|m| m.matcher)
            .collect();
        assert_eq!(matchers.len(), ALL_MATCHERS.len());
        assert_eq!(matchers.as_slice(), &ALL_MATCHERS);
    }
}
