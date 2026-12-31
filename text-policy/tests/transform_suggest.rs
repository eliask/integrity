//! `suggest_cleaning`: what a refusal suggests doing, decided once for the command, the debugger
//! and any other client. Each operation is checked against every occurrence in the text, not
//! only the violations a refusal keeps, and the proposal is tried under the policy.
#![cfg(all(feature = "edition-u18", feature = "emoji-data"))]
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use text_policy::transform::{
    Manual, Operation, Recipe, Selector, Suggestion, Trial, clean, suggest_cleaning,
};
use text_policy::{
    Action, Admission, BomMode, Edition, Input, Options, PackId, PackSet, Policy, PolicyBuilder,
    PresetId, Refused, Repertoire, RuleId,
};

const EDITION: Edition = Edition::U18;

fn preset(preset: PresetId) -> Policy {
    PolicyBuilder::new(EDITION).preset(preset).build().unwrap()
}

fn refusal(policy: &Policy, text: &str) -> Refused {
    match policy
        .admit(text, &Options::for_max_input(1 << 20))
        .unwrap()
    {
        Admission::Refuse(refused) => refused,
        Admission::Pass(accepted) => panic!("accepted {:?}", accepted.as_str()),
    }
}

fn suggest(policy: &Policy, text: &str) -> Suggestion {
    let refused = refusal(policy, text);
    suggest_cleaning(
        policy,
        text,
        &refused,
        None,
        &Options::for_max_input(1 << 20),
    )
    .unwrap()
}

fn scalars(list: &[char]) -> Selector {
    Selector::scalars(list.iter().copied()).unwrap()
}

/// A control inside a line, which may have stood for a character, becomes a space and is named
/// with where it is and what it often stands for; one at the start of a line goes.
#[test]
fn a_control_inside_a_line_becomes_a_space_and_one_at_a_line_start_goes() {
    let text = "Results\nThe system was tuned [1\u{3} and the effect was small.\n\u{C}Page 2\n";
    let suggestion = suggest(&preset(PresetId::PROSE), text);
    assert_eq!(
        suggestion.added(),
        [
            Operation::Remove(scalars(&['\u{C}'])),
            Operation::Replace(scalars(&['\u{3}']), " ".into()),
        ]
    );
    let [found] = suggestion.in_line() else {
        panic!("{:?}", suggestion.in_line());
    };
    assert_eq!(found.scalar(), '\u{3}');
    assert_eq!(
        &text[..found.first().start],
        "Results\nThe system was tuned [1"
    );
    assert_eq!((found.count(), found.example()), (1, Some(']')));
    assert_eq!(*suggestion.trial(), Trial::Accepted);
    assert!(suggestion.ingress().is_none() && suggestion.manual().is_empty());
}

/// A refusal keeps its first 64 violations, but a selector takes every occurrence: a form feed
/// that starts 70 lines and stands once inside a word is replaced with a space everywhere, never
/// deleted, and what the refusal did not keep, a control and a direction override after the
/// 64th violation, is found by trying the proposal and added.
#[test]
fn every_occurrence_counts_not_only_the_violations_a_refusal_keeps() {
    let mut text: String = (0..70).map(|i| format!("\u{C}Page {i}\n")).collect();
    text.push_str("see [3\u{3} and the e\u{C}ffect\nhidden \u{202E} override\n");
    let policy = preset(PresetId::PROSE);
    let refused = refusal(&policy, &text);
    assert!(refused.is_truncated());
    assert!(
        refused
            .violations()
            .iter()
            .all(|v| v.reason().kind().and_then(|k| k.scalar()) == Some('\u{C}'))
    );
    let suggestion = suggest(&policy, &text);
    assert_eq!(
        suggestion.added(),
        [
            Operation::Remove(Selector::DirectionControls),
            Operation::Replace(scalars(&['\u{3}']), " ".into()),
            Operation::Replace(scalars(&['\u{C}']), " ".into()),
        ]
    );
    let found: Vec<(char, usize)> = suggestion
        .in_line()
        .iter()
        .map(|found| (found.scalar(), found.count()))
        .collect();
    assert_eq!(found, [('\u{3}', 1), ('\u{C}', 1)]);
    assert_eq!(*suggestion.trial(), Trial::Accepted);
    // The recipe the suggestion tried is the one a client runs, and the policy accepts its text.
    let recipe = suggestion.recipe().unwrap();
    let cleaned = clean(
        recipe,
        &policy,
        text.as_str(),
        &Options::for_max_input(1 << 20),
    )
    .unwrap();
    assert!(cleaned.accepted().is_some());
}

/// A leading U+FEFF of a file's bytes is its encoding signature: the suggestion reads it as one,
/// with no operation, unless it stands before `#!`, where the file must be saved without it. In a
/// string, such as copied text, it is an invisible character like any other.
#[test]
fn a_leading_byte_order_mark_is_read_as_the_signature_except_before_a_shebang() {
    let policy = preset(PresetId::SOURCE)
        .into_builder()
        .bom(BomMode::Text)
        .build()
        .unwrap();
    let options = Options::for_max_input(4096);
    let suggest_bytes = |text: &str| {
        let bytes = text.as_bytes();
        let refused = match policy.admit(Input::Utf8Bytes(bytes), &options).unwrap() {
            Admission::Refuse(refused) => refused,
            Admission::Pass(_) => panic!("accepted"),
        };
        suggest_cleaning(&policy, Input::Utf8Bytes(bytes), &refused, None, &options).unwrap()
    };
    let csv = "\u{FEFF}Name,Score\r\nAda,10\r\n";
    let suggestion = suggest_bytes(csv);
    assert_eq!(suggestion.ingress(), Some(BomMode::StripEncodedSignature));
    assert!(suggestion.recipe().is_none(), "{:?}", suggestion.added());
    assert_eq!(*suggestion.trial(), Trial::Accepted);

    let suggestion = suggest_bytes("\u{FEFF}#!/bin/sh\necho hi\n");
    assert_eq!(suggestion.ingress(), None);
    assert_eq!(suggestion.manual(), [Manual::SignatureBeforeShebang]);
    assert!(suggestion.recipe().is_none(), "{:?}", suggestion.added());

    let suggestion = suggest(&policy, csv);
    assert_eq!(suggestion.ingress(), None);
    assert_eq!(
        suggestion.added(),
        [Operation::Remove(Selector::UnexpectedInvisibles)]
    );
}

/// A refused direction mark gets no removal: a person checks the reading and chooses the repair
/// on purpose, or permits marks where the policy repairs nothing.
#[test]
fn a_refused_direction_mark_is_for_a_person_to_judge() {
    let name = "\u{05D3}\u{05D5}\u{200F}\u{05D3}";
    let suggestion = suggest(&preset(PresetId::LABEL), name);
    assert_eq!(
        suggestion.manual(),
        [Manual::DirectionMarks {
            action: Action::Repair
        }]
    );
    assert!(suggestion.recipe().is_none());
    let source = preset(PresetId::SOURCE);
    let suggestion = suggest(&source, &format!("let s = \"{name}\";\n"));
    assert_eq!(
        suggestion.manual(),
        [Manual::DirectionMarks {
            action: Action::Permit
        }]
    );
    assert!(
        suggestion
            .added()
            .iter()
            .all(|operation| !matches!(operation, Operation::Remove(Selector::DirectionMarks)))
    );
}

/// A ligature the policy refuses is spelled as letters, and the suggestion says so; one the
/// policy admits is left alone.
#[test]
fn a_refused_ligature_is_spelled_as_letters() {
    let policy = preset(PresetId::PROSE)
        .into_builder()
        .repertoire(Repertoire::packs(PackSet::single(PackId::CYRILLIC_TEXT)))
        .build()
        .unwrap();
    let suggestion = suggest(&policy, "\u{0434}\u{FB02}\u{0434}\u{3}x");
    assert_eq!(suggestion.spelled(), ['\u{FB02}']);
    assert!(
        suggestion
            .added()
            .contains(&Operation::Replace(scalars(&['\u{FB02}']), "fl".into()))
    );
    let suggestion = suggest(&preset(PresetId::PROSE), "\u{FB02}ow\u{3}x");
    assert!(suggestion.spelled().is_empty());
}

/// An acute accent a pack refuses gets the repair the policy can make itself where it stands
/// between two letters, typed for an apostrophe; where none does, nothing is suggested, since
/// elsewhere it is the accent itself.
#[test]
fn a_refused_accent_between_letters_gets_the_apostrophe_repair() {
    let latin = preset(PresetId::PROSE)
        .into_builder()
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .build()
        .unwrap();
    let suggestion = suggest(&latin, "don\u{00B4}t");
    assert_eq!(suggestion.repairs(), [RuleId::APOSTROPHE_VARIANTS]);
    assert!(suggestion.recipe().is_none() && suggestion.added().is_empty());
    assert_eq!(*suggestion.trial(), Trial::Accepted);
    // The repair leaves the accent at a word start, which the pack still refuses.
    let suggestion = suggest(&latin, "don\u{00B4}t \u{00B4}a");
    assert_eq!(suggestion.repairs(), [RuleId::APOSTROPHE_VARIANTS]);
    assert!(matches!(suggestion.trial(), Trial::Refused(_)));
    let suggestion = suggest(&latin, "\u{00B4}a a \u{00B4}");
    assert!(suggestion.repairs().is_empty() && suggestion.is_empty());
    // A policy that refuses the rule itself gets the repair too.
    let rejecting = preset(PresetId::LABEL)
        .into_builder()
        .action(RuleId::APOSTROPHE_VARIANTS, Action::Reject)
        .build()
        .unwrap();
    let suggestion = suggest(&rejecting, "it\u{00B4}s");
    assert_eq!(suggestion.repairs(), [RuleId::APOSTROPHE_VARIANTS]);
    assert_eq!(*suggestion.trial(), Trial::Accepted);
}

/// A vertical or small form of punctuation a pack refuses folds to the punctuation the pack
/// admits; a form whose fold the pack refuses too is left to the refusal.
#[test]
fn a_refused_vertical_or_small_form_gets_fold_width() {
    let east_asian = preset(PresetId::PROSE)
        .into_builder()
        .repertoire(Repertoire::packs(PackSet::single(PackId::EAST_ASIAN_TEXT)))
        .build()
        .unwrap();
    let suggestion = suggest(&east_asian, "\u{FE35}\u{5C71}\u{7530}\u{FE36}\u{FE50}");
    assert_eq!(suggestion.added(), [Operation::FoldWidth]);
    assert_eq!(*suggestion.trial(), Trial::Accepted);
    let latin = preset(PresetId::PROSE)
        .into_builder()
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .build()
        .unwrap();
    // Halfwidth katakana folds to katakana, which latin-text refuses as well.
    let suggestion = suggest(&latin, "a\u{FF76}");
    assert!(suggestion.added().is_empty(), "{:?}", suggestion.added());
}

/// Past the caps the suggestion cannot check every occurrence, so it proposes nothing and says
/// why, rather than a deletion it could not check.
#[test]
fn past_the_caps_nothing_destructive_is_suggested() {
    let policy = preset(PresetId::PROSE);
    let text = format!("{}\u{3}x\n", "a".repeat(100));
    let refused = refusal(&policy, &text);
    let suggestion = suggest_cleaning(
        &policy,
        text.as_str(),
        &refused,
        None,
        &Options::for_max_input(16),
    )
    .unwrap();
    assert!(matches!(suggestion.trial(), Trial::Unchecked(_)));
    assert!(suggestion.recipe().is_none() && suggestion.added().is_empty());
}

/// After a cleaning the policy refused, the suggestion keeps the reader's operations first and
/// adds its own, and suggests nothing when it would add nothing.
#[test]
fn after_a_refused_cleaning_the_suggestion_adds_to_the_recipe() {
    let policy = preset(PresetId::LABEL);
    let text = "Ada  Lovelace\u{3}x";
    let options = Options::for_max_input(4096);
    let prior = Recipe::new(EDITION, vec![Operation::CollapseSpaces]).unwrap();
    let cleaned = clean(&prior, &policy, text, &options).unwrap();
    let still = cleaned.refused().unwrap();
    let suggestion = suggest_cleaning(&policy, text, still, Some(&prior), &options).unwrap();
    assert_eq!(
        suggestion.recipe().unwrap().operations(),
        [
            Operation::CollapseSpaces,
            Operation::Replace(scalars(&['\u{3}']), " ".into()),
        ]
    );
    assert_eq!(
        suggestion.added(),
        [Operation::Replace(scalars(&['\u{3}']), " ".into())]
    );
    assert_eq!(*suggestion.trial(), Trial::Accepted);

    // A word in another writing system has no operation: nothing to add.
    let latin = policy
        .clone()
        .into_builder()
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .build()
        .unwrap();
    let cleaned = clean(&prior, &latin, "\u{0434}a  b", &options).unwrap();
    let suggestion = suggest_cleaning(
        &latin,
        "\u{0434}a  b",
        cleaned.refused().unwrap(),
        Some(&prior),
        &options,
    )
    .unwrap();
    assert!(suggestion.is_empty());
    assert_eq!(*suggestion.trial(), Trial::Nothing);
}

/// What a proposal cannot fix is what trying it still refuses, named by the refusal it gives.
#[test]
fn what_no_operation_fixes_is_left_in_the_trial() {
    let policy = preset(PresetId::LABEL)
        .into_builder()
        .repertoire(Repertoire::packs(PackSet::single(PackId::LATIN_TEXT)))
        .build()
        .unwrap();
    let suggestion = suggest(&policy, "\u{05D3}\u{05D5}\u{202E}x");
    assert_eq!(
        suggestion.added(),
        [Operation::Remove(Selector::DirectionControls)]
    );
    let Trial::Refused(still) = suggestion.trial() else {
        panic!("{:?}", suggestion.trial());
    };
    // The word in another writing system is left, and the direction control is gone.
    let left: Vec<_> = still.counts().map(|(subject, _)| subject).collect();
    assert!(left.contains(&text_policy::Subject::Repertoire), "{left:?}");
    assert!(
        !left.contains(&text_policy::Subject::Rule(RuleId::DIRECTION_OVERRIDES)),
        "{left:?}"
    );
}

/// The example in cleaning.md, as written there.
fn paste(pasted: &str) -> Result<(), Box<dyn std::error::Error>> {
    let policy = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .build()?;
    let options = Options::for_max_input(64 * 1024);
    let Admission::Refuse(refused) = policy.admit(pasted, &options)? else {
        return Ok(());
    };
    let suggestion = suggest_cleaning(&policy, pasted, &refused, None, &options)?;
    for found in suggestion.in_line() {
        // Show the author each control that may have stood for a character, and where.
        println!(
            "U+{:04X} at byte {}",
            u32::from(found.scalar()),
            found.first().start
        );
    }
    if let (Some(recipe), Trial::Accepted) = (suggestion.recipe(), suggestion.trial()) {
        // A suggestion grants nothing: only the admission of the cleaned text gives accepted text.
        let cleaned = clean(recipe, &policy, pasted, &options)?;
        println!("{:?}", cleaned.accepted().map(|accepted| accepted.as_str()));
    }
    Ok(())
}

#[test]
fn the_guide_example_runs() {
    paste("see [1\u{3} and\n").unwrap();
    paste("plain text\n").unwrap();
}

/// A byte-order mark inside the text is a case for a person: an old no-break space or the
/// signature of a joined file. The recipe for another invisible character leaves every one, also
/// past the violations a refusal keeps, and the scalar selector removes them on request.
#[test]
fn a_byte_order_mark_inside_the_text_is_a_manual_case_that_no_selector_removes() {
    let prose = preset(PresetId::PROSE);
    let source = preset(PresetId::SOURCE);
    for (policy, text) in [
        (&prose, "a\u{FEFF}b".to_owned()),
        (&source, "pay\u{200C}pal c\u{FEFF}d".to_owned()),
        // 70 refused zero-width non-joiners, more than a refusal keeps, then the mark.
        (&source, format!("{}x\u{FEFF}y", "a\u{200C}b ".repeat(70))),
        (&prose, format!("{}x\u{FEFF}y", "a\u{2063}b ".repeat(70))),
    ] {
        let suggestion = suggest(policy, &text);
        assert_eq!(
            suggestion.manual(),
            [Manual::ByteOrderMarkInText],
            "{text:?}"
        );
        let marks = text.matches('\u{FEFF}').count();
        if let Some(recipe) = suggestion.recipe() {
            assert!(
                !suggestion
                    .added()
                    .iter()
                    .any(|operation| matches!(operation, Operation::Remove(Selector::Scalars(s)) if s.contains(&'\u{FEFF}'))),
                "{text:?}"
            );
            let cleaned = clean(
                recipe,
                policy,
                text.as_str(),
                &Options::for_max_input(1 << 20),
            )
            .unwrap();
            assert_eq!(
                cleaned.transformed().as_str().matches('\u{FEFF}').count(),
                marks,
                "{text:?}"
            );
            let Trial::Refused(still) = suggestion.trial() else {
                panic!("{text:?}: {:?}", suggestion.trial());
            };
            assert!(
                still
                    .violations()
                    .iter()
                    .all(|v| v.reason().kind().and_then(|k| k.scalar()) == Some('\u{FEFF}')),
                "{text:?}"
            );
        }
        // The explicit request removes them.
        let explicit =
            Recipe::new(EDITION, vec![Operation::Remove(scalars(&['\u{FEFF}']))]).unwrap();
        let cleaned = clean(
            &explicit,
            policy,
            text.as_str(),
            &Options::for_max_input(1 << 20),
        )
        .unwrap();
        assert!(
            !cleaned.transformed().as_str().contains('\u{FEFF}'),
            "{text:?}"
        );
    }
    // The selector itself leaves a U+FEFF inside the text and removes one that starts it.
    let recipe = Recipe::new(
        EDITION,
        vec![Operation::Remove(
            Selector::from_name("unexpected-invisibles").unwrap(),
        )],
    )
    .unwrap();
    let cleaned = clean(
        &recipe,
        &prose,
        "\u{FEFF}a\u{200B}\u{FEFF}b",
        &Options::for_max_input(1 << 20),
    )
    .unwrap();
    assert_eq!(cleaned.transformed().as_str(), "a\u{FEFF}b");
}

/// A joiner or zero-width space in a spelling whose purpose is unresolved, such as a non-joiner
/// after a Malayalam chillu, is refused and never removed: not by the preset's repairs and not by
/// the suggestion's recipe, even when the recipe removes another invisible character and the
/// spellings are past the violations a refusal keeps.
#[test]
fn unresolved_spellings_are_manual_cases_that_no_selector_removes() {
    let pair = "\u{0CB8}\u{0CCD}\u{200D}\u{200C}\u{0C97} ";
    let telugu = "\u{0C38}\u{0C4D}\u{200B}\u{0C32}\u{0C4B} ";
    let chillu = "\u{0D2E}\u{0D41}\u{0D24}\u{0D7D}\u{200C} ";
    let olck = "\u{1C60}\u{1C5A}\u{200C} ";
    let sinhala = "\u{0DB1}\u{0DD0}\u{200C}\u{200C}\u{0D9F}\u{0DD9} ";
    let all = [pair, telugu, chillu, olck, sinhala].concat();
    for policy in [
        preset(PresetId::PROSE),
        preset(PresetId::LABEL),
        preset(PresetId::SOURCE),
    ] {
        for text in [
            all.clone(),
            // With an unrelated invisible the recipe removes, and 70 copies, past the 64 kept.
            format!("pay\u{200B}pal {}", chillu.repeat(70)),
            format!("{}pay\u{2063}pal", all.repeat(12)),
        ] {
            let refused = refusal(&policy, &text);
            assert!(
                refused.violations().iter().any(|v| v
                    .reason()
                    .kind()
                    .is_some_and(|k| k.is_unresolved_spelling())),
                "{text:?}"
            );
            let suggestion = suggest(&policy, &text);
            assert!(
                suggestion.manual().contains(&Manual::UnresolvedSpelling),
                "{text:?}: {:?}",
                suggestion.manual()
            );
            let controls = |s: &str| {
                s.chars()
                    .filter(|c| matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}'))
                    .count()
            };
            let kept = controls(&text) - text.matches("pay\u{200B}pal").count();
            if let Some(recipe) = suggestion.recipe() {
                let cleaned = clean(
                    recipe,
                    &policy,
                    text.as_str(),
                    &Options::for_max_input(1 << 20),
                )
                .unwrap();
                assert_eq!(controls(cleaned.transformed().as_str()), kept, "{text:?}");
                assert!(matches!(suggestion.trial(), Trial::Refused(_)), "{text:?}");
            }
        }
    }
}

/// Under `source`, which repairs nothing, suggested cleaning removes a non-joiner after a virama
/// at the end of a word, as `prose` and `label` do, through the selector that leaves the
/// unresolved spellings: beside all five of them it takes only the word-final ones, also past the
/// 64 places a refusal keeps, and the five stay for a person.
#[test]
fn suggested_cleaning_removes_a_word_final_virama_non_joiner_and_nothing_unresolved() {
    let source = preset(PresetId::SOURCE);
    let options = Options::for_max_input(1 << 20);
    let kannada = "\u{0C86}\u{0CAB}\u{0CCD}\u{200C} ";
    let plain = "\u{0C86}\u{0CAB}\u{0CCD} ";
    // Alone, the recipe removes it and the cleaned text passes.
    let text = kannada.repeat(70);
    let suggestion = suggest(&source, &text);
    assert_eq!(
        suggestion.added(),
        [Operation::Remove(Selector::UnexpectedInvisibles)]
    );
    assert!(suggestion.manual().is_empty(), "{:?}", suggestion.manual());
    let cleaned = clean(
        suggestion.recipe().unwrap(),
        &source,
        text.as_str(),
        &options,
    )
    .unwrap();
    assert_eq!(cleaned.transformed().as_str(), plain.repeat(70));
    assert!(matches!(suggestion.trial(), Trial::Accepted));
    // Beside the five unresolved spellings, only the word-final ones go.
    let unresolved = [
        "\u{0CB8}\u{0CCD}\u{200D}\u{200C}\u{0C97} ",
        "\u{0C38}\u{0C4D}\u{200B}\u{0C32}\u{0C4B} ",
        "\u{0D2E}\u{0D41}\u{0D24}\u{0D7D}\u{200C} ",
        "\u{1C60}\u{1C5A}\u{200C} ",
        "\u{0DB1}\u{0DD0}\u{200C}\u{200C}\u{0D9F}\u{0DD9} ",
    ]
    .concat();
    let text = format!("{}{unresolved}", kannada.repeat(70));
    let suggestion = suggest(&source, &text);
    assert!(suggestion.manual().contains(&Manual::UnresolvedSpelling));
    let cleaned = clean(
        suggestion.recipe().unwrap(),
        &source,
        text.as_str(),
        &options,
    )
    .unwrap();
    assert_eq!(
        cleaned.transformed().as_str(),
        format!("{}{unresolved}", plain.repeat(70))
    );
    assert!(matches!(suggestion.trial(), Trial::Refused(_)));
}

/// A documented joiner survives suggested cleaning: the recipe for another invisible character
/// leaves it, and the cleaned text passes.
#[test]
fn a_documented_indic_joiner_survives_suggested_cleaning() {
    let source = preset(PresetId::SOURCE);
    for spelling in [
        "\u{0930}\u{200D}\u{094D}\u{092F}",
        "\u{0D15}\u{200C}\u{0D4D}\u{0D30}",
        "\u{0997}\u{200D}\u{09C1}\u{09A3}",
        "\u{0905}\u{200D}\u{0945}\u{0932}",
    ] {
        let text = format!("{spelling} pay\u{200B}pal");
        let suggestion = suggest(&source, &text);
        let recipe = suggestion
            .recipe()
            .unwrap_or_else(|| panic!("{text:?}: no recipe for the zero width space"));
        let cleaned = clean(
            recipe,
            &source,
            text.as_str(),
            &Options::for_max_input(1 << 20),
        )
        .unwrap();
        assert_eq!(cleaned.transformed().as_str(), format!("{spelling} paypal"));
        assert_eq!(suggestion.trial(), &Trial::Accepted, "{text:?}");
    }
}

/// A suggestion never changes a character the policy accepts. `source` accepts a form feed
/// alone on its line, a page break, and refuses one beside text; a selector takes every
/// occurrence, so the recipe leaves the form feed to be changed by hand at the refused place,
/// and still fixes the rest. A policy that refuses every form feed still gets the selector.
#[test]
fn a_scalar_the_policy_accepts_elsewhere_is_left_to_a_person() {
    let text = "int a;\n\u{C}\nint b;\n\u{C}\nint c;\n\u{C}x\u{1B}\n";
    let suggestion = suggest(&preset(PresetId::SOURCE), text);
    assert_eq!(
        suggestion.manual(),
        [Manual::AcceptedElsewhere { scalar: '\u{C}' }]
    );
    assert_eq!(
        suggestion.added(),
        [Operation::Remove(scalars(&['\u{1B}']))]
    );
    let every = suggest(&preset(PresetId::PROSE), text);
    assert!(every.manual().is_empty(), "{:?}", every.manual());
    assert_eq!(
        every.added(),
        [Operation::Remove(scalars(&['\u{C}', '\u{1B}']))]
    );
}

#[test]
fn c1_controls_offer_per_code_page_manual_choices_without_auto_repair() {
    let text = "Syst\u{008A}me International d'Unit\u{0082}s\u{0085}\u{009E}";
    let suggestion = suggest(&preset(PresetId::PROSE), text);
    assert!(
        suggestion.recipe().is_none(),
        "C1 controls must not be auto-repaired: {:?}",
        suggestion.added()
    );
    assert!(suggestion.manual().contains(&Manual::C1CodePage));
    let choices = suggestion.code_page_choices();
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0].code_page(), "windows-1252");
    assert_eq!(
        choices[0].mappings(),
        [
            ('\u{0082}', '\u{201A}'),
            ('\u{0085}', '\u{2026}'),
            ('\u{008A}', '\u{0160}'),
            ('\u{009E}', '\u{017E}'),
        ]
    );
    assert_eq!(choices[1].code_page(), "cp850");
    assert_eq!(
        choices[1].mappings(),
        [
            ('\u{0082}', '\u{00E9}'),
            ('\u{0085}', '\u{00E0}'),
            ('\u{008A}', '\u{00E8}'),
            ('\u{009E}', '\u{00D7}'),
        ]
    );

    // Unassigned byte in Windows-1252 (0x8D) is listed as unmapped there and mapped in CP850.
    let gap = suggest(&preset(PresetId::PROSE), "a\u{008D}b");
    assert_eq!(gap.code_page_choices()[0].unmapped(), ['\u{008D}']);
    assert!(gap.code_page_choices()[0].mappings().is_empty());
    assert_eq!(
        gap.code_page_choices()[1].mappings(),
        [('\u{008D}', '\u{00EC}')]
    );
}

#[test]
fn arabic_presentation_forms_under_arabic_script_suggest_nfkc_and_name_the_scalar() {
    use text_policy::{PackId, Repertoire};

    let options = Options::for_max_input(4096);
    for preset_id in [PresetId::PROSE, PresetId::LABEL] {
        let policy = PolicyBuilder::new(Edition::U18)
            .preset(preset_id)
            .repertoire(Repertoire::packs(PackId::ARABIC_SCRIPT.into()))
            .build()
            .unwrap();
        for sample in ["\u{FEE0}", "\u{FEF9}", "\u{FE8D}\u{FEDF}"] {
            let Admission::Refuse(refused) = policy.admit(sample, &options).unwrap() else {
                panic!("{preset_id} unexpectedly passed {sample:?}");
            };
            let findings = refused.findings(Edition::U18);
            assert!(
                findings.get(0).unwrap().name().is_some(),
                "expected scalar name for {sample:?}"
            );
            let suggestion = suggest_cleaning(&policy, sample, &refused, None, &options).unwrap();
            assert_eq!(
                suggestion.added(),
                [Operation::Nfkc],
                "{preset_id} {sample:?}"
            );
            assert_eq!(
                suggestion.trial(),
                &Trial::Accepted,
                "{preset_id} {sample:?}"
            );
        }
    }

    // Without arabic-script, an Arabic Presentation Form does not blindly suggest NFKC.
    let latin = PolicyBuilder::new(Edition::U18)
        .preset(PresetId::PROSE)
        .repertoire(Repertoire::packs(PackId::LATIN_TEXT.into()))
        .build()
        .unwrap();
    let Admission::Refuse(refused) = latin.admit("\u{FEE0}", &options).unwrap() else {
        panic!("latin unexpectedly passed U+FEE0");
    };
    let suggestion = suggest_cleaning(&latin, "\u{FEE0}", &refused, None, &options).unwrap();
    assert!(
        !suggestion.added().contains(&Operation::Nfkc),
        "latin should not suggest NFKC for Arabic presentation form: {:?}",
        suggestion.added()
    );
}
