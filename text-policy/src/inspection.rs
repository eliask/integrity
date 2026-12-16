//! Experimental inspection facts: what a text contains under a pinned edition, counted
//! independently of any policy decision.
//!
//! An [`InspectionPlan`] fixes an edition and a feature vocabulary. [`InspectionPlan::inspect`]
//! counts every feature over the strictly decoded original text, with no repairs, so a count says
//! what the text contains, never what a policy would decide. A rule feature counts every completed
//! match of that rule's matcher; overlapping rules each count their own matches.
//!
//! The vocabulary, counting units and identifiers are experimental
//! ([`INSPECTION_FORMAT`]) until the counting and completeness contracts have been exercised on
//! real corpora. [`InspectionPlan::feature_digest`] identifies the exact vocabulary, so a consumer
//! trained on one edition's features cannot silently read another's.

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt;
use std::ops::Range;

use bounded_unicode::{Edition, GeneralCategory, RawScript};

use crate::accounting::{Accounting, WorkMeter};
use crate::checks;
use crate::execution::{ExecutionUsage, StorageAccount, grow_tracked_vec, input_byte_len};
use crate::ingress::{TrackedIngressDecode, decode_ingress_tracked};
use crate::policy::check_rule_feature_for_edition;
use crate::profile::repertoire;
use crate::{
    Budget, BuildError, Class, Classes, EncodingFailure, Exhaustion, IngressConfig, Input,
    JcsObject, JcsValue, PackId, PackSet, RuleId, SourceId, hex_digest, scan, sha256,
};

mod inventory;

pub use crate::checks::InvisibleExemption;
pub use inventory::{
    Population, Probes, ScalarInventory, SingletonPopulation, for_each_probe, scalar_inventory,
};

/// Format tag for the experimental vocabulary, manifest and result conventions.
pub const INSPECTION_FORMAT: &str = "inspection-experimental-1";

/// Domain separator hashed before the canonical feature manifest.
pub const FEATURE_DIGEST_DOMAIN: &[u8] = b"text-policy-inspection-features-experimental-1\0";

const ORIGINAL_SOURCE: SourceId = SourceId::new(1);
const DECODED_SOURCE: SourceId = SourceId::new(2);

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

    /// Whether inspection can retain source spans for this feature.
    pub const fn has_spans(self) -> bool {
        matches!(
            self,
            Self::Rule(_) | Self::Repertoire(_) | Self::InvisiblesExemption(_)
        )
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
    /// Every exemption, in identifier order of the inspection vocabulary.
    pub const ALL: [Self; 5] = [
        Self::ViramaJoiner,
        Self::JoiningZwnj,
        Self::WordBreakZwsp,
        Self::RegisteredVariation,
        Self::EmojiSequence,
    ];

    /// Short identifier, as in `exempt/invisibles@1/word-break-zwsp`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::ViramaJoiner => "virama-joiner",
            Self::JoiningZwnj => "joining-zwnj",
            Self::WordBreakZwsp => "word-break-zwsp",
            Self::RegisteredVariation => "registered-variation",
            Self::EmojiSequence => "emoji-sequence",
        }
    }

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

/// A fixed edition and feature vocabulary, compiled once and used for many texts.
#[derive(Clone, Debug)]
pub struct InspectionPlan {
    edition: Edition,
    features: Vec<Feature>,
    unavailable: Vec<UnavailableFeature>,
    /// Feature index per `GeneralCategory` discriminant.
    general_categories: [Option<usize>; 30],
    classes: Vec<(Class, usize)>,
    /// Raw scripts in code order; `Script` features start at `script_base` and
    /// `Script_Extensions` features at `extension_base`, in the same order.
    scripts: Vec<RawScript>,
    script_base: usize,
    extension_base: usize,
    rules: Vec<(RuleId, usize)>,
    packs: Vec<(PackId, usize)>,
    exemptions: [Option<usize>; 5],
    spans_per_feature: usize,
    manifest: String,
    digest: String,
}

impl InspectionPlan {
    /// Compile the vocabulary of `edition`. Rules and packs this build cannot run are listed in
    /// [`InspectionPlan::unavailable`] and never reported as zero.
    ///
    /// # Errors
    ///
    /// [`BuildError::FeatureDisabled`] when the edition lacks the `anatomy` tables that
    /// `General_Category` and `Script` facts need.
    pub fn new(edition: Edition) -> Result<Self, BuildError> {
        if !edition.has_anatomy() {
            return Err(BuildError::FeatureDisabled {
                feature: "anatomy",
                id: edition.id(),
            });
        }
        let mut features = Vec::new();
        let mut unavailable = Vec::new();
        let mut general_categories = [None; 30];
        for gc in GeneralCategory::ALL {
            // No scalar value is a surrogate code point.
            if gc == GeneralCategory::Cs {
                continue;
            }
            if let Some(slot) = general_categories.get_mut(usize::from(gc as u8)) {
                *slot = Some(features.len());
            }
            features.push(Feature {
                kind: FeatureKind::GeneralCategory(gc),
                id: format!("prop/gc/{}@1", gc.code()),
            });
        }
        let mut classes = Vec::new();
        for class in Class::ALL {
            if let Some(id) = class_feature_id(class) {
                classes.push((class, features.len()));
                features.push(Feature {
                    kind: FeatureKind::Class(class),
                    id: id.to_owned(),
                });
            }
        }
        let scripts: Vec<RawScript> = edition.raw_scripts().collect();
        let script_base = features.len();
        for &script in &scripts {
            let code = edition.raw_script_code(script).unwrap_or_default();
            features.push(Feature {
                kind: FeatureKind::Script(script),
                id: format!("script/sc/{code}@1"),
            });
        }
        let extension_base = features.len();
        for &script in &scripts {
            let code = edition.raw_script_code(script).unwrap_or_default();
            features.push(Feature {
                kind: FeatureKind::ScriptExtension(script),
                id: format!("script/scx/{code}@1"),
            });
        }
        let mut rules = Vec::new();
        for &rule in RuleId::ALL {
            let id = format!("rule/{}", rule.as_str());
            match check_rule_feature_for_edition(edition, rule) {
                Ok(()) => {
                    rules.push((rule, features.len()));
                    features.push(Feature {
                        kind: FeatureKind::Rule(rule),
                        id,
                    });
                }
                Err(error) => unavailable.push(UnavailableFeature {
                    id,
                    missing: error
                        .disabled_feature()
                        .map_or("unknown", |(feature, _)| feature),
                }),
            }
        }
        let mut packs = Vec::new();
        for &pack in PackId::ALL {
            let id = format!("repertoire/{}", pack.as_str());
            match repertoire::check_pack_feature(pack) {
                Ok(()) => {
                    packs.push((pack, features.len()));
                    features.push(Feature {
                        kind: FeatureKind::Repertoire(pack),
                        id,
                    });
                }
                Err(error) => unavailable.push(UnavailableFeature {
                    id,
                    missing: error
                        .disabled_feature()
                        .map_or("unknown", |(feature, _)| feature),
                }),
            }
        }
        let invisibles = check_rule_feature_for_edition(edition, RuleId::INVISIBLES_V1);
        let mut exemptions = [None; 5];
        for exemption in InvisibleExemption::ALL {
            let id = format!(
                "exempt/{}/{}",
                RuleId::INVISIBLES_V1.as_str(),
                exemption.id()
            );
            match invisibles {
                Ok(()) => {
                    if let Some(slot) = exemptions.get_mut(exemption.index()) {
                        *slot = Some(features.len());
                    }
                    features.push(Feature {
                        kind: FeatureKind::InvisiblesExemption(exemption),
                        id,
                    });
                }
                Err(error) => unavailable.push(UnavailableFeature {
                    id,
                    missing: error
                        .disabled_feature()
                        .map_or("unknown", |(feature, _)| feature),
                }),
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
            general_categories,
            classes,
            scripts,
            script_base,
            extension_base,
            rules,
            packs,
            exemptions,
            spans_per_feature: 0,
            manifest,
            digest,
        })
    }

    /// Retain at most `spans` source spans per span-bearing feature in each inspection. Counts
    /// never depend on this setting.
    #[must_use]
    pub const fn with_spans_per_feature(mut self, spans: usize) -> Self {
        self.spans_per_feature = spans;
        self
    }

    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// The vocabulary, in the column order of [`Inspection::counts`].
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

    pub const fn spans_per_feature(&self) -> usize {
        self.spans_per_feature
    }

    /// Count every feature over the strictly decoded original text, within `budget`.
    ///
    /// Decoding charges `input_bytes` and `output_bytes` like [`crate::inspect_input`]. The
    /// scalar pass charges one unit of `work` per scalar and one per `Script_Extensions` member;
    /// each matcher charges as it does in policy evaluation. Counts and retained spans charge
    /// `working_storage_bytes`. Running out of any of them gives
    /// [`InspectionOutcome::Incomplete`], never partial counts.
    pub fn inspect<'a>(&self, input: impl Into<Input<'a>>, budget: Budget) -> InspectionOutcome {
        let input = input.into();
        let mut storage = StorageAccount::new(budget.working_storage_bytes());
        let mut acct = Accounting::new(
            WorkMeter::with_cancel(budget.work(), None),
            Some(&mut storage),
        );
        let text = match decode_ingress_tracked(
            input,
            IngressConfig::default(),
            ORIGINAL_SOURCE,
            DECODED_SOURCE,
            budget.input_bytes(),
            budget.output_bytes(),
            &mut acct,
        ) {
            TrackedIngressDecode::Decoded(decoded) => decoded.into_parts().0,
            TrackedIngressDecode::InvalidEncoding(failure) => {
                return InspectionOutcome::InvalidEncoding(failure);
            }
            TrackedIngressDecode::Incomplete(ex) => return InspectionOutcome::Incomplete(ex),
        };
        let counted = self.count(&text, &mut acct);
        let work = acct.work.spent();
        let mut inspection = match counted {
            Ok(inspection) => inspection,
            Err(ex) => return InspectionOutcome::Incomplete(ex),
        };
        inspection.usage = ExecutionUsage {
            input_bytes: input_byte_len(input).unwrap_or(0),
            output_bytes: match text {
                Cow::Owned(ref owned) => u64::try_from(owned.len()).unwrap_or(u64::MAX),
                Cow::Borrowed(_) => 0,
            },
            work,
            optional_work: 0,
            live_working_storage_bytes: 0,
            peak_working_storage_bytes: storage.peak_bytes(),
            live_optional_storage_bytes: 0,
            peak_optional_storage_bytes: 0,
        };
        InspectionOutcome::Complete(inspection)
    }

    fn count(&self, text: &str, acct: &mut Accounting<'_>) -> Result<Inspection, Exhaustion> {
        let mut counts = Vec::new();
        let mut counts_cap = 0usize;
        acct.reserve_tracked_vec(&mut counts, &mut counts_cap, self.features.len(), false)?;
        counts.resize(self.features.len(), 0u64);
        let mut scalars = 0u64;
        let mut utf16_units = 0u64;
        let mut chars = text.char_indices();
        while let Some((_, scalar)) = acct.work.next_char_index(&mut chars)? {
            scalars += 1;
            utf16_units += u64::from(u8::try_from(scalar.len_utf16()).unwrap_or(2));
            for index in self.scalar_features(scalar, &mut acct.work)? {
                bump(&mut counts, index)?;
            }
        }
        let mut collector = Collector {
            counts,
            spans: Vec::new(),
            spans_cap: 0,
            per_feature: self.spans_per_feature,
            detail_complete: true,
        };
        for &(rule, index) in &self.rules {
            self.count_rule(text, rule, index, &mut collector, acct)?;
        }
        for &(pack, index) in &self.packs {
            let packs = PackSet::single(pack);
            let Accounting { work, storage } = &mut *acct;
            repertoire::matches(self.edition, &packs, text, work, |span, _, _| {
                if let Some(span) = span {
                    collector.record(index, span, storage.as_deref_mut())?;
                }
                Ok(crate::accounting::MatchControl::Continue)
            })?;
        }
        let Collector {
            counts,
            mut spans,
            detail_complete,
            ..
        } = collector;
        acct.work.charge_usize(spans.len())?;
        spans.sort_by_key(|span| (span.feature, span.span.start, span.span.end));
        Ok(Inspection {
            edition: self.edition,
            utf8_bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
            scalars,
            utf16_units,
            counts,
            spans,
            detail_complete,
            usage: ExecutionUsage::default(),
        })
    }

    /// Indices of the scalar features of `scalar`: its category, classes, script and script
    /// extensions. Charges one unit of work per script extension.
    fn scalar_features(
        &self,
        scalar: char,
        work: &mut WorkMeter<'_>,
    ) -> Result<impl Iterator<Item = usize> + use<>, Exhaustion> {
        let edition = self.edition;
        let gc = edition
            .general_category(scalar)
            .ok_or(Exhaustion::Internal)?;
        let category = self
            .general_categories
            .get(usize::from(gc as u8))
            .copied()
            .flatten()
            .ok_or(Exhaustion::Internal)?;
        let classes = Classes::for_edition(edition, scalar);
        let class_indices: Vec<usize> = self
            .classes
            .iter()
            .filter(|&&(class, _)| classes.contains(class))
            .map(|&(_, index)| index)
            .collect();
        let script = edition.raw_script(scalar).ok_or(Exhaustion::Internal)?;
        let script = self.script_offset(script)? + self.script_base;
        let extensions = edition
            .script_extensions(scalar)
            .ok_or(Exhaustion::Internal)?;
        work.charge_usize(extensions.len())?;
        let mut extension_indices = Vec::with_capacity(extensions.len());
        for &extension in extensions {
            extension_indices.push(self.script_offset(extension)? + self.extension_base);
        }
        Ok(std::iter::once(category)
            .chain(class_indices)
            .chain(std::iter::once(script))
            .chain(extension_indices))
    }

    fn script_offset(&self, script: RawScript) -> Result<usize, Exhaustion> {
        self.scripts
            .binary_search(&script)
            .map_err(|_| Exhaustion::Internal)
    }

    fn count_rule(
        &self,
        text: &str,
        rule: RuleId,
        index: usize,
        collector: &mut Collector,
        acct: &mut Accounting<'_>,
    ) -> Result<(), Exhaustion> {
        let edition = self.edition;
        let continue_ = || Ok(crate::accounting::MatchControl::Continue);
        match rule {
            RuleId::NON_NFC_V1 => {
                scan::run_non_nfc(edition, text, true, acct, |span, acct| {
                    collector.record(index, span, acct.storage.as_deref_mut())?;
                    continue_()
                })?;
            }
            RuleId::INVISIBLES_V1 => {
                let Accounting { work, storage } = &mut *acct;
                let shared = RefCell::new((collector, storage));
                checks::invisible(
                    edition,
                    text,
                    true,
                    work,
                    |span, _, _| {
                        let mut guard =
                            shared.try_borrow_mut().map_err(|_| Exhaustion::Internal)?;
                        let (collector, storage) = &mut *guard;
                        collector.record(index, span, storage.as_deref_mut())?;
                        continue_()
                    },
                    |span, exemption| {
                        let mut guard =
                            shared.try_borrow_mut().map_err(|_| Exhaustion::Internal)?;
                        let (collector, storage) = &mut *guard;
                        let exempt = self
                            .exemptions
                            .get(exemption.index())
                            .copied()
                            .flatten()
                            .ok_or(Exhaustion::Internal)?;
                        collector.record(exempt, span, storage.as_deref_mut())
                    },
                )?;
            }
            _ => {
                let Accounting { work, storage } = &mut *acct;
                scan::run_rule(edition, text, true, rule, work, |span, _, _| {
                    // A matcher reports `None` when a match becomes certain and the completed
                    // span later; only completed spans count.
                    if let Some(span) = span {
                        collector.record(index, span, storage.as_deref_mut())?;
                    }
                    continue_()
                })?;
            }
        }
        Ok(())
    }
}

fn bump(counts: &mut [u64], index: usize) -> Result<(), Exhaustion> {
    let count = counts.get_mut(index).ok_or(Exhaustion::Internal)?;
    *count = count.checked_add(1).ok_or(Exhaustion::Internal)?;
    Ok(())
}

struct Collector {
    counts: Vec<u64>,
    spans: Vec<FeatureSpan>,
    spans_cap: usize,
    per_feature: usize,
    detail_complete: bool,
}

impl Collector {
    fn record(
        &mut self,
        feature: usize,
        span: Range<usize>,
        storage: Option<&mut StorageAccount>,
    ) -> Result<(), Exhaustion> {
        let count = self
            .counts
            .get(feature)
            .copied()
            .ok_or(Exhaustion::Internal)?;
        bump(&mut self.counts, feature)?;
        if count >= u64::try_from(self.per_feature).unwrap_or(u64::MAX) {
            self.detail_complete = false;
            return Ok(());
        }
        let needed = self
            .spans
            .len()
            .checked_add(1)
            .ok_or(Exhaustion::WorkingStorage)?;
        if needed > self.spans_cap {
            grow_tracked_vec(&mut self.spans, &mut self.spans_cap, needed, true, storage)
                .map_err(Accounting::map_storage_fail)?;
        }
        self.spans.push(FeatureSpan { feature, span });
        Ok(())
    }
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

/// A retained source span of one feature occurrence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeatureSpan {
    feature: usize,
    span: Range<usize>,
}

impl FeatureSpan {
    /// Index into [`InspectionPlan::features`].
    pub const fn feature(&self) -> usize {
        self.feature
    }

    /// Half-open byte range in the decoded original UTF-8 text.
    pub fn span(&self) -> Range<usize> {
        self.span.clone()
    }
}

/// Facts about one text, counted over its decoded original.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    edition: Edition,
    utf8_bytes: u64,
    scalars: u64,
    utf16_units: u64,
    counts: Vec<u64>,
    spans: Vec<FeatureSpan>,
    detail_complete: bool,
    usage: ExecutionUsage,
}

impl Inspection {
    pub const fn edition(&self) -> Edition {
        self.edition
    }

    pub const fn utf8_bytes(&self) -> u64 {
        self.utf8_bytes
    }

    pub const fn scalars(&self) -> u64 {
        self.scalars
    }

    pub const fn utf16_units(&self) -> u64 {
        self.utf16_units
    }

    /// One complete count per feature of the plan, in [`InspectionPlan::features`] order.
    pub fn counts(&self) -> &[u64] {
        &self.counts
    }

    /// Retained spans, by feature and then source order.
    pub fn spans(&self) -> &[FeatureSpan] {
        &self.spans
    }

    /// Whether every occurrence of every span-bearing feature has its span retained.
    pub const fn detail_complete(&self) -> bool {
        self.detail_complete
    }

    /// Resources this call used.
    pub const fn usage(&self) -> ExecutionUsage {
        self.usage
    }
}

/// Outcome of [`InspectionPlan::inspect`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InspectionOutcome {
    /// Every feature was counted.
    Complete(Inspection),
    /// The input is not valid in its declared encoding; nothing was counted.
    InvalidEncoding(EncodingFailure),
    /// A budget ran out; no counts are reported.
    Incomplete(Exhaustion),
}

impl fmt::Display for CountUnit {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.id())
    }
}
