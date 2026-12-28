#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::{
    Action, BomMode, BuildError, Edition, LimitBounds, PackId, PackSet, Policy, PolicyBuilder,
    PolicyStringErrorKind, PresetId, Repertoire, RuleId, ScalarSet, ScalarSpan, Unit,
    repertoire_warnings,
};

use crate::codec::{FallibleString, write_str};
use crate::json::JcsValue;
use crate::policy_label::{Detail, policy_label};

/// The length units, in ASCII order of their IDs.
const UNITS: [Unit; 4] = [
    Unit::Bytes,
    Unit::Graphemes,
    Unit::Scalars,
    Unit::Utf16Units,
];

#[derive(Clone, Debug)]
pub(crate) struct PolicyLocation {
    pub(crate) unit: &'static str,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

pub(crate) enum PolicyCompileOutcome {
    Compiled(Box<Policy>),
    Invalid {
        code: &'static str,
        message: String,
        location: Option<PolicyLocation>,
    },
}

fn invalid(code: &'static str, message: impl Into<String>) -> PolicyCompileOutcome {
    PolicyCompileOutcome::Invalid {
        code,
        message: message.into(),
        location: None,
    }
}

fn string_error_code(kind: PolicyStringErrorKind) -> &'static str {
    match kind {
        PolicyStringErrorKind::InvalidSyntax { .. } => "invalid-syntax",
        PolicyStringErrorKind::UnsupportedVersion => "unsupported-version",
        PolicyStringErrorKind::UnsupportedEdition => "unsupported-edition",
        PolicyStringErrorKind::UnknownId => "unknown-id",
        PolicyStringErrorKind::Duplicate => "duplicate",
        PolicyStringErrorKind::RedundantSetting => "redundant-setting",
        PolicyStringErrorKind::Noncanonical => "noncanonical",
        PolicyStringErrorKind::ChecksumMismatch => "checksum-mismatch",
        PolicyStringErrorKind::UnexpectedChecksum => "unexpected-checksum",
        PolicyStringErrorKind::NoRepair => "no-repair",
        PolicyStringErrorKind::ConflictingLimits => "conflicting-limits",
        PolicyStringErrorKind::IntegerOutOfRange => "integer-out-of-range",
        PolicyStringErrorKind::InvalidRepertoireScalar => "invalid-repertoire-scalar",
        PolicyStringErrorKind::FeatureDisabled { .. } => "feature-disabled",
        PolicyStringErrorKind::AllocationFailed => "allocation-failed",
        _ => "invalid-policy",
    }
}

fn build_error_code(error: BuildError) -> &'static str {
    match error {
        BuildError::NoRepair(_) => "no-repair",
        BuildError::ConflictingLimits(_) => "conflicting-limits",
        BuildError::LimitOutOfRange(_) => "integer-out-of-range",
        BuildError::EmptyPacks => "empty-packs",
        BuildError::InvalidScalarRange => "invalid-scalar-range",
        BuildError::TooManyRepertoireSpans => "too-many-repertoire-spans",
        BuildError::IneligibleRepertoireScalar(_) => "invalid-repertoire-scalar",
        BuildError::FeatureDisabled { .. } => "feature-disabled",
        BuildError::AllocationFailed => "allocation-failed",
        _ => "invalid-policy",
    }
}

fn newest_edition() -> Result<Edition, PolicyCompileOutcome> {
    Edition::newest()
        .ok_or_else(|| invalid("unsupported-edition", "this build installs no edition"))
}

/// Read a pinned `tp1:` string, or expand a short form under the newest installed edition. A
/// refusal reports the byte span of the string that shows it.
pub(crate) fn compile_policy_string(text: &str) -> PolicyCompileOutcome {
    let edition = match newest_edition() {
        Ok(edition) => edition,
        Err(outcome) => return outcome,
    };
    match Policy::parse_or_expand(text, edition) {
        Ok(policy) => PolicyCompileOutcome::Compiled(Box::new(policy)),
        Err(err) => {
            let span = err.span();
            PolicyCompileOutcome::Invalid {
                code: string_error_code(err.kind()),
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

/// Build the policy that the debugger's controls describe:
///
/// `{"edition"?, "preset"?, "rules"?, "repertoire"?, "limits"?, "bom"?}`; the repertoire
/// defaults to unrestricted.
///
/// The rules start from the preset's expansion, and each entry of `rules` replaces one rule's
/// action. Without an edition the draft takes the newest installed edition.
pub(crate) fn compile_policy_draft(draft: &JcsValue) -> PolicyCompileOutcome {
    match build_draft(draft) {
        Ok(policy) => PolicyCompileOutcome::Compiled(Box::new(policy)),
        Err(outcome) => outcome,
    }
}

fn str_member<'a>(value: &'a JcsValue, label: &str) -> Result<&'a str, PolicyCompileOutcome> {
    value
        .as_str()
        .ok_or_else(|| invalid("wrong-type", format!("{label} must be a string")))
}

fn build_draft(draft: &JcsValue) -> Result<Policy, PolicyCompileOutcome> {
    let obj = draft
        .as_object()
        .ok_or_else(|| invalid("wrong-type", "draft must be an object"))?;
    for (key, _) in obj.entries() {
        if !matches!(
            key.as_str(),
            "edition" | "preset" | "rules" | "repertoire" | "limits" | "bom"
        ) {
            return Err(invalid(
                "unknown-member",
                format!("unknown draft member: {key}"),
            ));
        }
    }

    let edition = match obj.get("edition") {
        None => newest_edition()?,
        Some(value) => {
            let id = str_member(value, "draft.edition")?;
            Edition::resolve(id).ok_or_else(|| {
                invalid(
                    "unsupported-edition",
                    format!("edition {id} is not installed in this build"),
                )
            })?
        }
    };
    let mut builder = PolicyBuilder::new(edition);

    if let Some(value) = obj.get("preset") {
        let id = str_member(value, "draft.preset")?;
        let preset = PresetId::resolve(id)
            .ok_or_else(|| invalid("unknown-id", format!("unknown preset: {id}")))?;
        builder = builder.preset(preset);
    }

    if let Some(value) = obj.get("rules") {
        let rules = value
            .as_object()
            .ok_or_else(|| invalid("wrong-type", "draft.rules must be an object"))?;
        let mut seen_rules = std::collections::BTreeSet::new();
        for (id, action) in rules.entries() {
            let rule = RuleId::resolve(id)
                .ok_or_else(|| invalid("unknown-id", format!("unknown rule: {id}")))?;
            if !seen_rules.insert(rule.family()) {
                return Err(invalid(
                    "duplicate",
                    format!("duplicate rule family: {}", rule.family()),
                ));
            }
            let action = str_member(action, &format!("draft.rules.{id}"))?;
            let action = action.parse::<Action>().map_err(|_| {
                invalid(
                    "invalid-value",
                    format!("draft.rules.{id} must be permit, reject or repair"),
                )
            })?;
            builder = builder.action(rule, action);
        }
    }

    if let Some(value) = obj.get("repertoire") {
        builder = builder.repertoire(parse_repertoire(value)?);
    }

    if let Some(value) = obj.get("limits") {
        let limits = value
            .as_object()
            .ok_or_else(|| invalid("wrong-type", "draft.limits must be an object"))?;
        for (id, bounds) in limits.entries() {
            let unit = id
                .parse::<Unit>()
                .map_err(|_| invalid("unknown-id", format!("unknown length unit: {id}")))?;
            builder = builder.limit(unit, parse_bounds(bounds, id)?);
        }
    }

    if let Some(value) = obj.get("bom") {
        let mode = str_member(value, "draft.bom")?;
        let mode = mode
            .parse::<BomMode>()
            .map_err(|_| invalid("invalid-value", "draft.bom must be text or strip"))?;
        builder = builder.bom(mode);
    }

    builder
        .build()
        .map_err(|err| invalid(build_error_code(err), err.to_string()))
}

fn parse_scalar_hex(text: &str) -> Option<char> {
    let hex = text.strip_prefix('u')?;
    let bytes = hex.as_bytes();
    let ok = match bytes {
        [_, _, _, _] => bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
        [first, ..] if bytes.len() == 5 => {
            *first != b'0' && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }
        [b'1', b'0', ..] if bytes.len() == 6 => {
            bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }
        _ => false,
    };
    if !ok {
        return None;
    }
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

fn parse_scalar_span(text: &str) -> Result<ScalarSpan, PolicyCompileOutcome> {
    if let Some((lo_s, hi_s)) = text.split_once("..") {
        let lo = parse_scalar_hex(lo_s)
            .ok_or_else(|| invalid("invalid-value", format!("invalid scalar token: {lo_s}")))?;
        let hi = parse_scalar_hex(hi_s)
            .ok_or_else(|| invalid("invalid-value", format!("invalid scalar token: {hi_s}")))?;
        ScalarSpan::new(lo, hi).map_err(|err| invalid(build_error_code(err), err.to_string()))
    } else {
        let ch = parse_scalar_hex(text)
            .ok_or_else(|| invalid("invalid-value", format!("invalid scalar token: {text}")))?;
        Ok(ScalarSpan::single(ch))
    }
}

/// `{"mode":"unrestricted"}`, `{"mode":"packs","packs":[PACK, ...],"scalars"?:[SPAN, ...]}`,
/// or `{"mode":"scalars","scalars":[SPAN, ...]}`.
fn parse_repertoire(value: &JcsValue) -> Result<Repertoire, PolicyCompileOutcome> {
    let obj = value
        .as_object()
        .ok_or_else(|| invalid("wrong-type", "draft.repertoire must be an object"))?;
    for (key, _) in obj.entries() {
        if !matches!(key.as_str(), "mode" | "packs" | "scalars") {
            return Err(invalid(
                "unknown-member",
                format!("unknown repertoire member: {key}"),
            ));
        }
    }
    let parse_scalars = |val: &JcsValue| -> Result<ScalarSet, PolicyCompileOutcome> {
        let items = val
            .as_array()
            .ok_or_else(|| invalid("wrong-type", "draft.repertoire.scalars must be an array"))?;
        let mut spans = Vec::with_capacity(items.len());
        for item in items {
            let text = str_member(item, "draft.repertoire.scalars[]")?;
            spans.push(parse_scalar_span(text)?);
        }
        ScalarSet::from_spans(spans).map_err(|err| invalid(build_error_code(err), err.to_string()))
    };
    let mode = obj
        .get("mode")
        .map(|mode| str_member(mode, "draft.repertoire.mode"))
        .transpose()?;
    match (mode, obj.get("packs"), obj.get("scalars")) {
        (Some("unrestricted"), None, None) => Ok(Repertoire::unrestricted()),
        (Some("packs"), Some(packs), scalars_val) => {
            let items = packs
                .as_array()
                .ok_or_else(|| invalid("wrong-type", "draft.repertoire.packs must be an array"))?;
            let mut ids = Vec::new();
            let mut seen_packs = std::collections::BTreeSet::new();
            for item in items {
                let id = str_member(item, "draft.repertoire.packs[]")?;
                let pack = PackId::resolve(id)
                    .ok_or_else(|| invalid("unknown-id", format!("unknown pack: {id}")))?;
                if !seen_packs.insert(pack.family()) {
                    return Err(invalid(
                        "duplicate",
                        format!("duplicate pack family: {}", pack.family()),
                    ));
                }
                ids.push(pack);
            }
            let pack_set =
                PackSet::new(ids).map_err(|err| invalid(build_error_code(err), err.to_string()))?;
            let scalars = match scalars_val {
                Some(v) => parse_scalars(v)?,
                None => ScalarSet::empty(),
            };
            Ok(Repertoire::packs_and_scalars(pack_set, scalars))
        }
        (Some("scalars"), None, Some(scalars_val)) => {
            let scalars = parse_scalars(scalars_val)?;
            Repertoire::scalars(scalars)
                .map_err(|err| invalid(build_error_code(err), err.to_string()))
        }
        _ => Err(invalid(
            "invalid-value",
            "draft.repertoire must be {\"mode\":\"unrestricted\"}, {\"mode\":\"packs\",\"packs\":[...]}, or {\"mode\":\"scalars\",\"scalars\":[...]}",
        )),
    }
}

/// `{"min"?: N, "max"?: N}`; an empty object removes the limit.
fn parse_bounds(value: &JcsValue, unit: &str) -> Result<LimitBounds, PolicyCompileOutcome> {
    let obj = value.as_object().ok_or_else(|| {
        invalid(
            "wrong-type",
            format!("draft.limits.{unit} must be an object"),
        )
    })?;
    let mut bounds = LimitBounds::empty();
    for (key, bound) in obj.entries() {
        let slot = match key.as_str() {
            "min" => &mut bounds.min,
            "max" => &mut bounds.max,
            _ => {
                return Err(invalid(
                    "unknown-member",
                    format!("unknown member of draft.limits.{unit}: {key}"),
                ));
            }
        };
        *slot = Some(bound.as_u64().ok_or_else(|| {
            invalid(
                "wrong-type",
                format!("draft.limits.{unit}.{key} must be a nonnegative integer"),
            )
        })?);
    }
    Ok(bounds)
}

fn write_repertoire_json(repertoire: &Repertoire, out: &mut FallibleString) -> fmt::Result {
    if repertoire.is_unrestricted() {
        return out.write_str("{\"mode\":\"unrestricted\"}");
    }
    let scalars = repertoire.scalar_set();
    if let Some(packs) = repertoire.pack_set() {
        out.write_str("{\"mode\":\"packs\",\"packs\":[")?;
        for (idx, pack) in packs.iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            write_str(out, pack.as_str())?;
        }
        out.write_char(']')?;
        if !scalars.is_empty() {
            out.write_str(",\"scalars\":[")?;
            for (idx, span) in scalars.iter().enumerate() {
                if idx > 0 {
                    out.write_char(',')?;
                }
                write_str(out, &span.to_string())?;
            }
            out.write_char(']')?;
        }
        return out.write_char('}');
    }
    out.write_str("{\"mode\":\"scalars\",\"scalars\":[")?;
    for (idx, span) in scalars.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write_str(out, &span.to_string())?;
    }
    out.write_str("]}")
}

/// A compiled policy as the debugger shows it: the pinned string, the label that says what it
/// checks ([`policy_label`]), and each part of the policy. The edition is its ID, an
/// edition this build installs; the `capabilities` reply gives each installed edition's digest.
pub(crate) fn write_policy_json(policy: &Policy, out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"bom\":")?;
    write_str(out, policy.bom().as_str())?;
    out.write_str(",\"edition\":")?;
    write_str(out, policy.edition().id())?;
    out.write_str(",\"label\":")?;
    write_str(out, &policy_label(policy, Detail::Compact))?;
    out.write_str(",\"limits\":{")?;
    let mut separator = "";
    for unit in UNITS {
        let LimitBounds { min, max } = policy.limit(unit);
        if min.is_none() && max.is_none() {
            continue;
        }
        out.write_str(separator)?;
        separator = ",";
        write_str(out, unit.id())?;
        out.write_str(":{")?;
        if let Some(max) = max {
            write!(out, "\"max\":{max}")?;
        }
        if let Some(min) = min {
            out.write_str(if max.is_some() { "," } else { "" })?;
            write!(out, "\"min\":{min}")?;
        }
        out.write_char('}')?;
    }
    out.write_str("},\"pinned\":")?;
    write_str(out, policy.as_str())?;
    out.write_str(",\"repertoire\":")?;
    write_repertoire_json(policy.repertoire(), out)?;
    let warnings = repertoire_warnings(policy.edition(), policy.repertoire());
    if !warnings.is_empty() {
        out.write_str(",\"repertoireWarnings\":[")?;
        for (idx, warning) in warnings.iter().enumerate() {
            if idx > 0 {
                out.write_char(',')?;
            }
            out.write_str("{\"kind\":")?;
            write_str(out, warning.kind().id())?;
            out.write_str(",\"message\":")?;
            write_str(out, &warning.message())?;
            out.write_str(",\"span\":")?;
            write_str(out, &warning.span().to_string())?;
            out.write_char('}')?;
        }
        out.write_char(']')?;
    }
    out.write_str(",\"rules\":{")?;
    for (idx, (rule, action)) in policy.rules().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write_str(out, rule.as_str())?;
        out.write_char(':')?;
        write_str(out, action.as_str())?;
    }
    out.write_str("}}")
}

pub(crate) fn write_compile_result_json(
    outcome: &PolicyCompileOutcome,
    out: &mut FallibleString,
) -> fmt::Result {
    match outcome {
        PolicyCompileOutcome::Compiled(policy) => {
            out.write_str("{\"kind\":\"compiled\",\"policy\":")?;
            write_policy_json(policy, out)?;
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
