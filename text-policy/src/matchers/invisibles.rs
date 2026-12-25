//! `invisibles@1`: format and default-ignorable scalars, except where their context gives them a
//! job. Each exemption is defined here, beside the matcher that names it.

use bounded_unicode::{JoiningType, MajorCategory};

use super::context::{
    NonJoinerContext, NonJoinerScan, Unresolved, ZeroWidthSpaceContext, ZeroWidthSpaceScan,
    is_direction_mark, is_jamo_separation, is_mark_after_joiner, is_registered_variation,
    is_virama, is_word_joining, resolve_script_set,
};
use super::{Emit, Event, Start, emoji};
use crate::{Class, Edition, Exhaustion, MatchKind, range_value};

/// U+09CD BENGALI SIGN VIRAMA.
const BENGALI_VIRAMA: char = '\u{09CD}';
/// U+034F COMBINING GRAPHEME JOINER.
const CGJ: char = '\u{034F}';
/// U+05BD HEBREW POINT METEG.
const METEG: char = '\u{05BD}';
/// U+180E MONGOLIAN VOWEL SEPARATOR.
const MVS: char = '\u{180E}';

/// Whether `letter` is a letter of Hudum, the Mongolian script of Mongolian, or of Hudum Ali Gali:
/// U+1820 to U+1842, and the Ali Gali letters other than the Todo and Manchu ones. The Unicode
/// Standard limits the separated final vowel to these (section 13.5, "Special Shaping for
/// Separated Vowels").
const fn is_hudum_letter(letter: char) -> bool {
    matches!(
        letter,
        '\u{1820}'..='\u{1842}' | '\u{1880}'..='\u{1884}' | '\u{1887}'..='\u{1897}' | '\u{18A6}' | '\u{18A7}'
    )
}

/// Whether the U+180E at the end of `before` and before `rest` separates a word-final vowel: a
/// Hudum letter, optionally followed by one free variation selector, then U+180E, then U+1820 A
/// or U+1821 E, then the end of the word. The Unicode Standard documents this break as lexical:
/// qana with a separated final a, `182C 1820 1828 180E 1820`, is a different word from qana
/// without it (section 13.5, Figure 13-10).
fn separated_final_vowel(before: &str, rest: &str, opens: impl Fn(char) -> bool) -> bool {
    let mut back = before.chars().rev();
    let letter = match back.next() {
        Some('\u{180B}'..='\u{180D}' | '\u{180F}') => back.next(),
        other => other,
    };
    let mut ahead = rest.chars();
    letter.is_some_and(is_hudum_letter)
        && matches!(ahead.next(), Some('\u{1820}' | '\u{1821}'))
        && ahead.next().is_none_or(opens)
}

/// Whether the joiner `joiner` between the consonant `letter` and `virama` asks for a form The
/// Unicode Standard documents for that script, when a consonant of the script follows the
/// virama: RA without a reph, the next consonant reduced, in Devanagari (section 12.1,
/// "Alternative Forms of Cluster-Initial RA"), Telugu (12.7, "Reph") and Kannada (12.8,
/// "Consonant Clusters Involving RA"); a final half-form in Oriya (12.1, Figure 12-7); the
/// traditional ligature with ZWJ and the reformed open form with ZWNJ in Malayalam (12.9, Table
/// 12-39); a touching conjunct in Sinhala (13.2, "Virama and Consonant Forms"). Bengali has its
/// own, wider rule.
fn before_virama_documented(joiner: char, letter: char, virama: char) -> bool {
    match virama {
        // DEVANAGARI SIGN VIRAMA, after RA.
        '\u{094D}' => joiner == '\u{200D}' && letter == '\u{0930}',
        // ORIYA SIGN VIRAMA.
        '\u{0B4D}' => joiner == '\u{200D}',
        // TELUGU SIGN VIRAMA, after RA.
        '\u{0C4D}' => joiner == '\u{200D}' && letter == '\u{0C30}',
        // KANNADA SIGN VIRAMA, after RA.
        '\u{0CCD}' => joiner == '\u{200D}' && letter == '\u{0CB0}',
        // MALAYALAM SIGN VIRAMA, either joiner.
        '\u{0D4D}' => true,
        // SINHALA SIGN AL-LAKUNA.
        '\u{0DCA}' => joiner == '\u{200D}',
        _ => false,
    }
}

/// Whether `joiner` between `before` and `after` requests or blocks a ligature that a source
/// documents: the Bengali consonant-vowel ligatures of The Unicode Standard, section 12.2, Table
/// 12-15 and Figures 12-12 and 12-13; the Oriya om, O and candrabindu (12.5, Table 12-27); and the
/// Marathi vowel of "apple" written A ZWJ CANDRA E (CDAC GIST, Unicode document L2/07-255; new
/// text has U+0972, section 12.1, Table 12-1). The Bengali jihvamuliya and upadhmaniya before a
/// consonant (12.2, "Jihvamuliya and Upadhmaniya") take ZWNJ, and only it, for their linear form,
/// which `Script_Extensions` decides in the caller.
fn ligature_request(joiner: char, before: char, after: char) -> bool {
    matches!(
        (before, after),
        ('\u{0997}', '\u{09C1}')
            | ('\u{09B0}', '\u{09C1}' | '\u{09C2}')
            | ('\u{09B6}', '\u{09C1}')
            | ('\u{09B9}', '\u{09C1}' | '\u{09C3}')
            | ('\u{0B13}', '\u{0B01}')
    ) || (joiner == '\u{200D}' && before == '\u{0905}' && after == '\u{0945}')
}

/// Why `invisibles@1` passes a format or default-ignorable scalar in its context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvisibleExemption {
    /// U+200C or U+200D immediately after a virama (`Canonical_Combining_Class=9`); U+200D
    /// between a Bengali letter and the Bengali virama, as in ra-phala; or a joiner between a
    /// consonant and its script's virama, before a consonant, where the script documents it, as
    /// RA ZWJ VIRAMA in Devanagari, Telugu and Kannada or C ZWNJ VIRAMA C in Malayalam.
    ViramaJoiner,
    /// U+200C between two letters of one cursive-joining script, or between an Arabic-script
    /// digit and a letter, as before a Persian suffix, past combining marks.
    JoiningZwnj,
    /// U+200B between Southeast Asian letters, where it marks a word break; of a run of them
    /// there, the first.
    WordBreakZwsp,
    /// A variation selector directly after its registered standardized or ideographic base.
    RegisteredVariation,
    /// A scalar inside a listed emoji spelling, registered emoji pair or valid flag sequence, or
    /// one U+FE0E or U+FE0F that ends its grapheme cluster directly after any scalar with the
    /// Emoji property. Keyboards and emoji pickers add U+FE0F after emoji that have no
    /// registered variation sequence, and one selector after an emoji carries at most one bit.
    EmojiSequence,
    /// U+200D after a letter that joins on both sides, at the end of a word, where it shows the
    /// letter's joined form, as in a Persian abbreviation; or U+200D at the start of a word
    /// before an Arabic letter that joins on its right, which shows that letter's final or medial
    /// form.
    JoiningFormZwj,
    /// U+200B or U+2060 between two Hangul compatibility jamo, which it keeps apart as separate
    /// letters.
    JamoSeparator,
    /// U+034F between two combining marks whose canonical combining classes, both nonzero,
    /// descend, where it keeps them in the order written instead of the one NFC would give.
    ReorderingCgj,
    /// U+200C or U+200D between a Hebrew point and U+05BD HEBREW POINT METEG, which places the
    /// meteg beside the point.
    MetegJoiner,
    /// U+200D after an Arabic letter that joins on both sides and before one that joins on its
    /// right, which connects them without a ligature, as ZWJ ZWNJ ZWJ does, for backward
    /// compatibility; and ZWJ ZWNJ or ZWJ ZWNJ ZWJ between two Arabic letters, which shows the
    /// first in its joined form and the second alone or in its joined form.
    ArabicLigatureControl,
    /// U+200D or U+200C that requests or blocks a documented Indic ligature: a Bengali consonant
    /// and vowel sign, the Oriya om, the linear form of a Bengali jihvamuliya or upadhmaniya
    /// before a consonant, or the Marathi A ZWJ CANDRA E.
    IndicLigatureControl,
    /// U+180E MONGOLIAN VOWEL SEPARATOR between a Hudum letter, optionally followed by a free
    /// variation selector, and a final U+1820 A or U+1821 E at the end of a word: the separated
    /// final vowel, which tells two words apart.
    VowelSeparator,
}

impl InvisibleExemption {
    /// Every exemption, in identifier order of the inspection vocabulary.
    pub const ALL: [Self; 12] = [
        Self::ViramaJoiner,
        Self::JoiningZwnj,
        Self::WordBreakZwsp,
        Self::RegisteredVariation,
        Self::EmojiSequence,
        Self::JoiningFormZwj,
        Self::JamoSeparator,
        Self::ReorderingCgj,
        Self::MetegJoiner,
        Self::ArabicLigatureControl,
        Self::IndicLigatureControl,
        Self::VowelSeparator,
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
            Self::JamoSeparator => "jamo-separator",
            Self::ReorderingCgj => "reordering-cgj",
            Self::MetegJoiner => "meteg-joiner",
            Self::ArabicLigatureControl => "arabic-ligature-control",
            Self::IndicLigatureControl => "indic-ligature-control",
            Self::VowelSeparator => "vowel-separator",
        }
    }
}

/// Each format or default-ignorable scalar other than U+00AD, the direction marks, the prepended
/// concatenation marks and a U+2060 that `word-joiners@1` matches that no exemption passes, a run
/// of tag payload scalars inside one cluster as one occurrence, and each exempted scalar with its
/// exemption. A U+200B after the first of a run at a word break is a `RepeatedWordBreak` match,
/// and a joiner directly before an Arabic-script mark after an Arabic letter a `MarkAfterJoiner`
/// match. A joiner or zero-width space in a spelling that real text uses but no source documents
/// has the match kind that names the spelling, such as `ChilluNonJoiner`; a ZWJ and a ZWNJ
/// together after a virama are one `ViramaJoinerPair` match.
pub(super) fn invisibles(
    edition: Edition,
    text: &str,
    start: Start,
    emit: &mut Emit<'_>,
) -> Result<(), Exhaustion> {
    let bengali = resolve_script_set(edition, &["Beng"]);
    let arabic = resolve_script_set(edition, &["Arab"]);
    let hebrew = resolve_script_set(edition, &["Hebr"]);
    let unicode = edition.unicode();
    let arabic_letter = |c: char| {
        unicode
            .letter_scripts(c)
            .is_some_and(|scripts| scripts.intersects(arabic))
    };
    let joins_right = |c: char| {
        arabic_letter(c)
            && matches!(
                unicode.joining_type(c),
                JoiningType::Dual | JoiningType::Right
            )
    };
    let opens = |c: char| {
        edition.classes(c).contains(Class::WhiteSpace)
            || unicode.major_category(c) == MajorCategory::Punctuation
    };
    // Where the latest Arabic ligature-control sequence ends: its later joiners pass with it.
    let mut control_until = 0usize;
    // Where the latest joiner pair after a virama ends: its second joiner is in its match.
    let mut pair_until = 0usize;
    let mut previous = None;
    // The latest scalar that is not a combining mark.
    let mut prev_base: Option<char> = None;
    let mut non_joiners = NonJoinerScan::new();
    let mut spaces = ZeroWidthSpaceScan::new();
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
                // The signature that starts the input is not there for the neighbourhood tests,
                // as `paste-debris@1` deletes it.
                let signature = scalar == '\u{FEFF}' && at == 0 && start == Start::Input;
                if !signature {
                    non_joiners.advance(edition, scalar);
                }
                let space = if scalar == '\u{200B}' {
                    Some(spaces.classify(edition, text, end)?)
                } else {
                    None
                };
                if !signature {
                    spaces.advance(scalar);
                }
                let prev_scalar = previous;
                let rest = text.get(end..).ok_or(Exhaustion::Internal)?;
                let next = rest.chars().next();
                let after_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                    && prev_scalar.is_some_and(|c| is_virama(edition, c));
                // Both joiners after a virama, in either order: which the word needs is
                // unresolved, so they are one match.
                let pair = after_virama
                    && matches!(
                        (scalar, next),
                        ('\u{200D}', Some('\u{200C}')) | ('\u{200C}', Some('\u{200D}'))
                    );
                let unresolved = match (non_joiner, space) {
                    (Some(NonJoinerContext::Unresolved(spelling)), _) => Some(match spelling {
                        Unresolved::ViramaJoinerPair => MatchKind::ViramaJoinerPair,
                        Unresolved::Chillu => MatchKind::ChilluNonJoiner { scalar },
                        Unresolved::OlChiki => MatchKind::OlChikiNonJoiner { scalar },
                        Unresolved::SinhalaVowelSign => {
                            MatchKind::SinhalaVowelSignNonJoiner { scalar }
                        }
                    }),
                    (_, Some(ZeroWidthSpaceContext::ViramaBoundary)) => {
                        Some(MatchKind::ViramaZeroWidthSpace { scalar })
                    }
                    _ => None,
                };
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
                // letter's joined form; one starting a word before an Arabic letter that joins on
                // its right shows that letter's final or medial form (section 23.2, "Cursive
                // Connection", Figure 23-2).
                let joining_form = scalar == '\u{200D}'
                    && ((prev_base.is_some_and(|c| unicode.joining_type(c) == JoiningType::Dual)
                        && next.is_none_or(opens))
                        || (prev_scalar.is_none_or(opens) && next.is_some_and(joins_right)));
                // Between an Arabic letter that joins on both sides and one that joins on its
                // right, ZWJ alone acts as ZWJ ZWNJ ZWJ, for backward compatibility: both joined,
                // no ligature (section 23.2, "Cursive Connection and Ligatures"); ZWJ ZWNJ
                // between two Arabic letters shows the first joined and the second alone.
                let control = if at < control_until {
                    matches!(scalar, '\u{200C}' | '\u{200D}')
                } else if scalar == '\u{200D}'
                    && prev_base.is_some_and(|c| {
                        arabic_letter(c) && unicode.joining_type(c) == JoiningType::Dual
                    })
                {
                    let mut ahead = rest.char_indices();
                    let sequence = match (ahead.next(), ahead.next()) {
                        (Some((_, letter)), _) if joins_right(letter) => Some(0),
                        (Some((_, '\u{200C}')), Some((_, letter))) if arabic_letter(letter) => {
                            Some('\u{200C}'.len_utf8())
                        }
                        (Some((_, '\u{200C}')), Some((_, '\u{200D}')))
                            if ahead.next().is_some_and(|(_, letter)| joins_right(letter)) =>
                        {
                            Some('\u{200C}'.len_utf8() + '\u{200D}'.len_utf8())
                        }
                        _ => None,
                    };
                    if let Some(len) = sequence {
                        control_until = end + len;
                    }
                    sequence.is_some()
                } else {
                    false
                };
                // A joiner between a consonant and its script's virama, before a consonant of
                // that script, asks for a documented form of the cluster.
                let before_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                    && prev_scalar.is_some_and(|letter| {
                        let mut ahead = rest.chars();
                        ahead
                            .next()
                            .zip(ahead.next())
                            .is_some_and(|(virama, after)| {
                                before_virama_documented(scalar, letter, virama)
                                    && [letter, after].iter().all(|&c| {
                                        unicode
                                            .letter_scripts(c)
                                            .zip(unicode.mark_scripts(virama))
                                            .is_some_and(|(letter, mark)| letter.intersects(mark))
                                    })
                            })
                    });
                // The Bengali consonants, KA to HA and the letters after them.
                let bengali_consonant = |c: char| {
                    matches!(c, '\u{0995}'..='\u{09B9}' | '\u{09CE}' | '\u{09DC}'..='\u{09DF}' | '\u{09F0}' | '\u{09F1}')
                };
                let indic_ligature = matches!(scalar, '\u{200C}' | '\u{200D}')
                    && prev_scalar.zip(next).is_some_and(|(before, after)| {
                        ligature_request(scalar, before, after)
                            || (scalar == '\u{200C}'
                                && matches!(before, '\u{1CF5}' | '\u{1CF6}')
                                && bengali_consonant(after))
                    });
                // ZWNJ or ZWJ between a Hebrew point and a meteg places the meteg beside that
                // point (section 9.1, "Meteg").
                let meteg = matches!(scalar, '\u{200C}' | '\u{200D}')
                    && next == Some(METEG)
                    && prev_scalar.is_some_and(|c| {
                        c != METEG
                            && unicode.combining_class(c) > 0
                            && unicode
                                .mark_scripts(c)
                                .is_some_and(|scripts| scripts.intersects(hebrew))
                    });
                // CGJ between two marks whose nonzero combining classes descend keeps them in
                // the written order, which NFC would otherwise swap (section 23.2, "Combining
                // Grapheme Joiner").
                let reordering = scalar == CGJ
                    && prev_scalar.zip(next).is_some_and(|(before, after)| {
                        let (before, after) = (
                            unicode.combining_class(before),
                            unicode.combining_class(after),
                        );
                        after > 0 && before > after
                    });
                // A Mongolian vowel separator before a word-final A or E separates that vowel
                // (section 13.5, "Special Shaping for Separated Vowels").
                let vowel_separator = scalar == MVS
                    && separated_final_vowel(
                        text.get(..at).ok_or(Exhaustion::Internal)?,
                        rest,
                        opens,
                    );
                // A vowel mark after a joiner belongs before it (section 9.2, "Joiners").
                let mark_after_joiner = matches!(scalar, '\u{200C}' | '\u{200D}')
                    && is_mark_after_joiner(edition, prev_base, next);
                // A word joiner between two visible characters, or bracketing a thin space
                // between them, is `word-joiners@1`'s.
                let word_joiner = scalar == '\u{2060}' && is_word_joining(edition, text, at);
                // One presentation selector ending the cluster after any emoji, as emoji pickers
                // write it, registered or not.
                #[cfg(feature = "emoji-data")]
                let emoji_selector = offset > 0
                    && end == base + cluster.len()
                    && matches!(scalar, '\u{FE0E}' | '\u{FE0F}')
                    && prev_scalar.is_some_and(|c| range_value(edition.tables().emoji, c));
                #[cfg(not(feature = "emoji-data"))]
                let emoji_selector = false;
                previous = Some(scalar);
                if !edition.unicode().is_mark(scalar) {
                    prev_base = Some(scalar);
                }
                if !tag_payload && let Some(start) = payload_start.take() {
                    emit(Event::complete(start..at, MatchKind::TagPayload))?;
                }
                // U+00AD SOFT HYPHEN has its own rule, `soft-hyphens@1`, the direction marks
                // theirs, `direction-marks@1`, and a word joiner between visible characters
                // `word-joiners@1`. A prepended concatenation mark, such as U+0600 ARABIC NUMBER
                // SIGN, is a visible sign spanning what follows it, which Unicode shows even with
                // no digit after it (section 9.2, "Signs Spanning Numbers"), not an invisible
                // character, though its category is Cf.
                if !(classes.contains(Class::Format) || classes.contains(Class::DefaultIgnorable))
                    || scalar == '\u{00AD}'
                    || is_direction_mark(scalar)
                    || word_joiner
                    || range_value(edition.tables().prepended_concatenation_marks, scalar)
                {
                    continue;
                }
                if at < pair_until {
                    continue;
                }
                if pair {
                    pair_until = end + next.map_or(0, char::len_utf8);
                    emit(Event::complete(at..pair_until, MatchKind::ViramaJoinerPair))?;
                    continue;
                }
                if let Some(kind) = unresolved {
                    emit(Event::complete(at..end, kind))?;
                    continue;
                }
                // Paste debris matches here too, as U+200B outside a word break does, so a policy
                // that refuses invisibles without repairing paste debris still refuses it.
                let exemption = if (after_virama && non_joiner != Some(NonJoinerContext::Debris))
                    || before_bengali_virama
                    || before_virama
                {
                    Some(InvisibleExemption::ViramaJoiner)
                } else if joining_form {
                    Some(InvisibleExemption::JoiningFormZwj)
                } else if control {
                    Some(InvisibleExemption::ArabicLigatureControl)
                } else if indic_ligature {
                    Some(InvisibleExemption::IndicLigatureControl)
                } else if meteg {
                    Some(InvisibleExemption::MetegJoiner)
                } else if reordering {
                    Some(InvisibleExemption::ReorderingCgj)
                } else if vowel_separator {
                    Some(InvisibleExemption::VowelSeparator)
                } else if space == Some(ZeroWidthSpaceContext::JamoSeparation)
                    || (scalar == '\u{2060}' && is_jamo_separation(prev_scalar, next))
                {
                    Some(InvisibleExemption::JamoSeparator)
                } else if space == Some(ZeroWidthSpaceContext::WordBreak) {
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
                    None if space == Some(ZeroWidthSpaceContext::RepeatedWordBreak) => emit(
                        Event::complete(at..end, MatchKind::RepeatedWordBreak { scalar }),
                    )?,
                    None if mark_after_joiner => emit(Event::complete(
                        at..end,
                        MatchKind::MarkAfterJoiner { scalar },
                    ))?,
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
