use text_policy::{
    Action, Edition, LimitBounds, Options, Outcome, PolicyBuilder, Repertoire, ReportOptions,
    RuleId, Unit,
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
    let eval =
        policy.evaluate_with_options("Cafe\u{301} at noon", options, &ReportOptions::default())?;
    if let Outcome::Pass(accepted) = eval.outcome() {
        println!("{}", accepted.as_str());
    }
    Ok(())
}
