//! Unicode character name lookup and algorithmic name generation.

use std::borrow::Cow;
use std::fmt;

use crate::{EditionBackend, ScalarClasses};

/// Classification of a Unicode scalar value's name under an [`Edition`](crate::Edition).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScalarName {
    /// Formal Unicode character name (from `UnicodeData.txt` or algorithmic derivation).
    Formal(Cow<'static, str>),
    /// Control character (`General_Category = Cc`) with its Unicode 1.0 name when defined.
    Control(Option<Cow<'static, str>>),
    /// Private-use scalar (`General_Category = Co`).
    PrivateUse,
    /// Noncharacter code point (`Noncharacter_Code_Point`).
    Noncharacter,
    /// Unassigned scalar (`General_Category = Cn`, excluding noncharacters).
    Unassigned,
    /// Assigned scalar whose name is unavailable (for example when `scalar-names` is disabled).
    Unavailable,
}

#[cfg(feature = "scalar-names")]
pub(crate) struct CompressedNames {
    pub algo_hex_prefixes: &'static [(u32, u32, &'static str)],
    pub tangut_component_ranges: &'static [(u32, u32, u32)],
    pub group_size: usize,
    pub one_byte_count: usize,
    pub dict_bytes: &'static [u8],
    pub dict_offsets: &'static [u16],
    pub runs: &'static [(u32, u32, u16)],
    pub block_offsets: &'static [u32],
    pub stream: &'static [u8],
}

#[cfg(all(feature = "edition-u18", feature = "scalar-names"))]
pub(crate) static U18_COMPRESSED_NAMES: CompressedNames = CompressedNames {
    algo_hex_prefixes: crate::generated_scalar_names::ALGO_HEX_PREFIXES,
    tangut_component_ranges: crate::generated_scalar_names::TANGUT_COMPONENT_RANGES,
    group_size: crate::generated_scalar_names::NAME_GROUP_SIZE,
    one_byte_count: crate::generated_scalar_names::NAME_ONE_BYTE_COUNT,
    dict_bytes: crate::generated_scalar_names::NAME_DICT_BYTES,
    dict_offsets: crate::generated_scalar_names::NAME_DICT_OFFSETS,
    runs: crate::generated_scalar_names::NAME_RUNS,
    block_offsets: crate::generated_scalar_names::NAME_BLOCK_OFFSETS,
    stream: crate::generated_scalar_names::NAME_STREAM,
};

pub(crate) fn scalar_name_in(backend: &EditionBackend, scalar: char) -> Option<Cow<'static, str>> {
    let mut name = String::new();
    match write_scalar_name_in(backend, scalar, &mut name) {
        Ok(true) => Some(Cow::Owned(name)),
        Ok(false) | Err(fmt::Error) => None,
    }
}

/// Write the name `scalar_name_in` gives to `out`, allocating nothing itself. Returns whether
/// `scalar` has one.
pub(crate) fn write_scalar_name_in(
    backend: &EditionBackend,
    scalar: char,
    out: &mut (impl fmt::Write + ?Sized),
) -> Result<bool, fmt::Error> {
    let cp = u32::from(scalar);
    if write_prefix_hex_name(backend.scalar_name_prefixes, cp, out)? {
        return Ok(true);
    }
    if backend.has_hangul_names && write_hangul_syllable_name(scalar, out)? {
        return Ok(true);
    }
    #[cfg(feature = "scalar-names")]
    if let Some(tables) = backend.compressed_names {
        if write_prefix_hex_name(tables.algo_hex_prefixes, cp, out)?
            || write_tangut_component_name(tables.tangut_component_ranges, cp, out)?
        {
            return Ok(true);
        }
        if let Some((buf, len)) = decode_compressed(tables, cp) {
            let name = buf
                .get(..len)
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .ok_or(fmt::Error)?;
            out.write_str(name)?;
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn classify_scalar_name_in(backend: &EditionBackend, scalar: char) -> ScalarName {
    let bits = backend.common_props.lookup(scalar) & 0x1FFF;
    let classes = ScalarClasses(u16::try_from(bits).unwrap_or(0));
    if classes.contains(ScalarClasses::CC) {
        return ScalarName::Control(scalar_name_in(backend, scalar));
    }
    if classes.contains(ScalarClasses::CO) {
        return ScalarName::PrivateUse;
    }
    if classes.contains(ScalarClasses::NONCHARACTER) {
        return ScalarName::Noncharacter;
    }
    if classes.contains(ScalarClasses::CN) {
        return ScalarName::Unassigned;
    }
    if let Some(name) = scalar_name_in(backend, scalar) {
        ScalarName::Formal(name)
    } else {
        ScalarName::Unavailable
    }
}

pub(crate) fn scalar_display_name_in(
    backend: &EditionBackend,
    scalar: char,
) -> Option<Cow<'static, str>> {
    if let Some(name) = scalar_name_in(backend, scalar) {
        return Some(name);
    }
    category_label(backend, scalar).map(Cow::Borrowed)
}

/// Write the name `scalar_display_name_in` gives to `out`, allocating nothing itself. Returns
/// whether `scalar` has one.
pub(crate) fn write_scalar_display_name_in(
    backend: &EditionBackend,
    scalar: char,
    out: &mut (impl fmt::Write + ?Sized),
) -> Result<bool, fmt::Error> {
    if write_scalar_name_in(backend, scalar, out)? {
        return Ok(true);
    }
    match category_label(backend, scalar) {
        Some(label) => out.write_str(label).map(|()| true),
        None => Ok(false),
    }
}

/// The label of a scalar with no formal name: `CONTROL`, `PRIVATE USE`, `NONCHARACTER` or
/// `UNASSIGNED`.
fn category_label(backend: &EditionBackend, scalar: char) -> Option<&'static str> {
    let bits = backend.common_props.lookup(scalar) & 0x1FFF;
    let classes = ScalarClasses(u16::try_from(bits).unwrap_or(0));
    if classes.contains(ScalarClasses::CC) {
        Some("CONTROL")
    } else if classes.contains(ScalarClasses::CO) {
        Some("PRIVATE USE")
    } else if classes.contains(ScalarClasses::NONCHARACTER) {
        Some("NONCHARACTER")
    } else if classes.contains(ScalarClasses::CN) {
        Some("UNASSIGNED")
    } else {
        None
    }
}

fn write_prefix_hex_name(
    ranges: &[(u32, u32, &'static str)],
    cp: u32,
    out: &mut (impl fmt::Write + ?Sized),
) -> Result<bool, fmt::Error> {
    let next = ranges.partition_point(|&(start, _, _)| start <= cp);
    match next.checked_sub(1).and_then(|i| ranges.get(i)) {
        Some(&(_, end, prefix)) if cp <= end => write!(out, "{prefix}{cp:04X}").map(|()| true),
        _ => Ok(false),
    }
}

#[cfg(feature = "scalar-names")]
fn write_tangut_component_name(
    ranges: &[(u32, u32, u32)],
    cp: u32,
    out: &mut (impl fmt::Write + ?Sized),
) -> Result<bool, fmt::Error> {
    let next = ranges.partition_point(|&(start, _, _)| start <= cp);
    match next.checked_sub(1).and_then(|i| ranges.get(i)) {
        Some(&(start, end, base)) if cp <= end => {
            let index = base.checked_add(cp - start).ok_or(fmt::Error)?;
            write!(out, "TANGUT COMPONENT-{index:03}").map(|()| true)
        }
        _ => Ok(false),
    }
}

/// Unicode 18, section 3.12: Hangul Syllable Name Generation.
pub fn hangul_syllable_name(scalar: char) -> Option<String> {
    let mut name = String::new();
    match write_hangul_syllable_name(scalar, &mut name) {
        Ok(true) => Some(name),
        Ok(false) | Err(fmt::Error) => None,
    }
}

fn write_hangul_syllable_name(
    scalar: char,
    out: &mut (impl fmt::Write + ?Sized),
) -> Result<bool, fmt::Error> {
    const LEAD: [&str; 19] = [
        "G", "GG", "N", "D", "DD", "R", "M", "B", "BB", "S", "SS", "", "J", "JJ", "C", "K", "T",
        "P", "H",
    ];
    const VOWEL: [&str; 21] = [
        "A", "AE", "YA", "YAE", "EO", "E", "YEO", "YE", "O", "WA", "WAE", "OE", "YO", "U", "WEO",
        "WE", "WI", "YU", "EU", "YI", "I",
    ];
    const TRAIL: [&str; 28] = [
        "", "G", "GG", "GS", "N", "NJ", "NH", "D", "L", "LG", "LM", "LB", "LS", "LT", "LP", "LH",
        "M", "B", "BS", "S", "SS", "NG", "J", "C", "K", "T", "P", "H",
    ];
    let cp = u32::from(scalar);
    if !(0xAC00..=0xD7A3).contains(&cp) {
        return Ok(false);
    }
    let syllable = usize::try_from(cp - 0xAC00).map_err(|_| fmt::Error)?;
    let (Some(lead), Some(vowel), Some(trail)) = (
        LEAD.get(syllable / (21 * 28)),
        VOWEL.get((syllable / 28) % 21),
        TRAIL.get(syllable % 28),
    ) else {
        return Err(fmt::Error);
    };
    write!(out, "HANGUL SYLLABLE {lead}{vowel}{trail}").map(|()| true)
}

#[cfg(feature = "scalar-names")]
const fn decode_lcp_tag(b: u8) -> Option<usize> {
    if b >= 0x5D && b <= 0x68 {
        Some((b - 0x5D) as usize)
    } else {
        None
    }
}

#[cfg(feature = "scalar-names")]
const fn decode_one_byte_tag(b: u8) -> Option<usize> {
    match b {
        0x69..=0x7E => Some((b - 0x69) as usize),
        0x5B => Some(22),
        0x3A..=0x3C => Some(23 + (b - 0x3A) as usize),
        _ => None,
    }
}

#[cfg(feature = "scalar-names")]
const fn decode_two_byte_prefix(b: u8) -> Option<usize> {
    match b {
        0x21 => Some(0),
        0x23..=0x27 => Some(1 + (b - 0x23) as usize),
        0x2A..=0x2C => Some(6 + (b - 0x2A) as usize),
        0x2E..=0x2F => Some(9 + (b - 0x2E) as usize),
        0x3D..=0x40 => Some(11 + (b - 0x3D) as usize),
        _ => None,
    }
}

#[cfg(feature = "scalar-names")]
const fn printable_index(b: u8) -> Option<usize> {
    match b {
        0x21 => Some(0),
        0x23..=0x5B => Some((b - 0x22) as usize),
        0x5D..=0x7E => Some((b - 0x23) as usize),
        _ => None,
    }
}

#[cfg(feature = "scalar-names")]
const fn is_literal_char(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'-' | b'0'..=b'9' | b'A'..=b'Z')
}

#[cfg(feature = "scalar-names")]
fn dict_word(tables: &CompressedNames, tid: usize) -> Option<&'static [u8]> {
    let start = usize::from(*tables.dict_offsets.get(tid)?);
    let end = usize::from(*tables.dict_offsets.get(tid.checked_add(1)?)?);
    tables.dict_bytes.get(start..end)
}

/// The name of `cp` from the compressed tables, decoded into a buffer longer than any name.
#[cfg(feature = "scalar-names")]
fn decode_compressed(tables: &CompressedNames, cp: u32) -> Option<([u8; 128], usize)> {
    let next = tables.runs.partition_point(|&(start, _, _)| start <= cp);
    let &(start, end, base) = next.checked_sub(1).and_then(|i| tables.runs.get(i))?;
    if cp > end {
        return None;
    }
    let offset_in_run = usize::try_from(cp - start).ok()?;
    let id = usize::from(base).checked_add(offset_in_run)?;
    let block_idx = id / tables.group_size;
    let in_block = id % tables.group_size;
    let block_start = usize::try_from(*tables.block_offsets.get(block_idx)?).ok()?;
    let block_end = usize::try_from(*tables.block_offsets.get(block_idx.checked_add(1)?)?).ok()?;
    let mut slice = tables.stream.get(block_start..block_end)?;

    let mut buf = [0u8; 128];
    let mut len = 0usize;
    let mut word_ends = [0usize; 16];
    let mut word_count = 0usize;

    for entry_idx in 0..=in_block {
        if entry_idx > 0 {
            let (&tag, rest) = slice.split_first()?;
            slice = rest;
            let lcp = decode_lcp_tag(tag)?;
            if lcp == 0 {
                len = 0;
                word_count = 0;
            } else {
                let prev_end = *word_ends.get(lcp - 1)?;
                len = prev_end;
                word_count = lcp;
            }
        }
        while let Some((&b, rest)) = slice.split_first() {
            if decode_lcp_tag(b).is_some() {
                break;
            }
            if b == b' ' {
                slice = rest;
                continue;
            }
            if word_count > 0 {
                let slot = buf.get_mut(len)?;
                *slot = b' ';
                len = len.checked_add(1)?;
            }
            if let Some(tid) = decode_one_byte_tag(b) {
                slice = rest;
                let word = dict_word(tables, tid)?;
                let end_len = len.checked_add(word.len())?;
                let dst = buf.get_mut(len..end_len)?;
                dst.copy_from_slice(word);
                len = end_len;
            } else if let Some(pfx) = decode_two_byte_prefix(b) {
                let (&b2, after_two) = rest.split_first()?;
                slice = after_two;
                let lo = printable_index(b2)?;
                let tid = tables
                    .one_byte_count
                    .checked_add(pfx.checked_mul(92)?.checked_add(lo)?)?;
                let word = dict_word(tables, tid)?;
                let end_len = len.checked_add(word.len())?;
                let dst = buf.get_mut(len..end_len)?;
                dst.copy_from_slice(word);
                len = end_len;
            } else {
                let lit_len = slice.iter().take_while(|&&ch| is_literal_char(ch)).count();
                if lit_len == 0 {
                    return None;
                }
                let (word, after_lit) = slice.split_at_checked(lit_len)?;
                slice = after_lit;
                let end_len = len.checked_add(word.len())?;
                let dst = buf.get_mut(len..end_len)?;
                dst.copy_from_slice(word);
                len = end_len;
            }
            let end_slot = word_ends.get_mut(word_count)?;
            *end_slot = len;
            word_count = word_count.checked_add(1)?;
        }
    }

    Some((buf, len))
}

#[cfg(all(test, feature = "edition-u18"))]
mod tests {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use std::collections::BTreeMap;

    use crate::{Edition, ScalarClasses, ScalarName};

    const UNICODE_DATA: &str = include_str!("../tools/ucd-18.0.0/UnicodeData.txt");

    #[test]
    fn written_display_names_equal_the_allocated_ones() {
        let edition = Edition::U18_0_2026;
        let mut written = String::new();
        for scalar in (0..=0x10_FFFFu32).filter_map(char::from_u32) {
            written.clear();
            let found = edition
                .write_scalar_display_name(scalar, &mut written)
                .unwrap();
            assert_eq!(
                found.then_some(written.as_str()),
                edition.scalar_display_name(scalar).as_deref(),
                "{scalar:?}"
            );
        }
    }

    #[test]
    fn exhaustive_scalar_names_match_unicode_data_for_all_scalars() {
        let edition = Edition::U18_0_2026;
        assert_eq!(edition.has_scalar_names(), cfg!(feature = "scalar-names"));

        let mut expected_names = BTreeMap::<u32, (String, bool)>::new();
        let mut range_first: Option<u32> = None;

        for line in UNICODE_DATA.lines() {
            if line.is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split(';').collect();
            let cp = u32::from_str_radix(fields.first().unwrap(), 16).unwrap();
            let raw_name = *fields.get(1).unwrap();
            let category = *fields.get(2).unwrap();
            let unicode1_name = *fields.get(10).unwrap();

            if raw_name.ends_with(", First>") {
                range_first = Some(cp);
                continue;
            }
            let start = range_first.take().unwrap_or(cp);
            if raw_name.ends_with(", Last>") {
                let prefix = if raw_name.starts_with("<CJK Ideograph") {
                    Some("CJK UNIFIED IDEOGRAPH-")
                } else if raw_name.starts_with("<Tangut Ideograph") {
                    Some("TANGUT IDEOGRAPH-")
                } else if raw_name == "<Jurchen Character, Last>" {
                    Some("JURCHEN CHARACTER-")
                } else if raw_name == "<Seal Character, Last>" {
                    Some("SMALL SEAL CHARACTER-")
                } else {
                    None
                };
                if let Some(pfx) = prefix {
                    for v in start..=cp {
                        expected_names.insert(v, (format!("{pfx}{v:04X}"), true));
                    }
                } else if raw_name == "<Hangul Syllable, Last>" {
                    for v in start..=cp {
                        let ch = char::from_u32(v).unwrap();
                        let hname = super::hangul_syllable_name(ch).unwrap();
                        expected_names.insert(v, (hname, true));
                    }
                }
                continue;
            }

            if raw_name == "<control>" {
                assert_eq!(category, "Cc");
                if !unicode1_name.is_empty() {
                    expected_names.insert(cp, (unicode1_name.to_owned(), false));
                }
            } else if !raw_name.starts_with('<') {
                expected_names.insert(cp, (raw_name.to_owned(), false));
            }
        }

        let mut total_scalars = 0usize;
        for cp in 0u32..=0x10FFFF {
            let Some(scalar) = char::from_u32(cp) else {
                continue;
            };
            total_scalars += 1;

            let expected = expected_names.get(&cp);
            let actual = edition.scalar_name(scalar);
            let classes = edition.scalar_classes(scalar);

            if cfg!(feature = "scalar-names") {
                assert_eq!(
                    actual.as_deref(),
                    expected.map(|(n, _)| n.as_str()),
                    "U+{cp:04X}"
                );
            } else {
                let algo_only = expected.and_then(|(n, is_algo)| is_algo.then_some(n.as_str()));
                assert_eq!(actual.as_deref(), algo_only, "U+{cp:04X} (no scalar-names)");
            }

            let classified = edition.classify_scalar_name(scalar);
            let display = edition.scalar_display_name(scalar);
            if classes.contains(ScalarClasses::CC) {
                assert_eq!(classified, ScalarName::Control(actual.clone()));
                assert_eq!(
                    display.as_deref(),
                    Some(actual.as_deref().unwrap_or("CONTROL"))
                );
            } else if classes.contains(ScalarClasses::CO) {
                assert_eq!(classified, ScalarName::PrivateUse);
                assert_eq!(display.as_deref(), Some("PRIVATE USE"));
            } else if classes.contains(ScalarClasses::NONCHARACTER) {
                assert_eq!(classified, ScalarName::Noncharacter);
                assert_eq!(display.as_deref(), Some("NONCHARACTER"));
            } else if classes.contains(ScalarClasses::CN) {
                assert_eq!(classified, ScalarName::Unassigned);
                assert_eq!(display.as_deref(), Some("UNASSIGNED"));
            } else if cfg!(feature = "scalar-names") || expected.is_some_and(|(_, a)| *a) {
                assert_eq!(classified, ScalarName::Formal(actual.clone().unwrap()));
                assert_eq!(display.as_deref(), Some(actual.as_deref().unwrap()));
            } else {
                assert_eq!(classified, ScalarName::Unavailable);
                assert_eq!(display, None);
            }
        }
        assert_eq!(total_scalars, 1_112_064);
    }
}
