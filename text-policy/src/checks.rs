use std::ops::Range;

use crate::accounting::{MatchBreak, MatchControl, WorkMeter};
use crate::{
    Class, Classes, Exhaustion, FindingKind, RuleId, emoji,
    generated_properties::{
        JOINING_SCRIPTS, STYLED_COMPATIBILITY, UNSPACED_SCRIPTS, WORD_SCRIPT_GROUPS,
    },
    range_value,
};
use bounded_unicode::{
    Edition, JoiningType, MajorCategory, Script, ScriptSet, VariationSequenceKind,
};

const fn resolve_word_script_groups_for(edition: Edition) -> [ScriptSet; WORD_SCRIPT_GROUPS.len()] {
    let mut out = [ScriptSet::EMPTY; WORD_SCRIPT_GROUPS.len()];
    let mut dst: &mut [ScriptSet] = &mut out;
    let mut src = WORD_SCRIPT_GROUPS;
    while let ([names, src_tail @ ..], [slot, dst_tail @ ..]) = (src, dst) {
        if let Some(set) = edition.script_set_from_names(names) {
            *slot = set;
        }
        src = src_tail;
        dst = dst_tail;
    }
    out
}

#[cfg(feature = "edition-u18")]
const fn resolve_word_script_groups() -> [ScriptSet; WORD_SCRIPT_GROUPS.len()] {
    assert!(WORD_SCRIPT_GROUPS.len() < u32::BITS as usize);
    let mut out = [ScriptSet::EMPTY; WORD_SCRIPT_GROUPS.len()];
    let mut dst: &mut [ScriptSet] = &mut out;
    let mut src = WORD_SCRIPT_GROUPS;
    while let ([names, src_tail @ ..], [slot, dst_tail @ ..]) = (src, dst) {
        let resolved = Edition::U18_0_2026.script_set_from_names(names);
        assert!(resolved.is_some());
        if let Some(set) = resolved {
            *slot = set;
        }
        src = src_tail;
        dst = dst_tail;
    }
    out
}

#[cfg(feature = "edition-u18")]
const RESOLVED_WORD_SCRIPT_GROUPS: [ScriptSet; WORD_SCRIPT_GROUPS.len()] =
    resolve_word_script_groups();
const ALL_WORD_SCRIPT_GROUPS: u32 = (1u32 << WORD_SCRIPT_GROUPS.len()) - 1;

#[cfg(feature = "edition-u18")]
const fn resolve_u18_scripts(names: &[&str]) -> ScriptSet {
    let resolved = Edition::U18_0_2026.script_set_from_names(names);
    assert!(resolved.is_some());
    match resolved {
        Some(set) => set,
        None => ScriptSet::EMPTY,
    }
}

#[cfg(feature = "edition-u18")]
const U18_JOINING_SCRIPTS: ScriptSet = resolve_u18_scripts(JOINING_SCRIPTS);
#[cfg(feature = "edition-u18")]
const U18_UNSPACED_SCRIPTS: ScriptSet = resolve_u18_scripts(UNSPACED_SCRIPTS);

/// Cursive scripts, in which U+200C ZERO WIDTH NON-JOINER keeps letters apart in ordinary
/// spelling: at least one of their letters has `Joining_Type` Dual, Left or Right.
fn joining_scripts(edition: Edition) -> ScriptSet {
    #[cfg(feature = "edition-u18")]
    if edition == Edition::U18_0_2026 {
        return U18_JOINING_SCRIPTS;
    }
    resolve_script_set(edition, JOINING_SCRIPTS)
}

/// Scripts written without spaces between words: most of their letters have `Line_Break`
/// SA, ID or CJ.
fn unspaced_scripts(edition: Edition) -> ScriptSet {
    #[cfg(feature = "edition-u18")]
    if edition == Edition::U18_0_2026 {
        return U18_UNSPACED_SCRIPTS;
    }
    resolve_script_set(edition, UNSPACED_SCRIPTS)
}

/// Whether a word can end between two adjacent letters with these scripts: the scripts differ,
/// one is written without spaces between words, and the Highly Restrictive combinations do not
/// cover both. Those combinations judge mixes among their own scripts, such as Hangul and
/// Katakana, within one word as before.
fn script_change_ends_word(
    previous: ScriptSet,
    next: ScriptSet,
    unspaced: ScriptSet,
    restrictive: ScriptSet,
) -> bool {
    !previous.intersects(next)
        && (previous.intersects(unspaced) || next.intersects(unspaced))
        && !(previous.is_subset_of(restrictive) && next.is_subset_of(restrictive))
}

/// The first letter after the run of letters from scripts written without spaces that starts
/// `rest`, past marks and letters without a script of their own: its offset in `rest` and its
/// scripts. `Some(None)` if a non-letter or the end of a closed text comes first, and `None` if
/// an open prefix ends first.
fn letter_after_unspaced_run(
    edition: Edition,
    rest: &str,
    closed: bool,
    unspaced: ScriptSet,
    work: &mut WorkMeter<'_>,
) -> Result<Option<Option<(usize, ScriptSet)>>, Exhaustion> {
    let mut chars = rest.char_indices();
    while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
        match edition.letter_scripts(scalar) {
            None if edition.is_mark(scalar) => {}
            None => return Ok(Some(None)),
            Some(scripts) if scripts.is_empty() || scripts.intersects(unspaced) => {}
            Some(scripts) => return Ok(Some(Some((offset, scripts)))),
        }
    }
    Ok(closed.then_some(None))
}

pub(super) fn mixed_script_words(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, &mut WorkMeter<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    #[cfg(feature = "edition-u18")]
    let custom_groups;
    #[cfg(feature = "edition-u18")]
    let word_script_groups = if edition == Edition::U18_0_2026 {
        &RESOLVED_WORD_SCRIPT_GROUPS
    } else {
        custom_groups = resolve_word_script_groups_for(edition);
        &custom_groups
    };
    #[cfg(not(feature = "edition-u18"))]
    let word_script_groups = &resolve_word_script_groups_for(edition);
    let restrictive = word_script_groups
        .iter()
        .fold(ScriptSet::EMPTY, |all, &group| all.union(group));
    let unspaced = unspaced_scripts(edition);
    let cursive = joining_scripts(edition);
    let mut possible_scripts: Option<ScriptSet> = None;
    let mut possible_groups = ALL_WORD_SCRIPT_GROUPS;
    let mut failed = false;
    let mut start = None;
    // Scripts of the latest letter in this run of letters that has a script of its own and does
    // not cause joining.
    let mut latest: Option<ScriptSet> = None;
    // The letter that ends a run of letters from scripts written without spaces inserted into
    // a word of another script.
    let mut insertion_end: Option<usize> = None;
    macro_rules! end_word {
        ($at:expr) => {
            if let Some(start) = start.take()
                && failed
                && matches!(emit(Some(start..$at), work)?, MatchControl::Decided(()))
            {
                return Ok(MatchControl::Decided(()));
            }
            possible_scripts = None;
            possible_groups = ALL_WORD_SCRIPT_GROUPS;
            failed = false;
        };
    }
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let scripts = edition.letter_scripts(scalar);
        if scripts.is_none() && !edition.is_mark(scalar) {
            end_word!(at);
            latest = None;
            insertion_end = None;
            continue;
        }
        let concrete = scripts.filter(|scripts| !scripts.is_empty());
        let joins = scripts.is_some() && edition.joining_type(scalar) == JoiningType::JoinCausing;
        if joins {
            // Tatweel after a cursive letter ends a prefix such as Arabic LAM, which can come
            // before a word in any script. Elsewhere it stays inside the word.
            if latest.is_some_and(|previous| previous.intersects(cursive)) {
                end_word!(at);
                continue;
            }
        } else if let (Some(next), Some(previous)) = (concrete, latest) {
            let inserted = insertion_end.is_some_and(|end| at <= end);
            if !inserted && script_change_ends_word(previous, next, unspaced, restrictive) {
                // Letters from scripts written without spaces between letters of one other
                // script are inserted into its word, such as a Myanmar letter in a Latin word.
                let enclosed = if !previous.intersects(unspaced) && next.intersects(unspaced) {
                    let rest = text.get(at..).ok_or(Exhaustion::Internal)?;
                    match letter_after_unspaced_run(edition, rest, closed, unspaced, work)? {
                        None => return Ok(MatchControl::Continue),
                        Some(Some((offset, after))) if after.intersects(previous) => {
                            insertion_end = Some(at + offset);
                            true
                        }
                        Some(_) => false,
                    }
                } else {
                    false
                };
                if !enclosed {
                    end_word!(at);
                }
            }
            if insertion_end.is_some_and(|end| at >= end) {
                insertion_end = None;
            }
        }
        start.get_or_insert(at);
        if let Some(next) = concrete
            && !joins
        {
            latest = Some(next);
        }
        if let Some(scripts) = scripts
            && !scripts.is_empty()
            && !failed
        {
            // Marks and letters with only Common or Inherited leave the set untouched.
            let next_scripts = match possible_scripts {
                Some(remaining) => remaining.intersection(scripts),
                None => scripts,
            };
            possible_scripts = Some(next_scripts);
            let mut matching_groups = 0u32;
            for (i, &group) in word_script_groups.iter().enumerate() {
                if scripts.intersects(group) {
                    matching_groups |= 1 << i;
                }
            }
            possible_groups &= matching_groups;
            if next_scripts.is_empty() && possible_groups == 0 {
                failed = true;
                if matches!(emit(None, work)?, MatchControl::Decided(())) {
                    return Ok(MatchControl::Decided(()));
                }
            }
        }
    }
    if let Some(start) = start
        && closed
        && failed
        && matches!(
            emit(Some(start..text.len()), work)?,
            MatchControl::Decided(())
        )
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}

pub(super) fn scalar_rule(
    edition: Edition,
    text: &str,
    closed: bool,
    rule: RuleId,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(
        Range<usize>,
        FindingKind,
        &mut WorkMeter<'_>,
    ) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let end = at + scalar.len_utf8();
        let classes = Classes::for_edition(edition, scalar);
        let control = match rule {
            RuleId::BIDI_CONTROLS_V1 if classes.contains(Class::BidiControl) => {
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?
            }
            RuleId::CONTROLS_V1 if classes.contains(Class::Control) => {
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?
            }
            RuleId::CONTROLS_EXCEPT_TAB_LF_V1
                if classes.contains(Class::Control) && !matches!(scalar, '\t' | '\n') =>
            {
                if scalar == '\r' {
                    let rest = chars.as_str();
                    let in_crlf = if rest.is_empty() {
                        !closed
                    } else {
                        work.read(1)?;
                        rest.as_bytes().first() == Some(&b'\n')
                    };
                    if in_crlf {
                        continue;
                    }
                }
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?
            }
            RuleId::CONTROLS_EXCEPT_LF_V1 if classes.contains(Class::Control) && scalar != '\n' => {
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?
            }
            RuleId::STYLED_ALPHANUMERICS_V1 => {
                if let Some(tag) = range_value(STYLED_COMPATIBILITY, scalar) {
                    emit(
                        at..end,
                        FindingKind::StyledCompatibility { scalar, tag },
                        work,
                    )?
                } else {
                    MatchControl::Continue
                }
            }
            RuleId::PRIVATE_USE_V1 if classes.contains(Class::PrivateUse) => {
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?
            }
            RuleId::UNASSIGNED_V1
                if classes.contains(Class::Unassigned) || classes.contains(Class::Noncharacter) =>
            {
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?
            }
            _ => MatchControl::Continue,
        };
        if matches!(control, MatchControl::Decided(())) {
            return Ok(MatchControl::Decided(()));
        }
    }
    Ok(MatchControl::Continue)
}

/// Where a U+200C ZERO WIDTH NON-JOINER stands, judged past combining marks on each side.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NonJoinerContext {
    /// Beside a space, punctuation or an end of the text, where it cannot affect shaping:
    /// paste debris, which both `paste-debris@1` and `invisibles@1` match.
    Debris,
    /// Between two letters that share a cursive-joining script, as in Persian spelling.
    Orthographic,
    /// Anywhere else.
    Other,
}

/// Scalars a non-joiner's debris test looks past: combining marks, further non-joiners and the
/// other characters `paste-debris@1` deletes. Every one of them beside a non-joiner is deleted
/// with it, so a single repair pass leaves no debris behind.
fn passed_by_debris_test(edition: Edition, scalar: char) -> bool {
    matches!(scalar, '\u{200B}' | '\u{200C}')
        || is_unconditional_paste_debris(scalar)
        || edition.is_mark(scalar)
}

fn opens_text(edition: Edition, scalar: char) -> bool {
    Classes::for_edition(edition, scalar).contains(Class::WhiteSpace)
        || edition.major_category(scalar) == MajorCategory::Punctuation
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
        if edition.is_mark(scalar) {
            return;
        }
        self.letter_side = Some(scalar);
        if !passed_by_debris_test(edition, scalar) {
            self.debris_side = Some(scalar);
        }
    }

    /// The context of the U+200C that ends at byte `end` of `text`, or `None` if an open
    /// prefix ends before the context is known.
    pub(crate) fn classify(
        &mut self,
        edition: Edition,
        text: &str,
        end: usize,
        closed: bool,
        work: &mut WorkMeter<'_>,
    ) -> Result<Option<NonJoinerContext>, Exhaustion> {
        if self
            .debris_side
            .is_none_or(|before| opens_text(edition, before))
        {
            return Ok(Some(NonJoinerContext::Debris));
        }
        let rest = text.get(end..).ok_or(Exhaustion::Internal)?;
        // A run of marks and deletable characters is read once, however many non-joiners it has.
        let opens = match self.ahead {
            Some((stop, opens)) if end <= stop => opens,
            _ => {
                let mut chars = rest.char_indices();
                let mut found = None;
                while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
                    if !passed_by_debris_test(edition, scalar) {
                        found = Some((end + offset, opens_text(edition, scalar)));
                        break;
                    }
                }
                let Some(found) = found.or(closed.then_some((text.len(), true))) else {
                    return Ok(None);
                };
                self.ahead = Some(found);
                found.1
            }
        };
        if opens {
            return Ok(Some(NonJoinerContext::Debris));
        }
        let mut chars = rest.char_indices();
        while let Some((_, scalar)) = work.next_char_index(&mut chars)? {
            if edition.is_mark(scalar) {
                continue;
            }
            let shared = self
                .letter_side
                .and_then(|before| edition.letter_scripts(before))
                .zip(edition.letter_scripts(scalar))
                .is_some_and(|(before, after)| {
                    before
                        .intersection(after)
                        .intersects(joining_scripts(edition))
                });
            return Ok(Some(if shared {
                NonJoinerContext::Orthographic
            } else {
                NonJoinerContext::Other
            }));
        }
        // Only marks follow, and the debris test found no end of text: an open prefix.
        Ok(None)
    }
}

pub(crate) fn resolve_script_set(edition: Edition, names: &[&str]) -> ScriptSet {
    let mut set = ScriptSet::EMPTY;
    for &name in names {
        if let Some(script) = edition.script_from_name(name) {
            set = set.insert(script);
        }
    }
    set
}

pub(crate) const fn is_unconditional_paste_debris(scalar: char) -> bool {
    matches!(scalar, '\u{00AD}' | '\u{2060}' | '\u{FEFF}')
}

pub(crate) fn se_asian_zwsp_context(
    edition: Edition,
    prev: Option<char>,
    rest: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
) -> Result<Option<bool>, Exhaustion> {
    let se_asian = resolve_script_set(edition, &["Thai", "Khmr", "Laoo", "Mymr"]);
    let prev_ok = prev.is_some_and(|ch| {
        edition
            .letter_scripts(ch)
            .is_some_and(|s| s.intersects(se_asian))
            || edition
                .mark_scripts(ch)
                .is_some_and(|s| s.intersects(se_asian))
    });
    if !prev_ok {
        return Ok(Some(false));
    }
    let mut lookahead = rest.char_indices();
    while let Some((_, next)) = work.next_char_index(&mut lookahead)? {
        if is_unconditional_paste_debris(next) {
            continue;
        }
        return Ok(Some(
            edition
                .letter_scripts(next)
                .is_some_and(|s| s.intersects(se_asian)),
        ));
    }
    Ok(closed.then_some(false))
}

/// Why `invisibles@1` passes a format or default-ignorable scalar in its context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum InvisibleExemption {
    /// U+200C or U+200D immediately after a virama (`Canonical_Combining_Class=9`).
    ViramaJoiner,
    /// U+200C between two letters of one cursive-joining script, past combining marks.
    JoiningZwnj,
    /// U+200B between Southeast Asian letters, where it marks a word break.
    WordBreakZwsp,
    /// A variation selector directly after its registered standardized or ideographic base.
    RegisteredVariation,
    /// A scalar inside a listed emoji spelling, registered emoji pair or valid flag sequence.
    EmojiSequence,
}

/// `exempt` receives each format or default-ignorable scalar the rule passes in context.
pub(crate) fn invisible(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(
        Range<usize>,
        FindingKind,
        &mut WorkMeter<'_>,
    ) -> Result<MatchControl, Exhaustion>,
    mut exempt: impl FnMut(Range<usize>, InvisibleExemption) -> Result<(), Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut previous = None;
    let mut prev_zwsp = None;
    let mut non_joiners = NonJoinerScan::new();
    let res = edition.grapheme_clusters(text, closed, work, |base, cluster, work| {
        let mut listed = None;
        let mut payload_start = None;
        let mut chars = cluster.char_indices();
        while let Some((offset, scalar)) = work.next_char_index(&mut chars)? {
            let at = base + offset;
            let end = at + scalar.len_utf8();
            let classes = Classes::for_edition(edition, scalar);
            let tag_payload = classes.contains(Class::TagPayload);
            let non_joiner = if scalar == '\u{200C}' {
                non_joiners.classify(edition, text, end, closed, work)?
            } else {
                None
            };
            non_joiners.advance(edition, scalar);
            let prev_scalar = previous;
            let prev_zwsp_scalar = prev_zwsp;
            let after_virama = matches!(scalar, '\u{200C}' | '\u{200D}')
                && prev_scalar.is_some_and(|c| edition.combining_class(c) == 9);
            previous = Some(scalar);
            if !is_unconditional_paste_debris(scalar) {
                prev_zwsp = Some(scalar);
            }
            if !tag_payload
                && let Some(start) = payload_start.take()
                && matches!(
                    emit(start..at, FindingKind::TagPayload, work)?,
                    MatchControl::Decided(())
                )
            {
                return Err(MatchBreak::Decided);
            }
            if !(classes.contains(Class::Format) || classes.contains(Class::DefaultIgnorable)) {
                continue;
            }
            if scalar == '\u{200C}' && non_joiner.is_none() {
                // An open prefix ends before the context is known.
                continue;
            }
            // Paste debris matches here too, as U+200B outside a word break does, so a policy
            // that refuses invisibles without repairing paste debris still refuses it.
            if after_virama && non_joiner != Some(NonJoinerContext::Debris) {
                exempt(at..end, InvisibleExemption::ViramaJoiner)?;
                continue;
            }
            if scalar == '\u{200B}'
                && se_asian_zwsp_context(
                    edition,
                    prev_zwsp_scalar,
                    text.get(end..).ok_or(Exhaustion::Internal)?,
                    closed,
                    work,
                )? != Some(false)
            {
                exempt(at..end, InvisibleExemption::WordBreakZwsp)?;
                continue;
            }
            if non_joiner == Some(NonJoinerContext::Orthographic) {
                exempt(at..end, InvisibleExemption::JoiningZwnj)?;
                continue;
            }
            if offset > 0
                && classes.contains(Class::VariationSelector)
                && let Some(base) = prev_scalar
            {
                work.read(1)?;
                if matches!(
                    edition.registered_variation_sequence(base, scalar),
                    Some(VariationSequenceKind::Standardized | VariationSequenceKind::Ideographic)
                ) {
                    exempt(at..end, InvisibleExemption::RegisteredVariation)?;
                    continue;
                }
            }
            let allowed = match listed {
                Some(allowed) => allowed,
                None => {
                    let allowed = emoji::listed_cluster(edition, cluster, work)?;
                    listed = Some(allowed);
                    allowed
                }
            };
            if allowed {
                exempt(at..end, InvisibleExemption::EmojiSequence)?;
            } else if tag_payload {
                payload_start.get_or_insert(at);
            } else if matches!(
                emit(at..end, FindingKind::Scalar { scalar, classes }, work)?,
                MatchControl::Decided(())
            ) {
                return Err(MatchBreak::Decided);
            }
        }
        if let Some(start) = payload_start
            && matches!(
                emit(start..base + cluster.len(), FindingKind::TagPayload, work)?,
                MatchControl::Decided(())
            )
        {
            return Err(MatchBreak::Decided);
        }
        Ok::<(), MatchBreak>(())
    });
    match res {
        Ok(()) => Ok(MatchControl::Continue),
        Err(MatchBreak::Decided) => Ok(MatchControl::Decided(())),
        Err(MatchBreak::Exhausted(ex)) => Err(ex),
    }
}

const CJK_PUNCTUATION: &str = "、。「」『』【】・〜！？（），：；";

fn is_ogham_letter(edition: Edition, ogam: Option<Script>, scalar: char) -> bool {
    ogam.is_some_and(|ogam| {
        edition
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.contains(ogam))
    })
}

fn is_cjk_context_scalar(edition: Edition, cjk_scripts: ScriptSet, scalar: char) -> bool {
    scalar == '\u{3007}'
        || CJK_PUNCTUATION.contains(scalar)
        || edition
            .letter_scripts(scalar)
            .is_some_and(|scripts| scripts.intersects(cjk_scripts))
}

pub(super) fn nonstandard_separators(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(
        Range<usize>,
        FindingKind,
        &mut WorkMeter<'_>,
    ) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let ogam = edition.script_from_name("Ogam");
    let cjk_scripts = resolve_script_set(edition, &["Hani", "Hira", "Kana", "Hang", "Bopo"]);
    let mut prev_ogam = false;
    let mut prev_cjk = false;
    let mut cjk_space_run: Option<bool> = None;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let end = at + scalar.len_utf8();
        if scalar != '\u{3000}' {
            cjk_space_run = None;
        }
        match scalar {
            '\u{2028}' | '\u{2029}' => {
                prev_ogam = false;
                prev_cjk = false;
                let classes = Classes::for_edition(edition, scalar);
                if matches!(
                    emit(at..end, FindingKind::Scalar { scalar, classes }, work)?,
                    MatchControl::Decided(())
                ) {
                    return Ok(MatchControl::Decided(()));
                }
            }
            '\u{1680}' => {
                let has_ogam = if prev_ogam {
                    true
                } else {
                    let rest = chars.as_str();
                    if rest.is_empty() {
                        if !closed {
                            break;
                        }
                        false
                    } else {
                        let mut lookahead = rest.char_indices();
                        work.next_char_index(&mut lookahead)?
                            .is_some_and(|(_, next)| is_ogham_letter(edition, ogam, next))
                    }
                };
                prev_ogam = false;
                prev_cjk = false;
                if !has_ogam {
                    let classes = Classes::for_edition(edition, scalar);
                    if matches!(
                        emit(at..end, FindingKind::Scalar { scalar, classes }, work)?,
                        MatchControl::Decided(())
                    ) {
                        return Ok(MatchControl::Decided(()));
                    }
                }
            }
            '\u{3000}' => {
                let has_cjk = if let Some(valid) = cjk_space_run {
                    valid
                } else if prev_cjk {
                    true
                } else {
                    let mut lookahead = chars.as_str().char_indices();
                    let mut found = None;
                    while let Some((_, next)) = work.next_char_index(&mut lookahead)? {
                        if next == '\u{3000}' {
                            continue;
                        }
                        found = Some(is_cjk_context_scalar(edition, cjk_scripts, next));
                        break;
                    }
                    match found {
                        Some(valid) => valid,
                        None if !closed => break,
                        None => false,
                    }
                };
                prev_ogam = false;
                prev_cjk = false;
                cjk_space_run = Some(has_cjk);
                if !has_cjk
                    && matches!(
                        emit(at..end, FindingKind::IdeographicSpaceContext, work)?,
                        MatchControl::Decided(())
                    )
                {
                    return Ok(MatchControl::Decided(()));
                }
            }
            _ if edition.is_mark(scalar) => {}
            _ => {
                prev_ogam = is_ogham_letter(edition, ogam, scalar);
                prev_cjk = is_cjk_context_scalar(edition, cjk_scripts, scalar);
            }
        }
    }
    Ok(MatchControl::Continue)
}

const MAX_CONSECUTIVE_NFD_MARKS: usize = 6;

fn visit_nfd_leaves(
    edition: Edition,
    scalar: char,
    depth: u8,
    work: &mut WorkMeter<'_>,
    visit: &mut impl FnMut(char, &mut WorkMeter<'_>) -> Result<(), MatchBreak>,
) -> Result<(), MatchBreak> {
    if depth > 32 {
        return Err(MatchBreak::Exhausted(Exhaustion::Internal));
    }
    work.charge_u64(1)?;
    let values = edition
        .decomposition_values(scalar)
        .map_err(|_| MatchBreak::Exhausted(Exhaustion::Internal))?;
    if let Some(values) = values {
        for &value in values {
            let sub = char::from_u32(value).ok_or(MatchBreak::Exhausted(Exhaustion::Internal))?;
            visit_nfd_leaves(edition, sub, depth + 1, work, visit)?;
        }
        Ok(())
    } else {
        visit(scalar, work)
    }
}

pub(super) fn excessive_marks(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, &mut WorkMeter<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut mark_count = 0usize;
    let mut run_start: Option<usize> = None;
    let mut failed = false;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        let res = visit_nfd_leaves(edition, scalar, 0, work, &mut |leaf, work| {
            if edition.is_mark(leaf) {
                run_start.get_or_insert(at);
                mark_count += 1;
                if mark_count > MAX_CONSECUTIVE_NFD_MARKS && !failed {
                    failed = true;
                    if matches!(emit(None, work)?, MatchControl::Decided(())) {
                        return Err(MatchBreak::Decided);
                    }
                }
            } else {
                if failed {
                    let start = run_start
                        .take()
                        .ok_or(MatchBreak::Exhausted(Exhaustion::Internal))?;
                    if matches!(emit(Some(start..at), work)?, MatchControl::Decided(())) {
                        return Err(MatchBreak::Decided);
                    }
                }
                mark_count = 0;
                run_start = None;
                failed = false;
            }
            Ok(())
        });
        match res {
            Ok(()) => {}
            Err(MatchBreak::Decided) => return Ok(MatchControl::Decided(())),
            Err(MatchBreak::Exhausted(ex)) => return Err(ex),
        }
    }
    if closed
        && failed
        && let Some(start) = run_start.take()
        && matches!(
            emit(Some(start..text.len()), work)?,
            MatchControl::Decided(())
        )
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}

#[derive(Clone, Copy)]
enum MarkAttachState {
    Detached,
    Attached,
    KeycapBase { is_digit: bool },
    KeycapAfterVs { allow_enclosing: bool },
    EmojiVariationBase,
}

fn is_non_mark_variation_pair(
    edition: Edition,
    prev_scalar: Option<char>,
    scalar: char,
    work: &mut WorkMeter<'_>,
) -> Result<bool, Exhaustion> {
    let Some(base) = prev_scalar else {
        return Ok(false);
    };
    if edition.is_mark(base) || edition.is_grapheme_extender(base) {
        return Ok(false);
    }
    work.read(1)?;
    Ok(matches!(
        edition.registered_variation_sequence(base, scalar),
        Some(VariationSequenceKind::Standardized | VariationSequenceKind::Ideographic)
    ))
}

pub(super) fn detached_marks(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(Option<Range<usize>>, &mut WorkMeter<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    let mut state = MarkAttachState::Detached;
    let mut prev_scalar: Option<char> = None;
    let mut bad_start: Option<usize> = None;
    let mut failed = false;
    let mut chars = text.char_indices();
    while let Some((at, scalar)) = work.next_char_index(&mut chars)? {
        if edition.is_mark(scalar) || edition.is_grapheme_extender(scalar) {
            let mut is_detached = false;
            match state {
                MarkAttachState::Attached => {}
                MarkAttachState::KeycapBase { is_digit } => match scalar {
                    '\u{20E3}' => {
                        state = MarkAttachState::Detached;
                    }
                    '\u{FE0F}' => {
                        state = MarkAttachState::KeycapAfterVs {
                            allow_enclosing: true,
                        };
                    }
                    '\u{FE0E}' => {
                        state = MarkAttachState::KeycapAfterVs {
                            allow_enclosing: false,
                        };
                    }
                    _ if is_digit => {
                        state = MarkAttachState::Attached;
                    }
                    _ if !failed
                        && is_non_mark_variation_pair(edition, prev_scalar, scalar, work)? =>
                    {
                        state = MarkAttachState::Detached;
                    }
                    _ => {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                },
                MarkAttachState::KeycapAfterVs { allow_enclosing } => {
                    if allow_enclosing && scalar == '\u{20E3}' {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::EmojiVariationBase => {
                    if matches!(scalar, '\u{FE0E}' | '\u{FE0F}')
                        || (!failed
                            && is_non_mark_variation_pair(edition, prev_scalar, scalar, work)?)
                    {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                        state = MarkAttachState::Detached;
                    }
                }
                MarkAttachState::Detached => {
                    if !failed && is_non_mark_variation_pair(edition, prev_scalar, scalar, work)? {
                        state = MarkAttachState::Detached;
                    } else {
                        is_detached = true;
                    }
                }
            }
            if is_detached {
                bad_start.get_or_insert(at);
                if !failed {
                    failed = true;
                    if matches!(emit(None, work)?, MatchControl::Decided(())) {
                        return Ok(MatchControl::Decided(()));
                    }
                }
            }
            prev_scalar = Some(scalar);
            continue;
        }

        if failed {
            let start = bad_start.take().ok_or(Exhaustion::Internal)?;
            if matches!(emit(Some(start..at), work)?, MatchControl::Decided(())) {
                return Ok(MatchControl::Decided(()));
            }
            failed = false;
        }

        state = match scalar {
            '0'..='9' => MarkAttachState::KeycapBase { is_digit: true },
            '#' | '*' => MarkAttachState::KeycapBase { is_digit: false },
            '\u{203C}' | '\u{2049}' | '\u{3030}' | '\u{303D}' => {
                MarkAttachState::EmojiVariationBase
            }
            _ => {
                let classes = Classes::for_edition(edition, scalar);
                let cat = edition.major_category(scalar);
                if cat == MajorCategory::Punctuation
                    && edition.has_emoji_data()
                    && edition.text_presentation_base(scalar)
                {
                    MarkAttachState::EmojiVariationBase
                } else if !classes.contains(Class::WhiteSpace)
                    && !classes.contains(Class::DefaultIgnorable)
                    && matches!(
                        cat,
                        MajorCategory::Letter | MajorCategory::Number | MajorCategory::Symbol
                    )
                {
                    MarkAttachState::Attached
                } else {
                    MarkAttachState::Detached
                }
            }
        };
        prev_scalar = Some(scalar);
    }

    if closed
        && failed
        && let Some(start) = bad_start.take()
        && matches!(
            emit(Some(start..text.len()), work)?,
            MatchControl::Decided(())
        )
    {
        return Ok(MatchControl::Decided(()));
    }
    Ok(MatchControl::Continue)
}

fn is_blank_scalar(edition: Edition, scalar: char) -> bool {
    Classes::for_edition(edition, scalar).contains(Class::WhiteSpace)
        || matches!(
            scalar,
            '\u{2800}'
                | '\u{3164}'
                | '\u{115F}'
                | '\u{1160}'
                | '\u{FFA0}'
                | '\u{180E}'
                | '\u{034F}'
                | '\u{200B}'
                | '\u{200C}'
                | '\u{200D}'
                | '\u{2060}'
                | '\u{FEFF}'
        )
}

pub(super) fn blank(
    edition: Edition,
    text: &str,
    closed: bool,
    work: &mut WorkMeter<'_>,
    mut emit: impl FnMut(Range<usize>, &mut WorkMeter<'_>) -> Result<MatchControl, Exhaustion>,
) -> Result<MatchControl, Exhaustion> {
    if text.is_empty() {
        return Ok(MatchControl::Continue);
    }
    let mut chars = text.char_indices();
    while let Some((_, scalar)) = work.next_char_index(&mut chars)? {
        if !is_blank_scalar(edition, scalar) {
            return Ok(MatchControl::Continue);
        }
    }
    if closed {
        return emit(0..text.len(), work);
    }
    Ok(MatchControl::Continue)
}
