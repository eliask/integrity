//! Inspection: what a text contains under one edition, counted over the strictly decoded
//! original with no repairs and no policy, so a count says what the text contains, never what a
//! policy would decide.
//!
//! [`inspect`] takes an [`InspectionRequest`]: the edition, the features to count and the detail
//! to keep. A rule feature counts every completed match of that rule's matcher; overlapping rules
//! each count their own matches. Each feature has a stable ID, which [`Vocabulary`] lists with
//! its counting unit.
//!
//! The vocabulary, counting units and identifiers are experimental ([`INSPECTION_FORMAT`]) until
//! the counting and completeness contracts have been exercised on real corpora.
//! [`Vocabulary::feature_digest`] identifies the exact vocabulary, so a consumer trained on one
//! edition's features cannot silently read another's.

use std::collections::BinaryHeap;
use std::fmt;

use crate::Edition;
use bounded_unicode::{GeneralCategory, RawScript, ScriptExtensions};

use crate::accounting::Accounting;
use crate::admission::{DECODED_SOURCE, Detail, IngressInfo, ORIGINAL_SOURCE, measure};
use crate::execution::{StorageAccount, grow_tracked_vec};
use crate::ingress::{IngressDecode, decode_ingress};
use crate::json::{JcsObject, JcsValue};
use crate::location::IngressMap;
use crate::matchers::{self, Event, Matcher};
use crate::policy::check_rule_feature;
use crate::profile::repertoire;
use crate::sha256::{hex_digest, sha256};
use crate::{
    BuildError, Class, Classes, Counts, EncodingFailure, Exhaustion, IngressConfig, Input,
    MatchKind, OperationError, Options, PackId, PackSet, RuleId, Span,
};

pub use crate::matchers::InvisibleExemption;

/// Format tag for the experimental vocabulary, manifest and result conventions.
pub const INSPECTION_FORMAT: &str = "inspection-experimental-1";

/// Domain separator hashed before the canonical feature manifest.
pub const FEATURE_DIGEST_DOMAIN: &[u8] = b"text-policy-inspection-features-experimental-1\0";

/// What one feature counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FeatureKind {
    /// Scalars with this `General_Category`.
    GeneralCategory(GeneralCategory),
    /// Scalars in an inspection [`Class`] that is not a `General_Category` value: a binary UCD
    /// property such as `White_Space`, or one of the fixed tag scalar sets.
    Class(Class),
    /// Scalars whose raw `Script` is this value, including `Zyyy`, `Zinh` and `Zzzz`.
    Script(RawScript),
    /// Scalars whose `Script_Extensions` contain this script. A scalar counts once under each
    /// script of its value, so these counts can sum to more than the scalar count.
    ScriptExtension(RawScript),
    /// Completed matches of the rule's matcher against the original text.
    Rule(RuleId),
    /// Completed matches of the repertoire matcher with exactly this pack selected.
    Repertoire(PackId),
    /// Format or default-ignorable scalars that `invisibles@1` passes because of their context.
    InvisiblesExemption(InvisibleExemption),
}

/// The unit a feature counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CountUnit {
    /// One per scalar with the property.
    Scalar,
    /// One per completed match, whose extent the matcher defines.
    Occurrence,
}

impl CountUnit {
    pub const fn id(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::Occurrence => "occurrence",
        }
    }
}

impl fmt::Display for CountUnit {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.id())
    }
}

impl FeatureKind {
    /// Unit of counting.
    pub const fn unit(self) -> CountUnit {
        match self {
            Self::Rule(_) | Self::Repertoire(_) => CountUnit::Occurrence,
            Self::GeneralCategory(_)
            | Self::Class(_)
            | Self::Script(_)
            | Self::ScriptExtension(_)
            | Self::InvisiblesExemption(_) => CountUnit::Scalar,
        }
    }

    /// Whether inspection reports where each occurrence of this feature is.
    pub const fn has_occurrences(self) -> bool {
        matches!(
            self,
            Self::Rule(_) | Self::Repertoire(_) | Self::InvisiblesExemption(_)
        )
    }
}

/// The stable identifier of a feature, such as `prop/gc/Cf@1`, `script/scx/Thai@1`,
/// `rule/invisibles@1` or `exempt/invisibles@1/joining-zwnj`.
impl fmt::Display for FeatureKind {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::GeneralCategory(gc) => write!(out, "prop/gc/{}@1", gc.code()),
            Self::Class(class) => out.write_str(class_feature_id(class).unwrap_or(class.name())),
            Self::Script(script) => write!(out, "script/sc/{}@1", script.code()),
            Self::ScriptExtension(script) => write!(out, "script/scx/{}@1", script.code()),
            Self::Rule(rule) => write!(out, "rule/{}", rule.as_str()),
            Self::Repertoire(pack) => write!(out, "repertoire/{}", pack.as_str()),
            Self::InvisiblesExemption(exemption) => write!(
                out,
                "exempt/{}/{}",
                RuleId::INVISIBLES_V1.as_str(),
                exemption.id()
            ),
        }
    }
}

/// The identifier of a class feature, or `None` for a class that equals a `General_Category`
/// value (`Cc`, `Cf`, `Co`) or is derived from two features. `Class::Unassigned` is `Cn` without
/// noncharacters: `prop/gc/Cn@1` minus `prop/Noncharacter_Code_Point@1`.
const fn class_feature_id(class: Class) -> Option<&'static str> {
    match class {
        Class::Control | Class::Format | Class::PrivateUse | Class::Unassigned => None,
        Class::Noncharacter => Some("prop/Noncharacter_Code_Point@1"),
        Class::WhiteSpace => Some("prop/White_Space@1"),
        Class::BidiControl => Some("prop/Bidi_Control@1"),
        Class::JoinControl => Some("prop/Join_Control@1"),
        Class::VariationSelector => Some("prop/Variation_Selector@1"),
        Class::DefaultIgnorable => Some("prop/Default_Ignorable_Code_Point@1"),
        Class::TagPayload => Some("scalar/tag-payload@1"),
        Class::LanguageTag => Some("scalar/language-tag@1"),
        Class::CancelTag => Some("scalar/cancel-tag@1"),
    }
}

impl InvisibleExemption {
    const fn index(self) -> usize {
        match self {
            Self::ViramaJoiner => 0,
            Self::JoiningZwnj => 1,
            Self::WordBreakZwsp => 2,
            Self::RegisteredVariation => 3,
            Self::EmojiSequence => 4,
        }
    }
}

/// One feature of the vocabulary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feature {
    kind: FeatureKind,
    id: String,
}

impl Feature {
    /// Stable identifier, such as `prop/gc/Cf@1`, `script/scx/Thai@1` or `rule/invisibles@1`.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub const fn kind(&self) -> FeatureKind {
        self.kind
    }

    pub const fn unit(&self) -> CountUnit {
        self.kind.unit()
    }
}

/// A feature this build cannot observe, with the build feature or data it lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnavailableFeature {
    id: String,
    missing: &'static str,
}

impl UnavailableFeature {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The missing Cargo feature or data, such as `emoji-data`.
    pub const fn missing(&self) -> &'static str {
        self.missing
    }
}

/// The features of one edition in a fixed order, with their IDs, the features this build cannot
/// observe, and the canonical manifest and digest that identify the vocabulary.
#[derive(Clone, Debug)]
pub struct Vocabulary {
    edition: Edition,
    features: Vec<Feature>,
    unavailable: Vec<UnavailableFeature>,
    manifest: String,
    digest: String,
}

impl Vocabulary {
    /// The vocabulary of `edition`. Rules and packs this build cannot run are listed in
    /// [`Vocabulary::unavailable`] and never counted.
    ///
    /// # Errors
    ///
    /// [`BuildError::FeatureDisabled`] when the edition lacks the `anatomy` tables that
    /// `General_Category` and `Script` facts need.
    pub fn new(edition: Edition) -> Result<Self, BuildError> {
        let layout = Layout::new(edition)?;
        let features: Vec<Feature> = layout
            .kinds()
            .map(|kind| Feature {
                kind,
                id: kind.to_string(),
            })
            .collect();
        let mut unavailable = Vec::new();
        for &rule in RuleId::ALL {
            if let Err(error) = check_rule_feature(rule) {
                unavailable.push(UnavailableFeature {
                    id: FeatureKind::Rule(rule).to_string(),
                    missing: missing(error),
                });
            }
        }
        for &pack in PackId::ALL {
            if let Err(error) = repertoire::check_pack_feature(pack) {
                unavailable.push(UnavailableFeature {
                    id: FeatureKind::Repertoire(pack).to_string(),
                    missing: missing(error),
                });
            }
        }
        if let Err(error) = check_rule_feature(RuleId::INVISIBLES_V1) {
            for exemption in InvisibleExemption::ALL {
                unavailable.push(UnavailableFeature {
                    id: FeatureKind::InvisiblesExemption(exemption).to_string(),
                    missing: missing(error),
                });
            }
        }
        let manifest = manifest_json(edition, &features, &unavailable);
        let mut hashed = FEATURE_DIGEST_DOMAIN.to_vec();
        hashed.extend_from_slice(manifest.as_bytes());
        let digest = hex_digest(&sha256(&hashed));
        Ok(Self {
            edition,
            features,
            unavailable,
            manifest,
            digest,
        })
    }

    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// The features in vocabulary order: the order of [`Inspection::features`] when every
    /// feature is selected.
    pub fn features(&self) -> &[Feature] {
        &self.features
    }

    /// Features of the full vocabulary that this build cannot observe.
    pub fn unavailable(&self) -> &[UnavailableFeature] {
        &self.unavailable
    }

    /// Index of the feature with identifier `id`.
    pub fn feature_index(&self, id: &str) -> Option<usize> {
        self.features.iter().position(|feature| feature.id == id)
    }

    /// Canonical JSON (RFC 8785) of the format, edition, ordered features with their units, and
    /// unavailable features.
    pub fn manifest_json(&self) -> &str {
        &self.manifest
    }

    /// SHA-256 hex digest of [`FEATURE_DIGEST_DOMAIN`] followed by the canonical manifest.
    pub fn feature_digest(&self) -> &str {
        &self.digest
    }
}

fn missing(error: BuildError) -> &'static str {
    error
        .disabled_feature()
        .map_or("unknown", |(feature, _)| feature)
}

/// Which features an inspection counts. Scalar properties and scripts are always counted; rules
/// and packs only when selected, since each runs a matcher over the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureSelection {
    rules: [bool; RuleId::ALL.len()],
    packs: bool,
}

impl FeatureSelection {
    /// Every feature of the vocabulary.
    pub const ALL: Self = Self {
        rules: [true; RuleId::ALL.len()],
        packs: true,
    };

    /// Scalar properties and scripts only, with no matcher.
    pub const PROPERTIES: Self = Self {
        rules: [false; RuleId::ALL.len()],
        packs: false,
    };

    /// Also count `rule`'s matches, and for `invisibles@1` its exemptions.
    #[must_use]
    pub fn with_rule(mut self, rule: RuleId) -> Self {
        if let Some(slot) = self.rules.get_mut(rule.index()) {
            *slot = true;
        }
        self
    }

    /// Count each pack's repertoire matches, or not.
    #[must_use]
    pub const fn with_packs(mut self, packs: bool) -> Self {
        self.packs = packs;
        self
    }

    /// Whether `rule`'s matches are counted.
    pub fn has_rule(&self, rule: RuleId) -> bool {
        self.rules.get(rule.index()).copied().unwrap_or(false)
    }

    /// Whether the pack features are counted.
    pub const fn has_packs(&self) -> bool {
        self.packs
    }

    /// Whether the feature of `kind` is counted.
    pub fn contains(&self, kind: FeatureKind) -> bool {
        match kind {
            FeatureKind::Rule(rule) => self.has_rule(rule),
            FeatureKind::Repertoire(_) => self.packs,
            FeatureKind::InvisiblesExemption(_) => self.has_rule(RuleId::INVISIBLES_V1),
            _ => true,
        }
    }
}

/// The detail an inspection keeps besides its counts. Counts never depend on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailRequest {
    /// Occurrences kept in all: the first by feature in vocabulary order, then by location.
    pub occurrences: usize,
    /// Occurrences kept per feature.
    pub occurrences_per_feature: usize,
    /// Characters with an inspection [`Class`] kept, in text order.
    pub characters: usize,
    /// Leave U+0020 SPACE and U+000A LINE FEED out of the characters.
    pub skip_plain_whitespace: bool,
    /// Distinct scalars listed under their `Script_Extensions` value in [`Inspection::scripts`],
    /// in all, lowest code point first. Zero lists none, and [`ScriptCount::characters`] is then
    /// `None`.
    pub script_characters: usize,
}

impl DetailRequest {
    /// Counts only.
    pub const NONE: Self = Self {
        occurrences: 0,
        occurrences_per_feature: 0,
        characters: 0,
        skip_plain_whitespace: false,
        script_characters: 0,
    };
}

/// What [`inspect`] counts and keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InspectionRequest {
    /// The edition whose data defines every feature.
    pub edition: Edition,
    pub features: FeatureSelection,
    pub detail: DetailRequest,
}

impl InspectionRequest {
    /// Every feature of `edition`, with no detail.
    pub const fn new(edition: Edition) -> Self {
        Self {
            edition,
            features: FeatureSelection::ALL,
            detail: DetailRequest::NONE,
        }
    }
}

/// The count of one feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureCount {
    kind: FeatureKind,
    count: u64,
}

impl FeatureCount {
    pub const fn kind(&self) -> FeatureKind {
        self.kind
    }

    pub const fn count(&self) -> u64 {
        self.count
    }
}

/// One occurrence of a rule, a pack or an exemption, located in the original input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occurrence {
    feature: FeatureKind,
    kind: Option<MatchKind>,
    location: Span,
}

impl Occurrence {
    /// The feature it counts under.
    pub const fn feature(&self) -> FeatureKind {
        self.feature
    }

    /// What a rule or pack matched; `None` for an exemption.
    pub const fn kind(&self) -> Option<MatchKind> {
        self.kind
    }

    /// Where in the original input, in its units: bytes, or UTF-16 code units for native UTF-16.
    pub const fn location(&self) -> Span {
        self.location
    }
}

/// A character with an inspection [`Class`], located in the original input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharacterInfo {
    scalar: char,
    classes: Classes,
    location: Span,
}

impl CharacterInfo {
    pub const fn scalar(&self) -> char {
        self.scalar
    }

    pub const fn classes(&self) -> Classes {
        self.classes
    }

    /// Where in the original input, in its units.
    pub const fn location(&self) -> Span {
        self.location
    }
}

/// The scalars of a text that have one `Script_Extensions` value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptCount {
    scripts: ScriptExtensions,
    scalars: u64,
    characters: Option<Detail<char>>,
}

impl ScriptCount {
    /// The value: one script, or several for a character that writing systems share, such as
    /// the Arabic comma, which Arabic, Syriac, Thaana and four other scripts use.
    pub const fn scripts(&self) -> ScriptExtensions {
        self.scripts
    }

    /// How many scalars of the text have this value.
    pub const fn scalars(&self) -> u64 {
        self.scalars
    }

    /// The distinct scalars with this value, lowest first, when the request listed them
    /// ([`DetailRequest::script_characters`]). The total counts every distinct scalar with this
    /// value; the items kept are those among the lowest `script_characters` distinct scalars of
    /// the whole text.
    pub const fn characters(&self) -> Option<&Detail<char>> {
        self.characters.as_ref()
    }
}

/// What one text contains, counted over its decoded original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    edition: Edition,
    ingress: IngressInfo,
    counts: Counts,
    features: Vec<FeatureCount>,
    scripts: Vec<ScriptCount>,
    occurrences: Detail<Occurrence>,
    characters: Detail<CharacterInfo>,
}

impl Inspection {
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// The input's encoding, offset unit and any consumed byte-order mark.
    pub const fn ingress(&self) -> &IngressInfo {
        &self.ingress
    }

    /// Lengths of the decoded text in the four units.
    pub const fn counts(&self) -> &Counts {
        &self.counts
    }

    /// The count of every selected feature this build can observe, zero included, in vocabulary
    /// order.
    pub fn features(&self) -> &[FeatureCount] {
        &self.features
    }

    /// One entry per distinct `Script_Extensions` value, most scalars first, then in script code
    /// order. Each scalar counts once, under its whole value: the Arabic comma counts under the
    /// seven scripts that use it together, never once under each. Common (`Zyyy`), Inherited
    /// (`Zinh`) and Unknown (`Zzzz`) scalars are not counted, and many combining accents are not
    /// Inherited: the acute accent counts under the eight scripts that use it.
    pub fn scripts(&self) -> &[ScriptCount] {
        &self.scripts
    }

    /// Occurrences of the selected rules, packs and exemptions, by feature in vocabulary order
    /// and then by location.
    pub const fn occurrences(&self) -> &Detail<Occurrence> {
        &self.occurrences
    }

    /// Characters with an inspection class, in text order.
    pub const fn characters(&self) -> &Detail<CharacterInfo> {
        &self.characters
    }
}

/// Outcome of [`inspect`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum InspectionOutcome {
    /// Every selected feature was counted.
    Complete(Inspection),
    /// The input is not valid in its declared encoding; nothing was counted.
    InvalidEncoding(EncodingFailure),
}

/// Count what `input` contains under `request.edition`, within `options`.
///
/// `options` caps the input, the decoded text and the storage of the counts. The detail kept is
/// bounded by `request.detail` instead: a feature with more occurrences keeps its exact count
/// and marks its detail truncated.
///
/// # Errors
///
/// [`OperationError`] when `input` is over the input cap, the decoded text or the counts need
/// more output or storage than `options` allows, an allocation fails, or the edition lacks the
/// `anatomy` tables.
pub fn inspect<'a>(
    input: impl Into<Input<'a>>,
    request: &InspectionRequest,
    options: &Options,
) -> Result<InspectionOutcome, OperationError> {
    let input = input.into();
    options.admit_input(input)?;
    let layout = Layout::new(request.edition).map_err(|_| OperationError::Internal)?;
    let mut storage = StorageAccount::new(options.storage_bytes());
    let mut acct = Accounting::new(Some(&mut storage));
    let (text, map, signature) = match decode_ingress(
        input,
        IngressConfig::default(),
        ORIGINAL_SOURCE,
        DECODED_SOURCE,
        options.output_bytes(),
        &mut acct,
    ) {
        IngressDecode::Decoded(decoded) => decoded.into_parts(),
        IngressDecode::InvalidEncoding(failure) => {
            return Ok(InspectionOutcome::InvalidEncoding(failure));
        }
        IngressDecode::Failed(ex) => return Err(options.error(ex)),
    };
    let run = Run {
        layout: &layout,
        request,
        map: &map,
    };
    run.count(&text, IngressInfo::of(input, signature), &mut acct)
        .map(InspectionOutcome::Complete)
        .map_err(|ex| options.error(ex))
}

/// Where each feature of an edition's vocabulary sits.
struct Layout {
    edition: Edition,
    /// Feature index per `GeneralCategory` discriminant.
    general_categories: [Option<usize>; 30],
    /// Each class with a feature of its own, in class order.
    classes: [Option<(Class, usize)>; Class::ALL.len()],
    /// `Script` features start at `script_base` and `Script_Extensions` features at
    /// `extension_base`, each in the edition's script order.
    script_base: usize,
    extension_base: usize,
    /// Each rule and pack this build can run, in catalogue order.
    rules: [Option<(RuleId, usize)>; RuleId::ALL.len()],
    packs: [Option<(PackId, usize)>; PackId::ALL.len()],
    exemptions: [Option<usize>; 5],
    len: usize,
}

impl Layout {
    fn new(edition: Edition) -> Result<Self, BuildError> {
        if !edition.has_anatomy() {
            return Err(BuildError::FeatureDisabled {
                feature: "anatomy",
                id: edition.id(),
            });
        }
        let mut len = 0;
        let mut general_categories = [None; 30];
        for gc in GeneralCategory::ALL {
            // No scalar value is a surrogate code point.
            if gc == GeneralCategory::Cs {
                continue;
            }
            if let Some(slot) = general_categories.get_mut(usize::from(gc as u8)) {
                *slot = Some(len);
            }
            len += 1;
        }
        // Inspection lays out the vocabulary on every call, so the layout allocates nothing.
        let mut classes = [None; Class::ALL.len()];
        for (slot, class) in classes.iter_mut().zip(Class::ALL) {
            if class_feature_id(class).is_some() {
                *slot = Some((class, len));
                len += 1;
            }
        }
        let scripts = edition.raw_scripts().count();
        let script_base = len;
        len += scripts;
        let extension_base = len;
        len += scripts;
        let mut rules = [None; RuleId::ALL.len()];
        for (slot, &rule) in rules.iter_mut().zip(RuleId::ALL) {
            if check_rule_feature(rule).is_ok() {
                *slot = Some((rule, len));
                len += 1;
            }
        }
        let mut packs = [None; PackId::ALL.len()];
        for (slot, &pack) in packs.iter_mut().zip(PackId::ALL) {
            if repertoire::check_pack_feature(pack).is_ok() {
                *slot = Some((pack, len));
                len += 1;
            }
        }
        let mut exemptions = [None; 5];
        if check_rule_feature(RuleId::INVISIBLES_V1).is_ok() {
            for exemption in InvisibleExemption::ALL {
                if let Some(slot) = exemptions.get_mut(exemption.index()) {
                    *slot = Some(len);
                }
                len += 1;
            }
        }
        Ok(Self {
            edition,
            general_categories,
            classes,
            script_base,
            extension_base,
            rules,
            packs,
            exemptions,
            len,
        })
    }

    /// Every feature in vocabulary order.
    fn kinds(&self) -> impl Iterator<Item = FeatureKind> + '_ {
        let categories = GeneralCategory::ALL
            .into_iter()
            .filter(|&gc| gc != GeneralCategory::Cs)
            .map(FeatureKind::GeneralCategory);
        let classes = self
            .classes
            .iter()
            .flatten()
            .map(|&(class, _)| FeatureKind::Class(class));
        let scripts = self.edition.raw_scripts().map(FeatureKind::Script);
        let extensions = self.edition.raw_scripts().map(FeatureKind::ScriptExtension);
        let rules = self
            .rules
            .iter()
            .flatten()
            .map(|&(rule, _)| FeatureKind::Rule(rule));
        let packs = self
            .packs
            .iter()
            .flatten()
            .map(|&(pack, _)| FeatureKind::Repertoire(pack));
        let exemptions = InvisibleExemption::ALL
            .into_iter()
            .filter(|exemption| {
                self.exemptions
                    .get(exemption.index())
                    .copied()
                    .flatten()
                    .is_some()
            })
            .map(FeatureKind::InvisiblesExemption);
        categories
            .chain(classes)
            .chain(scripts)
            .chain(extensions)
            .chain(rules)
            .chain(packs)
            .chain(exemptions)
    }
}

struct Run<'r> {
    layout: &'r Layout,
    request: &'r InspectionRequest,
    map: &'r IngressMap,
}

impl Run<'_> {
    fn count(
        &self,
        text: &str,
        ingress: IngressInfo,
        acct: &mut Accounting<'_>,
    ) -> Result<Inspection, Exhaustion> {
        let layout = self.layout;
        let edition = layout.edition;
        let detail = self.request.detail;
        let mut counts = Vec::new();
        let mut counts_cap = 0usize;
        acct.reserve_tracked_vec(&mut counts, &mut counts_cap, layout.len, false)?;
        counts.resize(layout.len, 0u64);
        let mut characters = Collected::new(detail.characters);
        for (offset, scalar) in text.char_indices() {
            self.count_scalar_features(scalar, &mut counts)?;
            if detail.skip_plain_whitespace && matches!(scalar, ' ' | '\n') {
                continue;
            }
            let classes = edition.classes(scalar);
            if !classes.is_empty() {
                characters.push(|| {
                    Ok(CharacterInfo {
                        scalar,
                        classes,
                        location: self.locate(offset..offset + scalar.len_utf8())?,
                    })
                })?;
            }
        }
        let mut occurrences = Occurrences {
            counts,
            kept: BinaryHeap::new(),
            total: 0,
            per_feature: detail.occurrences_per_feature,
            all: detail.occurrences,
        };
        let features = self.request.features;
        for &(rule, index) in layout.rules.iter().flatten() {
            if features.has_rule(rule) {
                self.count_matches(
                    text,
                    Matcher::Rule(rule),
                    FeatureKind::Rule(rule),
                    index,
                    &mut occurrences,
                    acct,
                )?;
            }
        }
        if features.has_packs() {
            for &(pack, index) in layout.packs.iter().flatten() {
                let packs = PackSet::single(pack);
                self.count_matches(
                    text,
                    Matcher::Repertoire(&packs),
                    FeatureKind::Repertoire(pack),
                    index,
                    &mut occurrences,
                    acct,
                )?;
            }
        }
        let Occurrences {
            counts,
            kept,
            total,
            ..
        } = occurrences;
        let mut kept = kept.into_vec();
        // Occurrences with equal keys are equal, so the unstable sort, which allocates nothing,
        // gives the one order.
        kept.sort_unstable_by_key(|kept| {
            (
                kept.feature,
                kept.occurrence.location.start(),
                kept.occurrence.location.end(),
            )
        });
        let mut items = Vec::new();
        items
            .try_reserve_exact(kept.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        items.extend(kept.into_iter().map(|kept| kept.occurrence));
        let occurrences = Detail::new(items, total);
        let mut feature_counts = Vec::new();
        let mut feature_counts_cap = 0usize;
        acct.reserve_tracked_vec(
            &mut feature_counts,
            &mut feature_counts_cap,
            layout.len,
            false,
        )?;
        for (kind, count) in layout.kinds().zip(counts) {
            if features.contains(kind) {
                feature_counts.push(FeatureCount { kind, count });
            }
        }
        let scripts = count_scripts(edition, text, detail.script_characters, acct)?;
        Ok(Inspection {
            edition,
            ingress,
            counts: measure(edition, text),
            features: feature_counts,
            scripts,
            occurrences,
            characters: characters.finish(),
        })
    }

    /// The original location of `range` in the decoded text.
    fn locate(&self, range: std::ops::Range<usize>) -> Result<Span, Exhaustion> {
        let (Ok(start), Ok(end)) = (u64::try_from(range.start), u64::try_from(range.end)) else {
            return Err(Exhaustion::Internal);
        };
        self.map
            .map_decoded_range_backward(start, end)
            .map(|(span, _)| span)
            .ok_or(Exhaustion::Internal)
    }

    /// Count the scalar features of `scalar`: its category, classes, script and script
    /// extensions.
    fn count_scalar_features(&self, scalar: char, counts: &mut [u64]) -> Result<(), Exhaustion> {
        let layout = self.layout;
        let edition = layout.edition;
        let gc = edition
            .general_category(scalar)
            .ok_or(Exhaustion::Internal)?;
        let category = layout
            .general_categories
            .get(usize::from(gc as u8))
            .copied()
            .flatten()
            .ok_or(Exhaustion::Internal)?;
        bump(counts, category)?;
        let classes = edition.classes(scalar);
        for &(class, index) in layout.classes.iter().flatten() {
            if classes.contains(class) {
                bump(counts, index)?;
            }
        }
        let script = edition.raw_script(scalar).ok_or(Exhaustion::Internal)?;
        bump(counts, script.index() + layout.script_base)?;
        let extensions = edition
            .script_extensions(scalar)
            .ok_or(Exhaustion::Internal)?;
        for extension in extensions.iter() {
            bump(counts, extension.index() + layout.extension_base)?;
        }
        Ok(())
    }

    /// Count each occurrence `matcher` reports under the feature at `index`, and each exemption
    /// it names under that exemption's feature.
    fn count_matches(
        &self,
        text: &str,
        matcher: Matcher<'_>,
        feature: FeatureKind,
        index: usize,
        occurrences: &mut Occurrences,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let layout = self.layout;
        matchers::run(layout.edition, text, matcher, acct, |event, _| {
            match event {
                Event::Complete { span, kind, .. } => {
                    occurrences.record(index, || {
                        Ok(Occurrence {
                            feature,
                            kind: Some(kind),
                            location: self.locate(span)?,
                        })
                    })?;
                }
                Event::Exempt { span, exemption } => {
                    let exempt = layout
                        .exemptions
                        .get(exemption.index())
                        .copied()
                        .flatten()
                        .ok_or(Exhaustion::Internal)?;
                    occurrences.record(exempt, || {
                        Ok(Occurrence {
                            feature: FeatureKind::InvisiblesExemption(exemption),
                            kind: None,
                            location: self.locate(span)?,
                        })
                    })?;
                }
            }
            Ok(())
        })?;
        Ok(())
    }
}

fn bump(counts: &mut [u64], index: usize) -> Result<(), Exhaustion> {
    let count = counts.get_mut(index).ok_or(Exhaustion::Internal)?;
    *count = count.checked_add(1).ok_or(Exhaustion::Internal)?;
    Ok(())
}

/// The counts of every feature and the occurrences kept. Kept occurrences are detail: they draw
/// on no storage cap.
struct Occurrences {
    counts: Vec<u64>,
    /// The first `all` occurrences by feature and then by report, the last of them on top.
    kept: BinaryHeap<Kept>,
    total: u64,
    per_feature: usize,
    all: usize,
}

/// A kept occurrence, ordered by its feature's place in the vocabulary and then by when its
/// matcher reported it. Each matcher reports in text order, but `invisibles@1` reports the
/// exemptions, which come last in the vocabulary, during its own run.
struct Kept {
    feature: usize,
    report: u64,
    occurrence: Occurrence,
}

impl Kept {
    const fn key(&self) -> (usize, u64) {
        (self.feature, self.report)
    }
}

impl PartialEq for Kept {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Kept {}

impl PartialOrd for Kept {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Kept {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.key().cmp(&other.key())
    }
}

impl Occurrences {
    /// Count an occurrence of the feature at `feature`. Keep it if it is among the first
    /// `per_feature` of its feature and the first `all` of the inspection, by feature and then
    /// by text order, whatever order the features are reported in.
    fn record(
        &mut self,
        feature: usize,
        occurrence: impl FnOnce() -> Result<Occurrence, Exhaustion>,
    ) -> Result<(), Exhaustion> {
        let count = self
            .counts
            .get(feature)
            .copied()
            .ok_or(Exhaustion::Internal)?;
        bump(&mut self.counts, feature)?;
        let report = self.total;
        self.total = self.total.saturating_add(1);
        if count >= u64::try_from(self.per_feature).unwrap_or(u64::MAX) || self.all == 0 {
            return Ok(());
        }
        if self.kept.len() >= self.all {
            match self.kept.peek() {
                Some(last) if (feature, report) < last.key() => {
                    self.kept.pop();
                }
                _ => return Ok(()),
            }
        } else {
            self.kept
                .try_reserve(1)
                .map_err(|_| Exhaustion::AllocationFailed)?;
        }
        self.kept.push(Kept {
            feature,
            report,
            occurrence: occurrence()?,
        });
        Ok(())
    }
}

/// Detail kept up to a count. It draws on no storage cap.
struct Collected<T> {
    items: Vec<T>,
    cap: usize,
    limit: usize,
    total: u64,
}

impl<T> Collected<T> {
    const fn new(limit: usize) -> Self {
        Self {
            items: Vec::new(),
            cap: 0,
            limit,
            total: 0,
        }
    }

    fn push(&mut self, item: impl FnOnce() -> Result<T, Exhaustion>) -> Result<(), Exhaustion> {
        self.total = self.total.saturating_add(1);
        if self.items.len() >= self.limit {
            return Ok(());
        }
        let needed = self
            .items
            .len()
            .checked_add(1)
            .ok_or(Exhaustion::Internal)?;
        if needed > self.cap {
            grow_tracked_vec(&mut self.items, &mut self.cap, needed, true, None)
                .map_err(Accounting::map_storage_fail)?;
        }
        self.items.push(item()?);
        Ok(())
    }

    fn finish(self) -> Detail<T> {
        Detail::new(self.items, self.total)
    }
}

/// One entry per distinct `Script_Extensions` value of `text`, most scalars first. With `listed`
/// above zero, each entry also lists its distinct scalars, keeping the lowest `listed` of the
/// whole text.
pub(crate) fn count_scripts(
    edition: Edition,
    text: &str,
    listed: usize,
    acct: &mut Accounting<'_>,
) -> Result<Vec<ScriptCount>, Exhaustion> {
    // Kept sorted by value while counting, so each scalar costs one binary search.
    let mut counts: Vec<ScriptCount> = Vec::new();
    let mut requested_cap = 0usize;
    // Every scalar with a script, sorted and deduplicated each time the list fills. It grows only
    // when that leaves it at least half full, so it holds at most four times the distinct
    // scalars and each scalar costs O(log n) on average.
    let mut distinct: Vec<char> = Vec::new();
    let mut distinct_cap = 0usize;
    for scalar in text.chars() {
        let scripts = edition
            .script_extensions(scalar)
            .ok_or(Exhaustion::Internal)?;
        let mut values = scripts.iter();
        if let (Some(only), None) = (values.next(), values.next())
            && (only.is_common() || only.is_inherited() || only.is_unknown())
        {
            continue;
        }
        match counts.binary_search_by(|entry| entry.scripts.cmp(&scripts)) {
            Ok(index) => {
                let entry = counts.get_mut(index).ok_or(Exhaustion::Internal)?;
                entry.scalars = entry.scalars.saturating_add(1);
            }
            Err(index) => {
                acct.reserve_tracked_vec(&mut counts, &mut requested_cap, 1, true)?;
                counts.insert(
                    index,
                    ScriptCount {
                        scripts,
                        scalars: 1,
                        characters: None,
                    },
                );
            }
        }
        if listed > 0 {
            if distinct.len() == distinct_cap {
                distinct.sort_unstable();
                distinct.dedup();
                if distinct.len().saturating_mul(2) >= distinct_cap {
                    let room = distinct_cap - distinct.len() + 1;
                    acct.reserve_tracked_vec(&mut distinct, &mut distinct_cap, room, true)?;
                }
            }
            distinct.push(scalar);
        }
    }
    if listed > 0 {
        distinct.sort_unstable();
        distinct.dedup();
        // The lists are detail: the request's count bounds them, not the storage cap.
        let mut lists: Vec<(Vec<char>, u64)> = Vec::new();
        lists
            .try_reserve_exact(counts.len())
            .map_err(|_| Exhaustion::AllocationFailed)?;
        lists.resize_with(counts.len(), || (Vec::new(), 0));
        for (kept, &scalar) in distinct.iter().enumerate() {
            let scripts = edition
                .script_extensions(scalar)
                .ok_or(Exhaustion::Internal)?;
            let index = counts
                .binary_search_by(|entry| entry.scripts.cmp(&scripts))
                .map_err(|_| Exhaustion::Internal)?;
            let (items, total) = lists.get_mut(index).ok_or(Exhaustion::Internal)?;
            *total = total.saturating_add(1);
            if kept < listed {
                items
                    .try_reserve(1)
                    .map_err(|_| Exhaustion::AllocationFailed)?;
                items.push(scalar);
            }
        }
        acct.release_tracked_vec(&mut distinct, &mut distinct_cap);
        for (entry, (items, total)) in counts.iter_mut().zip(lists) {
            entry.characters = Some(Detail::new(items, total));
        }
    }
    // Values are distinct, so this order is total.
    counts.sort_unstable_by(|a, b| {
        b.scalars
            .cmp(&a.scalars)
            .then_with(|| a.scripts.cmp(&b.scripts))
    });
    Ok(counts)
}

fn manifest_json(
    edition: Edition,
    features: &[Feature],
    unavailable: &[UnavailableFeature],
) -> String {
    fn object(entries: &[(&str, JcsValue)]) -> JcsValue {
        let mut object = JcsObject::new();
        for (key, value) in entries {
            // Keys are distinct literals.
            let _ = object.insert_unique((*key).to_owned(), value.clone());
        }
        JcsValue::Object(object)
    }
    let string = |value: &str| JcsValue::String(value.to_owned());
    let features = features
        .iter()
        .map(|feature| {
            object(&[
                ("id", string(&feature.id)),
                ("unit", string(feature.unit().id())),
            ])
        })
        .collect();
    let unavailable = unavailable
        .iter()
        .map(|feature| {
            object(&[
                ("id", string(&feature.id)),
                ("missing", string(feature.missing)),
            ])
        })
        .collect();
    object(&[
        ("format", string(INSPECTION_FORMAT)),
        (
            "edition",
            object(&[
                ("id", string(edition.id())),
                ("digest", string(edition.digest())),
            ]),
        ),
        ("semantics", string("core@1")),
        ("stage", string("decoded-original")),
        ("ingress", string("strict")),
        ("span_unit", string("utf8-bytes")),
        ("features", JcsValue::Array(features)),
        ("unavailable", JcsValue::Array(unavailable)),
    ])
    .to_canonical_string()
}
