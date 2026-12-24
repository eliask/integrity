//! `invisibles@1`: format and default-ignorable scalars, except where their context gives them a
//! job. Each exemption is defined here, beside the matcher that names it.

use bounded_unicode::{JoiningType, MajorCategory};

use super::context::{
    NonJoinerContext, NonJoinerScan, is_direction_mark, is_registered_variation,
    is_unconditional_paste_debris, is_word_break, resolve_script_set,
};
use super::{Emit, Event, emoji};
use crate::{Class, Edition, Exhaustion, MatchKind, range_value};

/// U+09CD BENGALI SIGN VIRAMA.
const BENGALI_VIRAMA: char = '\u{09CD}';

/// Why `invisibles@1` passes a format or default-ignorable scalar in its context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvisibleExemption {
    /// U+200C or U+200D immediately after a virama (`Canonical_Combining_Class=9`), or U+200D
    /// between a Bengali letter and the Bengali virama, as in ra-phala `র‍্য`.
    ViramaJoiner,
    /// U+200C between two letters of one cursive-joining script, or between an Arabic-script
    /// digit and a letter, as before a Persian suffix, past combining marks.
    JoiningZwnj,
    /// U+200B between Southeast Asian letters, where it marks a word break.
    WordBreakZwsp,
    /// A variation selector directly after its registered standardized or ideographic base.
    RegisteredVariation,
    /// A scalar inside a listed emoji spelling, registered emoji pair or valid flag sequence, or
    /// one U+FE0E or U+FE0F that ends its grapheme cluster directly after any scalar with the
    /// Emoji property. Keyboards and emoji pickers add U+FE0F after emoji that have no
    /// registered variation sequence, and one selector after an emoji carries at most one bit.
    EmojiSequence,
    /// U+200D after a letter that joins on both sides, at the end of a word, where it shows the
    /// letter's joined form, as in a Persian abbreviation.
    JoiningFormZwj,
}

impl InvisibleExemption {
    /// Every exemption, in identifier order of the inspection vocabulary.
    pub const ALL: [Self; 6] = [
        Self::ViramaJoiner,
        Self::JoiningZwnj,
        Self::WordBreakZwsp,
        Self::RegisteredVariation,
        Self::EmojiSequence,
        Self::JoiningFormZwj,
    ];

    /// Short identifier, as in `exempt/invisibles@1/word-break-zwsp`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::ViramaJoiner => "virama-joiner",
            Self::JoiningZwnj => "joining-zwnj",
            Self::WordBreakZwsp => "word-break-zwsp",
            Self::RegisteredVariation => "registered-variation",
            Self::EmojiSequence => "emoji-sequence",
            Self::JoiningFormZwj => "joining-form-zwj",
        }
    }
}

/// Each format or default-ignorable scalar other than U+00AD and the direction marks that no
/// exemption passes, a run of
/// tag payload scalars inside one cluster as one occurrence, and each exempted scalar with its
/// exemption.
pub(super) fn invisibles(
    edition: Edition,
    text: &str,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    if !edition.unicode().has_emoji_data() {
        return Err(Exhaustion::Internal);
    }
    let bengali = resolve_script_set(edition, &["Beng"]);
    let mut previous = None;
    let mut prev_zwsp = None;
    // The latest scalar that is not a combining mark.
    let mut prev_base: Option<char> = None;
    let mut non_joiners = NonJoinerScan::new();
    edition
        .unicode()
        .grapheme_clusters(text, true, |base, cluster| {
            let mut listed = None;
            let mut payload_start = None;
            for (offset, scalar) in cluster.char_indices() {
                let at = base + offset;
                let end = at + scalar.len_utf8();
                let classes = edition.classes(scalar);
                let tag_payload = classes.contains(Class::TagPayload);
                let non_joiner = if scalar == '\u{200C}' {
                    Some(non_joiners.classify(edition, text, end)?)
                } else {
                    None
                };
                non_joiners.advance(edition, scalar);
                let prev_scalar = previous;
                let prev_zwsp_scalar = prev_zwsp;
                let rest = text.get(end..).ok_or(Exhaustion::Internal)?;
                let after_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                    && prev_scalar.is_some_and(|c| edition.unicode().combining_class(c) == 9);
                // Bengali writes ra-phala as RA, ZWJ, VIRAMA, YA, so that RA keeps its form
                // instead of becoming a reph; the joiner may stand before the virama after any
                // consonant (The Unicode Standard, section 12.2, "Interaction of Repha and
                // Ya-phalaa").
                let before_bengali_virama = scalar == '\u{200D}'
                    && rest.starts_with(BENGALI_VIRAMA)
                    && prev_scalar.is_some_and(|c| {
                        edition
                            .unicode()
                            .letter_scripts(c)
                            .is_some_and(|scripts| scripts.intersects(bengali))
                    });
                // A joiner after a letter that joins on both sides, ending a word, shows that
                // letter's joined form (section 23.2, "Cursive Connection").
                let joining_form = scalar == '\u{200D}'
                    && prev_base
                        .is_some_and(|c| edition.unicode().joining_type(c) == JoiningType::Dual)
                    && rest.chars().next().is_none_or(|next| {
                        edition.classes(next).contains(Class::WhiteSpace)
                            || edition.unicode().major_category(next) == MajorCategory::Punctuation
                    });
                // One presentation selector ending the cluster after any emoji, as emoji pickers
                // write it, registered or not.
                let emoji_selector = offset > 0
                    && end == base + cluster.len()
                    && matches!(scalar, '\u{FE0E}' | '\u{FE0F}')
                    && prev_scalar.is_some_and(|c| range_value(edition.tables().emoji, c));
                previous = Some(scalar);
                if !edition.unicode().is_mark(scalar) {
                    prev_base = Some(scalar);
                }
                if !is_unconditional_paste_debris(scalar) {
                    prev_zwsp = Some(scalar);
                }
                if !tag_payload && let Some(start) = payload_start.take() {
                    emit(Event::complete(start..at, MatchKind::TagPayload))?;
                }
                // U+00AD SOFT HYPHEN has its own rule, `soft-hyphens@1`, and the direction marks
                // theirs, `direction-marks@1`.
                if !(classes.contains(Class::Format) || classes.contains(Class::DefaultIgnorable))
                    || scalar == '\u{00AD}'
                    || is_direction_mark(scalar)
                {
                    continue;
                }
                // Paste debris matches here too, as U+200B outside a word break does, so a policy
                // that refuses invisibles without repairing paste debris still refuses it.
                let exemption = if (after_virama && non_joiner != Some(NonJoinerContext::Debris))
                    || before_bengali_virama
                {
                    Some(InvisibleExemption::ViramaJoiner)
                } else if joining_form {
                    Some(InvisibleExemption::JoiningFormZwj)
                } else if scalar == '\u{200B}' && is_word_break(edition, prev_zwsp_scalar, rest) {
                    Some(InvisibleExemption::WordBreakZwsp)
                } else if non_joiner == Some(NonJoinerContext::Orthographic) {
                    Some(InvisibleExemption::JoiningZwnj)
                } else if offset > 0
                    && classes.contains(Class::VariationSelector)
                    && prev_scalar
                        .is_some_and(|base| is_registered_variation(edition, base, scalar))
                {
                    Some(InvisibleExemption::RegisteredVariation)
                } else if emoji_selector
                    || *listed.get_or_insert_with(|| emoji::listed_cluster(edition, cluster))
                {
                    Some(InvisibleExemption::EmojiSequence)
                } else {
                    None
                };
                match exemption {
                    Some(exemption) => emit(Event::Exempt {
                        span: at..end,
                        exemption,
                    })?,
                    None if tag_payload => {
                        payload_start.get_or_insert(at);
                    }
                    None => emit(Event::complete(
                        at..end,
                        MatchKind::Scalar { scalar, classes },
                    ))?,
                }
            }
            if let Some(start) = payload_start {
                emit(Event::complete(
                    start..base + cluster.len(),
                    MatchKind::TagPayload,
                ))?;
            }
            Ok(())
        })
}
