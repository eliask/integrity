//! Complete UCD scalar anatomy (`General_Category`, raw `Script`, raw `Script_Extensions`)
//! and bounded verified-prefix decoding for raw UTF-8/UTF-16 sources.

#[cfg(feature = "anatomy")]
use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};

use crate::{Edition, EditionBackend, MajorCategory, Meter};

/// All 30 Unicode `General_Category` two-letter values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum GeneralCategory {
    /// `Lu` — `Uppercase_Letter`
    Lu = 0,
    /// `Ll` — `Lowercase_Letter`
    Ll = 1,
    /// `Lt` — `Titlecase_Letter`
    Lt = 2,
    /// `Lm` — `Modifier_Letter`
    Lm = 3,
    /// `Lo` — `Other_Letter`
    Lo = 4,
    /// `Mn` — `Nonspacing_Mark`
    Mn = 5,
    /// `Mc` — `Spacing_Mark`
    Mc = 6,
    /// `Me` — `Enclosing_Mark`
    Me = 7,
    /// `Nd` — `Decimal_Number`
    Nd = 8,
    /// `Nl` — `Letter_Number`
    Nl = 9,
    /// `No` — `Other_Number`
    No = 10,
    /// `Pc` — `Connector_Punctuation`
    Pc = 11,
    /// `Pd` — `Dash_Punctuation`
    Pd = 12,
    /// `Ps` — `Open_Punctuation`
    Ps = 13,
    /// `Pe` — `Close_Punctuation`
    Pe = 14,
    /// `Pi` — `Initial_Punctuation`
    Pi = 15,
    /// `Pf` — `Final_Punctuation`
    Pf = 16,
    /// `Po` — `Other_Punctuation`
    Po = 17,
    /// `Sm` — `Math_Symbol`
    Sm = 18,
    /// `Sc` — `Currency_Symbol`
    Sc = 19,
    /// `Sk` — `Modifier_Symbol`
    Sk = 20,
    /// `So` — `Other_Symbol`
    So = 21,
    /// `Zs` — `Space_Separator`
    Zs = 22,
    /// `Zl` — `Line_Separator`
    Zl = 23,
    /// `Zp` — `Paragraph_Separator`
    Zp = 24,
    /// `Cc` — `Control`
    Cc = 25,
    /// `Cf` — `Format`
    Cf = 26,
    /// `Cs` — `Surrogate`
    Cs = 27,
    /// `Co` — `Private_Use`
    Co = 28,
    /// `Cn` — `Unassigned`
    Cn = 29,
}

impl GeneralCategory {
    /// All 30 standard two-letter `General_Category` variants.
    pub const ALL: [Self; 30] = [
        Self::Lu,
        Self::Ll,
        Self::Lt,
        Self::Lm,
        Self::Lo,
        Self::Mn,
        Self::Mc,
        Self::Me,
        Self::Nd,
        Self::Nl,
        Self::No,
        Self::Pc,
        Self::Pd,
        Self::Ps,
        Self::Pe,
        Self::Pi,
        Self::Pf,
        Self::Po,
        Self::Sm,
        Self::Sc,
        Self::Sk,
        Self::So,
        Self::Zs,
        Self::Zl,
        Self::Zp,
        Self::Cc,
        Self::Cf,
        Self::Cs,
        Self::Co,
        Self::Cn,
    ];

    #[cfg(feature = "anatomy")]
    pub(crate) const fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::Lu),
            1 => Some(Self::Ll),
            2 => Some(Self::Lt),
            3 => Some(Self::Lm),
            4 => Some(Self::Lo),
            5 => Some(Self::Mn),
            6 => Some(Self::Mc),
            7 => Some(Self::Me),
            8 => Some(Self::Nd),
            9 => Some(Self::Nl),
            10 => Some(Self::No),
            11 => Some(Self::Pc),
            12 => Some(Self::Pd),
            13 => Some(Self::Ps),
            14 => Some(Self::Pe),
            15 => Some(Self::Pi),
            16 => Some(Self::Pf),
            17 => Some(Self::Po),
            18 => Some(Self::Sm),
            19 => Some(Self::Sc),
            20 => Some(Self::Sk),
            21 => Some(Self::So),
            22 => Some(Self::Zs),
            23 => Some(Self::Zl),
            24 => Some(Self::Zp),
            25 => Some(Self::Cc),
            26 => Some(Self::Cf),
            27 => Some(Self::Cs),
            28 => Some(Self::Co),
            29 => Some(Self::Cn),
            _ => None,
        }
    }

    /// Standard two-letter UCD short property value (for example `"Lu"`).
    pub const fn code(self) -> &'static str {
        match self {
            Self::Lu => "Lu",
            Self::Ll => "Ll",
            Self::Lt => "Lt",
            Self::Lm => "Lm",
            Self::Lo => "Lo",
            Self::Mn => "Mn",
            Self::Mc => "Mc",
            Self::Me => "Me",
            Self::Nd => "Nd",
            Self::Nl => "Nl",
            Self::No => "No",
            Self::Pc => "Pc",
            Self::Pd => "Pd",
            Self::Ps => "Ps",
            Self::Pe => "Pe",
            Self::Pi => "Pi",
            Self::Pf => "Pf",
            Self::Po => "Po",
            Self::Sm => "Sm",
            Self::Sc => "Sc",
            Self::Sk => "Sk",
            Self::So => "So",
            Self::Zs => "Zs",
            Self::Zl => "Zl",
            Self::Zp => "Zp",
            Self::Cc => "Cc",
            Self::Cf => "Cf",
            Self::Cs => "Cs",
            Self::Co => "Co",
            Self::Cn => "Cn",
        }
    }

    /// Standard UCD long property value alias (for example `"Uppercase_Letter"`).
    pub const fn full_name(self) -> &'static str {
        match self {
            Self::Lu => "Uppercase_Letter",
            Self::Ll => "Lowercase_Letter",
            Self::Lt => "Titlecase_Letter",
            Self::Lm => "Modifier_Letter",
            Self::Lo => "Other_Letter",
            Self::Mn => "Nonspacing_Mark",
            Self::Mc => "Spacing_Mark",
            Self::Me => "Enclosing_Mark",
            Self::Nd => "Decimal_Number",
            Self::Nl => "Letter_Number",
            Self::No => "Other_Number",
            Self::Pc => "Connector_Punctuation",
            Self::Pd => "Dash_Punctuation",
            Self::Ps => "Open_Punctuation",
            Self::Pe => "Close_Punctuation",
            Self::Pi => "Initial_Punctuation",
            Self::Pf => "Final_Punctuation",
            Self::Po => "Other_Punctuation",
            Self::Sm => "Math_Symbol",
            Self::Sc => "Currency_Symbol",
            Self::Sk => "Modifier_Symbol",
            Self::So => "Other_Symbol",
            Self::Zs => "Space_Separator",
            Self::Zl => "Line_Separator",
            Self::Zp => "Paragraph_Separator",
            Self::Cc => "Control",
            Self::Cf => "Format",
            Self::Cs => "Surrogate",
            Self::Co => "Private_Use",
            Self::Cn => "Unassigned",
        }
    }

    /// Look up a `GeneralCategory` from its two-letter UCD short code.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "Lu" => Some(Self::Lu),
            "Ll" => Some(Self::Ll),
            "Lt" => Some(Self::Lt),
            "Lm" => Some(Self::Lm),
            "Lo" => Some(Self::Lo),
            "Mn" => Some(Self::Mn),
            "Mc" => Some(Self::Mc),
            "Me" => Some(Self::Me),
            "Nd" => Some(Self::Nd),
            "Nl" => Some(Self::Nl),
            "No" => Some(Self::No),
            "Pc" => Some(Self::Pc),
            "Pd" => Some(Self::Pd),
            "Ps" => Some(Self::Ps),
            "Pe" => Some(Self::Pe),
            "Pi" => Some(Self::Pi),
            "Pf" => Some(Self::Pf),
            "Po" => Some(Self::Po),
            "Sm" => Some(Self::Sm),
            "Sc" => Some(Self::Sc),
            "Sk" => Some(Self::Sk),
            "So" => Some(Self::So),
            "Zs" => Some(Self::Zs),
            "Zl" => Some(Self::Zl),
            "Zp" => Some(Self::Zp),
            "Cc" => Some(Self::Cc),
            "Cf" => Some(Self::Cf),
            "Cs" => Some(Self::Cs),
            "Co" => Some(Self::Co),
            "Cn" => Some(Self::Cn),
            _ => None,
        }
    }

    /// Coarse major category group (`L`, `M`, `N`, `P`, `S`, `Z`, or `C`).
    pub const fn major_category(self) -> MajorCategory {
        match self {
            Self::Lu | Self::Ll | Self::Lt | Self::Lm | Self::Lo => MajorCategory::Letter,
            Self::Mn | Self::Mc | Self::Me => MajorCategory::Mark,
            Self::Nd | Self::Nl | Self::No => MajorCategory::Number,
            Self::Pc | Self::Pd | Self::Ps | Self::Pe | Self::Pi | Self::Pf | Self::Po => {
                MajorCategory::Punctuation
            }
            Self::Sm | Self::Sc | Self::Sk | Self::So => MajorCategory::Symbol,
            Self::Zs | Self::Zl | Self::Zp => MajorCategory::Separator,
            Self::Cc | Self::Cf | Self::Cs | Self::Co | Self::Cn => MajorCategory::Other,
        }
    }

    /// Whether this category is a letter (`Lu`, `Ll`, `Lt`, `Lm`, or `Lo`).
    pub const fn is_letter(self) -> bool {
        matches!(self, Self::Lu | Self::Ll | Self::Lt | Self::Lm | Self::Lo)
    }

    /// Whether this category is a cased letter (`Lu`, `Ll`, or `Lt`).
    pub const fn is_cased_letter(self) -> bool {
        matches!(self, Self::Lu | Self::Ll | Self::Lt)
    }

    /// Whether this category is a combining mark (`Mn`, `Mc`, or `Me`).
    pub const fn is_combining_mark(self) -> bool {
        matches!(self, Self::Mn | Self::Mc | Self::Me)
    }

    /// Alias for [`Self::is_combining_mark`].
    pub const fn is_mark(self) -> bool {
        self.is_combining_mark()
    }

    /// Whether this category is a number (`Nd`, `Nl`, or `No`).
    pub const fn is_number(self) -> bool {
        matches!(self, Self::Nd | Self::Nl | Self::No)
    }

    /// Whether this category is punctuation (`Pc`, `Pd`, `Ps`, `Pe`, `Pi`, `Pf`, or `Po`).
    pub const fn is_punctuation(self) -> bool {
        matches!(
            self,
            Self::Pc | Self::Pd | Self::Ps | Self::Pe | Self::Pi | Self::Pf | Self::Po
        )
    }

    /// Whether this category is a symbol (`Sm`, `Sc`, `Sk`, or `So`).
    pub const fn is_symbol(self) -> bool {
        matches!(self, Self::Sm | Self::Sc | Self::Sk | Self::So)
    }

    /// Whether this category is a separator (`Zs`, `Zl`, or `Zp`).
    pub const fn is_separator(self) -> bool {
        matches!(self, Self::Zs | Self::Zl | Self::Zp)
    }

    /// Whether this category is in the `Other` major group (`Cc`, `Cf`, `Cs`, `Co`, or `Cn`).
    pub const fn is_other(self) -> bool {
        matches!(self, Self::Cc | Self::Cf | Self::Cs | Self::Co | Self::Cn)
    }
}

impl fmt::Display for GeneralCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// Raw UCD `Script` value (including `Zyyy`, `Zinh`, and `Zzzz`) of one edition.
///
/// Script numbering is local to an edition, so a value carries its edition and reads its code and
/// name from that edition's tables.
#[derive(Clone, Copy)]
pub struct RawScript {
    backend: &'static EditionBackend,
    id: u16,
}

impl RawScript {
    #[cfg(feature = "anatomy")]
    pub(crate) const fn new(backend: &'static EditionBackend, id: u16) -> Self {
        Self { backend, id }
    }

    /// Its position among the edition's scripts, in the order of `Edition::raw_scripts`.
    pub const fn index(self) -> usize {
        self.id as usize
    }

    #[cfg(feature = "anatomy")]
    fn tables(self) -> Option<&'static AnatomyTables> {
        self.backend.anatomy
    }

    /// The edition whose tables define this script value.
    pub const fn edition(self) -> Edition {
        Edition {
            backend: self.backend,
        }
    }

    /// Four-letter ISO-15924 / UCD short script code (for example `"Latn"`, `"Zyyy"`, `"Zzzz"`).
    pub fn code(self) -> &'static str {
        #[cfg(feature = "anatomy")]
        {
            self.tables()
                .and_then(|tables| tables.raw_script_code(self.id))
                .unwrap_or("")
        }
        #[cfg(not(feature = "anatomy"))]
        {
            ""
        }
    }

    /// UCD long script alias (for example `"Latin"`, `"Common"`, `"Unknown"`).
    pub fn name(self) -> &'static str {
        #[cfg(feature = "anatomy")]
        {
            self.tables()
                .and_then(|tables| tables.raw_script_name(self.id))
                .unwrap_or("")
        }
        #[cfg(not(feature = "anatomy"))]
        {
            ""
        }
    }

    /// Whether this script is `Common` (`Zyyy`).
    pub fn is_common(self) -> bool {
        #[cfg(feature = "anatomy")]
        {
            self.tables()
                .is_some_and(|tables| tables.common_id == self.id)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            false
        }
    }

    /// Whether this script is `Inherited` (`Zinh`).
    pub fn is_inherited(self) -> bool {
        #[cfg(feature = "anatomy")]
        {
            self.tables()
                .is_some_and(|tables| tables.inherited_id == self.id)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            false
        }
    }

    /// Whether this script is `Unknown` (`Zzzz`).
    pub fn is_unknown(self) -> bool {
        #[cfg(feature = "anatomy")]
        {
            self.tables()
                .is_some_and(|tables| tables.unknown_id == self.id)
        }
        #[cfg(not(feature = "anatomy"))]
        {
            false
        }
    }
}

impl PartialEq for RawScript {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.backend.id == other.backend.id
    }
}

impl Eq for RawScript {}

impl PartialOrd for RawScript {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Orders by edition ID, then by code within the edition.
impl Ord for RawScript {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.backend
            .id
            .cmp(other.backend.id)
            .then(self.id.cmp(&other.id))
    }
}

impl Hash for RawScript {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.backend.id.hash(state);
        self.id.hash(state);
    }
}

impl fmt::Debug for RawScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        if code.is_empty() {
            f.debug_tuple("RawScript").field(&self.id).finish()
        } else {
            f.debug_tuple("RawScript").field(&code).finish()
        }
    }
}

impl fmt::Display for RawScript {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// The raw UCD `Script_Extensions` value of one scalar under one edition, in ascending code order.
#[derive(Clone, Copy)]
pub struct ScriptExtensions {
    backend: &'static EditionBackend,
    ids: &'static [u16],
}

impl ScriptExtensions {
    #[cfg(feature = "anatomy")]
    pub(crate) const fn new(backend: &'static EditionBackend, ids: &'static [u16]) -> Self {
        Self { backend, ids }
    }

    /// Number of scripts in the value.
    pub const fn len(self) -> usize {
        self.ids.len()
    }

    /// Whether the value names no script. A table value is never empty.
    pub const fn is_empty(self) -> bool {
        self.ids.is_empty()
    }

    /// The scripts, in ascending code order.
    pub fn iter(self) -> impl ExactSizeIterator<Item = RawScript> + Clone + use<> {
        let backend = self.backend;
        self.ids.iter().map(move |&id| RawScript { backend, id })
    }

    /// Whether `script` is one of the scripts.
    pub fn contains(self, script: RawScript) -> bool {
        self.iter().any(|candidate| candidate == script)
    }
}

impl PartialEq for ScriptExtensions {
    fn eq(&self, other: &Self) -> bool {
        self.ids == other.ids && self.backend.id == other.backend.id
    }
}

impl Eq for ScriptExtensions {}

impl PartialOrd for ScriptExtensions {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Orders by edition ID, then lexicographically by script code.
impl Ord for ScriptExtensions {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.backend
            .id
            .cmp(other.backend.id)
            .then_with(|| self.ids.cmp(other.ids))
    }
}

impl Hash for ScriptExtensions {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.backend.id.hash(state);
        self.ids.hash(state);
    }
}

impl fmt::Debug for ScriptExtensions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(feature = "anatomy")]
pub(crate) struct AnatomyTables {
    pub top: &'static [u8],
    pub mid: &'static [u16],
    pub pages: &'static [u16],
    pub leaf: &'static [u32],
    pub script_extensions: &'static [u16],
    pub script_codes: &'static [u8],
    pub script_names_bytes: &'static [u8],
    pub script_names_offsets: &'static [u16],
    pub script_count: u16,
    pub common_id: u16,
    pub inherited_id: u16,
    pub unknown_id: u16,
}

#[cfg(feature = "anatomy")]
impl AnatomyTables {
    #[inline]
    fn lookup(&self, scalar: char) -> Option<u32> {
        let cp = usize::try_from(u32::from(scalar)).ok()?;
        let &group = self.top.get(cp >> 9)?;
        let &page = self
            .mid
            .get((usize::from(group) << 5) | ((cp >> 4) & 0x1F))?;
        let &row = self.pages.get((usize::from(page) << 4) | (cp & 0x0F))?;
        self.leaf.get(usize::from(row)).copied()
    }

    pub(crate) fn general_category(&self, scalar: char) -> Option<GeneralCategory> {
        let packed = self.lookup(scalar)?;
        let gc_id = u8::try_from(packed & 0x1F).ok()?;
        GeneralCategory::from_u8(gc_id)
    }

    pub(crate) fn raw_script(&self, scalar: char) -> Option<u16> {
        let packed = self.lookup(scalar)?;
        let sc_id = u16::try_from((packed >> 5) & 0x1FF).ok()?;
        (sc_id < self.script_count).then_some(sc_id)
    }

    pub(crate) fn script_extensions(&self, scalar: char) -> Option<&'static [u16]> {
        let packed = self.lookup(scalar)?;
        let start = usize::try_from((packed >> 14) & 0xFFF).ok()?;
        let len = usize::try_from((packed >> 26) & 0x3F).ok()?;
        let end = start.checked_add(len)?;
        self.script_extensions.get(start..end)
    }

    pub(crate) fn raw_script_code(&self, id: u16) -> Option<&'static str> {
        if id >= self.script_count {
            return None;
        }
        let start = usize::from(id).checked_mul(4)?;
        let end = start.checked_add(4)?;
        let bytes = self.script_codes.get(start..end)?;
        std::str::from_utf8(bytes).ok()
    }

    pub(crate) fn raw_script_name(&self, id: u16) -> Option<&'static str> {
        if id >= self.script_count {
            return None;
        }
        let idx = usize::from(id);
        let start = usize::from(*self.script_names_offsets.get(idx)?);
        let end = usize::from(*self.script_names_offsets.get(idx.checked_add(1)?)?);
        let bytes = self.script_names_bytes.get(start..end)?;
        std::str::from_utf8(bytes).ok()
    }

    pub(crate) fn raw_script_from_code(&self, code: &str) -> Option<u16> {
        let target = code.as_bytes();
        if target.len() != 4 {
            return None;
        }
        let mut lo = 0usize;
        let mut hi = usize::from(self.script_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let start = mid.checked_mul(4)?;
            let end = start.checked_add(4)?;
            let entry = self.script_codes.get(start..end)?;
            match entry.cmp(target) {
                Ordering::Equal => return u16::try_from(mid).ok(),
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

#[cfg(all(feature = "edition-u18", feature = "anatomy"))]
pub(crate) static U18_ANATOMY_TABLES: AnatomyTables = AnatomyTables {
    top: crate::generated_anatomy::ANATOMY_TOP,
    mid: crate::generated_anatomy::ANATOMY_MID,
    pages: crate::generated_anatomy::ANATOMY_PAGES,
    leaf: crate::generated_anatomy::ANATOMY_LEAF,
    script_extensions: crate::generated_anatomy::ANATOMY_SCRIPT_EXTENSIONS,
    script_codes: crate::generated_anatomy::RAW_SCRIPT_CODES,
    script_names_bytes: crate::generated_anatomy::RAW_SCRIPT_NAMES_BYTES,
    script_names_offsets: crate::generated_anatomy::RAW_SCRIPT_NAMES_OFFSETS,
    script_count: crate::generated_anatomy::RAW_SCRIPT_COUNT,
    common_id: crate::generated_anatomy::RAW_SCRIPT_COMMON_ID,
    inherited_id: crate::generated_anatomy::RAW_SCRIPT_INHERITED_ID,
    unknown_id: crate::generated_anatomy::RAW_SCRIPT_UNKNOWN_ID,
};

/// Raw encoded source input for bounded verified-prefix decoding.
///
/// Byte encodings (`Utf8`, `Utf16Le`, `Utf16Be`) emit half-open spans `[start, end)` in native
/// byte offsets; `Utf16Units` emits half-open spans in native `u16` code-unit offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawSource<'a> {
    Utf8(&'a [u8]),
    Utf16Le(&'a [u8]),
    Utf16Be(&'a [u8]),
    Utf16Units(&'a [u16]),
}

impl<'a> RawSource<'a> {
    /// Wrap raw UTF-8 bytes.
    pub const fn utf8(bytes: &'a [u8]) -> Self {
        Self::Utf8(bytes)
    }

    /// Wrap raw UTF-16LE bytes.
    pub const fn utf16_le(bytes: &'a [u8]) -> Self {
        Self::Utf16Le(bytes)
    }

    /// Wrap raw UTF-16BE bytes.
    pub const fn utf16_be(bytes: &'a [u8]) -> Self {
        Self::Utf16Be(bytes)
    }

    /// Wrap native-endian UTF-16 code units.
    pub const fn utf16_units(units: &'a [u16]) -> Self {
        Self::Utf16Units(units)
    }

    /// Total length in native units (bytes for byte encodings, `u16` units for [`Self::Utf16Units`]).
    pub const fn len(&self) -> usize {
        match self {
            Self::Utf8(b) | Self::Utf16Le(b) | Self::Utf16Be(b) => b.len(),
            Self::Utf16Units(u) => u.len(),
        }
    }

    /// Whether the source has zero bytes or code units.
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Strictly decoded Unicode scalar paired with its half-open source span `[start, end)` in native
/// bytes or `u16` units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DecodedScalar {
    pub scalar: char,
    pub start: usize,
    pub end: usize,
}

/// Reason strict decoding stopped before consuming the full source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DecodeFailureReason {
    /// Ill-formed UTF-8 lead or continuation byte (span is the maximal subpart).
    InvalidUtf8,
    /// Valid UTF-8 lead/prefix truncated at end of input.
    TruncatedUtf8,
    /// UTF-16 high surrogate (`U+D800..=U+DBFF`) not followed by a low surrogate.
    UnpairedHighSurrogate,
    /// UTF-16 high surrogate (`U+D800..=U+DBFF`) truncated before a complete following unit.
    TruncatedHighSurrogate,
    /// UTF-16 low surrogate (`U+DC00..=U+DFFF`) without a preceding high surrogate.
    UnpairedLowSurrogate,
    /// UTF-16 byte stream ended with a single trailing byte.
    OddUtf16ByteLength,
}

impl DecodeFailureReason {
    /// Stable short human-readable description of the failure reason.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidUtf8 => "invalid UTF-8 byte sequence",
            Self::TruncatedUtf8 => "truncated UTF-8 byte sequence",
            Self::UnpairedHighSurrogate => "unpaired UTF-16 high surrogate",
            Self::TruncatedHighSurrogate => "truncated UTF-16 surrogate pair",
            Self::UnpairedLowSurrogate => "unpaired UTF-16 low surrogate",
            Self::OddUtf16ByteLength => "odd UTF-16 byte length",
        }
    }
}

impl fmt::Display for DecodeFailureReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Exact offending span `[start, end)` and reason where strict decoding stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DecodeFailure {
    pub start: usize,
    pub end: usize,
    pub reason: DecodeFailureReason,
}

impl fmt::Display for DecodeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at [{}..{})", self.reason, self.start, self.end)
    }
}

/// Outcome of observing the verified prefix of a [`RawSource`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecodePrefixOutcome {
    /// Entire source decoded strictly without encoding errors.
    Complete { consumed: usize },
    /// Decoding stopped cleanly at the first offending sequence; `valid_prefix_end == failure.start`.
    Invalid {
        valid_prefix_end: usize,
        failure: DecodeFailure,
    },
}

/// Observe the strict verified scalar prefix of `input` under `meter`.
///
/// Emits each strictly decoded scalar with its exact half-open native source span `[start, end)`
/// and stops cleanly at the first malformed sequence, returning its exact offending span
/// `[failure.start, failure.end)` and [`DecodeFailureReason`] without guessing past the error.
/// Byte-order marks (`U+FEFF`) are emitted as ordinary scalars at their native source spans so
/// callers retain exact coordinates.
pub fn observe_verified_prefix<M: Meter + ?Sized, E: From<M::Error>>(
    input: RawSource<'_>,
    meter: &mut M,
    mut visit: impl FnMut(DecodedScalar, &mut M) -> Result<(), E>,
) -> Result<DecodePrefixOutcome, E> {
    match input {
        RawSource::Utf8(bytes) => observe_utf8(bytes, meter, &mut visit),
        RawSource::Utf16Le(bytes) => {
            observe_utf16_bytes(bytes, Utf16Endian::Little, meter, &mut visit)
        }
        RawSource::Utf16Be(bytes) => {
            observe_utf16_bytes(bytes, Utf16Endian::Big, meter, &mut visit)
        }
        RawSource::Utf16Units(units) => observe_utf16_units(units, meter, &mut visit),
    }
}

fn observe_utf8<M: Meter + ?Sized, E: From<M::Error>>(
    bytes: &[u8],
    meter: &mut M,
    visit: &mut impl FnMut(DecodedScalar, &mut M) -> Result<(), E>,
) -> Result<DecodePrefixOutcome, E> {
    let mut pos = 0usize;
    while let Some(&b0) = bytes.get(pos) {
        meter.charge(1).map_err(E::from)?;
        let (expected_cont, second_range) = match b0 {
            0x00..=0x7F => {
                let next = pos.saturating_add(1);
                visit(
                    DecodedScalar {
                        scalar: char::from(b0),
                        start: pos,
                        end: next,
                    },
                    meter,
                )?;
                pos = next;
                continue;
            }
            0xC2..=0xDF => (1usize, 0x80u8..=0xBF),
            0xE0 => (2, 0xA0..=0xBF),
            0xE1..=0xEC | 0xEE..=0xEF => (2, 0x80..=0xBF),
            0xED => (2, 0x80..=0x9F),
            0xF0 => (3, 0x90..=0xBF),
            0xF1..=0xF3 => (3, 0x80..=0xBF),
            0xF4 => (3, 0x80..=0x8F),
            _ => {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: pos.saturating_add(1),
                        reason: DecodeFailureReason::InvalidUtf8,
                    },
                });
            }
        };

        let mut cp = match expected_cont {
            1 => u32::from(b0) & 0x1F,
            2 => u32::from(b0) & 0x0F,
            _ => u32::from(b0) & 0x07,
        };

        for k in 1..=expected_cont {
            let cont_pos = pos.saturating_add(k);
            let Some(&bk) = bytes.get(cont_pos) else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: cont_pos,
                        reason: DecodeFailureReason::TruncatedUtf8,
                    },
                });
            };
            meter.charge(1).map_err(E::from)?;
            let valid = if k == 1 {
                second_range.contains(&bk)
            } else {
                (0x80..=0xBF).contains(&bk)
            };
            if !valid {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: cont_pos,
                        reason: DecodeFailureReason::InvalidUtf8,
                    },
                });
            }
            cp = (cp << 6) | (u32::from(bk) & 0x3F);
        }

        let next = pos.saturating_add(1 + expected_cont);
        let Some(scalar) = char::from_u32(cp) else {
            return Ok(DecodePrefixOutcome::Invalid {
                valid_prefix_end: pos,
                failure: DecodeFailure {
                    start: pos,
                    end: next,
                    reason: DecodeFailureReason::InvalidUtf8,
                },
            });
        };
        visit(
            DecodedScalar {
                scalar,
                start: pos,
                end: next,
            },
            meter,
        )?;
        pos = next;
    }
    Ok(DecodePrefixOutcome::Complete { consumed: pos })
}

#[derive(Clone, Copy)]
enum Utf16Endian {
    Little,
    Big,
}

impl Utf16Endian {
    const fn decode_unit(self, bytes: [u8; 2]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes(bytes),
            Self::Big => u16::from_be_bytes(bytes),
        }
    }
}

fn decode_surrogate_pair(hi: u16, lo: u16) -> Option<char> {
    if !(0xD800..=0xDBFF).contains(&hi) || !(0xDC00..=0xDFFF).contains(&lo) {
        return None;
    }
    let hi_bits = u32::from(hi - 0xD800);
    let lo_bits = u32::from(lo - 0xDC00);
    char::from_u32(0x10000 + ((hi_bits << 10) | lo_bits))
}

fn observe_utf16_bytes<M: Meter + ?Sized, E: From<M::Error>>(
    bytes: &[u8],
    endian: Utf16Endian,
    meter: &mut M,
    visit: &mut impl FnMut(DecodedScalar, &mut M) -> Result<(), E>,
) -> Result<DecodePrefixOutcome, E> {
    let mut pos = 0usize;
    while let Some(b0) = bytes.get(pos).copied() {
        let Some(b1) = bytes.get(pos.saturating_add(1)).copied() else {
            meter.charge(1).map_err(E::from)?;
            return Ok(DecodePrefixOutcome::Invalid {
                valid_prefix_end: pos,
                failure: DecodeFailure {
                    start: pos,
                    end: pos.saturating_add(1),
                    reason: DecodeFailureReason::OddUtf16ByteLength,
                },
            });
        };
        meter.charge(1).map_err(E::from)?;
        let unit = endian.decode_unit([b0, b1]);
        let unit_end = pos.saturating_add(2);

        if (0xDC00..=0xDFFF).contains(&unit) {
            return Ok(DecodePrefixOutcome::Invalid {
                valid_prefix_end: pos,
                failure: DecodeFailure {
                    start: pos,
                    end: unit_end,
                    reason: DecodeFailureReason::UnpairedLowSurrogate,
                },
            });
        }

        let (scalar, next) = if (0xD800..=0xDBFF).contains(&unit) {
            let Some(lo_b0) = bytes.get(unit_end).copied() else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::TruncatedHighSurrogate,
                    },
                });
            };
            let Some(lo_b1) = bytes.get(unit_end.saturating_add(1)).copied() else {
                meter.charge(1).map_err(E::from)?;
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::TruncatedHighSurrogate,
                    },
                });
            };
            meter.charge(1).map_err(E::from)?;
            let lo = endian.decode_unit([lo_b0, lo_b1]);
            let Some(ch) = decode_surrogate_pair(unit, lo) else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::UnpairedHighSurrogate,
                    },
                });
            };
            (ch, pos.saturating_add(4))
        } else {
            let Some(ch) = char::from_u32(u32::from(unit)) else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::UnpairedHighSurrogate,
                    },
                });
            };
            (ch, unit_end)
        };

        visit(
            DecodedScalar {
                scalar,
                start: pos,
                end: next,
            },
            meter,
        )?;
        pos = next;
    }
    Ok(DecodePrefixOutcome::Complete { consumed: pos })
}

fn observe_utf16_units<M: Meter + ?Sized, E: From<M::Error>>(
    units: &[u16],
    meter: &mut M,
    visit: &mut impl FnMut(DecodedScalar, &mut M) -> Result<(), E>,
) -> Result<DecodePrefixOutcome, E> {
    let mut pos = 0usize;
    while let Some(&unit) = units.get(pos) {
        meter.charge(1).map_err(E::from)?;
        let unit_end = pos.saturating_add(1);

        if (0xDC00..=0xDFFF).contains(&unit) {
            return Ok(DecodePrefixOutcome::Invalid {
                valid_prefix_end: pos,
                failure: DecodeFailure {
                    start: pos,
                    end: unit_end,
                    reason: DecodeFailureReason::UnpairedLowSurrogate,
                },
            });
        }

        let (scalar, next) = if (0xD800..=0xDBFF).contains(&unit) {
            let Some(&lo) = units.get(unit_end) else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::TruncatedHighSurrogate,
                    },
                });
            };
            meter.charge(1).map_err(E::from)?;
            let Some(ch) = decode_surrogate_pair(unit, lo) else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::UnpairedHighSurrogate,
                    },
                });
            };
            (ch, pos.saturating_add(2))
        } else {
            let Some(ch) = char::from_u32(u32::from(unit)) else {
                return Ok(DecodePrefixOutcome::Invalid {
                    valid_prefix_end: pos,
                    failure: DecodeFailure {
                        start: pos,
                        end: unit_end,
                        reason: DecodeFailureReason::UnpairedHighSurrogate,
                    },
                });
            };
            (ch, unit_end)
        };

        visit(
            DecodedScalar {
                scalar,
                start: pos,
                end: next,
            },
            meter,
        )?;
        pos = next;
    }
    Ok(DecodePrefixOutcome::Complete { consumed: pos })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic, clippy::unwrap_used)]

    use super::*;
    #[cfg(feature = "edition-u18")]
    use crate::Edition;
    use crate::{WorkBudget, WorkExhausted};

    #[test]
    fn general_category_metadata_round_trips() {
        assert_eq!(GeneralCategory::ALL.len(), 30);
        for (idx, &gc) in GeneralCategory::ALL.iter().enumerate() {
            assert_eq!(usize::from(gc as u8), idx);
            assert_eq!(GeneralCategory::from_code(gc.code()), Some(gc));
            assert_eq!(gc.to_string(), gc.code());
            assert!(!gc.full_name().is_empty());
        }
        assert_eq!(GeneralCategory::from_code("LC"), None);
        assert_eq!(GeneralCategory::from_code("XX"), None);
        assert!(GeneralCategory::Lu.is_letter());
        assert!(GeneralCategory::Lu.is_cased_letter());
        assert!(!GeneralCategory::Lo.is_cased_letter());
        assert!(GeneralCategory::Lo.is_letter());
        assert!(GeneralCategory::Mn.is_combining_mark());
        assert!(GeneralCategory::Mc.is_mark());
        assert!(GeneralCategory::Me.is_mark());
        assert!(GeneralCategory::Nd.is_number());
        assert!(GeneralCategory::Po.is_punctuation());
        assert!(GeneralCategory::Sm.is_symbol());
        assert!(GeneralCategory::Zs.is_separator());
        assert!(GeneralCategory::Cs.is_other());
        assert_eq!(GeneralCategory::Cs.code(), "Cs");
        assert_eq!(GeneralCategory::Cs.full_name(), "Surrogate");
    }

    #[cfg(feature = "edition-u18")]
    #[test]
    fn edition_anatomy_feature_gating() {
        let u18 = Edition::U18_0_2026;
        assert_eq!(u18.has_anatomy(), cfg!(feature = "anatomy"));
        if !cfg!(feature = "anatomy") {
            assert_eq!(u18.general_category('A'), None);
            assert_eq!(u18.raw_script('A'), None);
            assert_eq!(u18.script_extensions('A'), None);
            assert_eq!(u18.raw_script_from_code("Latn"), None);
        } else {
            assert_eq!(u18.general_category('A'), Some(GeneralCategory::Lu));
            let latn = u18.raw_script('A').unwrap();
            assert_eq!(latn.code(), "Latn");
            assert_eq!(latn.name(), "Latin");
            assert_eq!(u18.raw_script_from_code("Latn"), Some(latn));
            assert_eq!(
                u18.script_extensions('A')
                    .map(|scx| scx.iter().collect::<Vec<_>>()),
                Some(vec![latn])
            );
            assert_eq!(u18.raw_script_from_code("Nope"), None);
            assert_eq!(u18.raw_script_from_code("Lat"), None);

            // Unassigned Cn has Script = Unknown (Zzzz) and Script_Extensions = [Zzzz].
            let zzzz = u18.raw_script('\u{0378}').unwrap();
            assert_eq!(u18.general_category('\u{0378}'), Some(GeneralCategory::Cn));
            assert!(zzzz.is_unknown());
            assert_eq!(zzzz.code(), "Zzzz");
            assert_eq!(zzzz.name(), "Unknown");
            assert_eq!(
                u18.script_extensions('\u{0378}')
                    .map(|scx| scx.iter().collect::<Vec<_>>()),
                Some(vec![zzzz])
            );

            // Common (Zyyy) vs Inherited (Zinh) vs explicit Script_Extensions.
            let zyyy = u18.raw_script(' ').unwrap();
            assert!(zyyy.is_common());
            assert_eq!(zyyy.code(), "Zyyy");
            assert_eq!(
                u18.script_extensions(' ')
                    .map(|scx| scx.iter().collect::<Vec<_>>()),
                Some(vec![zyyy])
            );

            let zinh = u18.raw_script('\u{200D}').unwrap();
            assert!(zinh.is_inherited());
            assert_eq!(zinh.code(), "Zinh");

            // U+0342: Script=Zinh, Script_Extensions={Grek}
            let grek = u18.raw_script_from_code("Grek").unwrap();
            assert_eq!(u18.raw_script('\u{0342}'), Some(zinh));
            assert_eq!(
                u18.script_extensions('\u{0342}')
                    .map(|scx| scx.iter().collect::<Vec<_>>()),
                Some(vec![grek])
            );

            // U+00B7: Script=Zyyy, Script_Extensions={Avst, Cari, ..., Shaw}
            assert_eq!(u18.raw_script('\u{00B7}'), Some(zyyy));
            let b7_scx = u18.script_extensions('\u{00B7}').unwrap();
            assert!(b7_scx.contains(latn));
            assert!(b7_scx.contains(grek));
            assert!(!b7_scx.contains(zyyy));
        }
    }

    #[cfg(all(feature = "edition-u18", feature = "anatomy"))]
    #[test]
    fn exhaustive_anatomy_matches_ucd_for_all_1_112_064_scalars() {
        use std::collections::{BTreeMap, BTreeSet};

        const UNICODE_DATA: &str = include_str!("../tools/ucd-18.0.0/UnicodeData.txt");
        const SCRIPTS_TXT: &str = include_str!("../tools/ucd-18.0.0/Scripts.txt");
        const SCRIPT_EXTENSIONS_TXT: &str =
            include_str!("../tools/ucd-18.0.0/ScriptExtensions.txt");
        const PROPERTY_VALUE_ALIASES: &str =
            include_str!("../tools/ucd-18.0.0/PropertyValueAliases.txt");

        fn parse_span(field: &str) -> (u32, u32) {
            if let Some((start, end)) = field.split_once("..") {
                (
                    u32::from_str_radix(start.trim(), 16).unwrap(),
                    u32::from_str_radix(end.trim(), 16).unwrap(),
                )
            } else {
                let v = u32::from_str_radix(field.trim(), 16).unwrap();
                (v, v)
            }
        }

        let edition = Edition::U18_0_2026;
        assert!(edition.has_anatomy());

        // 1. Parse PropertyValueAliases.txt for gc and sc.
        let mut gc_aliases = BTreeMap::<String, String>::new();
        let mut sc_short_to_long = BTreeMap::<String, String>::new();
        let mut sc_long_to_short = BTreeMap::<String, String>::new();
        for line in PROPERTY_VALUE_ALIASES.lines() {
            let content = line.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            let fields: Vec<&str> = content.split(';').map(str::trim).collect();
            match *fields.first().unwrap() {
                "gc" => {
                    let short = *fields.get(1).unwrap();
                    let long = *fields.get(2).unwrap();
                    if short.len() == 2 && short != "LC" {
                        gc_aliases.insert(short.to_owned(), long.to_owned());
                    }
                }
                "sc" => {
                    let short = *fields.get(1).unwrap();
                    let long = *fields.get(2).unwrap();
                    sc_short_to_long.insert(short.to_owned(), long.to_owned());
                    sc_long_to_short.insert(long.to_owned(), short.to_owned());
                }
                _ => {}
            }
        }
        assert_eq!(gc_aliases.len(), 30);
        for &gc in &GeneralCategory::ALL {
            assert_eq!(
                gc_aliases.get(gc.code()).map(String::as_str),
                Some(gc.full_name())
            );
        }
        for (short, long) in &sc_short_to_long {
            let rs = edition.raw_script_from_code(short).unwrap();
            assert_eq!(rs.code(), short);
            assert_eq!(rs.name(), long);
        }

        // 2. Parse UnicodeData.txt for General_Category across all 0..=0x10FFFF.
        let mut expected_gc = vec![GeneralCategory::Cn; 0x11_0000];
        let mut range_first: Option<u32> = None;
        for line in UNICODE_DATA.lines() {
            if line.is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split(';').collect();
            let cp = u32::from_str_radix(fields.first().unwrap(), 16).unwrap();
            let raw_name = *fields.get(1).unwrap();
            let cat_str = *fields.get(2).unwrap();
            if raw_name.ends_with(", First>") {
                range_first = Some(cp);
                continue;
            }
            let start = range_first.take().unwrap_or(cp);
            let cat = GeneralCategory::from_code(cat_str).unwrap();
            for v in start..=cp {
                *expected_gc.get_mut(v as usize).unwrap() = cat;
            }
        }

        // 3. Parse Scripts.txt for raw Script across all 0..=0x10FFFF.
        let mut expected_sc = vec!["Zzzz".to_owned(); 0x11_0000];
        for line in SCRIPTS_TXT.lines() {
            let content = line.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            let (range_field, long_name) = content.split_once(';').unwrap();
            let (start, end) = parse_span(range_field);
            let short = sc_long_to_short.get(long_name.trim()).unwrap();
            for v in start..=end {
                *expected_sc.get_mut(v as usize).unwrap() = short.clone();
            }
        }

        // 4. Parse ScriptExtensions.txt.
        let mut expected_scx = BTreeMap::<u32, Vec<String>>::new();
        for line in SCRIPT_EXTENSIONS_TXT.lines() {
            let content = line.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            let (range_field, codes_field) = content.split_once(';').unwrap();
            let (start, end) = parse_span(range_field);
            let codes: Vec<String> = codes_field.split_whitespace().map(str::to_owned).collect();
            let unique: BTreeSet<&str> = codes.iter().map(String::as_str).collect();
            assert_eq!(unique.len(), codes.len());
            for v in start..=end {
                expected_scx.insert(v, codes.clone());
            }
        }

        // 5. Exhaustively verify every single one of the 1,112,064 Unicode scalar values!
        let mut total_scalars = 0usize;
        for cp in 0u32..=0x10FFFF {
            let Some(scalar) = char::from_u32(cp) else {
                continue;
            };
            total_scalars += 1;

            let exp_gc = *expected_gc.get(cp as usize).unwrap();
            let act_gc = edition.general_category(scalar).unwrap();
            assert_eq!(act_gc, exp_gc, "GC mismatch at U+{cp:04X}");
            assert_eq!(act_gc.major_category(), edition.major_category(scalar));
            assert_eq!(act_gc.is_combining_mark(), edition.is_mark(scalar));

            let exp_sc = expected_sc.get(cp as usize).unwrap().as_str();
            let act_sc = edition.raw_script(scalar).unwrap();
            assert_eq!(act_sc.code(), exp_sc, "Script mismatch at U+{cp:04X}");
            assert_eq!(
                act_sc.name(),
                sc_short_to_long.get(exp_sc).unwrap().as_str(),
                "Script name mismatch at U+{cp:04X}"
            );
            assert_eq!(act_sc.is_common(), exp_sc == "Zyyy");
            assert_eq!(act_sc.is_inherited(), exp_sc == "Zinh");
            assert_eq!(act_sc.is_unknown(), exp_sc == "Zzzz");

            let act_scx: Vec<&str> = edition
                .script_extensions(scalar)
                .unwrap()
                .iter()
                .map(|s| s.code())
                .collect();
            if let Some(exp_list) = expected_scx.get(&cp) {
                let exp_refs: Vec<&str> = exp_list.iter().map(String::as_str).collect();
                assert_eq!(
                    act_scx, exp_refs,
                    "Script_Extensions mismatch at U+{cp:04X}"
                );
            } else {
                assert_eq!(
                    act_scx,
                    vec![exp_sc],
                    "Default Script_Extensions mismatch at U+{cp:04X}"
                );
            }
        }
        assert_eq!(total_scalars, 1_112_064);
    }

    #[test]
    fn verified_prefix_decoder_handles_all_encodings_and_failures() {
        let run = |src: RawSource<'_>| -> (Vec<(char, usize, usize)>, DecodePrefixOutcome) {
            let mut budget = WorkBudget::new(10_000);
            let mut scalars = Vec::new();
            let outcome = observe_verified_prefix(src, &mut budget, |item, _| {
                scalars.push((item.scalar, item.start, item.end));
                Ok::<(), WorkExhausted>(())
            })
            .unwrap();
            (scalars, outcome)
        };

        // 1. UTF-8 valid including BOM preserved at [0, 3) and 4-byte emoji.
        let utf8_ok = "\u{FEFF}aé€😀".as_bytes();
        let (scalars, outcome) = run(RawSource::utf8(utf8_ok));
        assert_eq!(
            scalars,
            vec![
                ('\u{FEFF}', 0, 3),
                ('a', 3, 4),
                ('é', 4, 6),
                ('€', 6, 9),
                ('😀', 9, 13),
            ]
        );
        assert_eq!(outcome, DecodePrefixOutcome::Complete { consumed: 13 });

        // 2. UTF-8 invalid continuation & maximal subpart stop.
        let utf8_bad_cont = b"a\xE2\x82b";
        let (scalars, outcome) = run(RawSource::utf8(utf8_bad_cont));
        assert_eq!(scalars, vec![('a', 0, 1)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 1,
                failure: DecodeFailure {
                    start: 1,
                    end: 3,
                    reason: DecodeFailureReason::InvalidUtf8,
                }
            }
        );

        // 3. UTF-8 truncated multi-byte tail.
        let utf8_trunc = b"a\xF0\x9F\x98";
        let (scalars, outcome) = run(RawSource::utf8(utf8_trunc));
        assert_eq!(scalars, vec![('a', 0, 1)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 1,
                failure: DecodeFailure {
                    start: 1,
                    end: 4,
                    reason: DecodeFailureReason::TruncatedUtf8,
                }
            }
        );

        // 4. UTF-8 surrogate / overlong / >U+10FFFF.
        for bad in [
            &b"\xC0\xAF"[..],
            &b"\xE0\x80\x80"[..],
            &b"\xED\xA0\x80"[..],
            &b"\xF4\x90\x80\x80"[..],
            &b"\x80"[..],
        ] {
            let (scalars, outcome) = run(RawSource::utf8(bad));
            assert!(scalars.is_empty());
            assert_eq!(
                outcome,
                DecodePrefixOutcome::Invalid {
                    valid_prefix_end: 0,
                    failure: DecodeFailure {
                        start: 0,
                        end: 1,
                        reason: DecodeFailureReason::InvalidUtf8,
                    }
                }
            );
        }

        // 5. UTF-16LE valid surrogate pair + lone high surrogate + odd trailing byte.
        let utf16le_ok = [0x41, 0x00, 0x3D, 0xD8, 0x00, 0xDE]; // "A😀"
        let (scalars, outcome) = run(RawSource::utf16_le(&utf16le_ok));
        assert_eq!(scalars, vec![('A', 0, 2), ('😀', 2, 6)]);
        assert_eq!(outcome, DecodePrefixOutcome::Complete { consumed: 6 });

        let utf16le_unpaired_hi = [0x41, 0x00, 0x00, 0xD8, 0x42, 0x00];
        let (scalars, outcome) = run(RawSource::utf16_le(&utf16le_unpaired_hi));
        assert_eq!(scalars, vec![('A', 0, 2)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 2,
                failure: DecodeFailure {
                    start: 2,
                    end: 4,
                    reason: DecodeFailureReason::UnpairedHighSurrogate,
                }
            }
        );

        let utf16le_trunc_hi = [0x41, 0x00, 0x00, 0xD8];
        let (scalars, outcome) = run(RawSource::utf16_le(&utf16le_trunc_hi));
        assert_eq!(scalars, vec![('A', 0, 2)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 2,
                failure: DecodeFailure {
                    start: 2,
                    end: 4,
                    reason: DecodeFailureReason::TruncatedHighSurrogate,
                }
            }
        );

        let utf16le_odd = [0x41, 0x00, 0x42];
        let (scalars, outcome) = run(RawSource::utf16_le(&utf16le_odd));
        assert_eq!(scalars, vec![('A', 0, 2)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 2,
                failure: DecodeFailure {
                    start: 2,
                    end: 3,
                    reason: DecodeFailureReason::OddUtf16ByteLength,
                }
            }
        );

        // 6. UTF-16BE valid + lone low surrogate.
        let utf16be_bad = [0x00, 0x41, 0xDC, 0x00];
        let (scalars, outcome) = run(RawSource::utf16_be(&utf16be_bad));
        assert_eq!(scalars, vec![('A', 0, 2)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 2,
                failure: DecodeFailure {
                    start: 2,
                    end: 4,
                    reason: DecodeFailureReason::UnpairedLowSurrogate,
                }
            }
        );

        // 7. Native UTF-16 code units (spans in u16 units).
        let units = [0x0041, 0xD83D, 0xDE00, 0xD800, 0x0042];
        let (scalars, outcome) = run(RawSource::utf16_units(&units));
        assert_eq!(scalars, vec![('A', 0, 1), ('😀', 1, 3)]);
        assert_eq!(
            outcome,
            DecodePrefixOutcome::Invalid {
                valid_prefix_end: 3,
                failure: DecodeFailure {
                    start: 3,
                    end: 4,
                    reason: DecodeFailureReason::UnpairedHighSurrogate,
                }
            }
        );

        // 8. Budget exhaustion stops boundedly without panic.
        let mut tiny = WorkBudget::new(2);
        let mut seen = Vec::new();
        let err = observe_verified_prefix(RawSource::utf8(b"abcd"), &mut tiny, |item, _| {
            seen.push(item.scalar);
            Ok::<(), WorkExhausted>(())
        })
        .unwrap_err();
        assert_eq!(err, WorkExhausted);
        assert_eq!(seen, vec!['a', 'b']);
    }
}
