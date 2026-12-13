# Check YouTube Data API video metadata

Use a nonempty title of up to 100 Unicode scalars (individual character values) and keep literal angle brackets out of the title and description.

Use `youtube-description@2026-12` for the upload contract's 5,000-byte description limit and `youtube-tags@2026-12` for the 500-character tag list limit before filtering. The title and tag presets count Unicode scalars where YouTube leaves the character unit unspecified. [Required upload functionality](https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos) · [Data API v3 video fields](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video)

```rust
use text_policy::{Profile, Verdict};

let result = Profile::named("youtube-title@2026-12")?.apply(title, budget)?;
if result.verdict == Verdict::Pass {
    // Use the checked title in the snippet.
}
```

## Update an existing snippet

Read the current snippet with `videos.list` using `part=snippet&id=VIDEO_ID`. For `videos.update`, set `part=snippet` and send the video's `id`, `snippet.title` and `snippet.categoryId` in the JSON body. Carry forward `snippet.description` and `snippet.tags` if you want to keep them. YouTube clears either one you omit. Include `snippet.defaultAudioLanguage` to keep it from resetting to `en-US`. YouTube blocks title updates during an active Title Test & Compare experiment. [Read the snippet](https://developers.google.com/youtube/data/reference/rest/v3/videos/list) · [Update the snippet](https://developers.google.com/youtube/data/reference/rest/v3/videos/update)

## Title and description

Check the decoded JSON field values for `videos.insert` and `videos.update`. For example, `2 < 3` violates the rule even if JSON spells the angle bracket as `\u003C`. The API leaves the title counting unit and handling of whitespace-only titles unspecified. The required upload functionality sets the description limit at 5,000 **bytes**. The video resource and discovery schema set it at 5,000 **characters**. At 2,500 copies of `é` plus `a`, the description is 5,001 bytes and 2,501 Unicode scalars, so the case falls between the documented limits. [Video fields](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video) · [Upload requirements](https://developers.google.com/youtube/terms/required-minimum-functionality#uploading_videos) · [Discovery schema](https://github.com/googleapis/google-api-go-client/blob/f1f1623ae591f34adc95b3f6879f26b44baf761f/youtube/v3/youtube-api.json#L12382-L12385)

Both methods list HTTP 400 errors `invalidTitle`, `invalidDescription` and `invalidTags`. [API errors](https://developers.google.com/youtube/data/reference/rest/v3/errors)

## Tags

Submit `snippet.tags[]` as an array of strings and count against 500 characters. Add one per gap between entries and two per entry containing spaces. For example, `["night sky", "stars"]` costs 17. Five identical 99-character ASCII tags cost 499, and adding `x` as a sixth entry costs 501, even though duplicates and the single-letter tag would otherwise be eligible for removal. [Tag rules](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video)

In Rust, concatenate the entries and pass their UTF-8 byte ranges to preserve line breaks within a tag. Added rules run on each tag separately. On a pass, use the returned ranges in `result.output` to recover the tag array, such as `["Café", "stars"]` after NFC repair.

```rust
use text_policy::{Context, OutputContext, Profile, ProfileInput, Rule, Verdict};

let original = ["Cafe\u{301}", "stars"];
let text = original.concat();
let draft = ProfileInput::from(text.as_str())
    .with_context(Context::YouTubeTagRanges(&[0..6, 6..11]));
let profile = Profile::named("youtube-tags@2026-12")?
    .into_builder()
    .repair(Rule::NonNfc)
    .build()?;
let result = profile.apply(draft, budget)?;
if result.verdict == Verdict::Pass
    && let (Some(output), Some(OutputContext::YouTubeTagRanges(ranges))) =
        (&result.output, &result.output_context)
{
    let tags: Vec<_> = ranges.iter().map(|range| &output[range.clone()]).collect();
    // Send tags as snippet.tags.
}
```

In the inspector, use `--dest youtube-tags` with one tag per LF-delimited line. The final LF is optional. Supply empty input for an empty list.

If the tag list exceeds the limit, use `result.fitting_tags(limit)` for the `Length::YouTubeTags` entry in `result.exceeded_limits` when output is available. Keep that many tags from the start of the returned list and apply the profile again to check for duplicates or other discarded tags. Tag repairs preserve the order and number of entries, including empty tags. Submit the returned prefix if it passes.

Within the total limit, YouTube silently discards entries over 100 characters, single-character ASCII or Latin-1 entries such as `a` or `é`, and duplicates. The count unit for non-ASCII text and the comparison used for duplicates are unspecified. Compare the returned tags with the submitted list if you need to verify retention. [Video fields](https://developers.google.com/youtube/data/reference/rest/v3/videos#resource:-video)
