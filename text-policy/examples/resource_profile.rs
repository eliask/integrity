#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;

use text_policy::Edition;
use text_policy::{
    ACCOUNTING_EDITION, BomMode, Budget, Exhaustion, Input, Outcome, PackId, PackSet, Policy,
    PolicyBuilder, PresetId, Repertoire, ReportOptions,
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
    work: u64,
    optional_work: u64,
    peak_working_storage_bytes: u64,
    peak_optional_storage_bytes: u64,
    budget: Budget,
}

fn measure_single(
    scenario: &str,
    profile: &Policy,
    input: Input<'_>,
    budget: Budget,
    options: &ReportOptions,
) -> Result<(Measurement, Option<String>), Box<dyn Error>> {
    let input_bytes = match input {
        Input::Str(s) => u64::try_from(s.len())?,
        Input::Utf8Bytes(b) | Input::Utf16LeBytes(b) | Input::Utf16BeBytes(b) => {
            u64::try_from(b.len())?
        }
        Input::Utf16Units(u) => u64::try_from(u.len())?.saturating_mul(2),
    };

    let eval = profile.evaluate_with_options(input, budget, options);

    let (outcome_label, ledger_len, accepted_preview) = match eval.outcome() {
        Outcome::Pass(accepted) => (
            String::from("Pass"),
            Some(accepted.ledger().len()),
            Some(accepted.as_str().to_owned()),
        ),
        Outcome::Refuse(refused) => (
            format!("Refuse({})", refused.reason().describe(eval.edition())),
            None,
            None,
        ),
        Outcome::Incomplete(exhaustion) => (format!("Incomplete({exhaustion})"), None, None),
    };

    let usage = eval.report().usage();

    Ok((
        Measurement {
            scenario: String::from(scenario),
            input_bytes,
            outcome_label,
            ledger_len,
            work: usage.work(),
            optional_work: usage.optional_work(),
            peak_working_storage_bytes: usage.peak_working_storage_bytes(),
            peak_optional_storage_bytes: usage.peak_optional_storage_bytes(),
            budget,
        },
        accepted_preview,
    ))
}

fn format_budget_cmp(
    label: &str,
    used: u64,
    run_budget: u64,
    default_budget: u64,
    len: u64,
) -> String {
    let diff = i128::from(default_budget) - i128::from(used);
    if run_budget == default_budget {
        format!("{label}: {used} (for_max_input({len}): {default_budget}, headroom: {diff:+})")
    } else {
        format!(
            "{label}: {used} (run_budget: {run_budget}; for_max_input({len}): {default_budget}, diff: {diff:+})"
        )
    }
}

fn print_measurement(m: &Measurement, default_budget: Budget, budget_len: u64) {
    let ledger_text = match m.ledger_len {
        Some(len) => len.to_string(),
        None => String::from("n/a"),
    };
    let work_line = format_budget_cmp(
        "work",
        m.work,
        m.budget.work(),
        default_budget.work(),
        budget_len,
    );
    let storage_line = format_budget_cmp(
        "peak",
        m.peak_working_storage_bytes,
        m.budget.working_storage_bytes(),
        default_budget.working_storage_bytes(),
        budget_len,
    );

    println!("[{}]", m.scenario);
    println!(
        "  input_bytes: {} | outcome: {} | repair_ledger_len: {}",
        m.input_bytes, m.outcome_label, ledger_text
    );
    println!(
        "  {work_line} | optional_work: {} (budget: {:?})",
        m.optional_work,
        m.budget.optional_work(),
    );
    println!("  working_storage_bytes: {storage_line}");
    println!(
        "  optional_storage_bytes: peak={} (budget: {:?})",
        m.peak_optional_storage_bytes,
        m.budget.optional_storage_bytes(),
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("text-policy resource profile");
    println!(
        "edition: {} | accounting: {}",
        Edition::U18_0_2026.id(),
        ACCOUNTING_EDITION
    );
    println!();

    let default_opts = ReportOptions::new();

    // 1. Clean ASCII prose under prose@1 + latin@1
    let prose_latin = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::new([PackId::LATIN_V1])?))
        .build()?;
    let ascii_input = "Plain ASCII field with no repairs.";
    let ascii_len = u64::try_from(ascii_input.len())?;
    let (m1, _) = measure_single(
        "1. Clean ASCII prose (prose@1 + latin@1)",
        &prose_latin,
        Input::str(ascii_input),
        Budget::for_max_input(ascii_len),
        &default_opts,
    )?;
    if m1.outcome_label != "Pass" || m1.ledger_len != Some(0) {
        return fail("expected scenario 1 to Pass with 0 ledger records");
    }
    print_measurement(&m1, Budget::for_max_input(ascii_len), ascii_len);
    println!();

    // 2. Multilingual NFD + CJK input under prose@1 + MULTILINGUAL_LIMITED
    let prose_multi = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::MULTILINGUAL_LIMITED))
        .build()?;
    let multi_input = "Příliš žluťoučký café\r\nΚαλημε\u{301}ρα　東京";
    let multi_len = u64::try_from(multi_input.len())?;
    let (m2, _) = measure_single(
        "2. Multilingual NFD + CJK (prose@1 + MULTILINGUAL_LIMITED)",
        &prose_multi,
        Input::str(multi_input),
        Budget::for_max_input(multi_len),
        &default_opts,
    )?;
    if m2.outcome_label != "Pass" {
        return fail(format!(
            "expected scenario 2 to Pass, got {}",
            m2.outcome_label
        ));
    }
    print_measurement(&m2, Budget::for_max_input(multi_len), multi_len);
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
        let default_b = Budget::for_max_input(len);
        let run_b = if raise_storage {
            default_b.with_working_storage_bytes(8 * 1024 * 1024)
        } else {
            default_b
        };
        let (m, _) = measure_single(
            label,
            &prose_latin,
            Input::str(input.as_str()),
            run_b,
            &default_opts,
        )?;
        if m.outcome_label != "Pass" {
            return fail(format!("expected {label} to Pass, got {}", m.outcome_label));
        }
        print_measurement(&m, default_b, len);
        println!();
    }

    // 4. Combining-mark DoS input under tight budget
    let mut dos_input = String::with_capacity(1 + 4_096 * 2);
    dos_input.push('a');
    for _ in 0..4_096 {
        dos_input.push('\u{0301}');
    }
    let dos_default = Budget::for_max_input(12_289);
    let dos_budget = dos_default.with_work(256);
    let (m4, accepted_dos) = measure_single(
        "4. Combining-mark DoS (\"a\" + U+0301 * 4_096, work=256)",
        &prose_latin,
        Input::str(dos_input.as_str()),
        dos_budget,
        &default_opts,
    )?;
    if accepted_dos.is_some() {
        return fail("combining-mark DoS evaluation must not expose accepted text");
    }
    if m4.outcome_label != format!("Incomplete({})", Exhaustion::Work) {
        return fail(format!(
            "expected scenario 4 to return Incomplete(Work), got {}",
            m4.outcome_label
        ));
    }
    print_measurement(&m4, dos_default, 12_289);
    println!();

    // 5. UTF-16LE BOM + NFC
    let utf16_profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(PackSet::new([PackId::LATIN_V1])?))
        .bom(BomMode::StripEncodedSignature)
        .build()?;
    let mut utf16le_bytes = Vec::with_capacity(18);
    utf16le_bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in "e\u{0301} @name".encode_utf16() {
        utf16le_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let utf16_len = u64::try_from(utf16le_bytes.len())?;
    let (m5, _) = measure_single(
        "5. UTF-16LE BOM + NFC (prose@1 + strip_encoded_signature)",
        &utf16_profile,
        Input::utf16_le_bytes(&utf16le_bytes),
        Budget::for_max_input(utf16_len),
        &default_opts,
    )?;
    if m5.outcome_label != "Pass" {
        return fail(format!(
            "expected scenario 5 to Pass, got {}",
            m5.outcome_label
        ));
    }
    print_measurement(&m5, Budget::for_max_input(utf16_len), utf16_len);

    Ok(())
}
