//! Portable semantic (`core@1`) conformance runner: admits every vector of
//! `spec/vectors/semantic-core-1.json` and compares the pass or refusal record, as the inspector
//! and the C library write it, with the vector's expectation. The Python and JavaScript bindings
//! run the same vectors and compare the C library's JSON with the same expectations.
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
#[allow(dead_code)]
#[path = "../src/records.rs"]
mod records;

mod support {
    pub mod replay;
}

use std::fmt;
use std::ops::Range;

use json::{JcsObject, JcsValue, ParseLimits};
use records::Style;
use support::replay::{RawReplayRecord, Replay, replay_raw};
use text_policy::{Accepted, Admission, Edition, Input, Options, Policy, Refused};

fn ensure_eq<T: PartialEq + fmt::Debug>(actual: &T, expected: &T, ctx: &str) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{ctx}: expected {expected:?}, got {actual:?}"))
    }
}

/// Every vector asks for the refused text at the failing stage, so a refusal at the candidate
/// or the output records it.
const OPTIONS: Options = Options::for_max_input(65_536).with_diagnostic(true);

fn jcs_obj<'a>(val: &'a JcsValue, ctx: &str) -> Result<&'a JcsObject, String> {
    val.as_object()
        .ok_or_else(|| format!("{ctx}: expected JSON object"))
}

fn jcs_arr<'a>(val: &'a JcsValue, ctx: &str) -> Result<&'a [JcsValue], String> {
    val.as_array()
        .ok_or_else(|| format!("{ctx}: expected JSON array"))
}

fn jcs_field<'a>(obj: &'a JcsObject, key: &str, ctx: &str) -> Result<&'a JcsValue, String> {
    obj.get(key)
        .ok_or_else(|| format!("{ctx}: missing field {key:?}"))
}

fn jcs_str<'a>(obj: &'a JcsObject, key: &str, ctx: &str) -> Result<&'a str, String> {
    jcs_field(obj, key, ctx)?
        .as_str()
        .ok_or_else(|| format!("{ctx}.{key}: expected string"))
}

fn jcs_u64(obj: &JcsObject, key: &str, ctx: &str) -> Result<u64, String> {
    jcs_field(obj, key, ctx)?
        .as_u64()
        .ok_or_else(|| format!("{ctx}.{key}: expected integer"))
}

enum OwnedInput {
    Str(String),
    Utf8Bytes(Vec<u8>),
    Utf16LeBytes(Vec<u8>),
    Utf16BeBytes(Vec<u8>),
    Utf16Units(Vec<u16>),
}

impl OwnedInput {
    fn from_jcs(val: &JcsValue, ctx: &str) -> Result<Self, String> {
        let obj = jcs_obj(val, ctx)?;
        let numbers = |key: &str| -> Result<Vec<u64>, String> {
            jcs_arr(jcs_field(obj, key, ctx)?, ctx)?
                .iter()
                .map(|item| item.as_u64().ok_or_else(|| format!("{ctx}.{key}: integer")))
                .collect()
        };
        let bytes = || -> Result<Vec<u8>, String> {
            numbers("bytes")?
                .into_iter()
                .map(|n| u8::try_from(n).map_err(|_| format!("{ctx}: {n} out of u8 range")))
                .collect()
        };
        match jcs_str(obj, "kind", ctx)? {
            "str" => Ok(Self::Str(jcs_str(obj, "text", ctx)?.to_owned())),
            "utf8_bytes" => Ok(Self::Utf8Bytes(bytes()?)),
            "utf16le_bytes" => Ok(Self::Utf16LeBytes(bytes()?)),
            "utf16be_bytes" => Ok(Self::Utf16BeBytes(bytes()?)),
            "utf16_units" => Ok(Self::Utf16Units(
                numbers("units")?
                    .into_iter()
                    .map(|n| u16::try_from(n).map_err(|_| format!("{ctx}: {n} out of u16 range")))
                    .collect::<Result<_, _>>()?,
            )),
            other => Err(format!("{ctx}: unknown input kind {other:?}")),
        }
    }

    fn as_input(&self) -> Input<'_> {
        match self {
            Self::Str(s) => Input::str(s.as_str()),
            Self::Utf8Bytes(b) => Input::utf8_bytes(b.as_slice()),
            Self::Utf16LeBytes(b) => Input::utf16_le_bytes(b.as_slice()),
            Self::Utf16BeBytes(b) => Input::utf16_be_bytes(b.as_slice()),
            Self::Utf16Units(u) => Input::utf16_units(u.as_slice()),
        }
    }

    /// The text a pass's repairs start from: the well-formed input without the signature that
    /// ingress consumed.
    fn decoded(&self, signature: Option<Range<usize>>, ctx: &str) -> Result<String, String> {
        let skip = signature.map_or(0, |span| span.end);
        let rest = |len: usize| (skip <= len).then_some(skip);
        let malformed = || format!("{ctx}: a passing input is malformed");
        match self {
            Self::Str(s) => s.get(skip..).map(str::to_owned).ok_or_else(malformed),
            Self::Utf8Bytes(b) => b
                .get(skip..)
                .and_then(|b| String::from_utf8(b.to_vec()).ok())
                .ok_or_else(malformed),
            Self::Utf16LeBytes(b) | Self::Utf16BeBytes(b) => {
                let start = rest(b.len()).ok_or_else(malformed)?;
                let units: Vec<u16> = b
                    .get(start..)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|pair| match (self, pair) {
                        (Self::Utf16LeBytes(_), &[lo, hi]) => u16::from_le_bytes([lo, hi]),
                        (_, &[hi, lo]) => u16::from_be_bytes([hi, lo]),
                        _ => 0,
                    })
                    .collect();
                String::from_utf16(&units).map_err(|_| malformed())
            }
            Self::Utf16Units(u) => u
                .get(skip..)
                .and_then(|u| String::from_utf16(u).ok())
                .ok_or_else(malformed),
        }
    }
}

/// A vector's policy: its pinned `tp1:` string, which must read back to the same spelling.
fn load_policy(policy_val: &JcsValue, ctx: &str) -> Result<Policy, String> {
    let pinned = policy_val
        .as_str()
        .ok_or_else(|| format!("{ctx}: policy must be a pinned tp1: string"))?;
    let policy =
        Policy::parse(pinned).map_err(|err| format!("{ctx}: Policy::parse failed: {err}"))?;
    ensure_eq(
        &policy.as_str(),
        &pinned,
        &format!("{ctx}.pinned_roundtrip"),
    )?;
    Ok(policy)
}

fn admit<'a>(policy: &Policy, input: Input<'a>, ctx: &str) -> Result<Admission<'a>, String> {
    policy
        .admit(input, &OPTIONS)
        .map_err(|err| format!("{ctx}: {err}"))
}

/// The record `write` produces, as the C library writes it.
fn record(write: impl FnOnce(&mut String) -> fmt::Result, ctx: &str) -> Result<String, String> {
    let mut out = String::new();
    write(&mut out).map_err(|_| format!("{ctx}: writing the record failed"))?;
    Ok(out)
}

/// A canonical JSON string with every character of the output-safety set of `edition` written as
/// a lowercase `\uXXXX` escape (two for a character above U+FFFF), the form of a record's bytes.
/// Only a string holds such a character, and the escape stands for it there.
fn escape_safety_set(canonical: &str, edition: Edition) -> String {
    let mut out = String::with_capacity(canonical.len());
    for c in canonical.chars() {
        if !(' '..='~').contains(&c) && !edition.classes(c).is_empty() {
            for unit in c.encode_utf16(&mut [0; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `actual` equals the expected record in `expected[key]`, compared as canonical JSON with the
/// safety set escaped.
fn ensure_record(
    actual: &str,
    expected: &JcsObject,
    key: &str,
    edition: Edition,
    ctx: &str,
) -> Result<(), String> {
    let want = escape_safety_set(
        &jcs_field(expected, key, ctx)?.to_canonical_string(),
        edition,
    );
    ensure_eq(&actual, &want.as_str(), &format!("{ctx}.{key}"))
}

fn verify_pass(
    policy: &Policy,
    input: &OwnedInput,
    admission: &Admission<'_>,
    expected: &JcsObject,
    ctx: &str,
) -> Result<(), String> {
    let Admission::Pass(accepted) = admission else {
        return Err(format!("{ctx}: expected a pass, got {admission:?}"));
    };
    let output = jcs_str(expected, "output", ctx)?;
    ensure_eq(&accepted.as_str(), &output, &format!("{ctx}.output"))?;
    let style = Style {
        edition: policy.edition(),
        ascii: false,
    };
    let actual = record(|out| records::accepted(out, style, accepted), ctx)?;
    ensure_record(&actual, expected, "accepted", policy.edition(), ctx)?;
    verify_replay(policy, input, accepted, output, ctx)
}

/// An independent replay of the repairs on the decoded input gives the accepted text.
fn verify_replay(
    policy: &Policy,
    input: &OwnedInput,
    accepted: &Accepted<'_>,
    output: &str,
    ctx: &str,
) -> Result<(), String> {
    let decoded = input.decoded(accepted.ingress().consumed_signature(), ctx)?;
    let replayed = accepted
        .repairs()
        .replay(&decoded, policy)
        .map_err(|err| format!("{ctx}: replay failed: {err}"))?;
    ensure_eq(&replayed.as_str(), &output, &format!("{ctx}.replay"))?;
    let raw: Vec<RawReplayRecord> = accepted.repairs().iter().map(Into::into).collect();
    let replayed_raw = replay_raw(&raw, &decoded, policy)
        .map_err(|err| format!("{ctx}: raw replay failed: {err}"))?;
    ensure_eq(
        &replayed_raw.as_str(),
        &output,
        &format!("{ctx}.replay_raw"),
    )
}

fn verify_refusal(
    policy: &Policy,
    admission: &Admission<'_>,
    expected: &JcsObject,
    ctx: &str,
) -> Result<(), String> {
    let Admission::Refuse(refused) = admission else {
        return Err(format!("{ctx}: expected a refusal, got {admission:?}"));
    };
    let style = Style {
        edition: policy.edition(),
        ascii: false,
    };
    let actual = record(|out| records::refusal(out, style, refused), ctx)?;
    ensure_record(&actual, expected, "refusal", policy.edition(), ctx)
}

fn verify(
    policy: &Policy,
    input: &OwnedInput,
    admission: &Admission<'_>,
    expected: &JcsObject,
    ctx: &str,
) -> Result<(), String> {
    match jcs_str(expected, "outcome", ctx)? {
        "pass" => verify_pass(policy, input, admission, expected, ctx),
        "refuse" => verify_refusal(policy, admission, expected, ctx),
        other => Err(format!("{ctx}: unknown outcome {other:?}")),
    }
}

/// Without the diagnostic, admission decides and reports the same, and keeps no refused text.
fn verify_diagnostic_changes_nothing_else(
    policy: &Policy,
    input: Input<'_>,
    with: &Admission<'_>,
    ctx: &str,
) -> Result<(), String> {
    let without = policy
        .admit(input, &Options::for_max_input(65_536))
        .map_err(|err| format!("{ctx}: {err}"))?;
    let same_refusal = |a: &Refused, b: &Refused| {
        a.at() == b.at()
            && a.violations() == b.violations()
            && a.total() == b.total()
            && a.counts().eq(b.counts())
            && a.ingress() == b.ingress()
            && b.diagnostic().is_none()
    };
    let same = match (with, &without) {
        (Admission::Pass(a), Admission::Pass(b)) => a == b,
        (Admission::Refuse(a), Admission::Refuse(b)) => same_refusal(a, b),
        _ => false,
    };
    if same {
        Ok(())
    } else {
        Err(format!(
            "{ctx}: the diagnostic changed the result: {with:?} vs {without:?}"
        ))
    }
}

#[test]
fn semantic_conformance_suite() -> Result<(), String> {
    let raw = include_bytes!("../spec/vectors/semantic-core-1.json");
    let root =
        JcsValue::parse_with_limits(raw, ParseLimits::new(8 * 1024 * 1024, 32, 100_000, 200_000))
            .map_err(|err| format!("parse semantic-core-1.json failed: {err}"))?;
    let ctx = "semantic-core-1";
    let obj = jcs_obj(&root, ctx)?;
    ensure_eq(&jcs_u64(obj, "schema", ctx)?, &2, "semantic.schema")?;
    ensure_eq(
        &jcs_str(obj, "kind", ctx)?,
        &"semantic-conformance",
        "semantic.kind",
    )?;
    ensure_eq(
        &jcs_str(obj, "semantics", ctx)?,
        &"core@1",
        "semantic.semantics",
    )?;
    ensure_eq(
        &jcs_str(obj, "edition", ctx)?,
        &Edition::U18_0_2026.id(),
        "semantic.edition",
    )?;
    ensure_eq(
        &jcs_str(obj, "edition_digest", ctx)?,
        &Edition::U18_0_2026.digest(),
        "semantic.edition_digest",
    )?;

    // 1. Admission vectors.
    let vectors = jcs_arr(jcs_field(obj, "vectors", ctx)?, "vectors")?;
    if vectors.is_empty() {
        return Err("vectors must not be empty".to_owned());
    }
    for (idx, vec_val) in vectors.iter().enumerate() {
        let vobj = jcs_obj(vec_val, &format!("vectors[{idx}]"))?;
        let id = jcs_str(vobj, "id", &format!("vectors[{idx}]"))?;
        let policy = load_policy(jcs_field(vobj, "policy", id)?, id)?;
        let input = OwnedInput::from_jcs(jcs_field(vobj, "input", id)?, id)?;
        let admission = admit(&policy, input.as_input(), id)?;
        let expected = jcs_obj(jcs_field(vobj, "expected", id)?, id)?;
        verify(&policy, &input, &admission, expected, id)?;
        verify_diagnostic_changes_nothing_else(&policy, input.as_input(), &admission, id)?;
    }

    // 2. Declared equivalences and counterexamples.
    let pairs = jcs_arr(
        jcs_field(obj, "equivalence_pairs", ctx)?,
        "equivalence_pairs",
    )?;
    if pairs.is_empty() {
        return Err("equivalence_pairs must not be empty".to_owned());
    }
    for (idx, pair_val) in pairs.iter().enumerate() {
        let pobj = jcs_obj(pair_val, &format!("equivalence_pairs[{idx}]"))?;
        let id = jcs_str(pobj, "id", &format!("equivalence_pairs[{idx}]"))?;
        let policy = load_policy(jcs_field(pobj, "policy", id)?, id)?;
        let first = OwnedInput::from_jcs(jcs_field(pobj, "first", id)?, id)?;
        let second = OwnedInput::from_jcs(jcs_field(pobj, "second", id)?, id)?;
        let accepted = |input: &OwnedInput| match admit(&policy, input.as_input(), id)? {
            Admission::Pass(accepted) => Ok(accepted.as_str().to_owned()),
            refused @ Admission::Refuse(_) => {
                Err(format!("{id}: expected a pass, got {refused:?}"))
            }
        };
        let (a, b) = (accepted(&first)?, accepted(&second)?);
        match jcs_str(pobj, "relation", id)? {
            "same" if a == b => {}
            "different" if a != b => {}
            relation @ ("same" | "different") => {
                return Err(format!("{id}: expected {relation}, got {a:?} and {b:?}"));
            }
            other => return Err(format!("{id}: unknown equivalence relation {other:?}")),
        }
    }

    // 3. Re-entry: admitting the accepted text again.
    let reentries = jcs_arr(jcs_field(obj, "reentry_cases", ctx)?, "reentry_cases")?;
    if reentries.is_empty() {
        return Err("reentry_cases must not be empty".to_owned());
    }
    for (idx, case_val) in reentries.iter().enumerate() {
        let cobj = jcs_obj(case_val, &format!("reentry_cases[{idx}]"))?;
        let id = jcs_str(cobj, "id", &format!("reentry_cases[{idx}]"))?;
        let policy = load_policy(jcs_field(cobj, "policy", id)?, id)?;
        let input = OwnedInput::from_jcs(jcs_field(cobj, "input", id)?, id)?;
        let first = admit(&policy, input.as_input(), id)?;
        let first_ctx = format!("{id}.first_pass");
        verify(
            &policy,
            &input,
            &first,
            jcs_obj(jcs_field(cobj, "first_pass", id)?, id)?,
            &first_ctx,
        )?;
        let Admission::Pass(accepted) = &first else {
            return Err(format!("{first_ctx}: expected a pass"));
        };
        let again = OwnedInput::Str(accepted.as_str().to_owned());
        let reentry = admit(&policy, again.as_input(), id)?;
        verify(
            &policy,
            &again,
            &reentry,
            jcs_obj(jcs_field(cobj, "reentry", id)?, id)?,
            &format!("{id}.reentry"),
        )?;
    }

    Ok(())
}
