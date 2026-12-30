//! Recipes: an edition and the operations to run, in order, and their experimental text form.
//! The form is separate from the `tp1:` policy string, which identifies admission only.

use std::fmt;
use std::str::FromStr;

use crate::Edition;

/// The prefix of a recipe's text form. Experimental: a later release may change the form.
pub const RECIPE_PREFIX: &str = "tx-experimental-1";

/// The most operations one recipe holds.
pub const MAX_OPERATIONS: usize = 64;

/// The most scalars a selector lists or a replacement holds.
pub const MAX_SCALARS: usize = 64;

/// What `remove` and `replace` act on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Selector {
    /// Every occurrence of these scalars, such as U+0009 TAB or U+2028 LINE SEPARATOR. Held in
    /// scalar order without repeats.
    Scalars(Vec<char>),
    /// Every control character (general category `Cc`), line endings included.
    Controls,
    /// Every control character except LF and CR, so CRLF, LF and CR line endings stay.
    ControlsExceptLineEndings,
    /// Every control character except TAB, LF and CR.
    ControlsExceptTabAndLineEndings,
    /// The direction formatting controls: embeddings, overrides, isolates and their terminators,
    /// U+202A..U+202E and U+2066..U+2069.
    DirectionControls,
    /// The direction marks U+200E, U+200F and U+061C, wherever they are.
    DirectionMarks,
    /// Each run of tag characters (U+E0001 and U+E0020..U+E007F) that is not a valid flag tag
    /// sequence, as one unit.
    InvalidTags,
    /// What `invisibles` matches: format and default-ignorable characters that no context
    /// justifies. Joiners in their scripts, emoji sequences and registered variation sequences
    /// are kept, and so is a U+FEFF anywhere but at the start of the text, which can be an old
    /// no-break space or the signature of a joined file, and a joiner or zero-width space in a
    /// spelling whose purpose is unresolved, such as a non-joiner after a Malayalam chillu: a
    /// person decides, and a scalar selector removes them on request. A non-joiner after a virama
    /// at the end of a word is removed: keyboards delete it, and the virama shows without it.
    UnexpectedInvisibles,
}

impl Selector {
    /// A scalar selector, sorted and without repeats; `None` when `scalars` is empty or longer
    /// than [`MAX_SCALARS`].
    pub fn scalars(scalars: impl IntoIterator<Item = char>) -> Option<Self> {
        let mut list: Vec<char> = scalars.into_iter().take(MAX_SCALARS + 1).collect();
        bounded_unicode::sort::sort_unstable(&mut list);
        list.dedup();
        (!list.is_empty() && list.len() <= MAX_SCALARS).then_some(Self::Scalars(list))
    }

    /// The selector a name stands for, such as `controls` or `invalid-tags`: every selector
    /// except a scalar list.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::NAMED
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, selector)| selector.clone())
    }

    /// The names [`Self::from_name`] reads, in order.
    pub fn names() -> impl Iterator<Item = &'static str> {
        Self::NAMED.iter().map(|(name, _)| *name)
    }

    const NAMED: [(&'static str, Self); 7] = [
        ("controls", Self::Controls),
        (
            "controls-except-line-endings",
            Self::ControlsExceptLineEndings,
        ),
        (
            "controls-except-tab-line-endings",
            Self::ControlsExceptTabAndLineEndings,
        ),
        ("direction-controls", Self::DirectionControls),
        ("direction-marks", Self::DirectionMarks),
        ("invalid-tags", Self::InvalidTags),
        ("unexpected-invisibles", Self::UnexpectedInvisibles),
    ];
}

impl fmt::Display for Selector {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Scalars(scalars) = self {
            return write_scalars(out, scalars.iter().copied());
        }
        let name = Self::NAMED
            .iter()
            .find(|(_, selector)| selector == self)
            .map_or("", |(name, _)| name);
        out.write_str(name)
    }
}

/// One step of a recipe.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// Delete what the selector matches.
    Remove(Selector),
    /// Write the replacement in place of each match. Adjacent matches each get one.
    Replace(Selector, String),
    /// Replace each run of spaces holding two or more with one U+0020 SPACE. The spaces are
    /// U+0020, the no-break and width spaces `space-variants` replaces and U+3000; a run also
    /// takes in U+00AD, U+200B, U+200C, U+2060 and U+FEFF between them, which a policy's repairs
    /// delete there, so no repair leaves two spaces behind. It runs after every other operation
    /// of its recipe, so the result does not depend on where the recipe lists it.
    CollapseSpaces,
    /// Apply only the Unicode `<wide>` and `<narrow>` decomposition mappings and the `<vertical>`
    /// and `<small>` ones of punctuation and symbols (U+FE10..=U+FE19, U+FE30..=U+FE48,
    /// U+FE50..=U+FE6B), each to one scalar, then NFC. U+3000 IDEOGRAPHIC SPACE stays, as
    /// `width-forms` lets it.
    FoldWidth,
    /// Apply NFKC: every compatibility mapping, then NFC. It folds ligatures, but also turns
    /// superscripts into plain digits, NO-BREAK SPACE into a space, `™` into `TM` and more.
    Nfkc,
    /// Replace curly quotation marks, apostrophes, selected dashes and the ellipsis with ASCII,
    /// by [`ASCII_PUNCTUATION`](super::ASCII_PUNCTUATION).
    AsciiPunctuation,
}

impl Operation {
    /// The operation's name in a recipe, such as `remove` or `fold-width`.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Remove(_) => "remove",
            Self::Replace(..) => "replace",
            Self::CollapseSpaces => "collapse-spaces",
            Self::FoldWidth => "fold-width",
            Self::Nfkc => "nfkc",
            Self::AsciiPunctuation => "ascii-punctuation",
        }
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.name())?;
        match self {
            Self::Remove(selector) => write!(out, "={selector}"),
            Self::Replace(selector, replacement) => {
                write!(out, "={selector}>")?;
                write_scalars(out, replacement.chars())
            }
            _ => Ok(()),
        }
    }
}

fn write_scalars(out: &mut fmt::Formatter<'_>, scalars: impl Iterator<Item = char>) -> fmt::Result {
    for (i, scalar) in scalars.enumerate() {
        if i > 0 {
            out.write_str("+")?;
        }
        write!(out, "U+{:04X}", u32::from(scalar))?;
    }
    Ok(())
}

/// The operations to run, in order, under one edition.
///
/// Experimental: the recipe, its operations and its text form may change in a later release.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Recipe {
    edition: Edition,
    operations: Vec<Operation>,
}

/// Why a recipe was not made or read.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecipeError {
    /// More than [`MAX_OPERATIONS`] operations.
    TooManyOperations,
    /// A scalar selector with no scalar or more than [`MAX_SCALARS`].
    BadScalars,
    /// A replacement that is empty, which `remove` spells, or longer than [`MAX_SCALARS`].
    BadReplacement,
    /// The text form names an edition this build does not install.
    UnknownEdition,
    /// The text form does not parse, at this byte offset.
    Syntax { at: usize },
}

impl fmt::Display for RecipeError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyOperations => write!(out, "more than {MAX_OPERATIONS} operations"),
            Self::BadScalars => write!(out, "a scalar list needs 1 to {MAX_SCALARS} scalars"),
            Self::BadReplacement => write!(
                out,
                "a replacement needs 1 to {MAX_SCALARS} scalars; use remove to delete"
            ),
            Self::UnknownEdition => out.write_str("edition not installed in this build"),
            Self::Syntax { at } => write!(out, "recipe does not parse at byte {at}"),
        }
    }
}

impl std::error::Error for RecipeError {}

impl Recipe {
    /// A recipe that runs `operations` in order under `edition`.
    ///
    /// # Errors
    ///
    /// [`RecipeError`] for too many operations, an empty or overlong scalar list, or an empty or
    /// overlong replacement.
    pub fn new(edition: Edition, operations: Vec<Operation>) -> Result<Self, RecipeError> {
        if operations.len() > MAX_OPERATIONS {
            return Err(RecipeError::TooManyOperations);
        }
        for operation in &operations {
            let selector = match operation {
                Operation::Remove(selector) => selector,
                Operation::Replace(selector, replacement) => {
                    let len = replacement.chars().count();
                    if len == 0 || len > MAX_SCALARS {
                        return Err(RecipeError::BadReplacement);
                    }
                    selector
                }
                _ => continue,
            };
            if let Selector::Scalars(scalars) = selector
                && (scalars.is_empty()
                    || scalars.len() > MAX_SCALARS
                    || !scalars.is_sorted_by(|a, b| a < b))
            {
                return Err(RecipeError::BadScalars);
            }
        }
        Ok(Self {
            edition,
            operations,
        })
    }

    pub const fn edition(&self) -> Edition {
        self.edition
    }

    /// The operations in the order they run.
    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }
}

/// `tx-experimental-1:EDITION:OP,OP,…`, where an operation is `remove=SELECTOR`,
/// `replace=SELECTOR>SCALARS`, `collapse-spaces`, `fold-width`, `nfkc` or `ascii-punctuation`,
/// a selector is a name such as `controls` or scalars, and scalars are `U+XXXX` joined by `+`.
impl fmt::Display for Recipe {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{RECIPE_PREFIX}:{}:", self.edition.id())?;
        for (i, operation) in self.operations.iter().enumerate() {
            if i > 0 {
                out.write_str(",")?;
            }
            write!(out, "{operation}")?;
        }
        Ok(())
    }
}

impl FromStr for Recipe {
    type Err = RecipeError;

    /// Read the text form [`Display`](fmt::Display) writes. Only that exact spelling parses.
    fn from_str(text: &str) -> Result<Self, RecipeError> {
        let syntax = |at: usize| RecipeError::Syntax { at };
        let rest = text
            .strip_prefix(RECIPE_PREFIX)
            .and_then(|rest| rest.strip_prefix(':'))
            .ok_or(syntax(0))?;
        let edition_at = text.len() - rest.len();
        let (edition_id, mut ops) = rest.split_once(':').ok_or(syntax(edition_at))?;
        let edition = Edition::from_id(edition_id).ok_or(RecipeError::UnknownEdition)?;
        let mut operations = Vec::new();
        let mut at = edition_at + edition_id.len() + 1;
        while !ops.is_empty() {
            if operations.len() == MAX_OPERATIONS {
                return Err(RecipeError::TooManyOperations);
            }
            let (op, tail) = ops.split_once(',').unwrap_or((ops, ""));
            if op.is_empty() || (tail.is_empty() && ops.ends_with(',')) {
                return Err(syntax(at));
            }
            operations.push(parse_operation(op).ok_or(syntax(at))?);
            at += op.len() + 1;
            ops = tail;
        }
        let recipe = Self::new(edition, operations)?;
        // Only the canonical spelling parses, so a recipe has one text form.
        if recipe.to_string() != text {
            return Err(syntax(0));
        }
        Ok(recipe)
    }
}

fn parse_operation(op: &str) -> Option<Operation> {
    let (name, argument) = op.split_once('=').unwrap_or((op, ""));
    Some(match (name, argument.is_empty()) {
        ("collapse-spaces", true) => Operation::CollapseSpaces,
        ("fold-width", true) => Operation::FoldWidth,
        ("nfkc", true) => Operation::Nfkc,
        ("ascii-punctuation", true) => Operation::AsciiPunctuation,
        ("remove", false) => Operation::Remove(parse_selector(argument)?),
        ("replace", false) => {
            let (selector, replacement) = argument.split_once('>')?;
            let replacement: String = parse_scalars(replacement)?.into_iter().collect();
            Operation::Replace(parse_selector(selector)?, replacement)
        }
        _ => return None,
    })
}

fn parse_selector(text: &str) -> Option<Selector> {
    Selector::from_name(text).or_else(|| Some(Selector::Scalars(parse_scalars(text)?)))
}

fn parse_scalars(text: &str) -> Option<Vec<char>> {
    text.strip_prefix("U+")?
        .split("+U+")
        .map(|hex| {
            if !(4..=6).contains(&hex.len()) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            char::from_u32(u32::from_str_radix(hex, 16).ok()?)
        })
        .collect()
}
