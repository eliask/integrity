//! Experimental: a refusal's finding in words for the person who typed the text, built from the
//! catalogue's phrases, so every binding shows the same words.
//!
//! [`Finding::describe`] completes a sentence whose subject is the field, as in "Your display
//! name contains an invisible character (U+200B ZERO WIDTH SPACE) after 'Jo'.": the catalogue's
//! `found` phrase for the primary reason, the character's [`scalar_label`] when the finding has
//! one, and where it is. A word that mixes writing systems names its first letter outside the
//! script most of its letters share, that letter's scripts and the word's script, as
//! [`odd_letter_label`] writes them, and is placed at that letter. Where it is: the text before it on its line, at most
//! [`CONTEXT_GRAPHEMES`] graphemes and [`CONTEXT_SCALARS`] scalars, cut at a grapheme boundary of
//! the edition so no letter, emoji or flag is split, with the line number after the first line;
//! "at the start"; or a length limit's numbers. Every character of the quoted text in the
//! output-safety set (one that could not be seen or could change the display: an invisible
//! character, a control, a direction mark, a joiner, any variation selector, hidden tag text, a
//! space other than U+0020, a private-use or unassigned code point) appears as `<U+XXXX>`, inside
//! an emoji sequence too, so no hidden message survives in the words.
//!
//! The words are the catalogue's English, which can change in any release: key translations by
//! the reason's catalogue ID, never by these sentences.

use std::fmt::{self, Write as _};
use std::ops::Range;
use std::slice;
use std::str;

use crate::admission::ORIGINAL_SOURCE;
use crate::execution::Exhaustion;
use crate::inspection::review::{WordLetters, word_letters};
use crate::{Direction, Edition, Finding, Input, Location, MatchKind, Reason, Span, catalogue};

/// The most graphemes of text quoted before a finding.
pub const CONTEXT_GRAPHEMES: usize = 12;
/// The most scalars of text quoted before a finding, so one long grapheme cannot make the words
/// long; a grapheme that does not fit is left out whole.
pub const CONTEXT_SCALARS: usize = 64;
/// More than any description takes: a phrase, a name, and the quoted scalars at their widest,
/// `<U+10FFFF>` each.
const CAPACITY: usize = 1024 + 10 * CONTEXT_SCALARS;

/// Why a finding could not be described.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DescribeError {
    /// The input is not the one the refusal read: too short for the finding's location, cut inside
    /// a character there, or malformed before it.
    NotTheInput,
    /// Memory for the words could not be allocated.
    AllocationFailed,
}

impl fmt::Display for DescribeError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::NotTheInput => "the input is not the one the refusal read",
            Self::AllocationFailed => "memory for the description could not be allocated",
        })
    }
}

impl std::error::Error for DescribeError {}

/// `U+0430 CYRILLIC SMALL LETTER A`: a character as every report names it, its code point and
/// then its name under `edition`, the edition of the policy or review that reported it. The name
/// is the Unicode name, a control's Unicode 1.0 name or a label such as `PRIVATE USE`; a scalar
/// with no name in this build is written `U+0430` alone.
pub const fn scalar_label(edition: Edition, scalar: char) -> ScalarLabel {
    ScalarLabel { edition, scalar }
}

/// A character's label; see [`scalar_label`].
#[derive(Clone, Copy, Debug)]
pub struct ScalarLabel {
    edition: Edition,
    scalar: char,
}

impl fmt::Display for ScalarLabel {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "U+{:04X}", u32::from(self.scalar))?;
        let mut name = Name(out, false);
        self.edition
            .unicode()
            .write_scalar_display_name(self.scalar, &mut name)?;
        Ok(())
    }
}

/// Writes a space before the first piece of a name.
struct Name<'o, 'f>(&'o mut fmt::Formatter<'f>, bool);

impl fmt::Write for Name<'_, '_> {
    fn write_str(&mut self, piece: &str) -> fmt::Result {
        if !self.1 && !piece.is_empty() {
            self.0.write_char(' ')?;
            self.1 = true;
        }
        self.0.write_str(piece)
    }
}

const NAME_CACHE_SLOTS: usize = 64;
const NAME_CACHE_MAX_BYTES: usize = 8_192;
const NAME_CACHE_NONE: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct NameCacheSlot {
    cp: u32,
    start: u32,
    /// Byte length in `buf`, or `NAME_CACHE_NONE` when the scalar has no display name.
    len: u32,
}

impl NameCacheSlot {
    const EMPTY: Self = Self {
        cp: u32::MAX,
        start: 0,
        len: 0,
    };
}

/// Bounded direct-mapped per-run cache of scalar display names. Allocates nothing until the
/// first cache miss and stops caching once `buf` reaches [`NAME_CACHE_MAX_BYTES`].
pub(crate) struct ScalarNameCache {
    edition: Edition,
    slots: [NameCacheSlot; NAME_CACHE_SLOTS],
    buf: String,
}

impl ScalarNameCache {
    pub(crate) const fn new(edition: Edition) -> Self {
        Self {
            edition,
            slots: [NameCacheSlot::EMPTY; NAME_CACHE_SLOTS],
            buf: String::new(),
        }
    }

    #[inline]
    fn slot_index(cp: u32) -> usize {
        ((cp.wrapping_mul(0x9E37_79B1)) >> 26) as usize
    }

    /// Look up `scalar`'s display name (or `None` when the edition has none) and pass it to `f`.
    /// On cache hit, decodes nothing and allocates nothing.
    pub(crate) fn with_display_name<R>(
        &mut self,
        scalar: char,
        f: impl FnOnce(Option<&str>) -> R,
    ) -> R {
        let cp = u32::from(scalar);
        let idx = Self::slot_index(cp);
        if let Some(slot) = self.slots.get(idx)
            && slot.cp == cp
        {
            if slot.len == NAME_CACHE_NONE {
                return f(None);
            }
            let start = slot.start as usize;
            let end = start.saturating_add(slot.len as usize);
            if let Some(cached) = self.buf.get(start..end) {
                return f(Some(cached));
            }
        }
        // Cache miss: decode into a small stack buffer without growing `self.buf` past its cap.
        struct StackBuf {
            bytes: [u8; 160],
            len: usize,
        }
        impl fmt::Write for StackBuf {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                let b = s.as_bytes();
                let end = self.len.checked_add(b.len()).ok_or(fmt::Error)?;
                let dst = self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?;
                dst.copy_from_slice(b);
                self.len = end;
                Ok(())
            }
        }
        let mut stack = StackBuf {
            bytes: [0u8; 160],
            len: 0,
        };
        let has_name = self
            .edition
            .unicode()
            .write_scalar_display_name(scalar, &mut stack)
            .unwrap_or(false);
        if !has_name {
            if let Some(slot) = self.slots.get_mut(idx) {
                *slot = NameCacheSlot {
                    cp,
                    start: 0,
                    len: NAME_CACHE_NONE,
                };
            }
            return f(None);
        }
        let decoded = stack
            .bytes
            .get(..stack.len)
            .and_then(|b| str::from_utf8(b).ok());
        let Some(name_str) = decoded else {
            return f(None);
        };
        if self.buf.len().saturating_add(name_str.len()) <= NAME_CACHE_MAX_BYTES
            && let (Ok(start), Ok(len)) =
                (u32::try_from(self.buf.len()), u32::try_from(name_str.len()))
            && self.buf.try_reserve(name_str.len()).is_ok()
        {
            self.buf.push_str(name_str);
            if let Some(slot) = self.slots.get_mut(idx) {
                *slot = NameCacheSlot { cp, start, len };
            }
        }
        f(Some(name_str))
    }
}

/// `U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word`: the first letter of a word that
/// mixes writing systems outside the script most of its letters share, as
/// [`Finding::word_letters`] or a review location's `word()` gives them: its [`scalar_label`],
/// its scripts, and the word's script when the word was short enough to describe. `None` when
/// the word has no such letter.
pub fn odd_letter_label(edition: Edition, letters: &WordLetters) -> Option<OddLetterLabel<'_>> {
    letters
        .odd()
        .items()
        .first()
        .map(|_| OddLetterLabel { edition, letters })
}

/// A mixed-script word's odd letter in words; see [`odd_letter_label`].
#[derive(Clone, Copy, Debug)]
pub struct OddLetterLabel<'a> {
    edition: Edition,
    letters: &'a WordLetters,
}

impl fmt::Display for OddLetterLabel<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(letter) = self.letters.odd().items().first() else {
            return Ok(());
        };
        write!(out, "{} (", scalar_label(self.edition, letter.scalar()))?;
        for (i, script) in letter.scripts().iter().enumerate() {
            if i > 0 {
                out.write_str(", ")?;
            }
            out.write_str(script.name())?;
        }
        out.write_char(')')?;
        if let Some(majority) = self.letters.majority() {
            let name = majority.name();
            write!(out, " in {} {name} word", indefinite_article(name))?;
        }
        Ok(())
    }
}

/// "an" before a script name that starts with a vowel sound (Arabic, Old Italic), "a" otherwise.
/// A leading U is read as "yoo" (Ugaritic), so it takes "a".
fn indefinite_article(name: &str) -> &'static str {
    match name.as_bytes().first() {
        Some(b'A' | b'E' | b'I' | b'O') => "an",
        _ => "a",
    }
}

impl Finding<'_> {
    /// Experimental: this finding in words for the person who typed the text, completing a
    /// sentence whose subject is the field (the module documentation gives the parts). Pass the
    /// edition of the policy that refused, as for [`crate::Refused::findings`], and `input`, the
    /// input that admission read, in the same form: the words quote the text before the finding.
    pub fn describe(&self, edition: Edition, input: Input<'_>) -> Result<String, DescribeError> {
        self.describe_reason(edition, input, 0)
    }

    /// This finding in words for reason `member`, the primary first ([`Finding::reasons`]); empty
    /// for no such reason. A reason after the primary has its own catalogue phrase and no word or
    /// character of the finding, which belong to the primary: it serves a whole-field finding,
    /// whose reasons do not share a place.
    pub(crate) fn describe_reason(
        &self,
        edition: Edition,
        input: Input<'_>,
        member: usize,
    ) -> Result<String, DescribeError> {
        let mut words = String::new();
        words
            .try_reserve_exact(CAPACITY)
            .map_err(|_| DescribeError::AllocationFailed)?;
        let Some(reason) = self.reasons().nth(member) else {
            return Ok(words);
        };
        let letters = self.word_letters(edition, input)?;
        let odd = letters
            .as_ref()
            .and_then(|letters| letters.odd().items().first().copied());
        let end = match odd {
            Some(letter) => Some(letter.location().start),
            None => context_end(self),
        };
        let before = end.map(|end| Prefix::new(input, end)).transpose()?;
        let description = Description {
            finding: self,
            reason,
            edition,
            before,
            letters: letters.as_ref(),
            primary: member == 0,
        };
        // Within the capacity reserved above, so the writes do not allocate.
        write!(words, "{description}").map_err(|_| DescribeError::AllocationFailed)?;
        Ok(words)
    }
}

impl Finding<'_> {
    /// Experimental: this finding in words from what the refusal kept, with no input: the
    /// catalogue's `found` phrase, the character's [`scalar_label`] when the finding has one, and
    /// a length limit's numbers, but no quoted text, line or odd letter, which need the input.
    /// A saved refusal describes itself this way without the caller supplying the input again,
    /// which no check could tie to the refusal; [`Finding::describe`] adds the context where the
    /// input is at hand in the same call.
    pub fn describe_retained(&self, edition: Edition) -> Result<String, DescribeError> {
        let mut words = String::new();
        words
            .try_reserve_exact(CAPACITY)
            .map_err(|_| DescribeError::AllocationFailed)?;
        let Some(reason) = self.primary() else {
            return Ok(words);
        };
        let description = Description {
            finding: self,
            reason,
            edition,
            before: None,
            letters: None,
            primary: true,
        };
        // Within the capacity reserved above, so the writes do not allocate.
        write!(words, "{description}").map_err(|_| DescribeError::AllocationFailed)?;
        Ok(words)
    }
}

impl Finding<'_> {
    /// Experimental: for a word that mixes writing systems, the script most of its letters can
    /// belong to and the letters that cannot, as [`crate::inspection::review`] names them for
    /// the same word; `None` for any other finding. Pass the edition and the input as for
    /// [`Finding::describe`]. The letters are located in the input, in its units.
    pub fn word_letters(
        &self,
        edition: Edition,
        input: Input<'_>,
    ) -> Result<Option<WordLetters>, DescribeError> {
        let (Some(Reason::Rule { kind, .. }), Location::Exact(span)) =
            (self.primary(), self.location())
        else {
            return Ok(None);
        };
        if *kind != MatchKind::MixedScriptWord {
            return Ok(None);
        }
        let (word, starts) = decode_range(input, span)?;
        let at = |offset: usize| {
            starts
                .iter()
                .find(|&&(utf8, _)| utf8 == offset)
                .map(|&(_, unit)| unit)
        };
        let letters = word_letters(edition, &word, |letter: Range<usize>| {
            let (Some(start), Some(end)) = (at(letter.start), at(letter.end)) else {
                return Err(Exhaustion::Internal);
            };
            let (Ok(start), Ok(end)) = (u64::try_from(start), u64::try_from(end)) else {
                return Err(Exhaustion::Internal);
            };
            Span::new(ORIGINAL_SOURCE, start, end).ok_or(Exhaustion::Internal)
        })
        .map_err(|error| match error {
            Exhaustion::AllocationFailed => DescribeError::AllocationFailed,
            _ => DescribeError::NotTheInput,
        })?;
        Ok(Some(letters))
    }
}

/// The text of `input` in `range`, in its units, and where each of its characters starts and the
/// last ends: an offset of the text paired with one of the input.
fn decode_range(
    input: Input<'_>,
    range: Range<usize>,
) -> Result<(String, Vec<(usize, usize)>), DescribeError> {
    let wrong = || DescribeError::NotTheInput;
    let chars: Vec<(char, usize)> = match input {
        Input::Str(text) => text
            .get(range.clone())
            .ok_or_else(wrong)?
            .chars()
            .map(|c| (c, c.len_utf8()))
            .collect(),
        Input::Utf8Bytes(raw) => str::from_utf8(raw.get(range.clone()).ok_or_else(wrong)?)
            .map_err(|_| wrong())?
            .chars()
            .map(|c| (c, c.len_utf8()))
            .collect(),
        Input::Utf16LeBytes(raw) | Input::Utf16BeBytes(raw) => {
            let bytes = raw.get(range.clone()).ok_or_else(wrong)?;
            if bytes.len() % 2 != 0 {
                return Err(wrong());
            }
            let units = match input {
                Input::Utf16LeBytes(_) => Units::Le(bytes.chunks_exact(2)),
                _ => Units::Be(bytes.chunks_exact(2)),
            };
            units
                .decode()
                .map(|c| c.map(|c| (c, 2 * c.len_utf16())).map_err(|_| wrong()))
                .collect::<Result<_, _>>()?
        }
        Input::Utf16Units(all) => Units::Native(all.get(range.clone()).ok_or_else(wrong)?.iter())
            .decode()
            .map(|c| c.map(|c| (c, c.len_utf16())).map_err(|_| wrong()))
            .collect::<Result<_, _>>()?,
    };
    let mut text = String::new();
    let mut starts = Vec::new();
    text.try_reserve(chars.len() * 4)
        .and_then(|()| starts.try_reserve(chars.len() + 1))
        .map_err(|_| DescribeError::AllocationFailed)?;
    let mut unit = range.start;
    for (c, width) in chars {
        starts.push((text.len(), unit));
        text.push(c);
        unit += width;
    }
    starts.push((text.len(), unit));
    Ok((text, starts))
}

/// Where the quoted text ends, in the input's units: before the character a repair would edit,
/// else at the start of the finding's location; `None` for a whole-field finding.
fn context_end(finding: &Finding<'_>) -> Option<usize> {
    let location = finding
        .edited()
        .map_or_else(|| finding.location(), |(_, at)| at);
    match location {
        Location::Exact(span) | Location::Covering(span) => Some(span.start),
        Location::Disjoint(spans) => Some(spans.covering().start),
        Location::WholeField => None,
    }
}

/// The input before a finding, checked to be whole characters.
#[derive(Clone, Copy)]
enum Prefix<'a> {
    Text(&'a str),
    Le(&'a [u8]),
    Be(&'a [u8]),
    Units(&'a [u16]),
}

impl<'a> Prefix<'a> {
    /// The first `end` units of `input`.
    fn new(input: Input<'a>, end: usize) -> Result<Self, DescribeError> {
        let bytes = |bytes: &'a [u8]| bytes.get(..end).ok_or(DescribeError::NotTheInput);
        let prefix = match input {
            Input::Str(text) => Self::Text(text.get(..end).ok_or(DescribeError::NotTheInput)?),
            Input::Utf8Bytes(raw) => {
                Self::Text(str::from_utf8(bytes(raw)?).map_err(|_| DescribeError::NotTheInput)?)
            }
            Input::Utf16LeBytes(raw) => Self::Le(bytes(raw)?),
            Input::Utf16BeBytes(raw) => Self::Be(bytes(raw)?),
            Input::Utf16Units(units) => {
                Self::Units(units.get(..end).ok_or(DescribeError::NotTheInput)?)
            }
        };
        let odd = matches!(prefix, Self::Le(raw) | Self::Be(raw) if raw.len() % 2 != 0);
        if odd || prefix.units().decode().any(|c| c.is_err()) {
            return Err(DescribeError::NotTheInput);
        }
        Ok(prefix)
    }

    fn units(self) -> Units<'a> {
        match self {
            Self::Text(_) => Units::Native([].iter()),
            Self::Le(raw) => Units::Le(raw.chunks_exact(2)),
            Self::Be(raw) => Units::Be(raw.chunks_exact(2)),
            Self::Units(units) => Units::Native(units.iter()),
        }
    }

    /// Its characters; checked whole in [`Prefix::new`].
    fn chars(self) -> Chars<'a> {
        match self {
            Self::Text(text) => Chars::Text(text.chars()),
            _ => Chars::Utf16(self.units().decode()),
        }
    }
}

/// UTF-16 code units of a prefix.
#[derive(Clone)]
enum Units<'a> {
    Le(slice::ChunksExact<'a, u8>),
    Be(slice::ChunksExact<'a, u8>),
    Native(slice::Iter<'a, u16>),
}

impl Units<'_> {
    fn decode(self) -> std::char::DecodeUtf16<Self> {
        char::decode_utf16(self)
    }
}

impl Iterator for Units<'_> {
    type Item = u16;

    fn next(&mut self) -> Option<u16> {
        let pair = |pair: &[u8]| {
            [
                pair.first().copied().unwrap_or(0),
                pair.get(1).copied().unwrap_or(0),
            ]
        };
        match self {
            Self::Le(pairs) => pairs.next().map(|p| u16::from_le_bytes(pair(p))),
            Self::Be(pairs) => pairs.next().map(|p| u16::from_be_bytes(pair(p))),
            Self::Native(units) => units.next().copied(),
        }
    }
}

/// The characters of a prefix.
#[derive(Clone)]
enum Chars<'a> {
    Text(str::Chars<'a>),
    Utf16(std::char::DecodeUtf16<Units<'a>>),
}

impl Iterator for Chars<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        match self {
            Self::Text(chars) => chars.next(),
            Self::Utf16(chars) => chars
                .next()
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
        }
    }
}

struct Description<'f, 'a> {
    finding: &'f Finding<'a>,
    reason: &'a Reason,
    edition: Edition,
    /// The input before the finding; `None` for a whole-field finding.
    before: Option<Prefix<'f>>,
    /// A mixed-script word's letters.
    letters: Option<&'f WordLetters>,
    /// Whether `reason` is the finding's primary, whose character and words the finding gives.
    primary: bool,
}

impl fmt::Display for Description<'_, '_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The finding's own explanation: a byte-order mark at the start is a signature, not an
        // invisible character.
        let found = match self.finding.explanation() {
            Some(words) if self.primary => words.found,
            _ => catalogue::reason(self.reason).found,
        };
        out.write_str(found)?;
        // The finding's character and word belong to its primary reason.
        if let Some(label) = self
            .letters
            .and_then(|letters| odd_letter_label(self.edition, letters))
            .filter(|_| self.primary)
        {
            // `(U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word)`.
            write!(out, " ({label})")?;
        } else if let Some(scalar) = self.finding.scalar().filter(|_| self.primary) {
            write!(out, " ({})", scalar_label(self.edition, scalar))?;
        }
        if let Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } = *self.reason
        {
            let bound_word = if direction == Direction::Max {
                "at most"
            } else {
                "at least"
            };
            let unit = catalogue::unit(unit).title;
            return write!(out, " ({actual} {unit}, {bound_word} {bound})");
        }
        match self.before {
            Some(before) => self.write_context(before, out),
            None => Ok(()),
        }
    }
}

/// Whether `c` ends a line.
const fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\u{B}' | '\u{C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

impl Description<'_, '_> {
    /// " after 'Jo'", with the line number after the first line, or " at the start".
    fn write_context(&self, before: Prefix<'_>, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut line_number = 1usize;
        let mut line_start = 0usize;
        let mut length = 0usize;
        let mut previous = '\0';
        for (index, c) in before.chars().enumerate() {
            if is_line_break(c) {
                // CR LF ends one line.
                if !(c == '\n' && previous == '\r') {
                    line_number += 1;
                }
                line_start = index + 1;
            }
            previous = c;
            length = index + 1;
        }
        let line_length = length - line_start;
        if line_length == 0 {
            return if line_number == 1 {
                out.write_str(" at the start")
            } else {
                write!(out, " at the start of line {line_number}")
            };
        }
        // The starts of the line's last graphemes, oldest first, as scalar indices in the line.
        let mut starts = [0usize; CONTEXT_GRAPHEMES];
        let mut kept = 0usize;
        let mut boundaries = self.edition.unicode().grapheme_boundaries();
        for (index, c) in before.chars().skip(line_start).enumerate() {
            if boundaries.starts_cluster(c) || index == 0 {
                starts.rotate_left(1);
                if let Some(last) = starts.last_mut() {
                    *last = index;
                }
                kept += 1;
            }
        }
        let kept = starts
            .get(CONTEXT_GRAPHEMES.saturating_sub(kept)..)
            .unwrap_or_default();
        let cut = kept
            .iter()
            .copied()
            .find(|&start| line_length - start <= CONTEXT_SCALARS)
            .unwrap_or(line_length);
        out.write_str(" after '")?;
        if cut > 0 {
            out.write_str("...")?;
        }
        for (index, c) in before.chars().skip(line_start).enumerate() {
            if index < cut {
                continue;
            }
            if shows_raw(self.edition, c) {
                out.write_char(c)?;
            } else {
                write!(out, "<U+{:04X}>", u32::from(c))?;
            }
        }
        out.write_char('\'')?;
        if line_number > 1 {
            write!(out, " on line {line_number}")?;
        }
        Ok(())
    }
}

/// Whether `c` reads as itself in a quoted excerpt: the space, or a character of none of the
/// classes a match names. Every other character is in the output-safety set, alone or inside an
/// emoji or Indic sequence, and is written as `<U+XXXX>`: a joiner or variation selector can
/// carry hidden text as well as a tag character.
fn shows_raw(edition: Edition, c: char) -> bool {
    c == ' ' || edition.classes(c).is_empty()
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "scalar-names"
))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::{Action, Admission, Options, PolicyBuilder, RuleId};
    use bounded_unicode::ScalarClasses;

    #[test]
    fn a_script_name_takes_the_article_its_sound_needs() {
        for (name, article) in [
            ("Arabic", "an"),
            ("Old Italic", "an"),
            ("Ethiopic", "an"),
            ("Inherited", "an"),
            ("Latin", "a"),
            ("Cyrillic", "a"),
            ("Ugaritic", "a"),
        ] {
            assert_eq!(indefinite_article(name), article, "{name}");
        }
    }

    /// Every finding of `input` under `label@1` with `paste-debris@1` rejected, in words.
    fn words(input: Input<'_>) -> Vec<Result<String, DescribeError>> {
        let edition = Edition::U18_0_2026;
        let policy = PolicyBuilder::new(edition)
            .preset(crate::PresetId::from_id("label@1").unwrap())
            .action(RuleId::from_id("paste-debris@1").unwrap(), Action::Reject)
            .build()
            .unwrap();
        let Ok(Admission::Refuse(refused)) = policy.admit(input, &Options::for_max_input(1 << 16))
        else {
            panic!("not refused");
        };
        refused
            .findings(edition)
            .iter()
            .map(|finding| finding.describe(edition, input))
            .collect()
    }

    fn found(id: &str) -> &'static str {
        catalogue::explain(id).unwrap().found
    }

    #[test]
    fn every_input_form_gives_the_same_words() {
        let text = "Jo\u{200B}hn";
        let want = format!(
            "{} (U+200B ZERO WIDTH SPACE) after 'Jo'",
            found("invisibles@1")
        );
        let units: Vec<u16> = text.encode_utf16().collect();
        let le: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let be: Vec<u8> = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
        for input in [
            Input::str(text),
            Input::utf8_bytes(text.as_bytes()),
            Input::Utf16Units(&units),
            Input::utf16_le_bytes(&le),
            Input::utf16_be_bytes(&be),
        ] {
            assert_eq!(words(input), [Ok(want.clone())], "{input:?}");
        }
    }

    #[test]
    fn a_byte_order_mark_is_a_signature_at_the_start_and_a_legacy_joiner_or_signature_inside() {
        let all = words(Input::str("\u{FEFF}John"));
        let first = all.first().unwrap().as_ref().unwrap();
        assert!(
            first.starts_with(found("signature:byte_order_mark")),
            "{first}"
        );
        let inside = words(Input::str("Jo\u{FEFF}hn"));
        assert!(
            inside
                .first()
                .unwrap()
                .as_ref()
                .unwrap()
                .starts_with(found("signature:byte_order_mark_inside_text"))
        );
    }

    #[test]
    fn a_mixed_script_word_names_its_odd_letter_in_every_input_form() {
        let text = "Pay p\u{0430}ypal";
        let want = format!(
            "{} (U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word) after 'Pay p'",
            found("mixed-script-words@1")
        );
        let units: Vec<u16> = text.encode_utf16().collect();
        let le: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        let be: Vec<u8> = units.iter().flat_map(|unit| unit.to_be_bytes()).collect();
        for input in [
            Input::str(text),
            Input::utf8_bytes(text.as_bytes()),
            Input::Utf16Units(&units),
            Input::utf16_le_bytes(&le),
            Input::utf16_be_bytes(&be),
        ] {
            assert_eq!(words(input), [Ok(want.clone())], "{input:?}");
        }
    }

    #[test]
    fn the_words_name_a_character_as_the_labels_do() {
        let edition = Edition::U18_0_2026;
        let policy = PolicyBuilder::new(edition)
            .preset(crate::PresetId::from_id("label@1").unwrap())
            .build()
            .unwrap();
        for text in [
            "Jo\u{200C}hn",
            "Pay p\u{0430}ypal",
            "a\u{0007}b",
            "x\u{E000}",
        ] {
            let input = Input::str(text);
            let Ok(Admission::Refuse(refused)) =
                policy.admit(input, &Options::for_max_input(1 << 16))
            else {
                panic!("not refused: {text:?}");
            };
            for finding in refused.findings(edition).iter() {
                let words = finding.describe(edition, input).unwrap();
                let label = match finding.word_letters(edition, input).unwrap() {
                    Some(letters) => odd_letter_label(edition, &letters).unwrap().to_string(),
                    None => scalar_label(edition, finding.scalar().unwrap()).to_string(),
                };
                assert!(words.contains(&format!(" ({label})")), "{words} / {label}");
            }
        }
        assert_eq!(
            scalar_label(edition, '\u{0430}').to_string(),
            "U+0430 CYRILLIC SMALL LETTER A"
        );
        assert_eq!(scalar_label(edition, '\u{0007}').to_string(), "U+0007 BELL");
    }

    /// No character the inspector's reports always escape stands raw in an excerpt: controls,
    /// direction and format characters, joiners, every variation selector, tags, noncharacters,
    /// private use, unassigned code points and spaces other than U+0020.
    #[test]
    fn the_excerpt_escapes_the_whole_safety_set() {
        let edition = Edition::U18_0_2026;
        let data = edition.unicode();
        for c in (0..=0x10FFFFu32).filter_map(char::from_u32) {
            let classes = data.scalar_classes(c);
            let in_set = c != ' '
                && !c.is_ascii_graphic()
                && (classes.contains(ScalarClasses::DEFAULT_IGNORABLE)
                    || classes.contains(ScalarClasses::VARIATION_SELECTOR)
                    || classes.contains(ScalarClasses::NONCHARACTER)
                    || classes.contains(ScalarClasses::TAG_PAYLOAD)
                    || classes.contains(ScalarClasses::LANGUAGE_TAG)
                    || classes.contains(ScalarClasses::CANCEL_TAG)
                    || data
                        .general_category(c)
                        .is_none_or(|gc| gc.code().starts_with(['C', 'Z'])));
            assert_eq!(!shows_raw(edition, c), in_set, "U+{:04X}", u32::from(c));
        }
    }

    /// The excerpt before a finding writes a joiner and every variation selector as `<U+XXXX>`,
    /// as a hidden message spelled in them would otherwise survive in the words.
    #[test]
    fn a_joiner_or_variation_selector_in_the_excerpt_is_escaped() {
        let hidden: String = ('\u{E0100}'..='\u{E01EF}').take(28).collect();
        let text = format!("Thanks{hidden}ab\u{200D}c\u{FE0F}\u{1F600}\u{0007}");
        let all = words(Input::str(&text));
        let last = all.last().unwrap().as_ref().unwrap();
        assert!(
            last.chars()
                .all(|c| c == ' ' || !edition_classes_nonempty(c)),
            "{last}"
        );
        assert!(last.contains("<U+E0100>"), "{last}");
        assert!(last.contains("ab<U+200D>c<U+FE0F>"), "{last}");
    }

    fn edition_classes_nonempty(c: char) -> bool {
        !Edition::U18_0_2026.classes(c).is_empty()
    }

    #[test]
    fn a_grapheme_longer_than_the_quote_is_left_out_whole() {
        // An `e` with 70 combining accents is one grapheme of 71 scalars, more than the quote takes.
        let text = format!("ab e{} c\u{200B}", "\u{301}".repeat(70));
        let all = words(Input::str(&text));
        let last = all.last().unwrap().as_ref().unwrap();
        assert!(last.ends_with("after '... c'"), "{last}");
    }

    #[test]
    fn another_input_is_refused() {
        let text = "Jo\u{200B}hn";
        let edition = Edition::U18_0_2026;
        let policy = PolicyBuilder::new(edition)
            .preset(crate::PresetId::from_id("label@1").unwrap())
            .action(RuleId::from_id("paste-debris@1").unwrap(), Action::Reject)
            .build()
            .unwrap();
        let Ok(Admission::Refuse(refused)) =
            policy.admit(Input::str(text), &Options::for_max_input(64))
        else {
            panic!("not refused");
        };
        let finding = refused.findings(edition).get(0).unwrap();
        for wrong in [Input::str("J"), Input::utf8_bytes(b"J\xC3\xA9")] {
            assert_eq!(
                finding.describe(edition, wrong),
                Err(DescribeError::NotTheInput)
            );
        }
    }
}
