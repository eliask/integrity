use text_policy::{
    Action, Admission, Edition, LimitBounds, Options, PolicyBuilder, Repertoire, RuleId, Unit,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = Options::for_max_input(4096);
    let policy = PolicyBuilder::new(Edition::U18_0_2026)
        .repertoire(Repertoire::unrestricted())
        .action(RuleId::TAG_PAYLOADS_V1, Action::Reject)
        .action(RuleId::NON_NFC_V1, Action::Repair)
        .limit(
            Unit::Graphemes,
            LimitBounds {
                min: None,
                max: Some(280),
            },
        )
        .build()?;
    match policy.admit("Cafe\u{301} at noon", &options)? {
        Admission::Pass(accepted) => println!("{}", accepted.as_str()),
        Admission::Refuse(refused) => {
            for violation in refused.violations() {
                println!("refused: {}", violation.reason().describe(policy.edition()));
            }
        }
    }
    Ok(())
}
