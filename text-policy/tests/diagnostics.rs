//! The experimental findings view, the checks a refusal leaves unrun, and the shared catalogue's
//! text for them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use text_policy::{
    Action, Admission, Check, Edition, Input, LimitBounds, Location, OperationError, Options,
    PackId, Policy, PolicyBuilder, PresetId, Reason, Refused, Repertoire, Resource, RuleId, Unit,
    catalogue,
};

fn edition() -> Edition {
    Edition::from_id("u18.0.0-e18.0-cldr49-r1").unwrap()
}

fn refuse(policy: &Policy, text: &str) -> Refused {
    match policy
        .admit(
            Input::Utf8Bytes(text.as_bytes()),
            &Options::for_max_input(1 << 16),
        )
        .unwrap()
    {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("{text:?} passed as {:?}", accepted.as_str()),
    }
}

fn username() -> Policy {
    PolicyBuilder::new(edition())
        .preset(PresetId::LABEL_V1)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT_V1.into()))
        .action(RuleId::PASTE_DEBRIS_V1, Action::Reject)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(3),
                max: Some(20),
            },
        )
        .build()
        .unwrap()
}

#[test]
fn one_character_found_by_three_reasons_is_one_finding() {
    let policy = username();
    let refused = refuse(&policy, "Al\u{200B}ice");
    assert_eq!(refused.total(), 3);
    let findings = refused.findings(&policy);
    assert_eq!(findings.len(), 1);
    let finding = findings.get(0).unwrap();
    assert_eq!(finding.location(), Location::Exact(2..5));
    assert_eq!(finding.scalar(), Some('\u{200B}'));
    assert_eq!(finding.name().as_deref(), Some("ZERO WIDTH SPACE"));
    let ids: Vec<_> = finding.reasons().map(catalogue::reason_id).collect();
    assert_eq!(
        ids,
        [
            "invisibles@1",
            "paste-debris@1",
            "repertoire:outside_repertoire"
        ]
    );
    assert_eq!(
        finding.explanation().unwrap().next_step,
        catalogue::rule(RuleId::INVISIBLES_V1).next_step
    );
}

#[test]
fn a_candidate_refusal_says_the_length_limits_were_not_checked() {
    let policy = username();
    let refused = refuse(&policy, &format!("{}\u{200B}", "x".repeat(30)));
    let not_run: Vec<_> = refused.checks_not_run(&policy).iter().collect();
    // label@1 normalizes to NFC, which runs after the candidate check.
    assert_eq!(not_run, [Check::Normalization, Check::Limits]);
    assert_eq!(catalogue::check(Check::Limits).title, "Length limits");
    // An output refusal ran everything.
    let refused = refuse(&policy, "ab");
    assert!(refused.checks_not_run(&policy).is_empty());
    let finding = refused.findings(&policy).get(0).unwrap();
    assert_eq!(finding.location(), Location::WholeField);
    assert_eq!(finding.scalar(), None);
    assert_eq!(finding.explanation().unwrap().id, "limit:min");
}

#[test]
fn an_ingress_refusal_leaves_every_check_of_the_policy_unrun() {
    let policy = username();
    let refused = match policy
        .admit(Input::Utf8Bytes(b"a\xFFb"), &Options::for_max_input(64))
        .unwrap()
    {
        Admission::Refuse(refused) => refused,
        Admission::Pass(_) => panic!("invalid UTF-8 passed"),
    };
    let not_run: Vec<_> = refused.checks_not_run(&policy).iter().collect();
    assert_eq!(not_run, Check::ALL);
    let finding = refused.findings(&policy).get(0).unwrap();
    assert_eq!(
        finding.explanation().unwrap().id,
        "invalid_encoding:invalid_utf8"
    );
    // A policy with nothing after decoding leaves nothing unrun.
    let any = PolicyBuilder::new(edition()).build().unwrap();
    let refused = match any
        .admit(Input::Utf8Bytes(b"\xFF"), &Options::for_max_input(64))
        .unwrap()
    {
        Admission::Refuse(refused) => refused,
        Admission::Pass(_) => panic!("invalid UTF-8 passed"),
    };
    assert!(refused.checks_not_run(&any).is_empty());
}

#[test]
fn locations_shared_by_two_rules_count_once() {
    let policy = PolicyBuilder::new(edition())
        .preset(PresetId::PROSE_V1)
        .build()
        .unwrap();
    let refused = refuse(&policy, &"\u{202E}".repeat(500));
    assert_eq!(refused.total(), 1000);
    assert!(refused.is_truncated());
    let findings = refused.findings(&policy);
    // 64 kept violations, two per override.
    assert_eq!(findings.len(), 32);
    assert!(findings.is_truncated());
    for finding in findings.iter() {
        let ids: Vec<_> = finding.reasons().map(catalogue::reason_id).collect();
        assert_eq!(ids, ["bidi-controls@1", "invisibles@1"]);
        assert_eq!(finding.secondary().count(), 1);
    }
}

#[test]
fn a_grapheme_conflict_names_the_character_whose_removal_causes_it() {
    // prose@1 deletes U+200B, which would attach the accent to the e.
    let policy = PolicyBuilder::new(edition())
        .preset(PresetId::PROSE_V1)
        .build()
        .unwrap();
    let refused = refuse(&policy, "e\u{200B}\u{0301}");
    let findings = refused.findings(&policy);
    assert_eq!(findings.len(), 1);
    let finding = findings.get(0).unwrap();
    assert!(matches!(
        finding.primary(),
        Some(Reason::RepairConflict {
            id: RuleId::PASTE_DEBRIS_V1,
            ..
        })
    ));
    let (scalar, at) = finding.edited().expect("the edited character");
    assert_eq!(scalar, '\u{200B}');
    assert_eq!(at, Location::Exact(1..4));
    assert_eq!(finding.scalar(), Some('\u{200B}'));
    assert_eq!(finding.name().as_deref(), Some("ZERO WIDTH SPACE"));
    // The location still gives the neighbors whose clusters would change.
    let Location::Disjoint(neighbors) = finding.location() else {
        panic!("expected the two neighbors, got {:?}", finding.location());
    };
    assert_eq!(neighbors.iter().collect::<Vec<_>>(), [0..1, 4..6]);
    assert_eq!(
        finding.explanation().unwrap().id,
        "repair_conflict:changes_grapheme_segmentation"
    );
}

#[test]
fn a_cap_failure_names_its_resource_and_maximum() {
    let policy = username();
    let error = policy
        .admit(Input::Utf8Bytes(&[b'x'; 100]), &Options::for_max_input(64))
        .unwrap_err();
    assert_eq!(error, OperationError::InputTooLarge { limit: 64 });
    let failure = error.resource_failure().unwrap();
    assert_eq!(failure.resource, Resource::Input);
    assert_eq!((failure.limit, failure.at_least), (64, 65));
    assert_eq!(catalogue::resource(failure.resource).id, "resource:input");
    assert_eq!(OperationError::AllocationFailed.resource_failure(), None);
}

#[test]
fn the_catalogue_json_lists_every_entry() {
    let mut json = String::new();
    catalogue::write_json(&mut json).unwrap();
    for needle in [
        "\"checks\":[{\"explanation\":",
        "\"editions\":[{\"digest\":",
        "\"id\":\"latin-text@1\"",
        "\"rules\":{\"bidi-controls@1\":\"reject\"",
        "\"id\":\"limit:max\"",
        "\"class\":1,\"explanation\":",
        "{\"can_repair\":false,\"content_label\":\"Hidden tag text\"",
        "\"id\":\"utf16\"",
    ] {
        assert!(json.contains(needle), "{needle} missing from {json}");
    }
}

#[test]
fn a_policy_without_repairs_sizes_output_from_the_decoded_input() {
    let rejecting = PolicyBuilder::new(edition())
        .action(RuleId::BIDI_CONTROLS_V1, Action::Reject)
        .build()
        .unwrap();
    let options = rejecting.options_for_input(4096);
    assert_eq!(options.input_bytes(), 4096);
    assert_eq!(options.output_bytes(), 6144);
    assert_eq!(
        options.storage_bytes(),
        Options::for_max_input(4096).storage_bytes()
    );
    // The densest UTF-16 input, three UTF-8 bytes per unit, fits.
    let units: Vec<u8> = "\u{FFFD}"
        .repeat(2048)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(units.len(), 4096);
    assert!(matches!(
        rejecting.admit(Input::Utf16LeBytes(&units), &options),
        Ok(Admission::Pass(_))
    ));
    // A policy that repairs keeps the general caps.
    let repairing = PolicyBuilder::new(edition())
        .preset(PresetId::PROSE_V1)
        .build()
        .unwrap();
    assert_eq!(
        repairing.options_for_input(4096),
        Options::for_max_input(4096)
    );
}

/// The example in docs/design.md, "Tell the person what to do".
#[test]
fn the_design_guide_example_runs() {
    let name = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::LABEL_V1)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: Some(1),
                max: Some(20),
            },
        )
        .build()
        .unwrap();
    let typed = "Al\u{202E}ice and a long tail of text";
    let Admission::Refuse(refused) = name.admit(typed, &name.options_for_input(1024)).unwrap()
    else {
        panic!("label@1 refuses U+202E");
    };
    let findings = refused.findings(&name);
    assert_eq!(findings.len(), 1);
    let finding = findings.get(0).unwrap();
    assert_eq!(finding.location(), Location::Exact(2..5));
    assert_eq!(finding.name().as_deref(), Some("RIGHT-TO-LEFT OVERRIDE"));
    let explanation = finding.explanation().unwrap();
    assert!(
        explanation
            .next_step
            .starts_with("Remove the direction control.")
    );
    assert!(findings.checks_not_run().contains(Check::Limits));
    assert!(
        catalogue::check(Check::Limits)
            .explanation
            .starts_with("The text was not checked against")
    );
}
