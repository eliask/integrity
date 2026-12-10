# Inspect and check text in Rust

Use `text_policy::inspect` to locate unusual characters and malformed UTF-8 in the original bytes. Before publishing, apply a `Profile` for the destination and use its output only when the verdict is `Pass`. Presets are available for [Bluesky posts](docs/consumers/bluesky.md) and [standard X posts](docs/consumers/x.md).

## Inspect text in Rust

With Rust 1.95 or newer, add the crate to your project's `Cargo.toml`, adjusting the path to your checkout.

```toml
[dependencies]
text-policy = { path = "../integrity/text-policy" }
```

```rust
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
```

Run it from the repository root with `cargo run --locked -p text-policy --example check_text`. To inspect bytes independently of a destination, call `inspect(input, budget)`. For your own fields, combine checks, edits and length limits with `Profile::builder()`. [Rust API guide](docs/design.md) · [Rule IDs and presets](docs/policies.md)

[Command-line inspector](docs/inspector.md) · [Unicode table maintenance](tools/README.md) · [Redistribution notices](src/normalization/LICENSES.md)
