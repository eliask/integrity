//! `tp1:` policy strings: the compact, permanent spelling of a schema-1 policy document.
//! [Specification](../spec/policy-string-1.md)

use std::fmt::{self, Write as _};
use std::ops::Range;

use bounded_unicode::Edition;

use crate::canonical::{
    is_abnf_definition_id, is_abnf_edition_id, is_abnf_positive, is_abnf_uint,
    resolve_installed_edition, try_vec_from_slice,
};
use crate::policy::check_rule_feature_for_edition;
use crate::profile::repertoire::check_pack_feature;
use crate::{
    BomMode, BuildError, FieldId, IngressConfig, IngressMode, LimitBounds, Limits, MAX_POLICY_INT,
    PackId, PackSet, PolicyDocumentError, Repertoire, ResolvedPolicy, RuleAction, RuleEntry,
    RuleId, Unit, generated_properties,
};

const MARKER: &str = "tp1";
const CHECK_LEN: usize = 16;
const RULE_COUNT: usize = RuleId::ALL.len();
const MAX_SETTINGS: usize = RULE_COUNT + Unit::ALL.len() + 1;

/// The two frozen compression bases of `tp1`, in the ASCII order of their profile tokens.
/// Never add a base: a new candidate could change the canonical spelling of an existing policy.
const BASES: [(&str, FieldId); 2] = [
    ("custom+label@1", FieldId::LABEL_V1),
    ("custom+prose@1", FieldId::PROSE_V1),
];

/// Why a policy string was refused.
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
    /// A well-formed field, pack or rule ID that the catalogue does not define.
    UnknownId,
    /// A pack or setting key appears twice.
    Duplicate,
    /// A setting restates the profile or the default, so the string has a shorter spelling.
    RedundantSetting,
    /// A rule setting follows a named field, whose rules are fixed.
    FieldRuleMismatch,
    /// A valid policy spelled differently from its canonical string.
    Noncanonical,
    /// The checksum does not match the policy the string resolves to.
    ChecksumMismatch,
    /// A short policy carries a checksum, which belongs only to the pinned `tp1:` form.
    UnexpectedChecksum,
    /// A rule set to `repair` has no repair.
    NoRepair,
    /// A minimum exceeds its maximum.
    ConflictingLimits,
    /// An integer exceeds 9007199254740991.
    IntegerOutOfRange,
    /// The field does not accept these parameters.
    IncompatiblePolicy,
    /// The definition needs a crate feature that this build leaves out.
    FeatureDisabled {
        feature: &'static str,
        id: &'static str,
    },
    AllocationFailed,
}

impl fmt::Display for PolicyStringErrorKind {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidSyntax { expected } => write!(out, "expected {expected}"),
            Self::UnsupportedVersion => {
                out.write_str("unsupported policy string version; this build reads tp1")
            }
            Self::UnsupportedEdition => out.write_str("edition is not supported by this build"),
            Self::UnknownId => out.write_str("unknown rule, pack or field ID"),
            Self::Duplicate => out.write_str("repeated pack or setting"),
            Self::RedundantSetting => {
                out.write_str("setting repeats the profile or the default; leave it out")
            }
            Self::FieldRuleMismatch => out.write_str(
                "a named field takes no rule settings; use custom+prose@1 or custom+label@1",
            ),
            Self::Noncanonical => out.write_str(
                "not the canonical spelling; sort packs and settings and use the shortest profile",
            ),
            Self::ChecksumMismatch => out.write_str("checksum does not match the policy"),
            Self::UnexpectedChecksum => {
                out.write_str("only a tp1: string carries a checksum; a short policy has none")
            }
            Self::NoRepair => out.write_str("rule has no repair"),
            Self::ConflictingLimits => out.write_str("minimum limit exceeds maximum limit"),
            Self::IntegerOutOfRange => out.write_str("integer exceeds 9007199254740991"),
            Self::IncompatiblePolicy => {
                out.write_str("policy parameters are incompatible with the field")
            }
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
}

impl PolicyStringError {
    const fn new(kind: PolicyStringErrorKind, span: Range<usize>) -> Self {
        Self {
            kind,
            start: span.start,
            end: span.end,
        }
    }

    pub const fn kind(&self) -> PolicyStringErrorKind {
        self.kind
    }

    /// Byte range of the input that shows the defect. It is empty when no part of the input is
    /// to blame, as when the build has no default edition for a short policy.
    pub const fn span(&self) -> Range<usize> {
        self.start..self.end
    }
}

impl fmt::Display for PolicyStringError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{} (bytes {}..{})", self.kind, self.start, self.end)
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

#[derive(Clone, Copy, Eq, PartialEq)]
enum ProfileSpec {
    Field(FieldId),
    Custom(Option<FieldId>),
}

impl ProfileSpec {
    fn token(self) -> &'static str {
        match self {
            Self::Field(field) => field.as_str(),
            Self::Custom(None) => "custom",
            Self::Custom(Some(base)) => BASES
                .iter()
                .find(|(_, field)| *field == base)
                .map_or("custom", |(token, _)| token),
        }
    }

    fn base_rules(self) -> &'static [RuleEntry] {
        match self {
            Self::Custom(Some(base)) => ResolvedPolicy::field_definition_rules(base),
            Self::Field(_) | Self::Custom(None) => &[],
        }
    }
}

type ActionTable = [Option<RuleAction>; RULE_COUNT];

fn action_table(rules: &[RuleEntry]) -> ActionTable {
    let mut table = [None; RULE_COUNT];
    for entry in rules {
        if let Some(slot) = table.get_mut(entry.id.index()) {
            *slot = Some(entry.action);
        }
    }
    table
}

fn action_word(action: Option<RuleAction>) -> &'static str {
    action.map_or("off", |action| action.as_str())
}

#[derive(Clone, Copy)]
enum Setting {
    Rule(RuleId, Option<RuleAction>),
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
            Self::Rule(_, action) => out.write_str(action_word(action)),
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

    fn len(self) -> usize {
        let value = match self {
            Self::Rule(_, action) => action_word(action).len(),
            Self::Limit(_, bounds) => {
                2 + bounds.min.map_or(0, decimal_len) + bounds.max.map_or(0, decimal_len)
            }
            Self::Bom => "strip".len(),
        };
        self.key().len() + 1 + value
    }
}

fn decimal_len(mut value: u64) -> usize {
    let mut len = 1;
    while value >= 10 {
        value /= 10;
        len += 1;
    }
    len
}

/// Settings of one encoding, sorted by key in ASCII order.
struct Settings {
    items: [Setting; MAX_SETTINGS],
    len: usize,
}

impl Settings {
    fn new(policy: &ResolvedPolicy, profile: ProfileSpec) -> Self {
        let mut settings = Self {
            items: [Setting::Bom; MAX_SETTINGS],
            len: 0,
        };
        if let ProfileSpec::Custom(_) = profile {
            let wanted = action_table(policy.rules());
            let base = action_table(profile.base_rules());
            for &rule in RuleId::ALL {
                let index = rule.index();
                let action = wanted.get(index).copied().flatten();
                if action != base.get(index).copied().flatten() {
                    settings.push(Setting::Rule(rule, action));
                }
            }
        }
        for unit in Unit::ALL {
            let bounds = policy.limits().get(unit);
            if !bounds.is_empty() {
                settings.push(Setting::Limit(unit, bounds));
            }
        }
        match policy.ingress().bom {
            BomMode::Text => {}
            BomMode::StripEncodedSignature => settings.push(Setting::Bom),
        }
        settings
            .as_mut_slice()
            .sort_unstable_by(|a, b| a.key().cmp(b.key()));
        settings
    }

    fn push(&mut self, setting: Setting) {
        if let Some(slot) = self.items.get_mut(self.len) {
            *slot = setting;
            self.len += 1;
        }
    }

    fn as_slice(&self) -> &[Setting] {
        self.items.get(..self.len).unwrap_or_default()
    }

    fn as_mut_slice(&mut self) -> &mut [Setting] {
        self.items.get_mut(..self.len).unwrap_or_default()
    }

    /// Bytes of the settings section including its leading `:`, or zero when it is omitted.
    fn section_len(&self) -> usize {
        let items = self.as_slice();
        if items.is_empty() {
            return 0;
        }
        items.iter().map(|setting| setting.len()).sum::<usize>() + items.len()
    }

    fn write(&self, out: &mut impl fmt::Write) -> fmt::Result {
        for (i, setting) in self.as_slice().iter().enumerate() {
            out.write_char(if i == 0 { ':' } else { ',' })?;
            setting.write(out)?;
        }
        Ok(())
    }
}

/// Pick the profile token: the named field, or the shortest complete encoding among the three
/// unnamed candidates. Equal lengths resolve to the ASCII-first string, which is the order of
/// the candidates below.
fn canonical_profile(policy: &ResolvedPolicy) -> Result<ProfileSpec, PolicyDocumentError> {
    if let Some(field) = policy.field_id() {
        if policy.rules() != ResolvedPolicy::field_definition_rules(field) {
            return Err(PolicyDocumentError::FieldRuleMismatch);
        }
        return Ok(ProfileSpec::Field(field));
    }
    let candidates = [
        ProfileSpec::Custom(Some(BASES[0].1)),
        ProfileSpec::Custom(Some(BASES[1].1)),
        ProfileSpec::Custom(None),
    ];
    let mut best = ProfileSpec::Custom(None);
    let mut best_len = usize::MAX;
    for candidate in candidates {
        let len = candidate.token().len() + Settings::new(policy, candidate).section_len();
        if len < best_len {
            best = candidate;
            best_len = len;
        }
    }
    Ok(best)
}

/// Write everything before the checksum. A short policy omits `tp1:EDITION:`.
fn write_body(
    policy: &ResolvedPolicy,
    profile: ProfileSpec,
    pinned: bool,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    match policy.ingress().mode {
        IngressMode::Strict => {}
    }
    if pinned {
        out.write_str(MARKER)?;
        out.write_char(':')?;
        out.write_str(policy.edition().id())?;
        out.write_char(':')?;
    }
    out.write_str(profile.token())?;
    out.write_char(':')?;
    match policy.repertoire().pack_set() {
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
    Settings::new(policy, profile).write(out)
}

fn write_check(policy: &ResolvedPolicy, out: &mut impl fmt::Write) -> fmt::Result {
    let digest = policy.policy_digest();
    for byte in digest.iter().take(CHECK_LEN / 2) {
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

const fn is_alphabet(byte: u8) -> bool {
    matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'@' | b'+' | b',' | b'=' | b':')
}

fn is_check(text: &str) -> bool {
    text.len() == CHECK_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_version_marker(text: &str) -> bool {
    text.strip_prefix("tp").is_some_and(is_abnf_positive)
}

fn build_error(error: BuildError) -> PolicyStringErrorKind {
    match error {
        BuildError::ConflictingLimits(_) => PolicyStringErrorKind::ConflictingLimits,
        BuildError::LimitOutOfRange(_) => PolicyStringErrorKind::IntegerOutOfRange,
        BuildError::FeatureDisabled { feature, id } => {
            PolicyStringErrorKind::FeatureDisabled { feature, id }
        }
        BuildError::AllocationFailed => PolicyStringErrorKind::AllocationFailed,
        _ => PolicyStringErrorKind::IncompatiblePolicy,
    }
}

fn parse_edition(token: Token<'_>) -> Result<Edition, PolicyStringError> {
    if !is_abnf_edition_id(token.text) {
        return Err(token.syntax("an edition ID such as u18.0.0-e18.0-cldr49-r1"));
    }
    if let Some(edition) = resolve_installed_edition(token.text) {
        return Ok(edition);
    }
    if !cfg!(feature = "edition-u18") && token.text == generated_properties::EDITION_ID {
        return Err(token.error(PolicyStringErrorKind::FeatureDisabled {
            feature: "edition-u18",
            id: generated_properties::EDITION_ID,
        }));
    }
    Err(token.error(PolicyStringErrorKind::UnsupportedEdition))
}

/// The newest edition in the supported intersection of both crates in this build.
fn default_edition() -> Result<Edition, PolicyStringError> {
    Edition::latest()
        .and_then(|edition| resolve_installed_edition(edition.id()))
        .ok_or(PolicyStringError::new(
            PolicyStringErrorKind::FeatureDisabled {
                feature: "edition-u18",
                id: generated_properties::EDITION_ID,
            },
            0..0,
        ))
}

fn parse_profile(token: Token<'_>) -> Result<ProfileSpec, PolicyStringError> {
    if token.text == "custom" {
        return Ok(ProfileSpec::Custom(None));
    }
    if let Some((_, base)) = token.split_once("+")
        && token.text.starts_with("custom+")
    {
        return BASES
            .iter()
            .find(|(spelling, _)| *spelling == token.text)
            .map(|&(_, field)| ProfileSpec::Custom(Some(field)))
            .ok_or_else(|| base.syntax("the compression base prose@1 or label@1"));
    }
    if !is_abnf_definition_id(token.text) {
        return Err(token.syntax("a field ID, custom, custom+prose@1 or custom+label@1"));
    }
    FieldId::from_id(token.text)
        .map(ProfileSpec::Field)
        .ok_or_else(|| token.error(PolicyStringErrorKind::UnknownId))
}

fn parse_repertoire(token: Token<'_>) -> Result<Repertoire, PolicyStringError> {
    if token.text == "any" {
        return Ok(Repertoire::unrestricted());
    }
    let mut set: Option<PackSet> = None;
    let mut previous: Option<&str> = None;
    for pack in token.split('+') {
        if !is_abnf_definition_id(pack.text) {
            return Err(pack.syntax("any, or pack IDs joined by +"));
        }
        if let Some(previous) = previous {
            if pack.text == previous {
                return Err(pack.error(PolicyStringErrorKind::Duplicate));
            }
            if pack.text < previous {
                return Err(pack.error(PolicyStringErrorKind::Noncanonical));
            }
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
        .ok_or_else(|| token.syntax("any, or pack IDs joined by +"))
}

fn parse_uint(token: Token<'_>) -> Result<u64, PolicyStringError> {
    if !is_abnf_uint(token.text) {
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

struct Parsed {
    actions: ActionTable,
    limits: Limits,
    bom: BomMode,
}

fn parse_settings(
    token: Option<Token<'_>>,
    profile: ProfileSpec,
    edition: Edition,
) -> Result<Parsed, PolicyStringError> {
    let base = action_table(profile.base_rules());
    let mut parsed = Parsed {
        actions: base,
        limits: Limits::empty(),
        bom: BomMode::Text,
    };
    let Some(token) = token else {
        return Ok(parsed);
    };
    let mut previous: Option<&str> = None;
    for setting in token.split(',') {
        let (key, value) = setting
            .split_once("=")
            .ok_or_else(|| setting.syntax("a KEY=VALUE setting"))?;
        if let Some(previous) = previous {
            if key.text == previous {
                return Err(setting.error(PolicyStringErrorKind::Duplicate));
            }
            if key.text < previous {
                return Err(setting.error(PolicyStringErrorKind::Noncanonical));
            }
        }
        previous = Some(key.text);
        if key.text == "bom" {
            match value.text {
                "strip" => parsed.bom = BomMode::StripEncodedSignature,
                "text" => return Err(setting.error(PolicyStringErrorKind::RedundantSetting)),
                _ => return Err(value.syntax("strip")),
            }
        } else if let Ok(unit) = key.text.parse::<Unit>() {
            *parsed.limits.get_mut(unit) = parse_bounds(value)?;
        } else if is_abnf_definition_id(key.text) {
            let action = match value.text {
                "reject" => Some(RuleAction::Reject),
                "repair" => Some(RuleAction::Repair),
                "off" => None,
                _ => return Err(value.syntax("reject, repair or off")),
            };
            if let ProfileSpec::Field(_) = profile {
                return Err(setting.error(PolicyStringErrorKind::FieldRuleMismatch));
            }
            let rule = RuleId::from_id(key.text)
                .ok_or_else(|| key.error(PolicyStringErrorKind::UnknownId))?;
            let slot = parsed
                .actions
                .get_mut(rule.index())
                .ok_or_else(|| key.error(PolicyStringErrorKind::UnknownId))?;
            if *slot == action {
                return Err(setting.error(PolicyStringErrorKind::RedundantSetting));
            }
            if action == Some(RuleAction::Repair) && !rule.descriptor().is_repairable() {
                return Err(setting.error(PolicyStringErrorKind::NoRepair));
            }
            if action.is_some()
                && let Err(error) = check_rule_feature_for_edition(edition, rule)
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

fn build_policy(
    whole: Token<'_>,
    edition: Edition,
    profile: ProfileSpec,
    repertoire: Repertoire,
    parsed: Parsed,
) -> Result<ResolvedPolicy, PolicyStringError> {
    let ingress = IngressConfig::new(IngressMode::Strict, parsed.bom);
    let fail = |error: BuildError| whole.error(build_error(error));
    match profile {
        ProfileSpec::Field(field) => {
            ResolvedPolicy::field(edition, field, repertoire, parsed.limits, ingress).map_err(fail)
        }
        ProfileSpec::Custom(_) => {
            let mut entries =
                [RuleEntry::new(RuleId::TAG_PAYLOADS_V1, RuleAction::Reject); RULE_COUNT];
            let mut len = 0;
            for &rule in RuleId::ALL {
                if let Some(action) = parsed.actions.get(rule.index()).copied().flatten() {
                    check_rule_feature_for_edition(edition, rule).map_err(fail)?;
                    if let Some(slot) = entries.get_mut(len) {
                        *slot = RuleEntry::new(rule, action);
                        len += 1;
                    }
                }
            }
            let entries = entries.get_mut(..len).unwrap_or_default();
            entries.sort_unstable_by_key(|entry| entry.id);
            let rules = try_vec_from_slice(entries).map_err(fail)?;
            Ok(ResolvedPolicy::from_parts(
                edition,
                None,
                ingress,
                repertoire,
                rules,
                parsed.limits,
            ))
        }
    }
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

fn parse(input: &[u8]) -> Result<ResolvedPolicy, PolicyStringError> {
    // Another version marker means another grammar, which may use other bytes, so it is
    // recognized before anything else.
    if let Some(marker) = input.split(|&b| b == b':').next()
        && marker.len() < input.len()
        && marker != MARKER.as_bytes()
        && std::str::from_utf8(marker).is_ok_and(is_version_marker)
    {
        return Err(PolicyStringError::new(
            PolicyStringErrorKind::UnsupportedVersion,
            0..marker.len(),
        ));
    }
    if let Some(pos) = input.iter().position(|&b| !is_alphabet(b)) {
        let len = input
            .get(pos..)
            .and_then(|rest| rest.utf8_chunks().next())
            .and_then(|chunk| chunk.valid().chars().next())
            .map_or(1, char::len_utf8);
        return Err(PolicyStringError::new(
            PolicyStringErrorKind::InvalidSyntax {
                expected: "only lowercase ASCII letters, digits and - . @ + , = :",
            },
            pos..pos + len,
        ));
    }
    // Every byte is ASCII after the alphabet check.
    let text = std::str::from_utf8(input).unwrap_or_default();
    let whole = Token { text, start: 0 };
    let mut sections: [Option<Token<'_>>; 6] = [None; 6];
    let mut count = 0;
    for section in whole.split(':') {
        if let Some(slot) = sections.get_mut(count) {
            *slot = Some(section);
        }
        count += 1;
    }
    let first = sections[0].unwrap_or(whole);

    if first.text == MARKER {
        const EXPECTED: &str = "tp1:EDITION:PROFILE:REPERTOIRE[:SETTINGS]:CHECK";
        let edition = parse_edition(sections[1].ok_or_else(|| whole.syntax(EXPECTED))?)?;
        let (profile, repertoire, settings, check) = match (count, sections) {
            (5, [_, _, Some(p), Some(r), Some(c), _]) => (p, r, None, c),
            (6, [_, _, Some(p), Some(r), Some(s), Some(c)]) => (p, r, Some(s), c),
            _ => return Err(whole.syntax(EXPECTED)),
        };
        if !is_check(check.text) {
            return Err(check.syntax("a checksum of 16 lowercase hex digits"));
        }
        let policy = resolve(whole, edition, profile, repertoire, settings)?;
        let body = Token {
            text: text
                .get(..check.start.saturating_sub(1))
                .unwrap_or_default(),
            start: 0,
        };
        compare(&policy, body, true)?;
        let mut expected = Expect::new(check.text.as_bytes());
        write_check(&policy, &mut expected)
            .map_err(|_| check.error(PolicyStringErrorKind::ChecksumMismatch))?;
        if expected.finish().is_some() {
            return Err(check.error(PolicyStringErrorKind::ChecksumMismatch));
        }
        return Ok(policy);
    }
    let last = count
        .checked_sub(1)
        .and_then(|i| sections.get(i).copied().flatten());
    if (3..=4).contains(&count)
        && let Some(last) = last.filter(|last| is_check(last.text))
    {
        return Err(last.error(PolicyStringErrorKind::UnexpectedChecksum));
    }
    let (profile, repertoire, settings) = match (count, sections) {
        (2, [Some(p), Some(r), ..]) => (p, r, None),
        (3, [Some(p), Some(r), Some(s), ..]) => (p, r, Some(s)),
        _ => {
            return Err(whole.syntax(
                "tp1:EDITION:PROFILE:REPERTOIRE[:SETTINGS]:CHECK or PROFILE:REPERTOIRE[:SETTINGS]",
            ));
        }
    };
    let policy = resolve(whole, default_edition()?, profile, repertoire, settings)?;
    compare(&policy, whole, false)?;
    Ok(policy)
}

fn resolve(
    whole: Token<'_>,
    edition: Edition,
    profile: Token<'_>,
    repertoire: Token<'_>,
    settings: Option<Token<'_>>,
) -> Result<ResolvedPolicy, PolicyStringError> {
    let profile = parse_profile(profile)?;
    let repertoire = parse_repertoire(repertoire)?;
    let parsed = parse_settings(settings, profile, edition)?;
    build_policy(whole, edition, profile, repertoire, parsed)
}

/// Require the input body to be the canonical spelling of the policy it resolved to.
fn compare(
    policy: &ResolvedPolicy,
    body: Token<'_>,
    pinned: bool,
) -> Result<(), PolicyStringError> {
    let noncanonical = || body.error(PolicyStringErrorKind::Noncanonical);
    let profile = canonical_profile(policy).map_err(|_| noncanonical())?;
    let mut expected = Expect::new(body.text.as_bytes());
    write_body(policy, profile, pinned, &mut expected).map_err(|_| noncanonical())?;
    match expected.finish() {
        None => Ok(()),
        Some(at) => Err(PolicyStringError::new(
            PolicyStringErrorKind::Noncanonical,
            section_at(body, at),
        )),
    }
}

impl ResolvedPolicy {
    /// Resolve a policy string: a pinned `tp1:` string, or a short `PROFILE:REPERTOIRE[:SETTINGS]`
    /// policy, which uses the newest edition of this build. Either must be the canonical spelling.
    pub fn from_policy_string(input: impl AsRef<[u8]>) -> Result<Self, PolicyStringError> {
        parse(input.as_ref())
    }

    /// The canonical pinned `tp1:` string, including the edition and the checksum.
    pub fn to_policy_string(&self) -> Result<String, PolicyDocumentError> {
        let profile = canonical_profile(self)?;
        let mut out = FallibleString(String::new());
        write_body(self, profile, true, &mut out)
            .and_then(|()| out.write_char(':'))
            .and_then(|()| write_check(self, &mut out))
            .map_err(|_| PolicyDocumentError::AllocationFailed)?;
        Ok(out.0)
    }
}

#[cfg(all(
    test,
    feature = "edition-u18",
    feature = "emoji-data",
    feature = "pack-latin",
    feature = "pack-greek",
    feature = "pack-cyrillic",
    feature = "pack-cjk"
))]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )]

    use super::*;
    use crate::{JcsObject, JcsValue, ParseLimits};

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
            PolicyStringErrorKind::FieldRuleMismatch => "FieldRuleMismatch",
            PolicyStringErrorKind::Noncanonical => "Noncanonical",
            PolicyStringErrorKind::ChecksumMismatch => "ChecksumMismatch",
            PolicyStringErrorKind::UnexpectedChecksum => "UnexpectedChecksum",
            PolicyStringErrorKind::NoRepair => "NoRepair",
            PolicyStringErrorKind::ConflictingLimits => "ConflictingLimits",
            PolicyStringErrorKind::IntegerOutOfRange => "IntegerOutOfRange",
            PolicyStringErrorKind::IncompatiblePolicy => "IncompatiblePolicy",
            PolicyStringErrorKind::FeatureDisabled { .. } => "FeatureDisabled",
            PolicyStringErrorKind::AllocationFailed => "AllocationFailed",
        }
    }

    #[test]
    fn valid_vectors_resolve_to_their_documents_and_format_back() {
        let valid = group("valid");
        assert!(valid.len() >= 16);
        for (name, entry) in valid.iter() {
            let string = text(entry, "string");
            let short = text(entry, "short");
            let canonical = text(entry, "canonical");
            let sha256 = text(entry, "sha256");

            let parsed = ResolvedPolicy::from_policy_string(string)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(parsed.to_canonical_json(), canonical, "{name}");
            assert_eq!(parsed.policy_digest_hex(), sha256, "{name}");
            assert_eq!(string.rsplit(':').next(), sha256.get(..CHECK_LEN), "{name}");

            let from_short = ResolvedPolicy::from_policy_string(short)
                .unwrap_or_else(|error| panic!("{name} short: {error}"));
            assert_eq!(from_short, parsed, "{name}");

            let document = ResolvedPolicy::from_json_str(canonical).unwrap();
            assert_eq!(document.to_policy_string().unwrap(), string, "{name}");
            assert_eq!(
                string.strip_prefix("tp1:u18.0.0-e18.0-cldr49-r1:"),
                Some(format!("{short}:{}", &sha256[..CHECK_LEN]).as_str()),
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
            let error = ResolvedPolicy::from_policy_string(string)
                .map(|policy| policy.to_policy_string().unwrap())
                .expect_err(name);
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

    #[test]
    fn documents_with_reserved_members_have_no_policy_string() {
        for (name, entry) in group("unformattable").iter() {
            assert_eq!(text(entry, "error"), "UnsupportedExtension");
            let error = ResolvedPolicy::from_json_str(text(entry, "document")).unwrap_err();
            assert_eq!(error, PolicyDocumentError::UnsupportedExtension, "{name}");
        }
    }

    #[test]
    fn every_unnamed_policy_formats_to_its_shortest_string() {
        // Toggle each rule against each base and check that the string round-trips and that no
        // other base would give a shorter string.
        let edition = Edition::LATEST;
        for base in [&[][..], PROSE, LABEL] {
            for &rule in RuleId::ALL {
                for action in [None, Some(RuleAction::Reject), Some(RuleAction::Repair)] {
                    if action == Some(RuleAction::Repair) && !rule.descriptor().is_repairable() {
                        continue;
                    }
                    let mut table = action_table(base);
                    table[rule.index()] = action;
                    let mut rules: Vec<RuleEntry> = RuleId::ALL
                        .iter()
                        .filter_map(|&id| table[id.index()].map(|a| RuleEntry::new(id, a)))
                        .collect();
                    rules.sort_unstable_by_key(|entry| entry.id);
                    let policy = ResolvedPolicy::from_parts(
                        edition,
                        None,
                        IngressConfig::strict_text(),
                        Repertoire::unrestricted(),
                        rules,
                        Limits::empty(),
                    );
                    let string = policy.to_policy_string().unwrap();
                    let parsed = ResolvedPolicy::from_policy_string(&string).unwrap();
                    assert_eq!(parsed, policy, "{string}");
                    let chosen = canonical_profile(&policy).unwrap();
                    let chosen_len =
                        chosen.token().len() + Settings::new(&policy, chosen).section_len();
                    for other in [
                        ProfileSpec::Custom(None),
                        ProfileSpec::Custom(Some(FieldId::PROSE_V1)),
                        ProfileSpec::Custom(Some(FieldId::LABEL_V1)),
                    ] {
                        let mut body = String::new();
                        write_body(&policy, other, true, &mut body).unwrap();
                        let len = other.token().len() + Settings::new(&policy, other).section_len();
                        assert!(chosen_len <= len, "{string} vs {body}");
                        if other != chosen && len == chosen_len {
                            assert!(string.as_str() < body.as_str(), "{string} vs {body}");
                        }
                    }
                }
            }
        }
    }

    const PROSE: &[RuleEntry] = ResolvedPolicy::field_definition_rules(FieldId::PROSE_V1);
    const LABEL: &[RuleEntry] = ResolvedPolicy::field_definition_rules(FieldId::LABEL_V1);
}
