//! Windows-1252 and code page 850 readings for C1 control characters (`U+0080..=U+009F`).
//!
//! When legacy single-byte text is mistakenly decoded as ISO-8859-1 (Latin-1), bytes `0x80..=0x9F`
//! become the C1 control characters of the same number. This module maps each C1 scalar to the
//! character it represents in Windows-1252 and in code page 850, so every client names the same
//! readings and offers the same manual replacement choices.

use std::fmt::{self, Write};

use crate::Edition;
use crate::describe::scalar_label;

/// The Windows-1252 and code page 850 characters for one C1 control (`U+0080..=U+009F`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodePageReadings {
    windows_1252: Option<char>,
    cp850: Option<char>,
}

impl CodePageReadings {
    /// The character this byte encodes in Windows-1252, or `None` for the five unassigned bytes
    /// (`0x81`, `0x8D`, `0x8F`, `0x90` and `0x9D`).
    pub const fn windows_1252(self) -> Option<char> {
        self.windows_1252
    }

    /// The character this byte encodes in code page 850.
    pub const fn cp850(self) -> Option<char> {
        self.cp850
    }
}

/// Whether `scalar` is a C1 control character (`U+0080..=U+009F`).
pub const fn is_c1(scalar: char) -> bool {
    matches!(scalar, '\u{0080}'..='\u{009F}')
}

/// The Windows-1252 and code page 850 readings for a C1 control character, or `None` for any
/// other scalar.
pub const fn readings(scalar: char) -> Option<CodePageReadings> {
    let (windows_1252, cp850) = match scalar {
        '\u{0080}' => (Some('\u{20AC}'), Some('\u{00C7}')),
        '\u{0081}' => (None, Some('\u{00FC}')),
        '\u{0082}' => (Some('\u{201A}'), Some('\u{00E9}')),
        '\u{0083}' => (Some('\u{0192}'), Some('\u{00E2}')),
        '\u{0084}' => (Some('\u{201E}'), Some('\u{00E4}')),
        '\u{0085}' => (Some('\u{2026}'), Some('\u{00E0}')),
        '\u{0086}' => (Some('\u{2020}'), Some('\u{00E5}')),
        '\u{0087}' => (Some('\u{2021}'), Some('\u{00E7}')),
        '\u{0088}' => (Some('\u{02C6}'), Some('\u{00EA}')),
        '\u{0089}' => (Some('\u{2030}'), Some('\u{00EB}')),
        '\u{008A}' => (Some('\u{0160}'), Some('\u{00E8}')),
        '\u{008B}' => (Some('\u{2039}'), Some('\u{00EF}')),
        '\u{008C}' => (Some('\u{0152}'), Some('\u{00EE}')),
        '\u{008D}' => (None, Some('\u{00EC}')),
        '\u{008E}' => (Some('\u{017D}'), Some('\u{00C4}')),
        '\u{008F}' => (None, Some('\u{00C5}')),
        '\u{0090}' => (None, Some('\u{00C9}')),
        '\u{0091}' => (Some('\u{2018}'), Some('\u{00E6}')),
        '\u{0092}' => (Some('\u{2019}'), Some('\u{00C6}')),
        '\u{0093}' => (Some('\u{201C}'), Some('\u{00F4}')),
        '\u{0094}' => (Some('\u{201D}'), Some('\u{00F6}')),
        '\u{0095}' => (Some('\u{2022}'), Some('\u{00F2}')),
        '\u{0096}' => (Some('\u{2013}'), Some('\u{00FB}')),
        '\u{0097}' => (Some('\u{2014}'), Some('\u{00F9}')),
        '\u{0098}' => (Some('\u{02DC}'), Some('\u{00FF}')),
        '\u{0099}' => (Some('\u{2122}'), Some('\u{00D6}')),
        '\u{009A}' => (Some('\u{0161}'), Some('\u{00DC}')),
        '\u{009B}' => (Some('\u{203A}'), Some('\u{00F8}')),
        '\u{009C}' => (Some('\u{0153}'), Some('\u{00A3}')),
        '\u{009D}' => (None, Some('\u{00D8}')),
        '\u{009E}' => (Some('\u{017E}'), Some('\u{00D7}')),
        '\u{009F}' => (Some('\u{0178}'), Some('\u{0192}')),
        _ => return None,
    };
    Some(CodePageReadings {
        windows_1252,
        cp850,
    })
}

/// Write a plain-ASCII description of `scalar`'s readings in Windows-1252 and code page 850,
/// using `U+XXXX NAME` labels rather than raw non-ASCII characters.
pub fn write_reading(
    out: &mut (impl Write + ?Sized),
    edition: Edition,
    scalar: char,
) -> fmt::Result {
    let Some(reading) = readings(scalar) else {
        return Ok(());
    };
    write!(out, "U+{:04X} is ", u32::from(scalar))?;
    match reading.windows_1252 {
        Some(ch) => write!(out, "{} in Windows-1252", scalar_label(edition, ch))?,
        None => out.write_str("unassigned in Windows-1252")?,
    }
    out.write_str(" and ")?;
    match reading.cp850 {
        Some(ch) => write!(out, "{} in code page 850", scalar_label(edition, ch)),
        None => out.write_str("unassigned in code page 850"),
    }
}

/// The plain-ASCII description of `scalar`'s readings in Windows-1252 and code page 850, or
/// `None` for a scalar outside `U+0080..=U+009F`.
pub fn format_reading(edition: Edition, scalar: char) -> Option<String> {
    let _ = readings(scalar)?;
    let mut out = String::new();
    let _ = write_reading(&mut out, edition, scalar);
    Some(out)
}
