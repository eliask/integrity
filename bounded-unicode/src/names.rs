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
    pub sym_lut: HuffmanLut,
    pub dist_counts: &'static [u8],
    pub dist_symbols: &'static [u8],
    pub dist_lut: HuffmanLut,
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
    sym_lut: huffman_lut(
        crate::generated_scalar_names::NAME_SYM_COUNTS,
        crate::generated_scalar_names::NAME_SYM_SYMBOLS,
    ),
    dist_counts: crate::generated_scalar_names::NAME_DIST_COUNTS,
    dist_symbols: crate::generated_scalar_names::NAME_DIST_SYMBOLS,
    dist_lut: huffman_lut(
        crate::generated_scalar_names::NAME_DIST_COUNTS,
        crate::generated_scalar_names::NAME_DIST_SYMBOLS,
    ),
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
/// The most names in a block of any edition's table, which `generate_properties.py` checks.
#[cfg(feature = "scalar-names")]
const NAME_MAX_GROUP: usize = 64;
/// The most bytes a block's front-coded names take in any edition's table, which
/// `generate_properties.py` checks.
#[cfg(feature = "scalar-names")]
const NAME_MAX_BLOCK_BYTES: usize = 3072;
/// Bits of the stream one table lookup decodes: a code no longer is found at once.
#[cfg(feature = "scalar-names")]
const NAME_LUT_BITS: u32 = 10;

/// The decoding table of a canonical Huffman code; see [`huffman_lut`].
#[cfg(feature = "scalar-names")]
pub(crate) type HuffmanLut = [u16; 1 << NAME_LUT_BITS];

/// The decoding table of the canonical Huffman code with `counts[n]` codes of length `n + 1`
/// for `symbols`, in code order: entry `p` is `symbol | length << 8` for the code that the
/// `NAME_LUT_BITS`-bit prefix `p` of the stream starts with, or 0 when that code is longer.
#[cfg(feature = "scalar-names")]
#[cfg_attr(not(feature = "edition-u18"), allow(dead_code))] // Only an edition's names table calls it.
#[allow(clippy::indexing_slicing, clippy::cast_possible_truncation)] // Compile time; `len <= 10`.
pub(crate) const fn huffman_lut(counts: &[u8], symbols: &[u8]) -> HuffmanLut {
    let mut lut = [0u16; 1 << NAME_LUT_BITS];
    let mut code = 0usize;
    let mut index = 0usize;
    let mut len = 1usize;
    while len <= counts.len() && len <= NAME_LUT_BITS as usize {
        let shift = NAME_LUT_BITS as usize - len;
        let mut left = counts[len - 1];
        while left > 0 {
            let entry = symbols[index] as u16 | (len as u16) << 8;
            let mut prefix = code << shift;
            while prefix < (code + 1) << shift {
                lut[prefix] = entry;
                prefix += 1;
            }
            code += 1;
            index += 1;
            left -= 1;
        }
        code <<= 1;
        len += 1;
    }
    lut
}

/// A block's bits, most significant first, with the next unread ones at the top of `buf`.
#[cfg(feature = "scalar-names")]
struct Bits<'a> {
    data: &'a [u8],
    buf: u64,
    bits: u32,
}

#[cfg(feature = "scalar-names")]
impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            buf: 0,
            bits: 0,
        }
    }

    /// Buffer more than 32 bits, or the rest of the block; past its end the buffer reads as
    /// zero bits, which [`Bits::consume`] refuses.
    #[inline(always)]
    fn refill(&mut self) {
        if self.bits > 32 {
            return;
        }
        if let Some((word, rest)) = self.data.split_first_chunk::<4>() {
            self.buf |= u64::from(u32::from_be_bytes(*word)) << (32 - self.bits);
            self.bits += 32;
            self.data = rest;
            return;
        }
        while let Some((&byte, rest)) = self.data.split_first() {
            self.buf |= u64::from(byte) << (56 - self.bits);
            self.bits += 8;
            self.data = rest;
        }
    }

    /// The next `n` bits, `1 <= n <= 32`, without consuming them.
    fn peek(&self, n: u32) -> u32 {
        u32::try_from(self.buf >> (64 - n)).unwrap_or(0)
    }

    fn consume(&mut self, n: u32) -> Option<()> {
        self.bits = self.bits.checked_sub(n)?;
        self.buf <<= n;
        Some(())
    }

    #[inline(always)]
    fn read_bits(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        self.refill();
        let value = self.peek(n);
        self.consume(n)?;
        Some(value)
    }

    /// The next symbol of the canonical Huffman code that `lut`, `counts` and `symbols` give.
    #[inline(always)]
    fn symbol(&mut self, lut: &HuffmanLut, counts: &[u8], symbols: &[u8]) -> Option<u8> {
        self.refill();
        let entry = *lut.get(usize::try_from(self.peek(NAME_LUT_BITS)).ok()?)?;
        if entry == 0 {
            return self.long_symbol(counts, symbols);
        }
        self.consume(u32::from(entry >> 8))?;
        u8::try_from(entry & 0xFF).ok()
    }

    /// A symbol whose code is longer than the table: compare the stream's first `len` bits with
    /// the first code of each length.
    #[cold]
    fn long_symbol(&mut self, counts: &[u8], symbols: &[u8]) -> Option<u8> {
        let mut first = 0u32;
        let mut index = 0usize;
        for (len, &count) in (1u32..=32).zip(counts) {
            let code = self.peek(len);
            let offset = code.checked_sub(first)?;
            if offset < u32::from(count) {
                self.consume(len)?;
                return symbols
                    .get(index.checked_add(usize::try_from(offset).ok()?)?)
                    .copied();
            }
            index = index.checked_add(usize::from(count))?;
            first = first.checked_add(u32::from(count))? << 1;
        }
        None
    }
}

/// Where the first byte below `NAME_LCP_COUNT` is in `bytes`, all below 0x80 as a block's
/// front-coded bytes are, eight bytes at a time.
#[cfg(feature = "scalar-names")]
fn first_name_start(bytes: &[u8]) -> Option<usize> {
    const ONES: u64 = u64::from_le_bytes([1; 8]);
    let mut words = bytes.chunks_exact(8);
    let mut offset = 0usize;
    for word in &mut words {
        let word = u64::from_le_bytes(word.try_into().ok()?);
        // Each byte below the limit sets its high bit, and so does no byte before the first one:
        // a borrow only carries upward.
        let below = word.wrapping_sub(ONES * u64::from(NAME_LCP_COUNT)) & !word & (ONES << 7);
        if below != 0 {
            return offset.checked_add(usize::try_from(below.trailing_zeros() / 8).ok()?);
        }
        offset += 8;
    }
    let rest = words.remainder();
    let found = rest.iter().position(|&byte| byte < NAME_LCP_COUNT)?;
    offset.checked_add(found)
}

/// The name of `cp` from the compressed tables, decoded into a buffer longer than any name.
///
/// A block's names are front coded by words: after the first, each starts with a byte below
/// `NAME_LCP_COUNT` that says how many leading words it shares with the name before it, and
/// then has the rest of its words. That byte stream is LZ77 compressed within the block and
/// Huffman coded. The block is decoded up to the end of the wanted name, recording where each
/// name starts; the name is then assembled by walking back through the names its words come
/// from.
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
    let wanted = id % tables.group_size;
    let block_start = usize::try_from(*tables.block_offsets.get(block_idx)?).ok()?;
    let block_end = usize::try_from(*tables.block_offsets.get(block_idx.checked_add(1)?)?).ok()?;
    let mut bits = Bits::new(tables.stream.get(block_start..block_end)?);

    // The front-coded bytes up to the end of the wanted name, and where each name's leading byte
    // is (`starts[0]` is unused: the first name has none).
    let mut raw = [0u8; NAME_MAX_BLOCK_BYTES];
    let mut len = 0usize;
    let mut starts = [0u16; NAME_MAX_GROUP];
    let mut entry = 0usize;
    'decode: loop {
        let sym = bits.symbol(&tables.sym_lut, tables.sym_counts, tables.sym_symbols)?;
        if sym == NAME_EOB_SYM {
            if entry != wanted {
                return None;
            }
            break;
        }
        if sym < NAME_MATCH_BASE {
            let byte = if sym < NAME_LCP_COUNT {
                if entry == wanted {
                    break;
                }
                entry += 1;
                *starts.get_mut(entry)? = u16::try_from(len).ok()?;
                sym
            } else {
                *NAME_LIT_BYTES.get(usize::from(sym - NAME_LIT_BASE))?
            };
            *raw.get_mut(len)? = byte;
            len += 1;
            continue;
        }
        let count = 3usize.checked_add(usize::from(sym - NAME_MATCH_BASE))?;
        let bucket = bits.symbol(&tables.dist_lut, tables.dist_counts, tables.dist_symbols)?;
        let dist = if bucket < 4 {
            usize::from(bucket) + 1
        } else {
            let extra_bits = u32::from(bucket / 2).checked_sub(1)?;
            let base = ((2usize + usize::from(bucket & 1)) << extra_bits).checked_add(1)?;
            let extra = usize::try_from(bits.read_bits(extra_bits)?).ok()?;
            base.checked_add(extra)?
        };
        let from = len.checked_sub(dist)?;
        let to = len.checked_add(count)?;
        if dist >= count {
            let (done, rest) = raw.split_at_mut_checked(len)?;
            rest.get_mut(..count)?
                .copy_from_slice(done.get(from..from.checked_add(count)?)?);
        } else {
            // A match longer than its distance repeats the bytes it has just written.
            for at in len..to {
                *raw.get_mut(at)? = *raw.get(at - dist)?;
            }
        }
        // A copied byte below `NAME_LCP_COUNT` starts the next name.
        while let Some(offset) = first_name_start(raw.get(len..to)?) {
            let at = len.checked_add(offset)?;
            if entry == wanted {
                len = at;
                break 'decode;
            }
            entry += 1;
            *starts.get_mut(entry)? = u16::try_from(at).ok()?;
            len = at.checked_add(1)?;
        }
        len = to;
    }

    // The wanted name's words: the leading ones it shares with the name before it, which come
    // from that name's own bytes or further back, then its own. Walk back collecting each name's
    // contribution until no shared words are left, then write them in order.
    let mut pieces = [(0usize, 0usize); 16];
    let mut piece_count = 0usize;
    let mut needed = usize::MAX;
    let mut at = wanted;
    let mut end = len;
    loop {
        let (shared, begin) = if at == 0 {
            (0, 0)
        } else {
            let start = usize::from(*starts.get(at)?);
            (usize::from(*raw.get(start)?), start.checked_add(1)?)
        };
        if needed > shared {
            // This name's own words: all of them for the wanted name, else the first
            // `needed - shared` of them, which end at the space after the last one.
            let own = raw.get(begin..end)?;
            let take = own
                .iter()
                .enumerate()
                .filter(|&(_, &byte)| byte == b' ')
                .nth(needed - shared - 1)
                .map_or(own.len(), |(space, _)| space);
            if take > 0 {
                *pieces.get_mut(piece_count)? = (begin, begin.checked_add(take)?);
                piece_count += 1;
            }
            needed = shared;
        }
        if needed == 0 {
            break;
        }
        end = usize::from(*starts.get(at)?);
        at = at.checked_sub(1)?;
    }
    let mut name = [0u8; 128];
    let mut name_len = 0usize;
    for &(begin, end) in pieces.get(..piece_count)?.iter().rev() {
        if name_len > 0 {
            *name.get_mut(name_len)? = b' ';
            name_len += 1;
        }
        let piece = raw.get(begin..end)?;
        let next = name_len.checked_add(piece.len())?;
        name.get_mut(name_len..next)?.copy_from_slice(piece);
        name_len = next;
    }
    Some((name, name_len))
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
