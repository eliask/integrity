use std::error::Error;
use std::fmt;

use text_policy::Edition;
use text_policy::{
    Action, Admission, Location, OperationError, Options, PackId, PackSet, Policy, PolicyBuilder,
    PresetId, Repertoire, RuleId, Subject,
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

fn format_location(location: &Location) -> String {
    match location {
        Location::Exact(span) => format!("exact [{}..{})", span.start(), span.end()),
        Location::Covering(span) => format!("covering [{}..{})", span.start(), span.end()),
        Location::Disjoint(set) => {
            let parts: Vec<String> = set
                .spans()
                .iter()
                .map(|s| format!("[{}..{})", s.start(), s.end()))
                .collect();
            format!("disjoint {}", parts.join(", "))
        }
        Location::WholeField => String::from("the whole field"),
        _ => String::from("other"),
    }
}

/// Admit `input`, require a refusal that reports `rule`, and print every violation it reports.
fn expect_refusal(
    profile: &Policy,
    options: &Options,
    label: &str,
    input: &str,
    rule: RuleId,
) -> Result<(), Box<dyn Error>> {
    let Admission::Refuse(refused) = profile.admit(input, options)? else {
        return fail(&format!("expected the {label} input to be refused"));
    };
    if !refused
        .violations()
        .iter()
        .any(|violation| violation.reason().subject() == Subject::Rule(rule))
    {
        return fail(&format!("expected a {rule} violation"));
    }
    println!("  {label} -> Refuse");
    for violation in refused.violations() {
        println!(
            "        {} at {}",
            violation.reason().describe(profile.edition()),
            format_location(violation.location()),
        );
    }
    Ok(())
}

fn run_five_traps(profile: &Policy) -> Result<(), Box<dyn Error>> {
    println!("== 1. Five real-world ingress-guard traps ==");
    println!("Policy: {profile}");

    let options = Options::for_max_input(1024);

    // Trap 1: Hidden Unicode Tag smuggling
    expect_refusal(
        profile,
        &options,
        "[1] Tag smuggling",
        "Summarize this\u{E0041}\u{E0042}",
        RuleId::TAG_PAYLOADS_V1,
    )?;

    // Trap 2: Bidi spoofing
    expect_refusal(
        profile,
        &options,
        "[2] Bidi spoofing",
        "pay\u{202E}txt",
        RuleId::BIDI_CONTROLS_V1,
    )?;

    // Trap 3: Mixed-script homograph ('а' is Cyrillic U+0430)
    expect_refusal(
        profile,
        &options,
        "[3] Mixed-script homograph",
        "p\u{0430}ypal",
        RuleId::MIXED_SCRIPT_WORDS_V1,
    )?;

    // Trap 4: Messy copy-paste repaired, each repair recorded in the ledger
    let paste_input = "Line 1\r\nCaf\u{00E9}\u{200B}e\u{0301}";
    match profile.admit(paste_input, &options)? {
        Admission::Pass(accepted) => {
            let rules: Vec<&str> = accepted
                .repairs()
                .records()
                .iter()
                .map(|r| r.rule().as_str())
                .collect();
            println!(
                "  [4] Messy copy-paste -> Pass ({:?}), {} repairs [{}]",
                accepted.as_str(),
                accepted.repairs().len(),
                rules.join(", "),
            );
        }
        Admission::Refuse(_) => return fail("expected messy copy-paste to pass after repairs"),
    }

    // Trap 5: Combining-mark flood over the input cap -> not evaluated, no partial output
    let mut combining_dos = String::from("a");
    for _ in 0..1024 {
        combining_dos.push('\u{0301}');
    }
    match profile.admit(combining_dos.as_str(), &options) {
        Err(err @ OperationError::InputTooLarge { .. }) => {
            println!("  [5] Combining-mark flood -> {err}, no partial output");
        }
        _ => return fail("expected the combining-mark flood to be over the input cap"),
    }

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let packs = PackSet::new([PackId::LATIN_V1, PackId::CYRILLIC_LIMITED_V1])?;
    // prose@1 leaves mixed-script words to the caller; this guard refuses them.
    let profile = PolicyBuilder::new(Edition::U18_0_2026)
        .preset(PresetId::PROSE_V1)
        .repertoire(Repertoire::packs(packs))
        .action(RuleId::MIXED_SCRIPT_WORDS_V1, Action::Reject)
        .build()?;
    if Policy::parse(profile.as_str())? != profile {
        return fail("pinned string round trip changed the policy");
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
        if profile.action(required) == Action::Permit {
            return fail("missing required rule in pinned policy");
        }
    }

    run_five_traps(&profile)?;

    Ok(())
}
