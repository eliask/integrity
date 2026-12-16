use std::fmt;

use crate::Edition;

use crate::policy::{check_rule_feature, field_accepts_parameters};
use crate::profile::repertoire::check_pack_feature;
use crate::{
    BomMode, BuildError, FieldId, IngressConfig, IngressMode, LimitBounds, Limits, PackId, PackSet,
    Repertoire, ResolvedPolicy, RuleAction, RuleEntry, RuleId, Stage, Unit, editions,
};

use crate::json::{JcsObject, JcsValue, JsonError, ParseLimits, write_jcs_string};
use crate::sha256::{Sha256, hex_digest};

/// Maximum integer representable in schema-1 policy documents (`2^53 - 1`).
pub const MAX_POLICY_INT: u64 = crate::json::MAX_INT;

/// ASCII domain separator (including trailing NUL byte) for canonical policy digests.
pub const CANONICAL_POLICY_DIGEST_DOMAIN: &[u8] = b"text-policy-canonical-v1\0";

/// ASCII domain separator (including trailing NUL byte) for edition manifest digests.
pub const EDITION_MANIFEST_DIGEST_DOMAIN: &[u8] = b"text-policy-edition-manifest-v1\0";

fn domain_sha256(domain: &[u8], payload: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(payload);
    hasher.finalize()
}

/// Compute `SHA-256("text-policy-canonical-v1\0" || canonical_json)`.
pub fn canonical_policy_digest(canonical_json: &[u8]) -> [u8; 32] {
    domain_sha256(CANONICAL_POLICY_DIGEST_DOMAIN, canonical_json)
}

/// Compute `SHA-256("text-policy-canonical-v1\0" || canonical_json)` as lowercase hex.
pub fn canonical_policy_digest_hex(canonical_json: &[u8]) -> String {
    hex_digest(&canonical_policy_digest(canonical_json))
}

/// Compute `SHA-256("text-policy-edition-manifest-v1\0" || canonical_manifest_json)`.
pub fn edition_manifest_digest(canonical_manifest_json: &[u8]) -> [u8; 32] {
    domain_sha256(EDITION_MANIFEST_DIGEST_DOMAIN, canonical_manifest_json)
}

/// Compute `SHA-256("text-policy-edition-manifest-v1\0" || canonical_manifest_json)` as lowercase hex.
pub fn edition_manifest_digest_hex(canonical_manifest_json: &[u8]) -> String {
    hex_digest(&edition_manifest_digest(canonical_manifest_json))
}

/// Errors produced when parsing, validating, or resolving a schema-1 policy document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum PolicyDocumentError {
    ConstructionLimitExceeded,
    InvalidJson,
    InvalidString,
    DuplicateKey,
    InvalidInteger,
    IntegerOutOfRange,
    WrongType,
    UnknownMember,
    MissingMember,
    UnsupportedSchema,
    UnsupportedSemantics,
    InvalidId,
    InvalidDigest,
    UnsupportedEdition,
    EditionDigestMismatch,
    UnknownId,
    MissingRepertoire,
    EmptyPacks,
    ConflictingRepertoire,
    IncompatiblePolicy,
    ConflictingLimits,
    DuplicateRule,
    NoRepair,
    InvalidValue,
    InvalidStages,
    UnsupportedExtension,
    FieldRuleMismatch,
    AllocationFailed,
    FeatureDisabled {
        feature: &'static str,
        id: &'static str,
    },
}

impl PolicyDocumentError {
    /// If this error is [`PolicyDocumentError::FeatureDisabled`], return `(feature, id)`.
    pub const fn disabled_feature(&self) -> Option<(&'static str, &'static str)> {
        match *self {
            Self::FeatureDisabled { feature, id } => Some((feature, id)),
            _ => None,
        }
    }
}

impl fmt::Display for PolicyDocumentError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::FeatureDisabled { feature, id } = *self {
            return write!(
                out,
                "{id} requires the `{feature}` crate feature, which is disabled in this build"
            );
        }
        out.write_str(match self {
            Self::ConstructionLimitExceeded => "policy document exceeds construction limits",
            Self::InvalidJson => "invalid UTF-8 or JSON syntax",
            Self::InvalidString => "invalid UTF-16 surrogate escape in JSON string",
            Self::DuplicateKey => "duplicate JSON object key",
            Self::InvalidInteger => "JSON number must be a non-negative decimal integer",
            Self::IntegerOutOfRange => "integer exceeds 0..=9007199254740991",
            Self::WrongType => "unexpected JSON value type",
            Self::UnknownMember => "unknown policy document member",
            Self::MissingMember => "missing required policy document member",
            Self::UnsupportedSchema => "unsupported policy schema version",
            Self::UnsupportedSemantics => "unsupported policy semantics version",
            Self::InvalidId => "invalid policy identifier syntax",
            Self::InvalidDigest => "invalid SHA-256 hex digest syntax",
            Self::UnsupportedEdition => "edition is not supported by this build",
            Self::EditionDigestMismatch => "edition digest does not match installed edition",
            Self::UnknownId => "unknown rule, pack or field identifier",
            Self::MissingRepertoire => "missing repertoire selection",
            Self::EmptyPacks => "repertoire packs array must not be empty",
            Self::ConflictingRepertoire => "packs member is not allowed in unrestricted mode",
            Self::IncompatiblePolicy => {
                "policy parameters are incompatible with the asserted field"
            }
            Self::ConflictingLimits => "minimum limit exceeds maximum limit",
            Self::DuplicateRule => "duplicate rule ID in rules array",
            Self::NoRepair => "rule has no schema-1 repair definition",
            Self::InvalidValue => "invalid enumerated member value",
            Self::InvalidStages => "invalid or mismatched rule stages",
            Self::UnsupportedExtension => "non-empty extension arrays are unsupported in 1.0",
            Self::FieldRuleMismatch => "expanded rules do not match the asserted field definition",
            Self::AllocationFailed => "memory allocation failed",
            Self::FeatureDisabled { .. } => "required crate feature is disabled in this build",
        })
    }
}

impl std::error::Error for PolicyDocumentError {}

fn try_vec_with_capacity<T>(cap: usize) -> Result<Vec<T>, PolicyDocumentError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(cap)
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    Ok(vec)
}

pub(crate) fn try_vec_from_slice<T: Copy>(slice: &[T]) -> Result<Vec<T>, BuildError> {
    let mut vec = Vec::new();
    vec.try_reserve_exact(slice.len())
        .map_err(|_| BuildError::AllocationFailed)?;
    vec.extend_from_slice(slice);
    Ok(vec)
}

fn try_push_str(out: &mut String, s: &str) -> Result<(), PolicyDocumentError> {
    out.try_reserve(s.len())
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    out.push_str(s);
    Ok(())
}

fn try_clone_str(s: &str) -> Result<String, PolicyDocumentError> {
    let mut out = String::new();
    try_push_str(&mut out, s)?;
    Ok(out)
}

struct FallibleJsonString(String);

impl fmt::Write for FallibleJsonString {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0.try_reserve(s.len()).map_err(|_| fmt::Error)?;
        self.0.push_str(s);
        Ok(())
    }
}

pub(crate) fn try_resolved_policy_canonical_json(
    policy: &ResolvedPolicy,
) -> Result<String, PolicyDocumentError> {
    let mut out = FallibleJsonString(String::new());
    write_resolved_policy_canonical(policy, &mut out)
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    Ok(out.0)
}

impl From<JsonError> for PolicyDocumentError {
    fn from(error: JsonError) -> Self {
        match error {
            JsonError::LimitExceeded => Self::ConstructionLimitExceeded,
            JsonError::InvalidJson => Self::InvalidJson,
            JsonError::InvalidString => Self::InvalidString,
            JsonError::DuplicateKey => Self::DuplicateKey,
            JsonError::InvalidInteger => Self::InvalidInteger,
            JsonError::IntegerOutOfRange => Self::IntegerOutOfRange,
            JsonError::AllocationFailed => Self::AllocationFailed,
        }
    }
}

// ============================================================================
// ABNF Identifier Validation
// ============================================================================

pub(crate) fn is_abnf_uint(s: &str) -> bool {
    s == "0" || is_abnf_positive(s)
}

pub(crate) fn is_abnf_positive(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    matches!(first, b'1'..=b'9') && bytes.all(|b| b.is_ascii_digit())
}

fn is_abnf_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    let mut prev_hyphen = false;
    for b in bytes {
        match b {
            b'a'..=b'z' | b'0'..=b'9' => prev_hyphen = false,
            b'-' => {
                if prev_hyphen {
                    return false;
                }
                prev_hyphen = true;
            }
            _ => return false,
        }
    }
    !prev_hyphen
}

pub(crate) fn is_abnf_definition_id(s: &str) -> bool {
    let Some((name, rev)) = s.split_once('@') else {
        return false;
    };
    is_abnf_name(name) && is_abnf_positive(rev)
}

fn is_abnf_semantics_id(s: &str) -> bool {
    let Some(rev) = s.strip_prefix("core@") else {
        return false;
    };
    is_abnf_positive(rev)
}

fn is_abnf_version_tuple(s: &str, min_parts: usize, max_parts: usize) -> bool {
    let mut count = 0usize;
    for part in s.split('.') {
        count += 1;
        if count > max_parts || !is_abnf_uint(part) {
            return false;
        }
    }
    count >= min_parts
}

pub(crate) fn is_abnf_edition_id(s: &str) -> bool {
    let Some(rest) = s.strip_prefix('u') else {
        return false;
    };
    let Some((unicode_ver, rest)) = rest.split_once("-e") else {
        return false;
    };
    let Some((emoji_ver, rest)) = rest.split_once("-cldr") else {
        return false;
    };
    let Some((cldr_ver, rev)) = rest.split_once("-r") else {
        return false;
    };
    is_abnf_version_tuple(unicode_ver, 3, 3)
        && is_abnf_version_tuple(emoji_ver, 2, 2)
        && is_abnf_version_tuple(cldr_ver, 1, 3)
        && is_abnf_positive(rev)
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

// ============================================================================
// Schema-1 PolicySpec & Resolution
// ============================================================================

#[derive(Clone, Debug, Eq, PartialEq)]
enum SpecRepertoire {
    Unrestricted,
    Packs(Vec<String>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SpecRule {
    id: String,
    action: RuleAction,
}

/// Validated, pre-resolution schema-1 policy document (compact request or expanded document).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PolicySpec {
    edition: String,
    edition_digest: Option<String>,
    field: Option<String>,
    ingress: IngressConfig,
    repertoire: SpecRepertoire,
    rules: Option<Vec<SpecRule>>,
    limits: Limits,
}

impl PolicySpec {
    /// Parse and validate a schema-1 JSON policy document using default [`ParseLimits`].
    pub fn parse(bytes: &[u8]) -> Result<Self, PolicyDocumentError> {
        Self::parse_with_limits(bytes, ParseLimits::default())
    }

    /// Parse and validate a schema-1 UTF-8 JSON policy document using default [`ParseLimits`].
    pub fn parse_str(json: &str) -> Result<Self, PolicyDocumentError> {
        Self::parse(json.as_bytes())
    }

    /// Parse and validate a schema-1 JSON policy document enforcing `limits` before normalization.
    pub fn parse_with_limits(
        bytes: &[u8],
        limits: ParseLimits,
    ) -> Result<Self, PolicyDocumentError> {
        let root = JcsValue::parse_with_limits(bytes, limits)?;
        Self::from_jcs_value(&root)
    }

    /// Whether this document was parsed from the compact request form (no `rules` member).
    pub const fn is_compact(&self) -> bool {
        self.rules.is_none()
    }

    pub fn edition(&self) -> &str {
        &self.edition
    }

    pub fn edition_digest(&self) -> Option<&str> {
        self.edition_digest.as_deref()
    }

    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    pub const fn ingress(&self) -> IngressConfig {
        self.ingress
    }

    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    fn from_jcs_value(value: &JcsValue) -> Result<Self, PolicyDocumentError> {
        let Some(root) = value.as_object() else {
            return Err(PolicyDocumentError::WrongType);
        };

        for (key, _) in root.entries() {
            match key.as_str() {
                "schema" | "semantics" | "edition" | "edition_digest" | "field" | "ingress"
                | "repertoire" | "rules" | "limits" | "patterns" => {}
                _ => return Err(PolicyDocumentError::UnknownMember),
            }
        }

        let is_expanded = root.get("rules").is_some();

        match root.get("schema") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::Integer(n)) if n.value() == 1 => {}
            Some(JcsValue::Integer(_)) => return Err(PolicyDocumentError::UnsupportedSchema),
            Some(_) => return Err(PolicyDocumentError::WrongType),
        }

        match root.get("semantics") {
            None => {
                if is_expanded {
                    return Err(PolicyDocumentError::MissingMember);
                }
            }
            Some(JcsValue::String(s)) => {
                if !is_abnf_semantics_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                if s != "core@1" {
                    return Err(PolicyDocumentError::UnsupportedSemantics);
                }
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        }

        let edition = match root.get("edition") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::String(s)) => {
                if !is_abnf_edition_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                try_clone_str(s)?
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let edition_digest = match root.get("edition_digest") {
            None => {
                if is_expanded {
                    return Err(PolicyDocumentError::MissingMember);
                }
                None
            }
            Some(JcsValue::String(s)) => {
                if !is_sha256_hex(s) {
                    return Err(PolicyDocumentError::InvalidDigest);
                }
                Some(try_clone_str(s)?)
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let field = match root.get("field") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::Null) => {
                if is_expanded {
                    None
                } else {
                    return Err(PolicyDocumentError::WrongType);
                }
            }
            Some(JcsValue::String(s)) => {
                if !is_abnf_definition_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                Some(try_clone_str(s)?)
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let ingress = match root.get("ingress") {
            None => {
                if is_expanded {
                    return Err(PolicyDocumentError::MissingMember);
                }
                IngressConfig::strict_text()
            }
            Some(val) => parse_ingress(val, is_expanded)?,
        };

        let repertoire = match root.get("repertoire") {
            None => return Err(PolicyDocumentError::MissingRepertoire),
            Some(val) => parse_repertoire(val)?,
        };

        let rules = match root.get("rules") {
            None => None,
            Some(val) => Some(parse_rules(val)?),
        };

        let limits = match root.get("limits") {
            None => Limits::empty(),
            Some(val) => parse_limits(val)?,
        };

        if let Some(patterns_val) = root.get("patterns") {
            let Some(items) = patterns_val.as_array() else {
                return Err(PolicyDocumentError::WrongType);
            };
            if !items.is_empty() {
                return Err(PolicyDocumentError::UnsupportedExtension);
            }
        }

        Ok(Self {
            edition,
            edition_digest,
            field,
            ingress,
            repertoire,
            rules,
            limits,
        })
    }

    /// Resolve this validated policy document against the installed edition and catalogue.
    pub fn resolve(&self) -> Result<ResolvedPolicy, PolicyDocumentError> {
        let edition = match Edition::from_id(&self.edition) {
            Some(edition) => edition,
            None => {
                if let Some((id, feature)) = editions::disabled_feature(&self.edition) {
                    return Err(PolicyDocumentError::FeatureDisabled { feature, id });
                }
                return Err(PolicyDocumentError::UnsupportedEdition);
            }
        };

        if let Some(supplied) = &self.edition_digest
            && supplied != edition.digest()
        {
            return Err(PolicyDocumentError::EditionDigestMismatch);
        }

        let field = match &self.field {
            Some(id) => Some(FieldId::from_id(id).ok_or(PolicyDocumentError::UnknownId)?),
            None => None,
        };

        let repertoire = match &self.repertoire {
            SpecRepertoire::Unrestricted => Repertoire::unrestricted(),
            SpecRepertoire::Packs(pack_ids) => {
                let mut resolved = try_vec_with_capacity(pack_ids.len())?;
                for id in pack_ids {
                    let pack_id = PackId::from_id(id).ok_or(PolicyDocumentError::UnknownId)?;
                    if let Err(BuildError::FeatureDisabled { feature, id }) =
                        check_pack_feature(pack_id)
                    {
                        return Err(PolicyDocumentError::FeatureDisabled { feature, id });
                    }
                    resolved.push(pack_id);
                }
                let pack_set = PackSet::new(resolved).map_err(|err| match err {
                    BuildError::EmptyPacks => PolicyDocumentError::EmptyPacks,
                    _ => PolicyDocumentError::InvalidValue,
                })?;
                Repertoire::packs(pack_set)
            }
        };

        match &self.rules {
            None => {
                let field_id = field.ok_or(PolicyDocumentError::MissingMember)?;
                ResolvedPolicy::field(edition, field_id, repertoire, self.limits, self.ingress)
                    .map_err(|err| match err {
                        BuildError::ConflictingLimits(_) => PolicyDocumentError::ConflictingLimits,
                        BuildError::LimitOutOfRange(_) => PolicyDocumentError::IntegerOutOfRange,
                        BuildError::IncompatiblePolicy => PolicyDocumentError::IncompatiblePolicy,
                        BuildError::AllocationFailed => PolicyDocumentError::AllocationFailed,
                        BuildError::FeatureDisabled { feature, id } => {
                            PolicyDocumentError::FeatureDisabled { feature, id }
                        }
                        _ => PolicyDocumentError::InvalidValue,
                    })
            }
            Some(rule_specs) => {
                self.limits.validate().map_err(|err| match err {
                    BuildError::LimitOutOfRange(_) => PolicyDocumentError::IntegerOutOfRange,
                    _ => PolicyDocumentError::ConflictingLimits,
                })?;

                let mut resolved_rules = try_vec_with_capacity(rule_specs.len())?;
                for entry in rule_specs {
                    let rule_id =
                        RuleId::from_id(&entry.id).ok_or(PolicyDocumentError::UnknownId)?;
                    if entry.action == RuleAction::Repair && !rule_id.descriptor().is_repairable() {
                        return Err(PolicyDocumentError::NoRepair);
                    }
                    if let Err(BuildError::FeatureDisabled { feature, id }) =
                        check_rule_feature(rule_id)
                    {
                        return Err(PolicyDocumentError::FeatureDisabled { feature, id });
                    }
                    resolved_rules.push(RuleEntry::new(rule_id, entry.action));
                }
                resolved_rules.sort_unstable_by_key(|a| a.id);

                if let Some(field_id) = field {
                    if resolved_rules.as_slice() != ResolvedPolicy::field_definition_rules(field_id)
                    {
                        return Err(PolicyDocumentError::FieldRuleMismatch);
                    }
                    if !field_accepts_parameters(field_id, &repertoire, &self.limits, &self.ingress)
                    {
                        return Err(PolicyDocumentError::IncompatiblePolicy);
                    }
                }

                Ok(ResolvedPolicy::from_parts(
                    edition,
                    field,
                    self.ingress,
                    repertoire,
                    resolved_rules,
                    self.limits,
                ))
            }
        }
    }
}

fn parse_ingress(value: &JcsValue, expanded: bool) -> Result<IngressConfig, PolicyDocumentError> {
    let Some(obj) = value.as_object() else {
        return Err(PolicyDocumentError::WrongType);
    };
    for (key, _) in obj.entries() {
        match key.as_str() {
            "mode" | "bom" => {}
            _ => return Err(PolicyDocumentError::UnknownMember),
        }
    }

    let mode = match obj.get("mode") {
        None => {
            if expanded {
                return Err(PolicyDocumentError::MissingMember);
            }
            IngressMode::Strict
        }
        Some(JcsValue::String(s)) => s
            .parse::<IngressMode>()
            .map_err(|_| PolicyDocumentError::InvalidValue)?,
        Some(_) => return Err(PolicyDocumentError::WrongType),
    };

    let bom = match obj.get("bom") {
        None => {
            if expanded {
                return Err(PolicyDocumentError::MissingMember);
            }
            BomMode::Text
        }
        Some(JcsValue::String(s)) => s
            .parse::<BomMode>()
            .map_err(|_| PolicyDocumentError::InvalidValue)?,
        Some(_) => return Err(PolicyDocumentError::WrongType),
    };

    Ok(IngressConfig::new(mode, bom))
}

fn parse_empty_extension_array(obj: &JcsObject, field: &str) -> Result<(), PolicyDocumentError> {
    if let Some(val) = obj.get(field) {
        let Some(items) = val.as_array() else {
            return Err(PolicyDocumentError::WrongType);
        };
        if !items.is_empty() {
            return Err(PolicyDocumentError::UnsupportedExtension);
        }
    }
    Ok(())
}

fn parse_repertoire(value: &JcsValue) -> Result<SpecRepertoire, PolicyDocumentError> {
    let Some(obj) = value.as_object() else {
        return Err(PolicyDocumentError::WrongType);
    };
    for (key, _) in obj.entries() {
        match key.as_str() {
            "mode" | "packs" | "additions" | "exclusions" => {}
            _ => return Err(PolicyDocumentError::UnknownMember),
        }
    }

    let mode = match obj.get("mode") {
        None => return Err(PolicyDocumentError::MissingMember),
        Some(JcsValue::String(s)) => match s.as_str() {
            "packs" => true,
            "unrestricted" => false,
            _ => return Err(PolicyDocumentError::InvalidValue),
        },
        Some(_) => return Err(PolicyDocumentError::WrongType),
    };

    parse_empty_extension_array(obj, "additions")?;
    parse_empty_extension_array(obj, "exclusions")?;

    if !mode {
        if obj.get("packs").is_some() {
            return Err(PolicyDocumentError::ConflictingRepertoire);
        }
        return Ok(SpecRepertoire::Unrestricted);
    }

    let Some(packs_val) = obj.get("packs") else {
        return Err(PolicyDocumentError::MissingMember);
    };
    let Some(items) = packs_val.as_array() else {
        return Err(PolicyDocumentError::WrongType);
    };
    if items.is_empty() {
        return Err(PolicyDocumentError::EmptyPacks);
    }

    let mut packs = try_vec_with_capacity(items.len())?;
    for item in items {
        let Some(s) = item.as_str() else {
            return Err(PolicyDocumentError::WrongType);
        };
        if !is_abnf_definition_id(s) {
            return Err(PolicyDocumentError::InvalidId);
        }
        packs.push(try_clone_str(s)?);
    }
    packs.sort_unstable();
    packs.dedup();
    Ok(SpecRepertoire::Packs(packs))
}

fn parse_rules(value: &JcsValue) -> Result<Vec<SpecRule>, PolicyDocumentError> {
    let Some(items) = value.as_array() else {
        return Err(PolicyDocumentError::WrongType);
    };
    let mut rules: Vec<SpecRule> = try_vec_with_capacity(items.len())?;

    for item in items {
        let Some(obj) = item.as_object() else {
            return Err(PolicyDocumentError::WrongType);
        };
        for (key, _) in obj.entries() {
            match key.as_str() {
                "id" | "action" | "stages" | "exceptions" => {}
                _ => return Err(PolicyDocumentError::UnknownMember),
            }
        }

        let id = match obj.get("id") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::String(s)) => {
                if !is_abnf_definition_id(s) {
                    return Err(PolicyDocumentError::InvalidId);
                }
                try_clone_str(s)?
            }
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let action = match obj.get("action") {
            None => return Err(PolicyDocumentError::MissingMember),
            Some(JcsValue::String(s)) => s
                .parse::<RuleAction>()
                .map_err(|_| PolicyDocumentError::InvalidValue)?,
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };

        let Some(stages_val) = obj.get("stages") else {
            return Err(PolicyDocumentError::MissingMember);
        };
        let Some(stage_items) = stages_val.as_array() else {
            return Err(PolicyDocumentError::WrongType);
        };
        let mut stage_set = [false; 4];
        for stage_item in stage_items {
            let Some(stage_str) = stage_item.as_str() else {
                return Err(PolicyDocumentError::WrongType);
            };
            let stage = stage_str
                .parse::<Stage>()
                .map_err(|_| PolicyDocumentError::InvalidStages)?;
            let slot = match stage {
                Stage::CandidateRejection => 0,
                Stage::OutputRejection => 1,
                Stage::RepairInput => 2,
                Stage::OutputPostcondition => 3,
            };
            if let Some(flag) = stage_set.get_mut(slot) {
                *flag = true;
            }
        }
        let expected_stage_set = match action {
            RuleAction::Reject => [true, true, false, false],
            RuleAction::Repair => [false, false, true, true],
        };
        if stage_set != expected_stage_set {
            return Err(PolicyDocumentError::InvalidStages);
        }

        parse_empty_extension_array(obj, "exceptions")?;

        if rules.iter().any(|existing| existing.id == id) {
            return Err(PolicyDocumentError::DuplicateRule);
        }
        rules.push(SpecRule { id, action });
    }

    rules.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(rules)
}

fn parse_limits(value: &JcsValue) -> Result<Limits, PolicyDocumentError> {
    let Some(obj) = value.as_object() else {
        return Err(PolicyDocumentError::WrongType);
    };
    let mut limits = Limits::empty();
    for (unit_key, unit_val) in obj.entries() {
        let unit = unit_key
            .parse::<Unit>()
            .map_err(|_| PolicyDocumentError::UnknownMember)?;
        let Some(unit_obj) = unit_val.as_object() else {
            return Err(PolicyDocumentError::WrongType);
        };
        for (bound_key, _) in unit_obj.entries() {
            match bound_key.as_str() {
                "min" | "max" => {}
                _ => return Err(PolicyDocumentError::UnknownMember),
            }
        }
        let min = match unit_obj.get("min") {
            None => None,
            Some(JcsValue::Integer(n)) => Some(n.value()),
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };
        let max = match unit_obj.get("max") {
            None => None,
            Some(JcsValue::Integer(n)) => Some(n.value()),
            Some(_) => return Err(PolicyDocumentError::WrongType),
        };
        let bounds = LimitBounds { min, max };
        bounds.validate(unit).map_err(|err| match err {
            BuildError::LimitOutOfRange(_) => PolicyDocumentError::IntegerOutOfRange,
            _ => PolicyDocumentError::ConflictingLimits,
        })?;
        *limits.get_mut(unit) = bounds;
    }
    Ok(limits)
}

pub(crate) fn write_resolved_policy_canonical(
    policy: &ResolvedPolicy,
    out: &mut impl fmt::Write,
) -> fmt::Result {
    out.write_str("{\"edition\":")?;
    write_jcs_string(policy.edition().id(), out)?;
    out.write_str(",\"edition_digest\":")?;
    write_jcs_string(policy.edition().digest(), out)?;
    out.write_str(",\"field\":")?;
    match policy.field_id() {
        Some(field) => write_jcs_string(field.as_str(), out)?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"ingress\":{\"bom\":")?;
    write_jcs_string(policy.ingress().bom.as_str(), out)?;
    out.write_str(",\"mode\":")?;
    write_jcs_string(policy.ingress().mode.as_str(), out)?;
    out.write_char('}')?;

    let limits = policy.limits();
    if !limits.is_empty() {
        out.write_str(",\"limits\":{")?;
        let mut first_unit = true;
        for unit in [
            Unit::Bytes,
            Unit::Graphemes,
            Unit::Scalars,
            Unit::Utf16Units,
        ] {
            let bounds = limits.get(unit);
            if bounds.is_empty() {
                continue;
            }
            if !first_unit {
                out.write_char(',')?;
            }
            first_unit = false;
            write_jcs_string(unit.id(), out)?;
            out.write_str(":{")?;
            let mut first_bound = true;
            if let Some(max) = bounds.max {
                write!(out, "\"max\":{max}")?;
                first_bound = false;
            }
            if let Some(min) = bounds.min {
                if !first_bound {
                    out.write_char(',')?;
                }
                write!(out, "\"min\":{min}")?;
            }
            out.write_char('}')?;
        }
        out.write_char('}')?;
    }

    out.write_str(",\"repertoire\":{\"mode\":")?;
    match policy.repertoire().pack_set() {
        None => out.write_str("\"unrestricted\"}")?,
        Some(packs) => {
            out.write_str("\"packs\",\"packs\":[")?;
            for (i, pack) in packs.iter().enumerate() {
                if i > 0 {
                    out.write_char(',')?;
                }
                write_jcs_string(pack.as_str(), out)?;
            }
            out.write_str("]}")?;
        }
    }

    out.write_str(",\"rules\":[")?;
    let policy_rules = policy.rules();
    if policy_rules.is_sorted_by_key(|a| a.id) {
        write_canonical_rule_entries(policy_rules, out)?;
    } else {
        let mut rules: Vec<RuleEntry> = Vec::new();
        rules
            .try_reserve_exact(policy_rules.len())
            .map_err(|_| fmt::Error)?;
        rules.extend_from_slice(policy_rules);
        rules.sort_unstable_by_key(|a| a.id);
        write_canonical_rule_entries(&rules, out)?;
    }
    out.write_str("],\"schema\":1,\"semantics\":\"core@1\"}")
}

fn write_canonical_rule_entries(rules: &[RuleEntry], out: &mut impl fmt::Write) -> fmt::Result {
    for (i, entry) in rules.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"action\":")?;
        write_jcs_string(entry.action.as_str(), out)?;
        out.write_str(",\"id\":")?;
        write_jcs_string(entry.id.as_str(), out)?;
        out.write_str(",\"stages\":[")?;
        for (j, stage) in entry.stages.iter().enumerate() {
            if j > 0 {
                out.write_char(',')?;
            }
            write_jcs_string(stage.as_str(), out)?;
        }
        out.write_str("]}")?;
    }
    Ok(())
}
