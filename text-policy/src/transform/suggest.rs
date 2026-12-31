//! What a refusal suggests doing, decided once for every client. Experimental tier.
//!
//! [`suggest_cleaning`] reads a refusal and the text it refused and proposes a recipe of
//! transforms, a different byte-order-mark reading, a repair the policy can make itself, or the
//! cases a person must judge. It checks
//! each operation against every occurrence in the text, not only the violations the refusal
//! kept, and tries the proposal with [`clean`] under the policy, so a client can say what the
//! proposal would leave. A suggestion grants nothing: only admission of the cleaned text gives
//! accepted output.
//!
//! [Cleaning guide](../../docs/cleaning.md#suggested-cleaning)

use std::ops::Range;

use super::{Operation, Recipe, Selector, TransformError, clean, run};
use crate::{
    Action, Admission, BomMode, Input, Location, MatchKind, OperationError, Options, PackId,
    Policy, Reason, Refused, RuleId, Subject,
};

/// The most trials one suggestion makes. A refusal keeps only its first violations, so each
/// trial after the first adds what the previous one still refused.
pub const MAX_TRIALS: usize = 4;

/// What a refusal suggests: a recipe, a byte-order-mark reading, cases for a person to judge,
/// what the recipe may lose, and what trying it gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    recipe: Option<Recipe>,
    added: usize,
    ingress: Option<BomMode>,
    repairs: Vec<RuleId>,
    manual: Vec<Manual>,
    code_page_choices: Vec<CodePageChoice>,
    in_line: Vec<InLine>,
    spelled: Vec<char>,
    trial: Trial,
}

/// A case a person must judge, which no operation decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Manual {
    /// A refused direction mark controls reading order, so removing it can change what readers
    /// see: check how the text reads without it. `action` is the policy change to choose on
    /// purpose: [`Action::Repair`] for `direction-marks` where the policy repairs other rules,
    /// [`Action::Permit`] where it repairs nothing, as for reviewed localization data under
    /// `source`.
    DirectionMarks { action: Action },
    /// A byte-order mark stands directly before `#!`, where it stops the script from running:
    /// save the file without it. Reading it as the encoding signature would pass a script that
    /// cannot run, so the suggestion never proposes that.
    SignatureBeforeShebang,
    /// A byte-order mark stands inside the text, where it can keep a line from breaking, as an
    /// old spelling of U+2060 WORD JOINER, or be the signature of a file joined onto another:
    /// use U+2060 for an intended no-break place, or remove it if it is a signature. No operation
    /// decides which; the recipe leaves it, and the scalar selector U+FEFF removes it on request.
    ByteOrderMarkInText,
    /// A joiner or zero-width space stands in a spelling that real text uses but no source
    /// documents, such as a non-joiner after a Malayalam chillu: check the word with
    /// someone who writes the language. The recipe leaves it; a scalar selector removes it on
    /// request.
    UnresolvedSpelling,
    /// The policy refuses `scalar` at the places the refusal names but accepts it elsewhere in
    /// the text, as `source-controls` accepts a form feed alone on its line, a page break. A
    /// selector takes every occurrence, so the recipe leaves it: change it by hand at the refused
    /// places. A suggestion never changes a character the policy accepts.
    AcceptedElsewhere { scalar: char },
    /// One or more C1 control characters (`U+0080..=U+009F`) are usually characters from another
    /// code page, such as Windows-1252 or code page 850, read as Latin-1. Which code page applies
    /// is a fact about the source, so the suggestion never repairs them automatically and offers
    /// per-code-page replacement mappings in [`Suggestion::code_page_choices`] instead.
    C1CodePage,
}

/// A manual set of `--replace` mappings for C1 control characters under one source code page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodePageChoice {
    code_page: &'static str,
    label: &'static str,
    mappings: Vec<(char, char)>,
    unmapped: Vec<char>,
}

impl CodePageChoice {
    /// Machine identifier, such as `windows-1252` or `cp850`.
    pub const fn code_page(&self) -> &'static str {
        self.code_page
    }

    /// Human-readable name, such as `Windows-1252` or `code page 850`.
    pub const fn label(&self) -> &'static str {
        self.label
    }

    /// `(from, to)` pairs for C1 scalars that this code page maps to a character, in scalar order.
    pub fn mappings(&self) -> &[(char, char)] {
        &self.mappings
    }

    /// C1 scalars that are unassigned in this code page, in scalar order.
    pub fn unmapped(&self) -> &[char] {
        &self.unmapped
    }
}

/// A control character that stands inside a line, touching a character other than a space,
/// which the recipe therefore replaces with a space everywhere: it may have stood for a
/// character, such as U+0003 END OF TEXT for a `]` in text copied from a PDF.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InLine {
    scalar: char,
    first: Range<usize>,
    count: usize,
}

impl InLine {
    pub const fn scalar(&self) -> char {
        self.scalar
    }

    /// Where it first stands inside a line: UTF-8 bytes of the text the added operations run
    /// over, the decoded input or `prior`'s proposed text.
    pub fn first(&self) -> Range<usize> {
        self.first.clone()
    }

    /// How many times it stands inside a line in that whole text.
    pub const fn count(&self) -> usize {
        self.count
    }

    /// The character it often stands for, where one is known: `]` for U+0003 END OF TEXT in
    /// text copied from a PDF.
    pub const fn example(&self) -> Option<char> {
        match self.scalar {
            '\u{0003}' => Some(']'),
            _ => None,
        }
    }
}

/// What trying the proposal gave.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Trial {
    /// Nothing was proposed to try.
    Nothing,
    /// The policy accepts the cleaned text.
    Accepted,
    /// The policy still refuses the cleaned text; the refusal's locations are in it. Its first
    /// violations name what no operation fixes, such as a word in another writing system.
    Refused(Box<Refused>),
    /// The proposal could not be tried within the caps, so it may not fix everything.
    NotTried(OperationError),
    /// Whether an operation is safe on every occurrence could not be established within the
    /// caps, so no recipe is proposed.
    Unchecked(OperationError),
}

impl Trial {
    /// `nothing`, `accepted`, `refused`, `not-tried` or `unchecked`, as records name what the
    /// trial gave.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Accepted => "accepted",
            Self::Refused(_) => "refused",
            Self::NotTried(_) => "not-tried",
            Self::Unchecked(_) => "unchecked",
        }
    }
}

impl Manual {
    /// The case's name in records, such as `direction-marks` or `accepted-elsewhere`.
    pub const fn id(&self) -> &'static str {
        match self {
            Self::DirectionMarks { .. } => "direction-marks",
            Self::SignatureBeforeShebang => "signature-before-shebang",
            Self::ByteOrderMarkInText => "byte-order-mark-in-text",
            Self::UnresolvedSpelling => "unresolved-spelling",
            Self::AcceptedElsewhere { .. } => "accepted-elsewhere",
            Self::C1CodePage => "c1-code-page",
        }
    }
}

impl Suggestion {
    /// The recipe to run: `prior`'s operations, then the ones this adds. `None` when it adds
    /// none.
    pub const fn recipe(&self) -> Option<&Recipe> {
        self.recipe.as_ref()
    }

    /// The operations this adds to `prior`'s, in the order the recipe runs them.
    pub fn added(&self) -> &[Operation] {
        self.recipe.as_ref().map_or(&[], |recipe| {
            let all = recipe.operations();
            all.get(all.len() - self.added..).unwrap_or_default()
        })
    }

    /// The byte-order-mark reading to use instead of the policy's: a refused U+FEFF at the very
    /// start, not before `#!`, is the file's encoding signature.
    pub const fn ingress(&self) -> Option<BomMode> {
        self.ingress
    }

    /// The rules the cleaning repairs that the policy refuses: `apostrophe-variants` when the
    /// policy refuses U+00B4 ACUTE ACCENT and some U+00B4 in the text stands between two letters,
    /// where it was typed for an apostrophe. Run the cleaning under the policy with these rules
    /// set to [`Action::Repair`], as the trial did.
    pub fn repairs(&self) -> &[RuleId] {
        &self.repairs
    }

    /// The cases a person must judge.
    pub fn manual(&self) -> &[Manual] {
        &self.manual
    }

    /// Manual replacement choices per source code page for refused C1 control characters.
    pub fn code_page_choices(&self) -> &[CodePageChoice] {
        &self.code_page_choices
    }

    /// Each control the recipe replaces with a space because it stands inside a line, in the
    /// order of its first such place.
    pub fn in_line(&self) -> &[InLine] {
        &self.in_line
    }

    /// Each ligature the policy refuses, which the recipe spells as letters, in scalar order.
    pub fn spelled(&self) -> &[char] {
        &self.spelled
    }

    pub const fn trial(&self) -> &Trial {
        &self.trial
    }

    /// Whether the suggestion says anything: a recipe, a byte-order-mark reading, a repair or a
    /// case to judge.
    pub fn is_empty(&self) -> bool {
        self.recipe.is_none()
            && self.ingress.is_none()
            && self.repairs.is_empty()
            && self.manual.is_empty()
    }
}

/// The Latin ligatures NFKC spells as letters, with their letters. Compatibility decompositions
/// never change, under Unicode's stability policy.
const LIGATURES: [(char, &str); 7] = [
    ('\u{FB00}', "ff"),
    ('\u{FB01}', "fi"),
    ('\u{FB02}', "fl"),
    ('\u{FB03}', "ffi"),
    ('\u{FB04}', "ffl"),
    ('\u{FB05}', "st"),
    ('\u{FB06}', "st"),
];

/// What the refusals read so far ask for.
#[derive(Default)]
struct Wanted {
    /// Scalars to delete or replace; [`Self::operations`] decides which, from the whole text.
    controls: Vec<char>,
    c1_controls: Vec<char>,
    removed: Vec<char>,
    separators: Vec<(char, &'static str)>,
    named: Vec<&'static str>,
    ligatures: Vec<char>,
    breaks: bool,
    collapse: bool,
    fold: bool,
    nfkc: bool,
    /// A refused U+00B4 ACUTE ACCENT, or U+1FFD, which NFC makes U+00B4, under a policy that
    /// does not repair `apostrophe-variants`.
    apostrophes: bool,
    signature: bool,
    shebang: bool,
    marks: bool,
    inner_signature: bool,
    unresolved: bool,
    /// The policy's repertoire with no rules, built when a refusal first asks what it admits.
    repertoire_only: Option<Policy>,
    /// Scalars the policy accepts somewhere in the text, which no selector may take, and the
    /// scalars checked for that so far.
    by_hand: Vec<char>,
    checked: Vec<char>,
}

impl Wanted {
    /// Add what `refused` names. `text` is the text it refused, where a U+FEFF at offset 0 is
    /// read for a file's signature only when `encoded` is set: the input was encoded bytes, which
    /// a signature marks, and this is the first refusal read, since a later trial's text has none.
    /// In a string, such as copied text, it is an invisible character like any other.
    fn read(&mut self, refused: &Refused, text: &str, encoded: bool, policy: &Policy) {
        let has_arabic_pack = policy
            .repertoire()
            .pack_set()
            .is_some_and(|p| p.contains(PackId::ARABIC_SCRIPT));
        for violation in refused.violations() {
            let scalar = violation.reason().kind().and_then(MatchKind::scalar);
            // A refused ligature, by a rule or the repertoire, is spelled as letters.
            if let Some(c) = scalar
                && LIGATURES.iter().any(|&(ligature, _)| ligature == c)
            {
                push(&mut self.ligatures, c);
                continue;
            }
            // An accent the policy refuses, by a rule or the repertoire, may stand between two
            // letters for an apostrophe, which `apostrophe-variants` repairs.
            if let Some(c) = scalar
                && crate::matchers::apostrophe_variants_trigger(c)
                && policy.action(RuleId::APOSTROPHE_VARIANTS) != Action::Repair
            {
                self.apostrophes = true;
                continue;
            }
            // A vertical, small, fullwidth or halfwidth form the repertoire refuses folds to an
            // ordinary form the repertoire admits.
            if let Reason::OutsideRepertoire {
                kind: MatchKind::OutsideRepertoire { scalar },
            } = violation.reason()
                && super::compat::available(policy.edition())
                && let Some(folded) = super::compat::width(*scalar)
                && self.repertoire_admits(policy, folded)
            {
                self.fold = true;
                continue;
            }
            // Under arabic-script, an Arabic Presentation Form is refused as a compatibility
            // duplicate; suggest NFKC so it folds to its base letters.
            if has_arabic_pack
                && let Reason::OutsideRepertoire {
                    kind: MatchKind::OutsideRepertoire { scalar },
                } = violation.reason()
                && matches!(*scalar, '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}')
                && super::has_compatibility_decomposition(policy.edition(), *scalar)
            {
                self.nfkc = true;
                continue;
            }
            let Reason::Rule { id, kind } = violation.reason() else {
                continue;
            };
            let at_start = matches!(
                violation.location(),
                Location::Exact(ref span) | Location::Covering(ref span) if span.start == 0
            );
            if encoded && scalar == Some('\u{FEFF}') && at_start && text.starts_with('\u{FEFF}') {
                if text.starts_with("\u{FEFF}#!") {
                    self.shebang = true;
                } else {
                    self.signature = true;
                }
                continue;
            }
            // Anywhere but at the start a U+FEFF is a person's call; the invisibles selector
            // leaves it.
            if scalar == Some('\u{FEFF}') && !at_start {
                self.inner_signature = true;
                continue;
            }
            if kind.is_unresolved_spelling() {
                self.unresolved = true;
                continue;
            }
            match *id {
                RuleId::CONTROLS
                | RuleId::CONTROLS_EXCEPT_LF
                | RuleId::CONTROLS_EXCEPT_TAB_LF
                | RuleId::SOURCE_CONTROLS => match scalar {
                    // C1 controls are usually mojibake from another code page read as Latin-1:
                    // never delete them or map U+0085 to LF automatically.
                    Some(c) if crate::c1::is_c1(c) => push(&mut self.c1_controls, c),
                    // TAB and BEL separate columns and table cells: deleting them joins words.
                    Some(c @ ('\t' | '\u{0007}')) => push(&mut self.separators, (c, " ")),
                    // Word writes a manual line break as VT.
                    Some(c @ '\u{000B}') => push(&mut self.separators, (c, "\n")),
                    Some('\r' | '\n') | None => {}
                    Some(c) => push(&mut self.controls, c),
                },
                RuleId::OBJECT_REPLACEMENTS
                | RuleId::BLANK_SUBSTITUTES
                | RuleId::WORD_JOINERS
                | RuleId::SOFT_HYPHENS => {
                    if let Some(c) = scalar {
                        push(&mut self.removed, c);
                    }
                }
                RuleId::BIDI_CONTROLS => push(&mut self.named, "direction-controls"),
                RuleId::DIRECTION_MARKS => self.marks = true,
                RuleId::TAG_PAYLOADS => push(&mut self.named, "invalid-tags"),
                RuleId::INVISIBLES if matches!(kind, MatchKind::TagPayload) => {
                    push(&mut self.named, "invalid-tags");
                }
                // A direction control is invisible too; the direction-control selector removes it.
                RuleId::INVISIBLES
                    if scalar.is_some_and(
                        |c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'),
                    ) =>
                {
                    push(&mut self.named, "direction-controls");
                }
                RuleId::INVISIBLES => push(&mut self.named, "unexpected-invisibles"),
                RuleId::NONSTANDARD_SEPARATORS => match scalar {
                    Some(c @ ('\u{2028}' | '\u{2029}' | '\u{0085}')) => {
                        push(&mut self.separators, (c, "\n"));
                    }
                    Some(c) => push(&mut self.separators, (c, " ")),
                    None => {}
                },
                // An ideographic space outside East Asian text stands for an ordinary space.
                RuleId::IDEOGRAPHIC_SPACE => {
                    if let Some(c) = scalar {
                        push(&mut self.separators, (c, " "));
                    }
                }
                RuleId::LINE_BREAKS => self.breaks = true,
                RuleId::REPEATED_SPACES => self.collapse = true,
                RuleId::WIDTH_FORMS => self.fold = true,
                RuleId::STYLED_ALPHANUMERICS => self.nfkc = true,
                _ => {}
            }
        }
    }

    /// The operations, in recipe order, and the scalars they replace with a space because one
    /// of their occurrences in `text`, the whole text they run over, stands inside a line.
    fn operations(&self, text: &str) -> Option<(Vec<Operation>, Vec<char>)> {
        let mut separators = self.separators.clone();
        separators.retain(|(c, _)| !self.by_hand.contains(c));
        let mut removed = self.removed.clone();
        removed.retain(|c| !self.by_hand.contains(c));
        let mut in_line = Vec::new();
        // A selector takes every occurrence of its scalars, so a control that stands inside a
        // line anywhere is replaced with a space everywhere, never deleted.
        for &c in self.controls.iter().filter(|c| !self.by_hand.contains(c)) {
            if occurrences_inside_a_line(text, &[c]).next().is_some() {
                push(&mut separators, (c, " "));
                in_line.push(c);
            } else {
                push(&mut removed, c);
            }
        }
        removed.retain(|c| !separators.iter().any(|(replaced, _)| replaced == c));
        bounded_unicode::sort::sort_unstable(&mut removed);
        let mut operations = Vec::new();
        if !removed.is_empty() {
            operations.push(Operation::Remove(Selector::scalars(removed)?));
        }
        // Each named selector once, in the order of the selector list.
        for name in Selector::names().filter(|name| self.named.contains(name)) {
            operations.push(Operation::Remove(Selector::from_name(name)?));
        }
        bounded_unicode::sort::sort_unstable(&mut separators);
        for (c, with) in separators {
            operations.push(Operation::Replace(Selector::scalars([c])?, with.to_owned()));
        }
        // A CR the policy would repair into a line feed is replaced too, or the CR LF of a line
        // ending would leave a line break behind.
        let breaks = if text.contains('\r') {
            &['\r', '\n'][..]
        } else {
            &['\n'][..]
        };
        if self.breaks {
            operations.push(Operation::Replace(
                Selector::scalars(breaks.iter().copied())?,
                " ".to_owned(),
            ));
        }
        // NFKC spells ligatures itself.
        if !self.nfkc {
            let mut ligatures = self.ligatures.clone();
            bounded_unicode::sort::sort_unstable(&mut ligatures);
            for c in ligatures {
                let letters = LIGATURES.iter().find(|&&(l, _)| l == c).map(|&(_, s)| s)?;
                operations.push(Operation::Replace(
                    Selector::scalars([c])?,
                    letters.to_owned(),
                ));
            }
        }
        for (wanted, operation) in [
            (self.fold, Operation::FoldWidth),
            (self.nfkc, Operation::Nfkc),
            (self.collapse || self.breaks, Operation::CollapseSpaces),
        ] {
            if wanted {
                operations.push(operation);
            }
        }
        Some((operations, in_line))
    }
}

impl Wanted {
    /// Whether `policy`'s repertoire admits `scalar` alone.
    fn repertoire_admits(&mut self, policy: &Policy, scalar: char) -> bool {
        if self.repertoire_only.is_none() {
            self.repertoire_only = crate::PolicyBuilder::new(policy.edition())
                .repertoire(policy.repertoire().clone())
                .build()
                .ok();
        }
        let mut buffer = [0; 4];
        self.repertoire_only.as_ref().is_some_and(|only| {
            matches!(
                only.admit(
                    &*scalar.encode_utf8(&mut buffer),
                    &Options::for_max_input(4)
                ),
                Ok(Admission::Pass(_))
            )
        })
    }

    /// The scalars a scalar selector would take, in the order they were asked for.
    fn scalars(&self) -> Vec<char> {
        let mut scalars = self.controls.clone();
        scalars.extend(self.removed.iter().copied());
        scalars.extend(self.separators.iter().map(|&(c, _)| c));
        scalars
    }

    /// Set aside each scalar not checked yet that the policy accepts somewhere in `text`, which
    /// `refused` refused under `policy`: a selector takes every occurrence, and a suggestion
    /// never changes a character the policy accepts.
    fn check_scalars(
        &mut self,
        policy: &Policy,
        text: &str,
        refused: &Refused,
        options: &Options,
    ) -> Result<(), OperationError> {
        for c in self.scalars() {
            if self.checked.contains(&c) {
                continue;
            }
            self.checked.push(c);
            if accepted_somewhere(policy, text, refused, c, options)? {
                push(&mut self.by_hand, c);
            }
        }
        Ok(())
    }
}

/// Whether `policy`, which refused `text` as `refused`, accepts some occurrence of `c` in it.
/// A rule that refuses every occurrence of `c` loses one match per occurrence when every `c` is
/// deleted; a rule that refuses `c` only in some places, as `source-controls` refuses a form
/// feed that is not alone on its line, loses fewer. `c` is refused everywhere when one of the
/// rules that matched it loses as many matches as `c` has occurrences. The counts are exact,
/// whatever number of violations the refusal kept.
fn accepted_somewhere(
    policy: &Policy,
    text: &str,
    refused: &Refused,
    c: char,
    options: &Options,
) -> Result<bool, OperationError> {
    let occurrences =
        u64::try_from(text.chars().filter(|&found| found == c).count()).unwrap_or(u64::MAX);
    let mut rules: Vec<RuleId> = Vec::new();
    for violation in refused.violations() {
        if let Reason::Rule { id, kind } = violation.reason()
            && kind.scalar() == Some(c)
        {
            push(&mut rules, *id);
        }
    }
    if rules.is_empty() || occurrences == 0 {
        return Ok(false);
    }
    let count = |refused: Option<&Refused>, rule: RuleId| {
        refused.map_or(0, |refused| {
            refused
                .counts()
                .find(|(subject, _)| *subject == Subject::Rule(rule))
                .map_or(0, |(_, count)| count)
        })
    };
    let Some(selector) = Selector::scalars([c]) else {
        return Ok(false);
    };
    let recipe = Recipe::new(policy.edition(), vec![Operation::Remove(selector)])
        .map_err(|_| OperationError::AllocationFailed)?;
    let without = match clean(&recipe, policy, Input::str(text), options) {
        Ok(without) => without,
        Err(TransformError::Operation(error)) => return Err(error),
        Err(_) => return Ok(false),
    };
    let after = match without.admission() {
        Admission::Pass(_) => None,
        Admission::Refuse(still) => Some(still),
    };
    Ok(rules
        .iter()
        .all(|&rule| count(Some(refused), rule).saturating_sub(count(after, rule)) < occurrences))
}

/// Whether `apostrophe-variants` matches in `text`: some U+00B4 or U+1FFD stands between two
/// letters.
fn has_apostrophe(edition: crate::Edition, text: &str) -> bool {
    let mut before = None;
    let mut pending = false;
    for c in text.chars() {
        if pending && crate::matchers::is_letter(edition, c) {
            return true;
        }
        pending = crate::matchers::apostrophe_variants_trigger(c)
            && crate::matchers::opens_apostrophe(edition, before);
        if !edition.unicode().is_mark(c) {
            before = Some(c);
        }
    }
    false
}

fn push<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Each occurrence of `scalars` in `text` that stands inside a line and touches a character
/// other than a space, with any controls beside it: there it often stood for a character, so
/// deleting it can glue words or lose one. The rule is `Change::may_stand_for_character`'s.
fn occurrences_inside_a_line<'t>(
    text: &'t str,
    scalars: &'t [char],
) -> impl Iterator<Item = (char, Range<usize>)> + 't {
    // General_Category Cc, which Unicode's stability policy fixes.
    let control = |c: char| matches!(c, '\0'..='\u{1F}' | '\u{7F}'..='\u{9F}');
    let line_break = |c: char| matches!(c, '\n' | '\r');
    let run = move |c: char| control(c) && !line_break(c);
    text.char_indices()
        .filter(|(_, c)| scalars.contains(c))
        .filter_map(move |(at, c)| {
            let end = at + c.len_utf8();
            let before = text.get(..at)?.chars().rev().find(|&b| !run(b));
            let after = text.get(end..)?.chars().find(|&a| !run(a));
            let inside = |c: Option<char>| c.is_some_and(|c| !line_break(c));
            let visible = |c: Option<char>| c.is_some_and(|c| c != ' ' && !control(c));
            (inside(before) && inside(after) && (visible(before) || visible(after)))
                .then_some((c, at..end))
        })
}

/// What `refused`, the policy's refusal of `input`, suggests doing, tried within `options`.
///
/// After a cleaning the policy refused, pass its recipe as `prior` and the refusal of its
/// proposed text: the suggestion keeps `prior`'s operations first and adds its own, and proposes
/// nothing when it would add nothing.
///
/// Each operation is checked against every occurrence in the text it runs over, not only the
/// violations `refused` kept: a control is replaced with a space everywhere when any occurrence
/// stands inside a line. The proposal is tried under the policy, with the suggested
/// byte-order-mark reading, and while the policy still refuses something an operation fixes,
/// that operation is added and the proposal tried again, at most [`MAX_TRIALS`] times.
///
/// # Errors
///
/// [`TransformError::InvalidEncoding`] for malformed input, which no cleaning reads, and as
/// [`clean`] for `prior`. A cap that stops the call is not an error: the suggestion says the
/// proposal was [`Trial::Unchecked`] or [`Trial::NotTried`].
pub fn suggest_cleaning<'a>(
    policy: &Policy,
    input: impl Into<Input<'a>>,
    refused: &Refused,
    prior: Option<&Recipe>,
    options: &Options,
) -> Result<Suggestion, TransformError> {
    let input = input.into();
    let edition = policy.edition();
    let start = match prior {
        Some(recipe) if recipe.edition() != edition => return Err(TransformError::EditionMismatch),
        Some(recipe) => recipe.clone(),
        None => Recipe::new(edition, Vec::new()).map_err(|_| TransformError::EditionMismatch)?,
    };
    let mut suggestion = Suggestion {
        recipe: None,
        added: 0,
        ingress: None,
        repairs: Vec::new(),
        manual: Vec::new(),
        code_page_choices: Vec::new(),
        in_line: Vec::new(),
        spelled: Vec::new(),
        trial: Trial::Nothing,
    };
    // The text the refusal located its violations in, which the added operations run over.
    let base = match run(&start, input, options, policy.bom()) {
        Ok(base) => base,
        Err(TransformError::Operation(error)) => {
            suggestion.trial = Trial::Unchecked(error);
            return Ok(suggestion);
        }
        Err(error) => return Err(error),
    };
    let text = base.as_str();
    let mut wanted = Wanted::default();
    let encoded = matches!(
        input,
        Input::Utf8Bytes(_) | Input::Utf16LeBytes(_) | Input::Utf16BeBytes(_)
    );
    wanted.read(refused, text, encoded, policy);
    if wanted.marks {
        let repairs = policy.rules().any(|(_, action)| action == Action::Repair);
        suggestion.manual.push(Manual::DirectionMarks {
            action: if repairs {
                Action::Repair
            } else {
                Action::Permit
            },
        });
    }
    if wanted.shebang {
        suggestion.manual.push(Manual::SignatureBeforeShebang);
    }
    if wanted.signature {
        suggestion.ingress = Some(BomMode::StripEncodedSignature);
    }
    if wanted.apostrophes && has_apostrophe(edition, text) {
        suggestion.repairs.push(RuleId::APOSTROPHE_VARIANTS);
    }
    let checking = if suggestion.ingress.is_some() || !suggestion.repairs.is_empty() {
        let mut builder = policy.clone().into_builder();
        if let Some(bom) = suggestion.ingress {
            builder = builder.bom(bom);
        }
        for &rule in &suggestion.repairs {
            builder = builder.action(rule, Action::Repair);
        }
        builder
            .build()
            .map_err(|_| TransformError::Operation(OperationError::AllocationFailed))?
    } else {
        policy.clone()
    };
    if let Err(error) = wanted.check_scalars(policy, text, refused, options) {
        suggestion.trial = Trial::Unchecked(error);
        return Ok(suggestion);
    }
    let mut proposed: Option<(Vec<Operation>, Vec<char>)> = None;
    for _ in 0..MAX_TRIALS {
        let Some((added, in_line)) = wanted.operations(text) else {
            break;
        };
        // Nothing new to try: the last trial stands. A policy change alone is tried once.
        if proposed.as_ref().is_some_and(|(known, _)| *known == added)
            || (added.is_empty() && suggestion.ingress.is_none() && suggestion.repairs.is_empty())
        {
            break;
        }
        let mut operations = start.operations().to_vec();
        operations.extend(added.iter().cloned());
        let Ok(recipe) = Recipe::new(edition, operations) else {
            break;
        };
        let trial = match clean(&recipe, &checking, input, options) {
            Ok(cleaned) => match cleaned.admission() {
                Admission::Pass(_) => Trial::Accepted,
                Admission::Refuse(still) => {
                    wanted.read(still, cleaned.transformed().as_str(), false, &checking);
                    Trial::Refused(Box::new(still.clone()))
                }
            },
            Err(TransformError::Operation(error)) => Trial::NotTried(error),
            Err(error) => return Err(error),
        };
        suggestion.added = added.len();
        suggestion.recipe = (!added.is_empty()).then_some(recipe);
        proposed = Some((added, in_line));
        let done = !matches!(trial, Trial::Refused(_));
        suggestion.trial = trial;
        if done {
            break;
        }
    }
    // A refusal keeps its first violations, so a byte-order mark past them shows in a trial.
    if wanted.inner_signature {
        suggestion.manual.push(Manual::ByteOrderMarkInText);
    }
    if wanted.unresolved {
        suggestion.manual.push(Manual::UnresolvedSpelling);
    }
    if !wanted.c1_controls.is_empty() {
        let mut scalars: Vec<char> = text
            .chars()
            .filter(|&c| crate::c1::is_c1(c) && !wanted.by_hand.contains(&c))
            .collect();
        bounded_unicode::sort::sort_unstable(&mut scalars);
        scalars.dedup();
        if !scalars.is_empty() {
            suggestion.manual.push(Manual::C1CodePage);
            for (code_page, label, is_w1252) in [
                ("windows-1252", "Windows-1252", true),
                ("cp850", "code page 850", false),
            ] {
                let mut mappings = Vec::new();
                let mut unmapped = Vec::new();
                for &c in &scalars {
                    if let Some(reading) = crate::c1::readings(c) {
                        let mapped = if is_w1252 {
                            reading.windows_1252()
                        } else {
                            reading.cp850()
                        };
                        match mapped {
                            Some(to) => mappings.push((c, to)),
                            None => unmapped.push(c),
                        }
                    }
                }
                suggestion.code_page_choices.push(CodePageChoice {
                    code_page,
                    label,
                    mappings,
                    unmapped,
                });
            }
        }
    }
    for &scalar in &wanted.by_hand {
        suggestion.manual.push(Manual::AcceptedElsewhere { scalar });
    }
    if let Some((added, in_line)) = &proposed {
        for (scalar, at) in occurrences_inside_a_line(text, in_line) {
            match suggestion
                .in_line
                .iter_mut()
                .find(|known| known.scalar == scalar)
            {
                Some(known) => known.count += 1,
                None => suggestion.in_line.push(InLine {
                    scalar,
                    first: at,
                    count: 1,
                }),
            }
        }
        for operation in added {
            if let Operation::Replace(Selector::Scalars(scalars), _) = operation
                && let [c] = scalars.as_slice()
                && LIGATURES.iter().any(|&(ligature, _)| ligature == *c)
            {
                suggestion.spelled.push(*c);
            }
        }
    }
    Ok(suggestion)
}
