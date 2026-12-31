use std::cmp::Ordering;
use std::fmt;

use crate::Edition;
use crate::accounting::Accounting;
use crate::editions::PolicyTables;
use crate::ids::{IndexSet, index_set_words};
use crate::matchers::Event;
use crate::matchers::context::{is_direction_mark, is_line_break};
use crate::matchers::core::{RuleMachine, RuleSink, ScalarFacts, SharedContext};
use crate::matchers::{
    direction_control_rule, is_hyphen_variant, is_soft_hyphen, space_variants_trigger,
    word_joiners_trigger,
};
use crate::policy::RuleTable;
use crate::range_value;
use crate::{Action, BuildError, Exhaustion, MatchKind, RuleId, UnknownId};
use bounded_unicode::{ScalarClasses, ScriptSet};

/// Maximum number of explicit scalar spans in one repertoire.
pub const MAX_REPERTOIRE_SPANS: usize = 64;

/// One inclusive range of Unicode scalar values in a repertoire's explicit scalar list.
///
/// Spans never cross the surrogate gap (`U+D800..=U+DFFF`).
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct ScalarSpan {
    start: char,
    end: char,
}

impl ScalarSpan {
    /// Construct an inclusive scalar span `start..=end`.
    ///
    /// Returns `Err(BuildError::InvalidScalarRange)` when `start > end` or when the range
    /// crosses the surrogate gap (`start <= U+D7FF && end >= U+E000`).
    pub const fn new(start: char, end: char) -> Result<Self, BuildError> {
        let lo = start as u32;
        let hi = end as u32;
        if lo > hi || (lo <= 0xD7FF && hi >= 0xE000) {
            return Err(BuildError::InvalidScalarRange);
        }
        Ok(Self { start, end })
    }

    pub const fn single(scalar: char) -> Self {
        Self {
            start: scalar,
            end: scalar,
        }
    }

    pub const fn start(self) -> char {
        self.start
    }

    pub const fn end(self) -> char {
        self.end
    }

    pub const fn contains(self, scalar: char) -> bool {
        (self.start as u32) <= (scalar as u32) && (scalar as u32) <= (self.end as u32)
    }

    pub fn iter(self) -> impl Iterator<Item = char> {
        (u32::from(self.start)..=u32::from(self.end)).filter_map(char::from_u32)
    }
}

impl fmt::Debug for ScalarSpan {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, out)
    }
}

impl fmt::Display for ScalarSpan {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            write!(out, "u{:04x}", u32::from(self.start))
        } else {
            write!(
                out,
                "u{:04x}..u{:04x}",
                u32::from(self.start),
                u32::from(self.end)
            )
        }
    }
}

/// Canonical list of sorted, disjoint, non-adjacent (coalesced) [`ScalarSpan`] values, capped
/// at [`MAX_REPERTOIRE_SPANS`].
#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
pub struct ScalarSet {
    spans: Vec<ScalarSpan>,
}

impl ScalarSet {
    pub const fn empty() -> Self {
        Self { spans: Vec::new() }
    }

    /// Build a canonical [`ScalarSet`] by sorting and coalescing overlapping or adjacent spans.
    pub fn from_spans(spans: impl IntoIterator<Item = ScalarSpan>) -> Result<Self, BuildError> {
        let mut list: Vec<ScalarSpan> = spans.into_iter().collect();
        if list.is_empty() {
            return Ok(Self::empty());
        }
        bounded_unicode::sort::sort_unstable_by_key(&mut list, |s| (s.start as u32, s.end as u32));
        let mut coalesced: Vec<ScalarSpan> = Vec::new();
        for span in list {
            if let Some(last) = coalesced.last_mut() {
                let adjacent = last.end as u32 != 0xD7FF
                    && (last.end as u32).saturating_add(1) >= span.start as u32;
                if adjacent {
                    if span.end as u32 > last.end as u32 {
                        last.end = span.end;
                    }
                    continue;
                }
            }
            coalesced.push(span);
        }
        if coalesced.len() > MAX_REPERTOIRE_SPANS {
            return Err(BuildError::TooManyRepertoireSpans);
        }
        Ok(Self { spans: coalesced })
    }

    /// Insert one span, coalescing with overlapping or adjacent spans.
    pub fn insert(&mut self, span: ScalarSpan) -> Result<(), BuildError> {
        let mut next = self.spans.clone();
        next.push(span);
        *self = Self::from_spans(next)?;
        Ok(())
    }

    pub fn spans(&self) -> &[ScalarSpan] {
        &self.spans
    }

    pub fn iter(&self) -> impl Iterator<Item = ScalarSpan> + '_ {
        self.spans.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    pub(crate) fn try_clone(&self) -> Result<Self, BuildError> {
        if self.spans.is_empty() {
            return Ok(Self::empty());
        }
        let mut spans = Vec::new();
        spans
            .try_reserve_exact(self.spans.len())
            .map_err(|_| BuildError::AllocationFailed)?;
        spans.extend_from_slice(&self.spans);
        Ok(Self { spans })
    }

    pub fn contains(&self, scalar: char) -> bool {
        let cp = scalar as u32;
        let idx = self.spans.partition_point(|s| (s.start as u32) <= cp);
        idx.checked_sub(1)
            .and_then(|i| self.spans.get(i))
            .is_some_and(|s| cp <= s.end as u32)
    }
}

/// Kind of advisory warning about an explicit scalar added to a restricted repertoire.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[non_exhaustive]
pub enum RepertoireWarningKind {
    /// A letter (`L*`) whose scripts do not overlap the scripts of the selected packs.
    ForeignScriptLetter,
    /// A character with a compatibility decomposition (NFKC changes it).
    CompatibilityDecomposition,
}

impl RepertoireWarningKind {
    pub const fn id(self) -> &'static str {
        match self {
            Self::ForeignScriptLetter => "foreign-script-letter",
            Self::CompatibilityDecomposition => "compatibility-decomposition",
        }
    }
}

/// Grouped advisory warning for a contiguous span of added scalars sharing a warning kind.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct RepertoireWarning {
    kind: RepertoireWarningKind,
    span: ScalarSpan,
}

impl RepertoireWarning {
    pub const fn kind(&self) -> RepertoireWarningKind {
        self.kind
    }

    pub const fn span(&self) -> ScalarSpan {
        self.span
    }

    pub fn message(&self) -> String {
        match self.kind {
            RepertoireWarningKind::ForeignScriptLetter => {
                format!(
                    "{}: letter from a script outside the selected packs; mixed-script-words still governs mixing inside words",
                    self.span
                )
            }
            RepertoireWarningKind::CompatibilityDecomposition => {
                format!(
                    "{}: has a compatibility decomposition (NFKC changes it); rules such as styled-alphanumerics still apply",
                    self.span
                )
            }
        }
    }
}

/// Whether `scalar` is eligible as an explicit repertoire addition under `edition`.
///
/// Gate 4: must be assigned (not `Cn`), not a noncharacter, not Private Use (`Co`), not `Cc`,
/// not `White_Space`, not non-PCM `Cf`, not a combining mark (`Mn`/`Mc`/`Me`), and must have
/// `NFC_Quick_Check = Yes`.
pub(crate) fn is_eligible_repertoire_scalar(edition: Edition, scalar: char) -> bool {
    let classes = edition.unicode().scalar_classes(scalar);
    if classes.contains(ScalarClasses::CN)
        || classes.contains(ScalarClasses::NONCHARACTER)
        || classes.contains(ScalarClasses::CO)
    {
        return false;
    }
    if is_rule_governed_class(edition, scalar) {
        return false;
    }
    if edition.unicode().is_mark(scalar) {
        return false;
    }
    edition.unicode().is_nfc_quick_check_yes(scalar)
}

/// Find the first ineligible scalar in `span`, if any.
pub(crate) fn first_ineligible_scalar(edition: Edition, span: ScalarSpan) -> Option<char> {
    span.iter()
        .find(|&c| !is_eligible_repertoire_scalar(edition, c))
}

/// Scripts covered by `packs` for foreign-script-letter warnings.
fn pack_scripts(edition: Edition, packs: &PackSet) -> ScriptSet {
    let named = &edition.tables().scripts;
    packs.iter().fold(ScriptSet::EMPTY, |set, pack| {
        set.union(match pack {
            PackId::ARABIC_SCRIPT => named.arabic,
            PackId::LATIN_TEXT => named.latin,
            PackId::GREEK_TEXT => named.greek,
            PackId::CYRILLIC_TEXT => named.cyrillic,
            PackId::EAST_ASIAN_TEXT => named.cjk,
        })
    })
}

/// Advisory warnings for explicit scalar additions in `repertoire` under `edition`, grouped
/// into contiguous spans per warning kind.
pub fn repertoire_warnings(edition: Edition, repertoire: &Repertoire) -> Vec<RepertoireWarning> {
    let scalars = repertoire.scalar_set();
    if scalars.is_empty() {
        return Vec::new();
    }
    let allowed_scripts = repertoire.pack_set().map(|p| pack_scripts(edition, p));
    let mut foreign: Vec<ScalarSpan> = Vec::new();
    let mut compat: Vec<ScalarSpan> = Vec::new();
    let push_coalesced = |list: &mut Vec<ScalarSpan>, ch: char| {
        if let Some(last) = list.last_mut()
            && last.end as u32 != 0xD7FF
            && (last.end as u32) + 1 == ch as u32
        {
            last.end = ch;
            return;
        }
        list.push(ScalarSpan::single(ch));
    };
    for span in scalars.iter() {
        for ch in span.iter() {
            if let Some(allowed) = allowed_scripts
                && let Some(scripts) = edition.unicode().letter_scripts(ch)
                && !scripts.is_empty()
                && !scripts.intersects(allowed)
            {
                push_coalesced(&mut foreign, ch);
            }
            if crate::transform::has_compatibility_decomposition(edition, ch) {
                push_coalesced(&mut compat, ch);
            }
        }
    }
    let mut out = Vec::with_capacity(foreign.len() + compat.len());
    for span in foreign {
        out.push(RepertoireWarning {
            kind: RepertoireWarningKind::ForeignScriptLetter,
            span,
        });
    }
    for span in compat {
        out.push(RepertoireWarning {
            kind: RepertoireWarningKind::CompatibilityDecomposition,
            span,
        });
    }
    out
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum PackIdInner {
    ArabicScript,
    CyrillicText,
    EastAsianText,
    GreekText,
    LatinText,
}

/// Opaque versioned handle identifying a writing-system repertoire pack.
///
/// Constants such as [`PackId::LATIN_TEXT`] name the family's latest version in this build. When a
/// v2 ships, the bare constant moves to it and `LATIN_TEXT_V1` is added for the old version.
/// [`PackId::from_id`] is exact (for example `"latin-text@1"`), while [`PackId::resolve`] accepts
/// either an exact versioned ID or a bare family name.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct PackId(PackIdInner);

impl PackId {
    pub const ARABIC_SCRIPT: Self = Self(PackIdInner::ArabicScript);
    pub const LATIN_TEXT: Self = Self(PackIdInner::LatinText);
    pub const GREEK_TEXT: Self = Self(PackIdInner::GreekText);
    pub const CYRILLIC_TEXT: Self = Self(PackIdInner::CyrillicText);
    pub const EAST_ASIAN_TEXT: Self = Self(PackIdInner::EastAsianText);

    /// All catalogue packs in canonical ASCII ID order.
    pub const ALL: &'static [Self] = &[
        Self::ARABIC_SCRIPT,
        Self::CYRILLIC_TEXT,
        Self::EAST_ASIAN_TEXT,
        Self::GREEK_TEXT,
        Self::LATIN_TEXT,
    ];

    /// Exact versioned pack ID, such as `"latin-text@1"`.
    pub const fn as_str(&self) -> &'static str {
        match self.0 {
            PackIdInner::ArabicScript => "arabic-script@1",
            PackIdInner::LatinText => "latin-text@1",
            PackIdInner::GreekText => "greek-text@1",
            PackIdInner::CyrillicText => "cyrillic-text@1",
            PackIdInner::EastAsianText => "east-asian-text@1",
        }
    }

    /// Bare pack family name, such as `"latin-text"`.
    pub const fn family(&self) -> &'static str {
        match self.0 {
            PackIdInner::ArabicScript => "arabic-script",
            PackIdInner::LatinText => "latin-text",
            PackIdInner::GreekText => "greek-text",
            PackIdInner::CyrillicText => "cyrillic-text",
            PackIdInner::EastAsianText => "east-asian-text",
        }
    }

    pub(crate) const fn index(self) -> usize {
        self.0 as usize
    }

    /// Look up a pack by its exact versioned ID, such as `"latin-text@1"`.
    /// Bare names return `None`; use [`PackId::resolve`] for typed inputs.
    pub const fn from_id(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }

    /// Resolve a typed pack selector: an exact versioned ID such as `"latin-text@1"` selects that
    /// version, and a bare family name such as `"latin-text"` selects the latest version in this
    /// build.
    pub const fn resolve(id: &str) -> Option<Self> {
        let mut cursor = Self::ALL;
        while let [candidate, rest @ ..] = cursor {
            if crate::str_eq(candidate.as_str(), id) || crate::str_eq(candidate.family(), id) {
                return Some(*candidate);
            }
            cursor = rest;
        }
        None
    }

    const fn as_pack(&self) -> Pack {
        match self.0 {
            PackIdInner::ArabicScript => Pack::ArabicScript,
            PackIdInner::LatinText => Pack::Latin,
            PackIdInner::GreekText => Pack::Greek,
            PackIdInner::CyrillicText => Pack::Cyrillic,
            PackIdInner::EastAsianText => Pack::EastAsian,
        }
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) fn contains(self, edition: Edition, scalar: char) -> bool {
        self.as_pack().contains(edition.tables(), scalar)
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    pub(crate) fn marked_spellings(self, edition: Edition) -> Vec<String> {
        self.as_pack().decode_marked_spellings(edition.tables())
    }
}

impl Ord for PackId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for PackId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for PackId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_tuple("PackId").field(&self.as_str()).finish()
    }
}

impl fmt::Display for PackId {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl std::str::FromStr for PackId {
    type Err = UnknownId;

    fn from_str(id: &str) -> Result<Self, Self::Err> {
        Self::from_id(id).ok_or(UnknownId)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Pack {
    ArabicScript,
    Latin,
    Greek,
    Cyrillic,
    EastAsian,
}

fn is_arabic_script_letter(tables: &PolicyTables, scalar: char) -> bool {
    #[cfg(feature = "pack-arabic-script")]
    {
        range_value(tables.arabic_script_letters, scalar)
    }
    #[cfg(not(feature = "pack-arabic-script"))]
    {
        let _ = (tables, scalar);
        false
    }
}

const fn is_arabic_script_digit(scalar: char) -> bool {
    matches!(scalar, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

/// TUS 18.0 Section 9.2 Arabic punctuation (excluding U+0640 tatweel and U+066D star).
const fn is_arabic_script_punctuation(scalar: char) -> bool {
    matches!(
        scalar,
        '\u{060C}' | '\u{061B}' | '\u{061F}' | '\u{06D4}' | '\u{066A}' | '\u{066B}' | '\u{066C}'
    )
}

/// The 12 basic Arabic combining marks (U+064B..=U+0655, U+0670), admitted on any admitted
/// Arabic `Lo` base letter.
const fn is_arabic_script_mark(scalar: char) -> bool {
    matches!(scalar, '\u{064B}'..='\u{0655}' | '\u{0670}')
}

#[cfg(feature = "pack-east-asian-text")]
fn cjk_letter_contains(tables: &PolicyTables, scalar: char) -> bool {
    let cp = u32::from(scalar);
    let Some(&id) = tables.east_asian_letters_index.get((cp >> 9) as usize) else {
        return false;
    };
    let Some(page) = tables.east_asian_letters_pages.get(usize::from(id)) else {
        return false;
    };
    let Some(&byte) = page.get(((cp >> 3) & 63) as usize) else {
        return false;
    };
    (byte & (1u8 << (cp & 7))) != 0
}

#[cfg(any(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
fn mark_to_id(tables: &PolicyTables, mark: char) -> Option<u8> {
    let cp = u16::try_from(u32::from(mark)).ok()?;
    let idx = tables.marked_marks.binary_search(&cp).ok()?;
    u8::try_from(idx + 1).ok()
}

#[cfg(not(any(
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
)))]
fn mark_to_id(_tables: &PolicyTables, _mark: char) -> Option<u8> {
    None
}

impl Pack {
    fn contains_letter(self, tables: &PolicyTables, scalar: char) -> bool {
        match self {
            Self::ArabicScript => is_arabic_script_letter(tables, scalar),
            Self::Latin => {
                #[cfg(feature = "pack-latin-text")]
                {
                    range_value(tables.latin_letters, scalar)
                }
                #[cfg(not(feature = "pack-latin-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::Greek => {
                #[cfg(feature = "pack-greek-text")]
                {
                    range_value(tables.greek_letters, scalar)
                }
                #[cfg(not(feature = "pack-greek-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::Cyrillic => {
                #[cfg(feature = "pack-cyrillic-text")]
                {
                    range_value(tables.cyrillic_letters, scalar)
                }
                #[cfg(not(feature = "pack-cyrillic-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
            Self::EastAsian => {
                #[cfg(feature = "pack-east-asian-text")]
                {
                    cjk_letter_contains(tables, scalar)
                }
                #[cfg(not(feature = "pack-east-asian-text"))]
                {
                    let _ = (tables, scalar);
                    false
                }
            }
        }
    }

    /// This pack's bit in `PolicyTables::pack_symbols`.
    const fn symbol_bit(self) -> u8 {
        1 << self as u8
    }

    fn contains(self, tables: &PolicyTables, scalar: char) -> bool {
        shared(scalar)
            || range_value(tables.pack_symbols, scalar) & self.symbol_bit() != 0
            || (self == Self::ArabicScript
                && (is_arabic_script_digit(scalar) || is_arabic_script_punctuation(scalar)))
            || (self == Self::EastAsian && is_east_asian_width_form(scalar))
            || self.contains_letter(tables, scalar)
    }

    fn marked_keys(self, tables: &'static PolicyTables) -> &'static [u32] {
        match self {
            Self::ArabicScript => &[],
            Self::Latin => {
                #[cfg(feature = "pack-latin-text")]
                {
                    tables.latin_marked
                }
                #[cfg(not(feature = "pack-latin-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::Greek => {
                #[cfg(feature = "pack-greek-text")]
                {
                    tables.greek_marked
                }
                #[cfg(not(feature = "pack-greek-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::Cyrillic => {
                #[cfg(feature = "pack-cyrillic-text")]
                {
                    tables.cyrillic_marked
                }
                #[cfg(not(feature = "pack-cyrillic-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
            Self::EastAsian => {
                #[cfg(feature = "pack-east-asian-text")]
                {
                    tables.east_asian_marked
                }
                #[cfg(not(feature = "pack-east-asian-text"))]
                {
                    let _ = tables;
                    &[]
                }
            }
        }
    }

    fn marked_prefix_key(self, tables: &'static PolicyTables, key: u32, pad: u32) -> (bool, bool) {
        let spellings = self.marked_keys(tables);
        let idx = spellings.partition_point(|&entry| entry < key);
        if let Some(&entry) = spellings.get(idx)
            && (entry >> pad) == (key >> pad)
        {
            (true, entry == key)
        } else {
            (false, false)
        }
    }

    #[cfg(all(
        test,
        feature = "edition-u18",
        feature = "pack-arabic-script",
        feature = "pack-latin-text",
        feature = "pack-greek-text",
        feature = "pack-cyrillic-text",
        feature = "pack-east-asian-text"
    ))]
    fn decode_marked_spellings(self, tables: &'static PolicyTables) -> Vec<String> {
        self.marked_keys(tables)
            .iter()
            .map(|&key| {
                let mut s = String::new();
                if let Some(base) = char::from_u32(key >> 18) {
                    s.push(base);
                }
                for shift in [12, 6, 0] {
                    let id = ((key >> shift) & 0x3F) as usize;
                    if id == 0 {
                        break;
                    }
                    if let Some(&cp) = tables.marked_marks.get(id - 1)
                        && let Some(mark) = char::from_u32(u32::from(cp))
                    {
                        s.push(mark);
                    }
                }
                s
            })
            .collect()
    }
}

const fn str_lt_ascii(a: &str, b: &str) -> bool {
    let mut a = a.as_bytes();
    let mut b = b.as_bytes();
    while let ([fa, ra @ ..], [fb, rb @ ..]) = (a, b) {
        if *fa != *fb {
            return *fa < *fb;
        }
        a = ra;
        b = rb;
    }
    a.len() < b.len()
}

const fn is_strictly_sorted_packs(packs: &[PackId]) -> bool {
    let mut cursor = packs;
    while let [first, rest @ ..] = cursor {
        if let [second, ..] = rest
            && !str_lt_ascii(first.as_str(), second.as_str())
        {
            return false;
        }
        cursor = rest;
    }
    true
}

const _: () = {
    assert!(is_strictly_sorted_packs(PackId::ALL));
};

/// A non-empty union of pack selections in canonical ASCII ID order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct PackSet {
    mask: IndexSet<{ index_set_words(PackId::ALL.len()) }>,
}

impl From<PackId> for PackSet {
    fn from(pack: PackId) -> Self {
        Self::single(pack)
    }
}

impl PackSet {
    /// Construct a non-empty pack set, sorting and deduplicating IDs.
    pub fn new(packs: impl IntoIterator<Item = PackId>) -> Result<Self, BuildError> {
        let mut mask = IndexSet::EMPTY;
        for pack in packs {
            mask.insert(pack.index());
        }
        if mask.is_empty() {
            return Err(BuildError::EmptyPacks);
        }
        Ok(Self { mask })
    }

    pub const fn single(pack: PackId) -> Self {
        Self {
            mask: IndexSet::EMPTY.with(pack.index()),
        }
    }

    pub const fn insert(&mut self, pack: PackId) {
        self.mask.insert(pack.index());
    }

    pub const fn contains(&self, pack: PackId) -> bool {
        self.mask.contains(pack.index())
    }

    pub fn iter(&self) -> impl Iterator<Item = PackId> + '_ {
        PackId::ALL
            .iter()
            .copied()
            .filter(|&pack| self.contains(pack))
    }

    pub const fn len(&self) -> usize {
        self.mask.len()
    }

    pub const fn is_empty(&self) -> bool {
        self.mask.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum RepertoireInner {
    Unrestricted,
    Restricted {
        packs: Option<PackSet>,
        scalars: ScalarSet,
    },
}

/// Explicit repertoire mode for a policy: unrestricted (`any`), a non-empty union of packs,
/// explicit scalar spans, or packs plus explicit scalar spans.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Repertoire(RepertoireInner);

impl Repertoire {
    pub(crate) fn try_clone(&self) -> Result<Self, BuildError> {
        match &self.0 {
            RepertoireInner::Unrestricted => Ok(Self::unrestricted()),
            RepertoireInner::Restricted { packs, scalars } => {
                Ok(Self(RepertoireInner::Restricted {
                    packs: *packs,
                    scalars: scalars.try_clone()?,
                }))
            }
        }
    }

    pub const fn unrestricted() -> Self {
        Self(RepertoireInner::Unrestricted)
    }

    pub const fn packs(packs: PackSet) -> Self {
        Self(RepertoireInner::Restricted {
            packs: Some(packs),
            scalars: ScalarSet::empty(),
        })
    }

    /// Construct a bare scalar-list repertoire (no packs, no shared symbols).
    pub fn scalars(scalars: ScalarSet) -> Result<Self, BuildError> {
        if scalars.is_empty() {
            return Err(BuildError::EmptyPacks);
        }
        Ok(Self(RepertoireInner::Restricted {
            packs: None,
            scalars,
        }))
    }

    /// Construct a repertoire combining packs and explicit scalar additions.
    pub const fn packs_and_scalars(packs: PackSet, scalars: ScalarSet) -> Self {
        Self(RepertoireInner::Restricted {
            packs: Some(packs),
            scalars,
        })
    }

    /// Return a copy with `start..=end` added to the explicit scalar list (replacing an
    /// unrestricted repertoire with a bare scalar list on the first call).
    pub fn with_scalar_range(self, start: char, end: char) -> Result<Self, BuildError> {
        let span = ScalarSpan::new(start, end)?;
        match self.0 {
            RepertoireInner::Unrestricted => {
                let mut scalars = ScalarSet::empty();
                scalars.insert(span)?;
                Ok(Self(RepertoireInner::Restricted {
                    packs: None,
                    scalars,
                }))
            }
            RepertoireInner::Restricted { packs, mut scalars } => {
                scalars.insert(span)?;
                Ok(Self(RepertoireInner::Restricted { packs, scalars }))
            }
        }
    }

    /// Return a copy with `pack` added to the pack set (replacing an unrestricted repertoire on
    /// the first call, while keeping any explicit scalar additions).
    pub fn with_pack(self, pack: PackId) -> Self {
        match self.0 {
            RepertoireInner::Unrestricted => Self::packs(PackSet::single(pack)),
            RepertoireInner::Restricted { mut packs, scalars } => {
                match &mut packs {
                    Some(set) => set.insert(pack),
                    None => packs = Some(PackSet::single(pack)),
                }
                Self(RepertoireInner::Restricted { packs, scalars })
            }
        }
    }

    pub const fn is_unrestricted(&self) -> bool {
        matches!(self.0, RepertoireInner::Unrestricted)
    }

    /// Return the selected packs, or `None` when unrestricted or bare scalar-list only.
    pub fn pack_set(&self) -> Option<&PackSet> {
        match &self.0 {
            RepertoireInner::Unrestricted => None,
            RepertoireInner::Restricted { packs, .. } => packs.as_ref(),
        }
    }

    /// Return the explicit scalar additions (empty when unrestricted or packs-only).
    pub fn scalar_set(&self) -> &ScalarSet {
        static EMPTY: ScalarSet = ScalarSet::empty();
        match &self.0 {
            RepertoireInner::Unrestricted => &EMPTY,
            RepertoireInner::Restricted { scalars, .. } => scalars,
        }
    }
}

impl From<PackSet> for Repertoire {
    fn from(packs: PackSet) -> Self {
        Self::packs(packs)
    }
}

pub(crate) const fn check_pack_feature(pack: PackId) -> Result<(), BuildError> {
    match pack {
        PackId::ARABIC_SCRIPT if !cfg!(feature = "pack-arabic-script") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-arabic-script",
                id: pack.as_str(),
            })
        }
        PackId::LATIN_TEXT if !cfg!(feature = "pack-latin-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-latin-text",
                id: pack.as_str(),
            })
        }
        PackId::GREEK_TEXT if !cfg!(feature = "pack-greek-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-greek-text",
                id: pack.as_str(),
            })
        }
        PackId::CYRILLIC_TEXT if !cfg!(feature = "pack-cyrillic-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-cyrillic-text",
                id: pack.as_str(),
            })
        }
        PackId::EAST_ASIAN_TEXT if !cfg!(feature = "pack-east-asian-text") => {
            Err(BuildError::FeatureDisabled {
                feature: "pack-east-asian-text",
                id: pack.as_str(),
            })
        }
        _ => Ok(()),
    }
}

pub(crate) fn check_repertoire_features(repertoire: &Repertoire) -> Result<(), BuildError> {
    if let Some(packs) = repertoire.pack_set() {
        for pack in packs.iter() {
            check_pack_feature(pack)?;
        }
    }
    Ok(())
}

/// What every pack admits besides its own letters and the edition's `pack_symbols`, which
/// `generate_policy.py` writes from its shared list and each pack's CLDR punctuation: LF, ASCII
/// space, digits, punctuation and symbols, and the hyphens U+2010 and U+2011.
fn shared(scalar: char) -> bool {
    matches!(scalar, '\n' | ' '..='@' | '['..='`' | '{'..='~') || is_kept_typography(scalar)
}

/// The East Asian pack's width forms: the fullwidth forms of ASCII U+FF01..=U+FF5E and the
/// halfwidth katakana and their punctuation U+FF61..=U+FF9D. The halfwidth voicing marks
/// U+FF9E and U+FF9F follow a kana that takes them.
const fn is_east_asian_width_form(scalar: char) -> bool {
    matches!(scalar, '\u{FF01}'..='\u{FF5E}' | '\u{FF61}'..='\u{FF9D}')
}

const fn is_halfwidth_voicing(scalar: char) -> bool {
    matches!(scalar, '\u{FF9E}' | '\u{FF9F}')
}

/// Whether halfwidth `base` takes `voicing`: U+FF9E (dakuten) after the halfwidth katakana for
/// u, the k, s, t and h rows, wa and wo; U+FF9F (handakuten) after the h row.
const fn takes_halfwidth_voicing(base: char, voicing: char) -> bool {
    match voicing {
        '\u{FF9E}' => matches!(
            base,
            '\u{FF73}' | '\u{FF76}'..='\u{FF84}' | '\u{FF8A}'..='\u{FF8E}' | '\u{FF9C}' | '\u{FF66}'
        ),
        '\u{FF9F}' => matches!(base, '\u{FF8A}'..='\u{FF8E}'),
        _ => false,
    }
}

/// Populate a 1024-word BMP bitmap (`65536` bits) with every BMP scalar admitted directly by
/// this repertoire (excluding combining marks and delegated rules).
impl Repertoire {
    pub(crate) fn fill_bmp_mask(&self, edition: Edition, mask: &mut [u64]) {
        let set_bit = |m: &mut [u64], cp: u32| {
            if cp < 0x10000
                && let Some(word) = m.get_mut((cp >> 6) as usize)
            {
                *word |= 1u64 << (cp & 63);
            }
        };
        let set_range = |m: &mut [u64], lo: u32, hi: u32| {
            if lo > hi || lo >= 0x10000 {
                return;
            }
            let end = hi.min(0xFFFF);
            let lo_word = (lo >> 6) as usize;
            let hi_word = (end >> 6) as usize;
            let lo_bit = lo & 63;
            let hi_bit = end & 63;
            if lo_word == hi_word {
                let bits = (u64::MAX >> (63 - (hi_bit - lo_bit))) << lo_bit;
                if let Some(word) = m.get_mut(lo_word) {
                    *word |= bits;
                }
                return;
            }
            if let Some(word) = m.get_mut(lo_word) {
                *word |= u64::MAX << lo_bit;
            }
            if let Some(mid) = m.get_mut(lo_word + 1..hi_word) {
                for word in mid {
                    *word = u64::MAX;
                }
            }
            if let Some(word) = m.get_mut(hi_word) {
                *word |= u64::MAX >> (63 - hi_bit);
            }
        };
        let tables = edition.tables();
        if let Some(packs) = self.pack_set() {
            // Direct bitmasks for ASCII scalars in `shared`: `'\n' | ' '..='@' | '['..='`' | '{'..='~'`.
            if let Some(w0) = mask.get_mut(0) {
                *w0 |= (1u64 << 0x0A) | (u64::MAX << 0x20);
            }
            if let Some(w1) = mask.get_mut(1) {
                *w1 |= (1u64 << 0)
                    | (((1u64 << 6) - 1) << (0x5B - 0x40))
                    | (((1u64 << 4) - 1) << (0x7B - 0x40));
            }
            let symbol_bits = packs
                .iter()
                .fold(0, |bits, pack| bits | pack.as_pack().symbol_bit());
            for &(s, e, bits) in tables.pack_symbols {
                if bits & symbol_bits != 0 {
                    set_range(mask, s, e);
                }
            }
            for ch in ['\u{2010}', '\u{2011}'] {
                if is_kept_typography(ch) {
                    set_bit(mask, u32::from(ch));
                }
            }
            #[cfg(feature = "pack-latin-text")]
            if packs.contains(PackId::LATIN_TEXT) {
                for &(s, e, ok) in tables.latin_letters {
                    if ok {
                        set_range(mask, s, e);
                    }
                }
            }
            #[cfg(feature = "pack-greek-text")]
            if packs.contains(PackId::GREEK_TEXT) {
                for &(s, e, ok) in tables.greek_letters {
                    if ok {
                        set_range(mask, s, e);
                    }
                }
            }
            #[cfg(feature = "pack-cyrillic-text")]
            if packs.contains(PackId::CYRILLIC_TEXT) {
                for &(s, e, ok) in tables.cyrillic_letters {
                    if ok {
                        set_range(mask, s, e);
                    }
                }
            }
            #[cfg(feature = "pack-arabic-script")]
            if packs.contains(PackId::ARABIC_SCRIPT) {
                for &(s, e, ok) in tables.arabic_script_letters {
                    if ok {
                        set_range(mask, s, e);
                    }
                }
                for cp in (0x0660u32..=0x0669).chain(0x06F0u32..=0x06F9) {
                    if let Some(ch) = char::from_u32(cp)
                        && is_arabic_script_digit(ch)
                    {
                        set_bit(mask, cp);
                    }
                }
                for ch in [
                    '\u{060C}', '\u{061B}', '\u{061F}', '\u{06D4}', '\u{066A}', '\u{066B}',
                    '\u{066C}',
                ] {
                    if is_arabic_script_punctuation(ch) {
                        set_bit(mask, u32::from(ch));
                    }
                }
            }
            #[cfg(feature = "pack-east-asian-text")]
            if packs.contains(PackId::EAST_ASIAN_TEXT) {
                for cp in (0xFF01u32..=0xFF5E).chain(0xFF61u32..=0xFF9D) {
                    if let Some(ch) = char::from_u32(cp)
                        && is_east_asian_width_form(ch)
                    {
                        set_bit(mask, cp);
                    }
                }
                for block in 0usize..128 {
                    if let Some(&pid) = tables.east_asian_letters_index.get(block)
                        && let Some(page) = tables.east_asian_letters_pages.get(usize::from(pid))
                        && let Some(dst) = mask.get_mut(block * 8..block * 8 + 8)
                    {
                        for (slot, chunk) in dst.iter_mut().zip(page.chunks_exact(8)) {
                            if let Ok(arr) = <[u8; 8]>::try_from(chunk) {
                                *slot |= u64::from_le_bytes(arr);
                            }
                        }
                    }
                }
            }
            let _ = packs;
        }
        for span in self.scalar_set().iter() {
            set_range(mask, u32::from(span.start()), u32::from(span.end()));
        }
    }
}

/// Which rule-governed classes and specific subsets a policy delegates out of `repertoire`,
/// derived purely from the pinned policy's `RuleTable` (a rule is active when its action is not
/// `Action::Permit`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct DelegatedClasses {
    pub(crate) controls: bool,
    pub(crate) whitespace: bool,
    pub(crate) space_variants: bool,
    pub(crate) ideographic_space: bool,
    pub(crate) line_breaks: bool,
    pub(crate) invisibles: bool,
    pub(crate) direction_overrides: bool,
    pub(crate) direction_isolates: bool,
    pub(crate) direction_embeddings: bool,
    pub(crate) direction_marks: bool,
    pub(crate) soft_hyphens: bool,
    pub(crate) word_joiners: bool,
    pub(crate) tag_payloads: bool,
}

impl DelegatedClasses {
    /// No rules active (for policy-free pack inspection): `repertoire` decides every scalar.
    pub(crate) const NONE: Self = Self {
        controls: false,
        whitespace: false,
        space_variants: false,
        ideographic_space: false,
        line_breaks: false,
        invisibles: false,
        direction_overrides: false,
        direction_isolates: false,
        direction_embeddings: false,
        direction_marks: false,
        soft_hyphens: false,
        word_joiners: false,
        tag_payloads: false,
    };

    #[allow(clippy::indexing_slicing)] // `RuleId::index()` is always below `RULE_COUNT`.
    pub(crate) const fn from_rules(rules: &RuleTable) -> Self {
        const fn active(rules: &RuleTable, rule: RuleId) -> bool {
            !matches!(rules[rule.index()], Action::Permit)
        }
        Self {
            controls: active(rules, RuleId::CONTROLS)
                || active(rules, RuleId::CONTROLS_EXCEPT_LF)
                || active(rules, RuleId::CONTROLS_EXCEPT_TAB_LF)
                || active(rules, RuleId::SOURCE_CONTROLS),
            whitespace: active(rules, RuleId::NONSTANDARD_SEPARATORS),
            space_variants: active(rules, RuleId::SPACE_VARIANTS),
            ideographic_space: active(rules, RuleId::IDEOGRAPHIC_SPACE),
            line_breaks: active(rules, RuleId::LINE_BREAKS),
            invisibles: active(rules, RuleId::INVISIBLES),
            direction_overrides: active(rules, RuleId::DIRECTION_OVERRIDES),
            direction_isolates: active(rules, RuleId::DIRECTION_ISOLATES),
            direction_embeddings: active(rules, RuleId::DIRECTION_EMBEDDINGS),
            direction_marks: active(rules, RuleId::DIRECTION_MARKS),
            soft_hyphens: active(rules, RuleId::SOFT_HYPHENS),
            word_joiners: active(rules, RuleId::WORD_JOINERS),
            tag_payloads: active(rules, RuleId::TAG_PAYLOADS),
        }
    }
}

/// Whether `scalar` belongs to one of the three rule-governed classes (`Cc`, `White_Space`, or
/// non-PCM `Cf`), regardless of which rules a policy enables. Used for Gate 4 explicit-addition
/// eligibility.
fn is_rule_governed_class(edition: Edition, scalar: char) -> bool {
    let classes = edition.unicode().scalar_classes(scalar);
    if classes.contains(ScalarClasses::CC) || classes.contains(ScalarClasses::WHITE_SPACE) {
        return true;
    }
    classes.contains(ScalarClasses::CF)
        && !range_value(edition.tables().prepended_concatenation_marks, scalar)
}

/// Whether `scalar` is governed by an active rule in `delegated` rather than `repertoire`,
/// using already-fetched [`bounded_unicode::ScalarClasses`].
#[inline]
pub(crate) fn is_delegated_to_rules_classes(
    edition: Edition,
    scalar: char,
    classes: ScalarClasses,
    delegated: DelegatedClasses,
) -> bool {
    if classes.contains(ScalarClasses::CC) {
        return delegated.controls;
    }
    if classes.contains(ScalarClasses::CF)
        && !range_value(edition.tables().prepended_concatenation_marks, scalar)
    {
        return delegated.invisibles
            || match direction_control_rule(scalar) {
                Some(RuleId::DIRECTION_OVERRIDES) => delegated.direction_overrides,
                Some(RuleId::DIRECTION_ISOLATES) => delegated.direction_isolates,
                Some(RuleId::DIRECTION_EMBEDDINGS) => delegated.direction_embeddings,
                _ => false,
            }
            || (delegated.direction_marks && is_direction_mark(scalar))
            || (delegated.soft_hyphens && is_soft_hyphen(scalar))
            || (delegated.word_joiners && word_joiners_trigger(scalar))
            || (delegated.tag_payloads && classes.contains(ScalarClasses::TAG_PAYLOAD));
    }
    if classes.contains(ScalarClasses::WHITE_SPACE) {
        return delegated.whitespace
            || (delegated.space_variants && space_variants_trigger(scalar))
            || (delegated.ideographic_space && scalar == '\u{3000}')
            || (delegated.line_breaks && is_line_break(scalar));
    }
    false
}

/// The hyphens U+2010 and U+2011, which `prose` keeps. Spaces and U+00AD are delegated to
/// the whitespace, separator and soft-hyphen rules.
const fn is_kept_typography(scalar: char) -> bool {
    is_hyphen_variant(scalar)
}

fn admitted_hangul_pair(
    edition: Edition,
    first: char,
    next: Option<(usize, char)>,
) -> Result<Option<char>, Exhaustion> {
    #[cfg(feature = "pack-east-asian-text")]
    {
        let Some((_, second)) = next else {
            return Ok(None);
        };
        Ok(edition
            .unicode()
            .compose_hangul(first, second)?
            .filter(|&ch| cjk_letter_contains(edition.tables(), ch)))
    }
    #[cfg(not(feature = "pack-east-asian-text"))]
    {
        let _ = (edition, first, next);
        Ok(None)
    }
}

#[derive(Clone, Copy)]
struct HangulPending {
    start: usize,
    first: char,
    first_end: usize,
    composed: Option<(char, usize, bool)>,
}

#[derive(Clone, Copy)]
struct MarkRunState {
    start: usize,
    last_end: usize,
    detached: bool,
    boundaries: bounded_unicode::grapheme::Boundaries,
    arabic_marks_ok: bool,
    base_key: Option<u32>,
    mark_count: u32,
    prefix_accepted: bool,
    prefix_invalid: bool,
}

#[derive(Clone, Copy)]
struct OutsideRunState {
    start: usize,
    last_end: usize,
    scalar: char,
    boundaries: bounded_unicode::grapheme::Boundaries,
}

#[derive(Clone, Copy)]
enum RepState {
    Idle,
    Outside(OutsideRunState),
    Mark(MarkRunState),
    Hangul(HangulPending),
}

/// Resumable, chunk-invariant `RuleMachine` for `repertoire`.
pub(crate) struct RepertoireMachine<'a> {
    edition: Edition,
    packs: Option<&'a PackSet>,
    scalars: &'a ScalarSet,
    tables: &'static PolicyTables,
    delegated: DelegatedClasses,
    cjk: bool,
    arabic: bool,
    ascii_ok: [u64; 2],
    state: RepState,
    /// Byte end of the latest scalar explicitly consumed by a run/voicing/hangul handler, used to
    /// distinguish whether `ctx.prev` was skipped by the idle fast path (an admitted base) or
    /// already consumed.
    last_handled_end: usize,
    seen_handled: bool,
}

impl<'a> RepertoireMachine<'a> {
    pub(crate) fn new(
        edition: Edition,
        repertoire: &'a Repertoire,
        delegated: DelegatedClasses,
    ) -> Self {
        let packs = repertoire.pack_set();
        let scalars = repertoire.scalar_set();
        let tables = edition.tables();
        let cjk = packs.is_some_and(|p| p.contains(PackId::EAST_ASIAN_TEXT));
        let arabic = packs.is_some_and(|p| p.contains(PackId::ARABIC_SCRIPT));
        let mut ascii_ok = [0u64; 2];
        for b in 0u8..=127u8 {
            let ch = char::from(b);
            let sc = edition.unicode().scalar_classes(ch);
            let ok = !edition.unicode().is_mark(ch)
                && (is_delegated_to_rules_classes(edition, ch, sc, delegated)
                    || scalars.contains(ch)
                    || packs.is_some_and(|p| p.iter().any(|id| id.as_pack().contains(tables, ch))));
            if ok {
                let word = usize::from(b >> 6);
                if let Some(slot) = ascii_ok.get_mut(word) {
                    *slot |= 1u64 << (b & 63);
                }
            }
        }
        Self {
            edition,
            packs,
            scalars,
            tables,
            delegated,
            cjk,
            arabic,
            ascii_ok,
            state: RepState::Idle,
            last_handled_end: 0,
            seen_handled: false,
        }
    }

    #[inline]
    fn may_compose_hangul(&self, scalar: char) -> bool {
        self.cjk
            && (self.edition.unicode().modern_hangul_lead(scalar) || {
                let cp = u32::from(scalar);
                (0xAC00..=0xD7A3).contains(&cp) && (cp - 0xAC00).is_multiple_of(28)
            })
    }

    #[inline]
    fn is_admitted_base(&self, scalar: char, facts: ScalarFacts) -> bool {
        if scalar.is_ascii() {
            let b = scalar as u8;
            let word = usize::from(b >> 6);
            return self
                .ascii_ok
                .get(word)
                .is_some_and(|&w| (w & (1u64 << (b & 63))) != 0);
        }
        is_delegated_to_rules_classes(self.edition, scalar, facts.scalar_classes(), self.delegated)
            || self.scalars.contains(scalar)
            || self.packs.is_some_and(|p| {
                p.iter()
                    .any(|id| id.as_pack().contains(self.tables, scalar))
            })
    }

    /// Fast idle trigger predicate: `true` if `RepertoireMachine` must wake for `scalar`.
    #[inline]
    pub(crate) fn triggers(&self, scalar: char, facts: ScalarFacts) -> bool {
        if facts.is_mark() {
            return true;
        }
        if self.cjk && (is_halfwidth_voicing(scalar) || self.may_compose_hangul(scalar)) {
            return true;
        }
        !self.is_admitted_base(scalar, facts)
    }

    fn mark_run_new(
        &self,
        start: usize,
        end: usize,
        detached: bool,
        base_scalar: char,
        last_base: char,
    ) -> MarkRunState {
        let mut boundaries = self.edition.unicode().grapheme_boundaries();
        boundaries.starts_cluster(last_base);
        let arabic_base =
            !detached && self.arabic && is_arabic_script_letter(self.tables, base_scalar);
        let base_key =
            (!detached && last_base == base_scalar && u32::from(base_scalar) < (1 << 14))
                .then(|| u32::from(base_scalar) << 18);
        MarkRunState {
            start,
            last_end: end,
            detached,
            boundaries,
            arabic_marks_ok: arabic_base,
            base_key,
            mark_count: 0,
            prefix_accepted: !detached,
            prefix_invalid: detached,
        }
    }

    fn feed_mark(&self, run: &mut MarkRunState, mark: char, end: usize) {
        run.last_end = end;
        if run.arabic_marks_ok && !is_arabic_script_mark(mark) {
            run.arabic_marks_ok = false;
        }
        if !run.prefix_invalid {
            run.mark_count += 1;
            run.prefix_accepted = false;
            run.prefix_invalid = true;
            let mark_id = if run.mark_count <= 3 {
                mark_to_id(self.tables, mark)
            } else {
                None
            };
            if let (Some(key), Some(id)) = (run.base_key.as_mut(), mark_id)
                && let Some(packs) = self.packs
            {
                *key |= u32::from(id) << (18 - 6 * run.mark_count);
                let pad = (3 - run.mark_count) * 6;
                for pid in packs.iter() {
                    let pack = pid.as_pack();
                    let (can_extend, exact) = pack.marked_prefix_key(self.tables, *key, pad);
                    if can_extend {
                        run.prefix_invalid = false;
                        if exact {
                            run.prefix_accepted = true;
                        }
                    }
                }
            }
        }
    }

    fn flush_mark_run(
        &mut self,
        run: MarkRunState,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        self.last_handled_end = run.last_end;
        self.seen_handled = true;
        if !(run.prefix_accepted || run.arabic_marks_ok) {
            let kind = if run.detached {
                MatchKind::InvalidMarkSequence
            } else {
                MatchKind::UnsupportedSpelling
            };
            emit(Event::complete(run.start..run.last_end, kind), acct)?;
        }
        Ok(())
    }

    fn flush_hangul(
        &mut self,
        hp: HangulPending,
        next_mark: Option<(char, ScalarFacts, usize, usize)>,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let hangul_lead = self.edition.unicode().modern_hangul_lead(hp.first);
        let (last_base, base_end) = match hp.composed {
            Some((syllable, end, _)) => (syllable, end),
            None if hangul_lead && !self.scalars.contains(hp.first) => {
                self.last_handled_end = hp.first_end;
                self.seen_handled = true;
                emit(
                    Event::complete(
                        hp.start..hp.first_end,
                        MatchKind::OutsideRepertoire { scalar: hp.first },
                    ),
                    acct,
                )?;
                if let Some((mark, _mark_facts, m_start, m_end)) = next_mark {
                    let mut detached = self.mark_run_new(m_start, m_end, true, mark, mark);
                    self.feed_mark(&mut detached, mark, m_end);
                    self.state = RepState::Mark(detached);
                }
                return Ok(());
            }
            None => (hp.first, hp.first_end),
        };
        if let Some((mark, mark_facts, m_start, m_end)) = next_mark {
            let mut run = self.mark_run_new(hp.start, base_end, false, hp.first, last_base);
            if !run.boundaries.starts_cluster_props(mark_facts.props) {
                self.feed_mark(&mut run, mark, m_end);
                self.state = RepState::Mark(run);
            } else {
                // Break between composed syllable and following mark: syllable is fine, mark is
                // detached.
                self.last_handled_end = base_end;
                self.seen_handled = true;
                let mut detached = self.mark_run_new(m_start, m_end, true, mark, mark);
                self.feed_mark(&mut detached, mark, m_end);
                self.state = RepState::Mark(detached);
            }
        } else {
            self.last_handled_end = base_end;
            self.seen_handled = true;
        }
        Ok(())
    }

    fn handle_fresh(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let detached = facts.is_mark();
        let hangul_lead = self.cjk && self.edition.unicode().modern_hangul_lead(scalar);

        if self.cjk && is_halfwidth_voicing(scalar) {
            let before = ctx.prev;
            if !before.is_some_and(|base| takes_halfwidth_voicing(base, scalar)) {
                let base_start = before
                    .filter(|&base| !is_line_break(base))
                    .map_or(start, |base| start - base.len_utf8());
                let kind = if base_start == start {
                    MatchKind::InvalidMarkSequence
                } else {
                    MatchKind::UnsupportedSpelling
                };
                emit(Event::complete(base_start..end, kind), acct)?;
            }
            self.last_handled_end = end;
            self.seen_handled = true;
            return Ok(());
        }

        if detached {
            // Check whether the immediately preceding scalar was an admitted non-mark base that
            // skipped `RepertoireMachine` (not already consumed by a run/voicing/hangul).
            if let Some(prev) = ctx.prev
                && !(self.seen_handled && self.last_handled_end == start)
            {
                let mut run = self.mark_run_new(ctx.prev_start, start, false, prev, prev);
                if !run.boundaries.starts_cluster_props(facts.props) {
                    self.feed_mark(&mut run, scalar, end);
                    self.state = RepState::Mark(run);
                    return Ok(());
                }
            }
            let mut run = self.mark_run_new(start, end, true, scalar, scalar);
            self.feed_mark(&mut run, scalar, end);
            self.state = RepState::Mark(run);
            return Ok(());
        }

        let in_repertoire = self.is_admitted_base(scalar, facts);
        if !hangul_lead && !in_repertoire {
            let mut boundaries = self.edition.unicode().grapheme_boundaries();
            boundaries.starts_cluster_props(facts.props);
            self.state = RepState::Outside(OutsideRunState {
                start,
                last_end: end,
                scalar,
                boundaries,
            });
            return Ok(());
        }

        if self.may_compose_hangul(scalar) {
            self.state = RepState::Hangul(HangulPending {
                start,
                first: scalar,
                first_end: end,
                composed: None,
            });
            return Ok(());
        }

        // Admitted non-Hangul base: stay idle so if a combining mark follows it can attach via
        // `ctx.prev` / `ctx.prev_start`.
        Ok(())
    }
}

impl RuleMachine for RepertoireMachine<'_> {
    fn push_scalar(
        &mut self,
        scalar: char,
        facts: ScalarFacts,
        ctx: &SharedContext,
        start: usize,
        end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let state = std::mem::replace(&mut self.state, RepState::Idle);
        match state {
            RepState::Idle => self.handle_fresh(scalar, facts, ctx, start, end, acct, emit),
            RepState::Outside(mut out) => {
                if facts.is_mark() && !out.boundaries.starts_cluster_props(facts.props) {
                    out.last_end = end;
                    self.state = RepState::Outside(out);
                    return Ok(());
                }
                self.last_handled_end = out.last_end;
                self.seen_handled = true;
                emit(
                    Event::complete(
                        out.start..out.last_end,
                        MatchKind::OutsideRepertoire { scalar: out.scalar },
                    ),
                    acct,
                )?;
                self.handle_fresh(scalar, facts, ctx, start, end, acct, emit)
            }
            RepState::Mark(mut run) => {
                if facts.is_mark() && !run.boundaries.starts_cluster_props(facts.props) {
                    self.feed_mark(&mut run, scalar, end);
                    self.state = RepState::Mark(run);
                    return Ok(());
                }
                self.flush_mark_run(run, acct, emit)?;
                self.handle_fresh(scalar, facts, ctx, start, end, acct, emit)
            }
            RepState::Hangul(mut hp) => {
                let (current, can_try_pair) = match hp.composed {
                    None => (hp.first, true),
                    Some((s, _, can_t)) => (s, can_t),
                };
                if can_try_pair
                    && let Some(syllable) =
                        admitted_hangul_pair(self.edition, current, Some((start, scalar)))?
                {
                    let can_t = hp.composed.is_none()
                        && self.edition.unicode().modern_hangul_lead(hp.first);
                    hp.composed = Some((syllable, end, can_t));
                    self.state = RepState::Hangul(hp);
                    return Ok(());
                }
                if facts.is_mark() {
                    self.flush_hangul(hp, Some((scalar, facts, start, end)), acct, emit)
                } else {
                    self.flush_hangul(hp, None, acct, emit)?;
                    self.handle_fresh(scalar, facts, ctx, start, end, acct, emit)
                }
            }
        }
    }

    fn finish(
        &mut self,
        _end: usize,
        acct: &mut Accounting<'_>,
        emit: &mut RuleSink<'_>,
    ) -> Result<(), Exhaustion> {
        let state = std::mem::replace(&mut self.state, RepState::Idle);
        match state {
            RepState::Idle => Ok(()),
            RepState::Outside(out) => {
                self.last_handled_end = out.last_end;
                self.seen_handled = true;
                emit(
                    Event::complete(
                        out.start..out.last_end,
                        MatchKind::OutsideRepertoire { scalar: out.scalar },
                    ),
                    acct,
                )
            }
            RepState::Mark(run) => self.flush_mark_run(run, acct, emit),
            RepState::Hangul(hp) => self.flush_hangul(hp, None, acct, emit),
        }
    }

    #[inline]
    fn is_idle(&self) -> bool {
        matches!(self.state, RepState::Idle)
    }
}

/// Run `repertoire` via [`RepertoireMachine`] over `text`.
pub(crate) fn run_repertoire(
    edition: Edition,
    repertoire: &Repertoire,
    delegated: DelegatedClasses,
    text: &str,
    acct: &mut Accounting<'_>,
    emit: &mut RuleSink<'_>,
) -> Result<(), Exhaustion> {
    let mut machine = RepertoireMachine::new(edition, repertoire, delegated);
    let mut ctx = SharedContext::new();
    for (at, scalar) in text.char_indices() {
        let end = at + scalar.len_utf8();
        let facts = ScalarFacts::of(edition, scalar);
        if !machine.is_idle() || machine.triggers(scalar, facts) {
            machine.push_scalar(scalar, facts, &ctx, at, end, acct, emit)?;
        }
        ctx.advance_prev_only(scalar);
        ctx.prev_start = at;
    }
    machine.finish(text.len(), acct, emit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_set_bitmask_is_copy_and_preserves_canonical_order() {
        let mut packs = PackSet::single(PackId::LATIN_TEXT);
        assert_eq!(packs.len(), 1);
        packs.insert(PackId::EAST_ASIAN_TEXT);
        packs.insert(PackId::LATIN_TEXT);
        assert_eq!(packs.len(), 2);
        assert!(packs.contains(PackId::EAST_ASIAN_TEXT));
        assert!(packs.contains(PackId::LATIN_TEXT));
        assert_eq!(
            packs.iter().collect::<Vec<_>>(),
            vec![PackId::EAST_ASIAN_TEXT, PackId::LATIN_TEXT]
        );
        let mut european = PackSet::single(PackId::CYRILLIC_TEXT);
        european.insert(PackId::GREEK_TEXT);
        european.insert(PackId::LATIN_TEXT);
        assert_eq!(
            PackSet::new([
                PackId::LATIN_TEXT,
                PackId::GREEK_TEXT,
                PackId::CYRILLIC_TEXT
            ]),
            Ok(european)
        );
        let mut multilingual = european;
        multilingual.insert(PackId::EAST_ASIAN_TEXT);
        assert_eq!(
            PackSet::new([
                PackId::EAST_ASIAN_TEXT,
                PackId::LATIN_TEXT,
                PackId::CYRILLIC_TEXT,
                PackId::GREEK_TEXT
            ]),
            Ok(multilingual)
        );
    }
}
