# Verify the destination test vectors

The files here contain the fields exercised by the Rust tests. Text and URL fields are UTF-8 encoded as hexadecimal so control characters survive copying and keep their original bytes. Run `sha256sum --strict -c SHA256SUMS` from this directory to check the fixtures. The repository gate runs the same check.

| Fixture | Upstream cases | Assertions |
| --- | --- | --- |
| `x-weighted.tsv` | All 24 rows in `WeightedTweetsWithDiscountedEmojiCounterTest` and `UnicodeDirectionalMarkerCounterTest` | Weighted length and validity |
| `x-url.tsv` | All 108 rows in `urls`, `urls_with_indices`, `urls_with_directional_markers` and `tco_urls_with_params` | Extracted URLs and code-point offsets where supplied |
| `bluesky-length.tsv` | Four AT Protocol record vectors for maximum UTF-8 length and grapheme length | Verdict at the upstream maximum and counts from the Bluesky preset |
| `bluesky-facets.tsv` | Two SDK vectors that convert legacy entity offsets to facet byte ranges | Acceptance of the specified ranges on the original text |

The Bluesky tests also exercise the post's 300-grapheme and 3,000-byte boundaries and invalid facet ranges. [`tests` in x.rs](../../../src/profile/x.rs) · [Bluesky tests in profiles.rs](../../profiles.rs)

## Check the upstream bytes

When refreshing, download the pinned raw files into a scratch directory under `target/`, then compare their SHA-256 digests before extracting fields. The source files are pinned to these commits.

| Raw input | SHA-256 |
| --- | --- |
| [twitter-text `validate.yml`](https://raw.githubusercontent.com/twitter/twitter-text/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/conformance/validate.yml) | `29fa1be663676f3d0bb0a67f393b32c15d92c5dd10db9be401bf7708d7c5b703` |
| [twitter-text `extract.yml`](https://raw.githubusercontent.com/twitter/twitter-text/65e7e00da383fb77f5ab7fe3c0dc26b724e14035/conformance/extract.yml) | `2b4f65d43462eb9785785eb94b633d1eccf920d5047fa17d98a45ea219851c71` |
| [AT Protocol record schema](https://raw.githubusercontent.com/bluesky-social/atproto-interop-tests/056e5741bb330757205d6b16db5266fffcae937b/lexicon/catalog/record.json) | `d9513607eab8ca8d205f87ce3c9dffac363c8d3fec839c064f4d52a362f30b9a` |
| [AT Protocol valid records](https://raw.githubusercontent.com/bluesky-social/atproto-interop-tests/056e5741bb330757205d6b16db5266fffcae937b/lexicon/record-data-valid.json) | `f8f700e93244c818cdeb87ee5f550fe7627c400f64adb85777e697407f66e0d5` |
| [AT Protocol invalid records](https://raw.githubusercontent.com/bluesky-social/atproto-interop-tests/056e5741bb330757205d6b16db5266fffcae937b/lexicon/record-data-invalid.json) | `993f4ac90ae00c5feeef2a58a9d9734ebb7fd61e5a0ca595db1ecce52b499d2f` |
| [Bluesky SDK rich-text vectors](https://raw.githubusercontent.com/bluesky-social/bsky/cfaf2d9b0efd573fa142e42bb7c05dc9af55be8a/packages/sdk/tests/rich-text.test.ts) | `b00ab5fb966ee1fb9463d760638492a8b55253fb4c06d6ea9d34e7a7431bee90` |

For X, write the description, expected weight, validity and input text to the weighted fixture. For URL extraction, write the description, input text and comma-separated expected URLs. When offsets are supplied, prefix each expected URL with `start:end:`.

From the AT Protocol schema take the maxima for `lenString` and `graphemeString`. Use those two fields of the record named `full` as passing examples. Use `string too long` and `string too long (graphemes)` as the respective failures. Write the case name, unit, maximum, validity and field text. From the two rich-text SDK cases named in the facet fixture, take the input text and expected `byteStart:byteEnd` pairs.

## Notices

Keep the [Twitter Apache-2.0 notice](../../../src/profile/x/licenses/twitter-text.txt) with the X vectors, the [AT Protocol CC0 dedication](ATPROTO-CC0.txt) with the length vectors, and the [Bluesky MIT notice](BLUESKY-MIT.txt) with the facet vectors.
