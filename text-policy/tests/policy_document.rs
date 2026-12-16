#![allow(clippy::panic, clippy::unwrap_used, clippy::indexing_slicing)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
use json::{JcsInt, JcsObject, JcsValue, ParseLimits, write_jcs_string};
#[allow(dead_code)]
#[path = "../src/sha256.rs"]
mod sha256;
use sha256::{Sha256, hex_digest, sha256_hex};

use text_policy::Edition;
use text_policy::{
    BomMode, BuildError, CANONICAL_POLICY_DIGEST_DOMAIN, EDITION_MANIFEST_DIGEST_DOMAIN, FieldId,
    IngressConfig, IngressMode, LimitBounds, Limits, MAX_POLICY_INT, PackId, PackSet,
    PolicyBuilder, PolicyDocumentError, PolicySpec, Profile, Repertoire, ResolvedPolicy, RuleId,
    Unit, canonical_policy_digest_hex, edition_manifest_digest_hex,
};

fn vectors() -> JcsValue {
    JcsValue::parse_with_limits(
        include_bytes!("../spec/vectors/vectors.json"),
        ParseLimits::new(1024 * 1024, 32, 4096, 4096),
    )
    .unwrap()
}

fn jcs_obj_with(entries: Vec<(&str, JcsValue)>) -> JcsValue {
    let mut obj = JcsObject::new();
    for (k, v) in entries {
        obj.insert_unique(k.to_string(), v).unwrap();
    }
    JcsValue::Object(obj)
}

fn mutate_object(val: JcsValue, f: impl FnOnce(&mut Vec<(String, JcsValue)>)) -> JcsValue {
    let JcsValue::Object(obj) = val else {
        panic!("expected JSON object");
    };
    let mut entries: Vec<(String, JcsValue)> = obj.entries().to_vec();
    f(&mut entries);
    let mut out = JcsObject::new();
    for (k, v) in entries {
        out.insert_unique(k, v).unwrap();
    }
    JcsValue::Object(out)
}

fn set_key(entries: &mut Vec<(String, JcsValue)>, key: &str, value: JcsValue) {
    if let Some((_, existing)) = entries.iter_mut().find(|(k, _)| k == key) {
        *existing = value;
    } else {
        entries.push((key.to_string(), value));
    }
}

fn remove_key(entries: &mut Vec<(String, JcsValue)>, key: &str) {
    entries.retain(|(k, _)| k != key);
}

fn parse_policy_from_jcs(val: &JcsValue) -> Result<ResolvedPolicy, PolicyDocumentError> {
    let s = val.to_canonical_string();
    ResolvedPolicy::from_json(s.as_bytes())
}

fn build_from_vector_builder(builder_json: &JcsValue) -> ResolvedPolicy {
    let obj = builder_json.as_object().unwrap();
    let edition_id = obj.get("edition").unwrap().as_str().unwrap();
    let edition = Edition::from_id(edition_id).unwrap();

    let mut builder = PolicyBuilder::new().edition(edition);
    match obj.get("repertoire").unwrap() {
        JcsValue::String(mode) if mode == "unrestricted" => {
            builder = builder.repertoire(Repertoire::unrestricted());
        }
        other => panic!("unexpected builder repertoire: {other:?}"),
    }
    for rule_val in obj.get("reject").unwrap().as_array().unwrap() {
        let rule: RuleId = rule_val.as_str().unwrap().parse().unwrap();
        builder = builder.reject(rule);
    }
    for rule_val in obj.get("repair").unwrap().as_array().unwrap() {
        let rule: RuleId = rule_val.as_str().unwrap().parse().unwrap();
        builder = builder.repair(rule);
    }
    if let Some(limits_obj) = obj.get("limits").and_then(JcsValue::as_object) {
        for (unit_name, bounds_val) in limits_obj.iter() {
            let unit: Unit = unit_name.parse().unwrap();
            let bounds = bounds_val.as_object().unwrap();
            if let Some(min) = bounds.get("min").and_then(JcsValue::as_u64) {
                builder = builder.min_limit(unit, min);
            }
            if let Some(max) = bounds.get("max").and_then(JcsValue::as_u64) {
                builder = builder.max_limit(unit, max);
            }
        }
    }
    builder.build().unwrap()
}

#[test]
fn sha256_matches_fips_180_4_vectors_and_streaming() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let msg_56 = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(
        sha256_hex(msg_56),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );

    // Verify chunked streaming across 55/56/64/128-byte boundaries.
    let pattern = vec![b'z'; 193];
    let expected = sha256_hex(&pattern);
    for chunk_size in [1usize, 3, 7, 55, 56, 63, 64, 65] {
        let mut hasher = Sha256::new();
        for chunk in pattern.chunks(chunk_size) {
            hasher.update(chunk);
        }
        assert_eq!(hex_digest(&hasher.finalize()), expected);
    }

    // Domain separation between edition manifest and canonical policy domains.
    assert_ne!(
        CANONICAL_POLICY_DIGEST_DOMAIN,
        EDITION_MANIFEST_DIGEST_DOMAIN
    );
    assert_ne!(
        canonical_policy_digest_hex(b"{}"),
        edition_manifest_digest_hex(b"{}")
    );
}

#[test]
fn edition_manifest_matches_vectors_and_installed_digest() {
    let v = vectors();
    let edition_vec = v
        .as_object()
        .unwrap()
        .get("edition")
        .unwrap()
        .as_object()
        .unwrap();
    let expected_canonical = edition_vec.get("canonical").unwrap().as_str().unwrap();
    let expected_sha256 = edition_vec.get("sha256").unwrap().as_str().unwrap();
    let manifest_obj = edition_vec.get("manifest").unwrap();

    assert_eq!(manifest_obj.to_canonical_string(), expected_canonical);
    assert_eq!(Edition::U18_0_2026.manifest_json(), expected_canonical);
    assert_eq!(
        edition_manifest_digest_hex(Edition::U18_0_2026.manifest_json().as_bytes()),
        expected_sha256
    );
    assert_eq!(Edition::U18_0_2026.digest(), expected_sha256);
}

#[test]
fn policy_vectors_match_compact_builder_and_expanded_round_trip() {
    let v = vectors();
    let policies = v
        .as_object()
        .unwrap()
        .get("policies")
        .unwrap()
        .as_object()
        .unwrap();

    for name in ["prose@1", "label@1"] {
        let entry = policies.get(name).unwrap().as_object().unwrap();
        let compact_bytes = entry.get("compact").unwrap().to_canonical_string();
        let expanded_bytes = entry.get("expanded").unwrap().to_canonical_string();
        let expected_canonical = entry.get("canonical").unwrap().as_str().unwrap();
        let expected_sha256 = entry.get("sha256").unwrap().as_str().unwrap();

        assert_eq!(expanded_bytes, expected_canonical);

        let compact_spec = PolicySpec::parse(compact_bytes.as_bytes()).unwrap();
        assert!(compact_spec.is_compact());
        let resolved_compact = compact_spec.resolve().unwrap();
        assert_eq!(
            resolved_compact.field_id(),
            Some(name.parse::<FieldId>().unwrap())
        );
        assert_eq!(resolved_compact.to_canonical_json(), expected_canonical);
        assert_eq!(resolved_compact.policy_digest_hex(), expected_sha256);
        assert_eq!(
            canonical_policy_digest_hex(expected_canonical.as_bytes()),
            expected_sha256
        );

        let expanded_spec = PolicySpec::parse(expected_canonical.as_bytes()).unwrap();
        assert!(!expanded_spec.is_compact());
        let resolved_expanded = expanded_spec.resolve().unwrap();
        assert_eq!(resolved_compact, resolved_expanded);
        assert_eq!(resolved_expanded.to_canonical_json(), expected_canonical);
        assert_eq!(resolved_expanded.policy_digest_hex(), expected_sha256);

        let profile = Profile::from_policy_doc(compact_bytes.as_bytes()).unwrap();
        assert_eq!(
            profile.resolved_policy().to_canonical_json(),
            expected_canonical
        );
    }

    // Custom builder + expanded round-trip.
    let custom_entry = policies.get("custom").unwrap().as_object().unwrap();
    let expected_canonical = custom_entry.get("canonical").unwrap().as_str().unwrap();
    let expected_sha256 = custom_entry.get("sha256").unwrap().as_str().unwrap();
    assert_eq!(
        custom_entry.get("expanded").unwrap().to_canonical_string(),
        expected_canonical
    );

    let from_builder = build_from_vector_builder(custom_entry.get("builder").unwrap());
    assert_eq!(from_builder.to_canonical_json(), expected_canonical);
    assert_eq!(from_builder.policy_digest_hex(), expected_sha256);

    let from_expanded = ResolvedPolicy::from_json_str(expected_canonical).unwrap();
    assert_eq!(from_builder, from_expanded);
    assert_eq!(from_expanded.to_canonical_json(), expected_canonical);
    assert_eq!(from_expanded.policy_digest_hex(), expected_sha256);

    let custom_profile = Profile::from_policy_doc(expected_canonical.as_bytes()).unwrap();
    assert_eq!(custom_profile.field_id(), None);
    assert_eq!(custom_profile.resolved_policy(), &from_expanded);
}

#[test]
fn derived_builder_vectors_match_canonical_digests_and_errors() {
    let v = vectors();
    let derived = v
        .as_object()
        .unwrap()
        .get("derived_builders")
        .unwrap()
        .as_object()
        .unwrap();

    for (case_name, case_val) in derived.iter() {
        let case_obj = case_val.as_object().unwrap();
        let base_json = case_obj.get("base").unwrap().to_canonical_string();
        let base_policy = ResolvedPolicy::from_json_str(&base_json).unwrap();
        let mut builder = base_policy.into_builder();

        for step in case_obj.get("set").unwrap().as_array().unwrap() {
            let step_obj = step.as_object().unwrap();
            if let Some(rep_val) = step_obj.get("repertoire") {
                let rep_obj = rep_val.as_object().unwrap();
                let mode = rep_obj.get("mode").unwrap().as_str().unwrap();
                let rep = match mode {
                    "unrestricted" => Repertoire::unrestricted(),
                    "packs" => {
                        let packs: Vec<PackId> = rep_obj
                            .get("packs")
                            .unwrap()
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|p| p.as_str().unwrap().parse().unwrap())
                            .collect();
                        Repertoire::packs(PackSet::new(packs).unwrap())
                    }
                    other => panic!("unexpected mode {other}"),
                };
                builder = builder.repertoire(rep);
            }
            if let Some(limits_val) = step_obj.get("limits") {
                for (unit_name, bounds_val) in limits_val.as_object().unwrap().iter() {
                    let unit: Unit = unit_name.parse().unwrap();
                    let bounds = bounds_val.as_object().unwrap();
                    if let Some(min) = bounds.get("min").and_then(JcsValue::as_u64) {
                        builder = builder.min_limit(unit, min);
                    }
                    if let Some(max) = bounds.get("max").and_then(JcsValue::as_u64) {
                        builder = builder.max_limit(unit, max);
                    }
                }
            }
        }

        if let Some(err_name) = case_obj.get("error").and_then(JcsValue::as_str) {
            assert_eq!(
                err_name, "DuplicateLimit",
                "unexpected error for {case_name}"
            );
            assert_eq!(
                builder.build(),
                Err(BuildError::DuplicateLimit(Unit::Graphemes))
            );
            continue;
        }

        let resolved = builder.build().unwrap();
        let expected_canonical = case_obj.get("canonical").unwrap().as_str().unwrap();
        let expected_sha256 = case_obj.get("sha256").unwrap().as_str().unwrap();
        assert_eq!(
            case_obj.get("expanded").unwrap().to_canonical_string(),
            expected_canonical
        );
        assert_eq!(
            resolved.to_canonical_json(),
            expected_canonical,
            "canonical mismatch for {case_name}"
        );
        assert_eq!(
            resolved.policy_digest_hex(),
            expected_sha256,
            "sha256 mismatch for {case_name}"
        );
        assert_eq!(
            ResolvedPolicy::from_json_str(expected_canonical).unwrap(),
            resolved,
            "round-trip mismatch for {case_name}"
        );
    }
}

#[test]
fn malformed_compact_examples_return_exact_spec_errors() {
    let cases: &[(&str, PolicyDocumentError)] = &[
        (
            r#"{"schema":1,"sch\u0065ma":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::DuplicateKey,
        ),
        (
            r#"{"schema":1.0,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::InvalidInteger,
        ),
        (
            r#"{"schema":2,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::UnsupportedSchema,
        ),
        (
            r#"{"schema":1,"semantics":"core@2","edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::UnsupportedSemantics,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::InvalidId,
        ),
        (
            r#"{"schema":1,"edition":"u19.0.0-e19.0-cldr50-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::UnsupportedEdition,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"0000000000000000000000000000000000000000000000000000000000000000","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::EditionDigestMismatch,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@01"]}}"#,
            PolicyDocumentError::InvalidId,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@999","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::UnknownId,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1"}"#,
            PolicyDocumentError::MissingRepertoire,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":[]}}"#,
            PolicyDocumentError::EmptyPacks,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"limits":{"bytes":{"min":2,"max":1}}}"#,
            PolicyDocumentError::ConflictingLimits,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"limits":{"bytes":{"max":9007199254740992}}}"#,
            PolicyDocumentError::IntegerOutOfRange,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"patterns":[{}]}"#,
            PolicyDocumentError::UnsupportedExtension,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]},"decision_precedence":["bidi-controls@1"]}"#,
            PolicyDocumentError::UnknownMember,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"label@1","repertoire":{"mode":"packs","packs":["latin@1"]},"destination":"x-post@2026-12"}"#,
            PolicyDocumentError::UnknownMember,
        ),
        (
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"\ud800","repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
            PolicyDocumentError::InvalidString,
        ),
    ];

    for (idx, &(doc, expected)) in cases.iter().enumerate() {
        let actual = ResolvedPolicy::from_json_str(doc).unwrap_err();
        assert_eq!(actual, expected, "compact malformed case #{idx}: {doc}");
    }
}

#[test]
fn malformed_expanded_examples_return_exact_spec_errors() {
    let v = vectors();
    let policies = v
        .as_object()
        .unwrap()
        .get("policies")
        .unwrap()
        .as_object()
        .unwrap();
    let custom_base = policies
        .get("custom")
        .unwrap()
        .as_object()
        .unwrap()
        .get("expanded")
        .unwrap()
        .clone();
    let prose_base = policies
        .get("prose@1")
        .unwrap()
        .as_object()
        .unwrap()
        .get("expanded")
        .unwrap()
        .clone();

    // 1. Custom: Set edition_digest to "0" -> InvalidDigest.
    let doc1 = mutate_object(custom_base.clone(), |e| {
        set_key(e, "edition_digest", JcsValue::String("0".into()));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc1).unwrap_err(),
        PolicyDocumentError::InvalidDigest
    );

    // 2. Custom: Set edition_digest to 64 consecutive ASCII zeroes -> EditionDigestMismatch.
    let doc2 = mutate_object(custom_base.clone(), |e| {
        set_key(e, "edition_digest", JcsValue::String("0".repeat(64)));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc2).unwrap_err(),
        PolicyDocumentError::EditionDigestMismatch
    );

    // 3. Custom: Delete edition_digest -> MissingMember.
    let doc3 = mutate_object(custom_base.clone(), |e| {
        remove_key(e, "edition_digest");
    });
    assert_eq!(
        parse_policy_from_jcs(&doc3).unwrap_err(),
        PolicyDocumentError::MissingMember
    );

    // 4. Custom: Set edition to {} -> WrongType.
    let doc4 = mutate_object(custom_base.clone(), |e| {
        set_key(e, "edition", JcsValue::Object(JcsObject::new()));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc4).unwrap_err(),
        PolicyDocumentError::WrongType
    );

    // 5. Custom: Delete field -> MissingMember.
    let doc5 = mutate_object(custom_base.clone(), |e| {
        remove_key(e, "field");
    });
    assert_eq!(
        parse_policy_from_jcs(&doc5).unwrap_err(),
        PolicyDocumentError::MissingMember
    );

    // 6. Custom: Delete ingress.bom -> MissingMember.
    let doc6 = mutate_object(custom_base.clone(), |e| {
        let ingress = e.iter().find(|(k, _)| k == "ingress").unwrap().1.clone();
        let mutated_ingress = mutate_object(ingress, |ie| remove_key(ie, "bom"));
        set_key(e, "ingress", mutated_ingress);
    });
    assert_eq!(
        parse_policy_from_jcs(&doc6).unwrap_err(),
        PolicyDocumentError::MissingMember
    );

    // 7. Custom: Set limits.bytes.max to "96" -> WrongType.
    let doc7 = mutate_object(custom_base.clone(), |e| {
        let limits = e.iter().find(|(k, _)| k == "limits").unwrap().1.clone();
        let mutated_limits = mutate_object(limits, |le| {
            let bytes = le.iter().find(|(k, _)| k == "bytes").unwrap().1.clone();
            let mutated_bytes = mutate_object(bytes, |be| {
                set_key(be, "max", JcsValue::String("96".into()));
            });
            set_key(le, "bytes", mutated_bytes);
        });
        set_key(e, "limits", mutated_limits);
    });
    assert_eq!(
        parse_policy_from_jcs(&doc7).unwrap_err(),
        PolicyDocumentError::WrongType
    );

    // 8. Custom: Add "packs":[] to its unrestricted repertoire -> ConflictingRepertoire.
    let doc8 = mutate_object(custom_base.clone(), |e| {
        let rep = e.iter().find(|(k, _)| k == "repertoire").unwrap().1.clone();
        let mutated_rep = mutate_object(rep, |re| {
            set_key(re, "packs", JcsValue::Array(Vec::new()));
        });
        set_key(e, "repertoire", mutated_rep);
    });
    assert_eq!(
        parse_policy_from_jcs(&doc8).unwrap_err(),
        PolicyDocumentError::ConflictingRepertoire
    );

    // 9. Custom: Give non-nfc@1 the two rejection stages -> InvalidStages.
    let doc9 = mutate_object(custom_base.clone(), |e| {
        let rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let id = r.as_object().unwrap().get("id").unwrap().as_str().unwrap();
                if id == "non-nfc@1" {
                    mutate_object(r.clone(), |re| {
                        set_key(
                            re,
                            "stages",
                            JcsValue::Array(vec![
                                JcsValue::String("candidate-rejection".into()),
                                JcsValue::String("output-rejection".into()),
                            ]),
                        );
                    })
                } else {
                    r.clone()
                }
            })
            .collect();
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc9).unwrap_err(),
        PolicyDocumentError::InvalidStages
    );

    // 10. Custom: Duplicate the bidi-controls@1 rule object -> DuplicateRule.
    let doc10 = mutate_object(custom_base.clone(), |e| {
        let mut rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .to_vec();
        let bidi = rules[0].clone();
        assert_eq!(
            bidi.as_object()
                .unwrap()
                .get("id")
                .unwrap()
                .as_str()
                .unwrap(),
            "bidi-controls@1"
        );
        rules.push(bidi);
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc10).unwrap_err(),
        PolicyDocumentError::DuplicateRule
    );

    // 11. Custom: Change the repair's id in rules to emoji@1 -> NoRepair.
    let doc11 = mutate_object(custom_base, |e| {
        let rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let action = r
                    .as_object()
                    .unwrap()
                    .get("action")
                    .unwrap()
                    .as_str()
                    .unwrap();
                if action == "repair" {
                    mutate_object(r.clone(), |re| {
                        set_key(re, "id", JcsValue::String("emoji@1".into()));
                    })
                } else {
                    r.clone()
                }
            })
            .collect();
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc11).unwrap_err(),
        PolicyDocumentError::NoRepair
    );

    // 12. Prose: Remove bidi-controls@1 from rules -> FieldRuleMismatch.
    let doc12 = mutate_object(prose_base.clone(), |e| {
        let rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                r.as_object().unwrap().get("id").unwrap().as_str().unwrap() != "bidi-controls@1"
            })
            .cloned()
            .collect();
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&doc12).unwrap_err(),
        PolicyDocumentError::FieldRuleMismatch
    );

    // 13. Prose: Replace repertoire with {"mode":"unrestricted"} -> succeeds as unrestricted prose@1.
    let doc13 = mutate_object(prose_base, |e| {
        set_key(
            e,
            "repertoire",
            jcs_obj_with(vec![("mode", JcsValue::String("unrestricted".into()))]),
        );
    });
    let resolved13 = parse_policy_from_jcs(&doc13).unwrap();
    assert_eq!(resolved13.field_id(), Some(FieldId::PROSE_V1));
    assert!(resolved13.repertoire().is_unrestricted());
}

#[test]
fn cjk_compact_expansion_and_non_canonical_request_normalization() {
    // Non-canonical request with whitespace, escaped keys/strings, duplicate/unsorted packs,
    // empty limits/unit objects, empty extension arrays, and explicit min: 0.
    let non_canonical = r#"
    {
        "semantics": "core@1",
        "sch\u0065ma": 1,
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "field": "prose@1",
        "ingress": {
            "bom": "strip-encoded-signature"
        },
        "repertoire": {
            "mode": "packs",
            "packs": ["latin@1", "cjk\u002dlimited@1", "latin@1"],
            "additions": [],
            "exclusions": []
        },
        "limits": {
            "utf16": {},
            "graphemes": { "min": 0 },
            "bytes": {}
        },
        "patterns": []
    }
    "#;

    let resolved = ResolvedPolicy::from_json_str(non_canonical).unwrap();
    assert_eq!(resolved.field_id(), Some(FieldId::PROSE_V1));
    assert_eq!(
        resolved.ingress(),
        IngressConfig::new(IngressMode::Strict, BomMode::StripEncodedSignature)
    );
    assert_eq!(
        resolved.repertoire().pack_set().unwrap(),
        &PackSet::new([PackId::CJK_LIMITED_V1, PackId::LATIN_V1]).unwrap()
    );
    assert_eq!(
        resolved.limits().graphemes,
        LimitBounds {
            min: Some(0),
            max: None,
        }
    );
    assert_eq!(resolved.limits().bytes, LimitBounds::empty());
    assert_eq!(resolved.limits().utf16, LimitBounds::empty());

    let canonical = resolved.to_canonical_json();
    assert!(canonical.contains(r#""packs":["cjk-limited@1","latin@1"]"#));
    assert!(canonical.contains(r#""limits":{"graphemes":{"min":0}}"#));
    assert!(!canonical.contains("utf16"));
    assert!(!canonical.contains("bytes"));
    assert!(!canonical.contains("patterns"));
    assert!(!canonical.contains("additions"));
    assert!(!canonical.contains("exclusions"));

    let reparsed = ResolvedPolicy::from_json_str(&canonical).unwrap();
    assert_eq!(reparsed, resolved);
    assert_eq!(reparsed.to_canonical_json(), canonical);
    assert_eq!(reparsed.policy_digest(), resolved.policy_digest());

    // Expanded document normalization: unsorted rules, duplicate/reordered stages,
    // empty exceptions/additions/exclusions/patterns, empty limits object.
    let expanded_non_canonical = r#"
    {
        "schema": 1,
        "semantics": "core@1",
        "edition": "u18.0.0-e18.0-cldr49-r1",
        "edition_digest": "6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded",
        "field": null,
        "ingress": { "mode": "strict", "bom": "text" },
        "repertoire": { "mode": "unrestricted", "additions": [], "exclusions": [] },
        "rules": [
            {
                "id": "non-nfc@1",
                "action": "repair",
                "stages": ["output-postcondition", "repair-input", "repair-input"],
                "exceptions": []
            },
            {
                "id": "bidi-controls@1",
                "action": "reject",
                "stages": ["output-rejection", "candidate-rejection"],
                "exceptions": []
            }
        ],
        "limits": {},
        "patterns": []
    }
    "#;
    let resolved_expanded = ResolvedPolicy::from_json_str(expanded_non_canonical).unwrap();
    let expected = PolicyBuilder::new()
        .edition(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::BIDI_CONTROLS_V1)
        .repair(RuleId::NON_NFC_V1)
        .build()
        .unwrap();
    assert_eq!(resolved_expanded, expected);
    assert_eq!(
        resolved_expanded.to_canonical_json(),
        expected.to_canonical_json()
    );

    // Pure CJK compact request round-trip.
    let cjk_compact = r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["cjk-limited@1"]}}"#;
    let cjk_resolved = ResolvedPolicy::from_json_str(cjk_compact).unwrap();
    let cjk_canonical = cjk_resolved.to_canonical_json();
    assert_eq!(
        ResolvedPolicy::from_json_str(&cjk_canonical)
            .unwrap()
            .to_canonical_json(),
        cjk_canonical
    );
}

#[test]
fn jcs_utf16_key_sort_c0_escapes_and_non_nfc_preservation() {
    // Key sort example from RFC 8785 §3.2.3 plus supplementary U+1F600 vs BMP U+E000.
    let obj = jcs_obj_with(vec![
        ("\u{FFFF}", JcsValue::integer(9).unwrap()),
        ("\u{FB33}", JcsValue::integer(8).unwrap()),
        ("\u{E000}", JcsValue::integer(7).unwrap()),
        ("\u{1F600}", JcsValue::integer(6).unwrap()),
        ("\u{20AC}", JcsValue::integer(5).unwrap()),
        ("\u{00F6}", JcsValue::integer(4).unwrap()),
        ("\u{0080}", JcsValue::integer(3).unwrap()),
        ("1", JcsValue::integer(2).unwrap()),
        ("\r", JcsValue::integer(1).unwrap()),
    ]);
    assert_eq!(
        obj.to_canonical_string(),
        "{\"\\r\":1,\"1\":2,\"\u{0080}\":3,\"\u{00F6}\":4,\"\u{20AC}\":5,\"\u{1F600}\":6,\"\u{E000}\":7,\"\u{FB33}\":8,\"\u{FFFF}\":9}"
    );

    // All 32 C0 controls, unescaped '/', DEL, non-NFC (e + U+0301), U+2028/U+2029, emoji.
    let mut input = String::new();
    let mut expected = String::from("\"");
    for cp in 0u32..0x20 {
        input.push(char::from_u32(cp).unwrap());
        match cp {
            0x08 => expected.push_str("\\b"),
            0x09 => expected.push_str("\\t"),
            0x0a => expected.push_str("\\n"),
            0x0c => expected.push_str("\\f"),
            0x0d => expected.push_str("\\r"),
            _ => expected.push_str(&format!("\\u{cp:04x}")),
        }
    }
    input.push_str("/\"\\\x7fe\u{0301}\u{2028}\u{2029}\u{1F600}");
    expected.push_str("/\\\"\\\\\x7fe\u{0301}\u{2028}\u{2029}\u{1F600}\"");

    let mut rendered = String::new();
    write_jcs_string(&input, &mut rendered).unwrap();
    assert_eq!(rendered, expected);

    // Surrogate pair decoding and re-emission as UTF-8.
    let parsed = JcsValue::parse_str(r#"{"k":"\uD83D\uDE00e\u0301"}"#).unwrap();
    assert_eq!(
        parsed
            .as_object()
            .unwrap()
            .get("k")
            .unwrap()
            .as_str()
            .unwrap(),
        "\u{1F600}e\u{0301}"
    );
    assert_eq!(
        parsed.to_canonical_string(),
        "{\"k\":\"\u{1F600}e\u{0301}\"}"
    );
}

#[test]
fn pre_normalization_construction_limits_reject_before_semantic_validation() {
    // Oversized invalid-byte blob returns ConstructionLimitExceeded, not InvalidJson.
    let mut giant_invalid = vec![0xFFu8; 64 * 1024 + 1];
    giant_invalid[0] = b'{';
    assert_eq!(
        ResolvedPolicy::from_json(&giant_invalid).unwrap_err(),
        PolicyDocumentError::ConstructionLimitExceeded
    );

    // Custom tight input byte bound.
    let valid_doc = br#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#;
    let tight_bytes = text_policy::ParseLimits {
        max_input_bytes: valid_doc.len() - 1,
        ..text_policy::ParseLimits::default()
    };
    assert_eq!(
        ResolvedPolicy::from_json_with_limits(valid_doc, tight_bytes).unwrap_err(),
        PolicyDocumentError::ConstructionLimitExceeded
    );

    // Tight max_depth rejects before semantic checks.
    let tight_depth = text_policy::ParseLimits {
        max_depth: 2,
        ..text_policy::ParseLimits::default()
    };
    assert_eq!(
        ResolvedPolicy::from_json_with_limits(valid_doc, tight_depth).unwrap_err(),
        PolicyDocumentError::ConstructionLimitExceeded
    );

    // Tight max_json_members rejects before DuplicateRule / UnknownMember.
    let tight_members = text_policy::ParseLimits {
        max_json_members: 2,
        ..text_policy::ParseLimits::default()
    };
    assert_eq!(
        ResolvedPolicy::from_json_with_limits(valid_doc, tight_members).unwrap_err(),
        PolicyDocumentError::ConstructionLimitExceeded
    );

    // Tight max_array_elements rejects giant duplicate arrays before normalization.
    let many_packs = format!(
        r#"{{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{{"mode":"packs","packs":[{}]}}}}"#,
        vec![r#""latin@1""#; 30].join(",")
    );
    let tight_array = text_policy::ParseLimits {
        max_array_elements: 10,
        ..text_policy::ParseLimits::default()
    };
    assert_eq!(
        ResolvedPolicy::from_json_with_limits(many_packs.as_bytes(), tight_array).unwrap_err(),
        PolicyDocumentError::ConstructionLimitExceeded
    );
}

#[test]
fn opaque_ids_with_huge_numeric_suffixes_return_unknown_id_not_overflow() {
    let huge_field = r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@99999999999999999999999999999999999999","repertoire":{"mode":"packs","packs":["latin@1"]}}"#;
    assert_eq!(
        ResolvedPolicy::from_json_str(huge_field).unwrap_err(),
        PolicyDocumentError::UnknownId
    );

    let huge_pack = r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@99999999999999999999999999999999999999"]}}"#;
    assert_eq!(
        ResolvedPolicy::from_json_str(huge_pack).unwrap_err(),
        PolicyDocumentError::UnknownId
    );

    let huge_rule = r#"{"schema":1,"semantics":"core@1","edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded","field":null,"ingress":{"mode":"strict","bom":"text"},"repertoire":{"mode":"unrestricted"},"rules":[{"id":"bidi-controls@99999999999999999999999999999999999999","action":"reject","stages":["candidate-rejection","output-rejection"]}]}"#;
    assert_eq!(
        ResolvedPolicy::from_json_str(huge_rule).unwrap_err(),
        PolicyDocumentError::UnknownId
    );

    let legacy_repertoire_rule = r#"{"schema":1,"semantics":"core@1","edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded","field":null,"ingress":{"mode":"strict","bom":"text"},"repertoire":{"mode":"unrestricted"},"rules":[{"id":"repertoire@1","action":"reject","stages":["candidate-rejection","output-rejection"]}]}"#;
    assert_eq!(
        ResolvedPolicy::from_json_str(legacy_repertoire_rule).unwrap_err(),
        PolicyDocumentError::UnknownId
    );
}

#[test]
fn strict_json_integer_abnf_and_type_boundaries() {
    // UTF-8 BOM, invalid UTF-8, trailing tokens -> InvalidJson.
    let valid = br#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{"mode":"packs","packs":["latin@1"]}}"#;
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(valid);
    assert_eq!(
        ResolvedPolicy::from_json(&with_bom).unwrap_err(),
        PolicyDocumentError::InvalidJson
    );
    assert_eq!(
        ResolvedPolicy::from_json(&[0xFF, 0xFE]).unwrap_err(),
        PolicyDocumentError::InvalidJson
    );
    let mut with_trailing = valid.to_vec();
    with_trailing.extend_from_slice(b" []");
    assert_eq!(
        ResolvedPolicy::from_json(&with_trailing).unwrap_err(),
        PolicyDocumentError::InvalidJson
    );

    // Top-level non-object valid JSON -> WrongType.
    for top in ["[]", "null", "true", "1", "\"prose@1\""] {
        assert_eq!(
            ResolvedPolicy::from_json_str(top).unwrap_err(),
            PolicyDocumentError::WrongType,
            "top-level {top}"
        );
    }

    // Compact field: null -> WrongType.
    assert_eq!(
        ResolvedPolicy::from_json_str(
            r#"{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":null,"repertoire":{"mode":"packs","packs":["latin@1"]}}"#,
        )
        .unwrap_err(),
        PolicyDocumentError::WrongType
    );

    // Negative zero, signed integers, floats, exponents -> InvalidInteger.
    for bad_int in ["-0", "-1", "0.0", "1e0", "1E+2"] {
        let doc = format!(
            r#"{{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{{"mode":"packs","packs":["latin@1"]}},"limits":{{"bytes":{{"min":{bad_int}}}}}}}"#
        );
        assert_eq!(
            ResolvedPolicy::from_json_str(&doc).unwrap_err(),
            PolicyDocumentError::InvalidInteger,
            "bad int {bad_int}"
        );
    }

    // Exact 2^53 - 1 succeeds; 2^53 fails with IntegerOutOfRange.
    let ok_max = format!(
        r#"{{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{{"mode":"packs","packs":["latin@1"]}},"limits":{{"bytes":{{"max":{MAX_POLICY_INT}}}}}}}"#
    );
    let resolved_max = ResolvedPolicy::from_json_str(&ok_max).unwrap();
    assert_eq!(resolved_max.limits().bytes.max, Some(MAX_POLICY_INT));

    let over_max = format!(
        r#"{{"schema":1,"edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{{"mode":"packs","packs":["latin@1"]}},"limits":{{"bytes":{{"max":{}}}}}}}"#,
        MAX_POLICY_INT + 1
    );
    assert_eq!(
        ResolvedPolicy::from_json_str(&over_max).unwrap_err(),
        PolicyDocumentError::IntegerOutOfRange
    );

    // Unpaired low surrogate and unpaired high surrogate -> InvalidString.
    assert_eq!(
        JcsValue::parse_str(r#""\uDC00""#).unwrap_err(),
        json::JsonError::InvalidString
    );
    assert_eq!(
        JcsValue::parse_str(r#""\uD83Dabc""#).unwrap_err(),
        json::JsonError::InvalidString
    );
    assert_eq!(
        JcsValue::parse_str(r#""\uD83D\u0041""#).unwrap_err(),
        json::JsonError::InvalidString
    );

    // ABNF edge cases for IDs.
    for bad_semantics in ["core@0", "core@01", "other@1", "CORE@1"] {
        let doc = format!(
            r#"{{"schema":1,"semantics":"{bad_semantics}","edition":"u18.0.0-e18.0-cldr49-r1","field":"prose@1","repertoire":{{"mode":"packs","packs":["latin@1"]}}}}"#
        );
        assert_eq!(
            ResolvedPolicy::from_json_str(&doc).unwrap_err(),
            PolicyDocumentError::InvalidId,
            "bad semantics {bad_semantics}"
        );
    }
    for bad_edition in [
        "u18.0.0-e18.0-cldr49-r0",
        "u18.0.0-e18.0-cldr49-r01",
        "u18.0.0-e18.0-cldr049-r1",
        "u18.0-e18.0-cldr49-r1",
        "u18.0.0-e18.0-cldr49.1.2.3-r1",
    ] {
        let doc = format!(
            r#"{{"schema":1,"edition":"{bad_edition}","field":"prose@1","repertoire":{{"mode":"packs","packs":["latin@1"]}}}}"#
        );
        assert_eq!(
            ResolvedPolicy::from_json_str(&doc).unwrap_err(),
            PolicyDocumentError::InvalidId,
            "bad edition {bad_edition}"
        );
    }

    // Empty rules array for unnamed expanded policy is valid.
    let empty_rules_unnamed = r#"{"schema":1,"semantics":"core@1","edition":"u18.0.0-e18.0-cldr49-r1","edition_digest":"6e3bbdb93ab00f3514daef71ea439e0e4411688a1dc2f9a39a3e01a801dc8ded","field":null,"ingress":{"mode":"strict","bom":"text"},"repertoire":{"mode":"unrestricted"},"rules":[]}"#;
    let empty_resolved = ResolvedPolicy::from_json_str(empty_rules_unnamed).unwrap();
    assert!(empty_resolved.rules().is_empty());
    assert_eq!(
        ResolvedPolicy::from_json_str(&empty_resolved.to_canonical_json()).unwrap(),
        empty_resolved
    );
    let _ = Limits::default();
}

#[test]
fn jcs_int_enforces_max_policy_int_at_construction_and_round_trips() {
    assert_eq!(JcsInt::new(0).map(JcsInt::value), Some(0));
    assert_eq!(
        JcsInt::new(MAX_POLICY_INT).map(JcsInt::value),
        Some(MAX_POLICY_INT)
    );
    assert_eq!(JcsInt::new(MAX_POLICY_INT + 1), None);
    assert_eq!(JcsInt::new(u64::MAX), None);

    assert_eq!(
        JcsInt::try_from(MAX_POLICY_INT).map(u64::from),
        Ok(MAX_POLICY_INT)
    );
    assert_eq!(
        JcsInt::try_from(MAX_POLICY_INT + 1),
        Err(json::JsonError::IntegerOutOfRange)
    );
    assert_eq!(
        JcsInt::try_from(u64::MAX),
        Err(json::JsonError::IntegerOutOfRange)
    );

    let max_val = JcsValue::integer(MAX_POLICY_INT).unwrap();
    assert_eq!(max_val.as_u64(), Some(MAX_POLICY_INT));
    let rendered = max_val.to_canonical_string();
    assert_eq!(rendered, MAX_POLICY_INT.to_string());
    assert_eq!(JcsValue::parse_str(&rendered).unwrap(), max_val);

    assert_eq!(
        JcsValue::integer(MAX_POLICY_INT + 1),
        Err(json::JsonError::IntegerOutOfRange)
    );
    assert_eq!(
        JcsValue::integer(u64::MAX),
        Err(json::JsonError::IntegerOutOfRange)
    );
}

#[test]
fn compact_expansion_and_field_rule_mismatch() {
    let v = vectors();
    let policies = v
        .as_object()
        .unwrap()
        .get("policies")
        .unwrap()
        .as_object()
        .unwrap();

    // Compact requests for prose@1 (unrestricted and latin@1) and label@1 (unrestricted and latin@1).
    for (field_name, field_id, rep_json, expected_rep) in [
        (
            "prose@1",
            FieldId::PROSE_V1,
            r#"{"mode":"unrestricted"}"#,
            Repertoire::unrestricted(),
        ),
        (
            "prose@1",
            FieldId::PROSE_V1,
            r#"{"mode":"packs","packs":["latin@1"]}"#,
            Repertoire::packs(PackId::LATIN_V1.into()),
        ),
        (
            "label@1",
            FieldId::LABEL_V1,
            r#"{"mode":"unrestricted"}"#,
            Repertoire::unrestricted(),
        ),
        (
            "label@1",
            FieldId::LABEL_V1,
            r#"{"mode":"packs","packs":["latin@1"]}"#,
            Repertoire::packs(PackId::LATIN_V1.into()),
        ),
    ] {
        let compact = format!(
            r#"{{"schema":1,"edition":"{}","field":"{field_name}","repertoire":{rep_json}}}"#,
            Edition::U18_0_2026.id(),
        );
        let resolved = ResolvedPolicy::from_json_str(&compact).unwrap();
        assert_eq!(resolved.field_id(), Some(field_id));
        assert_eq!(resolved.repertoire(), &expected_rep);
        assert_eq!(
            resolved.rules(),
            ResolvedPolicy::field_definition_rules(field_id)
        );
        let canonical = resolved.to_canonical_json();
        let profile = Profile::from_policy_doc(canonical.as_bytes()).unwrap();
        assert_eq!(profile.field_id(), Some(field_id));
        assert_eq!(profile.effective_policy().unwrap(), canonical);
    }

    // Expanded prose@1 / label@1 rule mismatches return FieldRuleMismatch.
    let prose_base = policies
        .get("prose@1")
        .unwrap()
        .as_object()
        .unwrap()
        .get("expanded")
        .unwrap()
        .clone();
    let label_base = policies
        .get("label@1")
        .unwrap()
        .as_object()
        .unwrap()
        .get("expanded")
        .unwrap()
        .clone();

    let prose_missing_rule = mutate_object(prose_base.clone(), |e| {
        let rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| {
                r.as_object().unwrap().get("id").unwrap().as_str().unwrap()
                    != "nonstandard-separators@1"
            })
            .cloned()
            .collect();
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&prose_missing_rule).unwrap_err(),
        PolicyDocumentError::FieldRuleMismatch
    );

    let prose_wrong_rule = mutate_object(prose_base, |e| {
        let rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                if r.as_object().unwrap().get("id").unwrap().as_str().unwrap()
                    == "controls-except-lf@1"
                {
                    mutate_object(r.clone(), |re| {
                        set_key(
                            re,
                            "id",
                            JcsValue::String("controls-except-tab-lf@1".into()),
                        );
                    })
                } else {
                    r.clone()
                }
            })
            .collect();
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&prose_wrong_rule).unwrap_err(),
        PolicyDocumentError::FieldRuleMismatch
    );

    let label_missing_blank = mutate_object(label_base, |e| {
        let rules = e
            .iter()
            .find(|(k, _)| k == "rules")
            .unwrap()
            .1
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r.as_object().unwrap().get("id").unwrap().as_str().unwrap() != "blank@1")
            .cloned()
            .collect();
        set_key(e, "rules", JcsValue::Array(rules));
    });
    assert_eq!(
        parse_policy_from_jcs(&label_missing_blank).unwrap_err(),
        PolicyDocumentError::FieldRuleMismatch
    );
}
