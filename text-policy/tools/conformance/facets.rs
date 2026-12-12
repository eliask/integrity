//! Exercise the public facet API on the SDK examples extracted by check.py.
use std::io::{self, BufRead};

use text_policy::{Budget, Context, OutputContext, Profile, ProfileInput, Verdict};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let preset = Profile::named("bluesky-post@2026-12")?;
    for line in io::stdin().lock().lines() {
        let line = line?;
        let (text, ranges) = line.split_once('\t').ok_or("missing facet ranges")?;
        let ranges = ranges
            .split(',')
            .map(|pair| {
                let (start, end) = pair.split_once(':').ok_or("missing range end")?;
                Ok::<_, Box<dyn std::error::Error>>(start.parse()?..end.parse()?)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let draft = ProfileInput::from(text).with_context(Context::BlueskyFacets(&ranges));
        let result = preset.apply(
            draft,
            Budget {
                input_bytes: 10_000,
                output_bytes: 10_000,
                work: 100_000,
                findings: 0,
            },
        )?;
        println!(
            "{}",
            result.verdict == Verdict::Pass
                && matches!(result.output_context, Some(OutputContext::BlueskyFacets(actual)) if actual.as_ref() == ranges)
        );
    }
    Ok(())
}
