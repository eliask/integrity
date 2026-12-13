use text_policy::{Budget, Profile, Rule, Unit};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 20,
        output_bytes: 4096,
    };
    let profile = Profile::builder()
        .reject(Rule::TagPayloads)
        .repair(Rule::NonNfc)
        .limit(Unit::Graphemes, 280)
        .build()?;
    let result = profile.apply("Cafe\u{301} at noon", budget)?;
    if let Some(text) = result.output {
        println!("{text}");
    }
    Ok(())
}
