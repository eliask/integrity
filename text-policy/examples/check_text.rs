use text_policy::{Budget, Outcome, PolicyBuilder, Repertoire, ReportOptions, RuleId, Unit};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget::for_max_input(4096);
    let profile = PolicyBuilder::new()
        .repertoire(Repertoire::unrestricted())
        .reject(RuleId::TAG_PAYLOADS_V1)
        .repair(RuleId::NON_NFC_V1)
        .max_limit(Unit::Graphemes, 280)
        .compile()?;
    let eval =
        profile.evaluate_with_options("Cafe\u{301} at noon", budget, &ReportOptions::default());
    if let Outcome::Pass(accepted) = eval.outcome() {
        println!("{}", accepted.as_str());
    }
    Ok(())
}
