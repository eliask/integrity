//! The Rust producer and consumer of the edition matrix (run.py). It builds policies with
//! `PolicyBuilder`, reads pinned strings with `Policy::parse`, admits and inspects UTF-8 input,
//! and writes the records the C library writes, one JSON line per request line on standard input:
//!
//!   editions
//!   build EDITION PRESET|- any|PACK,... RULE=ACTION,...|- UNIT:MIN|-:MAX|-,...|- text|strip
//!   admit PIN HEX
//!   inspect EDITION HEX
//!   scalars EDITION EDITION   (Rust only: every scalar whose facts differ between two editions)
//!
//! Fields are separated by tabs; HEX is the input's UTF-8 bytes. Editions, presets, packs and
//! rules are typed names, resolved as the bindings resolve them: a bare name selects the latest
//! version this build has. The C, Python and JavaScript agents beside this file answer the same
//! requests through their bindings.
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../src/json.rs"]
mod json;
#[allow(dead_code)]
#[path = "../../src/records.rs"]
mod records;

use std::fmt::Write as _;
use std::io::{self, BufRead, Write as _};

use records::Style;
use text_policy::inspection::{
    self, DetailRequest, FeatureSelection, INSPECTION_FORMAT, InspectionOutcome, InspectionRequest,
};
use text_policy::{
    Action, Admission, BomMode, Edition, Input, LimitBounds, Location, Options, PackId, PackSet,
    Policy, PolicyBuilder, PolicyStringErrorKind, PresetId, Repertoire, RuleId, Unit,
};

/// The caps and the diagnostic every agent asks for: a refusal keeps its refused text.
const OPTIONS: Options = Options::for_max_input(65_536).with_diagnostic(true);
/// The detail every agent's inspection keeps.
const DETAIL: DetailRequest = DetailRequest::NONE
    .occurrences(32, 8)
    .characters(32)
    .scalars(32);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

fn kind_name(kind: PolicyStringErrorKind) -> &'static str {
    match kind {
        PolicyStringErrorKind::InvalidSyntax { .. } => "invalid_syntax",
        PolicyStringErrorKind::UnsupportedVersion => "unsupported_version",
        PolicyStringErrorKind::UnsupportedEdition => "unsupported_edition",
        PolicyStringErrorKind::UnknownId => "unknown_id",
        PolicyStringErrorKind::Duplicate => "duplicate",
        PolicyStringErrorKind::RedundantSetting => "redundant_setting",
        PolicyStringErrorKind::Noncanonical => "noncanonical",
        PolicyStringErrorKind::ChecksumMismatch => "checksum_mismatch",
        PolicyStringErrorKind::UnexpectedChecksum => "unexpected_checksum",
        PolicyStringErrorKind::NoRepair => "no_repair",
        PolicyStringErrorKind::ConflictingLimits => "conflicting_limits",
        PolicyStringErrorKind::IntegerOutOfRange => "integer_out_of_range",
        PolicyStringErrorKind::FeatureDisabled { .. } => "feature_disabled",
        _ => "other",
    }
}

const UNSUPPORTED: &str = r#"{"error":{"status":"unsupported"}}"#;

fn build(fields: &[&str]) -> Option<String> {
    let [edition, preset, repertoire, actions, limits, bom] = fields else {
        return None;
    };
    let Some(edition) = Edition::resolve(edition) else {
        return Some(UNSUPPORTED.to_owned());
    };
    let mut builder = PolicyBuilder::new(edition);
    if *preset != "-" {
        builder = builder.preset(PresetId::resolve(preset)?);
    }
    builder = builder.repertoire(if *repertoire == "any" {
        Repertoire::unrestricted()
    } else {
        let packs: Option<Vec<PackId>> = repertoire.split(',').map(PackId::resolve).collect();
        Repertoire::packs(PackSet::new(packs?).ok()?)
    });
    for setting in actions.split(',').filter(|_| *actions != "-") {
        let (rule, action) = setting.split_once('=')?;
        builder = builder.action(RuleId::resolve(rule)?, action.parse::<Action>().ok()?);
    }
    for limit in limits.split(',').filter(|_| *limits != "-") {
        let mut parts = limit.split(':');
        let unit = match parts.next()? {
            "bytes" => Unit::Bytes,
            "scalars" => Unit::Scalars,
            "utf16" => Unit::Utf16Units,
            "graphemes" => Unit::Graphemes,
            _ => return None,
        };
        let bound = |part: Option<&str>| -> Option<Option<u64>> {
            match part? {
                "-" => Some(None),
                value => value.parse().ok().map(Some),
            }
        };
        let (min, max) = (bound(parts.next())?, bound(parts.next())?);
        builder = builder.limit(unit, LimitBounds { min, max });
    }
    builder = builder.bom(match *bom {
        "text" => BomMode::Text,
        "strip" => BomMode::StripEncodedSignature,
        _ => return None,
    });
    Some(match builder.build() {
        Ok(policy) => format!(r#"{{"pin":"{}"}}"#, policy.as_str()),
        Err(error) => format!(r#"{{"error":{{"status":"policy_error","build":"{error:?}"}}}}"#),
    })
}

fn admit(pin: &str, input: &[u8]) -> Option<String> {
    let policy = match Policy::parse(pin) {
        Ok(policy) => policy,
        Err(error) => {
            let span = error.span();
            return Some(format!(
                r#"{{"error":{{"kind":"{}","span":[{},{}],"stage":"parse"}}}}"#,
                kind_name(error.kind()),
                span.start,
                span.end
            ));
        }
    };
    let style = Style {
        edition: policy.edition(),
        ascii: false,
    };
    let mut record = String::new();
    let accepted = match policy.admit(Input::utf8_bytes(input), &OPTIONS).ok()? {
        Admission::Pass(accepted) => {
            records::accepted(&mut record, style, &accepted).ok()?;
            format!(r#""{}""#, hex(accepted.as_str().as_bytes()))
        }
        Admission::Refuse(refused) => {
            // The experimental findings and their words join the record, as the Python and
            // JavaScript bindings give them.
            records::refusal(&mut record, style, &refused).ok()?;
            record.pop();
            record.push_str(",\"findings\":");
            let checks = refused.checks_not_run(&policy).bits();
            records::findings(&mut record, style, &refused, checks).ok()?;
            record.push_str(",\"descriptions\":[");
            for (index, finding) in refused.findings(policy.edition()).iter().enumerate() {
                if index > 0 {
                    record.push(',');
                }
                let words = finding.describe_retained(policy.edition()).ok()?;
                json::write_jcs_string(&words, &mut record).ok()?;
            }
            record.push_str("]}");
            "null".to_owned()
        }
    };
    Some(format!(
        r#"{{"accepted":{accepted},"policy":"{}","record":{record}}}"#,
        policy.as_str()
    ))
}

fn inspect(edition: &str, input: &[u8]) -> Option<String> {
    let Some(edition) = Edition::resolve(edition) else {
        return Some(UNSUPPORTED.to_owned());
    };
    let request = InspectionRequest::new(edition)
        .ok()?
        .features(FeatureSelection::ALL)
        .detail(DETAIL);
    let style = Style {
        edition,
        ascii: false,
    };
    let mut record = String::new();
    match inspection::inspect(Input::utf8_bytes(input), &request, &OPTIONS).ok()? {
        InspectionOutcome::Complete(counted) => {
            records::inspection(&mut record, style, &counted).ok()?;
        }
        InspectionOutcome::InvalidEncoding(failure, ingress) => {
            write!(
                record,
                r#"{{"error":"{}","format":"{INSPECTION_FORMAT}","ingress":"#,
                failure.kind().id()
            )
            .ok()?;
            records::ingress(&mut record, &ingress).ok()?;
            record.push_str(r#","location":"#);
            records::location(&mut record, &Location::Exact(failure.location())).ok()?;
            record.push('}');
        }
    }
    Some(format!(r#"{{"record":{record}}}"#))
}

/// What both editions say about `scalar`: its classes, categories, scripts, joining type,
/// grapheme and normalization properties, name and presentation, as one comparable string.
fn facts(edition: Edition, scalar: char) -> String {
    let unicode = edition.unicode();
    let scripts = unicode
        .script_extensions(scalar)
        .map(|set| set.iter().map(|script| script.code()).collect::<Vec<_>>());
    format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{}|{}|{}|{:?}",
        edition.classes(scalar),
        unicode.scalar_classes(scalar),
        unicode.major_category(scalar),
        unicode.general_category(scalar),
        unicode.raw_script(scalar).map(|script| script.code()),
        scripts,
        unicode.letter_scripts(scalar),
        unicode.mark_scripts(scalar),
        unicode.joining_type(scalar),
        unicode.is_mark(scalar),
        unicode.is_grapheme_extender(scalar),
        unicode.combining_class(scalar),
        unicode.text_presentation_base(scalar),
        unicode.scalar_display_name(scalar),
    )
}

fn scalar_differences(first: &str, second: &str) -> Option<String> {
    let (Some(first), Some(second)) = (Edition::resolve(first), Edition::resolve(second)) else {
        return Some(UNSUPPORTED.to_owned());
    };
    let differing: Vec<String> = (0..=0x10_FFFF_u32)
        .filter_map(char::from_u32)
        .filter(|&scalar| facts(first, scalar) != facts(second, scalar))
        .map(|scalar| u32::from(scalar).to_string())
        .collect();
    Some(format!(r#"{{"scalars":[{}]}}"#, differing.join(",")))
}

fn answer(line: &str) -> Option<String> {
    let fields: Vec<&str> = line.split('\t').collect();
    match fields.as_slice() {
        ["editions"] => {
            let ids: Vec<String> = Edition::installed()
                .iter()
                .map(|edition| {
                    format!(
                        r#"{{"digest":"{}","id":"{}"}}"#,
                        edition.digest(),
                        edition.id()
                    )
                })
                .collect();
            Some(format!(r#"{{"editions":[{}]}}"#, ids.join(",")))
        }
        ["build", rest @ ..] => build(rest),
        ["admit", pin, input] => admit(pin, &unhex(input)?),
        ["inspect", edition, input] => inspect(edition, &unhex(input)?),
        ["scalars", first, second] => scalar_differences(first, second),
        _ => None,
    }
}

fn main() -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let reply = answer(&line).unwrap_or_else(|| r#"{"error":{"status":"agent"}}"#.to_owned());
        writeln!(out, "{reply}")?;
    }
    Ok(())
}
