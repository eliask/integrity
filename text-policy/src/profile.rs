use std::fmt;

use crate::Edition;

use crate::matchers::core::ScalarFacts;
use crate::policy::{Limits, RuleTable};
use crate::stream::repairs::{prelim_bit, prelim_trigger_mask};
use crate::{Action, BomMode, IngressConfig, PolicyMatcher, RuleId, UnknownId};

pub(crate) mod repertoire;

pub use repertoire::{
    MAX_REPERTOIRE_SPANS, PackId, PackSet, Repertoire, RepertoireWarning, RepertoireWarningKind,
    ScalarSet, ScalarSpan, repertoire_warnings,
};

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

/// Why a repair the policy authorizes cannot be applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum ConflictCause {
    /// The output still matches the repaired rule.
    StillMatches,
    /// The repair would change grapheme boundaries outside the repaired span.
    ChangesGraphemeSegmentation,
}

impl ConflictCause {
    /// `still_matches` or `changes_grapheme_segmentation`, as records name the cause.
    pub const fn id(self) -> &'static str {
        match self {
            Self::StillMatches => "still_matches",
            Self::ChangesGraphemeSegmentation => "changes_grapheme_segmentation",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum BuildError {
    NoRepair(RuleId),
    ConflictingLimits(Unit),
    LimitOutOfRange(Unit),
    EmptyPacks,
    InvalidScalarRange,
    TooManyRepertoireSpans,
    IneligibleRepertoireScalar(char),
    AllocationFailed,
    FeatureDisabled {
        feature: &'static str,
        id: &'static str,
    },
}

impl BuildError {
    /// If this error is [`BuildError::FeatureDisabled`], return `(feature, id)`.
    pub(crate) const fn disabled_feature(&self) -> Option<(&'static str, &'static str)> {
        match *self {
            Self::FeatureDisabled { feature, id } => Some((feature, id)),
            _ => None,
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NoRepair(rule) => write!(out, "{rule} has no repair"),
            Self::ConflictingLimits(unit) => {
                write!(out, "{} minimum limit exceeds maximum", unit.id())
            }
            Self::LimitOutOfRange(unit) => write!(
                out,
                "{} limit exceeds the maximum {}",
                unit.id(),
                crate::MAX_POLICY_INT
            ),
            Self::EmptyPacks => out.write_str("select at least one repertoire pack or scalar span"),
            Self::InvalidScalarRange => {
                out.write_str("scalar range is inverted or crosses the surrogate gap")
            }
            Self::TooManyRepertoireSpans => write!(
                out,
                "repertoire exceeds the maximum of {} explicit scalar spans",
                repertoire::MAX_REPERTOIRE_SPANS
            ),
            Self::IneligibleRepertoireScalar(scalar) => write!(
                out,
                "U+{:04X} is not eligible as an explicit repertoire addition",
                u32::from(scalar)
            ),
            Self::AllocationFailed => out.write_str("memory allocation failed"),
            Self::FeatureDisabled { feature, id } => write!(
                out,
                "{id} requires the `{feature}` crate feature, which is disabled in this build"
            ),
        }
    }
}

impl std::error::Error for BuildError {}

pub(crate) const PRELIMINARY_REPAIR_ORDER: [RuleId; 14] = [
    RuleId::CR,
    RuleId::CONTROLS_EXCEPT_LF,
    RuleId::SOFT_HYPHENS,
    RuleId::DIRECTION_MARKS,
    RuleId::PASTE_DEBRIS,
    RuleId::WORD_JOINERS,
    RuleId::SPACE_VARIANTS,
    RuleId::IDEOGRAPHIC_SPACE,
    RuleId::HYPHEN_VARIANTS,
    RuleId::LINE_END_WHITESPACE,
    RuleId::OUTER_WHITESPACE,
    RuleId::REPEATED_SPACES,
    RuleId::LATIN_LIGATURES,
    RuleId::APOSTROPHE_VARIANTS,
];

// The preliminary passes are every repairable rule but NFC, in descriptor repair priority, and
// NFC runs last, so this order and the descriptors cannot disagree.
const _: () = {
    let mut repairable = 0;
    let mut rules = RuleId::ALL;
    while let [rule, rest @ ..] = rules {
        if rule.descriptor().is_repairable() {
            repairable += 1;
        }
        rules = rest;
    }
    assert!(repairable == PRELIMINARY_REPAIR_ORDER.len() + 1);
    let mut passes: &[RuleId] = &PRELIMINARY_REPAIR_ORDER;
    let mut position = 0;
    while let [rule, rest @ ..] = passes {
        position += 1;
        assert!(matches!(rule.descriptor().repair_priority(), Some(p) if p as usize == position));
        passes = rest;
    }
    assert!(matches!(
        RuleId::NON_NFC.descriptor().repair_priority(),
        Some(p) if p as usize == PRELIMINARY_REPAIR_ORDER.len() + 1
    ));
};

/// Every matcher in `core` priority order: each catalogue rule at its descriptor's priority
/// and the repertoire at its own.
const ALL_MATCHERS: [PolicyMatcher; RuleId::ALL.len() + 1] = {
    let mut priorities = [PolicyMatcher::REPERTOIRE_MATCHER_PRIORITY; RuleId::ALL.len() + 1];
    let mut rules = RuleId::ALL;
    let mut i = 0;
    while let [rule, rest @ ..] = rules {
        #[allow(clippy::indexing_slicing)] // `i` counts the rules, one fewer than the slots.
        {
            priorities[i] = rule.matcher_priority();
        }
        i += 1;
        rules = rest;
    }
    let order = crate::ids::priority_order(priorities);
    let mut matchers = [PolicyMatcher::Repertoire; RuleId::ALL.len() + 1];
    let mut slot = 0;
    while slot < matchers.len() {
        // `order` holds indices below its own length; the last index is the repertoire's.
        #[allow(clippy::indexing_slicing)]
        if order[slot] < RuleId::ALL.len() {
            matchers[slot] = PolicyMatcher::Rule(RuleId::ALL[order[slot]]);
        }
        slot += 1;
    }
    matchers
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
    pub(crate) delegated: repertoire::DelegatedClasses,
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
    /// `prelim_trigger_mask` of each ASCII scalar under these preliminary repairs, so admission
    /// looks it up instead of testing every repair's triggers per scalar.
    pub(crate) prelim_ascii_triggers: [u16; 128],
    pub(crate) skim: crate::compiled_skim::CompiledSkim,
}

/// Maximum number of non-preset compiled plans retained per edition.
pub(crate) const PLAN_CACHE_CAP: usize = 32;

struct PlanCacheEntry {
    hash: u64,
    last_used: u64,
    rules: RuleTable,
    repertoire: Repertoire,
    plan: CompiledPlan,
    last_limits: Limits,
    last_bom: BomMode,
    last_pinned: String,
}

/// Bounded LRU cache of compiled plans keyed by `(rules, repertoire)` (limits and BOM are applied
/// on clone without rebuilding skim tables).
pub(crate) struct PlanCache {
    entries: Vec<PlanCacheEntry>,
    clock: u64,
}

impl PlanCache {
    pub(crate) const fn new() -> Self {
        Self {
            entries: Vec::new(),
            clock: 0,
        }
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data"
    ))]
    fn len(&self) -> usize {
        self.entries.len()
    }

    fn lookup_and_clone(
        &mut self,
        hash: u64,
        rules: &RuleTable,
        repertoire: &Repertoire,
        limits: &Limits,
        bom: BomMode,
        need_pinned: bool,
    ) -> Result<Option<(CompiledPlan, Option<String>)>, BuildError> {
        for entry in &mut self.entries {
            if entry.hash == hash && entry.rules == *rules && entry.repertoire == *repertoire {
                self.clock = self.clock.wrapping_add(1);
                entry.last_used = self.clock;
                let plan = entry.plan.try_clone()?;
                let pinned = if need_pinned && entry.last_limits == *limits && entry.last_bom == bom
                {
                    let mut s = String::new();
                    s.try_reserve_exact(entry.last_pinned.len())
                        .map_err(|_| BuildError::AllocationFailed)?;
                    s.push_str(&entry.last_pinned);
                    Some(s)
                } else {
                    None
                };
                return Ok(Some((plan, pinned)));
            }
        }
        Ok(None)
    }

    fn insert(
        &mut self,
        hash: u64,
        rules: RuleTable,
        repertoire: Repertoire,
        plan: CompiledPlan,
        last_limits: Limits,
        last_bom: BomMode,
        last_pinned: String,
    ) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        // Avoid duplicating an entry built concurrently by another thread.
        for entry in &mut self.entries {
            if entry.hash == hash && entry.rules == rules && entry.repertoire == repertoire {
                entry.last_used = stamp;
                return;
            }
        }
        let new_entry = PlanCacheEntry {
            hash,
            last_used: stamp,
            rules,
            repertoire,
            plan,
            last_limits,
            last_bom,
            last_pinned,
        };
        if self.entries.len() < PLAN_CACHE_CAP {
            if self.entries.try_reserve(1).is_err() {
                return;
            }
            self.entries.push(new_entry);
            return;
        }
        // Cache is full: evict the least-recently-used entry.
        let mut target_idx = 0usize;
        let mut oldest = u64::MAX;
        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.last_used < oldest {
                oldest = entry.last_used;
                target_idx = idx;
            }
        }
        if let Some(slot) = self.entries.get_mut(target_idx) {
            *slot = new_entry;
        }
    }
}

fn fallible_copy_str(s: &str) -> Result<String, BuildError> {
    let mut owned = String::new();
    owned
        .try_reserve_exact(s.len())
        .map_err(|_| BuildError::AllocationFailed)?;
    owned.push_str(s);
    Ok(owned)
}

fn build_pinned(
    edition: Edition,
    repertoire: &Repertoire,
    rules: &RuleTable,
    limits: &Limits,
    bom: BomMode,
    static_pinned: Option<&'static str>,
    known_pinned: Option<&str>,
) -> Result<std::borrow::Cow<'static, str>, BuildError> {
    match (static_pinned, known_pinned) {
        (Some(s), _) => Ok(std::borrow::Cow::Borrowed(s)),
        (None, Some(s)) => fallible_copy_str(s).map(std::borrow::Cow::Owned),
        (None, None) => {
            crate::policy_string::format_pinned(edition, repertoire, rules, limits, bom)
                .map(std::borrow::Cow::Owned)
                .map_err(|_| BuildError::AllocationFailed)
        }
    }
}

/// Deterministic FNV-1a hash of `(rules, repertoire)` without `RandomState` startup cost.
fn hash_plan_key(rules: &RuleTable, repertoire: &Repertoire) -> u64 {
    use std::hash::{Hash, Hasher};

    struct Fnv1a(u64);
    impl Hasher for Fnv1a {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for &b in bytes {
                self.0 ^= u64::from(b);
                self.0 = self.0.wrapping_mul(0x0100_0000_01B3);
            }
        }
    }

    let mut hasher = Fnv1a(0xCBF2_9CE4_8422_2325);
    rules.hash(&mut hasher);
    repertoire.hash(&mut hasher);
    hasher.finish()
}

impl CompiledPlan {
    fn try_clone(&self) -> Result<Self, BuildError> {
        Ok(Self {
            edition: self.edition,
            ingress: self.ingress,
            delegated: self.delegated,
            prelim_repairs: self.prelim_repairs,
            prelim_repairs_len: self.prelim_repairs_len,
            repair_nfc: self.repair_nfc,
            candidate_matchers: self.candidate_matchers,
            candidate_matchers_len: self.candidate_matchers_len,
            postcondition_matchers: self.postcondition_matchers,
            postcondition_matchers_len: self.postcondition_matchers_len,
            output_matchers_after_nfc: self.output_matchers_after_nfc,
            output_matchers_after_nfc_len: self.output_matchers_after_nfc_len,
            max_limits: self.max_limits,
            min_limits: self.min_limits,
            prelim_ascii_triggers: self.prelim_ascii_triggers,
            skim: self.skim.try_clone()?,
        })
    }

    #[allow(clippy::indexing_slicing)] // Unit::ALL indices are 0..4.
    fn apply_limits_and_bom(&mut self, limits: &Limits, bom: BomMode) {
        self.ingress = IngressConfig { bom };
        for unit in Unit::ALL {
            let bounds = limits.get(unit);
            self.max_limits[unit as usize] = bounds.max;
            self.min_limits[unit as usize] = bounds.min;
        }
    }

    #[allow(clippy::indexing_slicing)] // Priorities 1..=ALL_MATCHERS.len() and Unit::ALL 0..4 are compile-time bounded.
    pub(crate) fn new_with_pinned(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        limits: &Limits,
        bom: BomMode,
        static_pinned: Option<&'static str>,
        known_pinned: Option<&str>,
    ) -> Result<(Self, std::borrow::Cow<'static, str>), BuildError> {
        #[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
        {
            use crate::PresetId;
            use std::sync::OnceLock;
            if edition == Edition::U18 && repertoire.is_unrestricted() {
                static LABEL_PLAN: OnceLock<CompiledPlan> = OnceLock::new();
                static PROSE_PLAN: OnceLock<CompiledPlan> = OnceLock::new();
                static SOURCE_PLAN: OnceLock<CompiledPlan> = OnceLock::new();
                let slot = if *rules == PresetId::LABEL.table() {
                    Some((&LABEL_PLAN, PresetId::LABEL))
                } else if *rules == PresetId::PROSE.table() {
                    Some((&PROSE_PLAN, PresetId::PROSE))
                } else if *rules == PresetId::SOURCE.table() {
                    Some((&SOURCE_PLAN, PresetId::SOURCE))
                } else {
                    None
                };
                if let Some((cell, preset)) = slot {
                    let pinned = build_pinned(
                        edition,
                        repertoire,
                        rules,
                        limits,
                        bom,
                        static_pinned,
                        known_pinned,
                    )?;
                    let mut plan = if let Some(cached) = cell.get() {
                        cached.try_clone()?
                    } else {
                        let built = Self::build_uncached(
                            edition,
                            repertoire,
                            rules,
                            &Limits::default(),
                            preset.bom(),
                        )?;
                        let cached = cell.get_or_init(|| built);
                        cached.try_clone()?
                    };
                    plan.apply_limits_and_bom(limits, bom);
                    return Ok((plan, pinned));
                }
            }
        }

        let need_pinned = static_pinned.is_none() && known_pinned.is_none();
        let hash = hash_plan_key(rules, repertoire);
        {
            let mut cache = match edition.plan_cache().lock() {
                Ok(guard) => guard,
                Err(poison) => poison.into_inner(),
            };
            if let Some((mut plan, cached_pinned)) =
                cache.lookup_and_clone(hash, rules, repertoire, limits, bom, need_pinned)?
            {
                drop(cache);
                plan.apply_limits_and_bom(limits, bom);
                let pinned = match (static_pinned, known_pinned, cached_pinned) {
                    (Some(s), _, _) => std::borrow::Cow::Borrowed(s),
                    (None, _, Some(s)) => std::borrow::Cow::Owned(s),
                    _ => build_pinned(
                        edition,
                        repertoire,
                        rules,
                        limits,
                        bom,
                        static_pinned,
                        known_pinned,
                    )?,
                };
                return Ok((plan, pinned));
            }
        }

        // Build outside the lock so concurrent threads do not serialize compilation.
        let pinned = build_pinned(
            edition,
            repertoire,
            rules,
            limits,
            bom,
            static_pinned,
            known_pinned,
        )?;
        let built = Self::build_uncached(edition, repertoire, rules, limits, bom)?;
        if let (Ok(rep_copy), Ok(mut plan_copy), Ok(pinned_copy)) = (
            repertoire.try_clone(),
            built.try_clone(),
            fallible_copy_str(&pinned),
        ) {
            plan_copy.apply_limits_and_bom(&Limits::default(), BomMode::Text);
            let mut cache = match edition.plan_cache().lock() {
                Ok(guard) => guard,
                Err(poison) => poison.into_inner(),
            };
            cache.insert(hash, *rules, rep_copy, plan_copy, *limits, bom, pinned_copy);
        }
        Ok((built, pinned))
    }

    #[allow(clippy::indexing_slicing)] // Priorities 1..=ALL_MATCHERS.len() and Unit::ALL 0..4 are compile-time bounded.
    fn build_uncached(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        limits: &Limits,
        bom: BomMode,
    ) -> Result<Self, BuildError> {
        let mut rejects = [false; ALL_MATCHERS.len()];
        let mut repairs = [false; ALL_MATCHERS.len()];
        for (&rule, &action) in RuleId::ALL.iter().zip(rules) {
            let slot = usize::from(rule.matcher_priority() - 1);
            match action {
                Action::Permit => {}
                Action::Reject => rejects[slot] = true,
                Action::Repair => repairs[slot] = true,
            }
        }
        if !repertoire.is_unrestricted() {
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
        let repair_nfc = repairs[usize::from(RuleId::NON_NFC.matcher_priority() - 1)];

        let mut candidate_matchers = [None; ALL_MATCHERS.len()];
        let mut candidate_matchers_len = 0usize;
        let mut postcondition_matchers = [None; PRELIMINARY_REPAIR_ORDER.len()];
        let mut postcondition_matchers_len = 0usize;
        let mut output_matchers_after_nfc = [None; ALL_MATCHERS.len()];
        let mut output_matchers_after_nfc_len = 0usize;

        for (slot, &matcher) in ALL_MATCHERS.iter().enumerate() {
            // `controls-except-lf` repairs only tabs, so where it repairs, its other matches
            // refuse at the candidate as a rejected rule's do.
            let is_reject = rejects[slot]
                || (repairs[slot]
                    && matches!(matcher, PolicyMatcher::Rule(RuleId::CONTROLS_EXCEPT_LF)));
            let is_postcondition = repairs[slot]
                && !matches!(matcher, PolicyMatcher::Rule(RuleId::CR | RuleId::NON_NFC));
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

        let mut max_limits = [None; 4];
        let mut min_limits = [None; 4];
        for unit in Unit::ALL {
            let bounds = limits.get(unit);
            max_limits[unit as usize] = bounds.max;
            min_limits[unit as usize] = bounds.min;
        }
        let enabled_prelim = prelim_repairs
            .iter()
            .flatten()
            .fold(0u16, |mask, &rule| mask | prelim_bit(rule));
        let mut prelim_ascii_triggers = [0u16; 128];
        if enabled_prelim != 0 {
            // Only tab, LF, CR, and ASCII space can trigger any preliminary repair inside 0..128.
            for byte in [b'\t', b'\n', b'\r', b' '] {
                let scalar = char::from(byte);
                let facts = ScalarFacts::of(edition, scalar);
                prelim_ascii_triggers[usize::from(byte)] =
                    prelim_trigger_mask(edition, scalar, facts, enabled_prelim);
            }
        }

        let skim = crate::compiled_skim::CompiledSkim::try_for_policy(edition, repertoire, rules)?;

        Ok(Self {
            edition,
            ingress: IngressConfig { bom },
            delegated: repertoire::DelegatedClasses::from_rules(rules),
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
            prelim_ascii_triggers,
            skim,
        })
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
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

    #[cfg(all(
        feature = "edition-u18",
        any(
            feature = "emoji-data",
            all(
                feature = "pack-arabic-script",
                feature = "pack-latin-text",
                feature = "pack-greek-text",
                feature = "pack-cyrillic-text",
                feature = "pack-east-asian-text"
            )
        )
    ))]
    use std::ops::Range;

    #[cfg(all(
        feature = "edition-u18",
        any(
            feature = "emoji-data",
            all(
                feature = "pack-arabic-script",
                feature = "pack-latin-text",
                feature = "pack-greek-text",
                feature = "pack-cyrillic-text",
                feature = "pack-east-asian-text"
            )
        )
    ))]
    use super::*;
    #[cfg(all(
        feature = "edition-u18",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    use crate::Exhaustion;
    #[cfg(all(
        feature = "edition-u18",
        any(
            feature = "emoji-data",
            all(
                feature = "pack-arabic-script",
                feature = "pack-latin-text",
                feature = "pack-greek-text",
                feature = "pack-cyrillic-text",
                feature = "pack-east-asian-text"
            )
        )
    ))]
    use crate::Options;
    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-latin-text"
    ))]
    use crate::Subject;
    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    use crate::{Admission, CheckPoint, MatchKind, PolicyBuilder, Reason};
    #[cfg(all(
        feature = "edition-u18",
        any(
            all(
                feature = "emoji-data",
                feature = "ivd-data",
                feature = "pack-latin-text"
            ),
            all(
                feature = "pack-arabic-script",
                feature = "pack-latin-text",
                feature = "pack-greek-text",
                feature = "pack-cyrillic-text",
                feature = "pack-east-asian-text"
            )
        )
    ))]
    use unicode_normalization::UnicodeNormalization;

    #[cfg(all(
        feature = "edition-u18",
        any(
            feature = "emoji-data",
            all(
                feature = "pack-arabic-script",
                feature = "pack-latin-text",
                feature = "pack-greek-text",
                feature = "pack-cyrillic-text",
                feature = "pack-east-asian-text"
            )
        )
    ))]
    const FULL: Options = Options::for_max_input(4096).with_output_bytes(4096);

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    fn matches(rule: RuleId, text: &str) -> Vec<(Range<usize>, MatchKind)> {
        let mut matches = Vec::new();
        let mut acct = crate::accounting::Accounting::new(None);
        crate::matchers::run(
            Edition::U18,
            text,
            crate::matchers::Start::Input,
            crate::matchers::Matcher::Rule(rule),
            &mut acct,
            |event, _| {
                if let crate::matchers::Event::Complete { span, kind, .. } = event {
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
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    fn clusters(text: &str) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        Edition::U18
            .unicode()
            .grapheme_clusters(text, true, |start, cluster| {
                ranges.push(start..start + cluster.len());
                Ok::<_, Exhaustion>(())
            })
            .unwrap();
        ranges
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    pub(super) fn repair_inputs() -> Vec<String> {
        let pieces = [
            "a",
            "é",
            "\u{200F}",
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
            "\u{FB02}",
            "\u{FB01}\u{0301}",
            "don\u{00B4}t",
            "e\u{0301}\u{00B4}s",
            "\u{00B4}a",
            "a\u{00B4}\u{0301}b",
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
            let profile = PolicyBuilder::new(Edition::U18)
                .repertoire(Repertoire::unrestricted())
                .action(rule, Action::Repair)
                .build()
                .unwrap();
            let mut edited = false;
            for input in &inputs {
                match profile.admit(input.as_str(), &FULL).unwrap() {
                    Admission::Refuse(refused) if matches!(refused.at(), CheckPoint::Repair(_)) => {
                        continue;
                    }
                    // `controls-except-lf` repairs only tabs and refuses its other matches.
                    Admission::Refuse(refused)
                        if rule == RuleId::CONTROLS_EXCEPT_LF
                            && refused.at() == CheckPoint::Candidate =>
                    {
                        continue;
                    }
                    Admission::Pass(accepted) => {
                        let expected: Vec<_> = matches(rule, input)
                            .into_iter()
                            .map(|(span, _)| span)
                            .collect();
                        let actual: Vec<Range<usize>> = accepted
                            .repairs()
                            .iter()
                            .filter_map(|rec| match rec.source() {
                                crate::Attribution::Exact(range) => Some(range),
                                _ => None,
                            })
                            .collect();
                        // Adjacent matches coalesce in the ledger; verify every non-adjacent
                        // match is covered.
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
                    Admission::Refuse(refused) => {
                        panic!("{rule}, {input:?}: unexpected refusal {refused:?}")
                    }
                }
            }
            assert!(edited, "{rule} had no successful edits in the corpus");
        }
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "ivd-data",
        feature = "pack-latin-text"
    ))]
    #[test]
    fn unchanged_nfc_preserves_verdicts_at_random_caps() {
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
        let verdict_tag = |admission: &Result<Admission<'_>, crate::OperationError>| match admission
        {
            Ok(Admission::Pass(_)) => 0,
            Ok(Admission::Refuse(_)) => 1,
            Err(_) => 2,
        };
        for _ in 0..2048 {
            let input: String = (0..next(12)).map(|_| pieces[next(pieces.len())]).collect();
            let mut builder = PolicyBuilder::new(Edition::U18);
            let mut has_repertoire = false;
            for &rule in RuleId::ALL.iter().filter(|&&rule| rule != RuleId::NON_NFC) {
                builder = match next(5) {
                    0 => builder.action(rule, Action::Reject),
                    1 | 2 if rule.descriptor().is_repairable() => {
                        builder.action(rule, Action::Repair)
                    }
                    _ => builder,
                };
            }
            if next(5) == 0 {
                has_repertoire = true;
                builder = builder.repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()));
            }
            if !has_repertoire {
                builder = builder.repertoire(Repertoire::unrestricted());
            }
            if next(3) == 0 {
                builder = builder.limit(
                    Unit::ALL[next(Unit::ALL.len())],
                    crate::LimitBounds {
                        min: None,
                        max: Some(u64::try_from(next(input.len() + 1)).unwrap()),
                    },
                );
            }
            let without = builder.clone().build().unwrap();
            let diagnostic = FULL.with_diagnostic(true);
            // The text NFC would see: the accepted text, or the output a limit alone refused.
            let pre_nfc = match without.admit(input.as_str(), &diagnostic).unwrap() {
                Admission::Pass(accepted) => Some(accepted.as_str().to_owned()),
                Admission::Refuse(refused)
                    if refused
                        .counts()
                        .all(|(subject, _)| matches!(subject, Subject::Limit { .. })) =>
                {
                    refused.diagnostic().map(|kept| kept.text().to_owned())
                }
                Admission::Refuse(_) => None,
            };
            if pre_nfc
                .as_deref()
                .is_some_and(|text| !text.nfc().eq(text.chars()))
            {
                continue;
            }

            let with = builder
                .action(RuleId::NON_NFC, Action::Repair)
                .build()
                .unwrap();
            let options = FULL
                .with_input_bytes(if next(3) == 0 {
                    next(input.len() + 1) as u64
                } else {
                    FULL.input_bytes()
                })
                .with_output_bytes(if next(3) == 0 {
                    FULL.output_bytes()
                } else {
                    next(input.len() + 1) as u64
                });
            let plain = without.admit(input.as_str(), &options);
            let normalized = with.admit(input.as_str(), &options);
            assert_eq!(
                verdict_tag(&normalized),
                verdict_tag(&plain),
                "{input:?}, {}, {options:?}",
                without.as_str()
            );
            for admission in [&plain, &normalized] {
                if let Ok(Admission::Pass(accepted)) = admission {
                    assert!(
                        u64::try_from(accepted.as_str().len()).unwrap() <= options.output_bytes()
                    );
                }
            }
        }
    }

    #[cfg(feature = "edition-u18")]
    mod normalization_conformance;
    #[cfg(all(
        feature = "edition-u18",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    mod repertoire;

    #[cfg(all(feature = "edition-u18", feature = "emoji-data"))]
    #[test]
    fn a_repaired_rule_matching_the_output_refuses_with_still_matches() {
        let policy = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::PASTE_DEBRIS, Action::Repair)
            .action(RuleId::NON_NFC, Action::Repair)
            .build()
            .unwrap();
        // Before NFC, U+0303 has Thai in its Script_Extensions, so paste-debris keeps the
        // U+200B before U+0E01. NFC makes U+00E3, which does not, so the output still matches.
        let Admission::Refuse(refused) = policy
            .admit("a\u{0303}\u{200B}\u{0E01}", &Options::for_max_input(64))
            .unwrap()
        else {
            panic!("the output still matching paste-debris passed");
        };
        assert_eq!(refused.at(), CheckPoint::Output);
        assert_eq!(refused.total(), 1);
        let [violation] = refused.violations() else {
            panic!("{refused:?}");
        };
        assert_eq!(
            *violation.reason(),
            Reason::RepairConflict {
                id: RuleId::PASTE_DEBRIS,
                cause: ConflictCause::StillMatches,
            }
        );
        assert_eq!(violation.location(), crate::Location::Exact(3..6));
    }

    #[cfg(all(
        feature = "edition-u18",
        feature = "emoji-data",
        feature = "pack-latin-text"
    ))]
    #[test]
    fn compiled_plan_tracks_every_matcher_in_priority_order() {
        let mut builder = PolicyBuilder::new(Edition::U18)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()));
        for &rule in RuleId::ALL {
            builder = builder.action(rule, Action::Reject);
        }
        let profile = builder.build().unwrap();
        let matchers: Vec<PolicyMatcher> = profile
            .plan()
            .candidate_matchers()
            .map(|m| m.matcher)
            .collect();
        assert_eq!(matchers.len(), ALL_MATCHERS.len());
        assert_eq!(matchers.as_slice(), &ALL_MATCHERS);
    }

    #[test]
    fn a_disabled_feature_error_names_the_feature_and_the_id() {
        let disabled = super::BuildError::FeatureDisabled {
            feature: "emoji-data",
            id: "emoji",
        };
        assert_eq!(disabled.disabled_feature(), Some(("emoji-data", "emoji")));
        assert_eq!(super::BuildError::EmptyPacks.disabled_feature(), None);
    }

    #[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
    #[test]
    fn plan_cache_reuses_entries_stays_bounded_and_is_thread_safe() {
        let ed = Edition::U18;
        let opts = Options::for_max_input(256);

        // Reuse across identical (rules, repertoire), even with different limits and BOM.
        let p1 = PolicyBuilder::new(ed)
            .preset(crate::PresetId::PROSE)
            .action(RuleId::EMOJI, Action::Reject)
            .build()
            .unwrap();
        let p2 = PolicyBuilder::new(ed)
            .preset(crate::PresetId::PROSE)
            .action(RuleId::EMOJI, Action::Reject)
            .bom(BomMode::StripEncodedSignature)
            .limit(
                Unit::Bytes,
                crate::LimitBounds {
                    min: None,
                    max: Some(10),
                },
            )
            .build()
            .unwrap();
        assert_eq!(p1.bom(), BomMode::Text);
        assert_eq!(p2.bom(), BomMode::StripEncodedSignature);
        assert!(matches!(
            p1.admit("hello world!", &opts).unwrap(),
            Admission::Pass(_)
        ));
        assert!(matches!(
            p2.admit("hello world!", &opts).unwrap(),
            Admission::Refuse(_)
        ));
        assert!(matches!(
            p2.admit("\u{FEFF}ok", &opts).unwrap(),
            Admission::Pass(_)
        ));

        // Strict boundedness across PLAN_CACHE_CAP * 4 distinct rule sets.
        let rules_pool: Vec<RuleId> = RuleId::ALL.to_vec();
        for i in 0..(PLAN_CACHE_CAP * 4) {
            let mut b = PolicyBuilder::new(ed).repertoire(Repertoire::unrestricted());
            for (bit, &rule) in rules_pool.iter().take(10).enumerate() {
                if ((i >> bit) & 1) != 0 {
                    b = b.action(rule, Action::Reject);
                }
            }
            let p = b.build().unwrap();
            let _ = p.admit("test", &opts).unwrap();
            let cache_len = match ed.plan_cache().lock() {
                Ok(g) => g.len(),
                Err(e) => e.into_inner().len(),
            };
            assert!(
                cache_len <= PLAN_CACHE_CAP,
                "cache exceeded cap: {cache_len} > {PLAN_CACHE_CAP}"
            );
        }

        // Concurrent multi-threaded builds with overlapping and distinct custom rule sets.
        let mut handles = Vec::new();
        for t in 0..8usize {
            handles.push(std::thread::spawn(move || {
                for i in 0..32usize {
                    let seed = (t * 7 + i) % 48;
                    let mut b = PolicyBuilder::new(ed).repertoire(Repertoire::unrestricted());
                    for (bit, &rule) in RuleId::ALL.iter().take(8).enumerate() {
                        if ((seed >> bit) & 1) != 0 {
                            b = b.action(rule, Action::Reject);
                        }
                    }
                    let p = b.build().unwrap();
                    let expected = crate::Policy::parse(p.as_str()).unwrap();
                    assert_eq!(p.as_str(), expected.as_str());
                    assert_eq!(
                        p.admit("hello \u{200B}world", &opts).unwrap(),
                        expected.admit("hello \u{200B}world", &opts).unwrap()
                    );
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let cache_len = match ed.plan_cache().lock() {
            Ok(g) => g.len(),
            Err(e) => e.into_inner().len(),
        };
        assert!(cache_len <= PLAN_CACHE_CAP);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn prelim_ascii_triggers_only_include_tab_lf_cr_and_space() {
        let mut enabled_all = 0u16;
        for &rule in crate::RuleId::ALL {
            enabled_all |= super::prelim_bit(rule);
        }
        assert_ne!(enabled_all, 0);
        let edition = crate::Edition::U18;
        for byte in 0u8..128 {
            let scalar = char::from(byte);
            let facts = super::ScalarFacts::of(edition, scalar);
            let mask = super::prelim_trigger_mask(edition, scalar, facts, enabled_all);
            if matches!(byte, b'\t' | b'\n' | b'\r' | b' ') {
                let _ = mask;
            } else {
                assert_eq!(
                    mask, 0,
                    "unexpected prelim trigger for ASCII byte {byte:#04x}"
                );
            }
        }
    }
}
