use text_policy::{Budget, Profile, Verdict};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let budget = Budget {
        input_bytes: 4096,
        work: 262_144,
        findings: 20,
        output_bytes: 4096,
    };
    let profile = Profile::preset("bluesky-post@2026-12")?;
    let result = profile.apply("Hello from Rust", budget)?;
    if result.verdict == Verdict::Pass
        && let Some(text) = result.output
    {
        println!("{text}");
    }
    Ok(())
}
