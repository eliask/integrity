use std::fmt;

use bounded_unicode::Edition;

use crate::canonical::{
    self, CANONICAL_POLICY_DIGEST_DOMAIN, ParseLimits, PolicyDocumentError, PolicySpec, Sha256,
    hex_digest, try_vec_from_slice,
};
use crate::profile::repertoire::check_repertoire_features;
use crate::{BuildError, FieldId, PackSet, Profile, Repertoire, RuleId, Unit, UnknownId};

/// Input decoding mode for policy ingress.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum IngressMode {
    #[default]
    Strict,
}

impl IngressMode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Strict => "strict",
        }
    }
}

impl fmt::Display for IngressMode {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for IngressMode {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        match id {
            "strict" => Ok(Self::Strict),
            _ => Err(UnknownId),
        }
    }
}

/// Byte-order-mark handling for policy ingress.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum BomMode {
    #[default]
    Text,
    StripEncodedSignature,
}

impl BomMode {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::StripEncodedSignature => "strip-encoded-signature",
        }
    }
}

impl fmt::Display for BomMode {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for BomMode {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        match id {
            "text" => Ok(Self::Text),
            "strip-encoded-signature" => Ok(Self::StripEncodedSignature),
            _ => Err(UnknownId),
        }
    }
}

/// Ingress configuration carried by a resolved policy.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct IngressConfig {
    pub mode: IngressMode,
    pub bom: BomMode,
}

impl IngressConfig {
    pub const fn new(mode: IngressMode, bom: BomMode) -> Self {
        Self { mode, bom }
    }

    pub const fn strict_text() -> Self {
        Self {
            mode: IngressMode::Strict,
            bom: BomMode::Text,
        }
    }

    pub const fn strip_encoded_signature() -> Self {
        Self {
            mode: IngressMode::Strict,
            bom: BomMode::StripEncodedSignature,
        }
    }
}

/// Evaluation stage identifier in policy document schema 1.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum Stage {
    CandidateRejection,
    OutputRejection,
    RepairInput,
    OutputPostcondition,
}

impl Stage {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::CandidateRejection => "candidate-rejection",
            Self::OutputRejection => "output-rejection",
            Self::RepairInput => "repair-input",
            Self::OutputPostcondition => "output-postcondition",
        }
    }
}

impl fmt::Display for Stage {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for Stage {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        match id {
            "candidate-rejection" => Ok(Self::CandidateRejection),
            "output-rejection" => Ok(Self::OutputRejection),
            "repair-input" => Ok(Self::RepairInput),
            "output-postcondition" => Ok(Self::OutputPostcondition),
            _ => Err(UnknownId),
        }
    }
}

const REJECT_STAGES: &[Stage] = &[Stage::CandidateRejection, Stage::OutputRejection];
const REPAIR_STAGES: &[Stage] = &[Stage::RepairInput, Stage::OutputPostcondition];

/// Action associated with a rule entry in a resolved policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RuleAction {
    Reject,
    Repair,
}

impl RuleAction {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Reject => "reject",
            Self::Repair => "repair",
        }
    }

    pub const fn stages(&self) -> &'static [Stage] {
        match self {
            Self::Reject => REJECT_STAGES,
            Self::Repair => REPAIR_STAGES,
        }
    }
}

impl fmt::Display for RuleAction {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for RuleAction {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        match id {
            "reject" => Ok(Self::Reject),
            "repair" => Ok(Self::Repair),
            _ => Err(UnknownId),
        }
    }
}

/// A resolved rule entry with its derived schema-1 evaluation stages.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct RuleEntry {
    pub id: RuleId,
    pub action: RuleAction,
    pub stages: &'static [Stage],
}

impl RuleEntry {
    pub const fn new(id: RuleId, action: RuleAction) -> Self {
        Self {
            id,
            action,
            stages: action.stages(),
        }
    }
}

/// Inclusive minimum and maximum bounds for one length unit.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct LimitBounds {
    pub min: Option<u64>,
    pub max: Option<u64>,
}

impl LimitBounds {
    pub const fn empty() -> Self {
        Self {
            min: None,
            max: None,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }

    pub const fn is_valid(&self) -> bool {
        if let Some(min) = self.min
            && min > canonical::MAX_POLICY_INT
        {
            return false;
        }
        if let Some(max) = self.max
            && max > canonical::MAX_POLICY_INT
        {
            return false;
        }
        match (self.min, self.max) {
            (Some(min), Some(max)) => min <= max,
            _ => true,
        }
    }

    pub(crate) const fn validate(&self, unit: Unit) -> Result<(), BuildError> {
        if let Some(min) = self.min
            && min > canonical::MAX_POLICY_INT
        {
            return Err(BuildError::LimitOutOfRange(unit));
        }
        if let Some(max) = self.max
            && max > canonical::MAX_POLICY_INT
        {
            return Err(BuildError::LimitOutOfRange(unit));
        }
        if let (Some(min), Some(max)) = (self.min, self.max)
            && min > max
        {
            return Err(BuildError::ConflictingLimits(unit));
        }
        Ok(())
    }
}

/// Configured length bounds across all counting units.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct Limits {
    pub bytes: LimitBounds,
    pub scalars: LimitBounds,
    pub utf16: LimitBounds,
    pub graphemes: LimitBounds,
}

impl Limits {
    pub const fn empty() -> Self {
        Self {
            bytes: LimitBounds::empty(),
            scalars: LimitBounds::empty(),
            utf16: LimitBounds::empty(),
            graphemes: LimitBounds::empty(),
        }
    }

    pub const fn get(&self, unit: Unit) -> LimitBounds {
        match unit {
            Unit::Bytes => self.bytes,
            Unit::Scalars => self.scalars,
            Unit::Utf16Units => self.utf16,
            Unit::Graphemes => self.graphemes,
        }
    }

    pub fn get_mut(&mut self, unit: Unit) -> &mut LimitBounds {
        match unit {
            Unit::Bytes => &mut self.bytes,
            Unit::Scalars => &mut self.scalars,
            Unit::Utf16Units => &mut self.utf16,
            Unit::Graphemes => &mut self.graphemes,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.bytes.is_empty()
            && self.scalars.is_empty()
            && self.utf16.is_empty()
            && self.graphemes.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<(), BuildError> {
        for unit in Unit::ALL {
            self.get(unit).validate(unit)?;
        }
        Ok(())
    }
}

/// A set of versioned rule IDs accepted by [`PolicyBuilder`] rule methods.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RuleIdSet(u32);

impl RuleIdSet {
    pub const fn new() -> Self {
        Self(0)
    }

    pub const fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub const fn len(&self) -> usize {
        self.0.count_ones() as usize
    }

    pub(crate) const fn contains(&self, rule: RuleId) -> bool {
        (self.0 & (1u32 << rule.index())) != 0
    }

    pub(crate) const fn insert(&mut self, rule: RuleId) {
        self.0 |= 1u32 << rule.index();
    }

    pub fn iter(&self) -> impl Iterator<Item = RuleId> + '_ {
        RuleId::ALL
            .iter()
            .copied()
            .filter(|&rule| self.contains(rule))
    }
}

impl From<RuleId> for RuleIdSet {
    fn from(rule: RuleId) -> Self {
        let mut set = Self::new();
        set.insert(rule);
        set
    }
}

impl From<&[RuleId]> for RuleIdSet {
    fn from(rules: &[RuleId]) -> Self {
        let mut set = Self::new();
        for &rule in rules {
            set.insert(rule);
        }
        set
    }
}

impl<const N: usize> From<&[RuleId; N]> for RuleIdSet {
    fn from(rules: &[RuleId; N]) -> Self {
        Self::from(rules.as_slice())
    }
}

impl From<Vec<RuleId>> for RuleIdSet {
    fn from(rules: Vec<RuleId>) -> Self {
        Self::from(rules.as_slice())
    }
}

impl From<&Vec<RuleId>> for RuleIdSet {
    fn from(rules: &Vec<RuleId>) -> Self {
        Self::from(rules.as_slice())
    }
}

impl FromIterator<RuleId> for RuleIdSet {
    fn from_iter<T: IntoIterator<Item = RuleId>>(iter: T) -> Self {
        let mut set = Self::new();
        for rule in iter {
            set.insert(rule);
        }
        set
    }
}

const PROSE_V1_RULES: &[RuleEntry] = &[
    RuleEntry::new(RuleId::BIDI_CONTROLS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::CONTROLS_EXCEPT_LF_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::CR_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::DETACHED_MARKS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::EXCESSIVE_MARKS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::HYPHEN_VARIANTS_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::INVISIBLES_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::LINE_END_WHITESPACE_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::MIXED_SCRIPT_WORDS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::NON_NFC_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::NONSTANDARD_SEPARATORS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::PASTE_DEBRIS_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::PRIVATE_USE_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::SPACE_VARIANTS_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::STYLED_ALPHANUMERICS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::TAG_PAYLOADS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::UNASSIGNED_V1, RuleAction::Reject),
];

const LABEL_V1_RULES: &[RuleEntry] = &[
    RuleEntry::new(RuleId::BIDI_CONTROLS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::BLANK_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::CONTROLS_EXCEPT_LF_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::CR_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::DETACHED_MARKS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::EXCESSIVE_MARKS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::HYPHEN_VARIANTS_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::INVISIBLES_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::LINE_BREAKS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::MIXED_SCRIPT_WORDS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::NON_NFC_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::NONSTANDARD_SEPARATORS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::OUTER_WHITESPACE_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::PASTE_DEBRIS_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::PRIVATE_USE_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::REPEATED_SPACES_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::SPACE_VARIANTS_V1, RuleAction::Repair),
    RuleEntry::new(RuleId::STYLED_ALPHANUMERICS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::TAG_PAYLOADS_V1, RuleAction::Reject),
    RuleEntry::new(RuleId::UNASSIGNED_V1, RuleAction::Reject),
];

const fn str_lt_ascii(a: &str, b: &str) -> bool {
    let mut a = a.as_bytes();
    let mut b = b.as_bytes();
    while let ([fa, ra @ ..], [fb, rb @ ..]) = (a, b) {
        if *fa != *fb {
            return *fa < *fb;
        }
        a = ra;
        b = rb;
    }
    a.len() < b.len()
}

const fn valid_field_rules(rules: &[RuleEntry]) -> bool {
    let mut cursor = rules;
    while let [first, rest @ ..] = cursor {
        if matches!(first.action, RuleAction::Repair) && !first.id.descriptor().is_repairable() {
            return false;
        }
        if let [second, ..] = rest
            && !str_lt_ascii(first.id.as_str(), second.id.as_str())
        {
            return false;
        }
        cursor = rest;
    }
    true
}

const _: () = {
    assert!(valid_field_rules(PROSE_V1_RULES));
    assert!(valid_field_rules(LABEL_V1_RULES));
};

pub(crate) const fn check_rule_feature_for_edition(
    edition: Edition,
    rule: RuleId,
) -> Result<(), BuildError> {
    if matches!(rule, RuleId::EMOJI_V1 | RuleId::INVISIBLES_V1)
        && (!cfg!(feature = "emoji-data") || !edition.has_emoji_data())
    {
        return Err(BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: rule.as_str(),
        });
    }
    Ok(())
}

pub(crate) const fn field_accepts_parameters(
    field: FieldId,
    _repertoire: &Repertoire,
    _limits: &Limits,
    _ingress: &IngressConfig,
) -> bool {
    match field {
        FieldId::PROSE_V1 | FieldId::LABEL_V1 => true,
    }
}

/// Canonical resolved single-field policy independent of builder call history.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedPolicy {
    edition: Edition,
    field: Option<FieldId>,
    ingress: IngressConfig,
    repertoire: Repertoire,
    rules: Vec<RuleEntry>,
    limits: Limits,
}

impl ResolvedPolicy {
    pub fn builder() -> PolicyBuilder {
        PolicyBuilder::new()
    }

    pub const fn field_definition_rules(field: FieldId) -> &'static [RuleEntry] {
        match field {
            FieldId::PROSE_V1 => PROSE_V1_RULES,
            FieldId::LABEL_V1 => LABEL_V1_RULES,
        }
    }

    /// Construct a resolved policy directly from a catalogue field definition.
    pub fn field(
        edition: Edition,
        field: FieldId,
        repertoire: Repertoire,
        limits: Limits,
        ingress: IngressConfig,
    ) -> Result<Self, BuildError> {
        limits.validate()?;
        if !field_accepts_parameters(field, &repertoire, &limits, &ingress) {
            return Err(BuildError::IncompatiblePolicy);
        }
        check_repertoire_features(&repertoire)?;
        let field_rules = Self::field_definition_rules(field);
        for entry in field_rules {
            check_rule_feature_for_edition(edition, entry.id)?;
        }
        Ok(Self {
            edition,
            field: Some(field),
            ingress,
            repertoire,
            rules: try_vec_from_slice(field_rules)?,
            limits,
        })
    }

    /// Derive a new policy builder inheriting this policy's edition, repertoire,
    /// ingress, limits, rules, and field identity as defaults.
    pub fn into_builder(self) -> PolicyBuilder {
        let mut base_rules = [None; RULE_TABLE_LEN];
        for entry in &self.rules {
            if let Some(slot) = base_rules.get_mut(entry.id.index()) {
                *slot = Some(entry.action);
            }
        }
        PolicyBuilder {
            derived: true,
            base_field: self.field,
            base_rules,
            field_set: true,
            duplicate_field: false,
            removed: RuleIdSet::new(),
            added_rejects: RuleIdSet::new(),
            added_repairs: RuleIdSet::new(),
            default_edition: Some(self.edition),
            default_repertoire: Some(self.repertoire),
            default_ingress: Some(self.ingress),
            default_limits: self.limits,
            edition: None,
            duplicate_edition: false,
            repertoire: None,
            conflicting_repertoire: false,
            ingress: None,
            duplicate_ingress: false,
            min_limits: [None; 4],
            max_limits: [None; 4],
            duplicate_min_limits: [false; 4],
            duplicate_max_limits: [false; 4],
        }
    }

    pub const fn edition(&self) -> Edition {
        self.edition
    }

    pub const fn edition_digest(&self) -> &'static str {
        self.edition.digest()
    }

    pub const fn field_id(&self) -> Option<FieldId> {
        self.field
    }

    pub const fn ingress(&self) -> IngressConfig {
        self.ingress
    }

    pub const fn repertoire(&self) -> &Repertoire {
        &self.repertoire
    }

    pub fn rules(&self) -> &[RuleEntry] {
        &self.rules
    }

    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    pub(crate) fn from_parts(
        edition: Edition,
        field: Option<FieldId>,
        ingress: IngressConfig,
        repertoire: Repertoire,
        rules: Vec<RuleEntry>,
        limits: Limits,
    ) -> Self {
        Self {
            edition,
            field,
            ingress,
            repertoire,
            rules,
            limits,
        }
    }

    /// Parse and resolve a schema-1 JSON policy document using default [`ParseLimits`].
    pub fn from_json(bytes: &[u8]) -> Result<Self, PolicyDocumentError> {
        Self::from_json_with_limits(bytes, ParseLimits::default())
    }

    /// Parse and resolve a schema-1 UTF-8 JSON policy document using default [`ParseLimits`].
    pub fn from_json_str(json: &str) -> Result<Self, PolicyDocumentError> {
        Self::from_json(json.as_bytes())
    }

    /// Parse and resolve a schema-1 JSON policy document enforcing `limits` before normalization.
    pub fn from_json_with_limits(
        bytes: &[u8],
        limits: ParseLimits,
    ) -> Result<Self, PolicyDocumentError> {
        PolicySpec::parse_with_limits(bytes, limits)?.resolve()
    }

    /// Write the expanded RFC 8785 canonical schema-1 JSON document into `out`.
    pub fn write_canonical(&self, out: &mut impl fmt::Write) -> fmt::Result {
        canonical::write_resolved_policy_canonical(self, out)
    }

    /// Serialize to the expanded RFC 8785 canonical schema-1 JSON string,
    /// returning [`PolicyDocumentError::AllocationFailed`] if memory allocation fails.
    pub fn try_to_canonical_json(&self) -> Result<String, PolicyDocumentError> {
        canonical::try_resolved_policy_canonical_json(self)
    }

    /// Serialize to the expanded RFC 8785 canonical schema-1 JSON string.
    pub fn to_canonical_json(&self) -> String {
        let mut out = String::new();
        let _ = self.write_canonical(&mut out);
        out
    }

    /// Compute the domain-separated policy digest:
    /// `SHA-256("text-policy-canonical-v1\0" || JCS(expanded_policy))`.
    pub fn policy_digest(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(CANONICAL_POLICY_DIGEST_DOMAIN);
        let _ = self.write_canonical(&mut hasher);
        hasher.finalize()
    }

    /// Compute the domain-separated policy digest as 64 lowercase hex characters.
    pub fn policy_digest_hex(&self) -> String {
        hex_digest(&self.policy_digest())
    }
}

const RULE_TABLE_LEN: usize = RuleId::ALL.len();

/// Order-independent algebraic builder for [`ResolvedPolicy`].
#[derive(Clone, Debug, Default)]
pub struct PolicyBuilder {
    derived: bool,
    base_field: Option<FieldId>,
    base_rules: [Option<RuleAction>; RULE_TABLE_LEN],
    field_set: bool,
    duplicate_field: bool,
    removed: RuleIdSet,
    added_rejects: RuleIdSet,
    added_repairs: RuleIdSet,
    default_edition: Option<Edition>,
    default_repertoire: Option<Repertoire>,
    default_ingress: Option<IngressConfig>,
    default_limits: Limits,
    edition: Option<Edition>,
    duplicate_edition: bool,
    repertoire: Option<Repertoire>,
    conflicting_repertoire: bool,
    ingress: Option<IngressConfig>,
    duplicate_ingress: bool,
    min_limits: [Option<u64>; 4],
    max_limits: [Option<u64>; 4],
    duplicate_min_limits: [bool; 4],
    duplicate_max_limits: [bool; 4],
}

impl PolicyBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Assert a catalogue field as the base of this builder.
    pub fn field(mut self, field: FieldId) -> Self {
        if self.field_set {
            self.duplicate_field = true;
        } else {
            self.field_set = true;
            self.base_field = Some(field);
            for entry in ResolvedPolicy::field_definition_rules(field) {
                if let Some(slot) = self.base_rules.get_mut(entry.id.index()) {
                    *slot = Some(entry.action);
                }
            }
        }
        self
    }

    /// Select the Unicode/CLDR/Emoji edition once.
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

    /// Configure the explicit repertoire once.
    pub fn repertoire(mut self, repertoire: Repertoire) -> Self {
        if self.repertoire.is_some() {
            self.conflicting_repertoire = true;
        } else {
            self.repertoire = Some(repertoire);
        }
        self
    }

    /// Configure a packs repertoire once.
    pub fn allow(self, packs: impl Into<PackSet>) -> Self {
        self.repertoire(Repertoire::packs(packs.into()))
    }

    /// Set the inclusive minimum bound for `unit` once.
    pub fn min_limit(mut self, unit: Unit, min: u64) -> Self {
        let slot = unit_slot_opt(&mut self.min_limits, unit);
        if slot.is_some() {
            *unit_slot_bool(&mut self.duplicate_min_limits, unit) = true;
        } else {
            *slot = Some(min);
        }
        self
    }

    /// Set the inclusive maximum bound for `unit` once.
    pub fn max_limit(mut self, unit: Unit, max: u64) -> Self {
        let slot = unit_slot_opt(&mut self.max_limits, unit);
        if slot.is_some() {
            *unit_slot_bool(&mut self.duplicate_max_limits, unit) = true;
        } else {
            *slot = Some(max);
        }
        self
    }

    /// Alias for [`Self::max_limit`].
    pub fn limit(self, unit: Unit, max: u64) -> Self {
        self.max_limit(unit, max)
    }

    /// Add one or more rules with action `reject`.
    pub fn reject(mut self, rules: impl Into<RuleIdSet>) -> Self {
        for rule in rules.into().iter() {
            self.added_rejects.insert(rule);
        }
        self
    }

    /// Add one or more rules with action `repair`.
    pub fn repair(mut self, rules: impl Into<RuleIdSet>) -> Self {
        for rule in rules.into().iter() {
            self.added_repairs.insert(rule);
        }
        self
    }

    /// Remove one or more rules from the inherited base rule set.
    pub fn without(mut self, rules: impl Into<RuleIdSet>) -> Self {
        for rule in rules.into().iter() {
            self.removed.insert(rule);
        }
        self
    }

    pub fn build(self) -> Result<ResolvedPolicy, BuildError> {
        if self.duplicate_field {
            return Err(BuildError::DuplicateField);
        }
        if self.duplicate_edition {
            return Err(BuildError::DuplicateEdition);
        }
        if self.duplicate_ingress {
            return Err(BuildError::DuplicateIngress);
        }
        if self.conflicting_repertoire {
            return Err(BuildError::ConflictingRepertoire);
        }
        let repertoire = self
            .repertoire
            .or(self.default_repertoire)
            .ok_or(BuildError::MissingRepertoire)?;

        for rule in self.added_repairs.iter() {
            if !rule.descriptor().is_repairable() {
                return Err(BuildError::NoRepair(rule));
            }
        }
        for rule in self.added_rejects.iter() {
            if self.added_repairs.contains(rule) {
                return Err(BuildError::ConflictingRuleAction(rule));
            }
        }
        for rule in self.removed.iter() {
            if !matches!(self.base_rules.get(rule.index()), Some(Some(_))) {
                return Err(BuildError::NotInBase(rule));
            }
        }

        let mut resolved_map = [None; RULE_TABLE_LEN];
        for (idx, action) in self.base_rules.iter().enumerate() {
            if let Some(action) = *action
                && let Some(&rule) = RuleId::ALL.get(idx)
                && !self.removed.contains(rule)
                && let Some(slot) = resolved_map.get_mut(idx)
            {
                *slot = Some(action);
            }
        }
        for rule in self.added_rejects.iter() {
            if let Some(Some(existing)) = resolved_map.get(rule.index())
                && *existing != RuleAction::Reject
            {
                return Err(BuildError::ConflictingRuleAction(rule));
            }
            if let Some(slot) = resolved_map.get_mut(rule.index()) {
                *slot = Some(RuleAction::Reject);
            }
        }
        for rule in self.added_repairs.iter() {
            if let Some(Some(existing)) = resolved_map.get(rule.index())
                && *existing != RuleAction::Repair
            {
                return Err(BuildError::ConflictingRuleAction(rule));
            }
            if let Some(slot) = resolved_map.get_mut(rule.index()) {
                *slot = Some(RuleAction::Repair);
            }
        }

        let mut limits = Limits::empty();
        for unit in Unit::ALL {
            if *unit_slot_bool_ref(&self.duplicate_min_limits, unit)
                || *unit_slot_bool_ref(&self.duplicate_max_limits, unit)
            {
                return Err(BuildError::DuplicateLimit(unit));
            }
            let default = self.default_limits.get(unit);
            let min = (*unit_slot_opt_ref(&self.min_limits, unit)).or(default.min);
            let max = (*unit_slot_opt_ref(&self.max_limits, unit)).or(default.max);
            let bounds = LimitBounds { min, max };
            bounds.validate(unit)?;
            *limits.get_mut(unit) = bounds;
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
        let ingress = self
            .ingress
            .or(self.default_ingress)
            .unwrap_or_else(IngressConfig::strict_text);

        let count = resolved_map.iter().filter(|entry| entry.is_some()).count();
        let mut rules = Vec::new();
        rules
            .try_reserve_exact(count)
            .map_err(|_| BuildError::AllocationFailed)?;
        for (idx, action) in resolved_map.iter().enumerate() {
            if let Some(action) = *action
                && let Some(&id) = RuleId::ALL.get(idx)
            {
                rules.push(RuleEntry::new(id, action));
            }
        }
        rules.sort_unstable_by_key(|entry| entry.id);

        let field = match self.base_field {
            Some(field) => {
                let matches_rules =
                    rules.as_slice() == ResolvedPolicy::field_definition_rules(field);
                let matches_params =
                    field_accepts_parameters(field, &repertoire, &limits, &ingress);
                if matches_rules && matches_params {
                    Some(field)
                } else if self.derived {
                    None
                } else {
                    return Err(BuildError::IncompatiblePolicy);
                }
            }
            None => None,
        };

        check_repertoire_features(&repertoire)?;
        for entry in &rules {
            check_rule_feature_for_edition(edition, entry.id)?;
        }

        Ok(ResolvedPolicy {
            edition,
            field,
            ingress,
            repertoire,
            rules,
            limits,
        })
    }

    /// Build and compile this policy into an executable [`Profile`].
    pub fn compile(self) -> Result<Profile, BuildError> {
        let resolved = self.build()?;
        Profile::from_resolved_policy(resolved)
    }
}

fn unit_slot_opt(slots: &mut [Option<u64>; 4], unit: Unit) -> &mut Option<u64> {
    let [bytes, scalars, utf16, graphemes] = slots;
    match unit {
        Unit::Bytes => bytes,
        Unit::Scalars => scalars,
        Unit::Utf16Units => utf16,
        Unit::Graphemes => graphemes,
    }
}

fn unit_slot_opt_ref(slots: &[Option<u64>; 4], unit: Unit) -> &Option<u64> {
    let [bytes, scalars, utf16, graphemes] = slots;
    match unit {
        Unit::Bytes => bytes,
        Unit::Scalars => scalars,
        Unit::Utf16Units => utf16,
        Unit::Graphemes => graphemes,
    }
}

fn unit_slot_bool(slots: &mut [bool; 4], unit: Unit) -> &mut bool {
    let [bytes, scalars, utf16, graphemes] = slots;
    match unit {
        Unit::Bytes => bytes,
        Unit::Scalars => scalars,
        Unit::Utf16Units => utf16,
        Unit::Graphemes => graphemes,
    }
}

fn unit_slot_bool_ref(slots: &[bool; 4], unit: Unit) -> &bool {
    let [bytes, scalars, utf16, graphemes] = slots;
    match unit {
        Unit::Bytes => bytes,
        Unit::Scalars => scalars,
        Unit::Utf16Units => utf16,
        Unit::Graphemes => graphemes,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "pack-latin"
    ))]
    use crate::PackId;

    #[test]
    fn field_definition_rules_are_sorted_and_repair_valid() {
        for &field in FieldId::ALL {
            let rules = ResolvedPolicy::field_definition_rules(field);
            assert!(!rules.is_empty());
            for pair in rules.windows(2) {
                if let [first, second] = pair {
                    assert!(first.id < second.id);
                }
            }
            for entry in rules {
                match entry.action {
                    RuleAction::Reject => assert_eq!(
                        entry.stages,
                        &[Stage::CandidateRejection, Stage::OutputRejection]
                    ),
                    RuleAction::Repair => {
                        assert!(entry.id.descriptor().is_repairable());
                        assert_eq!(
                            entry.stages,
                            &[Stage::RepairInput, Stage::OutputPostcondition]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn config_enums_round_trip() {
        assert_eq!(IngressConfig::default(), IngressConfig::strict_text());
        assert_eq!(IngressMode::Strict.as_str(), "strict");
        assert_eq!("strict".parse::<IngressMode>(), Ok(IngressMode::Strict));
        assert_eq!("lenient".parse::<IngressMode>(), Err(UnknownId));

        assert_eq!(BomMode::Text.as_str(), "text");
        assert_eq!(
            BomMode::StripEncodedSignature.as_str(),
            "strip-encoded-signature"
        );
        assert_eq!("text".parse::<BomMode>(), Ok(BomMode::Text));
        assert_eq!(
            "strip-encoded-signature".parse::<BomMode>(),
            Ok(BomMode::StripEncodedSignature)
        );
        assert_eq!("other".parse::<BomMode>(), Err(UnknownId));

        assert_eq!("reject".parse::<RuleAction>(), Ok(RuleAction::Reject));
        assert_eq!("repair".parse::<RuleAction>(), Ok(RuleAction::Repair));
        assert_eq!("other".parse::<RuleAction>(), Err(UnknownId));

        for stage in [
            Stage::CandidateRejection,
            Stage::OutputRejection,
            Stage::RepairInput,
            Stage::OutputPostcondition,
        ] {
            assert_eq!(stage.as_str().parse::<Stage>(), Ok(stage));
        }
        assert_eq!("unknown".parse::<Stage>(), Err(UnknownId));
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "pack-latin"
    ))]
    #[test]
    fn resolved_policy_defaults_and_duplicate_slots() {
        let base = ResolvedPolicy::field(
            Edition::U18_0_2026,
            FieldId::PROSE_V1,
            Repertoire::packs(PackId::LATIN_V1.into()),
            Limits::empty(),
            IngressConfig::default(),
        )
        .unwrap();
        assert_eq!(base.edition(), Edition::U18_0_2026);
        assert_eq!(base.edition_digest(), Edition::U18_0_2026.digest());

        assert_eq!(
            base.clone()
                .into_builder()
                .edition(Edition::U18_0_2026)
                .edition(Edition::U18_0_2026)
                .build(),
            Err(BuildError::DuplicateEdition)
        );
        assert_eq!(
            base.clone()
                .into_builder()
                .ingress(IngressConfig::strip_encoded_signature())
                .ingress(IngressConfig::strip_encoded_signature())
                .build(),
            Err(BuildError::DuplicateIngress)
        );
        assert_eq!(
            base.into_builder()
                .min_limit(Unit::Bytes, 0)
                .min_limit(Unit::Bytes, 0)
                .build(),
            Err(BuildError::DuplicateLimit(Unit::Bytes))
        );
    }
}
