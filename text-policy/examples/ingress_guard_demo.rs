use std::error::Error;
use std::fmt;

use bounded_unicode::Edition;
use text_policy::{
    Accepted, AdmissionRequirements, Attribution, Budget, DecidingTarget, Execution, FieldId,
    Input, Outcome, PackId, PackSet, PolicyBuilder, PolicySpec, Profile, ProjectedSpan, Repertoire,
    ReportOptions, ResolvedPolicy, RuleId, SectionState, Span, Workspace,
};

#[derive(Debug)]
struct DemoCheckError(String);

impl fmt::Display for DemoCheckError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

impl Error for DemoCheckError {}

fn fail<T>(msg: &str) -> Result<T, Box<dyn Error>> {
    Err(Box::new(DemoCheckError(msg.to_owned())))
}

fn map_exhaustion(err: text_policy::Exhaustion) -> Box<dyn Error> {
    Box::new(DemoCheckError(err.to_string()))
}

fn format_attribution(attr: &Attribution) -> String {
    match attr {
        Attribution::Exact(span) => format!("exact [{}..{})", span.start(), span.end()),
        Attribution::Covering(span) => format!("covering [{}..{})", span.start(), span.end()),
        Attribution::Disjoint(set) => {
            let parts: Vec<String> = set
                .spans()
                .iter()
                .map(|s| format!("[{}..{})", s.start(), s.end()))
                .collect();
            format!("disjoint {}", parts.join(", "))
        }
        Attribution::Inserted(anchor) => format!("inserted @{}", anchor.offset()),
        Attribution::Unavailable => String::from("unavailable"),
        _ => String::from("other"),
    }
}

fn run_five_traps(profile: &Profile, resolved: &ResolvedPolicy) -> Result<(), Box<dyn Error>> {
    println!("== 1. Five real-world ingress-guard traps ==");
    println!(
        "Policy: field={:?}, edition={}, digest={}",
        resolved.field_id().map(|id| id.as_str().to_owned()),
        Edition::LATEST.id(),
        profile.policy_digest_hex()?,
    );

    let standard_budget = Budget::for_max_input(1024);

    // Trap 1: Hidden Unicode Tag smuggling
    let tag_input = "Summarize this\u{E0041}\u{E0042}";
    let tag_eval = profile.evaluate(tag_input, standard_budget);
    match tag_eval.outcome() {
        Outcome::Refuse(refused) => {
            if refused.deciding_refusal().target() != &DecidingTarget::Rule(RuleId::TAG_PAYLOADS_V1)
            {
                return fail("expected tag-payloads@1 refusal");
            }
            println!(
                "  [1] Tag smuggling -> Refuse ({}) at {}",
                refused.reason(),
                format_attribution(refused.attribution()),
            );
        }
        _ => return fail("expected tag smuggling input to be refused"),
    }

    // Trap 2: Bidi spoofing
    let bidi_input = "pay\u{202E}txt";
    let bidi_eval = profile.evaluate(bidi_input, standard_budget);
    match bidi_eval.outcome() {
        Outcome::Refuse(refused) => {
            if refused.deciding_refusal().target()
                != &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
            {
                return fail("expected bidi-controls@1 refusal");
            }
            println!(
                "  [2] Bidi spoofing -> Refuse ({}) at {}",
                refused.reason(),
                format_attribution(refused.attribution()),
            );
        }
        _ => return fail("expected bidi spoofing input to be refused"),
    }

    // Trap 3: Mixed-script homograph ('а' is Cyrillic U+0430)
    let homograph_input = "p\u{0430}ypal";
    let homograph_eval = profile.evaluate(homograph_input, standard_budget);
    match homograph_eval.outcome() {
        Outcome::Refuse(refused) => {
            if refused.deciding_refusal().target()
                != &DecidingTarget::Rule(RuleId::MIXED_SCRIPT_WORDS_V1)
            {
                return fail("expected mixed-script-words@1 refusal");
            }
            println!(
                "  [3] Mixed-script homograph -> Refuse ({}) at {}",
                refused.reason(),
                format_attribution(refused.attribution()),
            );
        }
        _ => return fail("expected mixed-script homograph to be refused"),
    }

    // Trap 4: Messy copy-paste repaired and verified via RepairLedger::replay
    let paste_input = "Line 1\r\nCaf\u{00E9}\u{200B}e\u{0301}";
    let paste_eval = profile.evaluate(paste_input, standard_budget);
    match paste_eval.outcome() {
        Outcome::Pass(accepted) => {
            let accepted: &Accepted<'_> = accepted;
            let replayed = accepted.ledger().replay(paste_input, resolved)?;
            if replayed != accepted.as_str() {
                return fail("ledger replay did not reproduce accepted output");
            }
            let rules: Vec<&str> = accepted
                .ledger()
                .records()
                .iter()
                .map(|r| r.rule().as_str())
                .collect();
            println!(
                "  [4] Messy copy-paste -> Pass ({:?}), {} repairs [{}], replay verified",
                accepted.as_str(),
                accepted.ledger().len(),
                rules.join(", "),
            );
        }
        _ => return fail("expected messy copy-paste to pass after repairs"),
    }

    // Trap 5: Combining-mark DoS under tight Budget -> Incomplete without partial output
    let mut combining_dos = String::from("a");
    for _ in 0..256 {
        combining_dos.push('\u{0301}');
    }
    let tight_budget = Budget::for_max_input(1024).with_work(128);
    let dos_eval = profile.evaluate(combining_dos.as_str(), tight_budget);
    if dos_eval.accepted().is_some() {
        return fail("incomplete evaluation must not expose accepted output");
    }
    match dos_eval.outcome() {
        Outcome::Incomplete(exhaustion) => {
            println!("  [5] Combining-mark DoS -> Incomplete ({exhaustion}), no partial output");
        }
        _ => return fail("expected combining-mark DoS input to return Incomplete"),
    }

    Ok(())
}

fn run_mention_projection(profile: &Profile) -> Result<(), Box<dyn Error>> {
    println!("\n== 2. Structured annotation / mention projection ==");
    let draft = "e\u{0301} @alice";
    let eval = profile.evaluate_with_options(
        draft,
        Budget::for_max_input(256),
        &ReportOptions::new().edit_map(true),
    );
    let Outcome::Pass(accepted) = eval.outcome() else {
        return fail("expected mention draft to pass");
    };
    let Some(edit_map) = accepted.edit_map() else {
        return fail("expected EditMap when edit_map(true) was requested");
    };
    let orig_id = edit_map.original_source().id();
    let mut meter_exec = Execution::new(Budget::for_max_input(64));

    // "@alice" starts at byte 4 ("e" + U+0301 + " ") and ends at byte 10.
    let Some(mention_span) = Span::new(orig_id, 4, 10) else {
        return fail("invalid mention span");
    };
    let projected_mention = edit_map
        .project_span(mention_span, &mut meter_exec.meter())
        .map_err(map_exhaustion)?;
    match projected_mention {
        ProjectedSpan::Exact(out_span) => {
            let slice = out_span
                .as_usize_range()
                .and_then(|r| accepted.as_str().get(r))
                .ok_or_else(|| {
                    DemoCheckError(String::from("projected mention range out of bounds"))
                })?;
            println!(
                "  Original [4..10) -> Exact [{}..{}) ({slice:?}) in {:?}",
                out_span.start(),
                out_span.end(),
                accepted.as_str(),
            );
        }
        _ => return fail("expected Exact projection for @alice"),
    }

    // Splitting inside "e\u{0301}" ([0..3)) at [0..1) must report Ambiguous instead of shifting.
    let Some(split_span) = Span::new(orig_id, 0, 1) else {
        return fail("invalid split span");
    };
    let projected_split = edit_map
        .project_span(split_span, &mut meter_exec.meter())
        .map_err(map_exhaustion)?;
    match projected_split {
        ProjectedSpan::Ambiguous { covering } => {
            println!(
                "  Split boundary [0..1) inside e+U+0301 -> Ambiguous covering [{}..{}) (refused shift)",
                covering.start(),
                covering.end(),
            );
        }
        _ => return fail("expected Ambiguous projection for split normalized cluster"),
    }

    Ok(())
}

fn evaluate_two_fields(
    profile: &Profile,
    field1_options: &ReportOptions,
    budget: Budget,
) -> Result<(String, SectionState, String), Box<dyn Error>> {
    let mut exec = Execution::new(budget);
    let mut ws = Workspace::new();

    let h1 = exec.register_source(Input::str("e\u{0301} @alice"))?;
    let h2 = exec.register_source(Input::str("ok\r\nline"))?;

    let req_edit_map = AdmissionRequirements::new().with_require_edit_map(true);
    let ev1 = profile.evaluate_into_with_requirements(
        h1,
        &mut exec,
        &mut ws,
        &req_edit_map,
        field1_options,
    )?;
    let out1 = match ev1.outcome() {
        Outcome::Pass(acc) => {
            let Some(map) = acc.edit_map() else {
                return fail("AdmissionRequirements required EditMap on field 1");
            };
            let orig_id = map.original_source().id();
            let Some(span) = Span::new(orig_id, 4, 10) else {
                return fail("invalid facet span");
            };
            let projected = map
                .project_span(span, &mut exec.meter())
                .map_err(map_exhaustion)?;
            if !matches!(projected, ProjectedSpan::Exact(_)) {
                return fail("expected Exact projection on field 1");
            }
            acc.as_str().to_owned()
        }
        _ => return fail("expected field 1 to pass"),
    };
    let obs_state1 = ev1.report().observations_state();
    drop(ev1);
    ws.reset();

    let ev2 = profile.evaluate_into(h2, &mut exec, &mut ws, &ReportOptions::new())?;
    let out2 = match ev2.outcome() {
        Outcome::Pass(acc) => acc.as_str().to_owned(),
        _ => return fail("expected field 2 to pass"),
    };

    Ok((out1, obs_state1, out2))
}

fn run_shared_execution_isolation(profile: &Profile) -> Result<(), Box<dyn Error>> {
    println!("\n== 3. Multi-field shared Execution budget isolation ==");
    // Budget::new() leaves optional pools unset (0 on shared Execution), so field 1's optional
    // diagnostics cannot consume mandatory resources needed by field 2.
    let shared_budget = Budget::new()
        .with_input_bytes(256)
        .with_output_bytes(256)
        .with_working_storage_bytes(32_768)
        .with_work(10_000);

    let minimal = ReportOptions::new()
        .counts(false)
        .findings(0)
        .observations(0)
        .edit_map(false);
    let diagnostic = ReportOptions::new()
        .counts(true)
        .findings(64)
        .observations(64)
        .refused_candidate(true)
        .edit_map(true);

    let (out1_min, obs_min, out2_min) = evaluate_two_fields(profile, &minimal, shared_budget)?;
    let (out1_diag, obs_diag, out2_diag) =
        evaluate_two_fields(profile, &diagnostic, shared_budget)?;

    if out1_min != out1_diag || out2_min != out2_diag {
        return fail("field 1 reporting options changed admission outputs");
    }
    println!("  Field 1 (minimal opts):    out={out1_min:?}, observations={obs_min:?}");
    println!("  Field 1 (diagnostic opts): out={out1_diag:?}, observations={obs_diag:?}");
    println!("  Field 2 verdict identical across both runs: {out2_diag:?}");
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let packs = PackSet::new([PackId::LATIN_V1, PackId::CYRILLIC_LIMITED_V1])?;
    // prose@1 leaves mixed-script words to the caller; this guard refuses them.
    let resolved = PolicyBuilder::new()
        .field(FieldId::PROSE_V1)
        .repertoire(Repertoire::packs(packs))
        .reject(RuleId::MIXED_SCRIPT_WORDS_V1)
        .build()?;
    let profile = Profile::from_resolved_policy(resolved.clone())?;
    let spec = PolicySpec::parse_str(&profile.effective_policy()?)?;
    if spec.resolve()?.policy_digest() != resolved.policy_digest() {
        return fail("canonical PolicySpec round-trip digest mismatch");
    }

    // Verify all expected guard rules are active in this pinned policy.
    for required in [
        RuleId::TAG_PAYLOADS_V1,
        RuleId::BIDI_CONTROLS_V1,
        RuleId::MIXED_SCRIPT_WORDS_V1,
        RuleId::PASTE_DEBRIS_V1,
        RuleId::CR_V1,
        RuleId::NON_NFC_V1,
    ] {
        if !resolved.rules().iter().any(|entry| entry.id == required) {
            return fail("missing required rule in pinned policy");
        }
    }

    run_five_traps(&profile, &resolved)?;
    run_mention_projection(&profile)?;
    run_shared_execution_isolation(&profile)?;

    Ok(())
}
