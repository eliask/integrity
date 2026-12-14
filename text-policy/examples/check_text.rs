use text_policy::{Budget, Profile, Rule, Unit};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget::new()
        .with_input_bytes(4096)
        .with_work(262_144)
        .with_findings(20)
        .with_output_bytes(4096);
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
