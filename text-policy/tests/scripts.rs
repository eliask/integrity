//! `Inspection::scripts`: which writing systems a text uses, by `Script_Extensions` value.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

use text_policy::inspection::{
    FeatureSelection, Inspection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{Edition, EncodingErrorKind, Input, OperationError, Options, Resource};

const EDITION: Edition = Edition::U18_0_2026;

const OPTIONS: Options = Options::for_max_input(1 << 16);

/// Scalar properties and scripts, with no matcher.
const REQUEST: InspectionRequest = InspectionRequest {
    features: FeatureSelection::PROPERTIES,
    ..InspectionRequest::new(EDITION)
};

fn inspection(input: &str) -> Inspection {
    match inspect(input, &REQUEST, &OPTIONS).unwrap() {
        InspectionOutcome::Complete(inspection) => inspection,
        other @ InspectionOutcome::InvalidEncoding(_) => panic!("{input:?}: {other:?}"),
    }
}

/// `(script codes of one value, scalars)`, in inspection order.
fn counts(input: &str) -> Vec<(Vec<&'static str>, u64)> {
    inspection(input)
        .scripts()
        .iter()
        .map(|count| {
            let codes = count.scripts().iter().map(|script| script.code()).collect();
            (codes, count.scalars())
        })
        .collect()
}

#[test]
fn single_script_text_counts_its_letters_and_marks() {
    // Thai "phasa thai" with Thai digits one and two: every scalar except the space is Thai.
    let thai = "\u{0E20}\u{0E32}\u{0E29}\u{0E32}\u{0E44}\u{0E17}\u{0E22} \u{0E51}\u{0E52}";
    assert_eq!(counts(thai), [(vec!["Thai"], 9)]);
    let names: Vec<_> = inspection(thai).scripts()[0]
        .scripts()
        .iter()
        .map(|script| script.name())
        .collect();
    assert_eq!(names, ["Thai"]);
}

#[test]
fn a_shared_character_counts_once_under_all_its_scripts() {
    // Arabic letters, an Arabic comma (shared by seven scripts), Arabic-Indic digits (shared by
    // three) and a fatha (shared by Arabic and Syriac), with ASCII spaces and a full stop.
    let arabic =
        "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}\u{060C} \u{0661}\u{0662} \u{0628}\u{064E}.";
    assert_eq!(
        counts(arabic),
        [
            (vec!["Arab"], 6),
            (vec!["Arab", "Thaa", "Yezi"], 2),
            (
                vec!["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"],
                1
            ),
            (vec!["Arab", "Syrc"], 1),
        ]
    );
}

#[test]
fn common_inherited_and_unknown_scalars_are_not_counted() {
    // Digits, punctuation, spaces, a variation selector and a combining harpoon (Inherited),
    // a private-use and an unassigned code point.
    assert_eq!(counts("12, 3.4 \u{FE0F}\u{20D0}\u{E000}\u{0378}!"), []);
    assert_eq!(counts(""), []);
    // The combining acute is not Inherited: the scripts that use it share it. Equal counts
    // follow script code order.
    assert_eq!(
        counts("e\u{0301}"),
        [
            (
                vec![
                    "Cher", "Cyrl", "Grek", "Latn", "Osge", "Sunu", "Tale", "Todr"
                ],
                1
            ),
            (vec!["Latn"], 1),
        ]
    );
}

#[test]
fn separate_scripts_are_ordered_by_count_then_code() {
    // "paypal" with a Cyrillic a, and Greek "Ellada".
    let text = "p\u{0430}ypal \u{0395}\u{03BB}\u{03BB}\u{03AC}\u{03B4}\u{03B1}";
    assert_eq!(
        counts(text),
        [(vec!["Grek"], 6), (vec!["Latn"], 5), (vec!["Cyrl"], 1)]
    );
    // Equal counts fall back to script code order.
    assert_eq!(counts("\u{0430}a"), [(vec!["Cyrl"], 1), (vec!["Latn"], 1)]);
}

#[test]
fn every_scalar_counts_toward_exactly_one_entry() {
    let text = "Tokyo \u{6771}\u{4EAC}\u{3001}\u{3068}\u{3046}\u{304D}\u{3087}\u{3046}\u{30FC}\u{30AB}\u{30BF}";
    let inspection = inspection(text);
    let edition = inspection.edition();
    let counted: u64 = inspection
        .scripts()
        .iter()
        .map(|count| count.scalars())
        .sum();
    let expected = text
        .chars()
        .filter(|&scalar| {
            let scripts = edition.script_extensions(scalar).unwrap();
            !(scripts.len() == 1
                && scripts
                    .iter()
                    .all(|only| only.is_common() || only.is_inherited() || only.is_unknown()))
        })
        .count();
    assert_eq!(counted, expected as u64);
    // Values are distinct: no Script_Extensions value appears twice.
    for (index, count) in inspection.scripts().iter().enumerate() {
        for other in &inspection.scripts()[index + 1..] {
            assert_ne!(count.scripts(), other.scripts());
        }
    }
}

/// The exclusion rule relies on Common, Inherited and Unknown never sharing a value with a
/// concrete script.
#[test]
fn no_script_extensions_value_mixes_common_inherited_or_unknown_with_scripts() {
    let edition = EDITION;
    for scalar in (0..=0x10_FFFF).filter_map(char::from_u32) {
        let scripts = edition.script_extensions(scalar).unwrap();
        assert!(!scripts.is_empty(), "U+{:04X}", u32::from(scalar));
        if scripts.len() > 1 {
            assert!(
                scripts
                    .iter()
                    .all(|s| !s.is_common() && !s.is_inherited() && !s.is_unknown()),
                "U+{:04X} has {scripts:?}",
                u32::from(scalar)
            );
        }
    }
}

#[test]
fn utf16_and_utf8_inputs_agree_and_malformed_input_is_refused() {
    let text = "Caf\u{00E9} \u{0430}\u{0431}";
    let units: Vec<u16> = text.encode_utf16().collect();
    let InspectionOutcome::Complete(from_units) =
        inspect(Input::utf16_units(&units), &REQUEST, &OPTIONS).unwrap()
    else {
        panic!("UTF-16 input did not complete");
    };
    assert_eq!(from_units.scripts(), inspection(text).scripts());

    let InspectionOutcome::InvalidEncoding(failure) =
        inspect(Input::utf8_bytes(b"ab\xFFc"), &REQUEST, &OPTIONS).unwrap()
    else {
        panic!("malformed UTF-8 was not refused");
    };
    assert_eq!(failure.kind(), EncodingErrorKind::InvalidUtf8);
    assert!(matches!(
        inspect(Input::utf16_units(&[0x61, 0xD800]), &REQUEST, &OPTIONS),
        Ok(InspectionOutcome::InvalidEncoding(_))
    ));
}

#[test]
fn every_budget_bounds_the_call_and_more_budget_never_changes_the_answer() {
    let text = "p\u{0430}ypal \u{0E44}\u{0E17}\u{0E22}";
    let full = inspection(text);

    let limit = text.len() as u64 - 1;
    assert_eq!(
        inspect(text, &REQUEST, &OPTIONS.with_input_bytes(limit)),
        Err(OperationError::InputTooLarge { limit })
    );

    // Every storage cap below the smallest that completes refuses with no result.
    let with_storage = |storage: u64| inspect(text, &REQUEST, &OPTIONS.with_storage_bytes(storage));
    let needed = (0..=OPTIONS.storage_bytes())
        .find(|&storage| with_storage(storage).is_ok())
        .unwrap();
    assert!(needed > 0);
    for storage in 0..needed {
        assert_eq!(
            with_storage(storage),
            Err(OperationError::Capacity {
                resource: Resource::Storage,
                limit: storage,
            }),
            "storage {storage}"
        );
    }
    for storage in [needed, needed + 1, needed * 4] {
        let Ok(InspectionOutcome::Complete(inspection)) = with_storage(storage) else {
            panic!("storage {storage} did not complete");
        };
        assert_eq!(inspection.scripts(), full.scripts());
    }
}

/// `(script codes, distinct scalars kept, distinct total, truncated)` per value, with the
/// characters listed up to `listed`.
fn listed(input: &str, listed: usize) -> Vec<(Vec<&'static str>, Vec<char>, u64, bool)> {
    let mut request = REQUEST;
    request.detail.script_characters = listed;
    let InspectionOutcome::Complete(inspection) = inspect(input, &request, &OPTIONS).unwrap()
    else {
        panic!("{input:?} did not complete");
    };
    inspection
        .scripts()
        .iter()
        .map(|count| {
            let codes = count.scripts().iter().map(|script| script.code()).collect();
            let characters = count.characters().unwrap();
            (
                codes,
                characters.items().to_vec(),
                characters.total(),
                characters.is_truncated(),
            )
        })
        .collect()
}

#[test]
fn each_value_lists_its_distinct_characters_lowest_first() {
    // pаypal with a Cyrillic а, an Arabic comma and an acute accent: Common and Inherited
    // characters are never listed, and each character is listed once however often it occurs.
    let text = "p\u{0430}ypal \u{0430}\u{060C} e\u{0301}";
    assert_eq!(
        listed(text, usize::MAX),
        [
            (vec!["Latn"], vec!['a', 'e', 'l', 'p', 'y'], 5, false),
            (vec!["Cyrl"], vec!['\u{0430}'], 1, false),
            (
                vec!["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"],
                vec!['\u{060C}'],
                1,
                false
            ),
            (
                vec![
                    "Cher", "Cyrl", "Grek", "Latn", "Osge", "Sunu", "Tale", "Todr"
                ],
                vec!['\u{0301}'],
                1,
                false
            ),
        ]
    );
    // Without a request the values list nothing, and the counts are the same.
    let InspectionOutcome::Complete(plain) = inspect(text, &REQUEST, &OPTIONS).unwrap() else {
        panic!("did not complete");
    };
    assert!(
        plain
            .scripts()
            .iter()
            .all(|count| count.characters().is_none())
    );
    assert_eq!(
        listed(text, 3)
            .iter()
            .map(|(_, items, total, truncated)| (items.len(), *total, *truncated))
            .collect::<Vec<_>>(),
        [(3, 5, true), (0, 1, true), (0, 1, true), (0, 1, true)],
        "the three lowest code points are the Latin a, e and l"
    );
}

#[test]
fn many_distinct_characters_are_listed_in_order_within_the_cap() {
    // Every CJK ideograph from U+4E00, in reverse and twice over, then one Latin letter.
    let han: Vec<char> = (0x4E00..0x4E00 + 3000).filter_map(char::from_u32).collect();
    let mut text: String = han.iter().rev().collect();
    text.extend(han.iter());
    text.push('z');
    let all = listed(&text, usize::MAX);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].1, han);
    assert_eq!((all[0].2, all[0].3), (3000, false));
    assert_eq!(all[1].1, ['z']);
    // The lowest 100 code points of the whole text: the z and 99 ideographs.
    let some = listed(&text, 100);
    assert_eq!(some[0].1, han[..99]);
    assert_eq!((some[0].2, some[0].3), (3000, true));
    assert_eq!(some[1].1, ['z']);
}

#[test]
fn listing_characters_draws_on_the_storage_cap_and_never_changes_the_counts() {
    let text = "p\u{0430}ypal \u{0E44}\u{0E17}\u{0E22} \u{4E00}\u{4E01}".repeat(40);
    let mut request = REQUEST;
    request.detail.script_characters = usize::MAX;
    let with_storage =
        |storage: u64| inspect(&*text, &request, &OPTIONS.with_storage_bytes(storage));
    let needed = (0..=OPTIONS.storage_bytes())
        .find(|&storage| with_storage(storage).is_ok())
        .unwrap();
    let plain = (0..=OPTIONS.storage_bytes())
        .find(|&storage| inspect(&*text, &REQUEST, &OPTIONS.with_storage_bytes(storage)).is_ok())
        .unwrap();
    assert!(
        needed > plain,
        "listing needs {needed} bytes, counting alone {plain}"
    );
    for storage in [needed - 1, needed / 2, 0] {
        assert_eq!(
            with_storage(storage),
            Err(OperationError::Capacity {
                resource: Resource::Storage,
                limit: storage,
            }),
            "storage {storage}"
        );
    }
    let Ok(InspectionOutcome::Complete(listed)) = with_storage(needed) else {
        panic!("storage {needed} did not complete");
    };
    let counted: Vec<_> = listed
        .scripts()
        .iter()
        .map(|c| (c.scripts(), c.scalars()))
        .collect();
    let expected: Vec<_> = inspection(&text)
        .scripts()
        .iter()
        .map(|c| (c.scripts(), c.scalars()))
        .collect();
    assert_eq!(counted, expected);
}
