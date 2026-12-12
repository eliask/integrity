use text_policy::{Budget, Edit, Policy, Profile, Unit, Verdict};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 20,
        output_bytes: 4096,
    };
    let profile = Profile::builder()
        .check(Policy::HiddenContent)
        .edit(Edit::ToNfc)
        .limit(Unit::Graphemes, 280)
        .build()?;
    let result = profile.apply("Cafe\u{301} at noon", budget)?;
    if let (Verdict::Pass, Some(text)) = (result.verdict, result.output) {
        println!("{text}");
    }
    Ok(())
}
