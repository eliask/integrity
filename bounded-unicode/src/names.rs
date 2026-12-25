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
    pub sym_counts: &'static [u8],
    pub sym_symbols: &'static [u8],
    pub dist_counts: &'static [u8],
    pub dist_symbols: &'static [u8],
    pub runs: &'static [(u32, u16, u16)],
    pub block_offsets: &'static [u32],
    pub stream: &'static [u8],
}

#[cfg(all(feature = "edition-u18", feature = "scalar-names"))]
pub(crate) static U18_COMPRESSED_NAMES: CompressedNames = CompressedNames {
    algo_hex_prefixes: crate::generated_scalar_names::ALGO_HEX_PREFIXES,
    tangut_component_ranges: crate::generated_scalar_names::TANGUT_COMPONENT_RANGES,
    group_size: crate::generated_scalar_names::NAME_GROUP_SIZE,
    sym_counts: crate::generated_scalar_names::NAME_SYM_COUNTS,
    sym_symbols: crate::generated_scalar_names::NAME_SYM_SYMBOLS,
    dist_counts: crate::generated_scalar_names::NAME_DIST_COUNTS,
    dist_symbols: crate::generated_scalar_names::NAME_DIST_SYMBOLS,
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
const NAME_LCP_COUNT: u8 = 12;
#[cfg(feature = "scalar-names")]
const NAME_EOB_SYM: u8 = 12;
#[cfg(feature = "scalar-names")]
const NAME_LIT_BASE: u8 = 13;
#[cfg(feature = "scalar-names")]
const NAME_MATCH_BASE: u8 = 53;
#[cfg(feature = "scalar-names")]
const NAME_LIT_BYTES: &[u8; 40] = b" ()-0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
#[cfg(feature = "scalar-names")]
const NAME_WINDOW_SIZE: usize = 2048;
#[cfg(feature = "scalar-names")]
const NAME_WINDOW_MASK: usize = NAME_WINDOW_SIZE - 1;

#[cfg(feature = "scalar-names")]
struct BitReader<'a> {
    data: &'a [u8],
    buf: u32,
    bits: u32,
}

#[cfg(feature = "scalar-names")]
impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            buf: 0,
            bits: 0,
        }
    }

    fn refill(&mut self) {
        while self.bits <= 24 {
            let Some((&byte, rest)) = self.data.split_first() else {
                break;
            };
            self.data = rest;
            self.buf = (self.buf << 8) | u32::from(byte);
            self.bits += 8;
        }
    }

    fn read_bits(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        self.refill();
        if self.bits < n {
            return None;
        }
        self.bits -= n;
        let val = self.buf >> self.bits;
        self.buf &= if self.bits == 0 {
            0
        } else {
            (1u32 << self.bits) - 1
        };
        Some(val)
    }

    fn decode_huff(&mut self, counts: &[u8], symbols: &[u8]) -> Option<u8> {
        self.refill();
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for (len_idx, &count) in counts.iter().enumerate() {
            let len = u32::try_from(len_idx).ok()?.checked_add(1)?;
            if self.bits < len {
                self.refill();
                if self.bits < len {
                    return None;
                }
            }
            let bit = (self.buf >> (self.bits - len)) & 1;
            code = (code << 1) | bit;
            let c = u32::from(count);
            let next_first = first.checked_add(c)?;
            if code < next_first {
                let sym_idx = index.checked_add(usize::try_from(code - first).ok()?)?;
                self.bits -= len;
                self.buf &= if self.bits == 0 {
                    0
                } else {
                    (1u32 << self.bits) - 1
                };
                return symbols.get(sym_idx).copied();
            }
            index = index.checked_add(usize::from(count))?;
            first = next_first << 1;
        }
        None
    }
}

#[cfg(feature = "scalar-names")]
struct NameState {
    buf: [u8; 128],
    len: usize,
    word_ends: [usize; 16],
    word_count: usize,
    cur_word_open: bool,
    entry_idx: usize,
}

#[cfg(feature = "scalar-names")]
impl NameState {
    fn new() -> Self {
        Self {
            buf: [0u8; 128],
            len: 0,
            word_ends: [0usize; 16],
            word_count: 0,
            cur_word_open: false,
            entry_idx: 0,
        }
    }

    fn finish_word(&mut self) -> Option<()> {
        if self.cur_word_open {
            let slot = self.word_ends.get_mut(self.word_count)?;
            *slot = self.len;
            self.word_count = self.word_count.checked_add(1)?;
            self.cur_word_open = false;
        }
        Some(())
    }

    fn push_byte(&mut self, byte: u8) -> Option<()> {
        if byte == b' ' {
            return self.finish_word();
        }
        if !self.cur_word_open {
            if self.word_count > 0 {
                let space = self.buf.get_mut(self.len)?;
                *space = b' ';
                self.len = self.len.checked_add(1)?;
            }
            self.cur_word_open = true;
        }
        let slot = self.buf.get_mut(self.len)?;
        *slot = byte;
        self.len = self.len.checked_add(1)?;
        Some(())
    }

    fn start_next(&mut self, lcp: usize) -> Option<()> {
        self.finish_word()?;
        self.entry_idx = self.entry_idx.checked_add(1)?;
        if lcp == 0 {
            self.len = 0;
            self.word_count = 0;
        } else {
            self.len = *self.word_ends.get(lcp.checked_sub(1)?)?;
            self.word_count = lcp;
        }
        Some(())
    }
}

/// The name of `cp` from the compressed tables, decoded into a buffer longer than any name.
#[cfg(feature = "scalar-names")]
fn decode_compressed(tables: &CompressedNames, cp: u32) -> Option<([u8; 128], usize)> {
    let next = tables.runs.partition_point(|&(start, _, _)| start <= cp);
    let &(start, span_len, base) = next.checked_sub(1).and_then(|i| tables.runs.get(i))?;
    let end = start.checked_add(u32::from(span_len))?;
    if cp > end {
        return None;
    }
    let offset_in_run = usize::try_from(cp - start).ok()?;
    let id = usize::from(base).checked_add(offset_in_run)?;
    let block_idx = id / tables.group_size;
    let in_block = id % tables.group_size;
    let block_start = usize::try_from(*tables.block_offsets.get(block_idx)?).ok()?;
    let block_end = usize::try_from(*tables.block_offsets.get(block_idx.checked_add(1)?)?).ok()?;
    let slice = tables.stream.get(block_start..block_end)?;

    let mut reader = BitReader::new(slice);
    let mut ring = [0u8; NAME_WINDOW_SIZE];
    let mut rpos = 0usize;
    let mut state = NameState::new();

    loop {
        let sym = reader.decode_huff(tables.sym_counts, tables.sym_symbols)?;
        if sym == NAME_EOB_SYM {
            state.finish_word()?;
            return (state.entry_idx == in_block).then_some((state.buf, state.len));
        }
        if sym < NAME_LCP_COUNT {
            if state.entry_idx == in_block {
                state.finish_word()?;
                return Some((state.buf, state.len));
            }
            if let Some(slot) = ring.get_mut(rpos & NAME_WINDOW_MASK) {
                *slot = sym;
            }
            rpos = rpos.wrapping_add(1);
            state.start_next(usize::from(sym))?;
        } else if sym < NAME_MATCH_BASE {
            let ch = *NAME_LIT_BYTES.get(usize::from(sym - NAME_LIT_BASE))?;
            if let Some(slot) = ring.get_mut(rpos & NAME_WINDOW_MASK) {
                *slot = ch;
            }
            rpos = rpos.wrapping_add(1);
            state.push_byte(ch)?;
        } else {
            let mlen = 3usize.checked_add(usize::from(sym - NAME_MATCH_BASE))?;
            let bkt = reader.decode_huff(tables.dist_counts, tables.dist_symbols)?;
            let dist = if bkt < 4 {
                usize::from(bkt) + 1
            } else {
                let eb = u32::from(bkt / 2).checked_sub(1)?;
                let base = ((2usize + usize::from(bkt & 1)) << eb).checked_add(1)?;
                let extra = usize::try_from(reader.read_bits(eb)?).ok()?;
                base.checked_add(extra)?
            };
            if dist > rpos || dist > NAME_WINDOW_SIZE {
                return None;
            }
            for _ in 0..mlen {
                let ch = *ring.get(rpos.wrapping_sub(dist) & NAME_WINDOW_MASK)?;
                if let Some(slot) = ring.get_mut(rpos & NAME_WINDOW_MASK) {
                    *slot = ch;
                }
                rpos = rpos.wrapping_add(1);
                if ch < NAME_LCP_COUNT {
                    if state.entry_idx == in_block {
                        state.finish_word()?;
                        return Some((state.buf, state.len));
                    }
                    state.start_next(usize::from(ch))?;
                } else {
                    state.push_byte(ch)?;
                }
            }
        }
    }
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
