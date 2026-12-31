# Configure a field for its destination

Choose the configuration for what the destination does with the text, store its pinned string, and check the text where the destination cannot change it first: before entry for a field that cuts long text, and on the accepted value for every limit. A check after the browser has sent the text cannot recover what the browser cut.

## Configurations

- **Plain multiline text**
  - **Short form.** `prose:any`
  - **Why.** A line feed is a line break, and spaces before it show nothing.
- **CommonMark body**
  - **Short form.** `prose:any:line-end-whitespace=permit`
  - **Why.** Two spaces before a line feed make a hard line break, which trimming would delete.
- **Required display name**
  - **Short form.** `label:any:graphemes=1..`
  - **Why.** `label` trims a blank name to an empty one, which the minimum refuses.
- **Optional single-line label, where empty is a valid answer**
  - **Short form.** `label:any`
  - **Why.** The same repairs with no minimum.
- **Required name in an HTML input with `maxlength="5"`**
  - **Short form.** `label:any:graphemes=1..,utf16=..5`
  - **Why.** `maxlength` counts UTF-16 code units and cuts longer text without a word.
- **Source file, configuration or code review in CI**
  - **Short form.** `source:any`
  - **Why.** It checks the stored bytes and changes nothing; it cannot tell an identifier from a string or a comment, so it refuses what is wrong anywhere: direction controls and marks, hidden characters, lone carriage returns and terminal controls.

Store the pinned string, not the short form: a short form names no edition, and `text-inspect --print-policy-string --policy-string SHORT_FORM` expands it under the newest edition the build installs. The release packages do not include the inspector, `text-inspect`: build it from the source repository, or build the policy with a binding's builder, as below for Rust. In this build, with edition `u18.0r1`, the six configurations are:

```text
prose:any
tp1:u18.0r1:any:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,ideographic-space@1=reject,invisibles@1=reject,line-end-whitespace@1=repair,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject,replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject:27213870038cf134

prose:any:line-end-whitespace=permit
tp1:u18.0r1:any:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,ideographic-space@1=reject,invisibles@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=repair,private-use@1=reject,replacement-characters@1=reject,tag-payloads@1=reject,unassigned@1=reject:00b1b4ff875f315f

label:any:graphemes=1..
tp1:u18.0r1:any:apostrophe-variants@1=repair,blank-substitutes@1=reject,blank@1=reject,controls-except-lf@1=repair,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,graphemes=1..,hyphen-variants@1=repair,ideographic-space@1=repair,invisibles@1=reject,latin-ligatures@1=repair,line-breaks@1=reject,mixed-script-words@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,outer-whitespace@1=repair,paste-debris@1=repair,private-use@1=reject,repeated-spaces@1=repair,replacement-characters@1=reject,soft-hyphens@1=repair,space-variants@1=repair,styled-alphanumerics@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=repair:25711390e538904c

label:any
tp1:u18.0r1:any:apostrophe-variants@1=repair,blank-substitutes@1=reject,blank@1=reject,controls-except-lf@1=repair,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,hyphen-variants@1=repair,ideographic-space@1=repair,invisibles@1=reject,latin-ligatures@1=repair,line-breaks@1=reject,mixed-script-words@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,outer-whitespace@1=repair,paste-debris@1=repair,private-use@1=reject,repeated-spaces@1=repair,replacement-characters@1=reject,soft-hyphens@1=repair,space-variants@1=repair,styled-alphanumerics@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=repair:bb3d5d19fe6f0ae1

label:any:graphemes=1..,utf16=..5
tp1:u18.0r1:any:apostrophe-variants@1=repair,blank-substitutes@1=reject,blank@1=reject,controls-except-lf@1=repair,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,graphemes=1..,hyphen-variants@1=repair,ideographic-space@1=repair,invisibles@1=reject,latin-ligatures@1=repair,line-breaks@1=reject,mixed-script-words@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,outer-whitespace@1=repair,paste-debris@1=repair,private-use@1=reject,repeated-spaces@1=repair,replacement-characters@1=reject,soft-hyphens@1=repair,space-variants@1=repair,styled-alphanumerics@1=reject,tag-payloads@1=reject,unassigned@1=reject,utf16=..5,word-joiners@1=repair:8050d83a525ce6d9

source:any
tp1:u18.0r1:any:blank-substitutes@1=reject,bom=strip,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,ideographic-space@1=reject,invisibles@1=reject,nonstandard-separators@1=reject,object-replacements@1=reject,soft-hyphens@1=reject,source-controls@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=reject:50f845e32100b53f
```

In Rust, the builder gives the same pinned strings:

```rust
use text_policy::{Action, Edition, LimitBounds, PolicyBuilder, PresetId, RuleId, Unit};

let edition = Edition::U18;
let plain_body = PolicyBuilder::new(edition)
    .preset(PresetId::PROSE)
    .build()?;
let commonmark_body = PolicyBuilder::new(edition)
    .preset(PresetId::PROSE)
    .action(RuleId::LINE_END_WHITESPACE, Action::Permit)
    .build()?;
let required_name = PolicyBuilder::new(edition)
    .preset(PresetId::LABEL)
    .limit(Unit::Graphemes, LimitBounds { min: Some(1), max: None })
    .build()?;
let name_for_maxlength_5 = required_name
    .clone()
    .into_builder()
    .limit(Unit::Utf16Units, LimitBounds { min: None, max: Some(5) })
    .build()?;
let source_file = PolicyBuilder::new(edition)
    .preset(PresetId::SOURCE)
    .build()?;
assert!(commonmark_body.as_str().ends_with(":00b1b4ff875f315f"));
assert!(name_for_maxlength_5.as_str().ends_with(",utf16=..5,word-joiners@1=repair:8050d83a525ce6d9"));
assert!(source_file.as_str().ends_with(":50f845e32100b53f"));
```

In Chromium and two CommonMark parsers, each configuration got every case measured for its kind of field right: 4 of 4 CommonMark posts, 2 of 2 plain texts, 5 of 5 prose texts in narrow columns, and 9 of 9 required names, whether typed into a form or sent by a program. A five-unit UTF-16 maximum checked before the field got 4 of 4 names right, delivering the two that fit and refusing the two that do not; checked after sending, every configuration got 1 of 4 right. [Destination results](../../destinations/README.md) · [Cases and their sources](../../destinations/README.md#cases-and-their-sources) · [Why the destination decides](../../destinations/README.md#why-the-destination-decides) · [Field profiles](policies.md#field-profiles)

## Where to check

- **On the accepted value, everywhere.** Length limits and the required minimum count the text after every repair and NFC, so three spaces, which `label` trims to nothing, fail the one-grapheme minimum. Publish and store only `accepted.as_str()`, never the original input or a refusal's diagnostic. [Admit text in Rust](design.md)
- **Before entry, where the destination cuts.** A browser applies `maxlength` when text is pasted, before any script or server sees the whole value: in Chromium the decomposed Renée lost its final e, `Li \u{1F469}\u{200D}\u{1F4BB}` lost the joiner and the laptop, and Alexander became Alexa. In the page, check the complete proposed value, the field's text with the edit applied, and insert the accepted text rather than the original spelling, so that a decomposed name composed by `non-nfc` fits. The JavaScript binding runs the same pinned string in the page. [Names in a field with maxlength](../../destinations/README.md#names-in-a-field-with-maxlength) · [JavaScript and WebAssembly](../../text-policy-ffi/README.md)
- **Again on the server, with the same pinned string.** A program can send a value no page checked; with the required-name minimum, the server got 9 of 9 cases sent that way right. A server check cannot undo a cut that already happened, which is why the page checks first.

These results cover pasted text in one Chromium field with `maxlength="5"`; typed text, other `maxlength` values and other browsers are untested. [Not covered yet](../../destinations/README.md#not-covered-yet)

Count in the destination's own unit: [Choose a count](design.md#choose-a-count) lists the unit of common databases and languages, several of which count in more than one way.

## Adapters

A policy checks one field and knows nothing of the platform. Keep these in the application or an adapter layer around text-policy:

- **Several fields.** Admit each field with its own call and policy, and enforce any limit on the request as a whole in your own code.
- **Rich text.** text-policy does not move mentions, links or other ranges through repairs; carry them through each field's repair ledger. [Repairs over several passes](design.md#read-repairs-made-over-several-passes)
- **Platform rules.** Weighted counting of URLs or emoji, joining a body with a separate warning field, serializing tag lists and platform-specific character filters go beyond one field's policy. [Ingress guard demo](../examples/ingress_guard_demo.rs)

### Preset IDs

`prose`, `label` and `source` are field presets, not destination presets, and text-policy ships no destination presets. An adapter that versions a destination contract gives it its own identifier, such as `name@YYYY-MM` with `-rN` for a revision within a month, outside the policy string. [Policy string](../spec/policy-string-1.md)
