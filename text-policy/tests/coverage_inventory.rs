//! The committed scalar inventory matches a fresh enumeration byte for byte, and its category,
//! script and script-extension counts match an independent reading of the pinned UCD files.
#![allow(clippy::indexing_slicing, clippy::panic, clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/json.rs"]
mod json;
use json::{JcsValue, ParseLimits};

// Each test binary uses part of the shared helpers.
#[allow(dead_code)]
mod support {
    pub mod inspector;
}

use std::collections::BTreeMap;

use text_policy::Edition;

const INVENTORY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/coverage/u18.0.0-e18.0-cldr49-r1/inventory.json"
);

macro_rules! ucd {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../bounded-unicode/tools/ucd-18.0.0/",
            $name
        ))
    };
}

fn committed() -> Vec<u8> {
    std::fs::read(INVENTORY).unwrap()
}

#[test]
fn committed_inventory_is_reproducible() {
    let output = support::inspector::command()
        .args(["facts", "--inventory"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        output.stdout == committed(),
        "inventory.json differs from a fresh enumeration; regenerate it with \
         `cargo run --release -p text-policy --bin text-inspect -- facts --inventory > \
         text-policy/coverage/u18.0.0-e18.0-cldr49-r1/inventory.json` and review the change"
    );
}

/// Scalars per feature ID, from the committed inventory.
fn inventory_counts() -> (u64, BTreeMap<String, u64>) {
    let bytes = committed();
    let limits = ParseLimits::new(bytes.len(), 8, 1 << 20, 1 << 20);
    let value = JcsValue::parse_with_limits(&bytes, limits).unwrap();
    let object = value.as_object().unwrap();
    let scalars = object.get("scalars").unwrap().as_u64().unwrap();
    let mut counts = BTreeMap::new();
    for key in ["features", "classes"] {
        for entry in object.get(key).unwrap().as_array().unwrap() {
            let entry = entry.as_object().unwrap();
            let id = entry.get("id").unwrap().as_str().unwrap().to_owned();
            let n = entry.get("scalars").unwrap().as_u64().unwrap();
            assert!(counts.insert(id, n).is_none());
        }
    }
    (scalars, counts)
}

fn ranges(field: &str) -> (u32, u32) {
    match field.trim().split_once("..") {
        Some((start, end)) => (
            u32::from_str_radix(start, 16).unwrap(),
            u32::from_str_radix(end, 16).unwrap(),
        ),
        None => {
            let cp = u32::from_str_radix(field.trim(), 16).unwrap();
            (cp, cp)
        }
    }
}

fn is_scalar(cp: u32) -> bool {
    !(0xD800..=0xDFFF).contains(&cp)
}

fn diff_inventory_counts(
    actual: &BTreeMap<String, u64>,
    expected: &BTreeMap<String, u64>,
) -> Vec<String> {
    let mut diffs = Vec::new();
    for (id, count) in actual {
        match expected.get(id) {
            Some(want) if want == count => {}
            Some(want) => diffs.push(format!("{id}: actual {count}, expected {want}")),
            None => diffs.push(format!("{id}: unexpected count {count}")),
        }
    }
    for (id, want) in expected {
        if !actual.contains_key(id) {
            diffs.push(format!("{id}: missing (expected {want})"));
        }
    }
    diffs
}

#[test]
fn inventory_count_comparison_rejects_mismatch() {
    let expected = BTreeMap::from([("prop/gc/Lu@1".to_owned(), 10u64)]);
    let mut actual = expected.clone();
    assert!(diff_inventory_counts(&actual, &expected).is_empty());
    actual.insert("prop/gc/Lu@1".to_owned(), 11);
    let diffs = diff_inventory_counts(&actual, &expected);
    assert!(
        diffs
            .iter()
            .any(|line| line.contains("prop/gc/Lu@1") && line.contains("11")),
        "unexpected diffs: {diffs:?}"
    );
}

#[test]
fn category_script_and_extension_counts_match_the_ucd_files() {
    let (scalars, counts) = inventory_counts();
    assert_eq!(scalars, 1_112_064);

    // General_Category from UnicodeData.txt; everything unlisted is Cn.
    let mut category = vec!["Cn"; 0x11_0000];
    let mut first = None;
    for line in ucd!("UnicodeData.txt").lines() {
        let fields: Vec<&str> = line.split(';').collect();
        let cp = u32::from_str_radix(fields[0], 16).unwrap();
        if fields[1].ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        for v in first.take().unwrap_or(cp)..=cp {
            category[v as usize] = fields[2];
        }
    }
    // Script from Scripts.txt (long names) via PropertyValueAliases.txt; unlisted is Zzzz.
    let mut short = BTreeMap::new();
    for line in ucd!("PropertyValueAliases.txt").lines() {
        let fields: Vec<&str> = line
            .split('#')
            .next()
            .unwrap()
            .split(';')
            .map(str::trim)
            .collect();
        if fields[0] == "sc" {
            short.insert(fields[2], fields[1]);
        }
    }
    let mut script = vec!["Zzzz"; 0x11_0000];
    for line in ucd!("Scripts.txt").lines() {
        let content = line.split('#').next().unwrap().trim();
        if let Some((range, name)) = content.split_once(';') {
            let (start, end) = ranges(range);
            for v in start..=end {
                script[v as usize] = short[name.trim()];
            }
        }
    }
    // Script_Extensions from ScriptExtensions.txt; unlisted scalars default to their Script.
    let mut extensions: Vec<Option<Vec<&str>>> = vec![None; 0x11_0000];
    for line in ucd!("ScriptExtensions.txt").lines() {
        let content = line.split('#').next().unwrap().trim();
        if let Some((range, codes)) = content.split_once(';') {
            let (start, end) = ranges(range);
            for v in start..=end {
                extensions[v as usize] = Some(codes.split_whitespace().collect());
            }
        }
    }

    let mut expected: BTreeMap<String, u64> = BTreeMap::new();
    let mut total = 0u64;
    for cp in (0..0x11_0000u32).filter(|&cp| is_scalar(cp)) {
        total += 1;
        *expected
            .entry(format!("prop/gc/{}@1", category[cp as usize]))
            .or_default() += 1;
        *expected
            .entry(format!("script/sc/{}@1", script[cp as usize]))
            .or_default() += 1;
        let scx = extensions[cp as usize]
            .clone()
            .unwrap_or_else(|| vec![script[cp as usize]]);
        assert!(!scx.is_empty(), "U+{cp:04X} has no Script_Extensions");
        for code in scx {
            *expected.entry(format!("script/scx/{code}@1")).or_default() += 1;
        }
    }
    assert_eq!(total, scalars);

    let actual: BTreeMap<String, u64> = counts
        .iter()
        .filter(|&(id, &n)| (id.starts_with("prop/gc/") || id.starts_with("script/")) && n > 0)
        .map(|(id, &n)| (id.clone(), n))
        .collect();
    let diffs = diff_inventory_counts(&actual, &expected);
    assert!(diffs.is_empty(), "{}", diffs.join("\n"));
    let sum = |prefix: &str| -> u64 {
        counts
            .iter()
            .filter(|(id, _)| id.starts_with(prefix))
            .map(|(_, &n)| n)
            .sum()
    };
    assert_eq!(sum("prop/gc/"), scalars, "categories partition the scalars");
    assert_eq!(
        sum("script/sc/"),
        scalars,
        "raw scripts partition the scalars"
    );

    // The engine gives every scalar a nonempty extension set.
    let edition = Edition::U18_0_2026;
    for scalar in (0..=0x10_FFFF).filter_map(char::from_u32) {
        assert!(
            !edition
                .unicode()
                .script_extensions(scalar)
                .unwrap()
                .is_empty()
        );
    }

    // Class::Unassigned is Cn without the noncharacters, which unassigned@1 includes.
    assert_eq!(
        counts["class/Unassigned"] + counts["prop/Noncharacter_Code_Point@1"],
        counts["prop/gc/Cn@1"]
    );
    assert_eq!(counts["rule/unassigned@1"], counts["prop/gc/Cn@1"]);
}
