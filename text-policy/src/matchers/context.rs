//! Contextual predicates that several matchers, and the repairs' structural checks, share.

use bounded_unicode::{JoiningType, MajorCategory, ScriptSet, VariationSequenceKind};

use crate::{Class, Edition, Exhaustion};

pub(crate) const fn is_line_break(scalar: char) -> bool {
    matches!(scalar, '\n'..='\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

/// U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK and U+061C ARABIC LETTER MARK: the
/// direction marks, which `direction-marks@1` matches and `bidi-controls@1` and `invisibles@1`
/// leave to it.
pub(crate) const fn is_direction_mark(scalar: char) -> bool {
    matches!(scalar, '\u{200E}' | '\u{200F}' | '\u{061C}')
}

pub(crate) fn is_horizontal_whitespace(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace) && !is_line_break(scalar)
}

/// Where a U+200C ZERO WIDTH NON-JOINER stands, judged past combining marks on each side.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NonJoinerContext {
    /// Beside a space, punctuation or an end of the text, where it cannot affect shaping:
    /// paste debris, which both `paste-debris@1` and `invisibles@1` match.
    Debris,
    /// Directly before a combining mark, whatever is beyond it. Never debris: a spelling such as
    /// a Hebrew meteg after a point puts the mark there on purpose, and deleting the non-joiner
    /// would attach the mark elsewhere. `invisibles@1` recognises the spelling or refuses it.
    BeforeMark,
    /// Between two letters that share a cursive-joining script, as in Persian spelling.
    Orthographic,
    /// Anywhere else.
    Other,
}

/// Scalars a non-joiner's debris test looks past: combining marks, further non-joiners and the
/// other characters `paste-debris@1` deletes. Every one of them beside a non-joiner is deleted
/// with it, so a single repair pass leaves no debris behind; a U+2060 the test reaches stands
/// beside one of them or before a mark, so it is never in word-joining context. A soft hyphen is
/// not among them: it stays unless `soft-hyphens@1` removed it in an earlier pass, so the test
/// reads it as text.
fn passed_by_debris_test(edition: Edition, scalar: char) -> bool {
    matches!(scalar, '\u{200B}' | '\u{200C}' | '\u{2060}' | '\u{FEFF}')
        || edition.unicode().is_mark(scalar)
}

fn opens_text(edition: Edition, scalar: char) -> bool {
    edition.classes(scalar).contains(Class::WhiteSpace)
        || edition.unicode().major_category(scalar) == MajorCategory::Punctuation
}

/// Classifies each U+200C of a text read from its start, one scalar at a time.
pub(crate) struct NonJoinerScan {
    /// The latest scalar that is not a combining mark.
    letter_side: Option<char>,
    /// The latest scalar the debris test does not look past.
    debris_side: Option<char>,
    /// Where the latest look ahead for the debris test stopped, and whether it found an opening.
    ahead: Option<(usize, bool)>,
}

impl NonJoinerScan {
    pub(crate) const fn new() -> Self {
        Self {
            letter_side: None,
            debris_side: None,
            ahead: None,
        }
    }

    /// Records `scalar` as read, after any classification at its position.
    pub(crate) fn advance(&mut self, edition: Edition, scalar: char) {
        if edition.unicode().is_mark(scalar) {
            return;
        }
        self.letter_side = Some(scalar);
        if !passed_by_debris_test(edition, scalar) {
            self.debris_side = Some(scalar);
        }
    }

    /// The context of the U+200C that ends at byte `end` of `text`.
    pub(crate) fn classify(
        &mut self,
        edition: Edition,
        text: &str,
        end: usize,
    ) -> Result<NonJoinerContext, Exhaustion> {
        let rest = text.get(end..).ok_or(Exhaustion::Internal)?;
        if rest
            .chars()
            .next()
            .is_some_and(|next| edition.unicode().is_mark(next))
        {
            return Ok(NonJoinerContext::BeforeMark);
        }
        if self
            .debris_side
            .is_none_or(|before| opens_text(edition, before))
        {
            return Ok(NonJoinerContext::Debris);
        }
        // A run of marks and deletable characters is read once, however many non-joiners it has.
        let opens = match self.ahead {
            Some((stop, opens)) if end <= stop => opens,
            _ => {
                let found = rest
                    .char_indices()
                    .find(|&(_, scalar)| !passed_by_debris_test(edition, scalar))
                    .map_or((text.len(), true), |(offset, scalar)| {
                        (end + offset, opens_text(edition, scalar))
                    });
                self.ahead = Some(found);
                found.1
            }
        };
        if opens {
            return Ok(NonJoinerContext::Debris);
        }
        for scalar in rest.chars() {
            if edition.unicode().is_mark(scalar) {
                continue;
            }
            let shared = self
                .letter_side
                .and_then(|before| joining_side_scripts(edition, before))
                .zip(edition.unicode().letter_scripts(scalar))
                .is_some_and(|(before, after)| {
                    before
                        .intersection(after)
                        .intersects(edition.tables().joining_scripts)
                });
            return Ok(if shared {
                NonJoinerContext::Orthographic
            } else {
                NonJoinerContext::Other
            });
        }
        // The debris test stopped at a scalar that is not a mark, so the loop returned there.
        Err(Exhaustion::Internal)
    }
}

/// The scripts a non-joiner's preceding side counts for: a letter's scripts, and Arabic for an
/// Arabic-Indic or Extended Arabic-Indic digit, after which Persian writes a suffix apart from
/// the number, as it writes a suffix apart from a word.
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


/// Scalars a U+200B's context test looks past on both sides: further U+200B and the
/// characters `paste-debris@1` deletes wherever they stand next to one. A U+2060 beside a U+200B
/// is never in word-joining context, so it is always among them.
const fn in_zero_width_run(scalar: char) -> bool {
    matches!(scalar, '\u{200B}' | '\u{2060}' | '\u{FEFF}')
}

/// Where a U+200B ZERO WIDTH SPACE stands, judged on the maximal run of U+200B, U+2060 and
/// U+FEFF around it and the scalars on either side of that run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ZeroWidthSpaceContext {
    /// The first U+200B of a run between a Southeast Asian (`Thai`, `Khmr`, `Laoo`, `Mymr`)
    /// letter or mark and a Southeast Asian letter, where it marks a word break.
    WordBreak,
    /// A later U+200B of such a run: one break is already marked, so it adds nothing.
    RepeatedWordBreak,
    /// Anywhere else: paste debris, which both `paste-debris@1` and `invisibles@1` match.
    Debris,
}

/// Classifies each U+200B of a text read from its start, one scalar at a time, keeping the
/// context of the current run so a long run is read once.
pub(crate) struct ZeroWidthSpaceScan {
    /// The latest scalar outside a zero-width run.
    before: Option<char>,
    /// Where the current run ends and the scalar after it, once looked up.
    after: Option<(usize, Option<char>)>,
    /// Whether the current run already held a U+200B.
    seen: bool,
}

impl ZeroWidthSpaceScan {
    pub(crate) const fn new() -> Self {
        Self {
            before: None,
            after: None,
            seen: false,
        }
    }

    /// Records `scalar` as read, after any classification at its position.
    pub(crate) fn advance(&mut self, scalar: char) {
        if in_zero_width_run(scalar) {
            self.seen |= scalar == '\u{200B}';
        } else {
            self.before = Some(scalar);
            self.after = None;
            self.seen = false;
        }
    }

    /// The context of the U+200B that ends at byte `end` of `text`.
    pub(crate) fn classify(
        &mut self,
        edition: Edition,
        text: &str,
        end: usize,
    ) -> Result<ZeroWidthSpaceContext, Exhaustion> {
        let after = match self.after {
            Some((stop, after)) if end <= stop => after,
            _ => {
                let rest = text.get(end..).ok_or(Exhaustion::Internal)?;
                let found = rest
                    .char_indices()
                    .find(|&(_, scalar)| !in_zero_width_run(scalar))
                    .map_or((text.len(), None), |(offset, scalar)| {
                        (end + offset, Some(scalar))
                    });
                self.after = Some(found);
                found.1
            }
        };
        let se_asian = resolve_script_set(edition, &["Thai", "Khmr", "Laoo", "Mymr"]);
        let unicode = edition.unicode();
        let before_ok = self.before.is_some_and(|ch| {
            unicode
                .letter_scripts(ch)
                .is_some_and(|s| s.intersects(se_asian))
                || unicode
                    .mark_scripts(ch)
                    .is_some_and(|s| s.intersects(se_asian))
        });
        let after_ok = after.is_some_and(|next| {
            unicode
                .letter_scripts(next)
                .is_some_and(|s| s.intersects(se_asian))
        });
        Ok(match (before_ok && after_ok, self.seen) {
            (true, false) => ZeroWidthSpaceContext::WordBreak,
            (true, true) => ZeroWidthSpaceContext::RepeatedWordBreak,
            (false, _) => ZeroWidthSpaceContext::Debris,
        })
    }
}

/// Whether a U+2060 WORD JOINER between `before` and `after`, its immediate neighbours, joins two
/// visible characters: neither is white space or default ignorable, and `after` is not a
/// combining mark. A run of word joiners, or one beside a space, a line break or an edge of the
/// text, is not; `paste-debris@1` deletes it.
pub(crate) fn is_word_joining(edition: Edition, before: Option<char>, after: Option<char>) -> bool {
    let visible = |scalar: char| {
        let classes = edition.classes(scalar);
        !classes.contains(Class::WhiteSpace) && !classes.contains(Class::DefaultIgnorable)
    };
    before.is_some_and(visible)
        && after.is_some_and(|next| visible(next) && !edition.unicode().is_mark(next))
}

/// Whether a U+200C or U+200D after `base`, the latest scalar that is not a combining mark, and
/// directly before `next` puts an Arabic-script combining mark after the joiner, where it belongs
/// before it: `base` is an Arabic-script letter that joins (Joining_Type D, R, L or C) and
/// `next` an Arabic-script combining mark. The Unicode Standard leaves the display of that order
/// undefined (section 9.2, "Joiners").
pub(crate) fn is_mark_after_joiner(edition: Edition, base: Option<char>, next: Option<char>) -> bool {
    let unicode = edition.unicode();
    let arabic = resolve_script_set(edition, &["Arab"]);
    base.is_some_and(|base| {
        unicode
            .letter_scripts(base)
            .is_some_and(|scripts| scripts.intersects(arabic))
            && matches!(
                unicode.joining_type(base),
                JoiningType::Dual | JoiningType::Right | JoiningType::Left | JoiningType::JoinCausing
            )
    }) && next.is_some_and(|next| {
        unicode.is_mark(next)
            && unicode
                .mark_scripts(next)
                .is_some_and(|scripts| scripts.intersects(arabic))
    })
}

/// CJK punctuation that counts as CJK context for U+3000.
pub(crate) const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";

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
