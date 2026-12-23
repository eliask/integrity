#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;

use text_policy::Edition;
use text_policy::{
    Admission, BomMode, Input, OperationError, Options, PackId, PackSet, Policy, PolicyBuilder,
    PresetId, Repertoire, Resource,
};

#[derive(Debug)]
struct ProfileError(String);

impl fmt::Display for ProfileError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

impl Error for ProfileError {}

fn fail<T>(msg: impl Into<String>) -> Result<T, Box<dyn Error>> {
    Err(Box::new(ProfileError(msg.into())))
}

struct Measurement {
    scenario: String,
    input_bytes: u64,
    outcome_label: String,
    ledger_len: Option<usize>,
    /// The smallest storage cap under which admission completes.
    storage_bytes: u64,
    options: Options,
}

fn measure_single(
    scenario: &str,
    profile: &Policy,
    input: Input<'_>,
    options: Options,
) -> Result<Measurement, Box<dyn Error>> {
    let input_bytes = match input {
        Input::Str(s) => u64::try_from(s.len())?,
        Input::Utf8Bytes(b) | Input::Utf16LeBytes(b) | Input::Utf16BeBytes(b) => {
            u64::try_from(b.len())?
        }
        Input::Utf16Units(u) => u64::try_from(u.len())?.saturating_mul(2),
        _ => return Err("an input form this profile does not measure".into()),
    };

    let admission = profile.admit(input, &options)?;

    let (outcome_label, ledger_len) = match &admission {
        Admission::Pass(accepted) => (String::from("Pass"), Some(accepted.repairs().len())),
        Admission::Refuse(refused) => {
            let first = refused
                .violations()
                .first()
                .map(|violation| violation.reason().describe(profile.edition()).to_string())
                .unwrap_or_default();
            (format!("Refuse({first})"), None)
        }
    };

    // Every storage cap below the smallest that completes gives the storage capacity error.
    let (mut low, mut high) = (0, options.storage_bytes());
    while low < high {
        let mid = low + (high - low) / 2;
        match profile.admit(input, &options.with_storage_bytes(mid)) {
            Ok(_) => high = mid,
            Err(OperationError::Capacity {
                resource: Resource::Storage,
                ..
            }) => low = mid + 1,
            Err(err) => return Err(err.into()),
        }
    }
    if profile.admit(input, &options.with_storage_bytes(low))? != admission {
        return fail(format!(
            "{scenario}: the result at the smallest storage cap differs"
        ));
    }

    Ok(Measurement {
        scenario: String::from(scenario),
        input_bytes,
        outcome_label,
        ledger_len,
        storage_bytes: low,
        options,
    })
}

fn print_measurement(m: &Measurement, default_options: Options, len: u64) {
    let ledger_text = match m.ledger_len {
        Some(len) => len.to_string(),
        None => String::from("n/a"),
    };
    let default_storage = default_options.storage_bytes();
    let headroom = i128::from(default_storage) - i128::from(m.storage_bytes);
    let run_cap = if m.options == default_options {
        String::new()
    } else {
        format!("run cap: {}; ", m.options.storage_bytes())
    };

    println!("[{}]", m.scenario);
    println!(
        "  input_bytes: {} | outcome: {} | repair_ledger_len: {}",
        m.input_bytes, m.outcome_label, ledger_text
    );
    println!(
        "  storage needed: {} ({run_cap}for_max_input({len}): {default_storage}, headroom: {headroom:+})",
        m.storage_bytes
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("text-policy resource profile");
    println!("edition: {}", Edition::U18_0_2026.id());
    println!();

    // 1. Clean ASCII prose under prose@1 + latin-text@1
    let prose_latin = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::new([PackId::LATIN_TEXT_V1])?))
        .build()?;
    let ascii_input = "Plain ASCII field with no repairs.";
    let ascii_len = u64::try_from(ascii_input.len())?;
    let m1 = measure_single(
        "1. Clean ASCII prose (prose@1 + latin-text@1)",
        &prose_latin,
        Input::str(ascii_input),
        Options::for_max_input(ascii_len),
    )?;
    if m1.outcome_label != "Pass" || m1.ledger_len != Some(0) {
        return fail("expected scenario 1 to Pass with 0 ledger records");
    }
    print_measurement(&m1, Options::for_max_input(ascii_len), ascii_len);
    println!();

    // 2. Multilingual NFD + CJK input under prose@1 with the Latin, Greek, Cyrillic and CJK packs
    let prose_multi = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::new([
            PackId::LATIN_TEXT_V1,
            PackId::GREEK_TEXT_V1,
            PackId::CYRILLIC_TEXT_V1,
            PackId::EAST_ASIAN_TEXT_V1,
        ])?))
        .build()?;
    let multi_input = "Příliš žluťoučký café\r\nΚαλημε\u{301}ρα　東京";
    let multi_len = u64::try_from(multi_input.len())?;
    let m2 = measure_single(
        "2. Multilingual NFD + CJK (prose@1 + latin-text@1, greek-text@1, cyrillic-text@1, east-asian-text@1)",
        &prose_multi,
        Input::str(multi_input),
        Options::for_max_input(multi_len),
    )?;
    if m2.outcome_label != "Pass" {
        return fail(format!(
            "expected scenario 2 to Pass, got {}",
            m2.outcome_label
        ));
    }
    print_measurement(&m2, Options::for_max_input(multi_len), multi_len);
    println!();

    // 3. Worst-case non-adjacent repair ledger scaling vs coalesced CR run
    for (label, input, raise_storage) in [
        (
            "3a. Non-adjacent CR x100 (\"a\\r\" * 100)",
            "a\r".repeat(100),
            false,
        ),
        (
            "3b. Non-adjacent CR x1_000 (\"a\\r\" * 1_000)",
            "a\r".repeat(1_000),
            true,
        ),
        (
            "3c. Non-adjacent CR x10_000 (\"a\\r\" * 10_000)",
            "a\r".repeat(10_000),
            true,
        ),
        (
            "3d. Coalesced CR x10_000 (\"\\r\" * 10_000)",
            "\r".repeat(10_000),
            true,
        ),
    ] {
        let len = u64::try_from(input.len())?;
        let defaults = Options::for_max_input(len);
        let run_options = if raise_storage {
            defaults.with_storage_bytes(8 * 1024 * 1024)
        } else {
            defaults
        };
        let m = measure_single(label, &prose_latin, Input::str(input.as_str()), run_options)?;
        if m.outcome_label != "Pass" {
            return fail(format!("expected {label} to Pass, got {}", m.outcome_label));
        }
        print_measurement(&m, defaults, len);
        println!();
    }

    // 4. Combining-mark flood: bounded storage under its default caps, and not evaluated one
    // byte over the input cap.
    let mut dos_input = String::with_capacity(1 + 4_096 * 2);
    dos_input.push('a');
    for _ in 0..4_096 {
        dos_input.push('\u{0301}');
    }
    let dos_len = u64::try_from(dos_input.len())?;
    let m4 = measure_single(
        "4. Combining-mark flood (\"a\" + U+0301 * 4_096)",
        &prose_latin,
        Input::str(dos_input.as_str()),
        Options::for_max_input(dos_len),
    )?;
    print_measurement(&m4, Options::for_max_input(dos_len), dos_len);
    let limit = dos_len - 1;
    match prose_latin.admit(dos_input.as_str(), &Options::for_max_input(limit)) {
        Err(err @ OperationError::InputTooLarge { .. }) => {
            println!("  one byte over the cap: {err}")
        }
        other => {
            return fail(format!(
                "expected scenario 4 over the input cap to be refused, got {other:?}"
            ));
        }
    }
    println!();

    // 5. UTF-16LE BOM + NFC
    let utf16_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::new([PackId::LATIN_TEXT_V1])?))
        .bom(BomMode::StripEncodedSignature)
        .build()?;
    let mut utf16le_bytes = Vec::with_capacity(18);
    utf16le_bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in "e\u{0301} @name".encode_utf16() {
        utf16le_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let utf16_len = u64::try_from(utf16le_bytes.len())?;
    let m5 = measure_single(
        "5. UTF-16LE BOM + NFC (prose@1 + strip_encoded_signature)",
        &utf16_profile,
        Input::utf16_le_bytes(&utf16le_bytes),
        Options::for_max_input(utf16_len),
    )?;
    if m5.outcome_label != "Pass" {
        return fail(format!(
            "expected scenario 5 to Pass, got {}",
            m5.outcome_label
        ));
    }
    print_measurement(&m5, Options::for_max_input(utf16_len), utf16_len);

    Ok(())
}
