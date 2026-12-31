//! Fused single-pass dispatcher driving all `RuleMachine` implementations and the 14 stateless
//! rules from one `ScalarFacts` lookup per scalar.

use super::apostrophes::{ApostropheVariantsMachine, apostrophe_variants_trigger};
use super::blanks::{BlankSubstitutesMachine, blank_substitutes_trigger};
use super::core::{
    CTX_BASIC, CTX_FULL, CTX_NONE, CTX_PREV, CtxMode, REPERTOIRE_BIT, RuleMachine, RuleSink,
    ScalarFacts, SharedContext, rule_bit, run_single_char_machine, run_single_cluster_machine,
    run_single_hybrid, run_single_machine, run_single_stateless,
};
use super::debris::{
    PasteDebrisMachine, WordJoinersMachine, paste_debris_trigger, word_joiners_trigger,
};
use super::emoji::{EmojiMachine, emoji_trigger};
use super::invisibles::{InvisiblesMachine, invisibles_trigger};
use super::marks::{
    DetachedMarksMachine, ExcessiveMarksMachine, detached_marks_trigger, excessive_marks_trigger,
};
use super::non_nfc::{NonNfcMachine, non_nfc_trigger};
use super::scalars::{
    ControlsExceptTabLfCrMachine, DIRECTION_CONTROLS_MASK, STATELESS_RULES_MASK,
    SourceControlsMachine, char_only_stateless_hits, controls_except_tab_lf_cr_trigger,
    emit_stateless_hit, is_compatibility_note, source_controls_trigger, stateless_hits,
};
use super::separators::{
    SeparatorRule, SeparatorsMachine, ideographic_space_trigger, nonstandard_separators_trigger,
    space_variants_trigger,
};
use super::tags::{TagPayloadsMachine, tag_payloads_trigger};
use super::whitespace::{
    BlankMachine, LineBreaksMachine, LineEndWhitespaceMachine, OuterWhitespaceMachine,
    RepeatedSpacesMachine, cr_trigger, line_breaks_trigger, line_end_whitespace_trigger,
    outer_whitespace_trigger, repeated_spaces_trigger,
};
use super::words::{MixedScriptWordsMachine, mixed_script_words_trigger};
use super::{Event, Start};
use crate::accounting::Accounting;
use crate::profile::repertoire::{DelegatedClasses, RepertoireMachine};
use crate::{Edition, Exhaustion, PolicyMatcher, Repertoire, RuleId};

// Confirm `RuleId::ALL[i].index() == i` so `trailing_zeros()` maps directly to `RuleId::ALL`.
const _: () = {
    let mut i = 0usize;
    while i < RuleId::ALL.len() {
        #[allow(clippy::indexing_slicing)]
        {
            assert!(RuleId::ALL[i].index() == i);
        }
        i += 1;
    }
};

/// Mask of every stateful rule handled by the fused dispatcher.
pub(crate) const STEP3_STATEFUL_MASK: u64 = rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)
    | rule_bit(RuleId::SOURCE_CONTROLS)
    | rule_bit(RuleId::CR)
    | rule_bit(RuleId::LINE_BREAKS)
    | rule_bit(RuleId::LINE_END_WHITESPACE)
    | rule_bit(RuleId::OUTER_WHITESPACE)
    | rule_bit(RuleId::REPEATED_SPACES)
    | rule_bit(RuleId::BLANK)
    | rule_bit(RuleId::TAG_PAYLOADS)
    | rule_bit(RuleId::DETACHED_MARKS)
    | rule_bit(RuleId::EXCESSIVE_MARKS)
    | rule_bit(RuleId::BLANK_SUBSTITUTES)
    | rule_bit(RuleId::NONSTANDARD_SEPARATORS)
    | rule_bit(RuleId::SPACE_VARIANTS)
    | rule_bit(RuleId::IDEOGRAPHIC_SPACE)
    | rule_bit(RuleId::WORD_JOINERS)
    | rule_bit(RuleId::PASTE_DEBRIS)
    | rule_bit(RuleId::EMOJI)
    | rule_bit(RuleId::INVISIBLES)
    | rule_bit(RuleId::MIXED_SCRIPT_WORDS)
    | rule_bit(RuleId::NON_NFC)
    | rule_bit(RuleId::APOSTROPHE_VARIANTS);

/// Mask of rules that need grapheme-cluster start tracking.
const CLUSTER_RULES_MASK: u64 = rule_bit(RuleId::EMOJI) | rule_bit(RuleId::INVISIBLES);

/// Mask of stateful rules that can emit narrow review findings with deferred lookahead.
const REVIEW_NARROW_STATEFUL_MASK: u64 = rule_bit(RuleId::CR)
    | rule_bit(RuleId::TAG_PAYLOADS)
    | rule_bit(RuleId::BLANK_SUBSTITUTES)
    | rule_bit(RuleId::NONSTANDARD_SEPARATORS)
    | rule_bit(RuleId::SPACE_VARIANTS)
    | rule_bit(RuleId::IDEOGRAPHIC_SPACE)
    | rule_bit(RuleId::WORD_JOINERS)
    | rule_bit(RuleId::PASTE_DEBRIS)
    | rule_bit(RuleId::EMOJI)
    | rule_bit(RuleId::INVISIBLES);

/// Mask of stateful rules inspected by [`FusedDispatcher::open_wide_starts`].
const REVIEW_WIDE_OR_DELAYED_MASK: u64 = rule_bit(RuleId::OUTER_WHITESPACE)
    | rule_bit(RuleId::LINE_END_WHITESPACE)
    | rule_bit(RuleId::REPEATED_SPACES)
    | rule_bit(RuleId::DETACHED_MARKS)
    | rule_bit(RuleId::EXCESSIVE_MARKS)
    | rule_bit(RuleId::NON_NFC)
    | rule_bit(RuleId::MIXED_SCRIPT_WORDS)
    | rule_bit(RuleId::TAG_PAYLOADS)
    | rule_bit(RuleId::EMOJI)
    | rule_bit(RuleId::INVISIBLES)
    | rule_bit(RuleId::PASTE_DEBRIS)
    | rule_bit(RuleId::BLANK_SUBSTITUTES)
    | rule_bit(RuleId::NONSTANDARD_SEPARATORS)
    | rule_bit(RuleId::SPACE_VARIANTS)
    | rule_bit(RuleId::IDEOGRAPHIC_SPACE);

/// Active start offsets of wide stateful rules (and deferred-snap flag) for `ReviewStream`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenWideStarts {
    pub(crate) active_mask: u64,
    pub(crate) outer_ws: Option<usize>,
    pub(crate) line_end_ws: Option<usize>,
    pub(crate) repeated_spaces: Option<(usize, bool)>,
    pub(crate) detached_marks: Option<usize>,
    pub(crate) excessive_marks: Option<(usize, bool)>,
    pub(crate) non_nfc: Option<usize>,
    pub(crate) mixed_script_word: Option<(usize, usize)>,
    pub(crate) mixed_script_fork: Option<[(usize, usize); 2]>,
    pub(crate) mixed_script_has_fork: bool,
    pub(crate) tag_payload_start: Option<usize>,
    pub(crate) emoji_cluster_start: Option<usize>,
    pub(crate) delayed_snap_start: Option<usize>,
}

/// Mask of every rule handled by the fused dispatcher.
#[cfg(all(test, feature = "edition-u18"))]
pub(crate) const FUSED_RULES_MASK: u64 = STATELESS_RULES_MASK | STEP3_STATEFUL_MASK;

/// Rules whose trigger or stateless check reads `ScalarFacts` (`common_props.lookup`).
const NEEDS_FACTS_FOR_TRIGGER_MASK: u64 = DIRECTION_CONTROLS_MASK
    | rule_bit(RuleId::CONTROLS)
    | rule_bit(RuleId::CONTROLS_EXCEPT_LF)
    | rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)
    | rule_bit(RuleId::PRIVATE_USE)
    | rule_bit(RuleId::UNASSIGNED)
    | rule_bit(RuleId::STYLED_ALPHANUMERICS)
    | rule_bit(RuleId::SOURCE_CONTROLS)
    | rule_bit(RuleId::LINE_END_WHITESPACE)
    | rule_bit(RuleId::OUTER_WHITESPACE)
    | rule_bit(RuleId::REPEATED_SPACES)
    | rule_bit(RuleId::BLANK)
    | rule_bit(RuleId::DETACHED_MARKS)
    | rule_bit(RuleId::EXCESSIVE_MARKS);

/// Rules that need `ctx.prev` only.
const PREV_ONLY_CTX_RULES: u64 = rule_bit(RuleId::SOURCE_CONTROLS)
    | rule_bit(RuleId::TAG_PAYLOADS)
    | rule_bit(RuleId::BLANK_SUBSTITUTES);

/// Rules that need `prev`, `prev_start`, `prev_non_mark`, `prev_before_non_mark`, and
/// `prev_non_format_extender`.
const BASIC_CTX_RULES: u64 = rule_bit(RuleId::DETACHED_MARKS)
    | rule_bit(RuleId::NONSTANDARD_SEPARATORS)
    | rule_bit(RuleId::SPACE_VARIANTS)
    | rule_bit(RuleId::IDEOGRAPHIC_SPACE)
    | rule_bit(RuleId::APOSTROPHE_VARIANTS);

/// Rules that need full `SharedContext`.
const FULL_CTX_RULES: u64 = rule_bit(RuleId::WORD_JOINERS)
    | rule_bit(RuleId::PASTE_DEBRIS)
    | rule_bit(RuleId::INVISIBLES)
    | rule_bit(RuleId::NON_NFC);

/// Compute the conservative trigger mask for enabled stateful rules on `scalar`.
///
/// Every scalar that a stateful rule can start matching on MUST set its bit here.
pub(crate) fn stateful_trigger_mask(
    edition: Edition,
    scalar: char,
    facts: ScalarFacts,
    enabled_stateful: u64,
) -> u64 {
    let mut mask = 0u64;
    if (enabled_stateful & rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF)) != 0
        && controls_except_tab_lf_cr_trigger(scalar)
    {
        mask |= rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF);
    }
    if (enabled_stateful & rule_bit(RuleId::SOURCE_CONTROLS)) != 0
        && source_controls_trigger(scalar, facts)
    {
        mask |= rule_bit(RuleId::SOURCE_CONTROLS);
    }
    if (enabled_stateful & rule_bit(RuleId::CR)) != 0 && cr_trigger(scalar) {
        mask |= rule_bit(RuleId::CR);
    }
    if (enabled_stateful & rule_bit(RuleId::LINE_BREAKS)) != 0 && line_breaks_trigger(scalar) {
        mask |= rule_bit(RuleId::LINE_BREAKS);
    }
    if (enabled_stateful & rule_bit(RuleId::LINE_END_WHITESPACE)) != 0
        && line_end_whitespace_trigger(scalar, facts)
    {
        mask |= rule_bit(RuleId::LINE_END_WHITESPACE);
    }
    if (enabled_stateful & rule_bit(RuleId::OUTER_WHITESPACE)) != 0
        && outer_whitespace_trigger(scalar, facts)
    {
        mask |= rule_bit(RuleId::OUTER_WHITESPACE);
    }
    if (enabled_stateful & rule_bit(RuleId::REPEATED_SPACES)) != 0
        && repeated_spaces_trigger(scalar, facts)
    {
        mask |= rule_bit(RuleId::REPEATED_SPACES);
    }
    if (enabled_stateful & rule_bit(RuleId::TAG_PAYLOADS)) != 0 && tag_payloads_trigger(scalar) {
        mask |= rule_bit(RuleId::TAG_PAYLOADS);
    }
    if (enabled_stateful & rule_bit(RuleId::DETACHED_MARKS)) != 0
        && detached_marks_trigger(scalar, facts)
    {
        mask |= rule_bit(RuleId::DETACHED_MARKS);
    }
    if (enabled_stateful & rule_bit(RuleId::EXCESSIVE_MARKS)) != 0
        && excessive_marks_trigger(edition, scalar, facts)
    {
        mask |= rule_bit(RuleId::EXCESSIVE_MARKS);
    }
    if (enabled_stateful & rule_bit(RuleId::BLANK_SUBSTITUTES)) != 0
        && blank_substitutes_trigger(scalar)
    {
        mask |= rule_bit(RuleId::BLANK_SUBSTITUTES);
    }
    if (enabled_stateful & rule_bit(RuleId::NONSTANDARD_SEPARATORS)) != 0
        && nonstandard_separators_trigger(scalar)
    {
        mask |= rule_bit(RuleId::NONSTANDARD_SEPARATORS);
    }
    if (enabled_stateful & rule_bit(RuleId::SPACE_VARIANTS)) != 0 && space_variants_trigger(scalar)
    {
        mask |= rule_bit(RuleId::SPACE_VARIANTS);
    }
    if (enabled_stateful & rule_bit(RuleId::IDEOGRAPHIC_SPACE)) != 0
        && ideographic_space_trigger(scalar)
    {
        mask |= rule_bit(RuleId::IDEOGRAPHIC_SPACE);
    }
    if (enabled_stateful & rule_bit(RuleId::APOSTROPHE_VARIANTS)) != 0
        && apostrophe_variants_trigger(scalar)
    {
        mask |= rule_bit(RuleId::APOSTROPHE_VARIANTS);
    }
    if (enabled_stateful & rule_bit(RuleId::WORD_JOINERS)) != 0 && word_joiners_trigger(scalar) {
        mask |= rule_bit(RuleId::WORD_JOINERS);
    }
    if (enabled_stateful & rule_bit(RuleId::PASTE_DEBRIS)) != 0 && paste_debris_trigger(scalar) {
        mask |= rule_bit(RuleId::PASTE_DEBRIS);
    }
    if (enabled_stateful & rule_bit(RuleId::EMOJI)) != 0 && emoji_trigger(edition, scalar, facts) {
        mask |= rule_bit(RuleId::EMOJI);
    }
    if (enabled_stateful & rule_bit(RuleId::INVISIBLES)) != 0
        && invisibles_trigger(edition, scalar, facts)
    {
        mask |= rule_bit(RuleId::INVISIBLES);
    }
    if (enabled_stateful & rule_bit(RuleId::MIXED_SCRIPT_WORDS)) != 0
        && mixed_script_words_trigger(facts)
    {
        mask |= rule_bit(RuleId::MIXED_SCRIPT_WORDS);
    }
    if (enabled_stateful & rule_bit(RuleId::NON_NFC)) != 0
        && non_nfc_trigger(edition, scalar, facts)
    {
        mask |= rule_bit(RuleId::NON_NFC);
    }
    mask
}

fn emit_stateless_hits(
    edition: Edition,
    mut hits: u64,
    scalar: char,
    facts: ScalarFacts,
    at: usize,
    end: usize,
    acct: &mut Accounting<'_>,
    emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
) -> Result<(), Exhaustion> {
    while hits != 0 {
        let idx = hits.trailing_zeros() as usize;
        if let Some(&rule) = RuleId::ALL.get(idx) {
            let mut rule_emit =
                |ev: Event, a: &mut Accounting<'_>| emit(PolicyMatcher::Rule(rule), ev, a);
            emit_stateless_hit(edition, rule, scalar, facts, at..end, acct, &mut rule_emit)?;
        }
        hits &= hits - 1;
    }
    Ok(())
}

/// `cr` (`cr`) or `line-breaks` alone, through one driver for the machine both share.
fn run_line_breaks(
    edition: Edition,
    text: &str,
    start: Start,
    cr: bool,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let trigger = move |scalar: char| {
        if cr {
            cr_trigger(scalar)
        } else {
            line_breaks_trigger(scalar)
        }
    };
    run_single_char_machine::<_, CTX_NONE>(
        edition,
        text,
        start,
        LineBreaksMachine::new(cr),
        trigger,
        acct,
        emit,
    )
}

/// `nonstandard-separators`, `space-variants` or `ideographic-space` alone, through one driver
/// for the machine they share.
fn run_separators(
    edition: Edition,
    text: &str,
    start: Start,
    rule: SeparatorRule,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let trigger = move |scalar: char| match rule {
        SeparatorRule::Nonstandard => nonstandard_separators_trigger(scalar),
        SeparatorRule::SpaceVariants => space_variants_trigger(scalar),
        SeparatorRule::Ideographic => ideographic_space_trigger(scalar),
    };
    run_single_char_machine::<_, CTX_BASIC>(
        edition,
        text,
        start,
        SeparatorsMachine::new(edition, rule),
        trigger,
        acct,
        emit,
    )
}

/// Dispatch one Step 3 rule through its monomorphized single-rule driver so single-rule
/// `matchers::run` pays zero multi-rule bitmask overhead while reusing the exact same
/// `RuleMachine` and `stateless_hits` implementations.
pub(crate) fn run_single_step3_rule(
    edition: Edition,
    text: &str,
    start: Start,
    rule: RuleId,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    match rule {
        RuleId::DIRECTION_OVERRIDES => run_single_stateless::<
            { RuleId::DIRECTION_OVERRIDES.index() },
            true,
        >(edition, text, acct, emit),
        RuleId::DIRECTION_ISOLATES => run_single_stateless::<
            { RuleId::DIRECTION_ISOLATES.index() },
            true,
        >(edition, text, acct, emit),
        RuleId::DIRECTION_EMBEDDINGS => run_single_stateless::<
            { RuleId::DIRECTION_EMBEDDINGS.index() },
            true,
        >(edition, text, acct, emit),
        RuleId::DIRECTION_MARKS => {
            run_single_stateless::<{ RuleId::DIRECTION_MARKS.index() }, false>(
                edition, text, acct, emit,
            )
        }
        RuleId::CONTROLS => {
            run_single_stateless::<{ RuleId::CONTROLS.index() }, true>(edition, text, acct, emit)
        }
        RuleId::CONTROLS_EXCEPT_LF => run_single_stateless::<
            { RuleId::CONTROLS_EXCEPT_LF.index() },
            true,
        >(edition, text, acct, emit),
        RuleId::CONTROLS_EXCEPT_TAB_LF => {
            run_single_hybrid::<{ RuleId::CONTROLS_EXCEPT_TAB_LF.index() }, _, CTX_NONE>(
                edition,
                text,
                start,
                ControlsExceptTabLfCrMachine::new(),
                |scalar, _| controls_except_tab_lf_cr_trigger(scalar),
                acct,
                emit,
            )
        }
        RuleId::STYLED_ALPHANUMERICS => run_single_stateless::<
            { RuleId::STYLED_ALPHANUMERICS.index() },
            true,
        >(edition, text, acct, emit),
        RuleId::WIDTH_FORMS => run_single_stateless::<{ RuleId::WIDTH_FORMS.index() }, false>(
            edition, text, acct, emit,
        ),
        RuleId::PRIVATE_USE => {
            run_single_stateless::<{ RuleId::PRIVATE_USE.index() }, true>(edition, text, acct, emit)
        }
        RuleId::UNASSIGNED => {
            run_single_stateless::<{ RuleId::UNASSIGNED.index() }, true>(edition, text, acct, emit)
        }
        RuleId::OBJECT_REPLACEMENTS => run_single_stateless::<
            { RuleId::OBJECT_REPLACEMENTS.index() },
            false,
        >(edition, text, acct, emit),
        RuleId::REPLACEMENT_CHARACTERS => run_single_stateless::<
            { RuleId::REPLACEMENT_CHARACTERS.index() },
            false,
        >(edition, text, acct, emit),
        RuleId::SOFT_HYPHENS => run_single_stateless::<{ RuleId::SOFT_HYPHENS.index() }, false>(
            edition, text, acct, emit,
        ),
        RuleId::HYPHEN_VARIANTS => {
            run_single_stateless::<{ RuleId::HYPHEN_VARIANTS.index() }, false>(
                edition, text, acct, emit,
            )
        }
        RuleId::LATIN_LIGATURES => {
            run_single_stateless::<{ RuleId::LATIN_LIGATURES.index() }, false>(
                edition, text, acct, emit,
            )
        }
        RuleId::SOURCE_CONTROLS => run_single_machine::<_, CTX_PREV>(
            edition,
            text,
            start,
            SourceControlsMachine::new(),
            source_controls_trigger,
            acct,
            emit,
        ),
        RuleId::CR => run_line_breaks(edition, text, start, true, acct, emit),
        RuleId::LINE_BREAKS => run_line_breaks(edition, text, start, false, acct, emit),
        RuleId::LINE_END_WHITESPACE => run_single_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            LineEndWhitespaceMachine::new(),
            line_end_whitespace_trigger,
            acct,
            emit,
        ),
        RuleId::OUTER_WHITESPACE => run_single_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            OuterWhitespaceMachine::new(),
            outer_whitespace_trigger,
            acct,
            emit,
        ),
        RuleId::REPEATED_SPACES => run_single_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            RepeatedSpacesMachine::new(),
            repeated_spaces_trigger,
            acct,
            emit,
        ),
        RuleId::BLANK => run_single_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            BlankMachine::new(),
            |_, _| true,
            acct,
            emit,
        ),
        RuleId::TAG_PAYLOADS => run_single_char_machine::<_, CTX_PREV>(
            edition,
            text,
            start,
            TagPayloadsMachine::new(edition),
            tag_payloads_trigger,
            acct,
            emit,
        ),
        RuleId::DETACHED_MARKS => run_single_machine::<_, CTX_BASIC>(
            edition,
            text,
            start,
            DetachedMarksMachine::new(edition),
            detached_marks_trigger,
            acct,
            emit,
        ),
        RuleId::EXCESSIVE_MARKS => run_single_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            ExcessiveMarksMachine::new(edition),
            |scalar, facts| excessive_marks_trigger(edition, scalar, facts),
            acct,
            emit,
        ),
        RuleId::BLANK_SUBSTITUTES => run_single_char_machine::<_, CTX_PREV>(
            edition,
            text,
            start,
            BlankSubstitutesMachine::new(edition),
            blank_substitutes_trigger,
            acct,
            emit,
        ),
        RuleId::NONSTANDARD_SEPARATORS => {
            run_separators(edition, text, start, SeparatorRule::Nonstandard, acct, emit)
        }
        RuleId::SPACE_VARIANTS => run_separators(
            edition,
            text,
            start,
            SeparatorRule::SpaceVariants,
            acct,
            emit,
        ),
        RuleId::IDEOGRAPHIC_SPACE => {
            run_separators(edition, text, start, SeparatorRule::Ideographic, acct, emit)
        }
        RuleId::APOSTROPHE_VARIANTS => run_single_char_machine::<_, CTX_BASIC>(
            edition,
            text,
            start,
            ApostropheVariantsMachine::new(edition),
            apostrophe_variants_trigger,
            acct,
            emit,
        ),
        RuleId::WORD_JOINERS => run_single_char_machine::<_, CTX_FULL>(
            edition,
            text,
            start,
            WordJoinersMachine::new(edition),
            word_joiners_trigger,
            acct,
            emit,
        ),
        RuleId::PASTE_DEBRIS => run_single_char_machine::<_, CTX_FULL>(
            edition,
            text,
            start,
            PasteDebrisMachine::new(edition, start),
            paste_debris_trigger,
            acct,
            emit,
        ),
        RuleId::EMOJI => run_single_cluster_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            EmojiMachine::new(edition),
            |scalar, facts| emoji_trigger(edition, scalar, facts),
            acct,
            emit,
        ),
        RuleId::INVISIBLES => run_single_cluster_machine::<_, CTX_FULL>(
            edition,
            text,
            start,
            InvisiblesMachine::new(edition, start),
            |scalar, facts| invisibles_trigger(edition, scalar, facts),
            acct,
            emit,
        ),
        RuleId::MIXED_SCRIPT_WORDS => run_single_machine::<_, CTX_NONE>(
            edition,
            text,
            start,
            MixedScriptWordsMachine::new(edition),
            |_, facts| mixed_script_words_trigger(facts),
            acct,
            emit,
        ),
        RuleId::NON_NFC => run_single_machine::<_, CTX_BASIC>(
            edition,
            text,
            start,
            NonNfcMachine::new(edition),
            |scalar, facts| non_nfc_trigger(edition, scalar, facts),
            acct,
            emit,
        ),
    }
}

/// Slots of [`FusedDispatcher`]'s memo, indexed by the low bits of the scalar. Keeping 16 slots
/// (512 B) cuts dispatcher size and init cost sharply.
const MEMO_SLOTS: usize = 16;

/// What a step works out from its scalar alone, for every rule at once, so text that repeats its
/// characters works it out once per character: the facts before grapheme tracking, the stateful
/// triggers apart from the cluster-start part of `invisibles`'s, the stateless hits, whether the
/// scalar can start an emoji, which that part needs, and whether the review notes it as a
/// compatibility character.
#[derive(Clone, Copy)]
struct ScalarMemo {
    triggers: u64,
    hits: u64,
    props: bounded_unicode::ScalarProps,
    /// The scalar (`u32::MAX` marks an empty slot).
    key: u32,
    flags: u8,
}

const MEMO_GRAPHEME_EXTENDER: u8 = 1 << 0;
const MEMO_EMOJI_STARTER: u8 = 1 << 1;
const MEMO_COMPAT_NOTE: u8 = 1 << 2;

const _: () = assert!(std::mem::size_of::<ScalarMemo>() <= 32);

impl ScalarMemo {
    const EMPTY: Self = Self {
        triggers: 0,
        hits: 0,
        props: bounded_unicode::ScalarProps::EMPTY,
        key: u32::MAX,
        flags: 0,
    };
    fn of(edition: Edition, scalar: char) -> Self {
        let facts = ScalarFacts::of(edition, scalar);
        let mut flags = 0u8;
        if facts.grapheme_extender {
            flags |= MEMO_GRAPHEME_EXTENDER;
        }
        if edition.unicode().is_emoji_starter(scalar) {
            flags |= MEMO_EMOJI_STARTER;
        }
        if is_compatibility_note(edition, scalar) {
            flags |= MEMO_COMPAT_NOTE;
        }
        Self {
            triggers: stateful_trigger_mask(edition, scalar, facts, STEP3_STATEFUL_MASK),
            hits: stateless_hits(edition, scalar, facts, STATELESS_RULES_MASK),
            props: facts.props,
            key: u32::from(scalar),
            flags,
        }
    }

    #[inline]
    const fn facts(self) -> ScalarFacts {
        ScalarFacts {
            props: self.props,
            classes: crate::Classes::from_scalar_classes(self.props.scalar_classes()),
            grapheme_extender: (self.flags & MEMO_GRAPHEME_EXTENDER) != 0,
            is_cluster_start: false,
        }
    }

    #[inline]
    const fn emoji_starter(self) -> bool {
        (self.flags & MEMO_EMOJI_STARTER) != 0
    }

    #[inline]
    const fn compatibility_note(self) -> bool {
        (self.flags & MEMO_COMPAT_NOTE) != 0
    }
}

/// Fused single-pass matcher dispatcher for all 34 rules and optional `repertoire`.
pub(crate) struct FusedDispatcher<'r> {
    edition: Edition,
    start: Start,
    enabled_stateless: u64,
    enabled_stateful: u64,
    active_state_mask: u64,
    ctx_mode: CtxMode,
    boundaries: Option<bounded_unicode::grapheme::Boundaries>,
    offset: usize,
    ctx: SharedContext,
    ctrl_tab_lf_cr: ControlsExceptTabLfCrMachine,
    source_controls: SourceControlsMachine,
    cr: LineBreaksMachine,
    line_breaks: LineBreaksMachine,
    line_end_ws: LineEndWhitespaceMachine,
    outer_ws: OuterWhitespaceMachine,
    repeated_spaces: RepeatedSpacesMachine,
    blank: BlankMachine,
    tags: TagPayloadsMachine,
    detached_marks: DetachedMarksMachine,
    excessive_marks: ExcessiveMarksMachine,
    blank_subs: BlankSubstitutesMachine,
    nonstandard_seps: SeparatorsMachine,
    space_variants: SeparatorsMachine,
    ideographic_space: SeparatorsMachine,
    apostrophes: ApostropheVariantsMachine,
    word_joiners: WordJoinersMachine,
    paste_debris: PasteDebrisMachine,
    emoji: EmojiMachine,
    invisibles: InvisiblesMachine,
    mixed_script: MixedScriptWordsMachine,
    non_nfc: NonNfcMachine,
    repertoire: Option<RepertoireMachine<'r>>,
    memo: [ScalarMemo; MEMO_SLOTS],
}

impl<'r> FusedDispatcher<'r> {
    pub(crate) fn with_repertoire(
        edition: Edition,
        start: Start,
        rule_mask: u64,
        repertoire: Option<(&'r Repertoire, DelegatedClasses)>,
    ) -> Self {
        let enabled_stateless = rule_mask & STATELESS_RULES_MASK;
        let enabled_stateful = rule_mask & STEP3_STATEFUL_MASK;
        let rep_machine = repertoire.map(|(rep, del)| RepertoireMachine::new(edition, rep, del));
        // `blank` starts awake so it inspects scalar 0 and deactivates permanently on the first
        // non-blank scalar.
        let active_state_mask = enabled_stateful & rule_bit(RuleId::BLANK);
        let ctx_mode = if (enabled_stateful & FULL_CTX_RULES) != 0 {
            CtxMode::Full
        } else if (enabled_stateful & BASIC_CTX_RULES) != 0 || rep_machine.is_some() {
            CtxMode::Basic
        } else if (enabled_stateful & PREV_ONLY_CTX_RULES) != 0 {
            CtxMode::PrevOnly
        } else {
            CtxMode::None
        };
        let boundaries = ((enabled_stateful & CLUSTER_RULES_MASK) != 0)
            .then(|| edition.unicode().grapheme_boundaries());
        Self {
            edition,
            start,
            enabled_stateless,
            enabled_stateful,
            active_state_mask,
            ctx_mode,
            boundaries,
            offset: 0,
            ctx: SharedContext::new(),
            ctrl_tab_lf_cr: ControlsExceptTabLfCrMachine::new(),
            source_controls: SourceControlsMachine::new(),
            cr: LineBreaksMachine::new(true),
            line_breaks: LineBreaksMachine::new(false),
            line_end_ws: LineEndWhitespaceMachine::new(),
            outer_ws: OuterWhitespaceMachine::new(),
            repeated_spaces: RepeatedSpacesMachine::new(),
            blank: BlankMachine::new(),
            tags: TagPayloadsMachine::new(edition),
            detached_marks: DetachedMarksMachine::new(edition),
            excessive_marks: ExcessiveMarksMachine::new(edition),
            blank_subs: BlankSubstitutesMachine::new(edition),
            nonstandard_seps: SeparatorsMachine::new(edition, SeparatorRule::Nonstandard),
            space_variants: SeparatorsMachine::new(edition, SeparatorRule::SpaceVariants),
            ideographic_space: SeparatorsMachine::new(edition, SeparatorRule::Ideographic),
            apostrophes: ApostropheVariantsMachine::new(edition),
            word_joiners: WordJoinersMachine::new(edition),
            paste_debris: PasteDebrisMachine::new(edition, start),
            emoji: EmojiMachine::new(edition),
            invisibles: InvisiblesMachine::new(edition, start),
            mixed_script: MixedScriptWordsMachine::new(edition),
            non_nfc: NonNfcMachine::new(edition),
            repertoire: rep_machine,
            memo: [ScalarMemo::EMPTY; MEMO_SLOTS],
        }
    }

    /// Whether the review notes `scalar` as a compatibility character: a non-ASCII scalar in the
    /// edition's compatibility notes, or U+00B2 or U+00B3. Read from the memo a step just filled.
    #[inline]
    pub(crate) fn is_compatibility_note(&self, scalar: char) -> bool {
        let key = u32::from(scalar);
        match self.memo.get(key as usize % MEMO_SLOTS) {
            Some(slot) if slot.key == key => slot.compatibility_note(),
            _ => ScalarMemo::of(self.edition, scalar).compatibility_note(),
        }
    }

    /// The memo of `scalar`, worked out and kept if its slot holds another scalar.
    #[inline]
    fn memo(&mut self, scalar: char) -> ScalarMemo {
        let key = u32::from(scalar);
        let Some(slot) = self.memo.get_mut(key as usize % MEMO_SLOTS) else {
            return ScalarMemo::of(self.edition, scalar);
        };
        if slot.key != key {
            *slot = ScalarMemo::of(self.edition, scalar);
        }
        *slot
    }

    #[inline]
    fn set_active(&mut self, rule: RuleId, active: bool) {
        let bit = rule_bit(rule);
        if active {
            self.active_state_mask |= bit;
        } else {
            self.active_state_mask &= !bit;
        }
    }

    pub(crate) fn feed_str(
        &mut self,
        chunk: &str,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<(), Exhaustion> {
        let has_rep = self.repertoire.is_some();
        let enabled_all = self.enabled_stateless | self.enabled_stateful;
        if enabled_all == 0 && !has_rep {
            return Ok(());
        }
        let edition = self.edition;
        let ctx_mode = self.ctx_mode;
        let has_stateful = self.enabled_stateful != 0;
        let has_stateless = self.enabled_stateless != 0;

        // Fast path 1: rules whose trigger/stateless check never reads `ScalarFacts`
        // (avoids `common_props.lookup` completely on non-matching scalars).
        const FAST_CHAR_STATEFUL_MASK: u64 =
            rule_bit(RuleId::CR) | rule_bit(RuleId::LINE_BREAKS) | rule_bit(RuleId::TAG_PAYLOADS);
        if !has_rep
            && (enabled_all & NEEDS_FACTS_FOR_TRIGGER_MASK) == 0
            && (self.enabled_stateful & !FAST_CHAR_STATEFUL_MASK) == 0
        {
            if !has_stateful {
                let active_stateless = self.enabled_stateless;
                for scalar in chunk.chars() {
                    let at = self.offset;
                    let end = at + scalar.len_utf8();
                    let hits = char_only_stateless_hits(edition, scalar, active_stateless);
                    if hits != 0 {
                        let facts = ScalarFacts::of(edition, scalar);
                        emit_stateless_hits(edition, hits, scalar, facts, at, end, acct, emit)?;
                    }
                    self.offset = end;
                }
                return Ok(());
            }

            // Char-only stateful rules: `cr`, `line-breaks`, `tag-payloads`.
            let enabled_stateful = self.enabled_stateful;
            let active_stateless = self.enabled_stateless;
            for scalar in chunk.chars() {
                let at = self.offset;
                let end = at + scalar.len_utf8();
                let mut triggers = 0u64;
                if (enabled_stateful & rule_bit(RuleId::CR)) != 0 && cr_trigger(scalar) {
                    triggers |= rule_bit(RuleId::CR);
                }
                if (enabled_stateful & rule_bit(RuleId::LINE_BREAKS)) != 0
                    && line_breaks_trigger(scalar)
                {
                    triggers |= rule_bit(RuleId::LINE_BREAKS);
                }
                if (enabled_stateful & rule_bit(RuleId::TAG_PAYLOADS)) != 0
                    && tag_payloads_trigger(scalar)
                {
                    triggers |= rule_bit(RuleId::TAG_PAYLOADS);
                }
                let wake = (triggers | self.active_state_mask) & enabled_stateful;
                let hits = if has_stateless {
                    char_only_stateless_hits(edition, scalar, active_stateless)
                } else {
                    0
                };
                if wake != 0 || hits != 0 {
                    let facts = ScalarFacts::of(edition, scalar);
                    if wake != 0 {
                        if (wake & rule_bit(RuleId::CR)) != 0 {
                            let mut rule_emit = |ev: Event, a: &mut Accounting<'_>| {
                                emit(PolicyMatcher::Rule(RuleId::CR), ev, a)
                            };
                            self.cr.push_scalar(
                                scalar,
                                facts,
                                &self.ctx,
                                at,
                                end,
                                acct,
                                &mut rule_emit,
                            )?;
                            self.set_active(RuleId::CR, !self.cr.is_idle());
                        }
                        if (wake & rule_bit(RuleId::LINE_BREAKS)) != 0 {
                            let mut rule_emit = |ev: Event, a: &mut Accounting<'_>| {
                                emit(PolicyMatcher::Rule(RuleId::LINE_BREAKS), ev, a)
                            };
                            self.line_breaks.push_scalar(
                                scalar,
                                facts,
                                &self.ctx,
                                at,
                                end,
                                acct,
                                &mut rule_emit,
                            )?;
                            self.set_active(RuleId::LINE_BREAKS, !self.line_breaks.is_idle());
                        }
                        if (wake & rule_bit(RuleId::TAG_PAYLOADS)) != 0 {
                            let mut rule_emit = |ev: Event, a: &mut Accounting<'_>| {
                                emit(PolicyMatcher::Rule(RuleId::TAG_PAYLOADS), ev, a)
                            };
                            self.tags.push_scalar(
                                scalar,
                                facts,
                                &self.ctx,
                                at,
                                end,
                                acct,
                                &mut rule_emit,
                            )?;
                            self.set_active(RuleId::TAG_PAYLOADS, !self.tags.is_idle());
                        }
                    }
                    if hits != 0 {
                        emit_stateless_hits(edition, hits, scalar, facts, at, end, acct, emit)?;
                    }
                }
                if ctx_mode == CtxMode::PrevOnly {
                    self.ctx.advance_prev_only(scalar);
                }
                self.offset = end;
            }
            return Ok(());
        }

        // Fast path 2: stateless-only subset requiring `ScalarFacts`.
        if !has_rep && !has_stateful && has_stateless {
            let active_stateless = self.enabled_stateless;
            for scalar in chunk.chars() {
                let at = self.offset;
                let end = at + scalar.len_utf8();
                let facts = ScalarFacts::of(edition, scalar);
                let hits = stateless_hits(edition, scalar, facts, active_stateless);
                if hits != 0 {
                    emit_stateless_hits(edition, hits, scalar, facts, at, end, acct, emit)?;
                }
                self.offset = end;
            }
            return Ok(());
        }

        // Full fused path.
        for scalar in chunk.chars() {
            let at = self.offset;
            let end = at + scalar.len_utf8();
            let _ = self.step_scalar_full(scalar, at, end, acct, emit)?;
            if self.enabled_stateful == 0
                && self.enabled_stateless == 0
                && self.repertoire.is_none()
            {
                return Ok(());
            }
        }
        Ok(())
    }

    #[inline]
    pub(crate) fn set_start(&mut self, start: Start) {
        self.start = start;
        self.paste_debris.set_start_mode(start);
        self.invisibles.set_start_mode(start);
    }

    #[inline]
    pub(crate) fn step_scalar_precomputed(
        &mut self,
        scalar: char,
        mut facts: ScalarFacts,
        at: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<(), Exhaustion> {
        let edition = self.edition;
        let start_mode = self.start;
        let ctx_mode = self.ctx_mode;
        let has_stateless = self.enabled_stateless != 0;

        let memo = self.memo(scalar);
        if let Some(boundaries) = &mut self.boundaries {
            facts.is_cluster_start = boundaries.starts_cluster_props(facts.props);
        }
        self.step_scalar_after_facts(
            edition,
            start_mode,
            ctx_mode,
            has_stateless,
            scalar,
            facts,
            memo,
            at,
            end,
            acct,
            emit,
        )
    }

    #[inline]
    pub(crate) fn step_scalar_with_facts(
        &mut self,
        scalar: char,
        at: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<ScalarFacts, Exhaustion> {
        self.step_scalar_full(scalar, at, end, acct, emit)
    }

    fn step_scalar_full(
        &mut self,
        scalar: char,
        at: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<ScalarFacts, Exhaustion> {
        let edition = self.edition;
        let start_mode = self.start;
        let ctx_mode = self.ctx_mode;
        let has_stateless = self.enabled_stateless != 0;

        let memo = self.memo(scalar);
        let mut facts = memo.facts();
        if let Some(boundaries) = &mut self.boundaries {
            facts.is_cluster_start = boundaries.starts_cluster_props(facts.props);
        }

        self.step_scalar_after_facts(
            edition,
            start_mode,
            ctx_mode,
            has_stateless,
            scalar,
            facts,
            memo,
            at,
            end,
            acct,
            emit,
        )?;
        Ok(facts)
    }

    fn dispatch_wake_rules(
        &mut self,
        wake: u64,
        scalar: char,
        facts: ScalarFacts,
        at: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<(), Exhaustion> {
        macro_rules! step_rule {
            ($rule:expr, $machine:ident) => {
                if (wake & rule_bit($rule)) != 0 {
                    let mut rule_emit =
                        |ev: Event, a: &mut Accounting<'_>| emit(PolicyMatcher::Rule($rule), ev, a);
                    self.$machine.push_scalar(
                        scalar,
                        facts,
                        &self.ctx,
                        at,
                        end,
                        acct,
                        &mut rule_emit,
                    )?;
                    if self.$machine.is_permanently_done() {
                        self.enabled_stateful &= !rule_bit($rule);
                        self.active_state_mask &= !rule_bit($rule);
                    } else {
                        self.set_active($rule, !self.$machine.is_idle());
                    }
                }
            };
        }
        step_rule!(RuleId::CONTROLS_EXCEPT_TAB_LF, ctrl_tab_lf_cr);
        step_rule!(RuleId::SOURCE_CONTROLS, source_controls);
        step_rule!(RuleId::CR, cr);
        step_rule!(RuleId::LINE_BREAKS, line_breaks);
        step_rule!(RuleId::LINE_END_WHITESPACE, line_end_ws);
        step_rule!(RuleId::OUTER_WHITESPACE, outer_ws);
        step_rule!(RuleId::REPEATED_SPACES, repeated_spaces);
        step_rule!(RuleId::BLANK, blank);
        step_rule!(RuleId::TAG_PAYLOADS, tags);
        step_rule!(RuleId::DETACHED_MARKS, detached_marks);
        step_rule!(RuleId::EXCESSIVE_MARKS, excessive_marks);
        step_rule!(RuleId::BLANK_SUBSTITUTES, blank_subs);
        step_rule!(RuleId::NONSTANDARD_SEPARATORS, nonstandard_seps);
        step_rule!(RuleId::SPACE_VARIANTS, space_variants);
        step_rule!(RuleId::IDEOGRAPHIC_SPACE, ideographic_space);
        step_rule!(RuleId::APOSTROPHE_VARIANTS, apostrophes);
        step_rule!(RuleId::WORD_JOINERS, word_joiners);
        step_rule!(RuleId::PASTE_DEBRIS, paste_debris);
        step_rule!(RuleId::EMOJI, emoji);
        step_rule!(RuleId::INVISIBLES, invisibles);
        step_rule!(RuleId::MIXED_SCRIPT_WORDS, mixed_script);
        step_rule!(RuleId::NON_NFC, non_nfc);
        Ok(())
    }

    fn step_scalar_after_facts(
        &mut self,
        edition: Edition,
        start_mode: Start,
        ctx_mode: CtxMode,
        has_stateless: bool,
        scalar: char,
        facts: ScalarFacts,
        memo: ScalarMemo,
        at: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<(), Exhaustion> {
        // `stateful_trigger_mask` for this scalar and its `facts`: the memo's scalar-only part,
        // and `invisibles`'s trigger on an emoji starter that starts a cluster.
        let mut triggers = memo.triggers;
        if facts.is_cluster_start && memo.emoji_starter() {
            triggers |= rule_bit(RuleId::INVISIBLES);
        }
        let wake = (triggers | self.active_state_mask) & self.enabled_stateful;
        if wake != 0 {
            self.dispatch_wake_rules(wake, scalar, facts, at, end, acct, emit)?;
        }

        if let Some(rep) = &mut self.repertoire
            && (!rep.is_idle() || rep.triggers(scalar, facts))
        {
            let mut rep_emit =
                |ev: Event, a: &mut Accounting<'_>| emit(PolicyMatcher::Repertoire, ev, a);
            rep.push_scalar(scalar, facts, &self.ctx, at, end, acct, &mut rep_emit)?;
            if rep.is_idle() {
                self.active_state_mask &= !REPERTOIRE_BIT;
            } else {
                self.active_state_mask |= REPERTOIRE_BIT;
            }
        }

        if has_stateless {
            let hits = memo.hits & self.enabled_stateless;
            if hits != 0 {
                emit_stateless_hits(edition, hits, scalar, facts, at, end, acct, emit)?;
            }
        }

        match ctx_mode {
            CtxMode::None => {}
            CtxMode::PrevOnly => self.ctx.advance_prev_only(scalar),
            CtxMode::Basic => self.ctx.advance_basic(scalar, facts, at),
            CtxMode::Full => self.ctx.advance(scalar, facts, at, start_mode),
        }
        self.offset = end;
        Ok(())
    }

    /// Whether a boring run can be skimmed past these guards: `Some` when no machine holds state
    /// except optionally `mixed-script-words` inside a non-forked single-script or Han/Kana word.
    #[inline]
    pub(crate) fn boring_skim_word_state(
        &self,
    ) -> Option<Option<crate::compiled_skim::BoringWord>> {
        if self.active_state_mask == 0 {
            Some(None)
        } else if self.active_state_mask == rule_bit(RuleId::MIXED_SCRIPT_WORDS) {
            self.mixed_script.boring_word_state().map(Some)
        } else {
            None
        }
    }

    #[inline]
    pub(crate) fn is_idle_for_review_skim(&self) -> bool {
        self.active_state_mask == 0
            || (self.active_state_mask == rule_bit(RuleId::BLANK) && self.offset == 0)
    }

    #[inline]
    pub(crate) fn can_maybe_reenter_review_skim(&self) -> bool {
        let mask = self.active_state_mask & !rule_bit(RuleId::MIXED_SCRIPT_WORDS);
        mask == 0 || (mask == rule_bit(RuleId::BLANK) && self.offset == 0)
    }

    #[inline]
    pub(crate) const fn active_state_mask_is_zero(&self) -> bool {
        self.active_state_mask == 0
    }

    #[inline]
    pub(crate) const fn has_no_repertoire(&self) -> bool {
        self.repertoire.is_none()
    }

    #[inline]
    pub(crate) const fn is_only_outer_ws_and_blank(&self) -> bool {
        self.active_state_mask == (rule_bit(RuleId::OUTER_WHITESPACE) | rule_bit(RuleId::BLANK))
    }

    #[inline]
    pub(crate) fn sync_offset_and_ctx(
        &mut self,
        dec_offset_after: usize,
        tail: &crate::compiled_skim::BoringTailCtx,
    ) {
        self.offset = dec_offset_after;
        self.ctx.sync_boring_run(dec_offset_after, tail);
    }

    /// Single admission skim-entry check returning `Some(prior_word)` when the dispatcher can
    /// skim a boring run (combining `boring_skim_word_state` and offset-0 `blank` idleness).
    #[inline]
    pub(crate) fn skim_entry_word(&self) -> Option<Option<crate::compiled_skim::BoringWord>> {
        if let Some(w) = self.boring_skim_word_state() {
            Some(w)
        } else if self.offset == 0 && self.is_idle_for_review_skim() {
            Some(None)
        } else {
            None
        }
    }

    /// Record that a failed-word skim returned `consumed == 0`.
    #[inline]
    pub(crate) fn note_failed_word_skim(&mut self) {
        self.mixed_script.note_failed_skim();
    }

    /// Single admission skim-entry check combining `boring_skim_word_state` and offset-0
    /// `blank` idleness.
    #[inline]
    pub(crate) fn can_enter_boring_skim(&self) -> bool {
        self.skim_entry_word().is_some()
    }

    /// Sync dispatcher state after a boring run starting with `first_char` and ending at
    /// `dec_offset_after`. Returns whether `first_char` started a new grapheme cluster (always
    /// `true` when `boundaries` is absent).
    #[inline]
    pub(crate) fn sync_after_boring_run(
        &mut self,
        dec_offset_after: usize,
        tail: &crate::compiled_skim::BoringTailCtx,
        first_char: char,
        scalars: u64,
        trailing_word: Option<crate::compiled_skim::BoringWord>,
    ) -> bool {
        self.offset = dec_offset_after;
        self.ctx.sync_boring_run(dec_offset_after, tail);
        self.blank.mark_not_blank();
        self.enabled_stateful &= !rule_bit(RuleId::BLANK);
        self.active_state_mask &= !rule_bit(RuleId::BLANK);
        let first_starts = if let Some(boundaries) = &mut self.boundaries {
            let fs = boundaries.starts_cluster(first_char);
            if scalars > 1 {
                let _ = boundaries.starts_cluster(tail.last_char);
            }
            fs
        } else {
            true
        };
        if let Some(word) = trailing_word {
            if (self.enabled_stateful & rule_bit(RuleId::MIXED_SCRIPT_WORDS)) != 0 {
                self.mixed_script.seed_boring_word(word);
                self.active_state_mask |= rule_bit(RuleId::MIXED_SCRIPT_WORDS);
            }
        } else {
            self.mixed_script.clear_word();
            self.active_state_mask &= !rule_bit(RuleId::MIXED_SCRIPT_WORDS);
        }
        first_starts
    }

    #[inline]
    pub(crate) fn min_narrow_pending_start(&self) -> Option<usize> {
        let active = self.active_state_mask & REVIEW_NARROW_STATEFUL_MASK;
        if active == 0 {
            return None;
        }
        let mut min: Option<usize> = None;
        let mut note = |opt: Option<usize>| {
            if let Some(s) = opt {
                min = Some(min.map_or(s, |cur| cur.min(s)));
            }
        };
        if (active & rule_bit(RuleId::CR)) != 0 {
            note(self.cr.pending_start());
        }
        if (active & rule_bit(RuleId::TAG_PAYLOADS)) != 0 {
            note(self.tags.run_start());
        }
        if (active & rule_bit(RuleId::BLANK_SUBSTITUTES)) != 0 {
            note(self.blank_subs.pending_start());
        }
        if (active & rule_bit(RuleId::NONSTANDARD_SEPARATORS)) != 0 {
            note(self.nonstandard_seps.pending_start());
        }
        if (active & rule_bit(RuleId::SPACE_VARIANTS)) != 0 {
            note(self.space_variants.pending_start());
        }
        if (active & rule_bit(RuleId::IDEOGRAPHIC_SPACE)) != 0 {
            note(self.ideographic_space.pending_start());
        }
        if (active & rule_bit(RuleId::WORD_JOINERS)) != 0 {
            note(self.word_joiners.pending_start());
        }
        if (active & rule_bit(RuleId::PASTE_DEBRIS)) != 0 {
            note(self.paste_debris.pending_start());
        }
        if (active & rule_bit(RuleId::EMOJI)) != 0 {
            note(self.emoji.cluster_start());
        }
        if (active & rule_bit(RuleId::INVISIBLES)) != 0 {
            note(self.invisibles.pending_start());
        }
        min
    }

    #[inline]
    pub(crate) const fn has_guaranteed_excessive_marks(&self) -> bool {
        matches!(self.excessive_marks.run_state(), Some((_, true)))
    }

    #[inline]
    pub(crate) fn open_wide_starts(&self) -> OpenWideStarts {
        let active = self.active_state_mask & REVIEW_WIDE_OR_DELAYED_MASK;
        if active == 0 {
            return OpenWideStarts::default();
        }
        let mut out = OpenWideStarts {
            active_mask: active,
            ..Default::default()
        };
        let mut delayed_snap_start: Option<usize> = None;
        let mut note_delay = |opt: Option<usize>| {
            if let Some(s) = opt {
                delayed_snap_start = Some(delayed_snap_start.map_or(s, |cur| cur.min(s)));
            }
        };
        if (active & rule_bit(RuleId::OUTER_WHITESPACE)) != 0 {
            out.outer_ws = self.outer_ws.run_start();
        }
        if (active & rule_bit(RuleId::LINE_END_WHITESPACE)) != 0 {
            out.line_end_ws = self.line_end_ws.run_start();
        }
        if (active & rule_bit(RuleId::REPEATED_SPACES)) != 0 {
            out.repeated_spaces = self.repeated_spaces.run_state();
        }
        if (active & rule_bit(RuleId::DETACHED_MARKS)) != 0 {
            out.detached_marks = self.detached_marks.bad_start();
        }
        if (active & rule_bit(RuleId::EXCESSIVE_MARKS)) != 0 {
            out.excessive_marks = self.excessive_marks.run_state();
        }
        if (active & rule_bit(RuleId::NON_NFC)) != 0 {
            out.non_nfc = self.non_nfc.segment_start();
        }
        if (active & rule_bit(RuleId::MIXED_SCRIPT_WORDS)) != 0 {
            out.mixed_script_word = self.mixed_script.active_word_span();
            out.mixed_script_fork = self.mixed_script.active_fork_spans();
            out.mixed_script_has_fork = self.mixed_script.has_fork();
            note_delay(self.mixed_script.fork_b_start());
        }
        if (active & rule_bit(RuleId::TAG_PAYLOADS)) != 0 {
            let s = self.tags.run_start();
            out.tag_payload_start = s;
            note_delay(s);
        }
        if (active & rule_bit(RuleId::EMOJI)) != 0 {
            out.emoji_cluster_start = self.emoji.cluster_start();
            note_delay(self.emoji.delayed_snap_start());
        }
        if (active & rule_bit(RuleId::INVISIBLES)) != 0 {
            note_delay(self.invisibles.pending_start());
        }
        if (active & rule_bit(RuleId::PASTE_DEBRIS)) != 0 {
            note_delay(self.paste_debris.pending_start());
        }
        if (active & rule_bit(RuleId::BLANK_SUBSTITUTES)) != 0 {
            note_delay(self.blank_subs.pending_start());
        }
        if (active & rule_bit(RuleId::NONSTANDARD_SEPARATORS)) != 0 {
            note_delay(self.nonstandard_seps.pending_start());
        }
        if (active & rule_bit(RuleId::SPACE_VARIANTS)) != 0 {
            note_delay(self.space_variants.pending_start());
        }
        if (active & rule_bit(RuleId::IDEOGRAPHIC_SPACE)) != 0 {
            note_delay(self.ideographic_space.pending_start());
        }
        out.delayed_snap_start = delayed_snap_start;
        out
    }

    /// Returns `true` when every field of `open_wide_starts()` matches `cur` (updating
    /// `cur.mixed_script_word` end offset in place if it alone changed). Never mutates `cur`
    /// when returning `false`.
    #[inline]
    pub(crate) fn open_wide_starts_unchanged(&self, cur: &mut OpenWideStarts) -> bool {
        let active = self.active_state_mask & REVIEW_WIDE_OR_DELAYED_MASK;
        if active != cur.active_mask {
            return false;
        }
        if active == 0 {
            return true;
        }
        if (active & rule_bit(RuleId::OUTER_WHITESPACE)) != 0
            && self.outer_ws.run_start() != cur.outer_ws
        {
            return false;
        }
        if (active & rule_bit(RuleId::LINE_END_WHITESPACE)) != 0
            && self.line_end_ws.run_start() != cur.line_end_ws
        {
            return false;
        }
        if (active & rule_bit(RuleId::REPEATED_SPACES)) != 0
            && self.repeated_spaces.run_state() != cur.repeated_spaces
        {
            return false;
        }
        if (active & rule_bit(RuleId::DETACHED_MARKS)) != 0
            && self.detached_marks.bad_start() != cur.detached_marks
        {
            return false;
        }
        if (active & rule_bit(RuleId::EXCESSIVE_MARKS)) != 0
            && self.excessive_marks.run_state() != cur.excessive_marks
        {
            return false;
        }
        if (active & rule_bit(RuleId::NON_NFC)) != 0 && self.non_nfc.segment_start() != cur.non_nfc
        {
            return false;
        }
        let mut delayed_snap_start: Option<usize> = None;
        let mut note_delay = |opt: Option<usize>| {
            if let Some(s) = opt {
                delayed_snap_start = Some(delayed_snap_start.map_or(s, |d| d.min(s)));
            }
        };
        let mut new_word = cur.mixed_script_word;
        if (active & rule_bit(RuleId::MIXED_SCRIPT_WORDS)) != 0 {
            if self.mixed_script.has_fork() || cur.mixed_script_has_fork {
                return false;
            }
            let w = self.mixed_script.active_word_span();
            if w.map(|x| x.0) != cur.mixed_script_word.map(|x| x.0) {
                return false;
            }
            new_word = w;
            note_delay(self.mixed_script.fork_b_start());
        }
        if (active & rule_bit(RuleId::TAG_PAYLOADS)) != 0 {
            let s = self.tags.run_start();
            if s != cur.tag_payload_start {
                return false;
            }
            note_delay(s);
        }
        if (active & rule_bit(RuleId::EMOJI)) != 0 {
            if self.emoji.cluster_start() != cur.emoji_cluster_start {
                return false;
            }
            note_delay(self.emoji.delayed_snap_start());
        }
        if (active & rule_bit(RuleId::INVISIBLES)) != 0 {
            note_delay(self.invisibles.pending_start());
        }
        if (active & rule_bit(RuleId::PASTE_DEBRIS)) != 0 {
            note_delay(self.paste_debris.pending_start());
        }
        if (active & rule_bit(RuleId::BLANK_SUBSTITUTES)) != 0 {
            note_delay(self.blank_subs.pending_start());
        }
        if (active & rule_bit(RuleId::NONSTANDARD_SEPARATORS)) != 0 {
            note_delay(self.nonstandard_seps.pending_start());
        }
        if (active & rule_bit(RuleId::SPACE_VARIANTS)) != 0 {
            note_delay(self.space_variants.pending_start());
        }
        if (active & rule_bit(RuleId::IDEOGRAPHIC_SPACE)) != 0 {
            note_delay(self.ideographic_space.pending_start());
        }
        if delayed_snap_start != cur.delayed_snap_start {
            return false;
        }
        cur.mixed_script_word = new_word;
        true
    }

    pub(crate) fn finish(
        &mut self,
        acct: &mut Accounting<'_>,
        emit: &mut dyn FnMut(PolicyMatcher, Event, &mut Accounting<'_>) -> Result<(), Exhaustion>,
    ) -> Result<(), Exhaustion> {
        let end = self.offset;
        if let Some(rep) = &mut self.repertoire
            && !rep.is_idle()
        {
            let mut rep_emit =
                |ev: Event, a: &mut Accounting<'_>| emit(PolicyMatcher::Repertoire, ev, a);
            rep.finish(end, acct, &mut rep_emit)?;
            self.active_state_mask &= !REPERTOIRE_BIT;
        }
        let active = self.active_state_mask & self.enabled_stateful;
        if active == 0 {
            if (self.enabled_stateful & rule_bit(RuleId::NON_NFC)) != 0 {
                self.non_nfc.release_scratch(acct);
            }
            return Ok(());
        }
        macro_rules! finish_rule {
            ($rule:expr, $machine:ident) => {
                if (active & rule_bit($rule)) != 0 {
                    let mut rule_emit =
                        |ev: Event, a: &mut Accounting<'_>| emit(PolicyMatcher::Rule($rule), ev, a);
                    self.$machine.finish(end, acct, &mut rule_emit)?;
                }
            };
        }
        finish_rule!(RuleId::CONTROLS_EXCEPT_TAB_LF, ctrl_tab_lf_cr);
        finish_rule!(RuleId::SOURCE_CONTROLS, source_controls);
        finish_rule!(RuleId::CR, cr);
        finish_rule!(RuleId::LINE_BREAKS, line_breaks);
        finish_rule!(RuleId::LINE_END_WHITESPACE, line_end_ws);
        finish_rule!(RuleId::OUTER_WHITESPACE, outer_ws);
        finish_rule!(RuleId::REPEATED_SPACES, repeated_spaces);
        finish_rule!(RuleId::BLANK, blank);
        finish_rule!(RuleId::TAG_PAYLOADS, tags);
        finish_rule!(RuleId::DETACHED_MARKS, detached_marks);
        finish_rule!(RuleId::EXCESSIVE_MARKS, excessive_marks);
        finish_rule!(RuleId::BLANK_SUBSTITUTES, blank_subs);
        finish_rule!(RuleId::NONSTANDARD_SEPARATORS, nonstandard_seps);
        finish_rule!(RuleId::SPACE_VARIANTS, space_variants);
        finish_rule!(RuleId::IDEOGRAPHIC_SPACE, ideographic_space);
        finish_rule!(RuleId::APOSTROPHE_VARIANTS, apostrophes);
        finish_rule!(RuleId::WORD_JOINERS, word_joiners);
        finish_rule!(RuleId::PASTE_DEBRIS, paste_debris);
        finish_rule!(RuleId::EMOJI, emoji);
        finish_rule!(RuleId::INVISIBLES, invisibles);
        finish_rule!(RuleId::MIXED_SCRIPT_WORDS, mixed_script);
        finish_rule!(RuleId::NON_NFC, non_nfc);
        if (self.enabled_stateful & rule_bit(RuleId::NON_NFC)) != 0 {
            self.non_nfc.release_scratch(acct);
        }
        self.active_state_mask = 0;
        Ok(())
    }
}

#[cfg(all(test, feature = "edition-u18"))]
#[allow(clippy::unwrap_used)]
mod tests {
    use bounded_unicode::MajorCategory;

    use super::*;
    use crate::{Class, range_value};

    /// Verify that every scalar any Step 3 rule can match standalone (or in trigger position)
    /// sets either its stateless hit bit or its stateful trigger bit.
    #[test]
    fn step3_trigger_tables_are_conservative_over_all_scalars() {
        let edition = Edition::U18;
        let tables = edition.tables();
        let unicode = edition.unicode();
        let all_step3 = FUSED_RULES_MASK;
        let all_stateless = STATELESS_RULES_MASK;
        let all_stateful = STEP3_STATEFUL_MASK;

        for ch in '\0'..=char::MAX {
            let facts = ScalarFacts::of(edition, ch);
            let classes = facts.classes;
            if classes.is_empty() {
                assert!(
                    !matches!(
                        ch,
                        '\u{FEFF}' | '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}'
                    ),
                    "special scalar U+{:04X} has empty classes",
                    u32::from(ch)
                );
            }
            if unicode.letter_scripts(ch).is_some() {
                assert_eq!(
                    unicode.major_category(ch),
                    MajorCategory::Letter,
                    "non-letter U+{:04X} has letter_scripts",
                    u32::from(ch)
                );
            }
            let hits = stateless_hits(edition, ch, facts, all_stateless);
            let trig = stateful_trigger_mask(edition, ch, facts, all_stateful);
            let covered = hits | trig;

            // Char-only stateless fast path must agree with `stateless_hits` on char-only rules.
            let char_only_mask = all_stateless & !NEEDS_FACTS_FOR_TRIGGER_MASK;
            assert_eq!(
                char_only_stateless_hits(edition, ch, char_only_mask),
                hits & char_only_mask,
                "char-only stateless mismatch at U+{:04X}",
                u32::from(ch)
            );

            // Stateless checks
            if classes.contains(Class::BidiControl) && !super::super::context::is_direction_mark(ch)
            {
                assert_ne!(
                    covered & DIRECTION_CONTROLS_MASK,
                    0,
                    "no direction-control rule for U+{:04X}",
                    u32::from(ch)
                );
            }
            if super::super::context::is_direction_mark(ch) {
                assert_ne!(
                    covered & rule_bit(RuleId::DIRECTION_MARKS),
                    0,
                    "direction-marks missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if classes.contains(Class::Control) {
                assert_ne!(covered & rule_bit(RuleId::CONTROLS), 0);
                if ch != '\n' {
                    assert_ne!(covered & rule_bit(RuleId::CONTROLS_EXCEPT_LF), 0);
                    if ch != '\t' {
                        assert_ne!(covered & rule_bit(RuleId::CONTROLS_EXCEPT_TAB_LF), 0);
                        assert_ne!(covered & rule_bit(RuleId::SOURCE_CONTROLS), 0);
                    }
                }
            }
            if range_value(tables.styled_compatibility, ch).is_some() {
                assert_ne!(
                    covered & rule_bit(RuleId::STYLED_ALPHANUMERICS),
                    0,
                    "styled-alphanumerics missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if !matches!(ch, '\u{3000}' | '\u{FFA0}') && range_value(tables.width_forms, ch) {
                assert_ne!(
                    covered & rule_bit(RuleId::WIDTH_FORMS),
                    0,
                    "width-forms missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if classes.contains(Class::PrivateUse) {
                assert_ne!(covered & rule_bit(RuleId::PRIVATE_USE), 0);
            }
            if classes.contains(Class::Unassigned) || classes.contains(Class::Noncharacter) {
                assert_ne!(covered & rule_bit(RuleId::UNASSIGNED), 0);
            }
            if ch == '\u{FFFC}' {
                assert_ne!(covered & rule_bit(RuleId::OBJECT_REPLACEMENTS), 0);
            }
            if ch == '\u{FFFD}' {
                assert_ne!(covered & rule_bit(RuleId::REPLACEMENT_CHARACTERS), 0);
            }
            if ch == '\u{00AD}' {
                assert_ne!(covered & rule_bit(RuleId::SOFT_HYPHENS), 0);
            }
            if matches!(ch, '\u{2010}' | '\u{2011}') {
                assert_ne!(covered & rule_bit(RuleId::HYPHEN_VARIANTS), 0);
            }
            if tables
                .latin_ligatures
                .iter()
                .any(|&(lig, _)| lig == u32::from(ch))
            {
                assert_ne!(covered & rule_bit(RuleId::LATIN_LIGATURES), 0);
            }

            // Stateful checks
            if ch == '\r' {
                assert_ne!(covered & rule_bit(RuleId::CR), 0);
            }
            if super::super::context::is_line_break(ch) {
                assert_ne!(covered & rule_bit(RuleId::LINE_BREAKS), 0);
            }
            if super::super::context::is_line_end_space(edition, ch) {
                assert_ne!(covered & rule_bit(RuleId::LINE_END_WHITESPACE), 0);
            }
            if super::super::context::is_outer_whitespace(edition, ch) {
                assert_ne!(covered & rule_bit(RuleId::OUTER_WHITESPACE), 0);
            }
            if super::super::context::is_horizontal_whitespace(edition, ch) {
                assert_ne!(covered & rule_bit(RuleId::REPEATED_SPACES), 0);
            }
            if classes.contains(Class::TagPayload) {
                assert_ne!(covered & rule_bit(RuleId::TAG_PAYLOADS), 0);
            }
            let extender = unicode.is_grapheme_extender(ch);
            if (extender || unicode.is_mark(ch))
                && !(ch == '\u{200D}' || (extender && classes.contains(Class::Format)))
            {
                assert_ne!(
                    covered & rule_bit(RuleId::DETACHED_MARKS),
                    0,
                    "detached-marks missing U+{:04X}",
                    u32::from(ch)
                );
            }
            // Hangul syllables decompose solely into Jamo letters (never combining marks).
            if unicode.scalar_props(ch).nfd_mark_count() > 0 {
                assert_ne!(
                    covered & rule_bit(RuleId::EXCESSIVE_MARKS),
                    0,
                    "excessive-marks missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if matches!(ch, '\u{2800}' | '\u{1D159}' | '\u{13441}' | '\u{13442}') {
                assert_ne!(
                    covered & rule_bit(RuleId::BLANK_SUBSTITUTES),
                    0,
                    "blank-substitutes missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if matches!(ch, '\u{2028}' | '\u{2029}' | '\u{1680}') {
                assert_ne!(
                    covered & rule_bit(RuleId::NONSTANDARD_SEPARATORS),
                    0,
                    "nonstandard-separators missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if matches!(
                ch,
                '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}'
            ) {
                assert_ne!(
                    covered & rule_bit(RuleId::SPACE_VARIANTS),
                    0,
                    "space-variants missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if ch == '\u{3000}' {
                assert_ne!(
                    covered & rule_bit(RuleId::IDEOGRAPHIC_SPACE),
                    0,
                    "ideographic-space missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if matches!(ch, '\u{00B4}' | '\u{1FFD}') {
                assert_ne!(
                    covered & rule_bit(RuleId::APOSTROPHE_VARIANTS),
                    0,
                    "apostrophe-variants missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if ch == '\u{2060}' {
                assert_ne!(
                    covered & rule_bit(RuleId::WORD_JOINERS),
                    0,
                    "word-joiners missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if matches!(
                ch,
                '\u{FEFF}'
                    | '\u{200B}'
                    | '\u{200C}'
                    | '\u{2060}'
                    | '\u{00AD}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{061C}'
            ) {
                assert_ne!(
                    covered & rule_bit(RuleId::PASTE_DEBRIS),
                    0,
                    "paste-debris missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if unicode.is_emoji_starter(ch) {
                assert_ne!(
                    covered & rule_bit(RuleId::EMOJI),
                    0,
                    "emoji missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if classes.contains(Class::Format) || classes.contains(Class::DefaultIgnorable) {
                assert_ne!(
                    covered & rule_bit(RuleId::INVISIBLES),
                    0,
                    "invisibles missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if unicode.major_category(ch) == bounded_unicode::MajorCategory::Letter
                || unicode.is_mark(ch)
            {
                assert_ne!(
                    covered & rule_bit(RuleId::MIXED_SCRIPT_WORDS),
                    0,
                    "mixed-script-words missing U+{:04X}",
                    u32::from(ch)
                );
            }
            if unicode.combining_class(ch) != 0 || !unicode.is_nfc_quick_check_yes(ch) {
                assert_ne!(
                    covered & rule_bit(RuleId::NON_NFC),
                    0,
                    "non-nfc missing U+{:04X}",
                    u32::from(ch)
                );
            }
            assert_eq!(covered & !all_step3, 0);
        }
        assert_eq!(all_step3, super::super::core::ALL_RULES_MASK);
    }
}
