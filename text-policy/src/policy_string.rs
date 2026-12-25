//! The pinned `tp1:` string, which spells a whole policy, and the short form that people type,
//! which a reader expands at once into a pinned policy.
//! [Specification](../spec/policy-string-1.md)

use std::fmt::{self, Write as _};
use std::ops::Range;

use crate::policy::{Limits, RULE_COUNT, RULES_BY_ID, RuleTable, check_rule_feature};
use crate::profile::repertoire::check_pack_feature;
use crate::sha256::sha256;
use crate::{
    Action, BomMode, BuildError, Edition, LimitBounds, MAX_POLICY_INT, PackId, PackSet, Policy,
    PresetId, Repertoire, RuleId, Unit, editions,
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
    /// For an unsupported edition, its ID, which the message names.
    edition: EditionName,
}

/// An edition ID kept for a message, cut at [`EditionName::CAPACITY`] bytes. Edition IDs are
/// ASCII, so any cut is at a character boundary.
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
            edition: EditionName::NONE,
        }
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
        write!(out, "{}", self.kind)?;
        if self.edition.len > 0 {
            let cut = if self.edition.cut { "..." } else { "" };
            write!(out, ": {}{cut}; it installs ", self.edition.as_str())?;
            let installed = Edition::installed();
            if installed.is_empty() {
                out.write_str("no edition")?;
            }
            for (i, edition) in installed.iter().enumerate() {
                if i > 0 {
                    out.write_str(", ")?;
                }
                out.write_str(edition.id())?;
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
fn settings(rules: &RuleTable, limits: &Limits, bom: BomMode) -> ([Setting; MAX_SETTINGS], usize) {
    let mut items = [Setting::Bom; MAX_SETTINGS];
    let mut len = 0;
    let mut push = |setting| {
        if let Some(slot) = items.get_mut(len) {
            *slot = setting;
            len += 1;
        }
    };
    for rule in RULES_BY_ID {
        let action = rules.get(rule.index()).copied().unwrap_or_default();
        if action != Action::Permit {
            push(Setting::Rule(rule, action));
        }
    }
    for unit in Unit::ALL {
        let bounds = limits.get(unit);
        if !bounds.is_empty() {
            push(Setting::Limit(unit, bounds));
        }
    }
    match bom {
        BomMode::Text => {}
        BomMode::StripEncodedSignature => push(Setting::Bom),
    }
    if let Some(sorted) = items.get_mut(..len) {
        sorted.sort_unstable_by(|a, b| a.key().cmp(b.key()));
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
    match repertoire.pack_set() {
        None => out.write_str("any")?,
        Some(packs) => {
            for (i, pack) in packs.iter().enumerate() {
                if i > 0 {
                    out.write_char('+')?;
                }
                out.write_str(pack.as_str())?;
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
    for byte in sha256(body.as_bytes()).iter().take(CHECK_LEN / 2) {
        write!(out, "{byte:02x}")?;
    }
    Ok(())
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
    let mut body = FallibleString(String::new());
    write_body(edition, repertoire, rules, limits, bom, &mut body)?;
    let mut check = FallibleString(String::new());
    write_check(&body.0, &mut check)?;
    let mut out = body;
    out.write_char(':')?;
    out.write_str(&check.0)?;
    Ok(out.0)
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
        for byte in s.bytes() {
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

fn is_definition_id(s: &str) -> bool {
    s.split_once('@')
        .is_some_and(|(name, rev)| is_name(name) && is_positive(rev))
}

fn is_version_tuple(s: &str, min_parts: usize, max_parts: usize) -> bool {
    let mut count = 0usize;
    for part in s.split('.') {
        count += 1;
        if count > max_parts || !is_uint(part) {
            return false;
        }
    }
    count >= min_parts
}

fn is_edition_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('u') else {
        return false;
    };
    let Some((unicode, rest)) = rest.split_once("-e") else {
        return false;
    };
    let Some((emoji, rest)) = rest.split_once("-cldr") else {
        return false;
    };
    let Some((cldr, rev)) = rest.split_once("-r") else {
        return false;
    };
    is_version_tuple(unicode, 3, 3)
        && is_version_tuple(emoji, 2, 2)
        && is_version_tuple(cldr, 1, 3)
        && is_positive(rev)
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
        BuildError::LimitOutOfRange(_) => PolicyStringErrorKind::IntegerOutOfRange,
        BuildError::NoRepair(_) => PolicyStringErrorKind::NoRepair,
        BuildError::FeatureDisabled { feature, id } => {
            PolicyStringErrorKind::FeatureDisabled { feature, id }
        }
        _ => PolicyStringErrorKind::AllocationFailed,
    }
}

type Sections<'a> = (Token<'a>, [Option<Token<'a>>; 6], usize);

/// Check the alphabet and split the input into its `:`-separated sections.
fn sections(input: &[u8]) -> Result<Sections<'_>, PolicyStringError> {
    if let Some(pos) = input.iter().position(|&b| !is_alphabet(b)) {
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
    let mut count = 0;
    for section in whole.split(':') {
        if let Some(slot) = found.get_mut(count) {
            *slot = Some(section);
        }
        count += 1;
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
    if !is_edition_id(token.text) {
        return Err(token.syntax("an edition ID such as u18.0.0-e18.0-cldr49-r1"));
    }
    if let Some(edition) = Edition::from_id(token.text) {
        return Ok(edition);
    }
    if let Some((id, feature)) = editions::disabled_feature(token.text) {
        return Err(token.error(PolicyStringErrorKind::FeatureDisabled { feature, id }));
    }
    let mut error = token.error(PolicyStringErrorKind::UnsupportedEdition);
    error.edition = EditionName::new(token.text);
    Err(error)
}

fn parse_preset(token: Token<'_>) -> Result<PresetId, PolicyStringError> {
    if !is_definition_id(token.text) {
        return Err(token.syntax("a preset ID such as prose@1 or label@1"));
    }
    PresetId::from_id(token.text).ok_or_else(|| token.error(PolicyStringErrorKind::UnknownId))
}

fn parse_repertoire(token: Token<'_>, form: Form) -> Result<Repertoire, PolicyStringError> {
    const EXPECTED: &str = "a repertoire: any, or pack IDs joined by +";
    if token.text == "any" {
        return Ok(Repertoire::unrestricted());
    }
    // A preset where the repertoire belongs.
    if PresetId::from_id(token.text).is_some() {
        return Err(token.syntax(EXPECTED));
    }
    let mut set: Option<PackSet> = None;
    let mut previous: Option<&str> = None;
    for pack in token.split('+') {
        if !is_definition_id(pack.text) {
            return Err(pack.syntax(EXPECTED));
        }
        // A short form takes its packs in any order; a pin spells them sorted.
        let repeated = match form {
            Form::Pinned => previous == Some(pack.text),
            Form::Short => token
                .split('+')
                .take_while(|earlier| earlier.start < pack.start)
                .any(|earlier| earlier.text == pack.text),
        };
        if repeated {
            return Err(pack.error(PolicyStringErrorKind::Duplicate));
        }
        if form == Form::Pinned
            && let Some(previous) = previous
            && pack.text < previous
        {
            return Err(pack.error(PolicyStringErrorKind::Noncanonical));
        }
        previous = Some(pack.text);
        let id = PackId::from_id(pack.text)
            .ok_or_else(|| pack.error(PolicyStringErrorKind::UnknownId))?;
        if let Err(error) = check_pack_feature(id) {
            return Err(pack.error(build_error(error)));
        }
        match &mut set {
            Some(set) => set.insert(id),
            None => set = Some(PackSet::single(id)),
        }
    }
    set.map(Repertoire::packs)
        .ok_or_else(|| token.syntax(EXPECTED))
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
    for setting in token.split(',') {
        let (key, value) = setting
            .split_once("=")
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
        } else if is_definition_id(key.text) {
            let action = match (value.text, form) {
                ("reject", _) => Action::Reject,
                ("repair", _) => Action::Repair,
                ("permit", Form::Short) => Action::Permit,
                (_, Form::Pinned) => return Err(value.syntax("reject or repair")),
                (_, Form::Short) => return Err(value.syntax("reject, repair or permit")),
            };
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
                && let Err(error) = check_rule_feature(rule)
            {
                return Err(key.error(build_error(error)));
            }
            *slot = action;
        } else {
            return Err(key.syntax("a rule ID, bytes, scalars, utf16, graphemes or bom"));
        }
    }
    Ok(parsed)
}

/// Every rule a preset sets is available in this build.
fn check_start(token: Token<'_>, start: &RuleTable) -> Result<(), PolicyStringError> {
    for (index, &action) in start.iter().enumerate() {
        if action != Action::Permit
            && let Some(&rule) = RuleId::ALL.get(index)
            && let Err(error) = check_rule_feature(rule)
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
    let repertoire = parse_repertoire(repertoire, Form::Pinned)?;
    let parsed = parse_settings(
        settings,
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
    Policy::from_parts(edition, repertoire, parsed.rules, parsed.limits, parsed.bom)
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
    let (start, start_bom) = match preset {
        Some(token) => {
            let preset = parse_preset(token)?;
            let table = preset.table();
            check_start(token, &table)?;
            (table, preset.bom())
        }
        None => ([Action::Permit; RULE_COUNT], BomMode::Text),
    };
    let repertoire = match repertoire {
        Some(token) => parse_repertoire(token, Form::Short)?,
        None => Repertoire::unrestricted(),
    };
    let parsed = parse_settings(settings, start, start_bom, Form::Short)?;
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

    const ED: Edition = Edition::U18_0_2026;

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
            _ => Repertoire::packs(
                PackSet::new(
                    repertoire
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|pack| PackId::from_id(pack.as_str().unwrap()).unwrap()),
                )
                .unwrap(),
            ),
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
        let input = "tp1:u19.0.0-e19.0-cldr50-r1:latin-text@1:bb12dd2d1a8a7744";
        let error = crate::Policy::parse(input).unwrap_err();
        assert_eq!(error.kind(), PolicyStringErrorKind::UnsupportedEdition);
        let installed: Vec<&str> = Edition::installed().iter().map(|e| e.id()).collect();
        assert_eq!(
            error.to_string(),
            format!(
                "edition is not supported by this build: u19.0.0-e19.0-cldr50-r1; it installs {} \
                 (bytes 4..27)",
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
            PolicyStringErrorKind::FeatureDisabled {
                feature: "emoji-data",
                id: "emoji@1",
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
        let prose = Policy::parse_or_expand("prose@1:any", ED).unwrap();
        assert_eq!(prose.preset(), Some(PresetId::PROSE_V1));
        let edited =
            Policy::parse_or_expand("prose@1:any:line-end-whitespace@1=reject", ED).unwrap();
        assert_eq!(edited.preset(), None);
        let back = edited
            .into_builder()
            .action(RuleId::LINE_END_WHITESPACE_V1, Action::Repair)
            .build()
            .unwrap();
        assert_eq!(back, prose);
        assert_eq!(back.preset(), Some(PresetId::PROSE_V1));
    }

    #[test]
    fn whitespace_or_a_byte_order_mark_copied_with_a_pin_is_named() {
        let pin = Policy::parse_or_expand("prose@1", ED)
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
        let error = Policy::parse_or_expand("prose@1\n", ED).unwrap_err();
        assert!(
            error.to_string().contains("line feed at the end"),
            "{error}"
        );
    }

    #[test]
    fn the_checksum_is_checked_before_editions_and_ids() {
        let pin = Policy::parse_or_expand("any:emoji@1=reject", ED).unwrap();
        // An intact pin naming what the build lacks is unavailable.
        let later = pin.as_str().replace("emoji@1", "emoji@9");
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
        assert_eq!(expand("prose@1"), expand("prose@1:any"));
        assert_eq!(expand("source@1"), expand("source@1:any"));
        assert_eq!(
            expand("label@1:bom=strip,graphemes=..80"),
            expand("label@1:any:graphemes=..80,bom=strip")
        );
        assert_eq!(
            expand("east-asian-text@1+latin-text@1:emoji@1=reject,bytes=0.."),
            expand("latin-text@1+east-asian-text@1:bytes=0..,emoji@1=reject")
        );
        for (short, kind) in [
            (
                "latin-text@1+east-asian-text@1+latin-text@1",
                PolicyStringErrorKind::Duplicate,
            ),
            (
                "any:emoji@1=reject,cr@1=repair,emoji@1=permit",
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
}
