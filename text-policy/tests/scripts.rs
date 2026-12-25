//! `Inspection::scripts`: which writing systems a text uses, by `Script_Extensions` value.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/records.rs"]
mod records;

use text_policy::inspection::{
    DetailRequest, FeatureSelection, Inspection, InspectionOutcome, InspectionRequest, inspect,
};
use text_policy::{Edition, EncodingErrorKind, Input, OperationError, Options, Resource};

const EDITION: Edition = Edition::U18_0_2026;

const OPTIONS: Options = Options::for_max_input(1 << 16);

/// Scalar properties and scripts, with no matcher.
fn request() -> InspectionRequest {
    InspectionRequest::new(EDITION)
        .unwrap()
        .features(FeatureSelection::PROPERTIES)
}

fn inspection(input: &str) -> Inspection {
    match inspect(input, &request(), &OPTIONS).unwrap() {
        InspectionOutcome::Complete(inspection) => inspection,
        other @ InspectionOutcome::InvalidEncoding(..) => panic!("{input:?}: {other:?}"),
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
            let scripts = edition.unicode().script_extensions(scalar).unwrap();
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
        let scripts = edition.unicode().script_extensions(scalar).unwrap();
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
        inspect(Input::utf16_units(&units), &request(), &OPTIONS).unwrap()
    else {
        panic!("UTF-16 input did not complete");
    };
    assert_eq!(from_units.scripts(), inspection(text).scripts());

    let InspectionOutcome::InvalidEncoding(failure, _) =
        inspect(Input::utf8_bytes(b"ab\xFFc"), &request(), &OPTIONS).unwrap()
    else {
        panic!("malformed UTF-8 was not refused");
    };
    assert_eq!(failure.kind(), EncodingErrorKind::InvalidUtf8);
    assert!(matches!(
        inspect(Input::utf16_units(&[0x61, 0xD800]), &request(), &OPTIONS),
        Ok(InspectionOutcome::InvalidEncoding(..))
    ));
}

#[test]
fn every_budget_bounds_the_call_and_more_budget_never_changes_the_answer() {
    let text = "p\u{0430}ypal \u{0E44}\u{0E17}\u{0E22}";
    let full = inspection(text);

    let limit = text.len() as u64 - 1;
    assert_eq!(
        inspect(text, &request(), &OPTIONS.with_input_bytes(limit)),
        Err(OperationError::InputTooLarge {
            limit,
            size: Some(limit + 1)
        })
    );

    // Every storage cap below the smallest that completes refuses with no result.
    let with_storage =
        |storage: u64| inspect(text, &request(), &OPTIONS.with_storage_bytes(storage));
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

/// One distinct scalar's facts: the scalar, its General_Category, White_Space, and the script
/// codes of its Script_Extensions value, or none when it counts under no script.
type Facts = (char, &'static str, bool, Option<Vec<&'static str>>);

/// An inspection keeping the facts of at most `limit` distinct scalars.
fn with_table(input: &str, limit: usize) -> Inspection {
    let request = request().detail(DetailRequest::NONE.scalars(limit));
    let InspectionOutcome::Complete(inspection) = inspect(input, &request, &OPTIONS).unwrap()
    else {
        panic!("{input:?} did not complete");
    };
    inspection
}

/// The scalar table of `inspection`: `(facts kept, distinct total, truncated)`. Every scalar
/// with a script value counts under the entry of `Inspection::scripts` with that value.
fn table(inspection: &Inspection) -> (Vec<Facts>, u64, bool) {
    let table = inspection.scalars().unwrap();
    let facts = table
        .items()
        .iter()
        .map(|facts| {
            let scripts = facts.scripts().map(|scripts| {
                assert!(
                    inspection
                        .scripts()
                        .iter()
                        .any(|entry| entry.scripts() == scripts),
                    "{facts:?}"
                );
                scripts.iter().map(|script| script.code()).collect()
            });
            (
                facts.scalar(),
                facts.category().code(),
                facts.is_white_space(),
                scripts,
            )
        })
        .collect();
    (facts, table.total(), table.is_truncated())
}

/// The facts of a scalar with one script value.
fn scripted(scalar: char, category: &'static str, scripts: &[&'static str]) -> Facts {
    (scalar, category, false, Some(scripts.to_vec()))
}

#[test]
fn the_scalar_table_lists_each_distinct_scalar_lowest_first_under_its_script_value() {
    // pаypal with a Cyrillic а, an Arabic comma and an acute accent: each scalar is listed once
    // however often it occurs, and the space, which is Common, is listed with no script.
    let text = "p\u{0430}ypal \u{0430}\u{060C} e\u{0301}";
    let arabic_comma = ["Arab", "Gara", "Nkoo", "Rohg", "Syrc", "Thaa", "Yezi"];
    let acute = [
        "Cher", "Cyrl", "Grek", "Latn", "Osge", "Sunu", "Tale", "Todr",
    ];
    let listed = with_table(text, usize::MAX);
    assert_eq!(
        table(&listed),
        (
            vec![
                (' ', "Zs", true, None),
                scripted('a', "Ll", &["Latn"]),
                scripted('e', "Ll", &["Latn"]),
                scripted('l', "Ll", &["Latn"]),
                scripted('p', "Ll", &["Latn"]),
                scripted('y', "Ll", &["Latn"]),
                scripted('\u{0301}', "Mn", &acute),
                scripted('\u{0430}', "Ll", &["Cyrl"]),
                scripted('\u{060C}', "Po", &arabic_comma),
            ],
            9,
            false
        )
    );
    // The distinct scalars of each script value.
    let kept = listed.scalars().unwrap();
    let per_value: Vec<(Vec<&str>, usize)> = listed
        .scripts()
        .iter()
        .map(|entry| {
            let codes = entry.scripts().iter().map(|script| script.code()).collect();
            let distinct = kept
                .items()
                .iter()
                .filter(|facts| facts.scripts() == Some(entry.scripts()))
                .count();
            (codes, distinct)
        })
        .collect();
    assert_eq!(
        per_value,
        [
            (vec!["Latn"], 5),
            (vec!["Cyrl"], 1),
            (arabic_comma.to_vec(), 1),
            (acute.to_vec(), 1),
        ]
    );
    // Without a request there is no table, and the counts are the same.
    let InspectionOutcome::Complete(plain) = inspect(text, &request(), &OPTIONS).unwrap() else {
        panic!("did not complete");
    };
    assert!(plain.scalars().is_none());
    assert_eq!(plain.scripts(), listed.scripts());
    assert_eq!(
        table(&with_table(text, 3)),
        (
            vec![
                (' ', "Zs", true, None),
                scripted('a', "Ll", &["Latn"]),
                scripted('e', "Ll", &["Latn"]),
            ],
            9,
            true
        ),
        "the three lowest code points are the space and the Latin a and e"
    );
}

#[test]
fn the_scalar_table_gives_every_scalar_its_category_white_space_and_script() {
    // A tab and NEL, which are Cc and White_Space; an ASCII digit (Nd), a superscript two (No)
    // and a Roman numeral eight (Nl, Latin); an unassigned code point (Cn), a private-use one
    // (Co), a ZWSP (Cf, not White_Space), an ideographic space (Zs) and a variation selector
    // (Mn, Inherited).
    let text = "\u{FE0F}\u{3000}\u{2167}\u{200B}\u{E000}\u{0378}\u{00B2}\u{0085}2\t\u{FE0F}";
    let inspection = with_table(text, usize::MAX);
    assert_eq!(
        table(&inspection),
        (
            vec![
                ('\t', "Cc", true, None),
                ('2', "Nd", false, None),
                ('\u{0085}', "Cc", true, None),
                ('\u{00B2}', "No", false, None),
                ('\u{0378}', "Cn", false, None),
                ('\u{200B}', "Cf", false, None),
                scripted('\u{2167}', "Nl", &["Latn"]),
                ('\u{3000}', "Zs", true, None),
                ('\u{E000}', "Co", false, None),
                ('\u{FE0F}', "Mn", false, None),
            ],
            10,
            false
        )
    );
    // Only the Roman numeral counts under a script.
    assert_eq!(counts(text), [(vec!["Latn"], 1)]);
}

#[test]
fn many_distinct_scalars_are_listed_in_order_within_the_cap() {
    // Every CJK ideograph from U+4E00, in reverse and twice over, then one Latin letter.
    let han: Vec<char> = (0x4E00..0x4E00 + 3000).filter_map(char::from_u32).collect();
    let mut text: String = han.iter().rev().collect();
    text.extend(han.iter());
    text.push('z');
    let listed = |limit: usize| -> (Vec<char>, u64, bool) {
        let (facts, total, truncated) = table(&with_table(&text, limit));
        for (scalar, category, white_space, scripts) in &facts {
            let (letter, script) = if *scalar == 'z' {
                ("Ll", ["Latn"])
            } else {
                ("Lo", ["Hani"])
            };
            assert_eq!(
                (*category, *white_space, scripts.as_deref()),
                (letter, false, Some(&script[..])),
                "{scalar:?}"
            );
        }
        (
            facts.iter().map(|(scalar, ..)| *scalar).collect(),
            total,
            truncated,
        )
    };
    let all = listed(usize::MAX);
    assert_eq!(all.0[0], 'z');
    assert_eq!(all.0[1..], han);
    assert_eq!((all.1, all.2), (3001, false));
    // The lowest 100 code points of the whole text: the z and 99 ideographs.
    let some = listed(100);
    assert_eq!(some.0[0], 'z');
    assert_eq!(some.0[1..], han[..99]);
    assert_eq!((some.1, some.2), (3001, true));
}

/// The scalar table is detail: it never counts against the storage cap, so an inspection with it
/// completes at exactly the caps the counts alone do, with the same counts.
#[test]
fn the_scalar_table_never_changes_the_counts_or_the_storage_cap_needed() {
    let text = "p\u{0430}ypal \u{0E44}\u{0E17}\u{0E22} \u{4E00}\u{4E01}".repeat(40);
    let table = request().detail(DetailRequest::NONE.scalars(usize::MAX));
    let with_table = |storage: u64| inspect(&*text, &table, &OPTIONS.with_storage_bytes(storage));
    let plain = |storage: u64| inspect(&*text, &request(), &OPTIONS.with_storage_bytes(storage));
    let needed = (0..=OPTIONS.storage_bytes())
        .find(|&storage| plain(storage).is_ok())
        .unwrap();
    assert!(needed > 0);
    assert_eq!(
        (0..=OPTIONS.storage_bytes()).find(|&storage| with_table(storage).is_ok()),
        Some(needed)
    );
    for storage in [needed - 1, needed / 2, 0] {
        let capacity = Err(OperationError::Capacity {
            resource: Resource::Storage,
            limit: storage,
        });
        assert_eq!(with_table(storage), capacity, "storage {storage}");
        assert_eq!(plain(storage), capacity, "storage {storage}");
    }
    for storage in [needed, needed + 1, needed * 4] {
        let (Ok(InspectionOutcome::Complete(listed)), Ok(InspectionOutcome::Complete(counted))) =
            (with_table(storage), plain(storage))
        else {
            panic!("storage {storage} did not complete");
        };
        assert_eq!(listed.counts(), counted.counts(), "storage {storage}");
        assert_eq!(listed.features(), counted.features(), "storage {storage}");
        assert_eq!(listed.scripts(), counted.scripts(), "storage {storage}");
        // Every distinct scalar: p y a l, the Cyrillic a, the space, three Thai and two CJK.
        let table = listed.scalars().unwrap();
        assert_eq!((table.total(), table.is_truncated()), (11, false));
    }
}

/// The inspection record names its format, and each entry of its scalar table names the entry
/// of `scripts` its scalar counts under by index, or none.
#[test]
fn the_scalar_table_record_points_each_scalar_at_its_script_entry() {
    // The Cyrillic and Latin entries count one scalar each, so they follow script code order.
    let inspection = with_table("a\u{0430} 1", usize::MAX);
    let style = records::Style {
        edition: EDITION,
        ascii: true,
    };
    let mut json = String::new();
    records::inspection(&mut json, style, &inspection).unwrap();
    assert!(
        json.contains(r#""format":"inspection-experimental-3""#),
        "{json}"
    );
    assert!(
        json.contains(concat!(
            r#""scalars":{"items":["#,
            r#"{"category":"Zs","scalar":32,"script_set":null,"white_space":true},"#,
            r#"{"category":"Nd","scalar":49,"script_set":null,"white_space":false},"#,
            r#"{"category":"Ll","scalar":97,"script_set":1,"white_space":false},"#,
            r#"{"category":"Ll","scalar":1072,"script_set":0,"white_space":false}"#,
            r#"],"total":4,"truncated":false}"#,
            r#","scripts":[{"scalars":1,"scripts":[{"code":"Cyrl","name":"Cyrillic"}]},"#,
            r#"{"scalars":1,"scripts":[{"code":"Latn","name":"Latin"}]}]"#,
        )),
        "{json}"
    );
    // Without a request the table is null.
    let mut plain = String::new();
    records::inspection(&mut plain, style, &inspection_with(&request(), "a")).unwrap();
    assert!(plain.contains(r#""scalars":null"#), "{plain}");
}

fn inspection_with(request: &InspectionRequest, input: &str) -> Inspection {
    let InspectionOutcome::Complete(inspection) = inspect(input, request, &OPTIONS).unwrap() else {
        panic!("{input:?} did not complete");
    };
    inspection
}
