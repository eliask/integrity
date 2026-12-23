#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::{
    Action, BomMode, BuildError, Edition, LimitBounds, PackId, PackSet, Policy, PolicyBuilder,
    PolicyStringErrorKind, PresetId, Repertoire, RuleId, Unit,
};

use crate::codec::{FallibleString, write_str};
use crate::json::JcsValue;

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
        BuildError::MissingRepertoire => "missing-repertoire",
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
/// `{"edition"?, "preset"?, "rules"?, "repertoire", "limits"?, "bom"?}`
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
            Edition::from_id(id).ok_or_else(|| {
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
        let preset = PresetId::from_id(id)
            .ok_or_else(|| invalid("unknown-id", format!("unknown preset: {id}")))?;
        builder = builder.preset(preset);
    }

    if let Some(value) = obj.get("rules") {
        let rules = value
            .as_object()
            .ok_or_else(|| invalid("wrong-type", "draft.rules must be an object"))?;
        for (id, action) in rules.entries() {
            let rule = RuleId::from_id(id)
                .ok_or_else(|| invalid("unknown-id", format!("unknown rule: {id}")))?;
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
        let mode = mode.parse::<BomMode>().map_err(|_| {
            invalid(
                "invalid-value",
                "draft.bom must be text or strip-encoded-signature",
            )
        })?;
        builder = builder.bom(mode);
    }

    builder
        .build()
        .map_err(|err| invalid(build_error_code(err), err.to_string()))
}

/// `{"mode":"unrestricted"}` or `{"mode":"packs","packs":[PACK, ...]}`.
fn parse_repertoire(value: &JcsValue) -> Result<Repertoire, PolicyCompileOutcome> {
    let obj = value
        .as_object()
        .ok_or_else(|| invalid("wrong-type", "draft.repertoire must be an object"))?;
    for (key, _) in obj.entries() {
        if !matches!(key.as_str(), "mode" | "packs") {
            return Err(invalid(
                "unknown-member",
                format!("unknown repertoire member: {key}"),
            ));
        }
    }
    let mode = str_member(
        obj.get("mode")
            .ok_or_else(|| invalid("missing-repertoire", "draft.repertoire.mode is required"))?,
        "draft.repertoire.mode",
    )?;
    match (mode, obj.get("packs")) {
        ("unrestricted", None) => Ok(Repertoire::unrestricted()),
        ("packs", Some(packs)) => {
            let items = packs
                .as_array()
                .ok_or_else(|| invalid("wrong-type", "draft.repertoire.packs must be an array"))?;
            let mut ids = Vec::new();
            for item in items {
                let id = str_member(item, "draft.repertoire.packs[]")?;
                ids.push(
                    PackId::from_id(id)
                        .ok_or_else(|| invalid("unknown-id", format!("unknown pack: {id}")))?,
                );
            }
            PackSet::new(ids)
                .map(Repertoire::packs)
                .map_err(|err| invalid(build_error_code(err), err.to_string()))
        }
        _ => Err(invalid(
            "invalid-value",
            "draft.repertoire must be {\"mode\":\"unrestricted\"} or {\"mode\":\"packs\",\"packs\":[...]}",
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
    let Some(packs) = repertoire.pack_set() else {
        return out.write_str("{\"mode\":\"unrestricted\"}");
    };
    out.write_str("{\"mode\":\"packs\",\"packs\":[")?;
    for (idx, pack) in packs.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write_str(out, pack.as_str())?;
    }
    out.write_str("]}")
}

/// What a policy checks, in a few words, for its headline: the preset its rules equal, such as
/// `label@1`; `prose@1, modified` for at most three rules changed from a preset; `Selected
/// checks (2 rules, latin@1)`; `Writing systems only (latin@1)`; `Length only (1\u{2013}40
/// graphemes)`; or `No field restrictions` for a policy that checks only that the text decodes.
pub(crate) fn policy_label(policy: &Policy) -> String {
    let packs: Vec<&str> = policy
        .repertoire()
        .pack_set()
        .map(|packs| packs.iter().map(|pack| pack.as_str()).collect())
        .unwrap_or_default();
    let length = length_words(policy);
    let mut parts: Vec<String> = Vec::new();
    if let Some(preset) = policy.preset() {
        return preset.as_str().to_owned();
    }
    let active = policy.rules().count();
    let nearest = PresetId::ALL
        .iter()
        .map(|preset| {
            let differing = RuleId::ALL
                .iter()
                .filter(|&&rule| {
                    let preset_action = preset
                        .expansion()
                        .iter()
                        .find(|(listed, _)| *listed == rule)
                        .map_or(Action::Permit, |&(_, action)| action);
                    preset_action != policy.action(rule)
                })
                .count();
            (differing, *preset)
        })
        .min_by_key(|&(differing, _)| differing);
    if let Some((differing, preset)) = nearest
        && active > 0
        && differing <= 3
    {
        return format!("{}, modified", preset.as_str());
    }
    if active > 0 {
        parts.push(format!(
            "{active} rule{}",
            if active == 1 { "" } else { "s" }
        ));
    }
    parts.extend(packs.iter().map(|&pack| pack.to_owned()));
    if active > 0 {
        parts.extend(length);
        return format!("Selected checks ({})", parts.join(", "));
    }
    if !packs.is_empty() {
        parts.extend(length);
        return format!("Writing systems only ({})", parts.join(", "));
    }
    if !length.is_empty() {
        return format!("Length only ({})", length.join(", "));
    }
    "No field restrictions".to_owned()
}

/// Each length bound of `policy`, such as `1\u{2013}40 graphemes` or `at most 64 bytes`.
fn length_words(policy: &Policy) -> Vec<String> {
    [
        (Unit::Graphemes, "grapheme", "graphemes"),
        (Unit::Scalars, "scalar", "scalars"),
        (Unit::Utf16Units, "UTF-16 unit", "UTF-16 units"),
        (Unit::Bytes, "byte", "bytes"),
    ]
    .into_iter()
    .filter_map(|(unit, one, many)| {
        let LimitBounds { min, max } = policy.limit(unit);
        let name = |n: u64| if n == 1 { one } else { many };
        match (min, max) {
            (Some(min), Some(max)) if min == max => Some(format!("exactly {min} {}", name(max))),
            (Some(min), Some(max)) => Some(format!("{min}\u{2013}{max} {}", name(max))),
            (Some(min), None) => Some(format!("at least {min} {}", name(min))),
            (None, Some(max)) => Some(format!("at most {max} {}", name(max))),
            (None, None) => None,
        }
    })
    .collect()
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
    write_str(out, &policy_label(policy))?;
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
