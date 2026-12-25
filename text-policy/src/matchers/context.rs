//! Contextual predicates that several matchers, and the repairs' structural checks, share.

use bounded_unicode::{JoiningType, MajorCategory, ScriptSet, VariationSequenceKind};

use crate::{Class, Edition};

pub(crate) const fn is_line_break(scalar: char) -> bool {
    matches!(scalar, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK and U+061C ARABIC LETTER MARK: the
/// direction marks, which `direction-marks@1` matches and `bidi-controls@1` and `invisibles@1`
/// leave to it.
pub(crate) const fn is_direction_mark(scalar: char) -> bool {
    matches!(scalar, '\u{200E}' | '\u{200F}' | '\u{061C}')
}

#[cfg(test)]
#[cfg(all(test, feature = "edition-u18"))]
pub(crate) fn is_horizontal_whitespace(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace) && !is_line_break(scalar)
}

/// Horizontal spaces trimmed by `line-end-whitespace@1`: U+0009 CHARACTER TABULATION and every
/// `General_Category=Zs` scalar in the edition except U+1680 OGHAM SPACE MARK, which is visible.
/// Exotic controls and separators (U+000B, U+000C, U+0085, U+1680, U+2028, U+2029) are left for
/// their own rules.
pub(crate) fn is_line_end_space(edition: Edition, scalar: char) -> bool {
    scalar == '\t'
        || (edition.unicode().major_category(scalar) == MajorCategory::Separator
            && !is_line_break(scalar)
            && scalar != '\u{1680}')
}

/// Edge whitespace trimmed by `outer-whitespace@1`: [`is_line_end_space`] plus U+000A LINE FEED
/// and U+000D CARRIAGE RETURN. Exotic controls and separators (U+000B, U+000C, U+0085, U+1680,
/// U+2028, U+2029) are left for their own rules.
#[cfg(test)]
#[cfg(all(test, feature = "edition-u18"))]
pub(crate) fn is_outer_whitespace(edition: Edition, scalar: char) -> bool {
    matches!(scalar, '\n' | '\r') || is_line_end_space(edition, scalar)
}

/// The unresolved spellings of a U+200C, each read past the earlier U+200C of its run. One after
/// a virama at the end of a word is not among them: keyboards for the Indic scripts delete it
/// before a space or punctuation, and no source gives it a job, so it is paste debris.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Unresolved {
    /// After U+200D after a virama: the second of a joiner pair.
    ViramaJoinerPair,
    /// After a Malayalam chillu, U+0D54 to U+0D56 or U+0D7A to U+0D7F.
    Chillu,
    /// After an Ol Chiki letter.
    OlChiki,
    /// After a Sinhala vowel sign on a Sinhala letter.
    SinhalaVowelSign,
}

/// Whether `scalar` is a virama: `Canonical_Combining_Class=9`.
pub(crate) fn is_virama(edition: Edition, scalar: char) -> bool {
    edition.unicode().combining_class(scalar) == 9
}

/// Whether `letter` is a letter of a script that `virama`, a mark, belongs to.
fn shares_virama_script(edition: Edition, virama: char, letter: char) -> bool {
    let unicode = edition.unicode();
    unicode
        .mark_scripts(virama)
        .zip(unicode.letter_scripts(letter))
        .is_some_and(|(mark, letter)| mark.intersects(letter))
}

/// The Sinhala dependent vowel signs: U+0DCF to U+0DDF, other than U+0DD5, U+0DD7 and the
/// al-lakuna U+0DCA, and U+0DF2 and U+0DF3.
const fn is_sinhala_vowel_sign(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{0DCF}'..='\u{0DD4}' | '\u{0DD6}' | '\u{0DD8}'..='\u{0DDF}' | '\u{0DF2}' | '\u{0DF3}'
    )
}

/// The Malayalam chillus: U+0D54 to U+0D56 and U+0D7A to U+0D7F.
const fn is_chillu(scalar: char) -> bool {
    matches!(scalar, '\u{0D54}'..='\u{0D56}' | '\u{0D7A}'..='\u{0D7F}')
}

/// Scalars a non-joiner's debris test looks past: combining marks, further non-joiners, U+200B
/// and U+2060, which `paste-debris@1` deletes beside a non-joiner. Every one of them beside a
/// non-joiner is deleted with it, so a single repair pass leaves no debris behind; a U+2060 the
/// test reaches stands beside one of them or before a mark, so it is never in word-joining
/// context. A U+FEFF is not among them: the scans never see the one that starts the input, which
/// the repair deletes as a pasted signature, and any other stays as text for `invisibles@1` to
/// refuse. Nor is a soft hyphen: it stays unless `soft-hyphens@1` removed it in an earlier pass,
/// so the test reads it as text.
fn passed_by_debris_test(edition: Edition, scalar: char) -> bool {
    matches!(scalar, '\u{200B}' | '\u{200C}' | '\u{2060}') || edition.unicode().is_mark(scalar)
}

fn opens_text(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace)
        || edition.unicode().major_category(scalar) == MajorCategory::Punctuation
}

/// Whether a U+200C belongs to an unresolved spelling given the two latest scalars other than
/// U+200C (`previous`, `before`) and the letter a preceding mark follows (`mark_base`).
pub(crate) fn non_joiner_unresolved(
    edition: Edition,
    previous: Option<char>,
    before: Option<char>,
    mark_base: Option<char>,
) -> Option<Unresolved> {
    let unicode = edition.unicode();
    let previous = previous?;
    if previous == '\u{200D}' && before.is_some_and(|c| is_virama(edition, c)) {
        return Some(Unresolved::ViramaJoinerPair);
    }
    if is_chillu(previous) {
        return Some(Unresolved::Chillu);
    }
    let olck = resolve_script_set(edition, &["Olck"]);
    if unicode
        .letter_scripts(previous)
        .is_some_and(|scripts| scripts.intersects(olck))
    {
        return Some(Unresolved::OlChiki);
    }
    let sinh = resolve_script_set(edition, &["Sinh"]);
    if is_sinhala_vowel_sign(previous)
        && mark_base.is_some_and(|letter| {
            unicode
                .letter_scripts(letter)
                .is_some_and(|scripts| scripts.intersects(sinh))
        })
    {
        return Some(Unresolved::SinhalaVowelSign);
    }
    None
}

/// Whether a U+200C between `letter_side` (latest non-mark) and `after_non_mark` (first non-mark
/// after the non-joiner) is orthographic (two letters sharing a cursive-joining script).
pub(crate) fn non_joiner_is_orthographic(
    edition: Edition,
    letter_side: Option<char>,
    after_non_mark: char,
) -> bool {
    letter_side
        .and_then(|before| joining_side_scripts(edition, before))
        .zip(edition.unicode().letter_scripts(after_non_mark))
        .is_some_and(|(before, after)| {
            before
                .intersection(after)
                .intersects(edition.tables().joining_scripts)
        })
}

pub(crate) fn passed_by_debris_test_pub(edition: Edition, scalar: char) -> bool {
    passed_by_debris_test(edition, scalar)
}

pub(crate) fn opens_text_pub(edition: Edition, scalar: char) -> bool {
    opens_text(edition, scalar)
}

pub(crate) const fn in_zero_width_run_pub(scalar: char) -> bool {
    in_zero_width_run(scalar)
}

pub(crate) fn zwsp_classify_with_after(
    edition: Edition,
    before: Option<char>,
    after: Option<char>,
    seen_zwsp_before: bool,
) -> ZeroWidthSpaceContext {
    let word_break = is_word_break(edition, before, after);
    match (word_break, seen_zwsp_before) {
        (true, false) => ZeroWidthSpaceContext::WordBreak,
        (true, true) => ZeroWidthSpaceContext::RepeatedWordBreak,
        (false, false) if is_jamo_separation(before, after) => {
            ZeroWidthSpaceContext::JamoSeparation
        }
        (false, _)
            if before.zip(after).is_some_and(|(virama, letter)| {
                is_virama(edition, virama) && shares_virama_script(edition, virama, letter)
            }) =>
        {
            ZeroWidthSpaceContext::ViramaBoundary
        }
        (false, _) => ZeroWidthSpaceContext::Debris,
    }
}

/// Whether the U+200C is orthographic; helper definitions kept after removing `NonJoinerScan`.
fn joining_side_scripts(edition: Edition, before: char) -> Option<ScriptSet> {
    if matches!(before, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}') {
        return Some(resolve_script_set(edition, &["Arab"]));
    }
    edition.unicode().letter_scripts(before)
}

pub(crate) fn resolve_script_set(edition: Edition, names: &[&str]) -> ScriptSet {
    let mut set = ScriptSet::EMPTY;
    for &name in names {
        if let Some(script) = edition.unicode().script_from_name(name) {
            set = set.insert(script);
        }
    }
    set
}

const fn in_zero_width_run(scalar: char) -> bool {
    matches!(scalar, '\u{200B}' | '\u{2060}')
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ZeroWidthSpaceContext {
    WordBreak,
    RepeatedWordBreak,
    JamoSeparation,
    ViramaBoundary,
    Debris,
}

fn is_word_break(edition: Edition, before: Option<char>, after: Option<char>) -> bool {
    let unicode = edition.unicode();
    let se_asian = resolve_script_set(edition, &["Thai", "Khmr", "Laoo", "Mymr"]);
    let japanese = resolve_script_set(edition, &["Hani", "Hira", "Kana"]);
    let kana = resolve_script_set(edition, &["Hira", "Kana"]);
    let (Some(before), Some(after)) = (before, after) else {
        return false;
    };
    let before_scripts = unicode
        .letter_scripts(before)
        .or_else(|| unicode.mark_scripts(before));
    let after_scripts = unicode.letter_scripts(after);
    let (Some(before_scripts), Some(after_scripts)) = (before_scripts, after_scripts) else {
        return false;
    };
    (before_scripts.intersects(se_asian) && after_scripts.intersects(se_asian))
        || (before_scripts.intersects(japanese)
            && after_scripts.intersects(japanese)
            && (before_scripts.intersects(kana) || after_scripts.intersects(kana)))
}

pub(crate) const fn is_jamo_separation(before: Option<char>, after: Option<char>) -> bool {
    matches!(
        (before, after),
        (Some('\u{3131}'..='\u{318E}'), Some('\u{3131}'..='\u{318E}'))
    )
}

/// Pure 6-scalar-window equivalent of [`is_word_joining`] for streaming `RuleMachine`s.
pub(crate) fn is_word_joining_window(
    edition: Edition,
    back3: Option<char>,
    back2: Option<char>,
    before: Option<char>,
    after: Option<char>,
    ahead2: Option<char>,
    ahead3: Option<char>,
) -> bool {
    let visible = |scalar: char| {
        let classes = edition.classes(scalar);
        !classes.contains(Class::WhiteSpace) && !classes.contains(Class::DefaultIgnorable)
    };
    let opens = |scalar: Option<char>| scalar.is_some_and(visible);
    let closes =
        |scalar: Option<char>| scalar.is_some_and(|c| visible(c) && !edition.unicode().is_mark(c));
    match (before, after) {
        (_, Some(THIN_SPACE)) => opens(before) && ahead2 == Some('\u{2060}') && closes(ahead3),
        (Some(THIN_SPACE), _) => closes(after) && back2 == Some('\u{2060}') && opens(back3),
        _ => !is_jamo_separation(before, after) && opens(before) && closes(after),
    }
}

/// U+2009 THIN SPACE, which a word joiner on each side keeps from breaking.
const THIN_SPACE: char = '\u{2009}';

/// Whether a U+200C or U+200D after `base`, the latest scalar that is not a combining mark, and
/// directly before `next` puts an Arabic-script combining mark after the joiner, where it belongs
/// before it: `base` is an Arabic-script letter that joins (Joining_Type D, R, L or C) and
/// `next` an Arabic-script combining mark. The Unicode Standard leaves the display of that order
/// undefined (section 9.2, "Joiners").
pub(crate) fn is_mark_after_joiner(
    edition: Edition,
    base: Option<char>,
    next: Option<char>,
) -> bool {
    let unicode = edition.unicode();
    let arabic = resolve_script_set(edition, &["Arab"]);
    base.is_some_and(|base| {
        unicode
            .letter_scripts(base)
            .is_some_and(|scripts| scripts.intersects(arabic))
            && matches!(
                unicode.joining_type(base),
                JoiningType::Dual
                    | JoiningType::Right
                    | JoiningType::Left
                    | JoiningType::JoinCausing
            )
    }) && next.is_some_and(|next| {
        unicode.is_mark(next)
            && unicode
                .mark_scripts(next)
                .is_some_and(|scripts| scripts.intersects(arabic))
    })
}

/// Whether the U+00B2 SUPERSCRIPT TWO or U+00B3 SUPERSCRIPT THREE between `before` and `after`
/// is the exponent of a unit symbol, as in m U+00B2 or km U+00B3: the nearest scalar before it
/// other than a combining mark is a letter, or a full stop directly after one, as an abbreviated
/// unit ends, and the scalar after it is no digit, no combining mark and no letter of a script
/// that letter belongs to, so the exponent ends the symbol. The Unicode Standard: "The use of
/// superscript two and superscript three is common legacy practice when referring to units of
/// area and volume in general texts" (section 22.4); CLDR spells its unit symbols so.
#[cfg(all(test, feature = "edition-u18"))]
pub(crate) fn is_unit_exponent(edition: Edition, before: &str, after: &str) -> bool {
    let unicode = edition.unicode();
    let letter = |c: char| unicode.major_category(c) == MajorCategory::Letter;
    let mut back = before.chars().rev().skip_while(|&c| unicode.is_mark(c));
    let unit = match back.next() {
        Some('.') => back.next().filter(|&c| letter(c)),
        other => other.filter(|&c| letter(c)),
    };
    let Some(unit) = unit else {
        return false;
    };
    after.chars().next().is_none_or(|next| {
        let same_script = unicode
            .letter_scripts(unit)
            .zip(unicode.letter_scripts(next))
            .is_some_and(|(unit, next)| unit.intersects(next));
        !(unicode.major_category(next) == MajorCategory::Number
            || unicode.is_mark(next)
            || (letter(next) && same_script))
    })
}

/// The CJK scripts: Han, Hiragana, Katakana, Hangul and Bopomofo.
pub(crate) const CJK_SCRIPTS: [&str; 5] = ["Hani", "Hira", "Kana", "Hang", "Bopo"];

/// The CJK scripts resolved for `edition`.
pub(crate) fn cjk_scripts(edition: Edition) -> ScriptSet {
    resolve_script_set(edition, &CJK_SCRIPTS)
}

/// CJK punctuation that counts as CJK context for U+3000.
pub(crate) const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";

/// Fullwidth ASCII forms (U+FF01..=U+FF5E), which count as East Asian context for U+3000.
pub(crate) const fn is_fullwidth_ascii(scalar: char) -> bool {
    matches!(scalar, '\u{FF01}'..='\u{FF5E}')
}

/// Whether `selector` after `base` is a registered standardized or ideographic variation
/// sequence.
pub(crate) fn is_registered_variation(edition: Edition, base: char, selector: char) -> bool {
    matches!(
        edition
            .unicode()
            .registered_variation_sequence(base, selector),
        Some(VariationSequenceKind::Standardized | VariationSequenceKind::Ideographic)
    )
}

#[cfg(all(test, feature = "edition-u18", feature = "anatomy"))]
mod tests {
    use bounded_unicode::GeneralCategory;

    use super::*;

    #[test]
    fn line_end_and_outer_whitespace_match_pinned_zs_definition() {
        let edition = Edition::U18_0_2026;
        let unicode = edition.unicode();
        let mut line_end_count = 0usize;
        let mut outer_count = 0usize;
        for scalar in '\0'..=char::MAX {
            let is_zs = unicode.general_category(scalar) == Some(GeneralCategory::Zs);
            let want_line_end = scalar == '\t' || (is_zs && scalar != '\u{1680}');
            let want_outer = matches!(scalar, '\n' | '\r') || want_line_end;
            assert_eq!(
                is_line_end_space(edition, scalar),
                want_line_end,
                "is_line_end_space mismatch at U+{:04X}",
                u32::from(scalar)
            );
            assert_eq!(
                is_outer_whitespace(edition, scalar),
                want_outer,
                "is_outer_whitespace mismatch at U+{:04X}",
                u32::from(scalar)
            );
            line_end_count += usize::from(want_line_end);
            outer_count += usize::from(want_outer);
        }
        assert_eq!(line_end_count, 17);
        assert_eq!(outer_count, 19);
        for excluded in [
            '\u{000B}', '\u{000C}', '\u{0085}', '\u{1680}', '\u{2028}', '\u{2029}',
        ] {
            assert!(!is_line_end_space(edition, excluded));
            assert!(!is_outer_whitespace(edition, excluded));
        }
    }
}
