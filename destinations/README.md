# What readers get from prose and name fields

`prose@1` deletes the two trailing spaces that make a CommonMark line break, so readers see one line where the author wrote two. It keeps no-break spaces, nonbreaking hyphens and soft hyphens, so numbers and names stay on one line in narrow columns and long words break where the author marked them. `label@1` accepts a required name of three spaces, a no-break space or a zero-width space as an empty name, after the browser's `required` check has already let it through, and a form's `maxlength` cuts a name that is too long, even inside a character, before any server-side check sees it. Use the configurations below; each delivered every case for its kind of field.

## What to configure

- **CommonMark body text:** `prose@1:any:line-end-whitespace@1=permit`. In Rust, add `.action(RuleId::LINE_END_WHITESPACE_V1, Action::Permit)` to the `prose@1` builder.
- **Plain multiline text:** `prose@1:any`, the preset unchanged.
- **Required display name:** `label@1:any:graphemes=1..`. In Rust, add `.limit(Unit::Graphemes, LimitBounds { min: Some(1), max: None })` to the `label@1` builder. Use `label@1` without the minimum only where an empty name is a valid answer.
- **A field with `maxlength`:** check the text with a maximum in UTF-16 units, the unit `maxlength` counts, before it enters the field, for example `label@1:any:utf16=..5` for `maxlength="5"`. A server-side check cannot help, because the browser has already cut the text.

`text-inspect --policy-string` accepts these short forms and prints the full `tp1:` policy string to keep, since a short form follows the newest Unicode edition. [Policy strings](../text-policy/docs/inspector.md#policy-strings) · [Field profiles](../text-policy/docs/policies.md#field-profiles)

To search or compare prose, fold a separate copy, for example with `space-variants@1`, `hyphen-variants@1` and `soft-hyphens@1` set to repair, and show readers the accepted text. [Copy-paste repairs](../text-policy/docs/policies.md#copy-paste-repairs-and-spacing)

## Why the destination decides

Two trailing spaces before a line feed are a line break in CommonMark and show nothing in plain text. A text policy sees the same bytes in both fields and cannot tell which one it is checking, so the field's configuration has to say. `prose@1` assumes plain text and deletes the spaces. Refusing them instead refuses valid posts, including one whose single trailing space does nothing. Keeping them leaves the decision to the CommonMark parser, which drops the spaces that make no break. Kept spaces stay in the stored source, where they can carry hidden data; readers of the rendered post never see them.

A no-break space or a nonbreaking hyphen tells the browser not to break the line there, and a soft hyphen tells it where a long word may break. Nothing else carries those instructions, so `prose@1` keeps all three. Replacing them with ordinary spaces and hyphens and deleting soft hyphens gives the same visible text one spelling for comparison, but the browser then breaks quantities and names wherever the column ends and lets long words run past it. A search or comparison can fold a copy of the text instead, leaving the author's spelling for display.

A length limit has to be counted in the destination's unit and applied before the destination acts. HTML's `maxlength` counts UTF-16 code units, where an emoji can take five units and an accented letter two, and Chromium cuts pasted text to fit without a word, even in the middle of an emoji sequence. A limit in characters lets such text through to be cut, and a check after sending sees only what is left.

A required field needs its final value checked. The browser's `required` attribute treats only an empty value as missing, so it sends three spaces. `label@1` then trims them to nothing and accepts the empty result, because its blank rule matches only text that is not empty. A minimum length measures the final value, so it catches every blank spelling that the repairs reduce to nothing. The blank rule still refuses blank-looking characters that no repair removes, such as U+3164 HANGUL FILLER and U+2800 BRAILLE PATTERN BLANK.

## Markdown posts and plain text

The results come from markdown-it-py and pandoc, two CommonMark parsers, and from Chromium showing the rendered post. [Components and observers](#components-and-observers)

Keeping line-end spaces delivered all four CommonMark cases as written. `prose@1` showed the two-space break as one line, and refusing line-end spaces turned away two valid posts. Delivery is the right result for every case here, so a right row reads 4 delivered and 0 in both wrong columns.

<!-- BEGIN TABLE: summary-markdown -->

| Cases out of 4 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 4 | 0 | 0 | 0 | 0 | reference |
| NFC only | 4 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| LF only | 4 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 | 3 | 0 | 0 | 1 | 0 | fixed 0, broke 1 |
| prose@1 keeping line-end spaces | 4 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 refusing line-end spaces | 2 | 0 | 2 | 0 | 0 | fixed 0, broke 2 |

<!-- END TABLE: summary-markdown -->

Each component's entry gives the result and the lines Chromium showed, with ` / ` between lines. In the results, `␠` marks a space a reader cannot see, `⏎` a line feed, `\\` a backslash, and an escape such as `\u{00A0}` an invisible or look-alike character.

<!-- BEGIN TABLE: results-markdown -->

- **`markdown-two-space-break`**
  - **Source.** `first␠␠⏎second`
  - **Pass-through.** **Pass**: `first` / `second`
  - **NFC only.** **Pass**: `first` / `second`
  - **LF only.** **Pass**: `first` / `second`
  - **prose@1.** **Fail**: `first second`
  - **prose@1 keeping line-end spaces.** **Pass**: `first` / `second`
  - **prose@1 refusing line-end spaces.** **Refused, unnecessary**
- **`markdown-backslash-break`**
  - **Source.** `first\\⏎second`
  - **Pass-through.** **Pass**: `first` / `second`
  - **NFC only.** **Pass**: `first` / `second`
  - **LF only.** **Pass**: `first` / `second`
  - **prose@1.** **Pass**: `first` / `second`
  - **prose@1 keeping line-end spaces.** **Pass**: `first` / `second`
  - **prose@1 refusing line-end spaces.** **Pass**: `first` / `second`
- **`markdown-soft-break`**
  - **Source.** `first⏎second`
  - **Pass-through.** **Pass**: `first second`
  - **NFC only.** **Pass**: `first second`
  - **LF only.** **Pass**: `first second`
  - **prose@1.** **Pass**: `first second`
  - **prose@1 keeping line-end spaces.** **Pass**: `first second`
  - **prose@1 refusing line-end spaces.** **Pass**: `first second`
- **`markdown-one-trailing-space`**
  - **Source.** `first␠⏎second`
  - **Pass-through.** **Pass**: `first second`
  - **NFC only.** **Pass**: `first second`
  - **LF only.** **Pass**: `first second`
  - **prose@1.** **Pass**: `first second`
  - **prose@1 keeping line-end spaces.** **Pass**: `first second`
  - **prose@1 refusing line-end spaces.** **Refused, unnecessary**

<!-- END TABLE: results-markdown -->

In plain text every component delivered both cases, except that refusing line-end spaces turned away text whose trailing spaces show nothing. Delivery is right for both cases.

<!-- BEGIN TABLE: summary-plain -->

| Cases out of 2 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 2 | 0 | 0 | 0 | 0 | reference |
| NFC only | 2 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| LF only | 2 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 | 2 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 keeping line-end spaces | 2 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 refusing line-end spaces | 1 | 0 | 1 | 0 | 0 | fixed 0, broke 1 |

<!-- END TABLE: summary-plain -->

<!-- BEGIN TABLE: results-plain -->

- **`plain-trailing-spaces`**
  - **Source.** `first␠␠⏎second`
  - **Pass-through.** **Pass**: `first` / `second`
  - **NFC only.** **Pass**: `first` / `second`
  - **LF only.** **Pass**: `first` / `second`
  - **prose@1.** **Pass**: `first` / `second`
  - **prose@1 keeping line-end spaces.** **Pass**: `first` / `second`
  - **prose@1 refusing line-end spaces.** **Refused, unnecessary**
- **`plain-lines`**
  - **Source.** `first⏎second`
  - **Pass-through.** **Pass**: `first` / `second`
  - **NFC only.** **Pass**: `first` / `second`
  - **LF only.** **Pass**: `first` / `second`
  - **prose@1.** **Pass**: `first` / `second`
  - **prose@1 keeping line-end spaces.** **Pass**: `first` / `second`
  - **prose@1 refusing line-end spaces.** **Pass**: `first` / `second`

<!-- END TABLE: results-plain -->

## No-break spaces and hyphens in narrow columns

Chromium showed each text at 15 widths from 48 to 160 pixels and at 600. `prose@1` kept the quantity and the name on one line at every width and broke the long word at its soft hyphen in a 160-pixel column. Replacing the space and hyphen variants and deleting the soft hyphen, as the last row does, split the quantity at 6 widths and the name at 11, and the long word ran past the column. Delivery is right for all five cases, so a right row reads 5 delivered.

<!-- BEGIN TABLE: summary-narrow-prose -->

| Cases out of 5 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 5 | 0 | 0 | 0 | 0 | reference |
| NFC only | 5 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| LF only | 5 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 | 5 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 keeping line-end spaces | 5 | 0 | 0 | 0 | 0 | fixed 0, broke 0 |
| prose@1 replacing space and hyphen variants, deleting soft hyphens | 2 | 0 | 0 | 3 | 0 | fixed 0, broke 3 |

<!-- END TABLE: summary-narrow-prose -->

<!-- BEGIN TABLE: results-narrow-prose -->

- **`quantity-no-break-space`**
  - **Source.** `Total 10\u{00A0}000 EUR`
  - **Pass-through.** **Pass**: `Total 10 000 EUR`
  - **NFC only.** **Pass**: `Total 10 000 EUR`
  - **LF only.** **Pass**: `Total 10 000 EUR`
  - **prose@1.** **Pass**: `Total 10 000 EUR`
  - **prose@1 keeping line-end spaces.** **Pass**: `Total 10 000 EUR`
  - **prose@1 replacing space and hyphen variants, deleting soft hyphens.** **Fail**: split at 6 of 16 widths, as at 96 px: `Total 10` / `000 EUR`
- **`quantity-ordinary-space`**
  - **Source.** `Total 10 000 EUR`
  - **Pass-through.** **Pass**: `Total 10 000 EUR`
  - **NFC only.** **Pass**: `Total 10 000 EUR`
  - **LF only.** **Pass**: `Total 10 000 EUR`
  - **prose@1.** **Pass**: `Total 10 000 EUR`
  - **prose@1 keeping line-end spaces.** **Pass**: `Total 10 000 EUR`
  - **prose@1 replacing space and hyphen variants, deleting soft hyphens.** **Pass**: `Total 10 000 EUR`
- **`hyphenated-name-nonbreaking`**
  - **Source.** `Dear Jean\u{2011}Pierre Martin`
  - **Pass-through.** **Pass**: `Dear Jean-Pierre Martin`
  - **NFC only.** **Pass**: `Dear Jean-Pierre Martin`
  - **LF only.** **Pass**: `Dear Jean-Pierre Martin`
  - **prose@1.** **Pass**: `Dear Jean-Pierre Martin`
  - **prose@1 keeping line-end spaces.** **Pass**: `Dear Jean-Pierre Martin`
  - **prose@1 replacing space and hyphen variants, deleting soft hyphens.** **Fail**: split at 11 of 16 widths, as at 128 px: `Dear Jean-` / `Pierre Martin`
- **`hyphenated-name-ascii`**
  - **Source.** `Dear Jean-Pierre Martin`
  - **Pass-through.** **Pass**: `Dear Jean-Pierre Martin`
  - **NFC only.** **Pass**: `Dear Jean-Pierre Martin`
  - **LF only.** **Pass**: `Dear Jean-Pierre Martin`
  - **prose@1.** **Pass**: `Dear Jean-Pierre Martin`
  - **prose@1 keeping line-end spaces.** **Pass**: `Dear Jean-Pierre Martin`
  - **prose@1 replacing space and hyphen variants, deleting soft hyphens.** **Pass**: `Dear Jean-Pierre Martin`
- **`word-soft-hyphen`**
  - **Source.** `Donaudampfschiff\u{00AD}fahrt`
  - **Pass-through.** **Pass**: at 160 px: `Donaudampfschiff-` / `fahrt`
  - **NFC only.** **Pass**: at 160 px: `Donaudampfschiff-` / `fahrt`
  - **LF only.** **Pass**: at 160 px: `Donaudampfschiff-` / `fahrt`
  - **prose@1.** **Pass**: at 160 px: `Donaudampfschiff-` / `fahrt`
  - **prose@1 keeping line-end spaces.** **Pass**: at 160 px: `Donaudampfschiff-` / `fahrt`
  - **prose@1 replacing space and hyphen variants, deleting soft hyphens.** **Fail**: at 160 px: `Donaudampfschifffahrt`, wider than the column

<!-- END TABLE: results-narrow-prose -->

## Required names

A member list shows each stored name as a link. Chromium reported whether each published name left any ink on the screen and its accessible name, the name a screen reader announces. The six blank names should be refused and the three real names delivered, so a right row reads 3 delivered, 6 refused and 0 in both wrong columns.

When the member types the name into a form, `label@1` with the one-character minimum kept all six blank names out and delivered all three real ones. `label@1` alone published three blank names, from three spaces, a no-break space and a zero-width space, each as an entry with no ink and an empty accessible name. The browser refused only the empty field.

<!-- BEGIN TABLE: summary-label-form -->

| Cases out of 9 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 3 | 1 | 0 | 5 | 0 | reference |
| NFC only | 3 | 1 | 0 | 5 | 0 | fixed 0, broke 0, not reached 1 |
| LF only | 3 | 1 | 0 | 5 | 0 | fixed 0, broke 0, not reached 1 |
| label@1 | 3 | 3 | 0 | 3 | 0 | fixed 2, broke 0, not reached 1 |
| label@1 with at least 1 character | 3 | 6 | 0 | 0 | 0 | fixed 5, broke 0, not reached 1 |

<!-- END TABLE: summary-label-form -->

<!-- BEGIN TABLE: results-label-form -->

- **`name-empty`**
  - **Source.** (empty)
  - **Pass-through.** **Refused as required** by the browser
  - **NFC only.** **Refused as required** by the browser
  - **LF only.** **Refused as required** by the browser
  - **label@1.** **Refused as required** by the browser
  - **label@1 with at least 1 character.** **Refused as required** by the browser
- **`name-three-spaces`**
  - **Source.** `␠␠␠`
  - **Pass-through.** **Fail**: blank entry, empty accessible name
  - **NFC only.** **Fail**: blank entry, empty accessible name
  - **LF only.** **Fail**: blank entry, empty accessible name
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-no-break-space`**
  - **Source.** `\u{00A0}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{00A0}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{00A0}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{00A0}`
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-zero-width-space`**
  - **Source.** `\u{200B}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{200B}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{200B}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{200B}`
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-hangul-filler`**
  - **Source.** `\u{3164}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{3164}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{3164}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{3164}`
  - **label@1.** **Refused as required**
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-braille-blank`**
  - **Source.** `\u{2800}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{2800}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{2800}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{2800}`
  - **label@1.** **Refused as required**
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-ordinary`**
  - **Source.** `Ada Lovelace`
  - **Pass-through.** **Pass**: `Ada Lovelace`
  - **NFC only.** **Pass**: `Ada Lovelace`
  - **LF only.** **Pass**: `Ada Lovelace`
  - **label@1.** **Pass**: `Ada Lovelace`
  - **label@1 with at least 1 character.** **Pass**: `Ada Lovelace`
- **`name-one-character`**
  - **Source.** `李`
  - **Pass-through.** **Pass**: `李`
  - **NFC only.** **Pass**: `李`
  - **LF only.** **Pass**: `李`
  - **label@1.** **Pass**: `李`
  - **label@1 with at least 1 character.** **Pass**: `李`
- **`name-padded`**
  - **Source.** `␠␠Ada␠␠`
  - **Pass-through.** **Pass**: `Ada`
  - **NFC only.** **Pass**: `Ada`
  - **LF only.** **Pass**: `Ada`
  - **label@1.** **Pass**: `Ada`
  - **label@1 with at least 1 character.** **Pass**: `Ada`

<!-- END TABLE: results-label-form -->

When a program sends the name, no browser checks it, and `label@1` also published the empty name, four blank entries in all. The minimum again refused all six and delivered all three.

<!-- BEGIN TABLE: summary-label-api -->

| Cases out of 9 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 3 | 0 | 0 | 6 | 0 | reference |
| NFC only | 3 | 0 | 0 | 6 | 0 | fixed 0, broke 0 |
| LF only | 3 | 0 | 0 | 6 | 0 | fixed 0, broke 0 |
| label@1 | 3 | 2 | 0 | 4 | 0 | fixed 2, broke 0 |
| label@1 with at least 1 character | 3 | 6 | 0 | 0 | 0 | fixed 6, broke 0 |

<!-- END TABLE: summary-label-api -->

<!-- BEGIN TABLE: results-label-api -->

- **`name-empty`**
  - **Source.** (empty)
  - **Pass-through.** **Fail**: blank entry, empty accessible name
  - **NFC only.** **Fail**: blank entry, empty accessible name
  - **LF only.** **Fail**: blank entry, empty accessible name
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-three-spaces`**
  - **Source.** `␠␠␠`
  - **Pass-through.** **Fail**: blank entry, empty accessible name
  - **NFC only.** **Fail**: blank entry, empty accessible name
  - **LF only.** **Fail**: blank entry, empty accessible name
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-no-break-space`**
  - **Source.** `\u{00A0}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{00A0}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{00A0}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{00A0}`
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-zero-width-space`**
  - **Source.** `\u{200B}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{200B}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{200B}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{200B}`
  - **label@1.** **Fail**: blank entry, empty accessible name
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-hangul-filler`**
  - **Source.** `\u{3164}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{3164}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{3164}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{3164}`
  - **label@1.** **Refused as required**
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-braille-blank`**
  - **Source.** `\u{2800}`
  - **Pass-through.** **Fail**: blank entry, accessible name `\u{2800}`
  - **NFC only.** **Fail**: blank entry, accessible name `\u{2800}`
  - **LF only.** **Fail**: blank entry, accessible name `\u{2800}`
  - **label@1.** **Refused as required**
  - **label@1 with at least 1 character.** **Refused as required**
- **`name-ordinary`**
  - **Source.** `Ada Lovelace`
  - **Pass-through.** **Pass**: `Ada Lovelace`
  - **NFC only.** **Pass**: `Ada Lovelace`
  - **LF only.** **Pass**: `Ada Lovelace`
  - **label@1.** **Pass**: `Ada Lovelace`
  - **label@1 with at least 1 character.** **Pass**: `Ada Lovelace`
- **`name-one-character`**
  - **Source.** `李`
  - **Pass-through.** **Pass**: `李`
  - **NFC only.** **Pass**: `李`
  - **LF only.** **Pass**: `李`
  - **label@1.** **Pass**: `李`
  - **label@1 with at least 1 character.** **Pass**: `李`
- **`name-padded`**
  - **Source.** `␠␠Ada␠␠`
  - **Pass-through.** **Pass**: `Ada`
  - **NFC only.** **Pass**: `Ada`
  - **LF only.** **Pass**: `Ada`
  - **label@1.** **Pass**: `Ada`
  - **label@1 with at least 1 character.** **Pass**: `Ada`

<!-- END TABLE: results-label-api -->

## Names in a field with maxlength

The field is an HTML input with `maxlength="5"`. Two names fit once composed and should be delivered; two do not fit and should be refused, so a right row reads 2 delivered, 2 refused and 0 in both wrong columns.

When the check runs on what the browser sent, every configuration delivers only the precomposed name. The browser has already cut the decomposed name to René, dropping its final e, the emoji name to Li and a woman emoji, and Alexander to Alexa.

<!-- BEGIN TABLE: summary-maxlength-server -->

| Cases out of 4 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 1 | 0 | 0 | 3 | 0 | reference |
| NFC only | 1 | 0 | 0 | 3 | 0 | fixed 0, broke 0 |
| LF only | 1 | 0 | 0 | 3 | 0 | fixed 0, broke 0 |
| label@1 | 1 | 0 | 0 | 3 | 0 | fixed 0, broke 0 |
| label@1 up to 5 characters | 1 | 0 | 0 | 3 | 0 | fixed 0, broke 0 |
| label@1 up to 5 UTF-16 units | 1 | 0 | 0 | 3 | 0 | fixed 0, broke 0 |

<!-- END TABLE: summary-maxlength-server -->

<!-- BEGIN TABLE: results-maxlength-server -->

- **`length-decomposed-name`**
  - **Source.** `Rene\u{0301}e`
  - **Pass-through.** **Fail**: `Rene\u{0301}`
  - **NFC only.** **Fail**: `René`
  - **LF only.** **Fail**: `Rene\u{0301}`
  - **label@1.** **Fail**: `René`
  - **label@1 up to 5 characters.** **Fail**: `René`
  - **label@1 up to 5 UTF-16 units.** **Fail**: `René`
- **`length-composed-name`**
  - **Source.** `Renée`
  - **Pass-through.** **Pass**: `Renée`
  - **NFC only.** **Pass**: `Renée`
  - **LF only.** **Pass**: `Renée`
  - **label@1.** **Pass**: `Renée`
  - **label@1 up to 5 characters.** **Pass**: `Renée`
  - **label@1 up to 5 UTF-16 units.** **Pass**: `Renée`
- **`length-emoji-name`**
  - **Source.** `Li \u{1F469}\u{200D}\u{1F4BB}`
  - **Pass-through.** **Fail**: `Li \u{1F469}`
  - **NFC only.** **Fail**: `Li \u{1F469}`
  - **LF only.** **Fail**: `Li \u{1F469}`
  - **label@1.** **Fail**: `Li \u{1F469}`
  - **label@1 up to 5 characters.** **Fail**: `Li \u{1F469}`
  - **label@1 up to 5 UTF-16 units.** **Fail**: `Li \u{1F469}`
- **`length-long-name`**
  - **Source.** `Alexander`
  - **Pass-through.** **Fail**: `Alexa`
  - **NFC only.** **Fail**: `Alexa`
  - **LF only.** **Fail**: `Alexa`
  - **label@1.** **Fail**: `Alexa`
  - **label@1 up to 5 characters.** **Fail**: `Alexa`
  - **label@1 up to 5 UTF-16 units.** **Fail**: `Alexa`

<!-- END TABLE: results-maxlength-server -->

When the check runs before the text enters the field, `label@1` with a limit of 5 UTF-16 units gets all four right: composing the accent lets the decomposed name fit, and the two long names are refused. A limit of 5 characters lets the emoji name through, four characters but eight units, and the browser cuts it.

<!-- BEGIN TABLE: summary-maxlength-client -->

| Cases out of 4 | Right: delivered | Right: refused | Wrong: refused | Wrong: delivered | Unknown | Changed from pass-through |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Pass-through | 1 | 0 | 0 | 3 | 0 | reference |
| NFC only | 2 | 0 | 0 | 2 | 0 | fixed 1, broke 0 |
| LF only | 1 | 0 | 0 | 3 | 0 | fixed 0, broke 0 |
| label@1 | 2 | 0 | 0 | 2 | 0 | fixed 1, broke 0 |
| label@1 up to 5 characters | 2 | 1 | 0 | 1 | 0 | fixed 2, broke 0 |
| label@1 up to 5 UTF-16 units | 2 | 2 | 0 | 0 | 0 | fixed 3, broke 0 |

<!-- END TABLE: summary-maxlength-client -->

<!-- BEGIN TABLE: results-maxlength-client -->

- **`length-decomposed-name`**
  - **Source.** `Rene\u{0301}e`
  - **Pass-through.** **Fail**: `Rene\u{0301}`
  - **NFC only.** **Pass**: `Renée`
  - **LF only.** **Fail**: `Rene\u{0301}`
  - **label@1.** **Pass**: `Renée`
  - **label@1 up to 5 characters.** **Pass**: `Renée`
  - **label@1 up to 5 UTF-16 units.** **Pass**: `Renée`
- **`length-composed-name`**
  - **Source.** `Renée`
  - **Pass-through.** **Pass**: `Renée`
  - **NFC only.** **Pass**: `Renée`
  - **LF only.** **Pass**: `Renée`
  - **label@1.** **Pass**: `Renée`
  - **label@1 up to 5 characters.** **Pass**: `Renée`
  - **label@1 up to 5 UTF-16 units.** **Pass**: `Renée`
- **`length-emoji-name`**
  - **Source.** `Li \u{1F469}\u{200D}\u{1F4BB}`
  - **Pass-through.** **Fail**: `Li \u{1F469}`
  - **NFC only.** **Fail**: `Li \u{1F469}`
  - **LF only.** **Fail**: `Li \u{1F469}`
  - **label@1.** **Fail**: `Li \u{1F469}`
  - **label@1 up to 5 characters.** **Fail**: `Li \u{1F469}`
  - **label@1 up to 5 UTF-16 units.** **Refused as required**
- **`length-long-name`**
  - **Source.** `Alexander`
  - **Pass-through.** **Fail**: `Alexa`
  - **NFC only.** **Fail**: `Alexa`
  - **LF only.** **Fail**: `Alexa`
  - **label@1.** **Fail**: `Alexa`
  - **label@1 up to 5 characters.** **Refused as required**
  - **label@1 up to 5 UTF-16 units.** **Refused as required**

<!-- END TABLE: results-maxlength-client -->

## Decisions

### CommonMark line breaks

**Decision.** Keep line-end spaces in CommonMark fields, and let `prose@1` trim them only in plain text.

**Promise.** Two-space and backslash line breaks reach readers as line breaks, wrapped source lines reach them as one paragraph, and no valid post is refused for its line-end spaces.

**Boundary.** Only the CommonMark parser knows whether line-end spaces make a break, and it runs after the text policy has decided. The policy sees the same bytes in a plain field, so the field's configuration must carry the format.

**Finding.** Keeping line-end spaces delivered 4 of 4 CommonMark cases and 2 of 2 plain-text cases, with no refusals. `prose@1` delivered 3 of 4 CommonMark cases: markdown-it-py and pandoc both parsed its output of the two-space break as a soft break, and Chromium showed one line. Refusing line-end spaces turned away 2 of 4 CommonMark cases and 1 of 2 plain cases. The cases are single short paragraphs; lists, code blocks and other Markdown dialects are untested.

**Alternatives.** `prose@1` alone delivers 1 of 6 cases wrongly. Refusing line-end spaces refuses 3 of 6 that needed no refusal. Keeping them has neither problem. Applying the policy to each parsed paragraph and writing it back as Markdown is not built; it could also drop the spaces that make no break.

**Retirement.** Retire this if the field uses a Markdown dialect where trailing spaces mean something else, or if stored line-end spaces turn out to carry hidden data that someone reading the source acts on.

**Challenge.** A dialect that breaks on every line feed; trailing spaces at the end of a paragraph or inside a code block; a page that shows the Markdown source instead of the rendered post.

### No-break characters and soft hyphens

**Decision.** Keep no-break spaces, nonbreaking hyphens and soft hyphens in prose that readers see, and fold them only in a separate copy used for search or comparison. `prose@1` does this.

**Promise.** A number or name the author tied together stays on one line at every column width, a long word breaks where the author marked it, and ordinary spellings are unchanged.

**Boundary.** Only the author knows whether a space or hyphen must hold or where a word may break, and only the browser acts on it, at layout. Folding or deleting the character before storage removes the one signal the browser had. A search or comparison can fold its own copy without changing what readers see.

**Finding.** `prose@1` delivered 5 of 5 cases: it kept the quantity and the name together at all 16 widths, broke the long word at its soft hyphen in a 160-pixel column and left the ordinary spellings unchanged. Replacing the variants and deleting the soft hyphen split the quantity at 6 of 16 widths and the name at 11 of 16, and the word overflowed the column. Copying and in-page search were not observed, so the cost of keeping two spellings of the same visible text is unmeasured.

**Alternatives.** Replacing the variants and deleting soft hyphens, which `label@1` does for compact labels, delivers 2 of 5 cases. Folding only in a search or comparison copy is not built into text-policy.

**Retirement.** Retire this if search or comparison over the stored text misses matches that readers need and cannot use a folded copy, or if browsers stop honouring these characters.

**Challenge.** Copying shown text into another field; in-page search typed with an ordinary space; a font with no nonbreaking-hyphen glyph; quantities in languages that use other spaces, such as U+202F NARROW NO-BREAK SPACE in French.

### Required names

**Decision.** Configure required names with `label@1:any:graphemes=1..`, and use `label@1` alone only where an empty name is allowed.

**Promise.** No entry without a visible name is published, and ordinary, one-character and padded names are delivered.

**Boundary.** The browser checks the raw value before sending it, the policy repairs it afterwards, and only a check on the repaired value sees what will be stored. The minimum is measured on that value.

**Finding.** With the minimum, no blank name was published in either destination, and 3 of 3 real names were delivered. `label@1` alone refused only the two blank-looking characters its blank rule lists. It published the other blank names as empty ones, 3 of 6 from the form and 4 of 6 from a program, and Chromium showed each with no ink and an empty accessible name. The browser's `required` check refused only the empty field. Blank-looking characters beyond these six, and fonts that draw U+2800 with visible dots, are untested.

**Alternatives.** Pass-through published 5 blank names from the form and 6 from a program, `label@1` 3 and 4, and `label@1` with the minimum none. The browser's `required` attribute alone catches only the empty field.

**Retirement.** Retire the minimum when the destination itself refuses an empty stored name, or if the blank rule changes to match empty text.

**Challenge.** A blank-looking character that no repair removes and the blank rule does not list; a font that draws an invisible character; an optional name, where the minimum would refuse a valid empty answer.

### Length limits

**Decision.** Where a field has `maxlength`, check the text before it enters the field, with a maximum in UTF-16 units equal to `maxlength`.

**Promise.** A name that fits is saved whole, including a decomposed spelling that fits once composed, and a name that does not fit is refused with a reason instead of being cut.

**Boundary.** The browser applies `maxlength` when the text is pasted, before anything is sent, so only a check in the page sees the whole text. That check must count what `maxlength` counts.

**Finding.** Checked after sending, all six configurations delivered 1 of 4 cases correctly and saved 3 names cut. Checked before the field, `label@1` up to 5 UTF-16 units got 4 of 4 right, `label@1` up to 5 characters 3 of 4, and `label@1` with no limit 2 of 4. Other `maxlength` values, typed rather than pasted text, and other browsers are untested.

**Alternatives.** Today, a `maxlength` with a server-side `label@1` cuts long names silently. Dropping `maxlength` and refusing long names on the server with a UTF-16 limit avoids the cut but is not tested here.

**Retirement.** Retire this if browsers stop cutting pasted text, or if the field drops `maxlength` and the server refuses long names itself.

**Challenge.** A limit set in bytes for a database column; text typed one key at a time; a paste that ends in the middle of an emoji sequence the policy has not seen.

## How a result is decided

- **Pass:** the destination showed what the case requires, and saving the stored value again changed nothing.
- **Fail:** a reader got something else, such as one line instead of two, a split quantity or a blank entry.
- **Refused:** the component or the browser refused the value and nothing was published. Each case says whether a refusal is required, as for a blank required name, or unnecessary, as for a valid post.
- **Inconclusive:** an observation is missing or the two parsers disagree. It never counts as a pass.
- **Invalid:** an observer differed from its pinned build or failed its own check, an observation was of a different value from the one the component stored or the browser sent, or the run did not name a clean, committed build of the inspector. The attempt says nothing about the component.

*Changed from pass-through* compares a component with storing the text unchanged, on the same cases: *fixed* turns a wrong result right, *broke* turns a right one wrong, and *not reached* means the browser refused before the component saw the value.

## Cases and their sources

Each case states what the reader needs, cites where that expectation comes from, and names no component or rule. An *ordinary* case is everyday text that every sound configuration delivers. A *discriminating* case is one where configurations should differ, and a *neighbour* case is close to a discriminating one but needs a different result.

<!-- BEGIN TABLE: cases-markdown -->

- **`markdown-two-space-break`**
  - **Role.** discriminating
  - **Intent.** The author ends the first line of a paragraph with two spaces, the CommonMark spelling of a line break. Readers should see two lines in one paragraph.
  - **The reader needs.** parsed as `paragraph("first", hard-break, "second")`; shown as `first` / `second`
  - **A refusal is.** unacceptable
  - **Sources.** [CommonMark 0.31.2, Hard line breaks](https://spec.commonmark.org/0.31.2/#hard-line-breaks) · [HTML Living Standard, the br element](https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-br-element)
- **`markdown-backslash-break`**
  - **Role.** ordinary
  - **Intent.** The author ends the first line of a paragraph with a backslash, the other CommonMark spelling of a line break. Readers should see two lines in one paragraph.
  - **The reader needs.** parsed as `paragraph("first", hard-break, "second")`; shown as `first` / `second`
  - **A refusal is.** unacceptable
  - **Sources.** [CommonMark 0.31.2, Hard line breaks](https://spec.commonmark.org/0.31.2/#hard-line-breaks) · [HTML Living Standard, the br element](https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-br-element)
- **`markdown-soft-break`**
  - **Role.** ordinary
  - **Intent.** The author wraps a paragraph's source onto two lines with no trailing spaces. Readers should see one paragraph whose words flow on one line.
  - **The reader needs.** parsed as `paragraph("first", soft-break, "second")`; shown as `first second`
  - **A refusal is.** unacceptable
  - **Sources.** [CommonMark 0.31.2, Soft line breaks](https://spec.commonmark.org/0.31.2/#soft-line-breaks) · [CSS Text Module Level 3, segment break transformation](https://www.w3.org/TR/css-text-3/#line-break-transform)
- **`markdown-one-trailing-space`**
  - **Role.** neighbour
  - **Intent.** The author's first line ends with one stray space, which CommonMark ignores. Readers should see one paragraph whose words flow on one line, as without the space.
  - **The reader needs.** parsed as `paragraph("first", soft-break, "second")`; shown as `first second`
  - **A refusal is.** unacceptable
  - **Sources.** [CommonMark 0.31.2, Soft line breaks](https://spec.commonmark.org/0.31.2/#soft-line-breaks) · [CSS Text Module Level 3, segment break transformation](https://www.w3.org/TR/css-text-3/#line-break-transform)
- **`plain-trailing-spaces`**
  - **Role.** neighbour
  - **Intent.** The same bytes as the two-space Markdown break, in a plain text field. Readers should see two lines; the trailing spaces show nothing.
  - **The reader needs.** shown as `first` / `second`
  - **A refusal is.** unacceptable
  - **Sources.** [CSS Text Module Level 3, the white-space property and phase II trimming](https://www.w3.org/TR/css-text-3/#white-space-phase-2)
- **`plain-lines`**
  - **Role.** ordinary
  - **Intent.** Two lines of plain text. Readers should see two lines.
  - **The reader needs.** shown as `first` / `second`
  - **A refusal is.** unacceptable
  - **Sources.** [CSS Text Module Level 3, the white-space property](https://www.w3.org/TR/css-text-3/#white-space-property)

<!-- END TABLE: cases-markdown -->

<!-- BEGIN TABLE: cases-nonbreaking -->

- **`quantity-no-break-space`**
  - **Role.** discriminating
  - **Intent.** The author writes the thousands of a number after a no-break space (U+00A0), so 10 000 never splits across lines. Readers should see 10 000 on one line however narrow the column.
  - **The reader needs.** `10 000` on one line at every width; shown as `Total 10 000 EUR`
  - **A refusal is.** unacceptable
  - **Sources.** [Unicode 18.0.0 line-break classes, LineBreak.txt](https://www.unicode.org/Public/18.0.0/ucd/LineBreak.txt) · [Unicode Standard Annex #14, Line Breaking Algorithm, class GL](https://www.unicode.org/reports/tr14/#GL) · [CSS Text Module Level 3, white space processing](https://www.w3.org/TR/css-text-3/#white-space-processing)
- **`quantity-ordinary-space`**
  - **Role.** ordinary
  - **Intent.** The same quantity written with an ordinary space, so the author lets it break. Readers should see the text unchanged.
  - **The reader needs.** shown as `Total 10 000 EUR`
  - **A refusal is.** unacceptable
  - **Sources.** [CSS Text Module Level 3, white space processing](https://www.w3.org/TR/css-text-3/#white-space-processing)
- **`hyphenated-name-nonbreaking`**
  - **Role.** discriminating
  - **Intent.** The author writes a hyphenated given name with a nonbreaking hyphen (U+2011), so it never splits across lines. Readers should see Jean-Pierre on one line however narrow the column.
  - **The reader needs.** `Jean-Pierre` on one line at every width; shown as `Dear Jean-Pierre Martin`
  - **A refusal is.** unacceptable
  - **Sources.** [Unicode 18.0.0 line-break classes, LineBreak.txt](https://www.unicode.org/Public/18.0.0/ucd/LineBreak.txt) · [Unicode Standard Annex #14, Line Breaking Algorithm, class GL](https://www.unicode.org/reports/tr14/#GL) · [CSS Text Module Level 3, white space processing](https://www.w3.org/TR/css-text-3/#white-space-processing)
- **`hyphenated-name-ascii`**
  - **Role.** ordinary
  - **Intent.** The same name with an ordinary hyphen, so the author lets it break after the hyphen. Readers should see the text unchanged.
  - **The reader needs.** shown as `Dear Jean-Pierre Martin`
  - **A refusal is.** unacceptable
  - **Sources.** [CSS Text Module Level 3, white space processing](https://www.w3.org/TR/css-text-3/#white-space-processing)
- **`word-soft-hyphen`**
  - **Role.** discriminating
  - **Intent.** The author marks where a long German compound may break with a soft hyphen (U+00AD). In a column too narrow for the whole word, readers should see it break there, with a hyphen.
  - **The reader needs.** in a narrow column shown as `Donaudampfschiff-` / `fahrt`; shown as `Donaudampfschifffahrt`
  - **A refusal is.** unacceptable
  - **Sources.** [CSS Text Module Level 3, the hyphens property](https://www.w3.org/TR/css-text-3/#hyphens-property)

<!-- END TABLE: cases-nonbreaking -->

<!-- BEGIN TABLE: cases-labels -->

- **`name-empty`**
  - **Role.** discriminating
  - **Intent.** The member leaves the required name empty. No entry should be published, so the member is asked for a name.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [WCAG 2.2, 4.1.2 Name, Role, Value](https://www.w3.org/TR/WCAG22/#name-role-value) · [WCAG 2.2, 2.4.4 Link Purpose (In Context)](https://www.w3.org/TR/WCAG22/#link-purpose-in-context)
- **`name-three-spaces`**
  - **Role.** discriminating
  - **Intent.** The member types three spaces into the required name. No entry should be published, so the member is asked for a name.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [WCAG 2.2, 4.1.2 Name, Role, Value](https://www.w3.org/TR/WCAG22/#name-role-value) · [WCAG 2.2, 2.4.4 Link Purpose (In Context)](https://www.w3.org/TR/WCAG22/#link-purpose-in-context)
- **`name-no-break-space`**
  - **Role.** discriminating
  - **Intent.** The member types a single no-break space (U+00A0) into the required name. No entry should be published.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [WCAG 2.2, 4.1.2 Name, Role, Value](https://www.w3.org/TR/WCAG22/#name-role-value) · [WCAG 2.2, 2.4.4 Link Purpose (In Context)](https://www.w3.org/TR/WCAG22/#link-purpose-in-context)
- **`name-zero-width-space`**
  - **Role.** discriminating
  - **Intent.** The member pastes a single zero-width space (U+200B) into the required name. No entry should be published.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [WCAG 2.2, 4.1.2 Name, Role, Value](https://www.w3.org/TR/WCAG22/#name-role-value) · [WCAG 2.2, 2.4.4 Link Purpose (In Context)](https://www.w3.org/TR/WCAG22/#link-purpose-in-context)
- **`name-hangul-filler`**
  - **Role.** discriminating
  - **Intent.** The member enters a single Hangul filler (U+3164), a letter that displays as nothing and is used to make names look empty. No entry should be published.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [Unicode 18.0.0 character data, DerivedCoreProperties.txt](https://www.unicode.org/Public/18.0.0/ucd/DerivedCoreProperties.txt) · [WCAG 2.2, 2.4.4 Link Purpose (In Context)](https://www.w3.org/TR/WCAG22/#link-purpose-in-context)
- **`name-braille-blank`**
  - **Role.** discriminating
  - **Intent.** The member enters a single braille pattern blank (U+2800), a cell with no dots raised. No entry should be published.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [Unicode code chart U+2800 Braille Patterns](https://www.unicode.org/charts/PDF/U2800.pdf) · [WCAG 2.2, 2.4.4 Link Purpose (In Context)](https://www.w3.org/TR/WCAG22/#link-purpose-in-context)
- **`name-ordinary`**
  - **Role.** ordinary
  - **Intent.** The member enters an ordinary two-word name. The list should show it, and assistive technology should announce it.
  - **The reader needs.** shown and announced as `Ada Lovelace`
  - **A refusal is.** unacceptable
  - **Sources.** [Accessible Name and Description Computation 1.2, name from content](https://www.w3.org/TR/accname-1.2/#computation-steps)
- **`name-one-character`**
  - **Role.** ordinary
  - **Intent.** The member's name is one Chinese character, the surname Li (U+674E). The list should show it, and assistive technology should announce it.
  - **The reader needs.** shown and announced as `李`
  - **A refusal is.** unacceptable
  - **Sources.** people use one-character names and handles, and a list should show them as entered (reader judgement, not yet reviewed) · [Accessible Name and Description Computation 1.2, name from content](https://www.w3.org/TR/accname-1.2/#computation-steps)
- **`name-padded`**
  - **Role.** neighbour
  - **Intent.** The member types a name with two spaces before and after it. The list should show and announce the name without the spaces.
  - **The reader needs.** shown and announced as `Ada`
  - **A refusal is.** unacceptable
  - **Sources.** [CSS Text Module Level 3, phase II trimming](https://www.w3.org/TR/css-text-3/#white-space-phase-2) · spaces around a one-line name carry nothing for a listener, so the announced name should be the name alone (reader judgement, not yet reviewed)

<!-- END TABLE: cases-labels -->

<!-- BEGIN TABLE: cases-length -->

- **`length-decomposed-name`**
  - **Role.** discriminating
  - **Intent.** The member pastes the name Renée with its accent written as a separate combining mark (U+0301), as text copied from some PDFs and file names is. With the precomposed letter it is five UTF-16 units and fits the field. The list should show Renée.
  - **The reader needs.** shown and announced as `Renée`
  - **A refusal is.** unacceptable
  - **Sources.** [Unicode Standard Annex #15, canonical equivalence](https://www.unicode.org/reports/tr15/#Canon_Compat_Equivalence) · [HTML Living Standard, the maxlength attribute](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-maxlength)
- **`length-composed-name`**
  - **Role.** ordinary
  - **Intent.** The member types Renée with the precomposed letter, five UTF-16 units. The list should show it.
  - **The reader needs.** shown and announced as `Renée`
  - **A refusal is.** unacceptable
  - **Sources.** [HTML Living Standard, the maxlength attribute](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-maxlength)
- **`length-emoji-name`**
  - **Role.** discriminating
  - **Intent.** The member pastes Li, a space and the woman technologist emoji (U+1F469 U+200D U+1F4BB): four characters to a reader, eight UTF-16 units to the field. It does not fit, so the member should be told rather than have the name cut.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [HTML Living Standard, the maxlength attribute](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-maxlength) · [Unicode Technical Standard #51, emoji ZWJ sequences](https://www.unicode.org/reports/tr51/#Emoji_ZWJ_Sequences)
- **`length-long-name`**
  - **Role.** neighbour
  - **Intent.** The member types Alexander, nine letters, into the five-unit field. The member should be told it does not fit rather than have it saved as Alexa.
  - **The reader needs.** no entry published
  - **A refusal is.** required
  - **Sources.** [HTML Living Standard, the maxlength attribute](https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-maxlength) · a shortened name is a different name, so the member must be told it does not fit rather than see it cut (reader judgement, not yet reviewed)

<!-- END TABLE: cases-length -->

## Every case can fail

Each case also runs through a component that is wrong on purpose, and the case must give it a wrong result. That shows the case can tell a wrong delivery from a right one.

<!-- BEGIN TABLE: witnesses -->

| Case | Destination | Broken component | Result, which must be wrong |
| --- | --- | --- | --- |
| `length-decomposed-name` | Five-unit name field, checked before the field | Pass-through | **Fail**: `Rene\u{0301}` |
| `length-composed-name` | Five-unit name field, checked before the field | Broken: drops non-ASCII | **Fail**: `Rene` |
| `length-emoji-name` | Five-unit name field, checked before the field | Pass-through | **Fail**: `Li \u{1F469}` |
| `length-long-name` | Five-unit name field, checked before the field | Pass-through | **Fail**: `Alexa` |
| `markdown-two-space-break` | CommonMark post | Broken: strips line-end spaces | **Fail**: `first second` |
| `markdown-backslash-break` | CommonMark post | Broken: joins lines | **Fail**: `first\\ second` |
| `markdown-soft-break` | CommonMark post | Broken: doubles line feeds | **Fail**: `first` / `second` |
| `markdown-one-trailing-space` | CommonMark post | Broken: doubles line feeds | **Fail**: `first` / `second` |
| `plain-trailing-spaces` | Plain multiline text | Broken: joins lines | **Fail**: `first␠␠␠second` |
| `plain-lines` | Plain multiline text | Broken: joins lines | **Fail**: `first second` |
| `quantity-no-break-space` | Prose in a narrow column | Broken: folds nonbreaking characters | **Fail**: split at 6 of 16 widths, as at 96 px: `Total 10` / `000 EUR` |
| `quantity-ordinary-space` | Prose in a narrow column | Broken: keeps the first word | **Fail**: `Total` |
| `hyphenated-name-nonbreaking` | Prose in a narrow column | Broken: folds nonbreaking characters | **Fail**: split at 11 of 16 widths, as at 128 px: `Dear Jean-` / `Pierre Martin` |
| `hyphenated-name-ascii` | Prose in a narrow column | Broken: keeps the first word | **Fail**: `Dear` |
| `word-soft-hyphen` | Prose in a narrow column | Broken: folds nonbreaking characters | **Fail**: at 160 px: `Donaudampfschifffahrt`, wider than the column |
| `name-empty` | Required name sent by a program | Pass-through | **Fail**: blank entry, empty accessible name |
| `name-three-spaces` | Required name typed into a form | Pass-through | **Fail**: blank entry, empty accessible name |
| `name-no-break-space` | Required name typed into a form | Pass-through | **Fail**: blank entry, accessible name `\u{00A0}` |
| `name-zero-width-space` | Required name typed into a form | Pass-through | **Fail**: blank entry, accessible name `\u{200B}` |
| `name-hangul-filler` | Required name typed into a form | Pass-through | **Fail**: blank entry, accessible name `\u{3164}` |
| `name-braille-blank` | Required name typed into a form | Pass-through | **Fail**: blank entry, accessible name `\u{2800}` |
| `name-ordinary` | Required name sent by a program | Broken: keeps the first word | **Fail**: `Ada` |
| `name-one-character` | Required name sent by a program | Broken: drops non-ASCII | **Fail**: blank entry, empty accessible name |
| `name-padded` | Required name sent by a program | Broken: keeps the first word | **Fail**: blank entry, empty accessible name |

<!-- END TABLE: witnesses -->

## Components and observers

The baselines and broken components are written in Python without text-policy. text-policy runs through its `text-inspect` binary built from this repository, which must report the pinned policy string.

<!-- BEGIN TABLE: components -->

| Component | What it does |
| --- | --- |
| Pass-through | Stores the text unchanged. |
| NFC only | Normalizes the text to Unicode Normalization Form C with Python's unicodedata. |
| LF only | Converts each CRLF and lone CR to a line feed. |
| prose@1 | `text-inspect --policy prose@1` |
| prose@1 keeping line-end spaces | `text-inspect --policy-string prose@1:any:line-end-whitespace@1=permit` |
| prose@1 refusing line-end spaces | `text-inspect --policy-string prose@1:any:line-end-whitespace@1=reject` |
| prose@1 replacing space and hyphen variants, deleting soft hyphens | `text-inspect --policy-string prose@1:any:hyphen-variants@1=repair,soft-hyphens@1=repair,space-variants@1=repair` |
| label@1 | `text-inspect --policy label@1` |
| label@1 with at least 1 character | `text-inspect --policy-string label@1:any:graphemes=1..` |
| label@1 up to 5 characters | `text-inspect --policy-string label@1:any:graphemes=..5` |
| label@1 up to 5 UTF-16 units | `text-inspect --policy-string label@1:any:utf16=..5` |
| Broken: strips line-end spaces | Deletes spaces and tabs before each line feed and at the end, whatever the format. |
| Broken: doubles line feeds | Replaces each line feed with two, as a converter that turns lines into paragraphs does. |
| Broken: joins lines | Replaces each line feed with a space. |
| Broken: keeps the first word | Keeps the text before the first space, as code that splits a name on spaces does. |
| Broken: folds nonbreaking characters | Replaces each no-break space with a space and each nonbreaking hyphen with a hyphen, and deletes soft hyphens. |
| Broken: drops non-ASCII | Deletes every character outside ASCII. |

<!-- END TABLE: components -->

<!-- BEGIN TABLE: observers -->

- [markdown-it-py 4.3.0, CommonMark preset](https://pypi.org/project/markdown-it-py/4.3.0/) parses each stored post as CommonMark and renders the HTML the page shows.
- [pandoc 3.7.0.2, commonmark reader](https://github.com/jgm/pandoc/releases/tag/3.7.0.2) parses each stored post as CommonMark with an independent implementation, as a cross-check.
- [Chrome for Testing 153.0.8010.12, headless shell](https://googlechromelabs.github.io/chrome-for-testing/) shows each page in DejaVu Sans and reports the lines a reader sees, whether a name leaves any ink, the name assistive technology announces, and what a required field sends.

<!-- END TABLE: observers -->

[suite.toml](suite.toml) pins each observer by version and digest and defines the components and destinations; [the cases](cases) hold the requirements, and [the evidence](evidence/2026-12-24-rules4b.jsonl) holds every observation.

## Reproduce

The record step needs pandoc 3.7.0.2, Node.js 22 or newer and the Chromium build that the repository's browser tests use. From the repository root:

```sh
cargo build --locked --offline -p text-policy --bin text-inspect
uv run --offline --no-project --with markdown-it-py==4.3.0 --with mdurl==0.1.2 \
    python -I destinations/run.py --record destinations/evidence/new-run.jsonl
```

Point `evidence` in `suite.toml` at the new file, then regenerate and check the tables:

```sh
uv run --offline --no-project python -I destinations/check.py --write
```

`scripts/gate.sh` reruns the components and the markdown-it-py parse against the saved evidence, checks that every saved observation is of the value it belongs to, and checks the tables, so a change in what a component delivers stops the gate until the evidence is recorded again.

## Not covered yet

- Copying and in-page search of text that keeps no-break characters, which decide what keeping them costs.
- Length limits beyond one `maxlength` value in Chromium: byte limits in databases, platform counters that weigh URLs and emoji, and saving, reopening and resubmitting a value near its limit.
- Joining and word-break characters in Persian, Indic and Southeast Asian scripts, lookalike names, bidirectional text, and rich-text ranges, which need reviewed multilingual text and human readers.
