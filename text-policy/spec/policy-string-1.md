# Policy string 1

A `tp1:` string is the one stored spelling of a text-policy policy: its edition, repertoire, rule actions, length limits and byte-order-mark handling, sealed with a 16-digit checksum. Store, send and compare only these strings. To read one, run the checks in [Read a pinned string](#read-a-pinned-string) in order and report the first failure's error kind and byte range; to write one, follow [Write the pinned string](#write-the-pinned-string). [Evaluation semantics](core-1.md) · [Edition manifest](edition-manifest-1.md)

```text
tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1:graphemes=..80,invisibles@1=reject,non-nfc@1=repair:270ac349c71013e9
```

This policy uses the Unicode 18 edition, allows Latin letters, refuses invisible formatting characters, repairs text to NFC and limits a value to 80 grapheme clusters. Every other rule permits. The last 16 hex digits are the checksum of everything before the final `:`.

Two strings are the same policy exactly when they are equal byte for byte, and every policy has exactly one string. A short form such as `prose@1:any` is typed input for the inspector and debugger links; they expand it at once into a `tp1:` string, and nothing stores, sends or compares a short form.

## Grammar

A pinned string matches `policy` exactly, byte for byte, with case-sensitive literals. Nothing is trimmed, unescaped or percent-decoded before matching. [RFC 5234](https://www.rfc-editor.org/rfc/rfc5234.html) · [Case-sensitive ABNF strings](https://www.rfc-editor.org/rfc/rfc7405.html)

```abnf
policy      = body ":" check
body        = %s"tp1:" edition ":" repertoire [":" settings]

repertoire  = %s"any" / pack-list ["+" scalar-list] / scalar-list
pack-list   = pack *("+" pack)
scalar-list = scalar-span *("+" scalar-span)
scalar-span = scalar-hex [".." scalar-hex]
scalar-hex  = %s"u" (4hex-lc / nzhex 4*5hex-lc)
hex-lc      = DIGIT / %x61-66
nzhex       = %x31-39 / %x61-66
settings    = setting *("," setting)
setting     = rule "=" action / unit "=" bounds / %s"bom=strip"
action      = %s"reject" / %s"repair"

unit        = %s"bytes" / %s"scalars" / %s"utf16" / %s"graphemes"
bounds      = uint ".." [uint] / ".." uint

rule        = definition
pack        = definition
definition  = name "@" positive
name        = lower *(lower / DIGIT) *("-" 1*(lower / DIGIT))

edition     = %s"u" uint "." uint "." uint
              %s"-e" uint "." uint
              %s"-cldr" uint ["." uint ["." uint]]
              %s"-r" positive

uint        = "0" / positive
positive    = %x31-39 *DIGIT
lower       = %x61-7A
check       = 16(DIGIT / %x61-66)
```

The alphabet is lowercase ASCII letters, digits and `-` `.` `@` `+` `,` `=` `:`. Each of these is literal in a POSIX shell word and in a URL fragment without percent-encoding. Read a fragment as the raw bytes after `#`; form decoding turns `+` into a space, which the reader refuses. Sections are separated by `:`, packs by `+` and settings by `,`, and none of these occurs inside an identifier, bound or checksum.

A policy file holds the pinned string, optionally followed by one LF (`0A`), and nothing else; `text-inspect --print-policy-string` writes exactly that. The inspector's policy-file reader also accepts CRLF, blank lines and `#` comment lines around the string, as a convenience outside this format. [Policy strings in the inspector](../docs/inspector.md#policy-strings)

## Meaning

- **`tp1`:** Evaluation under `core@1` with strict decoding.
- **Edition:** The installed edition with exactly this ID, which supplies the Unicode data. A reader never substitutes another edition. [Unavailable editions](edition-manifest-1.md#unavailable-editions)
- **`any`:** An unrestricted repertoire: `repertoire@1` does not apply.
- **Pack IDs and scalar spans:** `repertoire@1` refuses text outside the union of the selected packs and explicit scalar spans (a bare scalar list admits only the listed spans, with no shared symbols). Each span is `uXXXX` (four lowercase hex digits for BMP scalars, five or six without a leading zero for supplementary scalars) or an inclusive range `uXXXX..uYYYY` that never crosses surrogates (`U+D800..=U+DFFF`). Spans are sorted, disjoint, non-adjacent (coalesced), capped at 64, and every scalar must pass Gate 4 eligibility (assigned, not a noncharacter, not Private Use `Co`, not `Cc`, not `White_Space`, not non-PCM `Cf`, not a combining mark, and `NFC_QC=Yes`). Additions never override any rule.
- **`RULE=reject`:** The rule refuses what it matches.
- **`RULE=repair`:** The rule repairs what it matches.
- **A rule without a setting:** Permits. Adding a rule to the catalogue never changes an existing policy.
- **`UNIT=MIN..MAX`:** Inclusive length bounds on the accepted text in that unit: UTF-8 `bytes`, Unicode `scalars`, `utf16` code units or default extended `graphemes`. Leaving out a bound leaves that side unbounded.
- **`bom=strip`:** Strip an exact initial signature of a declared raw-byte encoding, except directly before `#!`. Without it, a leading U+FEFF is text. [Ingress](core-1.md#ingress-and-source-coordinates)
- **Check:** The first 16 lowercase hex digits of SHA-256 over the bytes of `body`.

Every bound is an integer from 0 through 9,007,199,254,740,991 (2<sup>53</sup> − 1), so it survives a JSON number in any language. A bound belongs to the policy whatever an installation can evaluate: a maximum above an implementation's input cap is valid and keeps its meaning. [Coordinate ceiling](core-1.md#coordinate-ceiling)

## Write the pinned string

1. Write `tp1:` and the edition ID.
2. Write `:` and `any` for an unrestricted repertoire, or the pack IDs in ascending byte order followed by the canonical sorted and coalesced scalar spans (`uXXXX` or `uXXXX..uYYYY`, at most 64) in ascending code-point order, all joined by `+`.
3. Collect one `RULE=reject` or `RULE=repair` setting for each rule that does not permit, one `UNIT=MIN..MAX` setting for each unit with at least one bound, and `bom=strip` when the policy strips the signature. Sort the settings by key, the part before `=`, in ascending byte order, and join them with `,`. When there is at least one setting, write `:` and the list.
4. Write `:` and the checksum: the first 8 bytes of SHA-256 over the ASCII bytes written so far, as 16 lowercase hex digits.

Defaults are left out: a permitting rule, an absent bound and `bom=text` have no spelling, and a policy without settings has no settings section. Bounds are decimal without leading zeros. A bound that can never fail, such as `bytes=0..`, is kept: it is a different policy from one without the bound, though both admit the same texts.

For example, the body `tp1:u18.0.0-e18.0-cldr49-r1:any` has a SHA-256 digest beginning `3babb8a0dbc84057f4dc`, so its pinned string is `tp1:u18.0.0-e18.0-cldr49-r1:any:3babb8a0dbc84057`.

The checksum catches accidental edits, truncation and copying errors; without it, dropping the last setting of a list can leave another valid policy. It costs 17 bytes. It is not authentication, since anyone can compute it, and equal checksums do not make two policies equal: compare the complete strings.

## Read a pinned string

Run these checks in order and stop at the first failure. Each failure has a kind and a half-open byte range `[start,end)` in the input. The range of a part is its bytes; for an empty part it is the one separator byte before it, and for an empty first section it is the empty range `[0,0)`.

1. **Version.** Take the bytes before the first `:`, if the input has one. If they are `tp` followed by a `positive` other than `1`, report `UnsupportedVersion` over them, whatever follows, since another version can use other bytes.
2. **Alphabet.** At the first byte outside the alphabet, report `InvalidSyntax` over that byte, or over the whole character when the bytes there begin a valid UTF-8 character. A reader names a line feed, carriage return or space that copying added, and a byte-order mark, so that a string read from a file with its line ending says what to remove.
3. **Marker.** Split the input at every `:` into sections. If the first section is not `tp1`, report `InvalidSyntax` over it.
4. **Shape.** With anything other than four or five sections, report `InvalidSyntax` over the whole input. The second section is the edition, the last the checksum, the third the repertoire, and with five sections the fourth holds the settings. If the checksum section is not 16 lowercase hex digits, report `InvalidSyntax` over it.
5. **Checksum.** If the checksum of the body differs from the checksum section, report `ChecksumMismatch` over the checksum section. The checksum covers the body's bytes, so this needs no edition or ID: an edited or mistyped pin is invalid, and only an intact pin can be unavailable.
6. **Edition.** If the second section does not match `edition`, report `InvalidSyntax` over it. If no installed edition has this ID, report `FeatureDisabled` over it when the build knows the edition but leaves out its feature, and `UnsupportedEdition` otherwise.
7. **Repertoire.** If it is `any`, the repertoire is unrestricted. If it is a preset ID that the catalogue defines, such as `prose@1`, report `InvalidSyntax` over it. Otherwise split it at every `+` into packs (optional, first) followed by scalar spans (optional, after packs). Check each pack in turn, finishing one before starting the next:
   1. not a `definition`: `InvalidSyntax` over the pack;
   2. equal to the pack before it: `Duplicate` over the pack;
   3. before the pack before it in byte order: `Noncanonical` over the pack;
   4. not in the catalogue: `UnknownId` over the pack;
   5. in the catalogue but left out of the build: `FeatureDisabled` over the pack.
   Then check each scalar span (a pack appearing after a scalar span is `Noncanonical` over that pack):
   1. not matching `scalar-span`, out of Unicode range, surrogate, crossing `U+D7FF..U+E000`, or reversed (`start > end`): `InvalidSyntax` over the span;
   2. singleton range (`start == end`): `Noncanonical` over the span;
   3. before the previous span (`start < prev.start`): `Noncanonical` over the span;
   4. equal to or overlapping the previous span (`start <= prev.end`): `Duplicate` over the span;
   5. adjacent to the previous span (`prev.end != 0xD7FF && prev.end + 1 == start`): `Noncanonical` over the span;
   6. more than 64 spans in total: `InvalidSyntax` over the 65th span;
   7. any scalar failing Gate 4 eligibility: `InvalidRepertoireScalar` over the span.
8. **Settings.** Split the settings section at every `,` and check each setting in turn, finishing one before starting the next. With no `=`, report `InvalidSyntax` over the setting. Otherwise the key is everything before the first `=` and the value everything after it. Compare the key with the previous setting's key: equal gives `Duplicate` over the setting, and earlier in byte order gives `Noncanonical` over the setting. Then by key:
   - `bom`: `strip` sets stripping; `text` gives `RedundantSetting` over the setting; anything else gives `InvalidSyntax` over the value.
   - A unit: split the value at its first `..`; without one, report `InvalidSyntax` over the value. Read the minimum, then the maximum, when present: not a `uint` gives `InvalidSyntax` over that number, and above 9,007,199,254,740,991 gives `IntegerOutOfRange` over it. If both are absent, report `InvalidSyntax` over the value; if the minimum exceeds the maximum, `ConflictingLimits` over the value.
   - A `definition`: a value other than `reject` or `repair` gives `InvalidSyntax` over the value; a rule not in the catalogue gives `UnknownId` over the key; `repair` for a rule without a repair gives `NoRepair` over the setting; a rule left out of the build gives `FeatureDisabled` over the key.
   - Anything else gives `InvalidSyntax` over the key.
9. **Spelling.** Write the body from what was read, as in [Write the pinned string](#write-the-pinned-string). If it differs from the input before the last `:`, report `Noncanonical` over the section containing the first differing byte. Every string that passes steps 1–8 already spells its parts canonically, so this step catches only reader defects.

A correct checksum cannot make a preset, `permit` or a noncanonical spelling valid, because the checksum covers bytes, not meaning. A reader that runs out of memory reports `AllocationFailed`, which says nothing about the string.

### Negative examples

Unless the explanation says otherwise, each string carries the correct checksum of its malformed body, so the body error shows. Each range is given with the bytes it selects.

- `tp2:u18.0.0-e18.0-cldr49-r1:any:fc70481d311f3d38`: `UnsupportedVersion` at `[0,3)` `tp2`. Another version marker is recognized first.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bom=Strip:1ceeb69a088c05b4`: `InvalidSyntax` at `[36,37)` `S`. The first byte outside the alphabet.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:0123456789ABCDEF`: `InvalidSyntax` at `[42,43)` `A`. An uppercase checksum: the alphabet check comes before the checksum's shape.
- `tp1:u18.0.00-e18.0-cldr49-r1:any:425bfb5e0ffda5d7`: `InvalidSyntax` at `[4,28)` `u18.0.00-e18.0-cldr49-r1`. An edition ID with a leading zero.
- `tp1:u19.0.0-e19.0-cldr50-r1:any:c6815be1306675fc`: `UnsupportedEdition` at `[4,27)` `u19.0.0-e19.0-cldr50-r1`. A well-formed edition that the build does not install.
- `tp1:u19.0.0-e19.0-cldr50-r1`: `InvalidSyntax` at `[0,27)`, the whole input. No checksum: the number of sections is checked before the edition.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:cr@1=repair:bom=strip:b41572ed8ea6fd3a`: `InvalidSyntax` at `[0,70)`, the whole input. Six sections.
- `tp1:u18.0.0-e18.0-cldr49-r1:prose@1:462c3de51d95fd17`: `InvalidSyntax` at `[28,35)` `prose@1`. A preset where the repertoire belongs.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+greek-text@1:b4f3ecc2140e6342`: `Noncanonical` at `[41,53)` `greek-text@1`. Packs out of order.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+latin-text@1:e1115789c3536a47`: `Duplicate` at `[41,53)` `latin-text@1`. A pack repeated next to itself.
- `tp1:u18.0.0-e18.0-cldr49-r1:east-asian-text@1+latin-text@1+east-asian-text@1:48621422d3260f82`: `Noncanonical` at `[59,76)` `east-asian-text@1`. A repeat that is not adjacent is out of order first.
- `tp1:u18.0.0-e18.0-cldr49-r1:zzz@1+latin-text@1:cbf762d1a2ad0ffa`: `UnknownId` at `[28,33)` `zzz@1`. The first pack fails before the second is compared.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:emoji@1=permit:edcc668b4f508584`: `InvalidSyntax` at `[40,46)` `permit`. `permit` belongs only to short forms.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:zzz@1=permit:0917493b1c28f043`: `InvalidSyntax` at `[38,44)` `permit`. The value is checked before the rule ID.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:emoji@2=reject:0a0a4dbff1394a97`: `UnknownId` at `[32,39)` `emoji@2`. A well-formed rule ID that the catalogue does not define, in an intact pin: unavailable.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:emoji@2=reject:ee033dd648b36e5d`: `ChecksumMismatch` at `[47,63)` `ee033dd648b36e5d`. The same ID typed into a pin of `emoji@1`: the checksum, checked first, shows the edit, so the pin is invalid.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:emoji@1=repair:fa87898444d82084`: `NoRepair` at `[32,46)` `emoji@1=repair`. A rule without a repair.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:non-nfc@1=repair,foo=bar:b8043cc50407d6e1`: `Noncanonical` at `[49,56)` `foo=bar`. Order is checked before the key, so an unknown key out of order is out of order.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:cr@1=repair,zoo=bar:e85c48450b49e9f3`: `InvalidSyntax` at `[44,47)` `zoo`. An unknown key in order.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bom=text:32ebee7891a5b2bd`: `RedundantSetting` at `[32,40)` `bom=text`. The default, spelled out.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bytes=..080:ba0096a2128425a2`: `InvalidSyntax` at `[40,43)` `080`. A leading zero.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bytes=..9007199254740992:674606deb1b99f35`: `IntegerOutOfRange` at `[40,56)` `9007199254740992`. One above the largest bound.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bytes=9007199254740992..1:c9b03ed50136c962`: `IntegerOutOfRange` at `[38,54)` `9007199254740992`. Each number is read before the bounds are compared.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bytes=5..4:8b76706bc9e4dd6a`: `ConflictingLimits` at `[38,42)` `5..4`. A minimum above its maximum.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:bytes=..:cd132aae153b827a`: `InvalidSyntax` at `[38,40)` `..`. Neither bound.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:cr@1=repair,,non-nfc@1=repair:ed9fc81ef5e3bbd0`: `InvalidSyntax` at `[43,44)` `,`. An empty setting gives the separator before it.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1::e3a7358b0a43a04c`: `InvalidSyntax` at `[40,41)` `:`. An empty settings section.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:emoji@1=repair:0000000000000000`: `ChecksumMismatch` at `[47,63)` `0000000000000000`. With a wrong checksum as well, the checksum fails first.
- `tp1:u18.0.0-e18.0-cldr49-r1:any:3babb8a0dbc84058`: `ChecksumMismatch` at `[32,48)` `3babb8a0dbc84058`. Only the checksum is wrong.
- `tp1:u18.0.0-e18.0-cldr49-r1:u2212+latin-text@1:f8c7ebd1e9cb2a7a`: `Noncanonical` at `[34,46)` `latin-text@1`. A pack after a scalar span.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+U2212:937fa1b25fdd5640`: `InvalidSyntax` at `[41,42)` `U`. An uppercase hex prefix.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u02212:46adce8335b9e444`: `InvalidSyntax` at `[41,47)` `u02212`. A leading zero on a BMP scalar.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u2212..u2212:1d9d5a354df68b09`: `Noncanonical` at `[41,53)` `u2212..u2212`. A singleton range.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u2213..u2212:2df2c3e37a97936a`: `InvalidSyntax` at `[41,53)` `u2213..u2212`. A reversed range.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u2212+u2212:1e4ffbf5e387ccae`: `Duplicate` at `[47,52)` `u2212`. A duplicate scalar span.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u2212+u2213:7e72b076376c54cf`: `Noncanonical` at `[47,52)` `u2213`. Adjacent spans that must coalesce.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u0009:95ed0308097cd673`: `InvalidRepertoireScalar` at `[41,46)` `u0009`. A control character fails Gate 4 eligibility.
- `tp1:u18.0.0-e18.0-cldr49-r1:latin-text@1+u212b:6c9f7ca02283b73d`: `InvalidRepertoireScalar` at `[41,46)` `u212b`. An `NFC_QC=No` scalar fails Gate 4 eligibility.

## Unavailable or invalid

A refused pinned string is one of two things, and its error kind alone says which. Four kinds mean that the string names something this build cannot evaluate, a later version of the format or an edition or definition the build lacks: the policy is unavailable here, not wrong. Every other kind means that the string is invalid: it is not a policy at all. No reader substitutes anything for either.

- **`UnsupportedVersion`** (Unavailable)
  - **Cause.** The string starts with another version's marker, such as `tp2:`. This build reads only `tp1:`, so it cannot judge the rest.
  - **What to do.** Keep the pin. Use a release that reads that version.
- **`UnsupportedEdition`** (Unavailable)
  - **Cause.** No installed edition has this ID, and the build does not know it.
  - **What to do.** Keep the pin. Use a build that installs the edition, or migrate the pin. [Migration](edition-manifest-1.md#migration)
- **`UnknownId`** (Unavailable)
  - **Cause.** The build's catalogue defines no rule, pack or preset with this ID, such as one from a later release or one retired.
  - **What to do.** Keep the pin. Use a release whose catalogue defines the ID, or migrate the pin.
- **`FeatureDisabled`** (Unavailable)
  - **Cause.** The build knows the edition, rule or pack but was compiled without its Cargo feature: `edition-u18`; `emoji-data`, which `emoji@1` and `invisibles@1`, and so all three presets, need; or one of `pack-arabic-script`, `pack-latin-text`, `pack-greek-text`, `pack-cyrillic-text` and `pack-east-asian-text`.
  - **What to do.** Keep the pin. Use a build with the named feature.
- **Every other kind** (Invalid)
  - **Cause.** The bytes are not a pinned policy string: they break the grammar, the canonical spelling or the checksum.
  - **What to do.** Restore the stored string from a good copy, or build the policy again and store its new pin.

`AllocationFailed` is neither: the reader ran out of memory, which says nothing about the string. The C, Python and JavaScript bindings give the kind as a numbered code beside the policy error status, so they tell the two answers apart the same way. [Tell unavailable from invalid](../../text-policy-ffi/README.md#tell-unavailable-from-invalid)

An installed edition does not establish that a definition is available: the edition digest does not cover the catalogue, so a reader checks each pack and rule ID on its own. [Definition retirement](edition-manifest-1.md#definition-retirement)

## Errors

- **`InvalidSyntax`**: The bytes do not match the grammar: a byte outside the alphabet, a wrong number of sections, a section that fails its production, an unknown setting key, an action other than `reject` and `repair` (or `permit` in a short form), a `bom` value other than `strip`, a preset where a repertoire belongs, or a short form where a pinned string belongs.
- **`UnsupportedVersion`**: A version marker other than `tp1`, such as `tp2:`.
- **`UnsupportedEdition`**: A well-formed edition ID that the build neither installs nor knows.
- **`UnknownId`**: A well-formed preset, pack or rule ID that the catalogue does not define.
- **`Duplicate`**: A pack or setting key equal to the one just before it.
- **`Noncanonical`**: Packs or setting keys out of byte order, or any other difference from the pinned spelling.
- **`RedundantSetting`**: `bom=text`, or in a short form an action the rule already has, including `permit` for a rule the start does not set.
- **`NoRepair`**: `repair` for a rule without a repair, such as `emoji@1`.
- **`ConflictingLimits`**: A minimum greater than its maximum.
- **`IntegerOutOfRange`**: A bound above 9,007,199,254,740,991.
- **`ChecksumMismatch`**: A pinned body whose checksum differs.
- **`UnexpectedChecksum`**: A short form that ends in a checksum.
- **`InvalidRepertoireScalar`**: An explicit scalar span in a repertoire contains a scalar that fails Gate 4 eligibility (unassigned `Cn`, noncharacter, Private Use `Co`, `Cc`, `White_Space`, non-PCM `Cf`, combining mark `Mn`/`Mc`/`Me`, or `NFC_QC != Yes`). Invalid, not unavailable.
- **`FeatureDisabled`**: A known edition or definition that needs a Cargo feature the build leaves out.
- **`AllocationFailed`**: The reader ran out of memory. It is not a verdict on the string.

The C, Python and JavaScript bindings report each kind as a numbered code with the same byte range; an allocation failure comes back as the allocation-failure status instead. [C header](../../text-policy-ffi/include/text_policy.h)

## Presets

A policy holds no preset. `prose@1`, `label@1` and `source@1` are expansions that a builder, a short form or a selector uses to fill the rule map and the BOM handling, which later settings then change directly. `source@1` checks files, so it also sets `bom=strip`: a file's encoding signature is read as its encoding, not as text, and the other two presets leave a leading U+FEFF as text. A tool labels a policy with a preset's name when its rule map equals that expansion exactly, whatever its repertoire, limits, edition and BOM mode, and describes any other policy by what it checks. The field equivalences in `core@1` attach to these exact rule maps, however they were built. A preset's expansion never changes; a new recommendation gets a new preset ID. [Declared field equivalences](core-1.md#declared-field-equivalences)

- **`prose@1`**
  - **`repair`.** `cr@1`, `line-end-whitespace@1`, `non-nfc@1`, `paste-debris@1`
  - **`reject`.** `bidi-controls@1`, `controls-except-lf@1`, `detached-marks@1`, `excessive-marks@1`, `invisibles@1`, `nonstandard-separators@1`, `object-replacements@1`, `private-use@1`, `replacement-characters@1`, `tag-payloads@1`, `unassigned@1`
- **`label@1`**
  - **`repair`.** `cr@1`, `hyphen-variants@1`, `latin-ligatures@1`, `non-nfc@1`, `outer-whitespace@1`, `paste-debris@1`, `soft-hyphens@1`, `space-variants@1`, `word-joiners@1`
  - **`reject`.** `bidi-controls@1`, `blank-substitutes@1`, `blank@1`, `controls-except-lf@1`, `detached-marks@1`, `direction-marks@1`, `excessive-marks@1`, `invisibles@1`, `line-breaks@1`, `mixed-script-words@1`, `nonstandard-separators@1`, `object-replacements@1`, `private-use@1`, `repeated-spaces@1`, `replacement-characters@1`, `styled-alphanumerics@1`, `tag-payloads@1`, `unassigned@1`
- **`source@1`**
  - **`repair`.** none
  - **`reject`.** `bidi-controls@1`, `blank-substitutes@1`, `direction-marks@1`, `invisibles@1`, `nonstandard-separators@1`, `object-replacements@1`, `soft-hyphens@1`, `source-controls@1`, `tag-payloads@1`, `unassigned@1`, `word-joiners@1`

Spelled out, `prose@1` with `any` is 404 bytes, `label@1` with `any` is 690, and `source@1` with `any` is 325.

## Short forms

A short form leaves out `tp1:`, the edition and the checksum, and can start from a preset. People type it, so it takes packs and settings in any order and a preset without a repertoire; its expansion is the one canonical pinned string.

```abnf
short          = preset [":" short-settings]
               / [preset ":"] repertoire [":" short-settings]
preset         = definition
short-settings = short-setting *("," short-setting)
short-setting  = rule "=" (action / %s"permit") / unit "=" bounds / %s"bom=" (%s"strip" / %s"text")
```

For example, `prose@1:any:mixed-script-words@1=reject`, or `prose@1:mixed-script-words@1=reject`, is `prose@1` with an unrestricted repertoire that also refuses words mixing writing systems; `prose@1` alone is `prose@1:any`; `label@1:latin-text@1+greek-text@1` is the same policy as `label@1:greek-text@1+latin-text@1`; and `any:invisibles@1=reject` refuses only invisible formatting characters. The rule map and the BOM handling start from the preset's, or with every rule permitting and a leading U+FEFF as text without one. Each rule setting sets that rule's action, and `permit` removes it; `bom=text` undoes the stripping `source@1` sets, so `source@1:any:bom=text` checks a file's bytes literally, a signature included.

A short form names no edition. The entry point that accepts it expands it under an edition it chooses and writes the pinned string: `text-inspect --policy-string` and debugger links use the newest edition the build installs, and the Rust `Policy::parse_or_expand(input, edition)` takes the edition from its caller. The same short form can therefore mean a different policy after an upgrade that installs a newer edition; a stored `tp1:` string never does.

Read a short form in this order:

1. If the input starts with a version marker (`tp`, a `positive`, then `:`), read it only as a pinned string.
2. Check the alphabet as for a pinned string.
3. With two or more sections whose last is 16 lowercase hex digits, report `UnexpectedChecksum` over the last section.
4. One section is a preset when it is a preset ID the catalogue defines, with the unrestricted repertoire, and a repertoire otherwise. Two sections are settings after a preset ID the catalogue defines, with the unrestricted repertoire, or after a repertoire, when the second contains `=`, and a preset and a repertoire otherwise. Three sections are a preset, a repertoire and settings. Anything else gives `InvalidSyntax` over the whole input.
5. A preset that is not a `definition` gives `InvalidSyntax` over it, and an unknown one `UnknownId`. A preset whose rules need a feature the build leaves out gives `FeatureDisabled` over the preset.
6. Read the repertoire as for a pinned string, except that packs and scalar spans can come in any order: duplicate packs give `Duplicate` over the duplicate, and scalar spans are sorted and coalesced (adjacent or overlapping ranges merge; singleton ranges shorten to `uXXXX`) before checking the 64-span cap and Gate 4 eligibility.
7. Read the settings as for a pinned string, with these differences. Settings can come in any order: a setting whose key equals any earlier setting's key gives `Duplicate` over it, so contradictory settings for one rule are refused, and none gives `Noncanonical`. The value can also be `permit`, and `bom` can also be `text`. After the rule ID resolves, a setting that gives the rule the action it already has gives `RedundantSetting` over the setting, before the `NoRepair` check; so does a `bom` setting that gives the handling the start already has. A `permit` setting needs no feature, so it never gives `FeatureDisabled`.

There is no checksum and no spelling check: the expansion is written canonically, packs and settings sorted.

- `prose@1:any:cr@1=repair`: `RedundantSetting` at `[12,23)` `cr@1=repair`. The preset already repairs `cr@1`.
- `any:emoji@1=permit`: `RedundantSetting` at `[4,18)` `emoji@1=permit`. `permit` for a rule the start does not set.
- `prose@1:any:invisibles@1=repair`: `NoRepair` at `[12,31)` `invisibles@1=repair`. A changed action for a rule without a repair.
- `any:emoji@1=reject:0123456789abcdef`: `UnexpectedChecksum` at `[19,35)` `0123456789abcdef`. A checksum belongs only to a pinned string.
- `prose@1:any:cr@1=reject:bom=strip`: `InvalidSyntax` at `[0,33)`, the whole input. Four sections.
- `prose@9:any`: `UnknownId` at `[0,7)` `prose@9`. An unknown preset.
- `any:emoji@1=reject,bidi-controls@1=reject,emoji@1=permit`: `Duplicate` at `[42,56)` `emoji@1=permit`. Two settings for one rule.
- `u18.0.0-e18.0-cldr49-r1:prose@1:any`: `InvalidSyntax` at `[0,23)` `u18.0.0-e18.0-cldr49-r1`. A short form names no edition.

### Where each form is accepted

- **`Policy::parse`, `tp_policy_parse`, the Python and JavaScript `Policy.parse`, policy files (`--policy`):** Pinned `tp1:` string: Yes. Short form: No (`InvalidSyntax` over the first section).
- **`Policy::parse_or_expand`, `text-inspect --policy-string`, debugger links:** Pinned `tp1:` string: Yes, read as above. Short form: Yes, expanded under the entry point's edition.

## Permanence

A `tp1` string means the same policy in every build that installs its edition and definitions, or the reader refuses it with one of the errors above. It never resolves to a different policy.

- The marker `tp1` fixes this grammar, `core@1` and strict decoding. A different representation requires a new marker.
- The edition ID selects one immutable manifest, and a reader never substitutes another edition. The edition digest excludes catalogue entries, so the definitions themselves carry the rest of the promise. [Edition manifest](edition-manifest-1.md)
- Each rule and pack ID stays bound to its contract, including what it matches, its repair and when it runs. A changed contract gets a new ID, such as `invisibles@2`. An ID is never reused, even after the definition is retired, and a build that has dropped a definition refuses strings that use it with `UnknownId`. [Support and retirement](edition-manifest-1.md#support-and-retirement)
- Only `tp1` strings are permanent. Short forms are convenient input that resolves against an edition the entry point chooses.

## Vectors

The `policy_strings` member of [vectors.json](vectors/vectors.json) holds the conformance vectors: four objects, each mapping a vector's name to its entry.

| Member | Each entry |
| --- | --- |
| `valid` | `string`, a pinned string, and its components, below |
| `invalid` | `string`, and `error`, the error kind a reader gives; an invalid body carries the correct checksum, so the body error must win |
| `short` | `short`, a short form, and `pinned`, the pinned string it expands to under `u18.0.0-e18.0-cldr49-r1` |
| `short_invalid` | `short`, and `error`, the error kind a short form reader gives |

A valid entry's components are five members:

| Member | Type | Meaning |
| --- | --- | --- |
| `edition` | String | The edition ID. |
| `repertoire` | `"any"`, or an array of pack ID and/or scalar-span strings | An unrestricted repertoire, or the packs in ascending byte order followed by the canonical scalar spans (`uXXXX` or `uXXXX..uYYYY`) in ascending code-point order. |
| `rules` | Object from rule ID to `"reject"` or `"repair"` | Each rule that does not permit. A rule left out permits. |
| `limits` | Object from unit (`"bytes"`, `"scalars"`, `"utf16"`, `"graphemes"`) to `{"min": N, "max": N}`, each `N` an integer or `null` | Each unit with a bound; `null` leaves that side unbounded. |
| `bom` | `"text"` or `"strip"` | Whether an initial signature is text or stripped. |

Components can also spell a default out, and each describes the same policy as leaving it out: a rule set to `"permit"`, a unit whose two bounds are both `null`, and `"bom": "text"`. The pinned string spells none of them. The vectors give no byte ranges; the examples above do. [Conformance vectors](README.md#conformance-vectors)
