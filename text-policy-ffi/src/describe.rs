//! Experimental: a finding in words for the person who typed the text, from the catalogue's
//! phrases. The description completes a sentence whose subject is the field, as in "Your display
//! name contains an invisible character (ZERO WIDTH SPACE, U+200B) after 'Jo'.": the catalogue's
//! `found` phrase, the character's name and code point when the finding has one, and where it is.
//!
//! Where it is: the text before it on its line, at most [`CONTEXT_GRAPHEMES`] graphemes cut at a
//! grapheme boundary under the policy's edition, so no letter, emoji or flag is split; the line
//! number after the first line; or the limit's numbers for a length limit. A character in that
//! text that a reader could not see or that could change the display, such as an invisible
//! character, a control or a direction mark, appears as `<U+XXXX>`, as does hidden tag text.

use std::fmt::{self, Write as _};

use text_policy::{Class, Direction, Edition, Finding, Location, Reason, catalogue};

/// The most graphemes of context before a finding.
pub(crate) const CONTEXT_GRAPHEMES: usize = 12;

/// Where the context ends, in the input's units: before the character a repair would edit, else
/// at the start of the finding's location; `None` for a whole-field finding.
pub(crate) fn context_end(finding: &Finding<'_>) -> Option<usize> {
    let location = finding
        .edited()
        .map_or_else(|| finding.location(), |(_, at)| at);
    match location {
        Location::Exact(span) | Location::Covering(span) => Some(span.start),
        Location::Disjoint(spans) => Some(spans.covering().start),
        Location::WholeField => None,
    }
}

/// A finding's description: `before` is the input decoded up to [`context_end`], empty for a
/// whole-field finding.
pub(crate) struct Description<'a> {
    pub(crate) finding: Finding<'a>,
    pub(crate) edition: Edition,
    pub(crate) before: &'a str,
}

impl fmt::Display for Description<'_> {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(reason) = self.finding.primary() else {
            return Ok(());
        };
        out.write_str(catalogue::reason(reason).found)?;
        if let Some(scalar) = self.finding.scalar() {
            out.write_str(" (")?;
            if self
                .edition
                .unicode()
                .write_scalar_display_name(scalar, out)?
            {
                out.write_str(", ")?;
            }
            write!(out, "U+{:04X})", u32::from(scalar))?;
        }
        if let Reason::Limit {
            unit,
            direction,
            bound,
            actual,
        } = *reason
        {
            let bound_word = if direction == Direction::Max {
                "at most"
            } else {
                "at least"
            };
            let unit = catalogue::unit(unit).title;
            return write!(out, " ({actual} {unit}, {bound_word} {bound})");
        }
        if context_end(&self.finding).is_none() {
            return Ok(());
        }
        self.write_context(out)
    }
}

/// Whether `c` ends a line.
const fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\n' | '\u{B}' | '\u{C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

impl Description<'_> {
    /// " after 'Jo'", with the line number after the first line, or " at the start".
    fn write_context(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let before = self.before;
        let mut line_number = 1usize;
        let mut line_start = 0;
        let mut previous = '\0';
        for (offset, c) in before.char_indices() {
            if is_line_break(c) {
                // CR LF ends one line.
                if !(c == '\n' && previous == '\r') {
                    line_number += 1;
                }
                line_start = offset + c.len_utf8();
            }
            previous = c;
        }
        let line = before.get(line_start..).unwrap_or_default();
        if line.is_empty() {
            return if line_number == 1 {
                out.write_str(" at the start")
            } else {
                write!(out, " at the start of line {line_number}")
            };
        }
        // The starts of the last graphemes of the line, oldest first.
        let mut starts = [0usize; CONTEXT_GRAPHEMES];
        let mut kept = 0usize;
        let mut boundaries = self.edition.unicode().grapheme_boundaries();
        for (offset, c) in line.char_indices() {
            if boundaries.starts_cluster(c) || offset == 0 {
                starts.rotate_left(1);
                if let Some(last) = starts.last_mut() {
                    *last = offset;
                }
                kept += 1;
            }
        }
        let cut = if kept > CONTEXT_GRAPHEMES {
            starts.first().copied().unwrap_or(0)
        } else {
            0
        };
        out.write_str(" after '")?;
        if cut > 0 {
            out.write_str("...")?;
        }
        let mut boundaries = self.edition.unicode().grapheme_boundaries();
        for (offset, c) in line.char_indices() {
            let starts_cluster = boundaries.starts_cluster(c) || offset == 0;
            if offset < cut {
                continue;
            }
            if self.shows_raw(c, starts_cluster) {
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

    /// Whether `c` reads as itself: a character of none of the classes a match names, the space,
    /// or a joiner or variation selector inside a cluster, as in an emoji sequence.
    fn shows_raw(&self, c: char, starts_cluster: bool) -> bool {
        if c == ' ' {
            return true;
        }
        let classes = self.edition.classes(c);
        if classes.is_empty() {
            return true;
        }
        let in_sequence =
            classes.contains(Class::JoinControl) || classes.contains(Class::VariationSelector);
        let hidden = classes.iter().any(|class| {
            !matches!(
                class,
                Class::Format
                    | Class::JoinControl
                    | Class::VariationSelector
                    | Class::DefaultIgnorable
            )
        });
        in_sequence && !hidden && !starts_cluster
    }
}
