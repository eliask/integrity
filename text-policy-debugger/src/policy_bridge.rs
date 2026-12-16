#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use crate::json::JcsValue;
use text_policy::{
    BomMode, BuildError, Edition, FieldId, IngressConfig, IngressMode, LimitBounds, Limits,
    MAX_POLICY_INT, PackId, PackSet, ParseLimits, PolicyBuilder, PolicyDocumentError,
    PolicyStringErrorKind, Profile, Repertoire, ResolvedPolicy, RuleAction, RuleEntry, RuleId,
    Unit,
};

use crate::codec::{FallibleString, write_str};

pub(crate) const MAX_POLICY_DOCUMENT_BYTES: usize = 65_536;

#[derive(Clone)]
pub(crate) struct CompiledPolicy {
    pub(crate) profile: Profile,
    pub(crate) canonical_document: String,
    pub(crate) digest_hex: String,
    pub(crate) field: Option<String>,
    pub(crate) edition_id: String,
    pub(crate) edition_digest: String,
    /// The pinned `tp1:` string, formatted from the resolved policy.
    pub(crate) policy_string: String,
}

#[derive(Clone, Debug)]
pub(crate) struct PolicyLocation {
    pub(crate) unit: &'static str,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) enum PolicyCompileOutcome {
    Compiled(Box<CompiledPolicy>),
    Invalid {
        code: &'static str,
        message: String,
        location: Option<PolicyLocation>,
    },
}

fn parse_limits_from_json(val: &JcsValue) -> Result<ParseLimits, (&'static str, String)> {
    let mut limits = ParseLimits::default();
    if matches!(val, JcsValue::Null) {
        return Ok(limits);
    }
    let Some(obj) = val.as_object() else {
        return Err((
            "invalid-parse-limits",
            "parse_limits must be an object or null".to_owned(),
        ));
    };
    for (k, v) in obj.entries() {
        let Some(n) = v.as_u64() else {
            return Err((
                "invalid-parse-limits",
                format!("parse_limits.{k} must be a non-negative integer"),
            ));
        };
        let Ok(n_usize) = usize::try_from(n) else {
            return Err((
                "invalid-parse-limits",
                format!("parse_limits.{k} exceeds host address space"),
            ));
        };
        match k.as_str() {
            "max_input_bytes" => {
                if n_usize == 0 || n_usize > MAX_POLICY_DOCUMENT_BYTES {
                    return Err((
                        "invalid-parse-limits",
                        format!(
                            "parse_limits.max_input_bytes must be in 1..={MAX_POLICY_DOCUMENT_BYTES}"
                        ),
                    ));
                }
                limits.max_input_bytes = n_usize;
            }
            "max_depth" => {
                if n_usize == 0 || n_usize > 32 {
                    return Err((
                        "invalid-parse-limits",
                        "parse_limits.max_depth must be in 1..=32".to_owned(),
                    ));
                }
                limits.max_depth = n_usize;
            }
            "max_json_members" => {
                if n_usize == 0 || n_usize > 4_096 {
                    return Err((
                        "invalid-parse-limits",
                        "parse_limits.max_json_members must be in 1..=4096".to_owned(),
                    ));
                }
                limits.max_json_members = n_usize;
            }
            "max_array_elements" => {
                if n_usize == 0 || n_usize > 4_096 {
                    return Err((
                        "invalid-parse-limits",
                        "parse_limits.max_array_elements must be in 1..=4096".to_owned(),
                    ));
                }
                limits.max_array_elements = n_usize;
            }
            other => {
                return Err((
                    "invalid-parse-limits",
                    format!("unknown parse_limits field: {other}"),
                ));
            }
        }
    }
    Ok(limits)
}

fn map_policy_doc_error_code(err: PolicyDocumentError) -> &'static str {
    match err {
        PolicyDocumentError::ConstructionLimitExceeded => "construction-limit-exceeded",
        PolicyDocumentError::InvalidJson => "invalid-json",
        PolicyDocumentError::InvalidString => "invalid-string",
        PolicyDocumentError::DuplicateKey => "duplicate-key",
        PolicyDocumentError::InvalidInteger => "invalid-integer",
        PolicyDocumentError::IntegerOutOfRange => "integer-out-of-range",
        PolicyDocumentError::WrongType => "wrong-type",
        PolicyDocumentError::UnknownMember => "unknown-member",
        PolicyDocumentError::MissingMember => "missing-member",
        PolicyDocumentError::UnsupportedSchema => "unsupported-schema",
        PolicyDocumentError::UnsupportedSemantics => "unsupported-semantics",
        PolicyDocumentError::InvalidId => "invalid-id",
        PolicyDocumentError::InvalidDigest => "invalid-digest",
        PolicyDocumentError::UnsupportedEdition => "unsupported-edition",
        PolicyDocumentError::EditionDigestMismatch => "edition-digest-mismatch",
        PolicyDocumentError::UnknownId => "unknown-id",
        PolicyDocumentError::MissingRepertoire => "missing-repertoire",
        PolicyDocumentError::EmptyPacks => "empty-pack-union",
        PolicyDocumentError::ConflictingRepertoire => "conflicting-repertoire",
        PolicyDocumentError::IncompatiblePolicy => "incompatible-policy",
        PolicyDocumentError::ConflictingLimits => "conflicting-limits",
        PolicyDocumentError::DuplicateRule => "duplicate-rule",
        PolicyDocumentError::NoRepair => "no-repair",
        PolicyDocumentError::InvalidValue => "invalid-value",
        PolicyDocumentError::InvalidStages => "invalid-stages",
        PolicyDocumentError::UnsupportedExtension => "unsupported-extension",
        PolicyDocumentError::FieldRuleMismatch => "field-rule-mismatch",
        PolicyDocumentError::AllocationFailed => "allocation-failed",
        PolicyDocumentError::FeatureDisabled { .. } => "feature-disabled",
        _ => "invalid-policy",
    }
}

fn map_policy_string_error_code(kind: PolicyStringErrorKind) -> &'static str {
    match kind {
        PolicyStringErrorKind::InvalidSyntax { .. } => "invalid-syntax",
        PolicyStringErrorKind::UnsupportedVersion => "unsupported-version",
        PolicyStringErrorKind::UnsupportedEdition => "unsupported-edition",
        PolicyStringErrorKind::UnknownId => "unknown-id",
        PolicyStringErrorKind::Duplicate => "duplicate",
        PolicyStringErrorKind::RedundantSetting => "redundant-setting",
        PolicyStringErrorKind::FieldRuleMismatch => "field-rule-mismatch",
        PolicyStringErrorKind::Noncanonical => "noncanonical",
        PolicyStringErrorKind::ChecksumMismatch => "checksum-mismatch",
        PolicyStringErrorKind::UnexpectedChecksum => "unexpected-checksum",
        PolicyStringErrorKind::NoRepair => "no-repair",
        PolicyStringErrorKind::ConflictingLimits => "conflicting-limits",
        PolicyStringErrorKind::IntegerOutOfRange => "integer-out-of-range",
        PolicyStringErrorKind::IncompatiblePolicy => "incompatible-policy",
        PolicyStringErrorKind::FeatureDisabled { .. } => "feature-disabled",
        PolicyStringErrorKind::AllocationFailed => "allocation-failed",
        _ => "invalid-policy",
    }
}

fn compile_from_profile(profile: Profile) -> Result<CompiledPolicy, PolicyDocumentError> {
    let canonical_document = profile
        .resolved_policy()
        .try_to_canonical_json()
        .map_err(|_| PolicyDocumentError::AllocationFailed)?;
    let policy_string = profile.resolved_policy().to_policy_string()?;
    let digest_hex = profile.resolved_policy().policy_digest_hex();
    let field = profile.field_id().map(|f| f.as_str().to_owned());
    let ed = profile.resolved_policy().edition();
    Ok(CompiledPolicy {
        profile,
        canonical_document,
        digest_hex,
        field,
        edition_id: ed.id().to_owned(),
        edition_digest: ed.digest().to_owned(),
        policy_string,
    })
}

fn compiled_or_invalid(
    result: Result<CompiledPolicy, PolicyDocumentError>,
    doc_len: usize,
) -> PolicyCompileOutcome {
    match result {
        Ok(compiled) => PolicyCompileOutcome::Compiled(Box::new(compiled)),
        Err(err) => invalid_doc(map_policy_doc_error_code(err), err.to_string(), doc_len),
    }
}

fn invalid_doc(
    code: &'static str,
    message: impl Into<String>,
    doc_len: usize,
) -> PolicyCompileOutcome {
    PolicyCompileOutcome::Invalid {
        code,
        message: message.into(),
        location: Some(PolicyLocation {
            unit: "utf8-byte",
            start: 0,
            end: doc_len,
        }),
    }
}

fn compile_debugger_draft(root: &JcsValue, doc_len: usize) -> PolicyCompileOutcome {
    let Some(obj) = root.as_object() else {
        return invalid_doc("wrong-type", "policy draft root must be an object", doc_len);
    };

    for (key, _) in obj.entries() {
        match key.as_str() {
            "schema" | "field" | "repertoire" | "rules" | "limits" | "ingress" | "edition"
            | "edition_digest" | "derived_from" => {}
            other => {
                return invalid_doc(
                    "unknown-member",
                    format!("unknown policy draft member: {other}"),
                    doc_len,
                );
            }
        }
    }

    // A draft without an edition takes the newest edition this build installs; a named edition
    // the build lacks is refused, never replaced.
    let edition = match obj.get("edition") {
        None => match Edition::newest() {
            Some(ed) => ed,
            None => {
                return invalid_doc(
                    "feature-disabled",
                    "no compiled Unicode edition available in this build",
                    doc_len,
                );
            }
        },
        Some(JcsValue::String(id)) => match Edition::from_id(id) {
            Some(ed) => ed,
            None => {
                return invalid_doc(
                    "unsupported-edition",
                    format!("unsupported edition: {id}"),
                    doc_len,
                );
            }
        },
        Some(_) => {
            return invalid_doc("wrong-type", "edition must be a string", doc_len);
        }
    };

    if let Some(dig_val) = obj.get("edition_digest") {
        let Some(dig) = dig_val.as_str() else {
            return invalid_doc("wrong-type", "edition_digest must be a string", doc_len);
        };
        if dig != edition.digest() {
            return invalid_doc(
                "edition-digest-mismatch",
                "edition_digest does not match installed edition",
                doc_len,
            );
        }
    }

    let field: Option<FieldId> = match obj.get("field") {
        None => {
            return invalid_doc(
                "missing-member",
                "field member is required (null or FieldId)",
                doc_len,
            );
        }
        Some(JcsValue::Null) => None,
        Some(JcsValue::String(s)) => match FieldId::from_id(s) {
            Some(f) => Some(f),
            None => {
                return invalid_doc("unknown-id", format!("unknown field id: {s}"), doc_len);
            }
        },
        Some(_) => {
            return invalid_doc("wrong-type", "field must be null or a string", doc_len);
        }
    };

    let ingress = match obj.get("ingress") {
        None => IngressConfig::default(),
        Some(val) => {
            let Some(ing_obj) = val.as_object() else {
                return invalid_doc("wrong-type", "ingress must be an object", doc_len);
            };
            for (k, _) in ing_obj.entries() {
                if !matches!(k.as_str(), "mode" | "bom") {
                    return invalid_doc(
                        "unknown-member",
                        format!("unknown ingress member: {k}"),
                        doc_len,
                    );
                }
            }
            let mode = match ing_obj.get("mode") {
                None => IngressMode::Strict,
                Some(JcsValue::String(s)) => match s.parse::<IngressMode>() {
                    Ok(m) => m,
                    Err(_) => {
                        return invalid_doc(
                            "invalid-value",
                            format!("invalid ingress mode: {s}"),
                            doc_len,
                        );
                    }
                },
                Some(_) => {
                    return invalid_doc("wrong-type", "ingress.mode must be a string", doc_len);
                }
            };
            let bom = match ing_obj.get("bom") {
                None => BomMode::Text,
                Some(JcsValue::String(s)) => match s.parse::<BomMode>() {
                    Ok(b) => b,
                    Err(_) => {
                        return invalid_doc(
                            "invalid-value",
                            format!("invalid bom mode: {s}"),
                            doc_len,
                        );
                    }
                },
                Some(_) => {
                    return invalid_doc("wrong-type", "ingress.bom must be a string", doc_len);
                }
            };
            IngressConfig::new(mode, bom)
        }
    };

    let Some(rep_val) = obj.get("repertoire") else {
        return invalid_doc("missing-repertoire", "repertoire is required", doc_len);
    };
    let Some(rep_obj) = rep_val.as_object() else {
        return invalid_doc("wrong-type", "repertoire must be an object", doc_len);
    };
    for (k, _) in rep_obj.entries() {
        if !matches!(k.as_str(), "mode" | "packs") {
            return invalid_doc(
                "unknown-member",
                format!("unknown repertoire member: {k}"),
                doc_len,
            );
        }
    }
    let repertoire = match rep_obj.get("mode").and_then(JcsValue::as_str) {
        Some("unrestricted") => {
            if let Some(packs_val) = rep_obj.get("packs") {
                let Some(arr) = packs_val.as_array() else {
                    return invalid_doc("wrong-type", "repertoire.packs must be an array", doc_len);
                };
                if !arr.is_empty() {
                    return invalid_doc(
                        "conflicting-repertoire",
                        "unrestricted repertoire cannot also specify non-empty packs",
                        doc_len,
                    );
                }
            }
            Repertoire::unrestricted()
        }
        Some("pack-union" | "packs") => {
            let Some(packs_val) = rep_obj.get("packs") else {
                return invalid_doc(
                    "missing-member",
                    "pack-union repertoire requires non-empty packs array",
                    doc_len,
                );
            };
            let Some(items) = packs_val.as_array() else {
                return invalid_doc("wrong-type", "repertoire.packs must be an array", doc_len);
            };
            if items.is_empty() {
                return invalid_doc(
                    "empty-pack-union",
                    "empty pack union is invalid and never promotes to unrestricted",
                    doc_len,
                );
            }
            let mut pack_ids = Vec::new();
            if pack_ids.try_reserve_exact(items.len()).is_err() {
                return invalid_doc("allocation-failed", "memory allocation failed", doc_len);
            }
            for item in items {
                let Some(id_str) = item.as_str() else {
                    return invalid_doc(
                        "wrong-type",
                        "repertoire.packs[] must be strings",
                        doc_len,
                    );
                };
                let Some(pack_id) = PackId::from_id(id_str) else {
                    return invalid_doc(
                        "unknown-id",
                        format!("unknown pack id: {id_str}"),
                        doc_len,
                    );
                };
                pack_ids.push(pack_id);
            }
            match PackSet::new(pack_ids) {
                Ok(set) => Repertoire::packs(set),
                Err(err) => {
                    return invalid_doc("empty-pack-union", err.to_string(), doc_len);
                }
            }
        }
        Some(other) => {
            return invalid_doc(
                "invalid-value",
                format!("unsupported repertoire mode: {other}"),
                doc_len,
            );
        }
        None => {
            return invalid_doc("missing-member", "repertoire.mode is required", doc_len);
        }
    };

    let mut limits = Limits::empty();
    if let Some(lim_val) = obj.get("limits") {
        let Some(lim_obj) = lim_val.as_object() else {
            return invalid_doc("wrong-type", "limits must be an object", doc_len);
        };
        for (k, v) in lim_obj.entries() {
            if matches!(v, JcsValue::Null) {
                continue;
            }
            let Some(bound) = v.as_u64() else {
                return invalid_doc(
                    "invalid-integer",
                    format!("limits.{k} must be a non-negative integer"),
                    doc_len,
                );
            };
            if bound > MAX_POLICY_INT {
                return invalid_doc(
                    "integer-out-of-range",
                    format!("limits.{k} exceeds {MAX_POLICY_INT}"),
                    doc_len,
                );
            }
            let (unit, is_min) = match k.as_str() {
                "min_bytes" => (Unit::Bytes, true),
                "max_bytes" => (Unit::Bytes, false),
                "min_scalars" => (Unit::Scalars, true),
                "max_scalars" => (Unit::Scalars, false),
                "min_utf16" => (Unit::Utf16Units, true),
                "max_utf16" => (Unit::Utf16Units, false),
                "min_graphemes" => (Unit::Graphemes, true),
                "max_graphemes" => (Unit::Graphemes, false),
                other => {
                    return invalid_doc(
                        "unknown-member",
                        format!("unknown limit key: {other}"),
                        doc_len,
                    );
                }
            };
            let slot = limits.get_mut(unit);
            if is_min {
                slot.min = Some(bound);
            } else {
                slot.max = Some(bound);
            }
        }
        for unit in [
            Unit::Bytes,
            Unit::Scalars,
            Unit::Utf16Units,
            Unit::Graphemes,
        ] {
            let b: LimitBounds = limits.get(unit);
            if !b.is_valid() {
                return invalid_doc(
                    "conflicting-limits",
                    format!("minimum {} limit exceeds maximum", unit.id()),
                    doc_len,
                );
            }
        }
    }

    let mut rules_entries: Option<Vec<RuleEntry>> = None;
    if let Some(rules_val) = obj.get("rules") {
        let Some(rules_obj) = rules_val.as_object() else {
            return invalid_doc("wrong-type", "rules must be an object", doc_len);
        };
        let mut list = Vec::new();
        if list.try_reserve_exact(rules_obj.len()).is_err() {
            return invalid_doc("allocation-failed", "memory allocation failed", doc_len);
        }
        for (rule_str, cfg_val) in rules_obj.entries() {
            let Some(rule_id) = RuleId::from_id(rule_str) else {
                return invalid_doc(
                    "unknown-id",
                    format!("unknown rule id: {rule_str}"),
                    doc_len,
                );
            };
            let Some(cfg_obj) = cfg_val.as_object() else {
                return invalid_doc(
                    "wrong-type",
                    format!("rules.{rule_str} must be an object"),
                    doc_len,
                );
            };
            for (k, _) in cfg_obj.entries() {
                if !matches!(k.as_str(), "action" | "parameters") {
                    return invalid_doc(
                        "unknown-member",
                        format!("unknown rule config key rules.{rule_str}.{k}"),
                        doc_len,
                    );
                }
            }
            if let Some(params_val) = cfg_obj.get("parameters") {
                let Some(params_obj) = params_val.as_object() else {
                    return invalid_doc(
                        "wrong-type",
                        format!("rules.{rule_str}.parameters must be an object"),
                        doc_len,
                    );
                };
                if !params_obj.is_empty() {
                    return invalid_doc(
                        "unknown-member",
                        format!("rule {rule_str} accepts no parameters"),
                        doc_len,
                    );
                }
            }
            let Some(action_str) = cfg_obj.get("action").and_then(JcsValue::as_str) else {
                return invalid_doc(
                    "missing-member",
                    format!("rules.{rule_str}.action is required"),
                    doc_len,
                );
            };
            match action_str {
                "off" => {}
                "reject" => list.push(RuleEntry::new(rule_id, RuleAction::Reject)),
                "repair" => {
                    if !rule_id.descriptor().is_repairable() {
                        return invalid_doc(
                            "no-repair",
                            format!("{rule_str} does not support repair"),
                            doc_len,
                        );
                    }
                    list.push(RuleEntry::new(rule_id, RuleAction::Repair));
                }
                other => {
                    return invalid_doc(
                        "invalid-value",
                        format!("unsupported action {other} on rule {rule_str}"),
                        doc_len,
                    );
                }
            }
        }
        list.sort_unstable_by_key(|e| e.id);
        rules_entries = Some(list);
    }

    let resolved_res = match field {
        None => {
            // Custom policy (field: null): NEVER promote to a named FieldId even if rules match.
            let mut builder = PolicyBuilder::new()
                .edition(edition)
                .ingress(ingress)
                .repertoire(repertoire);
            for unit in [
                Unit::Bytes,
                Unit::Scalars,
                Unit::Utf16Units,
                Unit::Graphemes,
            ] {
                let b = limits.get(unit);
                if let Some(min) = b.min {
                    builder = builder.min_limit(unit, min);
                }
                if let Some(max) = b.max {
                    builder = builder.max_limit(unit, max);
                }
            }
            if let Some(entries) = &rules_entries {
                for entry in entries {
                    match entry.action {
                        RuleAction::Reject => builder = builder.reject(entry.id),
                        RuleAction::Repair => builder = builder.repair(entry.id),
                        _ => {}
                    }
                }
            }
            builder.build()
        }
        Some(field_id) => {
            if let Some(entries) = &rules_entries
                && entries.as_slice() != ResolvedPolicy::field_definition_rules(field_id)
            {
                return invalid_doc(
                    "field-rule-mismatch",
                    format!(
                        "rules do not match named field {}; set field: null for a custom policy",
                        field_id.as_str()
                    ),
                    doc_len,
                );
            }
            ResolvedPolicy::field(edition, field_id, repertoire, limits, ingress)
        }
    };

    let resolved = match resolved_res {
        Ok(r) => r,
        Err(err) => {
            let code = match err {
                BuildError::EmptyPacks => "empty-pack-union",
                BuildError::NoRepair(_) => "no-repair",
                BuildError::ConflictingLimits(_) => "conflicting-limits",
                BuildError::LimitOutOfRange(_) => "integer-out-of-range",
                BuildError::FeatureDisabled { .. } => "feature-disabled",
                BuildError::AllocationFailed => "allocation-failed",
                _ => "incompatible-policy",
            };
            return invalid_doc(code, err.to_string(), doc_len);
        }
    };

    match Profile::from_resolved_policy(resolved) {
        Ok(profile) => compiled_or_invalid(compile_from_profile(profile), doc_len),
        Err(err) => invalid_doc("allocation-failed", err.to_string(), doc_len),
    }
}

/// Compile a pinned `tp1:` string or a short policy. The text-policy reader does all the
/// parsing; a refusal reports its byte span in the string.
pub(crate) fn compile_policy_string(policy_string: &str) -> PolicyCompileOutcome {
    let len = policy_string.len();
    match ResolvedPolicy::from_policy_string(policy_string) {
        Ok(resolved) => match Profile::from_resolved_policy(resolved) {
            Ok(profile) => compiled_or_invalid(compile_from_profile(profile), len),
            Err(err) => invalid_doc("allocation-failed", err.to_string(), len),
        },
        Err(err) => {
            let span = err.span();
            PolicyCompileOutcome::Invalid {
                code: map_policy_string_error_code(err.kind()),
                message: err.kind().to_string(),
                location: Some(PolicyLocation {
                    unit: "utf8-byte",
                    start: span.start,
                    end: span.end,
                }),
            }
        }
    }
}

pub(crate) fn compile_policy_document(
    document: &str,
    parse_limits_val: &JcsValue,
) -> PolicyCompileOutcome {
    let parse_limits = match parse_limits_from_json(parse_limits_val) {
        Ok(limits) => limits,
        Err((code, message)) => {
            return PolicyCompileOutcome::Invalid {
                code,
                message,
                location: None,
            };
        }
    };

    if document.len() > parse_limits.max_input_bytes {
        return PolicyCompileOutcome::Invalid {
            code: "construction-limit-exceeded",
            message: format!(
                "policy document ({} bytes) exceeds max_input_bytes ({})",
                document.len(),
                parse_limits.max_input_bytes
            ),
            location: Some(PolicyLocation {
                unit: "utf8-byte",
                start: parse_limits.max_input_bytes,
                end: document.len(),
            }),
        };
    }

    let json_limits = crate::json::ParseLimits::new(
        parse_limits.max_input_bytes,
        parse_limits.max_depth,
        parse_limits.max_json_members,
        parse_limits.max_array_elements,
    );
    if let Ok(parsed) = JcsValue::parse_with_limits(document.as_bytes(), json_limits)
        && let Some(obj) = parsed.as_object()
        && let Some(JcsValue::String(schema_str)) = obj.get("schema")
    {
        if schema_str == "policy-document@1" {
            return compile_debugger_draft(&parsed, document.len());
        }
        return invalid_doc(
            "unsupported-schema",
            format!("unsupported policy schema: {schema_str}"),
            document.len(),
        );
    }

    match Profile::from_policy_doc_with_limits(document.as_bytes(), parse_limits) {
        Ok(profile) => compiled_or_invalid(compile_from_profile(profile), document.len()),
        Err(err) => invalid_doc(
            map_policy_doc_error_code(err),
            err.to_string(),
            document.len(),
        ),
    }
}

pub(crate) fn write_policy_identity_json(
    compiled: &CompiledPolicy,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_str("{\"canonical_document\":")?;
    write_str(out, &compiled.canonical_document)?;
    out.write_str(",\"core\":\"core@1\",\"digest\":")?;
    write_str(out, &compiled.digest_hex)?;
    out.write_str(",\"edition\":{\"digest\":")?;
    write_str(out, &compiled.edition_digest)?;
    out.write_str(",\"id\":")?;
    write_str(out, &compiled.edition_id)?;
    out.write_str("},\"field\":")?;
    match &compiled.field {
        Some(f) => write_str(out, f)?,
        None => out.write_str("null")?,
    }
    out.write_str(",\"schema\":\"policy-document@1\"}")
}

pub(crate) fn write_compile_result_json(
    outcome: &PolicyCompileOutcome,
    out: &mut FallibleString,
) -> fmt::Result {
    match outcome {
        PolicyCompileOutcome::Compiled(compiled) => {
            out.write_str("{\"kind\":\"compiled\",\"policy\":")?;
            write_policy_identity_json(compiled, out)?;
            out.write_str(",\"policy_string\":")?;
            write_str(out, &compiled.policy_string)?;
            out.write_char('}')
        }
        PolicyCompileOutcome::Invalid {
            code,
            message,
            location,
        } => {
            out.write_str("{\"code\":")?;
            write_str(out, code)?;
            out.write_str(",\"kind\":\"invalid\"")?;
            if let Some(loc) = location {
                write!(
                    out,
                    ",\"location\":{{\"end\":{},\"start\":{},\"unit\":",
                    loc.end, loc.start
                )?;
                write_str(out, loc.unit)?;
                out.write_char('}')?;
            }
            out.write_str(",\"message\":")?;
            write_str(out, message)?;
            out.write_char('}')
        }
    }
}
