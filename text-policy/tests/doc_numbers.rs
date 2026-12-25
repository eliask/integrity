//! Every version and catalogue count the documentation states equals the one the code defines:
//! the C ABI versions in the header, the inspection format tag, and the numbers of rules, packs
//! and presets. A stated number that drifts from its source misleads a caller who checks it.
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use std::path::{Path, PathBuf};

use text_policy::inspection::INSPECTION_FORMAT;
use text_policy::{PackId, PresetId, RuleId};

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// The value of `#define NAME UINT32_C(N)` in the C header.
fn header_define(header: &str, name: &str) -> u32 {
    let line = header
        .lines()
        .find(|line| line.starts_with(&format!("#define {name} ")))
        .unwrap_or_else(|| panic!("text_policy.h defines no {name}"));
    let digits: String = line[line.find("UINT32_C(").unwrap() + 9..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap()
}

/// The pages whose numbers this test holds: the crate's README, its docs other than the
/// generated evidence, and the specification.
fn pages() -> Vec<PathBuf> {
    let root = Path::new(ROOT);
    let mut pages = vec![root.join("text-policy/README.md")];
    for dir in ["text-policy/docs", "text-policy/spec"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "md") {
                pages.push(path);
            }
        }
    }
    pages.sort();
    pages
}

/// Each number that follows `marker` in `text`, with its line, and with the decimal part of a
/// `MAJOR.MINOR` version.
fn numbers_after<'a>(text: &'a str, marker: &str) -> Vec<(usize, &'a str)> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    for (at, _) in lower.match_indices(&marker.to_ascii_lowercase()) {
        let rest = &text[at + marker.len()..];
        let end = rest
            .char_indices()
            .find(|&(i, c)| {
                !(c.is_ascii_digit()
                    || (c == '.' && rest[i + 1..].starts_with(|d: char| d.is_ascii_digit())))
            })
            .map_or(rest.len(), |(i, _)| i);
        if end > 0 {
            found.push((text[..at].lines().count(), &rest[..end]));
        }
    }
    found
}

fn check_page_numbers(
    name: &str,
    text: &str,
    stable: &str,
    experimental: &str,
    format: &str,
    counts: &str,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut check = |marker: &str, expected: &str| {
        for (line, number) in numbers_after(text, marker) {
            if number != expected {
                wrong.push(format!(
                    "{name}:{line}: \"{marker}{number}\", not {expected}"
                ));
            }
        }
    };
    check("experimental tier ", experimental);
    check("inspection-experimental-", format);
    // Any other ABI version is the stable one.
    let lower = text.to_ascii_lowercase();
    for marker in ["abi version ", "abi, version "] {
        for (at, _) in lower.match_indices(marker) {
            if lower[..at].ends_with("experimental ") {
                let rest = &text[at + marker.len()..];
                let number: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if !number.is_empty() && number != experimental {
                    let line = text[..at].lines().count();
                    wrong.push(format!(
                        "{name}:{line}: experimental ABI {number}, not tier {experimental}"
                    ));
                }
                continue;
            }
            let rest = &text[at + marker.len()..];
            let number: String = rest
                .char_indices()
                .take_while(|&(i, c)| {
                    c.is_ascii_digit()
                        || (c == '.' && rest[i + 1..].starts_with(|d: char| d.is_ascii_digit()))
                })
                .map(|(_, c)| c)
                .collect();
            if !number.is_empty() && number != stable {
                let line = text[..at].lines().count();
                wrong.push(format!("{name}:{line}: ABI version {number}, not {stable}"));
            }
        }
    }
    for (line, _) in numbers_after(text, " rules, ") {
        let line_text = text.lines().nth(line - 1).unwrap();
        if line_text.contains(" packs, ") && !line_text.contains(counts) {
            wrong.push(format!(
                "{name}:{line}: catalogue counts are not \"{counts}\""
            ));
        }
    }
    wrong
}

#[test]
fn documented_versions_and_counts_match_their_sources() {
    let header =
        std::fs::read_to_string(Path::new(ROOT).join("text-policy-ffi/include/text_policy.h"))
            .unwrap();
    let stable = format!(
        "{}.{}",
        header_define(&header, "TP_ABI_VERSION_MAJOR"),
        header_define(&header, "TP_ABI_VERSION_MINOR")
    );
    // The experimental tier the header's typed helper asks for: `tp_experimental_api(UINT32_C(7))`.
    let experimental: String = header
        .split_once("tp_experimental_api(UINT32_C(")
        .map(|(_, rest)| rest.chars().take_while(char::is_ascii_digit).collect())
        .unwrap_or_default();
    assert!(
        !experimental.is_empty(),
        "text_policy.h asks tp_experimental_api for no tier"
    );
    let format = INSPECTION_FORMAT.rsplit('-').next().unwrap();
    let counts = format!(
        "{} rules, {} packs, {} presets",
        RuleId::ALL.len(),
        PackId::ALL.len(),
        PresetId::ALL.len()
    );
    let mut wrong = Vec::new();
    for page in pages() {
        let text = std::fs::read_to_string(&page).unwrap();
        let name = page
            .strip_prefix(ROOT)
            .unwrap_or(&page)
            .display()
            .to_string();
        wrong.extend(check_page_numbers(
            &name,
            &text,
            &stable,
            &experimental,
            format,
            &counts,
        ));
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[cfg(feature = "edition-u18")]
fn check_destination_pins(text: &str, edition: text_policy::Edition) -> Result<usize, String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut pins = Vec::new();
    for pair in lines.windows(2) {
        let (short, pin) = (pair[0].trim(), pair[1].trim());
        if pin.starts_with("tp1:") && !short.is_empty() && !short.starts_with("tp1:") {
            let expanded = text_policy::Policy::parse_or_expand(short, edition)
                .map_err(|error| format!("destinations.md: {short}: {error}"))?;
            if expanded.as_str() != pin {
                return Err(format!(
                    "destinations.md: {short}: expected {pin}, got {}",
                    expanded.as_str()
                ));
            }
            pins.push(pin);
        }
    }
    for (at, _) in text.match_indices(".ends_with(\"") {
        let suffix = text[at + 12..].split('"').next().unwrap();
        if !pins.iter().any(|pin| pin.ends_with(suffix)) {
            return Err(format!(
                "destinations.md asserts a pin ending {suffix:?} that no listed pin has"
            ));
        }
    }
    Ok(pins.len())
}

/// Each pinned string in destinations.md is what its short form expands to in this build, and
/// each checksum its Rust example asserts belongs to one of them, so a changed preset cannot leave
/// a stale pin there.
#[cfg(feature = "edition-u18")]
#[test]
fn the_destination_pins_are_this_builds_expansions() {
    let text =
        std::fs::read_to_string(Path::new(ROOT).join("text-policy/docs/destinations.md")).unwrap();
    let count = check_destination_pins(&text, text_policy::Edition::U18_0_2026).unwrap();
    assert_eq!(count, 6);
}

#[test]
fn doc_number_checks_reject_stale_versions_counts_and_pins() {
    let wrong = check_page_numbers(
        "sample.md",
        "ABI version 9.9\nexperimental tier 99\ninspection-experimental-99\n1 rules, 1 packs, 1 presets\n",
        "1.0",
        "7",
        "3",
        "32 rules, 4 packs, 3 presets",
    );
    assert_eq!(wrong.len(), 4, "{wrong:?}");
    assert!(wrong.iter().any(|line| line.contains("ABI version 9.9")));
    assert!(
        wrong
            .iter()
            .any(|line| line.contains("experimental tier 99"))
    );
    assert!(
        wrong
            .iter()
            .any(|line| line.contains("inspection-experimental-99"))
    );
    assert!(
        wrong
            .iter()
            .any(|line| line.contains("catalogue counts are not"))
    );

    #[cfg(feature = "edition-u18")]
    {
        let edition = text_policy::Edition::U18_0_2026;
        let bad_pin = "prose@1\ntp1:u18.0.0-e18.0-cldr49-r1:any:0000000000000000\n";
        assert!(check_destination_pins(bad_pin, edition).is_err());
        let good_pin = text_policy::Policy::parse_or_expand("prose@1", edition).unwrap();
        let bad_suffix = format!(
            "prose@1\n{}\nlet ok = pin.ends_with(\"00000000\");\n",
            good_pin.as_str()
        );
        assert!(
            check_destination_pins(&bad_suffix, edition)
                .unwrap_err()
                .contains("no listed pin has")
        );
    }
}
