//! The pinned `tp1:` string, which spells a whole policy, and the short form that people type,
//! which a reader expands at once into a pinned policy.
//! [Specification](../spec/policy-string-1.md)

use std::fmt::{self, Write as _};
use std::ops::Range;

use crate::policy::{Limits, RULE_COUNT, RULES_BY_ID, RuleTable, check_policy_rule_feature};
use crate::profile::repertoire::{check_pack_feature, first_ineligible_scalar};
use crate::sha256::sha256;
use crate::{
    Action, BomMode, BuildError, Edition, LimitBounds, MAX_POLICY_INT, MAX_REPERTOIRE_SPANS,
    PackId, PackSet, Policy, PresetId, Repertoire, RuleId, ScalarSet, ScalarSpan, Unit, editions,
};

const MARKER: &str = "tp1";
const CHECK_LEN: usize = 16;
const MAX_SETTINGS: usize = RULE_COUNT + Unit::ALL.len() + 1;
const PINNED: &str = "tp1:EDITION:REPERTOIRE[:SETTINGS]:CHECK";
const SHORT: &str = "[PRESET:][REPERTOIRE][:SETTINGS]";

/// Why a policy string was refused.
///
/// [`is_unavailable`](Self::is_unavailable) sorts every kind into one of two answers. Four kinds
/// say the string names something this build cannot evaluate, so the policy is unavailable here:
/// [`UnsupportedVersion`](Self::UnsupportedVersion),
/// [`UnsupportedEdition`](Self::UnsupportedEdition), [`UnknownId`](Self::UnknownId) and
/// [`FeatureDisabled`](Self::FeatureDisabled). Keep the pin, and change the build or migrate the
/// pin. [`AllocationFailed`](Self::AllocationFailed) says nothing about the string. Every other
/// kind says the string is invalid. Branch on `is_unavailable()` rather than on the variants,
/// because the enum can gain kinds.
///
/// The checksum is checked before any ID or edition is resolved, so an edited or mistyped pin
/// reads as [`ChecksumMismatch`](Self::ChecksumMismatch), invalid, while an intact pin naming an
/// ID or edition this build lacks reads as [`UnknownId`](Self::UnknownId) or
/// [`UnsupportedEdition`](Self::UnsupportedEdition), unavailable.
/// [Unavailable or invalid](../spec/policy-string-1.md#unavailable-or-invalid)
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PolicyStringErrorKind {
    /// The bytes do not match the grammar. `expected` names what belongs at the span.
    InvalidSyntax {
        expected: &'static str,
    },
    /// A version marker other than `tp1`.
    UnsupportedVersion,
    /// A well-formed edition ID that this build does not include.
    UnsupportedEdition,
    /// A well-formed preset, pack or rule ID that the catalogue does not define.
    UnknownId,
    /// A pack or setting key appears twice.
    Duplicate,
    /// A setting that changes nothing: `bom=text` in a pinned string, or in a short form the
    /// action a rule already has, including `permit` for a rule the start does not set, or the
    /// byte-order-mark handling the start already has.
    RedundantSetting,
    /// A valid policy spelled differently from its pinned string.
    Noncanonical,
    /// The checksum does not match the body.
    ChecksumMismatch,
    /// A short form carries a checksum, which belongs only to the pinned string.
    UnexpectedChecksum,
    /// A rule set to `repair` has no repair.
    NoRepair,
    /// A minimum exceeds its maximum.
    ConflictingLimits,
    /// An integer exceeds 9007199254740991.
    IntegerOutOfRange,
    /// An explicit repertoire scalar is ineligible (unassigned, private-use, delegated to a rule,
    /// a combining mark, or `NFC_QC != Yes`).
    InvalidRepertoireScalar,
    /// The definition needs a crate feature that this build leaves out.
    FeatureDisabled {
        feature: &'static str,
        id: &'static str,
    },
    AllocationFailed,
}

impl PolicyStringErrorKind {
    /// Whether the string names a later format version, or an edition or definition this build
    /// does not have: the policy is unavailable here rather than invalid. False for
    /// [`AllocationFailed`](Self::AllocationFailed), which says nothing about the string.
    pub const fn is_unavailable(self) -> bool {
        matches!(
            self,
            Self::UnsupportedVersion
                | Self::UnsupportedEdition
                | Self::UnknownId
                | Self::FeatureDisabled { .. }
        )
    }
}

impl fmt::Display for PolicyStringErrorKind {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidSyntax { expected } => write!(out, "expected {expected}"),
            Self::UnsupportedVersion => {
                out.write_str("unsupported policy string version; this build reads tp1")
            }
            Self::UnsupportedEdition => out.write_str("edition is not supported by this build"),
            Self::UnknownId => out.write_str("unknown preset, rule or pack ID"),
            Self::Duplicate => out.write_str("repeated pack or setting"),
            Self::RedundantSetting => out.write_str("setting changes nothing; leave it out"),
            Self::Noncanonical => {
                out.write_str("not the pinned spelling; sort packs and settings by ID")
            }
            Self::ChecksumMismatch => out.write_str("checksum does not match the policy"),
            Self::UnexpectedChecksum => {
                out.write_str("only a tp1: string carries a checksum; a short form has none")
            }
            Self::NoRepair => out.write_str("rule has no repair"),
            Self::ConflictingLimits => out.write_str("minimum limit exceeds maximum limit"),
            Self::IntegerOutOfRange => out.write_str("integer exceeds 9007199254740991"),
            Self::InvalidRepertoireScalar => out.write_str(
                "scalar is not eligible in an explicit repertoire addition (must be assigned, non-PUA, non-mark, non-delegated, and NFC_QC=Yes)",
            ),
            Self::FeatureDisabled { feature, id } => write!(
                out,
                "{id} requires the `{feature}` crate feature, which is disabled in this build"
            ),
            Self::AllocationFailed => out.write_str("memory allocation failed"),
        }
    }
}

/// A refused policy string: what is wrong, and which bytes of the input show it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PolicyStringError {
    kind: PolicyStringErrorKind,
    start: usize,
    end: usize,
    /// Extra detail kept for a message (an unsupported edition or an explicit `@1` name).
    detail: ErrorDetail,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ErrorDetail {
    None,
    Edition(EditionName),
    ExplicitV1(ShortName),
}

/// A short ASCII name kept for a message, cut at [`ShortName::CAPACITY`] bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ShortName {
    bytes: [u8; Self::CAPACITY],
    len: u8,
}

impl ShortName {
    const CAPACITY: usize = 48;
    const NONE: Self = Self {
        bytes: [0; Self::CAPACITY],
        len: 0,
    };

    fn new(id: &str) -> Self {
        let mut name = Self::NONE;
        for (slot, &byte) in name.bytes.iter_mut().zip(id.as_bytes()) {
            *slot = byte;
            name.len += 1;
        }
        name
    }

    fn as_str(&self) -> &str {
        self.bytes
            .get(..usize::from(self.len))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_default()
    }
}

/// An edition ID kept for a message, cut at [`EditionName::CAPACITY`] bytes. Edition IDs match
/// `"u" major ["." minor] ["r" rev]` (ASCII), so any cut is at a character boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EditionName {
    bytes: [u8; Self::CAPACITY],
    len: u8,
    cut: bool,
}

impl EditionName {
    const CAPACITY: usize = 32;
    const NONE: Self = Self {
        bytes: [0; Self::CAPACITY],
        len: 0,
        cut: false,
    };

    fn new(id: &str) -> Self {
        let mut name = Self::NONE;
        for (slot, &byte) in name.bytes.iter_mut().zip(id.as_bytes()) {
            *slot = byte;
            name.len += 1;
        }
        name.cut = id.len() > Self::CAPACITY;
        name
    }

    fn as_str(&self) -> &str {
        self.bytes
            .get(..usize::from(self.len))
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .unwrap_or_default()
    }
}

impl PolicyStringError {
    const fn new(kind: PolicyStringErrorKind, span: Range<usize>) -> Self {
        Self {
            kind,
            start: span.start,
            end: span.end,
            detail: ErrorDetail::None,
        }
    }

    fn explicit_v1(token: Token<'_>, bare: &str) -> Self {
        let mut error = token.error(PolicyStringErrorKind::Noncanonical);
        error.detail = ErrorDetail::ExplicitV1(ShortName::new(bare));
        error
    }

    pub const fn kind(&self) -> PolicyStringErrorKind {
        self.kind
    }

    /// Byte range of the input that shows the defect.
    pub const fn span(&self) -> Range<usize> {
        self.start..self.end
    }
}

impl fmt::Display for PolicyStringError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.detail {
            ErrorDetail::ExplicitV1(bare) => {
                let name = bare.as_str();
                return write!(
                    out,
                    "{name}@1 is not accepted; use the bare name `{name}` (bytes {}..{})",
                    self.start, self.end
                );
            }
            ErrorDetail::Edition(edition) => {
                write!(out, "{}", self.kind)?;
                let cut = if edition.cut { "..." } else { "" };
                write!(out, ": {}{cut}; it installs ", edition.as_str())?;
                let installed = Edition::installed();
                if installed.is_empty() {
                    out.write_str("no edition")?;
                }
                for (i, installed_ed) in installed.iter().enumerate() {
                    if i > 0 {
                        out.write_str(", ")?;
                    }
                    out.write_str(installed_ed.id())?;
                }
            }
            ErrorDetail::None => {
                write!(out, "{}", self.kind)?;
            }
        }
        write!(out, " (bytes {}..{})", self.start, self.end)
    }
}

impl std::error::Error for PolicyStringError {}

/// A slice of the input with its byte offset.
#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    start: usize,
}

impl<'a> Token<'a> {
    const fn span(self) -> Range<usize> {
        self.start..self.start + self.text.len()
    }

    /// The token's bytes, or for an empty token the separator before it.
    const fn error(self, kind: PolicyStringErrorKind) -> PolicyStringError {
        let span = if self.text.is_empty() && self.start > 0 {
            self.start - 1..self.start
        } else {
            self.span()
        };
        PolicyStringError::new(kind, span)
    }

    const fn syntax(self, expected: &'static str) -> PolicyStringError {
        self.error(PolicyStringErrorKind::InvalidSyntax { expected })
    }

    fn split(self, sep: char) -> impl Iterator<Item = Token<'a>> {
        let mut start = self.start;
        self.text.split(sep).map(move |text| {
            let token = Token { text, start };
            start += text.len() + sep.len_utf8();
            token
        })
    }

    fn split_once_char(self, sep: char) -> Option<(Self, Self)> {
        let (left, right) = self.text.split_once(sep)?;
        Some((
            Token {
                text: left,
                start: self.start,
            },
            Token {
                text: right,
                start: self.start + left.len() + sep.len_utf8(),
            },
        ))
    }

    fn split_once(self, sep: &str) -> Option<(Self, Self)> {
        let (left, right) = self.text.split_once(sep)?;
        Some((
            Token {
                text: left,
                start: self.start,
            },
            Token {
                text: right,
                start: self.start + left.len() + sep.len(),
            },
        ))
    }
}

// ---------------------------------------------------------------------------- writing

#[derive(Clone, Copy)]
enum Setting {
    Rule(RuleId, Action),
    Limit(Unit, LimitBounds),
    Bom,
}

impl Setting {
    fn key(self) -> &'static str {
        match self {
            Self::Rule(rule, _) => rule.as_str(),
            Self::Limit(unit, _) => unit.id(),
            Self::Bom => "bom",
        }
    }

    fn write(self, out: &mut impl fmt::Write) -> fmt::Result {
        out.write_str(self.key())?;
        out.write_char('=')?;
        match self {
            Self::Rule(_, action) => out.write_str(action.as_str()),
            Self::Limit(_, bounds) => {
                if let Some(min) = bounds.min {
                    write!(out, "{min}")?;
                }
                out.write_str("..")?;
                if let Some(max) = bounds.max {
                    write!(out, "{max}")?;
                }
                Ok(())
            }
            Self::Bom => out.write_str("strip"),
        }
    }
}

/// The settings of a policy, sorted by key in ASCII order.
/// Merges the already-sorted `RULES_BY_ID` with the up-to-5 non-rule keys in ASCII order
/// (`bom`, `bytes`, `graphemes`, `scalars`, `utf16`) without running a general sort.
fn settings(rules: &RuleTable, limits: &Limits, bom: BomMode) -> ([Setting; MAX_SETTINGS], usize) {
    let mut extras = [Setting::Bom; 5];
    let mut extra_len = 0usize;
    let mut push_extra = |s| {
        if let Some(slot) = extras.get_mut(extra_len) {
            *slot = s;
            extra_len += 1;
        }
    };
    if matches!(bom, BomMode::StripEncodedSignature) {
        push_extra(Setting::Bom);
    }
    for unit in [
        Unit::Bytes,
        Unit::Graphemes,
        Unit::Scalars,
        Unit::Utf16Units,
    ] {
        let bounds = limits.get(unit);
        if !bounds.is_empty() {
            push_extra(Setting::Limit(unit, bounds));
        }
    }

    let mut items = [Setting::Bom; MAX_SETTINGS];
    let mut len = 0usize;
    let mut ei = 0usize;
    for rule in RULES_BY_ID {
        let action = rules.get(rule.index()).copied().unwrap_or_default();
        if action == Action::Permit {
            continue;
        }
        let rkey = rule.as_str();
        while let Some(&extra) = extras.get(ei).filter(|_| ei < extra_len) {
            if extra.key() < rkey {
                if let Some(slot) = items.get_mut(len) {
                    *slot = extra;
                    len += 1;
                }
                ei += 1;
            } else {
                break;
            }
        }
        if let Some(slot) = items.get_mut(len) {
            *slot = Setting::Rule(rule, action);
            len += 1;
        }
    }
    while ei < extra_len {
        if let (Some(&extra), Some(slot)) = (extras.get(ei), items.get_mut(len)) {
            *slot = extra;
            len += 1;
        }
        ei += 1;
    }
    (items, len)
}

/// Write everything before the checksum.
fn write_body(
    edition: Edition,
    repertoire: &Repertoire,
    rules: &RuleTable,
    limits: &Limits,
    bom: BomMode,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    out.write_str(MARKER)?;
    out.write_char(':')?;
    out.write_str(edition.id())?;
    out.write_char(':')?;
    match repertoire.is_unrestricted() {
        true => out.write_str("any")?,
        false => {
            let mut wrote = false;
            if let Some(packs) = repertoire.pack_set() {
                for pack in packs.iter() {
                    if wrote {
                        out.write_char('+')?;
                    }
                    out.write_str(pack.as_str())?;
                    wrote = true;
                }
            }
            for span in repertoire.scalar_set().iter() {
                if wrote {
                    out.write_char('+')?;
                }
                write!(out, "{span}")?;
                wrote = true;
            }
        }
    }
    let (items, len) = settings(rules, limits, bom);
    for (i, setting) in items.iter().take(len).enumerate() {
        out.write_char(if i == 0 { ':' } else { ',' })?;
        setting.write(out)?;
    }
    Ok(())
}

/// The first 16 lowercase hex digits of SHA-256 over the body's bytes.
fn write_check(body: &str, out: &mut impl fmt::Write) -> fmt::Result {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = sha256(body.as_bytes());
    let mut buf = [0u8; CHECK_LEN];
    for (i, &byte) in digest.iter().take(CHECK_LEN / 2).enumerate() {
        if let (Some(&hi), Some(&lo)) = (
            HEX.get(usize::from(byte >> 4)),
            HEX.get(usize::from(byte & 0x0f)),
        ) {
            if let Some(slot) = buf.get_mut(i * 2) {
                *slot = hi;
            }
            if let Some(slot) = buf.get_mut(i * 2 + 1) {
                *slot = lo;
            }
        }
    }
    let s = std::str::from_utf8(&buf).map_err(|_| fmt::Error)?;
    out.write_str(s)
}

struct FallibleString(String);

impl fmt::Write for FallibleString {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        self.0.push_str(s);
        Ok(())
    }
}

/// The pinned string of a policy with these settings.
pub(crate) fn format_pinned(
    edition: Edition,
    repertoire: &Repertoire,
    rules: &RuleTable,
    limits: &Limits,
    bom: BomMode,
) -> Result<String, fmt::Error> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut body = FallibleString(String::new());
    body.0.try_reserve(512).map_err(|_| fmt::Error)?;
    write_body(edition, repertoire, rules, limits, bom, &mut body)?;
    let digest = sha256(body.0.as_bytes());
    let mut suffix = [0u8; CHECK_LEN + 1];
    if let Some(colon) = suffix.first_mut() {
        *colon = b':';
    }
    for (i, &byte) in digest.iter().take(CHECK_LEN / 2).enumerate() {
        if let (Some(&hi), Some(&lo)) = (
            HEX.get(usize::from(byte >> 4)),
            HEX.get(usize::from(byte & 0x0f)),
        ) {
            if let Some(slot) = suffix.get_mut(1 + i * 2) {
                *slot = hi;
            }
            if let Some(slot) = suffix.get_mut(2 + i * 2) {
                *slot = lo;
            }
        }
    }
    let check = std::str::from_utf8(&suffix).map_err(|_| fmt::Error)?;
    body.write_str(check)?;
    Ok(body.0)
}

/// Compares written bytes against an expected spelling without allocating.
struct Expect<'a> {
    expected: &'a [u8],
    pos: usize,
    first_difference: Option<usize>,
}

impl<'a> Expect<'a> {
    const fn new(expected: &'a [u8]) -> Self {
        Self {
            expected,
            pos: 0,
            first_difference: None,
        }
    }

    fn finish(self) -> Option<usize> {
        self.first_difference.or_else(|| {
            (self.pos != self.expected.len()).then_some(self.pos.min(self.expected.len()))
        })
    }
}

impl fmt::Write for Expect<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let bytes = s.as_bytes();
        let end = self.pos.saturating_add(bytes.len());
        if self.first_difference.is_none() && self.expected.get(self.pos..end) == Some(bytes) {
            self.pos = end;
            return Ok(());
        }
        for &byte in bytes {
            if self.first_difference.is_none() && self.expected.get(self.pos) != Some(&byte) {
                self.first_difference = Some(self.pos);
            }
            self.pos += 1;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------- reading

fn is_uint(s: &str) -> bool {
    s == "0" || is_positive(s)
}

fn is_positive(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes.next().is_some_and(|b| matches!(b, b'1'..=b'9')) && bytes.all(|b| b.is_ascii_digit())
}

fn is_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    if !bytes.next().is_some_and(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let mut prev_hyphen = false;
    for b in bytes {
        match b {
            b'a'..=b'z' | b'0'..=b'9' => prev_hyphen = false,
            b'-' if !prev_hyphen => prev_hyphen = true,
            _ => return false,
        }
    }
    !prev_hyphen
}

fn is_reserved_name(name: &str) -> bool {
    name == "any"
        || matches!(name, "bytes" | "scalars" | "utf16" | "graphemes" | "bom")
        || name
            .strip_prefix("tp")
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        || name
            .strip_prefix('u')
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(is_hex_lower))
}

fn looks_like_scalar_span(s: &str) -> bool {
    s.contains("..")
        || s.strip_prefix('u')
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(is_hex_lower))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum DefinitionShape<'a> {
    Valid { family: &'a str },
    ExplicitV1 { bare: &'a str },
    Invalid,
}

/// Parse `definition = name ["@" version]` where `version >= 2` (`@1` is noncanonical and refused
/// with a bare-name hint; reserved names are invalid).
fn classify_definition(s: &str) -> DefinitionShape<'_> {
    if let Some((name, ver)) = s.split_once('@') {
        if !is_name(name) || is_reserved_name(name) {
            return DefinitionShape::Invalid;
        }
        if ver == "1" {
            return DefinitionShape::ExplicitV1 { bare: name };
        }
        if is_positive(ver) {
            return DefinitionShape::Valid { family: name };
        }
        DefinitionShape::Invalid
    } else if is_name(s) && !is_reserved_name(s) {
        DefinitionShape::Valid { family: s }
    } else {
        DefinitionShape::Invalid
    }
}

fn definition_family(s: &str) -> &str {
    s.split_once('@').map_or(s, |(name, _)| name)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum EditionShape {
    Canonical,
    Noncanonical,
    Invalid,
}

/// Parse `edition = "u" major ["." minor] ["r" rev]`, where `.0` and `r1` are noncanonical.
fn classify_edition_id(s: &str) -> EditionShape {
    let Some(rest) = s.strip_prefix('u') else {
        return EditionShape::Invalid;
    };
    let (ver, rev) = match rest.split_once('r') {
        Some((v, r)) => (v, Some(r)),
        None => (rest, None),
    };
    if let Some(r) = rev
        && !is_positive(r)
    {
        return EditionShape::Invalid;
    }
    let (major, minor) = match ver.split_once('.') {
        Some((maj, min)) => (maj, Some(min)),
        None => (ver, None),
    };
    if !is_positive(major) {
        return EditionShape::Invalid;
    }
    if let Some(min) = minor
        && !is_uint(min)
    {
        return EditionShape::Invalid;
    }
    if minor == Some("0") || rev == Some("1") {
        EditionShape::Noncanonical
    } else {
        EditionShape::Canonical
    }
}

const fn is_alphabet(byte: u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'@' | b'+' | b',' | b'=' | b':')
}

fn is_check(text: &str) -> bool {
    text.len() == CHECK_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_version_marker(text: &str) -> bool {
    text.strip_prefix("tp").is_some_and(is_positive)
}

fn build_error(error: BuildError) -> PolicyStringErrorKind {
    match error {
        BuildError::ConflictingLimits(_) => PolicyStringErrorKind::ConflictingLimits,
        BuildError::LimitOutOfRange(_) | BuildError::TooManyRepertoireSpans => {
            PolicyStringErrorKind::IntegerOutOfRange
        }
        BuildError::InvalidScalarRange => PolicyStringErrorKind::InvalidSyntax {
            expected: "a valid non-inverted scalar span not crossing surrogates",
        },
        BuildError::IneligibleRepertoireScalar(_) => PolicyStringErrorKind::InvalidRepertoireScalar,
        BuildError::NoRepair(_) => PolicyStringErrorKind::NoRepair,
        BuildError::FeatureDisabled { feature, id } => {
            PolicyStringErrorKind::FeatureDisabled { feature, id }
        }
        _ => PolicyStringErrorKind::AllocationFailed,
    }
}

type Sections<'a> = (Token<'a>, [Option<Token<'a>>; 6], usize);

/// Check the alphabet and split the input into its `:`-separated sections in a single pass.
fn sections(input: &[u8]) -> Result<Sections<'_>, PolicyStringError> {
    let mut colon_pos = [0usize; 5];
    let mut colons = 0usize;
    let mut bad_pos: Option<usize> = None;
    for (i, &b) in input.iter().enumerate() {
        if !is_alphabet(b) {
            bad_pos = Some(i);
            break;
        }
        if b == b':' {
            if let Some(slot) = colon_pos.get_mut(colons) {
                *slot = i;
            }
            colons += 1;
        }
    }
    if let Some(pos) = bad_pos {
        let found = input
            .get(pos..)
            .and_then(|rest| rest.utf8_chunks().next())
            .and_then(|chunk| chunk.valid().chars().next());
        let len = found.map_or(1, char::len_utf8);
        // Whitespace and a byte-order mark that copying or a file added around the string.
        let at_end = input
            .get(pos..)
            .is_some_and(|rest| rest.iter().all(|b| matches!(b, b'\n' | b'\r' | b' ')));
        let expected = match (found, at_end) {
            (Some('\n'), true) => "no line feed at the end; pass the string without it",
            (Some('\r'), true) => "no carriage return at the end; pass the string without it",
            (Some(' '), true) => "no space at the end; pass the string without it",
            (Some('\n'), false) => "no line feed; a policy string is one line",
            (Some('\r'), false) => "no carriage return; a policy string is one line",
            (Some(' '), false) if pos == 0 => "no space at the start; pass the string without it",
            (Some(' '), false) => "no space; a policy string has none",
            (Some('\u{FEFF}'), _) => "no byte-order mark; pass the string without it",
            _ => "only lowercase ASCII letters, digits and - . @ + , = :",
        };
        return Err(PolicyStringError::new(
            PolicyStringErrorKind::InvalidSyntax { expected },
            pos..pos + len,
        ));
    }
    // Every byte is ASCII after the alphabet check.
    let text = std::str::from_utf8(input).unwrap_or_default();
    let whole = Token { text, start: 0 };
    let mut found: [Option<Token<'_>>; 6] = [None; 6];
    let count = colons + 1;
    let stored = colons.min(colon_pos.len());
    let mut start = 0usize;
    for idx in 0..stored {
        let end = colon_pos.get(idx).copied().unwrap_or(text.len());
        if let Some(slot) = found.get_mut(idx) {
            *slot = Some(Token {
                text: text.get(start..end).unwrap_or_default(),
                start,
            });
        }
        start = end + 1;
    }
    if stored < found.len() {
        let end = if colons > colon_pos.len() {
            // Find end of the 6th section when there are >6 sections.
            text.get(start..)
                .and_then(|rest| rest.find(':').map(|off| start + off))
                .unwrap_or(text.len())
        } else {
            text.len()
        };
        if let Some(slot) = found.get_mut(stored) {
            *slot = Some(Token {
                text: text.get(start..end).unwrap_or_default(),
                start,
            });
        }
    }
    Ok((whole, found, count))
}

/// The version marker that starts `input`, if its first section is one.
fn version_marker(input: &[u8]) -> Option<&[u8]> {
    let marker = input.split(|&b| b == b':').next()?;
    (marker.len() < input.len() && std::str::from_utf8(marker).is_ok_and(is_version_marker))
        .then_some(marker)
}

fn parse_edition(token: Token<'_>) -> Result<Edition, PolicyStringError> {
    match classify_edition_id(token.text) {
        EditionShape::Invalid => {
            return Err(token.syntax("an edition ID such as u18, u18.1 or u18r2"));
        }
        EditionShape::Noncanonical => {
            return Err(token.error(PolicyStringErrorKind::Noncanonical));
        }
        EditionShape::Canonical => {}
    }
    if let Some(edition) = Edition::from_id(token.text) {
        return Ok(edition);
    }
    if let Some((id, feature)) = editions::disabled_feature(token.text) {
        return Err(token.error(PolicyStringErrorKind::FeatureDisabled { feature, id }));
    }
    let mut error = token.error(PolicyStringErrorKind::UnsupportedEdition);
    error.detail = ErrorDetail::Edition(EditionName::new(token.text));
    Err(error)
}

fn parse_preset(token: Token<'_>) -> Result<PresetId, PolicyStringError> {
    match classify_definition(token.text) {
        DefinitionShape::ExplicitV1 { bare } => Err(PolicyStringError::explicit_v1(token, bare)),
        DefinitionShape::Invalid => Err(token.syntax("a preset ID such as prose or label")),
        DefinitionShape::Valid { .. } => PresetId::from_id(token.text)
            .ok_or_else(|| token.error(PolicyStringErrorKind::UnknownId)),
    }
}

fn is_hex_lower(b: u8) -> bool {
    matches!(b, b'0'..=b'9' | b'a'..=b'f')
}

/// Parse a scalar token matching the ABNF:
/// `scalar = %s"u" (4hex-lower / (%x31-39 / %x61-66) 4hex-lower / %s"10" 4hex-lower)`.
/// Rejects surrogates (`U+D800..=U+DFFF`) as `InvalidSyntax`.
fn parse_scalar_value(token: Token<'_>) -> Result<char, PolicyStringError> {
    const EXPECTED: &str = "a scalar uXXXX (4 to 6 lowercase hex digits, no leading zero past 4 digits, no surrogates)";
    let Some(hex) = token.text.strip_prefix('u') else {
        return Err(token.syntax(EXPECTED));
    };
    let bytes = hex.as_bytes();
    let valid_shape = match bytes {
        [_, _, _, _] => bytes.iter().all(|&b| is_hex_lower(b)),
        [first, ..] if bytes.len() == 5 => *first != b'0' && bytes.iter().all(|&b| is_hex_lower(b)),
        [b'1', b'0', ..] if bytes.len() == 6 => bytes.iter().all(|&b| is_hex_lower(b)),
        _ => false,
    };
    if !valid_shape {
        return Err(token.syntax(EXPECTED));
    }
    let cp = u32::from_str_radix(hex, 16).map_err(|_| token.syntax(EXPECTED))?;
    char::from_u32(cp).ok_or_else(|| token.syntax(EXPECTED))
}

fn parse_scalar_span(token: Token<'_>, form: Form) -> Result<ScalarSpan, PolicyStringError> {
    const EXPECTED: &str = "a scalar span uXXXX or uXXXX..uYYYY";
    if let Some((lo_tok, hi_tok)) = token.split_once("..") {
        let lo = parse_scalar_value(lo_tok)?;
        let hi = parse_scalar_value(hi_tok)?;
        let lo_u = lo as u32;
        let hi_u = hi as u32;
        if hi_u < lo_u {
            return Err(token.syntax(EXPECTED));
        }
        if hi_u == lo_u && form == Form::Pinned {
            return Err(token.error(PolicyStringErrorKind::Noncanonical));
        }
        ScalarSpan::new(lo, hi).map_err(|_| token.syntax(EXPECTED))
    } else {
        let ch = parse_scalar_value(token)?;
        Ok(ScalarSpan::single(ch))
    }
}

fn parse_repertoire(
    token: Token<'_>,
    edition: Edition,
    form: Form,
) -> Result<Repertoire, PolicyStringError> {
    const EXPECTED: &str = "a repertoire: any, pack IDs, scalar spans (uXXXX or uXXXX..uYYYY), or packs+scalars joined by +";
    if token.text == "any" {
        return Ok(Repertoire::unrestricted());
    }
    // A preset where the repertoire belongs.
    if PresetId::from_id(token.text).is_some() {
        return Err(token.syntax(EXPECTED));
    }
    let mut set: Option<PackSet> = None;
    let mut previous_pack: Option<&str> = None;
    let mut saw_scalar = false;
    let mut raw_spans: Vec<ScalarSpan> = Vec::new();
    for item in token.split('+') {
        if looks_like_scalar_span(item.text) {
            saw_scalar = true;
            if form == Form::Pinned && raw_spans.len() >= MAX_REPERTOIRE_SPANS {
                return Err(item.syntax("at most 64 scalar spans"));
            }
            let span = parse_scalar_span(item, form)?;
            match form {
                Form::Pinned => {
                    if let Some(&prev) = raw_spans.last() {
                        if (span.start() as u32) < (prev.start() as u32) {
                            return Err(item.error(PolicyStringErrorKind::Noncanonical));
                        }
                        if (span.start() as u32) <= (prev.end() as u32) {
                            return Err(item.error(PolicyStringErrorKind::Duplicate));
                        }
                        if prev.end() as u32 != 0xD7FF
                            && (span.start() as u32) == (prev.end() as u32) + 1
                        {
                            return Err(item.error(PolicyStringErrorKind::Noncanonical));
                        }
                    }
                }
                Form::Short => {
                    // Reject any overlap with an earlier span; adjacent or out-of-order spans
                    // coalesce cleanly.
                    if raw_spans.iter().any(|&prev| {
                        (span.start() as u32) <= (prev.end() as u32)
                            && (prev.start() as u32) <= (span.end() as u32)
                    }) {
                        return Err(item.error(PolicyStringErrorKind::Duplicate));
                    }
                }
            }
            if first_ineligible_scalar(edition, span).is_some() {
                return Err(item.error(PolicyStringErrorKind::InvalidRepertoireScalar));
            }
            raw_spans.push(span);
        } else {
            if saw_scalar && form == Form::Pinned {
                return Err(item.error(PolicyStringErrorKind::Noncanonical));
            }
            match classify_definition(item.text) {
                DefinitionShape::ExplicitV1 { bare } => {
                    return Err(PolicyStringError::explicit_v1(item, bare));
                }
                DefinitionShape::Invalid => return Err(item.syntax(EXPECTED)),
                DefinitionShape::Valid { .. } => {}
            }
            // A short form takes its packs in any order; a pin spells them sorted.
            let repeated = match form {
                Form::Pinned => previous_pack == Some(item.text),
                Form::Short => token
                    .split('+')
                    .take_while(|earlier| earlier.start < item.start)
                    .any(|earlier| earlier.text == item.text),
            };
            if repeated {
                return Err(item.error(PolicyStringErrorKind::Duplicate));
            }
            if form == Form::Pinned
                && let Some(previous) = previous_pack
                && item.text < previous
            {
                return Err(item.error(PolicyStringErrorKind::Noncanonical));
            }
            previous_pack = Some(item.text);
            let id = PackId::from_id(item.text)
                .ok_or_else(|| item.error(PolicyStringErrorKind::UnknownId))?;
            if let Err(error) = check_pack_feature(id) {
                return Err(item.error(build_error(error)));
            }
            match &mut set {
                Some(set) => set.insert(id),
                None => set = Some(PackSet::single(id)),
            }
        }
    }
    let scalars = ScalarSet::from_spans(raw_spans).map_err(|err| token.error(build_error(err)))?;
    match (set, scalars.is_empty()) {
        (Some(packs), true) => Ok(Repertoire::packs(packs)),
        (Some(packs), false) => Ok(Repertoire::packs_and_scalars(packs, scalars)),
        (None, false) => Repertoire::scalars(scalars).map_err(|err| token.error(build_error(err))),
        (None, true) => Err(token.syntax(EXPECTED)),
    }
}

fn parse_uint(token: Token<'_>) -> Result<u64, PolicyStringError> {
    if !is_uint(token.text) {
        return Err(token.syntax("a decimal integer without leading zeros"));
    }
    let mut value: u64 = 0;
    for digit in token.text.bytes() {
        value = value
            .checked_mul(10)
            .and_then(|v| v.checked_add(u64::from(digit - b'0')))
            .filter(|&v| v <= MAX_POLICY_INT)
            .ok_or_else(|| token.error(PolicyStringErrorKind::IntegerOutOfRange))?;
    }
    Ok(value)
}

fn parse_bounds(token: Token<'_>) -> Result<LimitBounds, PolicyStringError> {
    const EXPECTED: &str = "MIN..MAX, MIN.. or ..MAX";
    let (min, max) = token
        .split_once("..")
        .ok_or_else(|| token.syntax(EXPECTED))?;
    let bounds = LimitBounds {
        min: (!min.text.is_empty())
            .then(|| parse_uint(min))
            .transpose()?,
        max: (!max.text.is_empty())
            .then(|| parse_uint(max))
            .transpose()?,
    };
    if bounds.is_empty() {
        return Err(token.syntax(EXPECTED));
    }
    if !bounds.is_valid() {
        return Err(token.error(PolicyStringErrorKind::ConflictingLimits));
    }
    Ok(bounds)
}

/// Which spelling the settings belong to.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Form {
    /// The pinned string: `reject` or `repair` only.
    Pinned,
    /// The short form: `permit` too, and no setting may repeat what the start already has.
    Short,
}

struct Parsed {
    rules: RuleTable,
    limits: Limits,
    bom: BomMode,
}

fn parse_settings(
    token: Option<Token<'_>>,
    repertoire: &Repertoire,
    start: RuleTable,
    start_bom: BomMode,
    form: Form,
) -> Result<Parsed, PolicyStringError> {
    let mut parsed = Parsed {
        rules: start,
        limits: Limits::default(),
        bom: start_bom,
    };
    let Some(token) = token else {
        return Ok(parsed);
    };
    let mut previous: Option<&str> = None;
    let mut saw_versioned = false;
    for setting in token.split(',') {
        let (key, value) = setting
            .split_once_char('=')
            .ok_or_else(|| setting.syntax("a KEY=VALUE setting"))?;
        // A short form takes its settings in any order, each key once; a pin spells them sorted.
        let repeated = match form {
            Form::Pinned => previous == Some(key.text),
            Form::Short => token
                .split(',')
                .take_while(|earlier| earlier.start < setting.start)
                .any(|earlier| earlier.text.split('=').next() == Some(key.text)),
        };
        if repeated {
            return Err(setting.error(PolicyStringErrorKind::Duplicate));
        }
        if form == Form::Pinned
            && let Some(previous) = previous
            && key.text < previous
        {
            return Err(setting.error(PolicyStringErrorKind::Noncanonical));
        }
        previous = Some(key.text);
        if key.text == "bom" {
            // A short form can undo the stripping its preset sets with `bom=text`; a setting
            // that repeats the start's handling changes nothing.
            let bom = match (value.text, form) {
                ("strip", _) => BomMode::StripEncodedSignature,
                ("text", Form::Short) => BomMode::Text,
                ("text", Form::Pinned) => {
                    return Err(setting.error(PolicyStringErrorKind::RedundantSetting));
                }
                (_, Form::Pinned) => return Err(value.syntax("strip")),
                (_, Form::Short) => return Err(value.syntax("strip or text")),
            };
            if bom == parsed.bom {
                return Err(setting.error(PolicyStringErrorKind::RedundantSetting));
            }
            parsed.bom = bom;
        } else if let Ok(unit) = key.text.parse::<Unit>() {
            *parsed.limits.get_mut(unit) = parse_bounds(value)?;
        } else {
            let family = match classify_definition(key.text) {
                DefinitionShape::Invalid => {
                    return Err(key.syntax("a rule ID, bytes, scalars, utf16, graphemes or bom"));
                }
                DefinitionShape::ExplicitV1 { bare } => {
                    // Check the value before the ID, matching pinned error precedence.
                    match (value.text, form) {
                        ("reject" | "repair", _) | ("permit", Form::Short) => {}
                        (_, Form::Pinned) => return Err(value.syntax("reject or repair")),
                        (_, Form::Short) => {
                            return Err(value.syntax("reject, repair or permit"));
                        }
                    }
                    return Err(PolicyStringError::explicit_v1(key, bare));
                }
                DefinitionShape::Valid { family } => family,
            };
            let action = match (value.text, form) {
                ("reject", _) => Action::Reject,
                ("repair", _) => Action::Repair,
                ("permit", Form::Short) => Action::Permit,
                (_, Form::Pinned) => return Err(value.syntax("reject or repair")),
                (_, Form::Short) => return Err(value.syntax("reject, repair or permit")),
            };
            // At most one version per rule family in a policy (checked before catalogue lookup).
            // In sorted pinned form, a bare key strictly precedes any `key@N` and exact duplicates
            // were already rejected, so only versioned keys can collide. In unordered short form,
            // only scan when either this key or an earlier key carries `@N`.
            let is_versioned = family.len() < key.text.len();
            let check_family = match form {
                Form::Pinned => is_versioned,
                Form::Short => saw_versioned || is_versioned,
            };
            if check_family {
                let same_family = token
                    .split(',')
                    .take_while(|earlier| earlier.start < setting.start)
                    .any(|earlier| {
                        let Some(earlier_key) = earlier.text.split('=').next() else {
                            return false;
                        };
                        earlier_key != "bom"
                            && earlier_key.parse::<Unit>().is_err()
                            && definition_family(earlier_key) == family
                    });
                if same_family {
                    return Err(setting.error(PolicyStringErrorKind::Duplicate));
                }
            }
            saw_versioned |= is_versioned;
            let rule = RuleId::from_id(key.text)
                .ok_or_else(|| key.error(PolicyStringErrorKind::UnknownId))?;
            let slot = parsed
                .rules
                .get_mut(rule.index())
                .ok_or_else(|| key.error(PolicyStringErrorKind::UnknownId))?;
            if form == Form::Short && *slot == action {
                return Err(setting.error(PolicyStringErrorKind::RedundantSetting));
            }
            if action == Action::Repair && !rule.descriptor().is_repairable() {
                return Err(setting.error(PolicyStringErrorKind::NoRepair));
            }
            if action != Action::Permit
                && let Err(error) = check_policy_rule_feature(repertoire, rule)
            {
                return Err(key.error(build_error(error)));
            }
            *slot = action;
        }
    }
    Ok(parsed)
}

/// Every rule a preset sets is available in this build for the repertoire.
fn check_start(
    token: Token<'_>,
    repertoire: &Repertoire,
    start: &RuleTable,
) -> Result<(), PolicyStringError> {
    for (index, &action) in start.iter().enumerate() {
        if action != Action::Permit
            && let Some(&rule) = RuleId::ALL.get(index)
            && let Err(error) = check_policy_rule_feature(repertoire, rule)
        {
            return Err(token.error(build_error(error)));
        }
    }
    Ok(())
}

/// The `:`-separated section of `body` that contains byte `at`.
fn section_at(body: Token<'_>, at: usize) -> Range<usize> {
    let mut found = body.span();
    for section in body.split(':') {
        found = section.span();
        if at <= found.end {
            break;
        }
    }
    found
}

fn parse_pinned(input: &[u8]) -> Result<Policy, PolicyStringError> {
    // Another version marker means another grammar, which may use other bytes, so it is
    // recognized before anything else.
    if let Some(marker) = version_marker(input)
        && marker != MARKER.as_bytes()
    {
        return Err(PolicyStringError::new(
            PolicyStringErrorKind::UnsupportedVersion,
            0..marker.len(),
        ));
    }
    let (whole, found, count) = sections(input)?;
    let first = found[0].unwrap_or(whole);
    if first.text != MARKER {
        // A short form that a person typed where a stored pin belongs: say so, rather than only
        // what a pin looks like.
        let short = Edition::newest().is_some_and(|edition| parse_short(input, edition).is_ok());
        return Err(first.syntax(if short {
            "a pinned tp1: string; this is a short form, which only Policy::parse_or_expand and \
             text-inspect expand"
        } else {
            "tp1: and a pinned policy, tp1:EDITION:REPERTOIRE[:SETTINGS]:CHECK"
        }));
    }
    let (edition, repertoire, settings, check) = match (count, found) {
        (4, [_, Some(e), Some(r), Some(c), _, _]) => (e, r, None, c),
        (5, [_, Some(e), Some(r), Some(s), Some(c), _]) => (e, r, Some(s), c),
        _ => return Err(whole.syntax(PINNED)),
    };
    if !is_check(check.text) {
        return Err(check.syntax("a checksum of 16 lowercase hex digits"));
    }
    // The checksum covers the body's bytes, so it is checked before any ID is resolved: an
    // edited pin is invalid, and only an intact one can name what this build lacks.
    let body = Token {
        text: whole
            .text
            .get(..check.start.saturating_sub(1))
            .unwrap_or_default(),
        start: 0,
    };
    let mut written = Expect::new(check.text.as_bytes());
    write_check(body.text, &mut written)
        .map_err(|_| check.error(PolicyStringErrorKind::ChecksumMismatch))?;
    if written.finish().is_some() {
        return Err(check.error(PolicyStringErrorKind::ChecksumMismatch));
    }
    let edition = parse_edition(edition)?;
    let repertoire = parse_repertoire(repertoire, edition, Form::Pinned)?;
    let parsed = parse_settings(
        settings,
        &repertoire,
        [Action::Permit; RULE_COUNT],
        BomMode::Text,
        Form::Pinned,
    )?;

    let mut expected = Expect::new(body.text.as_bytes());
    write_body(
        edition,
        &repertoire,
        &parsed.rules,
        &parsed.limits,
        parsed.bom,
        &mut expected,
    )
    .map_err(|_| body.error(PolicyStringErrorKind::Noncanonical))?;
    if let Some(at) = expected.finish() {
        return Err(PolicyStringError::new(
            PolicyStringErrorKind::Noncanonical,
            section_at(body, at),
        ));
    }
    Policy::from_parts_with_pinned(
        edition,
        repertoire,
        parsed.rules,
        parsed.limits,
        parsed.bom,
        Some(whole.text),
    )
    .map_err(|error| whole.error(build_error(error)))
}

fn parse_short(input: &[u8], edition: Edition) -> Result<Policy, PolicyStringError> {
    let (whole, found, count) = sections(input)?;
    if let Some((prefix, tail)) = whole.text.rsplit_once(':')
        && is_check(tail)
    {
        let last = Token {
            text: tail,
            start: prefix.len() + 1,
        };
        return Err(last.error(PolicyStringErrorKind::UnexpectedChecksum));
    }
    // A section containing `=` is settings, never a repertoire, and a preset with no
    // repertoire after it selects the unrestricted one.
    let is_preset = |token: Token<'_>| PresetId::from_id(token.text).is_some();
    let (preset, repertoire, settings) = match (count, found) {
        (1, [Some(p), ..]) if is_preset(p) => (Some(p), None, None),
        (1, [Some(r), ..]) => (None, Some(r), None),
        (2, [Some(p), Some(s), ..]) if s.text.contains('=') && is_preset(p) => {
            (Some(p), None, Some(s))
        }
        (2, [Some(r), Some(s), ..]) if s.text.contains('=') => (None, Some(r), Some(s)),
        (2, [Some(p), Some(r), ..]) => (Some(p), Some(r), None),
        (3, [Some(p), Some(r), Some(s), ..]) => (Some(p), Some(r), Some(s)),
        _ => return Err(whole.syntax(SHORT)),
    };
    let preset = match preset {
        Some(token) => Some((token, parse_preset(token)?)),
        None => None,
    };
    let repertoire = match repertoire {
        Some(token) => parse_repertoire(token, edition, Form::Short)?,
        None => Repertoire::unrestricted(),
    };
    let (start, start_bom) = match preset {
        Some((token, preset)) => {
            let table = preset.table();
            check_start(token, &repertoire, &table)?;
            (table, preset.bom())
        }
        None => ([Action::Permit; RULE_COUNT], BomMode::Text),
    };
    let parsed = parse_settings(settings, &repertoire, start, start_bom, Form::Short)?;
    Policy::from_parts(edition, repertoire, parsed.rules, parsed.limits, parsed.bom)
        .map_err(|error| whole.error(build_error(error)))
}

impl Policy {
    /// Read a pinned `tp1:` string. Only the exact pinned spelling is accepted, with a matching
    /// checksum: no short form, preset, `permit` or other spelling of the same policy.
    pub fn parse(pinned: impl AsRef<[u8]>) -> Result<Self, PolicyStringError> {
        parse_pinned(pinned.as_ref())
    }

    /// Read a policy that a person typed: a pinned string, read as [`Policy::parse`] reads it, or
    /// a short form `[PRESET:][REPERTOIRE][:SETTINGS]`, expanded under `edition`: packs and
    /// settings in any order, each once, and a preset without a repertoire selecting the
    /// unrestricted one. Input that starts with a version marker such as `tp1:` is read only as a
    /// pinned string.
    pub fn parse_or_expand(
        input: impl AsRef<[u8]>,
        edition: Edition,
    ) -> Result<Self, PolicyStringError> {
        let input = input.as_ref();
        if version_marker(input).is_some() {
            parse_pinned(input)
        } else {
            parse_short(input, edition)
        }
    }
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-arabic-script",
    feature = "pack-latin-text",
    feature = "pack-greek-text",
    feature = "pack-cyrillic-text",
    feature = "pack-east-asian-text"
))]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )]

    use super::*;
    use crate::json::{JcsObject, JcsValue, ParseLimits};

    const ED: Edition = Edition::U18;

    fn group(name: &str) -> JcsObject {
        let vectors = JcsValue::parse_with_limits(
            include_bytes!("../spec/vectors/vectors.json"),
            ParseLimits::new(1024 * 1024, 32, 4096, 4096),
        )
        .unwrap();
        let groups = vectors.as_object().unwrap().get("policy_strings").unwrap();
        groups
            .as_object()
            .unwrap()
            .get(name)
            .unwrap()
            .as_object()
            .unwrap()
            .clone()
    }

    fn text<'a>(entry: &'a JcsValue, key: &str) -> &'a str {
        entry
            .as_object()
            .unwrap()
            .get(key)
            .unwrap()
            .as_str()
            .unwrap()
    }

    /// The error names used in the specification and the vectors.
    fn spec_name(kind: PolicyStringErrorKind) -> &'static str {
        match kind {
            PolicyStringErrorKind::InvalidSyntax { .. } => "InvalidSyntax",
            PolicyStringErrorKind::UnsupportedVersion => "UnsupportedVersion",
            PolicyStringErrorKind::UnsupportedEdition => "UnsupportedEdition",
            PolicyStringErrorKind::UnknownId => "UnknownId",
            PolicyStringErrorKind::Duplicate => "Duplicate",
            PolicyStringErrorKind::RedundantSetting => "RedundantSetting",
            PolicyStringErrorKind::Noncanonical => "Noncanonical",
            PolicyStringErrorKind::ChecksumMismatch => "ChecksumMismatch",
            PolicyStringErrorKind::UnexpectedChecksum => "UnexpectedChecksum",
            PolicyStringErrorKind::NoRepair => "NoRepair",
            PolicyStringErrorKind::ConflictingLimits => "ConflictingLimits",
            PolicyStringErrorKind::IntegerOutOfRange => "IntegerOutOfRange",
            PolicyStringErrorKind::InvalidRepertoireScalar => "InvalidRepertoireScalar",
            PolicyStringErrorKind::FeatureDisabled { .. } => "FeatureDisabled",
            PolicyStringErrorKind::AllocationFailed => "AllocationFailed",
        }
    }

    /// Build the policy that a valid vector's components describe.
    fn from_components(entry: &JcsValue) -> Policy {
        let o = entry.as_object().unwrap();
        let mut builder =
            crate::PolicyBuilder::new(Edition::from_id(text(entry, "edition")).unwrap());
        let repertoire = o.get("repertoire").unwrap();
        builder = builder.repertoire(match repertoire.as_str() {
            Some("any") => Repertoire::unrestricted(),
            _ => {
                let mut packs = Vec::new();
                let mut scalars = Vec::new();
                for entry in repertoire.as_array().unwrap() {
                    let s = entry.as_str().unwrap();
                    if !looks_like_scalar_span(s) {
                        packs.push(PackId::from_id(s).unwrap());
                    } else {
                        let span =
                            parse_scalar_span(Token { text: s, start: 0 }, Form::Pinned).unwrap();
                        scalars.push(span);
                    }
                }
                let scalar_set = ScalarSet::from_spans(scalars).unwrap();
                if packs.is_empty() {
                    Repertoire::scalars(scalar_set).unwrap()
                } else {
                    Repertoire::packs_and_scalars(PackSet::new(packs).unwrap(), scalar_set)
                }
            }
        });
        for (rule, action) in o.get("rules").unwrap().as_object().unwrap().iter() {
            builder = builder.action(
                RuleId::from_id(rule).unwrap(),
                action.as_str().unwrap().parse().unwrap(),
            );
        }
        for (unit, bounds) in o.get("limits").unwrap().as_object().unwrap().iter() {
            let bounds = bounds.as_object().unwrap();
            builder = builder.limit(
                unit.parse().unwrap(),
                LimitBounds {
                    min: bounds.get("min").unwrap().as_u64(),
                    max: bounds.get("max").unwrap().as_u64(),
                },
            );
        }
        if text(entry, "bom") == "strip" {
            builder = builder.bom(BomMode::StripEncodedSignature);
        }
        builder.build().unwrap()
    }

    #[test]
    fn valid_vectors_read_back_to_their_components_and_write_back_to_their_bytes() {
        let valid = group("valid");
        assert!(valid.len() >= 18);
        for (name, entry) in valid.iter() {
            let string = text(entry, "string");
            let parsed = Policy::parse(string).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(parsed.as_str(), string, "{name}");
            let built = from_components(entry);
            assert_eq!(built.as_str(), string, "{name}");
            assert_eq!(built, parsed, "{name}");
            assert_eq!(
                Policy::parse_or_expand(string, ED).unwrap(),
                parsed,
                "{name}"
            );
        }
    }

    #[test]
    fn invalid_vectors_fail_with_their_errors() {
        let invalid = group("invalid");
        assert!(invalid.len() >= 40);
        for (name, entry) in invalid.iter() {
            let string = text(entry, "string");
            let mut errors = vec![Policy::parse(string).expect_err(name)];
            // A short form is invalid only for the strict reader; the short group covers its
            // expansion.
            if !name.starts_with("short-form") {
                errors.push(Policy::parse_or_expand(string, ED).expect_err(name));
            }
            for error in errors {
                assert_eq!(
                    spec_name(error.kind()),
                    text(entry, "error"),
                    "{name}: {error}"
                );
                let span = error.span();
                assert!(
                    span.start < span.end && span.end <= string.len(),
                    "{name}: {span:?}"
                );
            }
        }
    }

    #[test]
    fn an_unsupported_edition_names_itself_and_the_installed_ones() {
        // The vector edition-unsupported in vectors.json.
        let input = "tp1:u19:latin-text:2ecdee7f2b46c112";
        let error = crate::Policy::parse(input).unwrap_err();
        assert_eq!(error.kind(), PolicyStringErrorKind::UnsupportedEdition);
        let installed: Vec<&str> = Edition::installed().iter().map(|e| e.id()).collect();
        assert_eq!(
            error.to_string(),
            format!(
                "edition is not supported by this build: u19; it installs {} \
                 (bytes 4..7)",
                installed.join(", ")
            )
        );
    }

    #[test]
    fn four_kinds_are_unavailable_and_every_other_kind_is_not() {
        // The kinds that the specification's "Unavailable or invalid" table calls unavailable.
        let unavailable = [
            "UnsupportedVersion",
            "UnsupportedEdition",
            "UnknownId",
            "FeatureDisabled",
        ];
        let kinds = [
            PolicyStringErrorKind::InvalidSyntax { expected: "x" },
            PolicyStringErrorKind::UnsupportedVersion,
            PolicyStringErrorKind::UnsupportedEdition,
            PolicyStringErrorKind::UnknownId,
            PolicyStringErrorKind::Duplicate,
            PolicyStringErrorKind::RedundantSetting,
            PolicyStringErrorKind::Noncanonical,
            PolicyStringErrorKind::ChecksumMismatch,
            PolicyStringErrorKind::UnexpectedChecksum,
            PolicyStringErrorKind::NoRepair,
            PolicyStringErrorKind::ConflictingLimits,
            PolicyStringErrorKind::IntegerOutOfRange,
            PolicyStringErrorKind::InvalidRepertoireScalar,
            PolicyStringErrorKind::FeatureDisabled {
                feature: "emoji-data",
                id: "emoji",
            },
            PolicyStringErrorKind::AllocationFailed,
        ];
        for kind in kinds {
            assert_eq!(
                kind.is_unavailable(),
                unavailable.contains(&spec_name(kind)),
                "{kind:?}"
            );
        }
        for (name, entry) in group("invalid").iter() {
            let error = Policy::parse(text(entry, "string")).expect_err(name);
            assert_eq!(
                error.kind().is_unavailable(),
                unavailable.contains(&text(entry, "error")),
                "{name}"
            );
        }
    }

    #[test]
    fn short_forms_expand_to_their_pinned_strings_and_strict_readers_refuse_them() {
        for (name, entry) in group("short").iter() {
            let short = text(entry, "short");
            let expanded = Policy::parse_or_expand(short, ED)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(expanded.as_str(), text(entry, "pinned"), "{name}");
            let error = Policy::parse(short).expect_err(name);
            assert!(
                error.to_string().contains("this is a short form"),
                "{name}: {error}"
            );
        }
        for (name, entry) in group("short_invalid").iter() {
            let short = text(entry, "short");
            let error = Policy::parse_or_expand(short, ED).expect_err(name);
            assert_eq!(
                spec_name(error.kind()),
                text(entry, "error"),
                "{name}: {error}"
            );
            assert!(Policy::parse(short).is_err(), "{name}");
        }
    }

    #[test]
    fn the_label_follows_the_rule_map() {
        let prose = Policy::parse_or_expand("prose:any", ED).unwrap();
        assert_eq!(prose.preset(), Some(PresetId::PROSE));
        let edited = Policy::parse_or_expand("prose:any:line-end-whitespace=reject", ED).unwrap();
        assert_eq!(edited.preset(), None);
        let back = edited
            .into_builder()
            .action(RuleId::LINE_END_WHITESPACE, Action::Repair)
            .build()
            .unwrap();
        assert_eq!(back, prose);
        assert_eq!(back.preset(), Some(PresetId::PROSE));
    }

    #[test]
    fn whitespace_or_a_byte_order_mark_copied_with_a_pin_is_named() {
        let pin = Policy::parse_or_expand("prose", ED)
            .unwrap()
            .as_str()
            .to_owned();
        let end = pin.len();
        for (input, start, words) in [
            (format!("{pin}\n"), end, "line feed at the end"),
            (format!("{pin}\r\n"), end, "carriage return at the end"),
            (format!("{pin} "), end, "space at the end"),
            (format!(" {pin}"), 0, "space at the start"),
            (format!("\u{FEFF}{pin}"), 0, "byte-order mark"),
            (
                pin.replacen(':', ":\n", 1),
                4,
                "line feed; a policy string is one line",
            ),
        ] {
            let error = Policy::parse(&input).unwrap_err();
            let PolicyStringErrorKind::InvalidSyntax { expected } = error.kind() else {
                panic!("{input:?}: {error}");
            };
            assert!(expected.contains(words), "{input:?}: {error}");
            assert_eq!(error.span().start, start, "{input:?}");
        }
        // The short reader names them too.
        let error = Policy::parse_or_expand("prose\n", ED).unwrap_err();
        assert!(
            error.to_string().contains("line feed at the end"),
            "{error}"
        );
    }

    #[test]
    fn the_checksum_is_checked_before_editions_and_ids() {
        let pin = Policy::parse_or_expand("any:emoji=reject", ED).unwrap();
        // An intact pin naming what the build lacks is unavailable.
        let later = pin.as_str().replace("emoji", "emoji@2");
        let (body, _) = later.rsplit_once(':').unwrap();
        let sealed = format!(
            "{body}:{}",
            &crate::sha256::sha256_hex(body.as_bytes())[..16]
        );
        let error = Policy::parse(&sealed).unwrap_err();
        assert_eq!(error.kind(), PolicyStringErrorKind::UnknownId);
        assert!(error.kind().is_unavailable());
        // The same edit inside a pin is invalid.
        let error = Policy::parse(&later).unwrap_err();
        assert_eq!(error.kind(), PolicyStringErrorKind::ChecksumMismatch);
        assert!(!error.kind().is_unavailable());
    }

    #[test]
    fn short_forms_take_entries_in_any_order_and_a_preset_alone() {
        let expand = |short: &str| Policy::parse_or_expand(short, ED).unwrap();
        assert_eq!(expand("prose"), expand("prose:any"));
        assert_eq!(expand("source"), expand("source:any"));
        assert_eq!(
            expand("label:bom=strip,graphemes=..80"),
            expand("label:any:graphemes=..80,bom=strip")
        );
        assert_eq!(
            expand("east-asian-text+latin-text:emoji=reject,bytes=0.."),
            expand("latin-text+east-asian-text:bytes=0..,emoji=reject")
        );
        for (short, kind) in [
            (
                "latin-text+east-asian-text+latin-text",
                PolicyStringErrorKind::Duplicate,
            ),
            (
                "any:emoji=reject,cr=repair,emoji=permit",
                PolicyStringErrorKind::Duplicate,
            ),
            (
                "any:bom=strip,graphemes=1..,bom=strip",
                PolicyStringErrorKind::Duplicate,
            ),
        ] {
            assert_eq!(
                Policy::parse_or_expand(short, ED).unwrap_err().kind(),
                kind,
                "{short}"
            );
        }
    }

    #[test]
    fn explicit_scalar_additions_parse_coalesce_validate_and_check_orthogonality() {
        // Short-form reordering and coalescing.
        let a = Policy::parse_or_expand(
            "prose:latin-text+u2212+u00b3+u00b2+u03bc:mixed-script-words=reject",
            ED,
        )
        .unwrap();
        assert!(a.as_str().contains(":latin-text+u00b2..u00b3+u03bc+u2212:"));
        assert_eq!(Policy::parse(a.as_str()).unwrap(), a);

        // Bare scalar-list repertoire.
        let ident = Policy::parse_or_expand("u002d+u0030..u0039+u005f+u0061..u007a", ED).unwrap();
        assert!(
            ident
                .as_str()
                .contains(":u002d+u0030..u0039+u005f+u0061..u007a:")
        );
        let opts = crate::Options::for_max_input(1024);
        assert!(matches!(
            ident.admit("abc_123-z", &opts).unwrap(),
            crate::Admission::Pass(_)
        ));
        assert!(matches!(
            ident.admit("Abc", &opts).unwrap(),
            crate::Admission::Refuse(_)
        ));
        // Bare scalar-list does NOT include shared symbols.
        assert!(matches!(
            ident.admit("+", &opts).unwrap(),
            crate::Admission::Refuse(_)
        ));

        // Short-form singleton range coalesces cleanly.
        let singleton = Policy::parse_or_expand("latin-text+u2212..u2212", ED).unwrap();
        assert!(singleton.as_str().contains(":latin-text+u2212:"));

        // Pinned errors: pack after scalar, adjacent uncoalesced, singleton lo..lo, inverted,
        // duplicate/overlap, surrogate, crossing surrogate, >64 spans, bad hex shape.
        let seal = |body: &str| {
            format!(
                "{body}:{}",
                &crate::sha256::sha256_hex(body.as_bytes())[..16]
            )
        };
        let head = format!("tp1:{}:", ED.id());
        for (body, expected_kind) in [
            (
                format!("{head}u2212+latin-text"),
                PolicyStringErrorKind::Noncanonical,
            ),
            (
                format!("{head}latin-text+u2212+u2213"),
                PolicyStringErrorKind::Noncanonical,
            ),
            (
                format!("{head}latin-text+u2212..u2212"),
                PolicyStringErrorKind::Noncanonical,
            ),
            (
                format!("{head}latin-text+u2213..u2212"),
                PolicyStringErrorKind::InvalidSyntax { expected: "" },
            ),
            (
                format!("{head}latin-text+u2212+u2212"),
                PolicyStringErrorKind::Duplicate,
            ),
            (
                format!("{head}latin-text+u2212..u2214+u2213"),
                PolicyStringErrorKind::Duplicate,
            ),
            (
                format!("{head}latin-text+u2214+u2212"),
                PolicyStringErrorKind::Noncanonical,
            ),
            (
                format!("{head}latin-text+ud800"),
                PolicyStringErrorKind::InvalidSyntax { expected: "" },
            ),
            (
                format!("{head}latin-text+ud7ff..ue000"),
                PolicyStringErrorKind::InvalidSyntax { expected: "" },
            ),
            (
                format!("{head}latin-text+u02212"),
                PolicyStringErrorKind::InvalidSyntax { expected: "" },
            ),
            (
                format!("{head}latin-text+u00a"),
                PolicyStringErrorKind::InvalidSyntax { expected: "" },
            ),
        ] {
            let err = Policy::parse(seal(&body)).unwrap_err();
            assert_eq!(
                std::mem::discriminant(&err.kind()),
                std::mem::discriminant(&expected_kind),
                "{body}: {err}"
            );
        }

        // 64 spans pass, 65 spans fail.
        let spans_64: Vec<String> = (0..64)
            .map(|i| format!("u{:04x}", 0x2200 + i * 2))
            .collect();
        let ok_64 = format!("{head}{}", spans_64.join("+"));
        assert!(Policy::parse(seal(&ok_64)).is_ok());
        let spans_65: Vec<String> = (0..65)
            .map(|i| format!("u{:04x}", 0x2200 + i * 2))
            .collect();
        let bad_65 = format!("{head}{}", spans_65.join("+"));
        assert!(matches!(
            Policy::parse(seal(&bad_65)).unwrap_err().kind(),
            PolicyStringErrorKind::InvalidSyntax { .. }
        ));

        // Gate 4 ineligibility: Cn, Co, Cc, White_Space, non-PCM Cf, Mn/Mc/Me, NFC_QC=No, NFC_QC=Maybe.
        for bad in [
            "u0378", // Cn
            "ue000", // Co
            "u0009", // Cc
            "u00a0", // White_Space
            "u200b", // non-PCM Cf
            "u0301", // Mn
            "u0903", // Mc
            "u20dd", // Me
            "u037e", // NFC_QC=No
            "u2126", // NFC_QC=No
            "u1161", // NFC_QC=Maybe
        ] {
            let err = Policy::parse(seal(&format!("{head}latin-text+{bad}"))).unwrap_err();
            assert_eq!(
                err.kind(),
                PolicyStringErrorKind::InvalidRepertoireScalar,
                "{bad}: {err}"
            );
            assert!(!err.kind().is_unavailable());
        }

        // Orthogonality: +u00b9 under label is still refused by styled-alphanumerics.
        let lbl_sup = Policy::parse_or_expand("label:latin-text+u00b9", ED).unwrap();
        let crate::Admission::Refuse(refused) =
            lbl_sup.admit("\u{00A7} 123\u{00B9}", &opts).unwrap()
        else {
            panic!("expected styled-alphanumerics refusal");
        };
        assert!(
            refused
                .violations()
                .iter()
                .any(|v| v.reason().subject()
                    == crate::Subject::Rule(RuleId::STYLED_ALPHANUMERICS))
        );
        let lbl_sup_ok =
            Policy::parse_or_expand("label:latin-text+u00b9:styled-alphanumerics=permit", ED)
                .unwrap();
        assert!(matches!(
            lbl_sup_ok.admit("\u{00A7} 123\u{00B9}", &opts).unwrap(),
            crate::Admission::Pass(_)
        ));

        // Orthogonality: +u0430 under latin-text is still refused by mixed-script-words;
        // +u03bc passes 5\u{03BC}s.
        let mixed =
            Policy::parse_or_expand("prose:latin-text+u0430+u03bc:mixed-script-words=reject", ED)
                .unwrap();
        assert!(matches!(
            mixed.admit("5\u{03BC}s", &opts).unwrap(),
            crate::Admission::Pass(_)
        ));
        let crate::Admission::Refuse(refused) = mixed.admit("p\u{0430}ypal", &opts).unwrap() else {
            panic!("expected mixed-script-words refusal");
        };
        assert!(
            refused
                .violations()
                .iter()
                .any(|v| v.reason().subject() == crate::Subject::Rule(RuleId::MIXED_SCRIPT_WORDS))
        );

        // Repertoire warnings: foreign-script letter and compatibility decomposition.
        let warnings = crate::repertoire_warnings(
            ED,
            Policy::parse_or_expand("latin-text+u0430+u2160..u216f", ED)
                .unwrap()
                .repertoire(),
        );
        assert!(warnings.iter().any(|w| w.kind()
            == crate::RepertoireWarningKind::ForeignScriptLetter
            && w.span().to_string() == "u0430"));
        assert!(warnings.iter().any(|w| w.kind()
            == crate::RepertoireWarningKind::CompatibilityDecomposition
            && w.span().to_string() == "u2160..u216f"));
    }

    #[test]
    fn short_forms_with_many_sections_still_report_unexpected_checksum() {
        for short in [
            "a:b:c:d:e:f:0123456789abcdef",
            "a:b:c:d:e:f:g:0123456789abcdef",
        ] {
            let error = Policy::parse_or_expand(short, ED).unwrap_err();
            assert_eq!(
                error.kind(),
                PolicyStringErrorKind::UnexpectedChecksum,
                "{short}"
            );
            assert_eq!(error.span(), short.len() - 16..short.len(), "{short}");
        }
    }

    #[test]
    fn explicit_v1_and_noncanonical_editions_and_rule_families() {
        let seal = |body: &str| {
            format!(
                "{body}:{}",
                &crate::sha256::sha256_hex(body.as_bytes())[..16]
            )
        };
        // @1 refused with one-line bare-name hint in pinned and short forms.
        let err = Policy::parse(seal("tp1:u18:any:emoji@1=reject")).unwrap_err();
        assert_eq!(err.kind(), PolicyStringErrorKind::Noncanonical);
        assert!(!err.kind().is_unavailable());
        assert_eq!(
            err.to_string(),
            "emoji@1 is not accepted; use the bare name `emoji` (bytes 12..19)"
        );
        let err = Policy::parse_or_expand("prose@1", ED).unwrap_err();
        assert_eq!(err.kind(), PolicyStringErrorKind::Noncanonical);
        assert!(
            err.to_string().contains("use the bare name `prose`"),
            "{err}"
        );
        let err = Policy::parse_or_expand("prose@1:any", ED).unwrap_err();
        assert_eq!(err.kind(), PolicyStringErrorKind::Noncanonical);
        assert!(
            err.to_string().contains("use the bare name `prose`"),
            "{err}"
        );
        let err = Policy::parse_or_expand("latin-text@1", ED).unwrap_err();
        assert_eq!(err.kind(), PolicyStringErrorKind::Noncanonical);
        assert!(
            err.to_string().contains("use the bare name `latin-text`"),
            "{err}"
        );
        // @2 is well-formed and unavailable (UnknownId).
        let err = Policy::parse(seal("tp1:u18:any:emoji@2=reject")).unwrap_err();
        assert_eq!(err.kind(), PolicyStringErrorKind::UnknownId);
        assert!(err.kind().is_unavailable());
        // Value is checked before explicit @1 ID.
        let err = Policy::parse(seal("tp1:u18:any:emoji@1=permit")).unwrap_err();
        assert!(matches!(
            err.kind(),
            PolicyStringErrorKind::InvalidSyntax { .. }
        ));
        // Edition .0 and r1 are Noncanonical; u18.1 and u18r2 are UnsupportedEdition.
        for bad_ed in ["u18.0", "u18r1", "u18.0r1", "u18.1r1"] {
            let err = Policy::parse(seal(&format!("tp1:{bad_ed}:any"))).unwrap_err();
            assert_eq!(err.kind(), PolicyStringErrorKind::Noncanonical, "{bad_ed}");
        }
        for unsup in ["u18.1", "u18r2", "u19"] {
            let err = Policy::parse(seal(&format!("tp1:{unsup}:any"))).unwrap_err();
            assert_eq!(
                err.kind(),
                PolicyStringErrorKind::UnsupportedEdition,
                "{unsup}"
            );
        }
        for invalid_ed in ["u18.0.0-e18.0-cldr49-r1", "u018", "u18r0", "u0"] {
            let err = Policy::parse(seal(&format!("tp1:{invalid_ed}:any"))).unwrap_err();
            assert!(
                matches!(err.kind(), PolicyStringErrorKind::InvalidSyntax { .. }),
                "{invalid_ed}: {err}"
            );
        }
        // One version per rule family (adjacent and non-adjacent).
        for dup in [
            "tp1:u18:any:emoji=reject,emoji@2=reject",
            "tp1:u18:any:blank=reject,blank-substitutes=reject,blank@2=reject",
        ] {
            let err = Policy::parse(seal(dup)).unwrap_err();
            assert_eq!(err.kind(), PolicyStringErrorKind::Duplicate, "{dup}: {err}");
        }
        assert_eq!(
            Policy::parse_or_expand("any:emoji=reject,emoji@2=reject", ED)
                .unwrap_err()
                .kind(),
            PolicyStringErrorKind::Duplicate
        );
        // Reserved names are InvalidSyntax, not UnknownId.
        for bad in [
            "bom",
            "bytes",
            "scalars",
            "utf16",
            "graphemes",
            "any",
            "tp2",
            "u2212",
        ] {
            let err = Policy::parse(seal(&format!("tp1:u18:any:{bad}=reject"))).unwrap_err();
            assert!(
                matches!(err.kind(), PolicyStringErrorKind::InvalidSyntax { .. }),
                "{bad}: {err}"
            );
        }
        // Malformed scalar spans stay InvalidSyntax, never UnknownId.
        for bad_span in ["u02212", "ud800", "u110000"] {
            let err = Policy::parse(seal(&format!("tp1:u18:latin-text+{bad_span}"))).unwrap_err();
            assert!(
                matches!(err.kind(), PolicyStringErrorKind::InvalidSyntax { .. }),
                "{bad_span}: {err}"
            );
        }
        // EditionName capacity check (short and >32-byte truncation).
        let short_name = EditionName::new("u18.1r2");
        assert_eq!(short_name.as_str(), "u18.1r2");
        assert!(!short_name.cut);
        let long_id = "u12345678901234567890123456789012345";
        let long_name = EditionName::new(long_id);
        assert_eq!(long_name.as_str().len(), EditionName::CAPACITY);
        assert!(long_name.cut);
    }
}
