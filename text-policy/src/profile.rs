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

pub(crate) const PRELIMINARY_REPAIR_ORDER: [RuleId; 10] = [
    RuleId::CR_V1,
    RuleId::SOFT_HYPHENS_V1,
    RuleId::DIRECTION_MARKS_V1,
    RuleId::PASTE_DEBRIS_V1,
    RuleId::WORD_JOINERS_V1,
    RuleId::SPACE_VARIANTS_V1,
    RuleId::HYPHEN_VARIANTS_V1,
    RuleId::LINE_END_WHITESPACE_V1,
    RuleId::OUTER_WHITESPACE_V1,
    RuleId::LATIN_LIGATURES_V1,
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
        RuleId::NON_NFC_V1.descriptor().repair_priority(),
        Some(p) if p as usize == PRELIMINARY_REPAIR_ORDER.len() + 1
    ));
};

/// Every matcher in `core@1` priority order: each catalogue rule at its descriptor's priority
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

impl CompiledPlan {
    #[allow(clippy::indexing_slicing)] // Priorities 1..=ALL_MATCHERS.len() and Unit::ALL 0..4 are compile-time bounded.
    pub(crate) fn new(
        edition: Edition,
        repertoire: &Repertoire,
        rules: &RuleTable,
        limits: &Limits,
        bom: BomMode,
    ) -> Result<Self, BuildError> {
        #[cfg(all(feature = "edition-u18", feature = "emoji-data", feature = "ivd-data"))]
        {
            use crate::PresetId;
            use std::sync::OnceLock;
            if edition == Edition::U18_0_2026
                && repertoire.is_unrestricted()
                && *limits == Limits::default()
            {
                static LABEL_PLAN: OnceLock<CompiledPlan> = OnceLock::new();
                static PROSE_PLAN: OnceLock<CompiledPlan> = OnceLock::new();
                static SOURCE_PLAN: OnceLock<CompiledPlan> = OnceLock::new();
                let slot = if *rules == PresetId::LABEL_V1.table()
                    && bom == PresetId::LABEL_V1.bom()
                {
                    Some((&LABEL_PLAN, PresetId::LABEL_V1))
                } else if *rules == PresetId::PROSE_V1.table() && bom == PresetId::PROSE_V1.bom() {
                    Some((&PROSE_PLAN, PresetId::PROSE_V1))
                } else if *rules == PresetId::SOURCE_V1.table() && bom == PresetId::SOURCE_V1.bom()
                {
                    Some((&SOURCE_PLAN, PresetId::SOURCE_V1))
                } else {
                    None
                };
                if let Some((cell, preset)) = slot {
                    if let Some(plan) = cell.get() {
                        return Ok(plan.clone());
                    }
                    let built = Self::build_uncached(edition, repertoire, rules, limits, bom)?;
                    let _ = preset;
                    return Ok(cell.get_or_init(|| built).clone());
                }
            }
        }
        Self::build_uncached(edition, repertoire, rules, limits, bom)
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
            Edition::U18_0_2026,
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
        Edition::U18_0_2026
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
            let profile = PolicyBuilder::new(Edition::U18_0_2026)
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
            let mut builder = PolicyBuilder::new(Edition::U18_0_2026);
            let mut has_repertoire = false;
            for &rule in RuleId::ALL
                .iter()
                .filter(|&&rule| rule != RuleId::NON_NFC_V1)
            {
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
                builder = builder.repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()));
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
                .action(RuleId::NON_NFC_V1, Action::Repair)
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
        let policy = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::unrestricted())
            .action(RuleId::PASTE_DEBRIS_V1, Action::Repair)
            .action(RuleId::NON_NFC_V1, Action::Repair)
            .build()
            .unwrap();
        // Before NFC, U+0303 has Thai in its Script_Extensions, so paste-debris@1 keeps the
        // U+200B before U+0E01. NFC makes U+00E3, which does not, so the output still matches.
        let Admission::Refuse(refused) = policy
            .admit("a\u{0303}\u{200B}\u{0E01}", &Options::for_max_input(64))
            .unwrap()
        else {
            panic!("the output still matching paste-debris@1 passed");
        };
        assert_eq!(refused.at(), CheckPoint::Output);
        assert_eq!(refused.total(), 1);
        let [violation] = refused.violations() else {
            panic!("{refused:?}");
        };
        assert_eq!(
            *violation.reason(),
            Reason::RepairConflict {
                id: RuleId::PASTE_DEBRIS_V1,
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
        let mut builder = PolicyBuilder::new(Edition::U18_0_2026)
            .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()));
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
            id: "emoji@1",
        };
        assert_eq!(disabled.disabled_feature(), Some(("emoji-data", "emoji@1")));
        assert_eq!(super::BuildError::EmptyPacks.disabled_feature(), None);
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn prelim_ascii_triggers_only_include_tab_lf_cr_and_space() {
        let mut enabled_all = 0u16;
        for &rule in crate::RuleId::ALL {
            enabled_all |= super::prelim_bit(rule);
        }
        assert_ne!(enabled_all, 0);
        let edition = crate::Edition::U18_0_2026;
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
