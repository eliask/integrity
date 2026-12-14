#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;

use bounded_unicode::Edition;
use text_policy::{
    ACCOUNTING_EDITION, AdmissionRequirements, Budget, Execution, Exhaustion, FieldId,
    IngressConfig, Input, Limits, Outcome, PackId, PackSet, Profile, ProjectedSpan, Repertoire,
    ReportOptions, Span, Workspace,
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
    live_working_storage_bytes: u64,
    peak_working_storage_bytes: u64,
    live_optional_storage_bytes: u64,
    peak_optional_storage_bytes: u64,
    budget: Budget,
    workspace_retained_bytes: u64,
}

fn measure_single(
    scenario: &str,
    profile: &Profile,
    input: Input<'_>,
    budget: Budget,
    requirements: &AdmissionRequirements,
    options: &ReportOptions,
) -> Result<(Measurement, Option<String>), Box<dyn Error>> {
    let input_bytes = match input {
        Input::Str(s) => u64::try_from(s.len())?,
        Input::Utf8Bytes(b) | Input::Utf16LeBytes(b) | Input::Utf16BeBytes(b) => {
            u64::try_from(b.len())?
        }
        Input::Utf16Units(u) => u64::try_from(u.len())?.saturating_mul(2),
    };

    let mut exec = Execution::new(budget);
    let mut ws = Workspace::new();
    let handle = exec.register_source(input)?;
    let eval = profile.evaluate_into_with_requirements(
        handle,
        &mut exec,
        &mut ws,
        requirements,
        options,
    )?;

    let (outcome_label, ledger_len, accepted_preview) = match eval.outcome() {
        Outcome::Pass(accepted) => (
            String::from("Pass"),
            Some(accepted.ledger().len()),
            Some(accepted.as_str().to_owned()),
        ),
        Outcome::Refuse(refused) => (format!("Refuse({})", refused.reason()), None, None),
        Outcome::Incomplete(exhaustion) => (format!("Incomplete({exhaustion})"), None, None),
    };

    drop(eval);
    let workspace_retained_bytes = ws.retained_bytes();
    let usage = exec.usage();

    Ok((
        Measurement {
            scenario: String::from(scenario),
            input_bytes,
            outcome_label,
            ledger_len,
            work: usage.work(),
            optional_work: usage.optional_work(),
            live_working_storage_bytes: usage.live_working_storage_bytes(),
            peak_working_storage_bytes: usage.peak_working_storage_bytes(),
            live_optional_storage_bytes: usage.live_optional_storage_bytes(),
            peak_optional_storage_bytes: usage.peak_optional_storage_bytes(),
            budget,
            workspace_retained_bytes,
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
    println!(
        "  working_storage_bytes: live={}, {storage_line}, ws_retained={}",
        m.live_working_storage_bytes, m.workspace_retained_bytes,
    );
    println!(
        "  optional_storage_bytes: live={}, peak={} (budget: {:?})",
        m.live_optional_storage_bytes,
        m.peak_optional_storage_bytes,
        m.budget.optional_storage_bytes(),
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    println!("text-policy resource profile");
    println!(
        "edition: {} | accounting: {}",
        Edition::LATEST.id(),
        ACCOUNTING_EDITION
    );
    println!();

    let default_req = AdmissionRequirements::new();
    let default_opts = ReportOptions::new();

    // 1. Clean ASCII prose under prose@1 + latin@1
    let prose_latin = Profile::field("prose@1", PackSet::new([PackId::LATIN_V1])?)?;
    let ascii_input = "Plain ASCII field with no repairs.";
    let ascii_len = u64::try_from(ascii_input.len())?;
    let (m1, _) = measure_single(
        "1. Clean ASCII prose (prose@1 + latin@1)",
        &prose_latin,
        Input::str(ascii_input),
        Budget::for_max_input(ascii_len),
        &default_req,
        &default_opts,
    )?;
    if m1.outcome_label != "Pass" || m1.ledger_len != Some(0) {
        return fail("expected scenario 1 to Pass with 0 ledger records");
    }
    print_measurement(&m1, Budget::for_max_input(ascii_len), ascii_len);
    println!();

    // 2. Multilingual NFD + CJK input under prose@1 + MULTILINGUAL_LIMITED
    let prose_multi = Profile::field("prose@1", PackSet::MULTILINGUAL_LIMITED)?;
    let multi_input = "Příliš žluťoučký café\r\nΚαλημε\u{301}ρα　東京";
    let multi_len = u64::try_from(multi_input.len())?;
    let (m2, _) = measure_single(
        "2. Multilingual NFD + CJK (prose@1 + MULTILINGUAL_LIMITED)",
        &prose_multi,
        Input::str(multi_input),
        Budget::for_max_input(multi_len),
        &default_req,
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
            &default_req,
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
        &default_req,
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

    // 5. UTF-16LE BOM + NFC under evaluate_in with mandatory EditMap
    let utf16_profile = Profile::from_field(
        FieldId::PROSE_V1,
        Repertoire::packs(PackSet::new([PackId::LATIN_V1])?),
        Limits::empty(),
        IngressConfig::strip_encoded_signature(),
    )?;
    let mut utf16le_bytes = Vec::with_capacity(18);
    utf16le_bytes.extend_from_slice(&[0xFF, 0xFE]);
    for unit in "e\u{0301} @name".encode_utf16() {
        utf16le_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let utf16_len = u64::try_from(utf16le_bytes.len())?;
    let utf16_budget = Budget::for_max_input(utf16_len);
    let req_edit_map = AdmissionRequirements::new().with_require_edit_map(true);

    let mut exec5 = Execution::new(utf16_budget);
    let mut ws5 = Workspace::new();
    let h5 = exec5.register_source(Input::utf16_le_bytes(&utf16le_bytes))?;
    let root5_id = h5.id();
    let eval5 = utf16_profile.evaluate_into_with_requirements(
        h5,
        &mut exec5,
        &mut ws5,
        &req_edit_map,
        &default_opts,
    )?;
    let (ledger5_len, projected_note) = match eval5.outcome() {
        Outcome::Pass(accepted) => {
            let map = accepted
                .edit_map()
                .ok_or_else(|| ProfileError(String::from("missing mandatory EditMap")))?;
            let mention_orig = Span::new(root5_id, 8, 18)
                .ok_or_else(|| ProfileError(String::from("invalid UTF-16LE mention span")))?;
            let projected = map
                .project_span(mention_orig, &mut exec5.meter())
                .map_err(|ex| ProfileError(ex.to_string()))?;
            let note = match projected {
                ProjectedSpan::Exact(out_span) => {
                    format!("Exact([{}..{}))", out_span.start(), out_span.end())
                }
                other => return fail(format!("expected Exact projection, got {other:?}")),
            };
            (accepted.ledger().len(), note)
        }
        other => return fail(format!("expected scenario 5 to Pass, got {other:?}")),
    };
    drop(eval5);
    let u5 = exec5.usage();
    let m5 = Measurement {
        scenario: String::from(
            "5. UTF-16LE BOM + NFC with mandatory EditMap (prose@1 + strip_encoded_signature)",
        ),
        input_bytes: utf16_len,
        outcome_label: format!("Pass (projected @name -> {projected_note})"),
        ledger_len: Some(ledger5_len),
        work: u5.work(),
        optional_work: u5.optional_work(),
        live_working_storage_bytes: u5.live_working_storage_bytes(),
        peak_working_storage_bytes: u5.peak_working_storage_bytes(),
        live_optional_storage_bytes: u5.live_optional_storage_bytes(),
        peak_optional_storage_bytes: u5.peak_optional_storage_bytes(),
        budget: utf16_budget,
        workspace_retained_bytes: ws5.retained_bytes(),
    };
    print_measurement(&m5, utf16_budget, utf16_len);
    println!();

    // 6. Two-field composite Execution with Workspace reuse
    let label_latin = Profile::field("label@1", PackSet::new([PackId::LATIN_V1])?)?;
    let field_a = "  e\u{0301} Title  ";
    let field_b = "First line\r\nSecond line with café\u{200B}.";
    let total_input_len = u64::try_from(field_a.len() + field_b.len())?;
    let composite_budget = Budget::for_max_input(total_input_len);

    let mut exec6 = Execution::new(composite_budget);
    let mut ws6 = Workspace::new();

    let h6a = exec6.register_source(Input::str(field_a))?;
    let h6b = exec6.register_source(Input::str(field_b))?;

    let eval6a = label_latin.evaluate_into(h6a, &mut exec6, &mut ws6, &default_opts)?;
    let ledger6a = match eval6a.outcome() {
        Outcome::Pass(acc) => acc.ledger().len(),
        other => return fail(format!("expected composite field 1 to Pass, got {other:?}")),
    };
    drop(eval6a);
    let retained_after_a = ws6.retained_bytes();
    ws6.reset();

    let eval6b = prose_latin.evaluate_into(h6b, &mut exec6, &mut ws6, &default_opts)?;
    let ledger6b = match eval6b.outcome() {
        Outcome::Pass(acc) => acc.ledger().len(),
        other => return fail(format!("expected composite field 2 to Pass, got {other:?}")),
    };
    drop(eval6b);
    let retained_after_b = ws6.retained_bytes();
    let u6 = exec6.usage();
    let m6 = Measurement {
        scenario: format!(
            "6. Two-field composite Execution with Workspace reuse (ledgers: {ledger6a} + {ledger6b}, ws_after_1={retained_after_a})"
        ),
        input_bytes: total_input_len,
        outcome_label: String::from("Pass + Pass"),
        ledger_len: Some(ledger6a + ledger6b),
        work: u6.work(),
        optional_work: u6.optional_work(),
        live_working_storage_bytes: u6.live_working_storage_bytes(),
        peak_working_storage_bytes: u6.peak_working_storage_bytes(),
        live_optional_storage_bytes: u6.live_optional_storage_bytes(),
        peak_optional_storage_bytes: u6.peak_optional_storage_bytes(),
        budget: composite_budget,
        workspace_retained_bytes: retained_after_b,
    };
    print_measurement(&m6, composite_budget, total_input_len);

    Ok(())
}
