//! Reproducible Unicode 18.0.0 table generator for this module.
//!
//! The data comes from the Unicode 18.0.0 UCD (Unicode-3.0). The code is
//! adapted and modified from `unicode-normalization` 0.1.26 (MIT OR Apache-2.0).
//! See `text-policy/tools/README.md` for regeneration and `LICENSES.md` for notices.
//!
//! This standalone program writes to the output directory passed as its second
//! argument.
//!
//! Pass a UCD directory containing `UnicodeData.txt` and
//! `DerivedNormalizationProps.txt`. The latter supplies
//! `Full_Composition_Exclusion`, which is required for correct NFC output.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_SCALAR: u32 = 0x10_FFFF;

#[derive(Debug)]
struct UnicodeData {
    combining_classes: BTreeMap<u32, u8>,
    decompositions: Vec<(u32, Vec<u32>)>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("normalization table generation failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let input_dir = PathBuf::from(args.next().ok_or(usage())?);
    let output_dir = PathBuf::from(args.next().ok_or(usage())?);
    if args.next().is_some() {
        return Err(usage());
    }

    let data = parse_unicode_data(&input_dir.join("UnicodeData.txt"))?;
    let exclusions =
        parse_composition_exclusions(&input_dir.join("DerivedNormalizationProps.txt"))?;
    validate_decomposition_graph(&data)?;
    write_tables(&output_dir, &data, &exclusions)
}

fn usage() -> String {
    "usage: generate.rs <ucd-directory> <normalization-output-directory>".to_owned()
}

fn parse_unicode_data(path: &Path) -> Result<UnicodeData, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut combining_classes = BTreeMap::new();
    let mut decompositions = Vec::new();
    let mut previous = None;

    for (line_number, raw_line) in text.lines().enumerate() {
        let line_number = line_number + 1;
        if raw_line.trim().is_empty() {
            continue;
        }
        let fields = raw_line.split(';').collect::<Vec<_>>();
        if fields.len() < 6 {
            return Err(format!(
                "{}:{line_number}: UnicodeData row has too few fields",
                path.display()
            ));
        }
        // UnicodeData includes the surrogate rows for completeness.  They
        // are not Unicode scalar values and must never enter a normalization
        // table, but they are valid code-point records to parse.
        let codepoint = parse_codepoint(fields[0], path, line_number)?;
        if previous.is_some_and(|old| codepoint <= old) {
            return Err(format!(
                "{}:{line_number}: code points are not strictly increasing",
                path.display()
            ));
        }
        previous = Some(codepoint);

        let combining_class = fields[3].parse::<u8>().map_err(|error| {
            format!(
                "{}:{line_number}: invalid canonical combining class {:?}: {error}",
                path.display(),
                fields[3]
            )
        })?;
        if combining_class != 0 {
            combining_classes.insert(codepoint, combining_class);
        }

        let decomposition = fields[5].trim();
        if decomposition.is_empty() || decomposition.starts_with('<') {
            continue;
        }
        let values = decomposition
            .split_whitespace()
            .map(|raw| parse_scalar(raw, path, line_number))
            .collect::<Result<Vec<_>, _>>()?;
        if values.is_empty() {
            return Err(format!(
                "{}:{line_number}: empty canonical decomposition",
                path.display()
            ));
        }
        decompositions.push((codepoint, values));
    }

    Ok(UnicodeData {
        combining_classes,
        decompositions,
    })
}

fn parse_composition_exclusions(path: &Path) -> Result<BTreeSet<u32>, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut exclusions = BTreeSet::new();
    for (line_number, raw_line) in text.lines().enumerate() {
        let line_number = line_number + 1;
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split(';');
        let range = fields.next().unwrap_or("").trim();
        let property = fields.next().unwrap_or("").trim();
        if property != "Full_Composition_Exclusion" {
            continue;
        }
        let (start, end) = parse_range(range, path, line_number)?;
        for codepoint in start..=end {
            exclusions.insert(codepoint);
        }
    }
    if exclusions.is_empty() {
        return Err(format!(
            "{}: Full_Composition_Exclusion is empty or absent",
            path.display()
        ));
    }
    Ok(exclusions)
}

fn validate_decomposition_graph(data: &UnicodeData) -> Result<(), String> {
    let mappings = data
        .decompositions
        .iter()
        .map(|(codepoint, values)| (*codepoint, values.as_slice()))
        .collect::<BTreeMap<_, _>>();
    let mut done = BTreeSet::new();

    // Use an explicit DFS stack rather than recursive calls. This makes a
    // corrupt generated input incapable of exhausting the generator stack.
    for &codepoint in mappings.keys() {
        if done.contains(&codepoint) {
            continue;
        }
        let mut active = BTreeSet::new();
        let mut work = vec![(codepoint, false)];
        while let Some((current, exit)) = work.pop() {
            if exit {
                active.remove(&current);
                done.insert(current);
                continue;
            }
            if done.contains(&current) {
                continue;
            }
            if !active.insert(current) {
                return Err(format!("canonical decomposition cycle at U+{current:04X}"));
            }
            work.push((current, true));
            if let Some(values) = mappings.get(&current) {
                for &child in values.iter().rev() {
                    if mappings.contains_key(&child) && !done.contains(&child) {
                        work.push((child, false));
                    }
                }
            }
        }
    }
    Ok(())
}

fn parse_range(raw: &str, path: &Path, line_number: usize) -> Result<(u32, u32), String> {
    let mut parts = raw.split("..");
    let start = parse_codepoint(parts.next().unwrap_or(""), path, line_number)?;
    let end = match parts.next() {
        Some(raw_end) => parse_codepoint(raw_end, path, line_number)?,
        None => start,
    };
    if parts.next().is_some() || start > end {
        return Err(format!(
            "{}:{line_number}: invalid Unicode range {raw:?}",
            path.display()
        ));
    }
    Ok((start, end))
}

fn parse_scalar(raw: &str, path: &Path, line_number: usize) -> Result<u32, String> {
    let value = parse_codepoint(raw, path, line_number)?;
    if (0xD800..=0xDFFF).contains(&value) {
        return Err(format!(
            "{}:{line_number}: non-scalar code point U+{value:04X}",
            path.display()
        ));
    }
    Ok(value)
}

fn parse_codepoint(raw: &str, path: &Path, line_number: usize) -> Result<u32, String> {
    let value = u32::from_str_radix(raw.trim(), 16).map_err(|error| {
        format!(
            "{}:{line_number}: invalid Unicode scalar {raw:?}: {error}",
            path.display()
        )
    })?;
    if value > MAX_SCALAR {
        return Err(format!(
            "{}:{line_number}: code point outside Unicode U+{value:04X}",
            path.display()
        ));
    }
    Ok(value)
}

fn write_tables(
    output_dir: &Path,
    data: &UnicodeData,
    exclusions: &BTreeSet<u32>,
) -> Result<(), String> {
    fs::create_dir_all(output_dir).map_err(|error| format!("{}: {error}", output_dir.display()))?;

    let mut combining_class = String::from(
        "// Generated from Unicode 18.0.0 UnicodeData.txt; do not edit by hand.\n\
#![allow(missing_docs)]\n\n\
// Packed as (codepoint << 8) | combining_class.\n\
#[rustfmt::skip]\n\
pub(crate) static CANONICAL_COMBINING_CLASS: &[u32] = &[\n",
    );
    for (&codepoint, &class) in &data.combining_classes {
        let packed = (codepoint << 8) | u32::from(class);
        writeln!(combining_class, "    0x{packed:X},").unwrap();
    }
    combining_class.push_str("];\n");

    let mut decomposition_keys = String::from(
        "// Generated from Unicode 18.0.0 UnicodeData.txt; do not edit by hand.\n\
#![allow(missing_docs)]\n\n\
#[rustfmt::skip]\n\
pub(crate) static CANONICAL_DECOMPOSITION_KEYS: &[u32] = &[\n",
    );
    let mut decomposition_offsets = String::from(
        "\n#[rustfmt::skip]\npub(crate) static CANONICAL_DECOMPOSITION_OFFSETS: &[u16] = &[\n",
    );
    let mut flattened = Vec::new();
    for &(codepoint, ref values) in &data.decompositions {
        let offset = u16::try_from(flattened.len())
            .map_err(|_| format!("decomposition char table exceeds u16::MAX: {}", flattened.len()))?;
        writeln!(decomposition_keys, "    0x{codepoint:X},").unwrap();
        writeln!(decomposition_offsets, "    {offset},").unwrap();
        flattened.extend(values.iter().copied());
    }
    let end_offset = u16::try_from(flattened.len())
        .map_err(|_| format!("decomposition char table exceeds u16::MAX: {}", flattened.len()))?;
    writeln!(decomposition_offsets, "    {end_offset},\n];").unwrap();
    let mut decomposition = decomposition_keys;
    decomposition.push_str("];\n");
    decomposition.push_str(&decomposition_offsets);
    decomposition.push_str(
        "\n#[rustfmt::skip]\npub(crate) static CANONICAL_DECOMPOSITION_CHARS: &[u32] = &[\n",
    );
    for value in flattened {
        writeln!(decomposition, "    0x{value:X},").unwrap();
    }
    decomposition.push_str("];\n");

    let mut composition_pairs = data
        .decompositions
        .iter()
        .filter_map(|&(composite, ref values)| {
            if values.len() == 2 && !exclusions.contains(&composite) {
                Some((values[0], values[1], composite))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    composition_pairs.sort_unstable();
    composition_pairs.dedup();

    // A canonical composition pair must begin with a starter.  Rejecting an
    // unexpected UCD row is safer than silently emitting an invalid NFC table.
    for &(first, _, composite) in &composition_pairs {
        if data.combining_classes.get(&first).copied().unwrap_or(0) != 0 {
            return Err(format!(
                "canonical composition U+{composite:04X} begins with non-starter U+{first:04X}"
            ));
        }
    }

    let mut composition = String::from(
        "// Generated from Unicode 18.0.0 UnicodeData.txt and\n\
// DerivedNormalizationProps.txt (Full_Composition_Exclusion).\n\
#![allow(missing_docs)]\n\n\
// Packed as (first << 42) | (second << 21) | composite.\n\
#[rustfmt::skip]\n\
pub(crate) static COMPOSITION: &[u64] = &[\n",
    );
    for (first, second, composite) in composition_pairs {
        let packed = (u64::from(first) << 42) | (u64::from(second) << 21) | u64::from(composite);
        writeln!(composition, "    0x{packed:X},").unwrap();
    }
    composition.push_str("];\n");

    write(output_dir.join("combining_class.rs"), combining_class)?;
    write(output_dir.join("decomposition.rs"), decomposition)?;
    write(output_dir.join("composition.rs"), composition)?;
    Ok(())
}

fn write(path: PathBuf, contents: String) -> Result<(), String> {
    fs::write(&path, contents).map_err(|error| format!("{}: {error}", path.display()))
}
