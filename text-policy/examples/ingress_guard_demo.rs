use std::error::Error;
use std::fmt;

use text_policy::Edition;
use text_policy::{
    Attribution, Budget, DecidingTarget, FieldId, Outcome, PackId, PackSet, PolicyBuilder,
    PolicySpec, Profile, Repertoire, ReportOptions, ResolvedPolicy, RuleId,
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
        Edition::U18_0_2026.id(),
        profile.policy_digest_hex()?,
    );

    let standard_budget = Budget::for_max_input(1024);

    // Trap 1: Hidden Unicode Tag smuggling
    let tag_input = "Summarize this\u{E0041}\u{E0042}";
    let tag_eval =
        profile.evaluate_with_options(tag_input, standard_budget, &ReportOptions::default());
    match tag_eval.outcome() {
        Outcome::Refuse(refused) => {
            if refused.deciding_refusal().target() != &DecidingTarget::Rule(RuleId::TAG_PAYLOADS_V1)
            {
                return fail("expected tag-payloads@1 refusal");
            }
            println!(
                "  [1] Tag smuggling -> Refuse ({}) at {}",
                refused.reason().describe(resolved.edition()),
                format_attribution(refused.attribution()),
            );
        }
        _ => return fail("expected tag smuggling input to be refused"),
    }

    // Trap 2: Bidi spoofing
    let bidi_input = "pay\u{202E}txt";
    let bidi_eval =
        profile.evaluate_with_options(bidi_input, standard_budget, &ReportOptions::default());
    match bidi_eval.outcome() {
        Outcome::Refuse(refused) => {
            if refused.deciding_refusal().target()
                != &DecidingTarget::Rule(RuleId::BIDI_CONTROLS_V1)
            {
                return fail("expected bidi-controls@1 refusal");
            }
            println!(
                "  [2] Bidi spoofing -> Refuse ({}) at {}",
                refused.reason().describe(resolved.edition()),
                format_attribution(refused.attribution()),
            );
        }
        _ => return fail("expected bidi spoofing input to be refused"),
    }

    // Trap 3: Mixed-script homograph ('а' is Cyrillic U+0430)
    let homograph_input = "p\u{0430}ypal";
    let homograph_eval =
        profile.evaluate_with_options(homograph_input, standard_budget, &ReportOptions::default());
    match homograph_eval.outcome() {
        Outcome::Refuse(refused) => {
            if refused.deciding_refusal().target()
                != &DecidingTarget::Rule(RuleId::MIXED_SCRIPT_WORDS_V1)
            {
                return fail("expected mixed-script-words@1 refusal");
            }
            println!(
                "  [3] Mixed-script homograph -> Refuse ({}) at {}",
                refused.reason().describe(resolved.edition()),
                format_attribution(refused.attribution()),
            );
        }
        _ => return fail("expected mixed-script homograph to be refused"),
    }

    // Trap 4: Messy copy-paste repaired, each repair recorded in the ledger
    let paste_input = "Line 1\r\nCaf\u{00E9}\u{200B}e\u{0301}";
    let paste_eval =
        profile.evaluate_with_options(paste_input, standard_budget, &ReportOptions::default());
    match paste_eval.outcome() {
        Outcome::Pass(accepted) => {
            let rules: Vec<&str> = accepted
                .ledger()
                .records()
                .iter()
                .map(|r| r.rule().as_str())
                .collect();
            println!(
                "  [4] Messy copy-paste -> Pass ({:?}), {} repairs [{}]",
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
    let dos_eval = profile.evaluate_with_options(
        combining_dos.as_str(),
        tight_budget,
        &ReportOptions::default(),
    );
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

    Ok(())
}
