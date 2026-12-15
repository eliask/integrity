#![forbid(unsafe_code)]

use std::fmt::{self, Write as _};

use text_policy::{
    ACCOUNTING_EDITION, Edition, FieldId, PackId, ResolvedPolicy, RuleId, sha256_hex,
};

use crate::codec::{
    FallibleString, MAX_FRAME_BYTES, MAX_PAGE_BYTES, MAX_PAGE_ITEMS, MAX_SPECIMEN_BYTES,
    MAX_SPECIMEN_UTF16_UNITS, MAX_TRACE_BYTES, MAX_TRACE_EVENTS, write_known_str, write_schema,
    write_str,
};

#[derive(Clone, Debug)]
pub(crate) struct ProviderConfig {
    pub(crate) id: String,
    pub(crate) build_id: String,
    pub(crate) artifact_sha256: Option<String>,
}

impl ProviderConfig {
    pub(crate) fn default_for_build() -> Self {
        let ed = Edition::latest();
        let ed_id = ed.map_or("none", |e| e.id());
        let ed_digest = ed.map_or("none", |e| e.digest());
        let has_anat = ed.is_some_and(|e| e.has_anatomy());
        let has_names = ed.is_some_and(|e| e.has_scalar_names());
        let fingerprint = format!(
            "text-policy-wasm-demo:{}:{ACCOUNTING_EDITION}:{ed_id}:{ed_digest}:anatomy={has_anat}:scalar-names={has_names}",
            env!("CARGO_PKG_VERSION"),
        );
        Self {
            id: "integrity-text-policy-wasm-demo".to_owned(),
            build_id: sha256_hex(fingerprint.as_bytes()),
            artifact_sha256: None,
        }
    }
}

fn field_description(field: FieldId) -> &'static str {
    match field {
        FieldId::PROSE_V1 => {
            "Multilingual prose field profile (`prose@1`) with standard layout/NFC repairs and safety guards."
        }
        FieldId::LABEL_V1 => {
            "Strict identifier/label field profile (`label@1`) forbidding blanks, line breaks, and repeated spaces."
        }
    }
}

fn pack_description(pack: PackId) -> &'static str {
    match pack {
        PackId::LATIN_V1 => "Latin writing-system repertoire pack (`latin@1`).",
        PackId::GREEK_LIMITED_V1 => {
            "Greek limited writing-system repertoire pack (`greek-limited@1`)."
        }
        PackId::CYRILLIC_LIMITED_V1 => {
            "Cyrillic limited writing-system repertoire pack (`cyrillic-limited@1`)."
        }
        PackId::CJK_LIMITED_V1 => "CJK limited writing-system repertoire pack (`cjk-limited@1`).",
    }
}

fn rule_description(rule: RuleId) -> &'static str {
    match rule {
        RuleId::TAG_PAYLOADS_V1 => "Reject tag payload scalars (U+E0020..=U+E007E).",
        RuleId::EMOJI_V1 => "Reject emoji sequences and emoji presentation scalars.",
        RuleId::BIDI_CONTROLS_V1 => "Reject Unicode Bidi_Control scalars.",
        RuleId::INVISIBLES_V1 => "Reject default-ignorable and invisible formatting scalars.",
        RuleId::CONTROLS_V1 => "Reject all Cc control characters.",
        RuleId::CONTROLS_EXCEPT_TAB_LF_V1 => "Reject Cc control characters other than TAB and LF.",
        RuleId::CONTROLS_EXCEPT_LF_V1 => "Reject Cc control characters other than LF.",
        RuleId::STYLED_ALPHANUMERICS_V1 => {
            "Reject font/super/sub/circled/squared compatibility alphanumerics."
        }
        RuleId::PRIVATE_USE_V1 => "Reject Private_Use (Co) scalars.",
        RuleId::UNASSIGNED_V1 => "Reject Unassigned (Cn) scalars and noncharacters.",
        RuleId::NON_NFC_V1 => "Require or repair text to Unicode NFC.",
        RuleId::CR_V1 => "Require or repair standalone CR / CRLF line endings to LF.",
        RuleId::LINE_BREAKS_V1 => "Reject line breaks (LF, CR, NEL, LS, PS).",
        RuleId::PASTE_DEBRIS_V1 => "Repair or reject paste-debris control/formatting sequences.",
        RuleId::SPACE_VARIANTS_V1 => "Repair or reject non-ASCII space variants to ASCII space.",
        RuleId::HYPHEN_VARIANTS_V1 => {
            "Repair or reject dash/hyphen variants to ASCII hyphen-minus."
        }
        RuleId::NONSTANDARD_SEPARATORS_V1 => {
            "Reject nonstandard Unicode line/paragraph/space separators."
        }
        RuleId::LINE_END_WHITESPACE_V1 => {
            "Repair or reject trailing whitespace before line breaks."
        }
        RuleId::OUTER_WHITESPACE_V1 => "Repair or reject leading and trailing whitespace.",
        RuleId::REPEATED_SPACES_V1 => "Reject consecutive ASCII spaces.",
        RuleId::DETACHED_MARKS_V1 => "Reject combining marks lacking an allowed base scalar.",
        RuleId::EXCESSIVE_MARKS_V1 => "Reject excessive combining-mark stacking per cluster.",
        RuleId::BLANK_V1 => "Reject empty or whitespace-only text.",
        RuleId::MIXED_SCRIPT_WORDS_V1 => "Reject suspicious mixed-script word boundaries.",
    }
}

pub(crate) fn write_provider_identity(
    provider: &ProviderConfig,
    out: &mut FallibleString,
) -> fmt::Result {
    let edition = Edition::latest();
    let artifact_hex = provider
        .artifact_sha256
        .as_deref()
        .unwrap_or("0000000000000000000000000000000000000000000000000000000000000000");

    out.write_str("{\"adapter\":{\"artifact_sha256\":")?;
    write_str(out, artifact_hex)?;
    out.write_str(",\"build_id\":")?;
    write_str(out, &provider.build_id)?;
    out.write_str("},\"algorithms\":[")?;
    let u_ver = edition.map(|e| e.unicode_version());
    let algs: [(&str, Option<&str>); 8] = [
        ("core@1", Some("1")),
        ("policy-document@1", Some("1")),
        (ACCOUNTING_EDITION, Some("1")),
        ("strict-decode", Some("1")),
        ("uax29-grapheme", u_ver),
        ("uax15-nfc", u_ver),
        ("canonical-construction", u_ver),
        ("ucd-anatomy", u_ver),
    ];
    for (idx, (alg_id, ver)) in algs.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"id\":")?;
        write_str(out, alg_id)?;
        out.write_str(",\"version\":")?;
        write_known_str(out, *ver, "edition disabled in build")?;
        out.write_char('}')?;
    }
    out.write_char(']')?;

    if let Some(ed) = edition {
        out.write_str(",\"data_sets\":[{\"digest\":")?;
        write_str(out, ed.digest())?;
        out.write_str(",\"id\":")?;
        write_str(out, ed.id())?;
        out.write_str(
            ",\"purpose\":\"Pinned UCD, Emoji, CLDR, anatomy, and scalar-names tables\"}]",
        )?;
        out.write_str(",\"edition\":{\"digest\":")?;
        write_str(out, ed.digest())?;
        out.write_str(",\"id\":")?;
        write_str(out, ed.id())?;
        out.write_char('}')?;
    }

    out.write_str(",\"id\":")?;
    write_str(out, &provider.id)?;
    out.write_str(",\"implementation\":{\"artifact_sha256\":")?;
    write_known_str(
        out,
        provider.artifact_sha256.as_deref(),
        "assigned by outer build manifest",
    )?;
    out.write_str(",\"name\":")?;
    write_known_str(out, Some("text-policy-wasm-demo"), "")?;
    out.write_str(",\"version\":")?;
    write_known_str(out, Some(env!("CARGO_PKG_VERSION")), "")?;
    out.write_str("},\"kind\":\"pinned-engine\"}")
}

fn write_recipe_rules_from_field(
    field: FieldId,
    force_reject: bool,
    out: &mut FallibleString,
) -> fmt::Result {
    out.write_char('{')?;
    let mut entries: Vec<_> = ResolvedPolicy::field_definition_rules(field).to_vec();
    entries.sort_by_key(|e| e.id.matcher_priority());
    for (idx, entry) in entries.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let action = if force_reject {
            "reject"
        } else {
            entry.action.as_str()
        };
        write_str(out, entry.id.as_str())?;
        out.write_str(":{\"action\":")?;
        write_str(out, action)?;
        out.write_str(",\"parameters\":{}}")?;
    }
    out.write_char('}')
}

pub(crate) fn write_catalogue_json(out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"fields\":[")?;
    for (idx, &field) in FieldId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"description\":")?;
        write_str(out, field_description(field))?;
        out.write_str(",\"id\":")?;
        write_str(out, field.as_str())?;
        out.write_char('}')?;
    }

    out.write_str("],\"packs\":[")?;
    for (idx, &pack) in PackId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        out.write_str("{\"description\":")?;
        write_str(out, pack_description(pack))?;
        out.write_str(",\"id\":")?;
        write_str(out, pack.as_str())?;
        out.write_char('}')?;
    }

    out.write_str("],\"recipes\":[")?;
    // Recipe 1: no-rules (custom unrestricted inspection policy)
    out.write_str("{\"id\":\"no-rules\",\"label\":\"No rules (unrestricted)\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":{},\"schema\":\"policy-document@1\"}}")?;
    // Recipe 2: minimal-nfc (custom unrestricted NFC repair only)
    out.write_str(",{\"id\":\"minimal-nfc\",\"label\":\"Minimal NFC repair\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":{\"non-nfc@1\":{\"action\":\"repair\",\"parameters\":{}}},\"schema\":\"policy-document@1\"}}")?;
    // Recipe 3: reject-only-prose (custom field: null with prose@1 rules set to reject)
    out.write_str(",{\"id\":\"reject-only-prose\",\"label\":\"Reject-only prose (no repairs)\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":")?;
    write_recipe_rules_from_field(FieldId::PROSE_V1, true, out)?;
    out.write_str(",\"schema\":\"policy-document@1\"}}")?;
    // Recipe 4: prose-with-emoji-refusal (custom field: null with prose@1 rules & unrestricted)
    out.write_str(",{\"id\":\"prose-with-emoji-refusal\",\"label\":\"Prose rules with emoji refusal (custom)\",\"source_policy\":{\"field\":null,\"limits\":{},\"repertoire\":{\"mode\":\"unrestricted\"},\"rules\":")?;
    write_recipe_rules_from_field(FieldId::PROSE_V1, false, out)?;
    out.write_str(",\"schema\":\"policy-document@1\"}}")?;

    out.write_str("],\"rules\":[")?;
    for (idx, &rule) in RuleId::ALL.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        let desc = rule.descriptor();
        out.write_str("{\"description\":")?;
        write_str(out, rule_description(rule))?;
        out.write_str(",\"id\":")?;
        write_str(out, desc.id())?;
        write!(out, ",\"matcher_priority\":{}", desc.matcher_priority())?;
        out.write_str(",\"parameters\":[]")?;
        if let Some(rp) = desc.repair_priority() {
            write!(out, ",\"repair_priority\":{rp}")?;
        }
        write!(
            out,
            ",\"supports_repair\":{}}}",
            if desc.is_repairable() {
                "true"
            } else {
                "false"
            }
        )?;
    }
    out.write_str("]}")
}

/// Error returned when serializing the dynamic catalogue fails allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatalogueBuildError;

impl fmt::Display for CatalogueBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("failed to allocate catalogue JSON")
    }
}

impl std::error::Error for CatalogueBuildError {}

/// Dynamically serialize the workspace `Catalogue` JSON from `text_policy` descriptors.
pub fn demo_catalogue_json() -> Result<String, CatalogueBuildError> {
    let mut out = FallibleString::new();
    write_catalogue_json(&mut out).map_err(|_| CatalogueBuildError)?;
    Ok(out.into_string())
}

struct CapSpec<'a> {
    id: &'a str,
    available: bool,
    reason: Option<&'a str>,
    input_kinds: &'a [&'a str],
    algorithm_ids: &'a [&'a str],
    limits: &'a [(&'a str, usize)],
}

fn write_cap_entry(cap: &CapSpec<'_>, out: &mut FallibleString) -> fmt::Result {
    out.write_str("{\"algorithm_ids\":[")?;
    for (i, alg) in cap.algorithm_ids.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, alg)?;
    }
    out.write_str("],\"id\":")?;
    write_str(out, cap.id)?;
    out.write_str(",\"input_kinds\":[")?;
    for (i, ik) in cap.input_kinds.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, ik)?;
    }
    out.write_str("],\"limits\":{")?;
    for (i, (k, v)) in cap.limits.iter().enumerate() {
        if i > 0 {
            out.write_char(',')?;
        }
        write_str(out, k)?;
        write!(out, ":\"{v}\"")?;
    }
    out.write_char('}')?;
    if let Some(reason) = cap.reason {
        out.write_str(",\"reason\":")?;
        write_str(out, reason)?;
    }
    out.write_str(",\"revision\":\"0.1\",\"status\":")?;
    write_str(
        out,
        if cap.available {
            "available"
        } else {
            "unavailable"
        },
    )?;
    out.write_char('}')
}

pub(crate) fn write_capabilities_json(
    provider: &ProviderConfig,
    out: &mut FallibleString,
) -> fmt::Result {
    let edition = Edition::latest();
    let has_edition = edition.is_some();
    let has_anatomy = edition.is_some_and(|e| e.has_anatomy());
    let has_scalar_names = edition.is_some_and(|e| e.has_scalar_names());

    let caps = [
        CapSpec {
            id: "register-specimen",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units"],
            algorithm_ids: &[],
            limits: &[
                ("max_input_bytes", MAX_SPECIMEN_BYTES),
                ("max_input_utf16_units", MAX_SPECIMEN_UTF16_UNITS),
            ],
        },
        CapSpec {
            id: "release-specimen",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "anatomy",
            available: has_edition && has_anatomy,
            reason: if has_edition && has_anatomy {
                None
            } else {
                Some("anatomy tables disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[
                "strict-decode",
                "ucd-anatomy",
                "uax29-grapheme",
                "uax15-nfc",
            ],
            limits: &[
                ("max_page_items", MAX_PAGE_ITEMS),
                ("max_response_bytes", MAX_PAGE_BYTES),
                ("max_input_bytes", MAX_SPECIMEN_BYTES),
                ("max_input_utf16_units", MAX_SPECIMEN_UTF16_UNITS),
            ],
        },
        CapSpec {
            id: "scalar-names",
            available: has_edition && has_scalar_names,
            reason: if has_edition && has_scalar_names {
                None
            } else {
                Some("scalar-names table disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["ucd-scalar-names"],
            limits: &[],
        },
        CapSpec {
            id: "unicode-names",
            available: has_edition && has_scalar_names,
            reason: if has_edition && has_scalar_names {
                None
            } else {
                Some("scalar-names table disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["ucd-scalar-names"],
            limits: &[],
        },
        CapSpec {
            id: "compile-policy",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["policy-document@1", "core@1"],
            limits: &[("max_policy_bytes", 65_536)],
        },
        CapSpec {
            id: "evaluate",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["core@1", ACCOUNTING_EDITION],
            limits: &[
                ("max_input_bytes", MAX_SPECIMEN_BYTES),
                ("max_input_utf16_units", MAX_SPECIMEN_UTF16_UNITS),
                ("max_frame_bytes", MAX_FRAME_BYTES),
            ],
        },
        CapSpec {
            id: "project",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["core@1"],
            limits: &[],
        },
        CapSpec {
            id: "page",
            available: has_edition,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[],
            limits: &[
                ("max_page_items", MAX_PAGE_ITEMS),
                ("max_response_bytes", MAX_PAGE_BYTES),
            ],
        },
        CapSpec {
            id: "read-value",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[],
            limits: &[("max_response_bytes", MAX_PAGE_BYTES)],
        },
        CapSpec {
            id: "release-run",
            available: true,
            reason: None,
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "reenter-accepted-as-decoded-text",
            available: has_edition,
            reason: None,
            input_kinds: &["decoded-text"],
            algorithm_ids: &["core@1"],
            limits: &[],
        },
        CapSpec {
            id: "glyphs",
            available: false,
            reason: Some("Glyph shaping unavailable (no qualified shaping provider attached)"),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "bidi",
            available: false,
            reason: Some(
                "UAX #9 Bidi embedding levels unavailable (bidi controls are inspected as scalars only)",
            ),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "nfkc",
            available: false,
            reason: Some(
                "Pinned NFKC/NFKD compatibility normalization unavailable in current provider",
            ),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
        CapSpec {
            id: "stages",
            available: has_edition,
            reason: if has_edition {
                None
            } else {
                Some("edition disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["core@1", ACCOUNTING_EDITION],
            limits: &[
                ("max_trace_events", MAX_TRACE_EVENTS),
                ("max_frame_bytes", MAX_FRAME_BYTES),
            ],
        },
        CapSpec {
            id: "diagnose",
            available: has_edition,
            reason: if has_edition {
                None
            } else {
                Some("edition disabled in build")
            },
            input_kinds: &["bytes", "utf16-units", "decoded-text"],
            algorithm_ids: &["core@1", ACCOUNTING_EDITION, "uax15-nfc"],
            limits: &[
                ("max_trace_events", MAX_TRACE_EVENTS),
                ("max_retained_bytes", MAX_TRACE_BYTES),
                ("max_frame_bytes", MAX_FRAME_BYTES),
            ],
        },
        CapSpec {
            id: "normalization",
            available: has_edition,
            reason: if has_edition {
                None
            } else {
                Some("edition disabled in build")
            },
            input_kinds: &["decoded-text"],
            algorithm_ids: &["uax15-nfc", "canonical-construction"],
            limits: &[
                ("max_page_items", MAX_PAGE_ITEMS),
                ("max_response_bytes", MAX_PAGE_BYTES),
            ],
        },
        CapSpec {
            id: "name-aliases",
            available: false,
            reason: Some("NameAliases.txt not pinned in current edition"),
            input_kinds: &["decoded-text"],
            algorithm_ids: &[],
            limits: &[],
        },
    ];

    out.write_str("{\"capabilities\":[")?;
    for (idx, cap) in caps.iter().enumerate() {
        if idx > 0 {
            out.write_char(',')?;
        }
        write_cap_entry(cap, out)?;
    }
    out.write_str("],\"catalogue\":")?;
    write_catalogue_json(out)?;
    out.write_str(",\"provider\":")?;
    write_provider_identity(provider, out)?;
    out.write_str(",\"schema\":")?;
    write_schema(out)?;
    out.write_char('}')
}
