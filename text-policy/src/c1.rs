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

/// Exact table for `0x80..=0x9F` in Windows-1252 and code page 850.
const TABLE: [(Option<char>, Option<char>); 32] = [
    (Some('\u{20AC}'), Some('\u{00C7}')), // 0x80
    (None, Some('\u{00FC}')),             // 0x81
    (Some('\u{201A}'), Some('\u{00E9}')), // 0x82
    (Some('\u{0192}'), Some('\u{00E2}')), // 0x83
    (Some('\u{201E}'), Some('\u{00E4}')), // 0x84
    (Some('\u{2026}'), Some('\u{00E0}')), // 0x85
    (Some('\u{2020}'), Some('\u{00E5}')), // 0x86
    (Some('\u{2021}'), Some('\u{00E7}')), // 0x87
    (Some('\u{02C6}'), Some('\u{00EA}')), // 0x88
    (Some('\u{2030}'), Some('\u{00EB}')), // 0x89
    (Some('\u{0160}'), Some('\u{00E8}')), // 0x8A
    (Some('\u{2039}'), Some('\u{00EF}')), // 0x8B
    (Some('\u{0152}'), Some('\u{00EE}')), // 0x8C
    (None, Some('\u{00EC}')),             // 0x8D
    (Some('\u{017D}'), Some('\u{00C4}')), // 0x8E
    (None, Some('\u{00C5}')),             // 0x8F
    (None, Some('\u{00C9}')),             // 0x90
    (Some('\u{2018}'), Some('\u{00E6}')), // 0x91
    (Some('\u{2019}'), Some('\u{00C6}')), // 0x92
    (Some('\u{201C}'), Some('\u{00F4}')), // 0x93
    (Some('\u{201D}'), Some('\u{00F6}')), // 0x94
    (Some('\u{2022}'), Some('\u{00F2}')), // 0x95
    (Some('\u{2013}'), Some('\u{00FB}')), // 0x96
    (Some('\u{2014}'), Some('\u{00F9}')), // 0x97
    (Some('\u{02DC}'), Some('\u{00FF}')), // 0x98
    (Some('\u{2122}'), Some('\u{00D6}')), // 0x99
    (Some('\u{0161}'), Some('\u{00DC}')), // 0x9A
    (Some('\u{203A}'), Some('\u{00F8}')), // 0x9B
    (Some('\u{0153}'), Some('\u{00A3}')), // 0x9C
    (None, Some('\u{00D8}')),             // 0x9D
    (Some('\u{017E}'), Some('\u{00D7}')), // 0x9E
    (Some('\u{0178}'), Some('\u{0192}')), // 0x9F
];

/// Whether `scalar` is a C1 control character (`U+0080..=U+009F`).
pub const fn is_c1(scalar: char) -> bool {
    matches!(scalar, '\u{0080}'..='\u{009F}')
}

/// The Windows-1252 and code page 850 readings for a C1 control character, or `None` for any
/// other scalar.
pub const fn readings(scalar: char) -> Option<CodePageReadings> {
    let code = scalar as u32;
    if code < 0x80 || code > 0x9F {
        return None;
    }
    let (windows_1252, cp850) = TABLE[(code - 0x80) as usize];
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
