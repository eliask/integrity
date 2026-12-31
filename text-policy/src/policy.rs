//! One policy: an edition, a repertoire, a map from rules to actions, length bounds and BOM
//! handling. Presets expand into the rule map; the pinned `tp1:` string spells the whole policy.
//! [Specification](../spec/policy-string-1.md)

use std::fmt;
use std::hash::{Hash, Hasher};

use crate::Edition;
use crate::profile::CompiledPlan;
use crate::profile::repertoire::{check_repertoire_features, first_ineligible_scalar};
use crate::{BuildError, Input, Options, PackSet, Repertoire, RuleId, Unit, UnknownId};

/// The largest bound a policy accepts (`2^53 - 1`), which every binding represents exactly.
pub const MAX_POLICY_INT: u64 = (1u64 << 53) - 1;

pub(crate) const RULE_COUNT: usize = RuleId::ALL.len();

/// What a policy does when a rule matches. A rule the policy does not list permits.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum Action {
    #[default]
    Permit,
    Reject,
    Repair,
}

impl Action {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Permit => "permit",
            Self::Reject => "reject",
            Self::Repair => "repair",
        }
    }
}

impl fmt::Display for Action {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for Action {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        match id {
            "permit" => Ok(Self::Permit),
            "reject" => Ok(Self::Reject),
            "repair" => Ok(Self::Repair),
            _ => Err(UnknownId),
        }
    }
}

/// Byte-order-mark handling. `Text` treats a leading U+FEFF as text; `StripEncodedSignature`
/// removes an exact initial signature of a declared raw-byte encoding, except directly before
/// `#!`, where the U+FEFF stays text, since the system cannot run that script with the
/// interpreter it names.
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
            Self::StripEncodedSignature => "strip",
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
            "strip" => Ok(Self::StripEncodedSignature),
            _ => Err(UnknownId),
        }
    }
}

/// Ingress configuration: strict decoding with this byte-order-mark handling.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub(crate) struct IngressConfig {
    pub(crate) bom: BomMode,
}

/// Inclusive minimum and maximum bounds for one length unit. Both empty means no limit.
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

    pub(crate) const fn is_valid(&self) -> bool {
        self.validate(Unit::Bytes).is_ok()
    }

    pub(crate) const fn validate(&self, unit: Unit) -> Result<(), BuildError> {
        if let Some(min) = self.min
            && min > MAX_POLICY_INT
        {
            return Err(BuildError::LimitOutOfRange(unit));
        }
        if let Some(max) = self.max
            && max > MAX_POLICY_INT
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

/// Bounds for every unit.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub(crate) struct Limits {
    pub(crate) bytes: LimitBounds,
    pub(crate) scalars: LimitBounds,
    pub(crate) utf16: LimitBounds,
    pub(crate) graphemes: LimitBounds,
}

impl Limits {
    pub(crate) const fn get(&self, unit: Unit) -> LimitBounds {
        match unit {
            Unit::Bytes => self.bytes,
            Unit::Scalars => self.scalars,
            Unit::Utf16Units => self.utf16,
            Unit::Graphemes => self.graphemes,
        }
    }

    pub(crate) fn get_mut(&mut self, unit: Unit) -> &mut LimitBounds {
        match unit {
            Unit::Bytes => &mut self.bytes,
            Unit::Scalars => &mut self.scalars,
            Unit::Utf16Units => &mut self.utf16,
            Unit::Graphemes => &mut self.graphemes,
        }
    }

    fn validate(&self) -> Result<(), BuildError> {
        for unit in Unit::ALL {
            self.get(unit).validate(unit)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum PresetIdInner {
    Label,
    Prose,
    Source,
}

/// A versioned preset: a fixed rule map that a builder can start from. A policy keeps no record
/// of the preset it started from.
///
/// Constants such as [`PresetId::PROSE`] name the family's latest version in this build. When a v2
/// ships, the bare constant moves to it and `PROSE_V1` is added for the old version.
/// [`PresetId::from_id`] is exact (for example `"prose@1"`), while [`PresetId::resolve`] accepts
/// either an exact versioned ID or a bare family name.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct PresetId(PresetIdInner);

impl PresetId {
    pub const LABEL: Self = Self(PresetIdInner::Label);
    pub const PROSE: Self = Self(PresetIdInner::Prose);
    pub const SOURCE: Self = Self(PresetIdInner::Source);

    /// Every preset, in ASCII ID order.
    pub const ALL: &'static [Self] = &[Self::LABEL, Self::PROSE, Self::SOURCE];

    pub(crate) const fn index(self) -> usize {
        match self.0 {
            PresetIdInner::Label => 0,
            PresetIdInner::Prose => 1,
            PresetIdInner::Source => 2,
        }
    }

    /// Exact versioned preset ID, such as `"prose@1"`.
    pub const fn as_str(&self) -> &'static str {
        match self.0 {
            PresetIdInner::Label => "label@1",
            PresetIdInner::Prose => "prose@1",
            PresetIdInner::Source => "source@1",
        }
    }

    /// Bare preset family name, such as `"prose"`.
    pub const fn family(&self) -> &'static str {
        match self.0 {
            PresetIdInner::Label => "label",
            PresetIdInner::Prose => "prose",
            PresetIdInner::Source => "source",
        }
    }

    /// Look up a preset by its exact versioned ID, such as `"prose@1"`.
    /// Bare names return `None`; use [`PresetId::resolve`] for typed inputs.
    pub const fn from_id(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }

    /// Resolve a typed preset selector: an exact versioned ID such as `"prose@1"` selects that
    /// version, and a bare family name such as `"prose"` selects the latest version in this
    /// build.
    pub const fn resolve(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) || crate::str_eq(candidate.family(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }

    /// The byte-order-mark handling this preset sets: `source` checks files, so it reads an
    /// initial encoding signature as the file's encoding rather than its text; the other presets
    /// treat a leading U+FEFF as text.
    pub const fn bom(&self) -> BomMode {
        match self.0 {
            PresetIdInner::Source => BomMode::StripEncodedSignature,
            PresetIdInner::Label | PresetIdInner::Prose => BomMode::Text,
        }
    }

    /// The rules this preset sets, in ASCII ID order. Every other rule permits.
    pub const fn expansion(&self) -> &'static [(RuleId, Action)] {
        match self.0 {
            PresetIdInner::Label => LABEL_RULES,
            PresetIdInner::Prose => PROSE_RULES,
            PresetIdInner::Source => SOURCE_RULES,
        }
    }

    pub(crate) const fn table(self) -> RuleTable {
        match self.0 {
            PresetIdInner::Label => LABEL_TABLE,
            PresetIdInner::Prose => PROSE_TABLE,
            PresetIdInner::Source => SOURCE_TABLE,
        }
    }
}

impl Ord for PresetId {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for PresetId {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for PresetId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_tuple("PresetId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for PresetId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for PresetId {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::from_id(id).ok_or(UnknownId)
    }
}

const PROSE_RULES: &[(RuleId, Action)] = &[
    (RuleId::CONTROLS_EXCEPT_TAB_LF, Action::Reject),
    (RuleId::CR, Action::Repair),
    (RuleId::DETACHED_MARKS, Action::Reject),
    (RuleId::DIRECTION_EMBEDDINGS, Action::Reject),
    (RuleId::DIRECTION_ISOLATES, Action::Reject),
    (RuleId::DIRECTION_OVERRIDES, Action::Reject),
    (RuleId::EXCESSIVE_MARKS, Action::Reject),
    (RuleId::IDEOGRAPHIC_SPACE, Action::Reject),
    (RuleId::INVISIBLES, Action::Reject),
    (RuleId::LINE_END_WHITESPACE, Action::Repair),
    (RuleId::NON_NFC, Action::Repair),
    (RuleId::NONSTANDARD_SEPARATORS, Action::Reject),
    (RuleId::OBJECT_REPLACEMENTS, Action::Reject),
    (RuleId::PASTE_DEBRIS, Action::Repair),
    (RuleId::PRIVATE_USE, Action::Reject),
    (RuleId::REPLACEMENT_CHARACTERS, Action::Reject),
    (RuleId::TAG_PAYLOADS, Action::Reject),
    (RuleId::UNASSIGNED, Action::Reject),
];

const LABEL_RULES: &[(RuleId, Action)] = &[
    (RuleId::APOSTROPHE_VARIANTS, Action::Repair),
    (RuleId::BLANK_SUBSTITUTES, Action::Reject),
    (RuleId::BLANK, Action::Reject),
    (RuleId::CONTROLS_EXCEPT_LF, Action::Repair),
    (RuleId::CR, Action::Repair),
    (RuleId::DETACHED_MARKS, Action::Reject),
    (RuleId::DIRECTION_EMBEDDINGS, Action::Reject),
    (RuleId::DIRECTION_ISOLATES, Action::Reject),
    (RuleId::DIRECTION_MARKS, Action::Reject),
    (RuleId::DIRECTION_OVERRIDES, Action::Reject),
    (RuleId::EXCESSIVE_MARKS, Action::Reject),
    (RuleId::HYPHEN_VARIANTS, Action::Repair),
    (RuleId::IDEOGRAPHIC_SPACE, Action::Repair),
    (RuleId::INVISIBLES, Action::Reject),
    (RuleId::LATIN_LIGATURES, Action::Repair),
    (RuleId::LINE_BREAKS, Action::Reject),
    (RuleId::MIXED_SCRIPT_WORDS, Action::Reject),
    (RuleId::NON_NFC, Action::Repair),
    (RuleId::NONSTANDARD_SEPARATORS, Action::Reject),
    (RuleId::OBJECT_REPLACEMENTS, Action::Reject),
    (RuleId::OUTER_WHITESPACE, Action::Repair),
    (RuleId::PASTE_DEBRIS, Action::Repair),
    (RuleId::PRIVATE_USE, Action::Reject),
    (RuleId::REPEATED_SPACES, Action::Repair),
    (RuleId::REPLACEMENT_CHARACTERS, Action::Reject),
    (RuleId::SOFT_HYPHENS, Action::Repair),
    (RuleId::SPACE_VARIANTS, Action::Repair),
    (RuleId::STYLED_ALPHANUMERICS, Action::Reject),
    (RuleId::TAG_PAYLOADS, Action::Reject),
    (RuleId::UNASSIGNED, Action::Reject),
    (RuleId::WORD_JOINERS, Action::Repair),
];

/// Literal source text: every character a reviewer calls hidden is refused, and nothing is
/// repaired, so the accepted text is the input less an encoding signature the preset's BOM
/// handling reads as the file's. Tabs, LF and CRLF line endings and a form feed alone on its line
/// pass.
const SOURCE_RULES: &[(RuleId, Action)] = &[
    (RuleId::BLANK_SUBSTITUTES, Action::Reject),
    (RuleId::DIRECTION_EMBEDDINGS, Action::Reject),
    (RuleId::DIRECTION_ISOLATES, Action::Reject),
    (RuleId::DIRECTION_MARKS, Action::Reject),
    (RuleId::DIRECTION_OVERRIDES, Action::Reject),
    (RuleId::IDEOGRAPHIC_SPACE, Action::Reject),
    (RuleId::INVISIBLES, Action::Reject),
    (RuleId::NONSTANDARD_SEPARATORS, Action::Reject),
    (RuleId::OBJECT_REPLACEMENTS, Action::Reject),
    (RuleId::SOFT_HYPHENS, Action::Reject),
    (RuleId::SOURCE_CONTROLS, Action::Reject),
    (RuleId::TAG_PAYLOADS, Action::Reject),
    (RuleId::UNASSIGNED, Action::Reject),
    (RuleId::WORD_JOINERS, Action::Reject),
];

/// The action of every catalogue rule, indexed by rule.
pub(crate) type RuleTable = [Action; RULE_COUNT];

const fn rule_table(entries: &[(RuleId, Action)]) -> RuleTable {
    let mut table = [Action::Permit; RULE_COUNT];
    let mut cursor = entries;
    while let [(rule, action), rest @ ..] = cursor {
        // Every rule index is below `RULE_COUNT`.
        #[allow(clippy::indexing_slicing)]
        {
            table[rule.index()] = *action;
        }
        cursor = rest;
    }
    table
}

const PROSE_TABLE: RuleTable = rule_table(PROSE_RULES);
const LABEL_TABLE: RuleTable = rule_table(LABEL_RULES);
const SOURCE_TABLE: RuleTable = rule_table(SOURCE_RULES);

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

/// Every catalogue rule in ASCII ID order, the order of a policy's settings.
pub(crate) const RULES_BY_ID: [RuleId; RULE_COUNT] = {
    let mut rules = [RuleId::TAG_PAYLOADS; RULE_COUNT];
    let mut i = 0;
    while i < RULE_COUNT {
        // `i` and `j` stay below `RULE_COUNT`.
        #[allow(clippy::indexing_slicing)]
        {
            rules[i] = RuleId::ALL[i];
            let mut j = i;
            while j > 0 && str_lt_ascii(rules[j].as_str(), rules[j - 1].as_str()) {
                let swap = rules[j];
                rules[j] = rules[j - 1];
                rules[j - 1] = swap;
                j -= 1;
            }
        }
        i += 1;
    }
    rules
};

const fn valid_expansion(rules: &[(RuleId, Action)]) -> bool {
    let mut cursor = rules;
    while let [(rule, action), rest @ ..] = cursor {
        match action {
            Action::Permit => return false,
            Action::Repair if !rule.descriptor().is_repairable() => return false,
            Action::Reject | Action::Repair => {}
        }
        if let [(next, _), ..] = rest
            && !str_lt_ascii(rule.as_str(), next.as_str())
        {
            return false;
        }
        cursor = rest;
    }
    true
}

const _: () = {
    assert!(valid_expansion(PROSE_RULES));
    assert!(valid_expansion(LABEL_RULES));
    assert!(valid_expansion(SOURCE_RULES));
};

/// Whether this build can run `rule` across unrestricted text (as inspection and review do).
/// Every installed edition has the data the enabled features need, so availability depends on
/// the features alone.
pub(crate) const fn check_rule_feature(rule: RuleId) -> Result<(), BuildError> {
    if matches!(rule, RuleId::EMOJI | RuleId::INVISIBLES) && !cfg!(feature = "emoji-data") {
        return Err(BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: rule.as_str(),
        });
    }
    if matches!(rule, RuleId::INVISIBLES) && !cfg!(feature = "ivd-data") {
        return Err(BuildError::FeatureDisabled {
            feature: "ivd-data",
            id: rule.as_str(),
        });
    }
    Ok(())
}

/// Whether this build can run `rule` under `repertoire`.
///
/// `emoji` always needs `emoji-data`. `invisibles` needs `emoji-data` and `ivd-data` when the
/// repertoire is `any` or holds explicit scalar additions (which can admit emoji sequences or
/// ideographs with variation sequences, and without the omitted tables a reduced build cannot
/// decide which additions start one); under pack-only repertoires, emoji sequences are never
/// accepted, and `pack-east-asian-text` implies `ivd-data`, so packs without `east-asian-text`
/// need neither.
pub(crate) fn check_policy_rule_feature(
    repertoire: &Repertoire,
    rule: RuleId,
) -> Result<(), BuildError> {
    if matches!(rule, RuleId::EMOJI) && !cfg!(feature = "emoji-data") {
        return Err(BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: rule.as_str(),
        });
    }
    if matches!(rule, RuleId::INVISIBLES)
        && (repertoire.is_unrestricted() || !repertoire.scalar_set().is_empty())
    {
        if !cfg!(feature = "emoji-data") {
            return Err(BuildError::FeatureDisabled {
                feature: "emoji-data",
                id: rule.as_str(),
            });
        }
        if !cfg!(feature = "ivd-data") {
            return Err(BuildError::FeatureDisabled {
                feature: "ivd-data",
                id: rule.as_str(),
            });
        }
    }
    Ok(())
}

/// Builds a [`Policy`] under one edition. Each call replaces what it sets: a preset replaces the
/// whole rule map, an action replaces one rule's action. The repertoire starts unrestricted.
#[derive(Clone, Debug)]
pub struct PolicyBuilder {
    edition: Edition,
    rules: RuleTable,
    repertoire: Repertoire,
    repertoire_error: Option<BuildError>,
    limits: Limits,
    bom: BomMode,
}

impl PolicyBuilder {
    /// A builder under `edition` with no rules, an unrestricted repertoire, no limits and the BOM
    /// treated as text.
    pub fn new(edition: Edition) -> Self {
        Self {
            edition,
            rules: [Action::Permit; RULE_COUNT],
            repertoire: Repertoire::unrestricted(),
            repertoire_error: None,
            limits: Limits::default(),
            bom: BomMode::Text,
        }
    }

    /// Replace the rule map with `preset`'s expansion and the BOM handling with the preset's.
    #[must_use]
    pub const fn preset(mut self, preset: PresetId) -> Self {
        self.rules = preset.table();
        self.bom = preset.bom();
        self
    }

    /// Turn every repairing rule that deletes default-ignorable or format (`Cf`) characters
    /// (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`) currently set
    /// to [`Action::Repair`] into [`Action::Reject`], leaving substituting repairs,
    /// `White_Space`-trimming repairs, permitted and rejected rules, and BOM handling unchanged.
    ///
    /// Call this after [`Self::preset`] and before any explicit [`Self::action`] overrides (such
    /// as keeping `soft-hyphens` repairing). The resulting [`Policy::as_str`] spells out every
    /// action explicitly, so storing that pinned `tp1:` string—not a preset name—freezes the
    /// policy across releases.
    #[must_use]
    pub const fn refuse_hidden_deletions(mut self) -> Self {
        let mut index = 0;
        while index < RULE_COUNT {
            // `index` is always below `RULE_COUNT`.
            #[allow(clippy::indexing_slicing)]
            if matches!(self.rules[index], Action::Repair)
                && RuleId::ALL[index].descriptor().deletes_hidden()
            {
                self.rules[index] = Action::Reject;
            }
            index += 1;
        }
        self
    }

    /// Set `rule`'s action. [`Action::Permit`] removes the rule.
    #[must_use]
    pub fn action(mut self, rule: RuleId, action: Action) -> Self {
        if let Some(slot) = self.rules.get_mut(rule.index()) {
            *slot = action;
        }
        self
    }

    #[must_use]
    pub fn repertoire(mut self, repertoire: Repertoire) -> Self {
        self.repertoire = repertoire;
        self.repertoire_error = None;
        self
    }

    /// Add one explicit Unicode scalar value to the repertoire (replacing an unrestricted
    /// repertoire on the first call, while keeping any selected packs).
    #[must_use]
    pub fn repertoire_scalar(self, scalar: char) -> Self {
        self.repertoire_scalar_range(scalar, scalar)
    }

    /// Add an inclusive range of Unicode scalar values (`start..=end`) to the repertoire,
    /// sorting and coalescing spans. The first call replaces an unrestricted repertoire; any
    /// selected packs are kept. Eligibility under the builder's edition is checked in
    /// [`Self::build`].
    #[must_use]
    pub fn repertoire_scalar_range(mut self, start: char, end: char) -> Self {
        if self.repertoire_error.is_none() {
            match self.repertoire.clone().with_scalar_range(start, end) {
                Ok(repertoire) => self.repertoire = repertoire,
                Err(error) => self.repertoire_error = Some(error),
            }
        }
        self
    }

    /// Set the inclusive bounds for `unit`. Empty bounds remove the limit.
    #[must_use]
    pub fn limit(mut self, unit: Unit, bounds: LimitBounds) -> Self {
        *self.limits.get_mut(unit) = bounds;
        self
    }

    #[must_use]
    pub const fn bom(mut self, mode: BomMode) -> Self {
        self.bom = mode;
        self
    }

    pub fn build(self) -> Result<Policy, BuildError> {
        if let Some(error) = self.repertoire_error {
            return Err(error);
        }
        let repertoire = self.repertoire;
        if repertoire.pack_set().is_some_and(PackSet::is_empty) {
            return Err(BuildError::EmptyPacks);
        }
        for span in repertoire.scalar_set().iter() {
            if let Some(scalar) = first_ineligible_scalar(self.edition, span) {
                return Err(BuildError::IneligibleRepertoireScalar(scalar));
            }
        }
        for (index, &action) in self.rules.iter().enumerate() {
            let Some(&rule) = RuleId::ALL.get(index) else {
                continue;
            };
            if action == Action::Repair && !rule.descriptor().is_repairable() {
                return Err(BuildError::NoRepair(rule));
            }
        }
        self.limits.validate()?;
        check_repertoire_features(&repertoire)?;
        for (index, &action) in self.rules.iter().enumerate() {
            if action != Action::Permit
                && let Some(&rule) = RuleId::ALL.get(index)
            {
                check_policy_rule_feature(&repertoire, rule)?;
            }
        }
        Policy::from_parts(self.edition, repertoire, self.rules, self.limits, self.bom)
    }
}

#[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
const STATIC_PINNED_LABEL: &str = "tp1:u18.0r1:any:apostrophe-variants@1=repair,blank-substitutes@1=reject,blank@1=reject,controls-except-lf@1=repair,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,hyphen-variants@1=repair,ideographic-space@1=repair,invisibles@1=reject,latin-ligatures@1=repair,line-breaks@1=reject,mixed-script-words@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,outer-whitespace@1=repair,paste-debris@1=repair,private-use@1=reject,repeated-spaces@1=repair,replacement-characters@1=reject,soft-hyphens@1=repair,space-variants@1=repair,styled-alphanumerics@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=repair:bb3d5d19fe6f0ae1";

#[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
const STATIC_PINNED_PROSE: &str = "tp1:u18.0r1:any:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,ideographic-space@1=reject,invisibles@1=reject,line-end-whitespace@1=repair,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject,replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject:27213870038cf134";

#[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
const STATIC_PINNED_SOURCE: &str = "tp1:u18.0r1:any:blank-substitutes@1=reject,bom=strip,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,ideographic-space@1=reject,invisibles@1=reject,nonstandard-separators@1=reject,object-replacements@1=reject,soft-hyphens@1=reject,source-controls@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=reject:50f845e32100b53f";

/// An immutable, compiled policy. Its pinned `tp1:` string ([`Policy::as_str`]) is the whole
/// policy: two policies are equal when their strings are equal.
#[derive(Clone)]
pub struct Policy {
    edition: Edition,
    repertoire: Repertoire,
    rules: RuleTable,
    limits: Limits,
    bom: BomMode,
    plan: CompiledPlan,
    pinned: std::borrow::Cow<'static, str>,
}

impl Policy {
    pub(crate) fn from_parts(
        edition: Edition,
        repertoire: Repertoire,
        rules: RuleTable,
        limits: Limits,
        bom: BomMode,
    ) -> Result<Self, BuildError> {
        Self::from_parts_with_pinned(edition, repertoire, rules, limits, bom, None)
    }

    pub(crate) fn from_parts_with_pinned(
        edition: Edition,
        repertoire: Repertoire,
        rules: RuleTable,
        limits: Limits,
        bom: BomMode,
        known_pinned: Option<&str>,
    ) -> Result<Self, BuildError> {
        #[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
        let static_pinned: Option<&'static str> = if edition == Edition::U18
            && repertoire.is_unrestricted()
            && limits == Limits::default()
        {
            if rules == PresetId::LABEL.table() && bom == PresetId::LABEL.bom() {
                Some(STATIC_PINNED_LABEL)
            } else if rules == PresetId::PROSE.table() && bom == PresetId::PROSE.bom() {
                Some(STATIC_PINNED_PROSE)
            } else if rules == PresetId::SOURCE.table() && bom == PresetId::SOURCE.bom() {
                Some(STATIC_PINNED_SOURCE)
            } else {
                None
            }
        } else {
            None
        };
        #[cfg(not(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data")))]
        let static_pinned: Option<&'static str> = None;

        let (plan, pinned) = CompiledPlan::new_with_pinned(
            edition,
            &repertoire,
            &rules,
            &limits,
            bom,
            static_pinned,
            known_pinned,
        )?;
        Ok(Self {
            edition,
            repertoire,
            rules,
            limits,
            bom,
            plan,
            pinned,
        })
    }

    /// The pinned `tp1:` string.
    pub fn as_str(&self) -> &str {
        &self.pinned
    }

    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// `rule`'s action. A rule the policy does not list permits.
    pub fn action(&self, rule: RuleId) -> Action {
        self.rules
            .get(rule.index())
            .copied()
            .unwrap_or(Action::Permit)
    }

    /// The rules that reject or repair, in ASCII ID order.
    pub fn rules(&self) -> impl Iterator<Item = (RuleId, Action)> + '_ {
        RULES_BY_ID
            .into_iter()
            .map(|rule| (rule, self.action(rule)))
            .filter(|&(_, action)| action != Action::Permit)
    }

    pub const fn repertoire(&self) -> &Repertoire {
        &self.repertoire
    }

    /// The bounds for `unit`, empty when the policy sets none.
    pub const fn limit(&self, unit: Unit) -> LimitBounds {
        self.limits.get(unit)
    }

    pub const fn bom(&self) -> BomMode {
        self.bom
    }

    /// The preset whose expansion equals this policy's rule map exactly, if any. Repertoire,
    /// limits and BOM handling do not matter.
    pub fn preset(&self) -> Option<PresetId> {
        PresetId::ALL
            .iter()
            .copied()
            .find(|preset| preset.table() == self.rules)
    }

    /// The policy with the same definitions (repertoire, rule actions, limits and BOM handling)
    /// under `edition`, with its own pinned string. Another edition's Unicode data can change
    /// decisions, so admit stored values under the new policy before storing its pin. An
    /// [`Edition`] is always an installed one: look up an edition ID with [`Edition::from_id`],
    /// which gives `None` for one this build does not install.
    ///
    /// # Errors
    ///
    /// [`BuildError::AllocationFailed`] when the new pinned string cannot be allocated.
    pub fn with_edition(&self, edition: Edition) -> Result<Self, BuildError> {
        for span in self.repertoire.scalar_set().iter() {
            if let Some(scalar) = first_ineligible_scalar(edition, span) {
                return Err(BuildError::IneligibleRepertoireScalar(scalar));
            }
        }
        Self::from_parts(
            edition,
            self.repertoire.clone(),
            self.rules,
            self.limits,
            self.bom,
        )
    }

    /// Caps for an entry point that admits inputs of at most `max_input_bytes` under this policy:
    /// [`Options::for_max_input`], whose output cap this policy lowers when it repairs nothing,
    /// since every text such an admission produces is then the decoded input, at most one and a
    /// half times as long as UTF-16 bytes. Pass the largest input the entry point accepts, never
    /// the length of the input at hand; an input over it gives
    /// [`OperationError::InputTooLarge`](crate::OperationError::InputTooLarge) without being
    /// read.
    pub fn options_for_input(&self, max_input_bytes: u64) -> Options {
        let options = Options::for_max_input(max_input_bytes);
        if self.rules().any(|(_, action)| action == Action::Repair) {
            return options;
        }
        let input = options.input_bytes();
        options.with_output_bytes(input.saturating_add(input / 2))
    }

    /// A builder that starts from this policy.
    pub fn into_builder(self) -> PolicyBuilder {
        PolicyBuilder {
            edition: self.edition,
            rules: self.rules,
            repertoire: self.repertoire,
            repertoire_error: None,
            limits: self.limits,
            bom: self.bom,
        }
    }

    pub(crate) const fn plan(&self) -> &CompiledPlan {
        &self.plan
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) const fn rules_table(&self) -> RuleTable {
        self.rules
    }

    /// Decide whether this policy accepts `input`, within the operational caps of `options`.
    ///
    /// A pass gives the accepted text, its counts and every repair. A refusal gives every
    /// violation at the first stage that fails: exact counts per subject and the first
    /// [`WITNESSES`](crate::WITNESSES) in order. Neither the caps nor the detail kept change a
    /// decision or the accepted text.
    ///
    /// # Errors
    ///
    /// [`OperationError`](crate::OperationError) when `input` is over the input cap, admission
    /// needs more output or storage than `options` allows, or an allocation fails.
    pub fn admit<'a>(
        &self,
        input: impl Into<Input<'a>>,
        options: &Options,
    ) -> Result<crate::admission::Admission<'a>, crate::OperationError> {
        crate::admission::admit(self, input.into(), options)
    }

    /// Experimental: decide each of `inputs` under this policy within the caps of `options`, one
    /// result per input, in order, each what [`Policy::admit`] gives that input alone: an input
    /// over a cap or refused changes no other input's result. The caps apply to each input, not
    /// to their total. The iterator admits each input as it is reached.
    pub fn admit_many<'a, I>(
        &self,
        inputs: I,
        options: &Options,
    ) -> impl Iterator<Item = Result<crate::admission::Admission<'a>, crate::OperationError>>
    where
        I: IntoIterator,
        I::Item: Into<Input<'a>>,
    {
        inputs
            .into_iter()
            .map(move |input| self.admit(input, options))
    }

    /// Reference unskimmed admission path (`Modes { fast_path: false }`) for differential fuzzing.
    #[doc(hidden)]
    #[cfg(feature = "unstable-fuzz-oracle")]
    pub fn admit_unskimmed<'a>(
        &self,
        input: impl Into<Input<'a>>,
        options: &Options,
    ) -> Result<crate::admission::Admission<'a>, crate::OperationError> {
        crate::admission::admit_with_modes(
            self,
            input.into(),
            options,
            crate::admission::Modes { fast_path: false },
        )
    }
}

impl PartialEq for Policy {
    fn eq(&self, other: &Self) -> bool {
        self.pinned == other.pinned
    }
}

impl Eq for Policy {}

impl Hash for Policy {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.pinned.hash(state);
    }
}

impl fmt::Debug for Policy {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_tuple("Policy").field(&self.pinned).finish()
    }
}

impl fmt::Display for Policy {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.pinned)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn rules_by_id_are_every_rule_in_ascii_order() {
        for pair in RULES_BY_ID.windows(2) {
            if let [a, b] = pair {
                assert!(a.as_str() < b.as_str(), "{a} {b}");
            }
        }
        for rule in RuleId::ALL {
            assert!(RULES_BY_ID.contains(rule));
        }
    }

    #[test]
    fn config_enums_round_trip() {
        assert_eq!(IngressConfig::default().bom, BomMode::Text);
        assert_eq!(
            "strip".parse::<BomMode>(),
            Ok(BomMode::StripEncodedSignature)
        );
        assert_eq!(BomMode::StripEncodedSignature.as_str(), "strip");
        assert_eq!("strip-encoded-signature".parse::<BomMode>(), Err(UnknownId));
        assert_eq!("other".parse::<BomMode>(), Err(UnknownId));
        for action in [Action::Permit, Action::Reject, Action::Repair] {
            assert_eq!(action.as_str().parse::<Action>(), Ok(action));
        }
        assert_eq!("off".parse::<Action>(), Err(UnknownId));
        for preset in PresetId::ALL {
            assert_eq!(preset.as_str().parse::<PresetId>(), Ok(*preset));
        }
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
    #[test]
    fn an_action_replaces_a_preset_rule_and_the_label_follows_the_rule_map() {
        let prose = PolicyBuilder::new(Edition::U18)
            .preset(PresetId::PROSE)
            .repertoire(Repertoire::unrestricted());
        let policy = prose.clone().build().unwrap();
        assert_eq!(policy.preset(), Some(PresetId::PROSE));

        let markdown = prose
            .clone()
            .action(RuleId::LINE_END_WHITESPACE, Action::Reject)
            .build()
            .unwrap();
        assert_eq!(markdown.action(RuleId::LINE_END_WHITESPACE), Action::Reject);
        assert_eq!(markdown.preset(), None);

        let back = markdown
            .into_builder()
            .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
            .build()
            .unwrap();
        assert_eq!(back, policy);
        assert_eq!(back.preset(), Some(PresetId::PROSE));

        let limited = prose
            .limit(
                Unit::Graphemes,
                LimitBounds {
                    min: None,
                    max: Some(80),
                },
            )
            .bom(BomMode::StripEncodedSignature)
            .build()
            .unwrap();
        assert_eq!(limited.preset(), Some(PresetId::PROSE));
        assert_ne!(limited, policy);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn building_starts_unrestricted_and_needs_repairable_rules() {
        let builder = PolicyBuilder::new(Edition::U18);
        assert_eq!(
            builder.clone().build().unwrap().repertoire(),
            &Repertoire::unrestricted()
        );
        assert_eq!(
            builder
                .clone()
                .repertoire(Repertoire::unrestricted())
                .action(RuleId::EMOJI, Action::Repair)
                .build()
                .unwrap_err(),
            BuildError::NoRepair(RuleId::EMOJI)
        );
        assert_eq!(
            builder
                .repertoire(Repertoire::unrestricted())
                .limit(
                    Unit::Bytes,
                    LimitBounds {
                        min: Some(2),
                        max: Some(1),
                    },
                )
                .build()
                .unwrap_err(),
            BuildError::ConflictingLimits(Unit::Bytes)
        );
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
    #[test]
    fn static_preset_pinned_strings_match_format_pinned() {
        let ed = Edition::U18;
        for (preset, expected) in [
            (PresetId::LABEL, STATIC_PINNED_LABEL),
            (PresetId::PROSE, STATIC_PINNED_PROSE),
            (PresetId::SOURCE, STATIC_PINNED_SOURCE),
        ] {
            let formatted = crate::policy_string::format_pinned(
                ed,
                &Repertoire::unrestricted(),
                &preset.table(),
                &Limits::default(),
                preset.bom(),
            )
            .unwrap();
            assert_eq!(formatted, expected, "preset {}", preset.as_str());
        }
    }
}
