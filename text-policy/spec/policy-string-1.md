# Policy string 1

A `tp1:` string is the one stored spelling of a text-policy policy: its edition, repertoire, rule actions, length limits and byte-order-mark handling, sealed with a 16-digit checksum. Store, send and compare only these strings. To read one, run the checks in [Read a pinned string](#read-a-pinned-string) in order and report the first failure's error kind and byte range; to write one, follow [Write the pinned string](#write-the-pinned-string). [Evaluation semantics](core-1.md) · [Edition manifest](edition-manifest-1.md)

```text
tp1:u18:latin-text:graphemes=..80,invisibles=reject,non-nfc=repair:27518a8f06035d3f
```

This policy uses the Unicode 18 edition, allows Latin letters, refuses invisible formatting characters, repairs text to NFC and limits a value to 80 grapheme clusters. Every other rule permits. The last 16 hex digits are the checksum of everything before the final `:`.

Two strings are the same policy exactly when they are equal byte for byte, and every policy has exactly one string. A short form such as `prose:any` is typed input for the inspector and debugger links; they expand it at once into a `tp1:` string, and nothing stores, sends or compares a short form.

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
definition  = name ["@" version-gt-1]
version-gt-1 = (%x32-39 *DIGIT) / (%s"1" 1*DIGIT)
name        = lower *(lower / DIGIT) *("-" 1*(lower / DIGIT))
              ; never "any", a settings key (bytes, scalars, utf16, graphemes, bom),
              ; a scalar span (u followed by hex digits), or tp followed by digits

edition     = %s"u" positive ["." positive] [%s"r" version-gt-1]
              ; omitted minor means .0 and omitted revision means r1 (.0 and r1 are noncanonical)

uint        = "0" / positive
positive    = %x31-39 *DIGIT
lower       = %x61-7A
check       = 16(DIGIT / %x61-66)
```

The alphabet is lowercase ASCII letters, digits and `-` `.` `@` `+` `,` `=` `:`. Each of these is literal in a POSIX shell word and in a URL fragment without percent-encoding. Read a fragment as the raw bytes after `#`; form decoding turns `+` into a space, which the reader refuses. Sections are separated by `:`, packs by `+` and settings by `,`, and none of these occurs inside an identifier, bound or checksum.

A policy file holds the pinned string, optionally followed by one LF (`0A`), and nothing else; `text-inspect --print-policy-string` writes exactly that. The inspector's policy-file reader also accepts CRLF, blank lines and `#` comment lines around the string, as a convenience outside this format. [Policy strings in the inspector](../docs/inspector.md#policy-strings)

## Meaning

- **`tp1`:** Evaluation under `core` with strict decoding.
- **Edition:** The installed edition with exactly this ID, which supplies the Unicode data. A reader never substitutes another edition. [Unavailable editions](edition-manifest-1.md#unavailable-editions)
- **`any`:** An unrestricted repertoire: `repertoire` does not apply.
- **Pack IDs and scalar spans:** `repertoire` refuses text outside the union of the selected packs and explicit scalar spans (a bare scalar list admits only the listed spans, with no shared symbols). Each span is `uXXXX` (four lowercase hex digits for BMP scalars, five or six without a leading zero for supplementary scalars) or an inclusive range `uXXXX..uYYYY` that never crosses surrogates (`U+D800..=U+DFFF`). Spans are sorted, disjoint, non-adjacent (coalesced), capped at 64, and every scalar must pass Gate 4 eligibility (assigned, not a noncharacter, not Private Use `Co`, not `Cc`, not `White_Space`, not non-PCM `Cf`, not a combining mark, and `NFC_QC=Yes`). Additions never override any rule.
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

For example, the body `tp1:u18:any` has a SHA-256 digest beginning `4e5e1ce7bcbba987783f`, so its pinned string is `tp1:u18:any:4e5e1ce7bcbba987`.

The checksum catches accidental edits, truncation and copying errors; without it, dropping the last setting of a list can leave another valid policy. It costs 17 bytes. It is not authentication, since anyone can compute it, and equal checksums do not make two policies equal: compare the complete strings.

## Read a pinned string

Run these checks in order and stop at the first failure. Each failure has a kind and a half-open byte range `[start,end)` in the input. The range of a part is its bytes; for an empty part it is the one separator byte before it, and for an empty first section it is the empty range `[0,0)`.

1. **Version.** Take the bytes before the first `:`, if the input has one. If they are `tp` followed by a `positive` other than `1`, report `UnsupportedVersion` over them, whatever follows, since another version can use other bytes.
2. **Alphabet.** At the first byte outside the alphabet, report `InvalidSyntax` over that byte, or over the whole character when the bytes there begin a valid UTF-8 character. A reader names a line feed, carriage return or space that copying added, and a byte-order mark, so that a string read from a file with its line ending says what to remove.
3. **Marker.** Split the input at every `:` into sections. If the first section is not `tp1`, report `InvalidSyntax` over it.
4. **Shape.** With anything other than four or five sections, report `InvalidSyntax` over the whole input. The second section is the edition, the last the checksum, the third the repertoire, and with five sections the fourth holds the settings. If the checksum section is not 16 lowercase hex digits, report `InvalidSyntax` over it.
5. **Checksum.** If the checksum of the body differs from the checksum section, report `ChecksumMismatch` over the checksum section. The checksum covers the body's bytes, so this needs no edition or ID: an edited or mistyped pin is invalid, and only an intact pin can be unavailable.
6. **Edition.** If the second section does not match `u<major>[.<minor>][r<rev>]` (positive major, unsigned minor, positive revision), report `InvalidSyntax` over it. If it spells out `.0` or `r1`, report `Noncanonical` over it. If no installed edition has this ID, report `FeatureDisabled` over it when the build knows the edition but leaves out its feature, and `UnsupportedEdition` otherwise.
7. **Repertoire.** If it is `any`, the repertoire is unrestricted. If it is a preset ID that the catalogue defines, such as `prose`, report `InvalidSyntax` over it. Otherwise split it at every `+` into packs (optional, first) followed by scalar spans (optional, after packs). Check each pack in turn, finishing one before starting the next:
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
   - A `definition`: a value other than `reject` or `repair` gives `InvalidSyntax` over the value; an explicit `@1` suffix gives `Noncanonical` over the key (with a hint naming the bare form); a second setting sharing the same rule family (the base name before any `@N`) as an earlier setting gives `Duplicate` over the setting, before catalogue lookup; a rule not in the catalogue gives `UnknownId` over the key; `repair` for a rule without a repair gives `NoRepair` over the setting; a rule left out of the build gives `FeatureDisabled` over the key.
   - Anything else gives `InvalidSyntax` over the key.
9. **Spelling.** Write the body from what was read, as in [Write the pinned string](#write-the-pinned-string). If it differs from the input before the last `:`, report `Noncanonical` over the section containing the first differing byte. Every string that passes steps 1–8 already spells its parts canonically, so this step catches only reader defects.

A correct checksum cannot make a preset, `permit` or a noncanonical spelling valid, because the checksum covers bytes, not meaning. A reader that runs out of memory reports `AllocationFailed`, which says nothing about the string.

### Negative examples

Unless the explanation says otherwise, each string carries the correct checksum of its malformed body, so the body error shows. Each range is given with the bytes it selects.

- `tp2:u18:any:e26cd17eafdf11f2`: `UnsupportedVersion` at `[0,3)` `tp2`. Another version marker is recognized first.
- `tp1:u18:any:bom=Strip:83b438b4e5b07b35`: `InvalidSyntax` at `[16,17)` `S`. The first byte outside the alphabet.
- `tp1:u18:any:0123456789ABCDEF`: `InvalidSyntax` at `[22,23)` `A`. An uppercase checksum: the alphabet check comes before the checksum's shape.
- `tp1:u018:any:fc12a6c1acee18a7`: `InvalidSyntax` at `[4,8)` `u018`. An edition ID with a leading zero.
- `tp1:u18.0:any:26ef70550e7f703a`: `Noncanonical` at `[4,9)` `u18.0`. An edition ID writing the omitted minor `.0`.
- `tp1:u18r1:any:63bec2ffd3def26d`: `Noncanonical` at `[4,9)` `u18r1`. An edition ID writing the omitted revision `r1`.
- `tp1:u19:any:72fdecacd3feadf3`: `UnsupportedEdition` at `[4,7)` `u19`. A well-formed edition that the build does not install.
- `tp1:u19`: `InvalidSyntax` at `[0,7)`, the whole input. No checksum: the number of sections is checked before the edition.
- `tp1:u18:any:cr=repair:bom=strip:15b7e72cf23a7a98`: `InvalidSyntax` at `[0,48)`, the whole input. Six sections.
- `tp1:u18:prose:b3c0346c73122ba3`: `InvalidSyntax` at `[8,13)` `prose`. A preset where the repertoire belongs.
- `tp1:u18:latin-text+greek-text:bd67f956f5cf6ace`: `Noncanonical` at `[19,29)` `greek-text`. Packs out of order.
- `tp1:u18:latin-text+latin-text:583cbed06362a36e`: `Duplicate` at `[19,29)` `latin-text`. A pack repeated next to itself.
- `tp1:u18:east-asian-text+latin-text+east-asian-text:6979ec3879be0151`: `Noncanonical` at `[35,50)` `east-asian-text`. A repeat that is not adjacent is out of order first.
- `tp1:u18:zzz+latin-text:9d9ac4404190a12f`: `UnknownId` at `[8,11)` `zzz`. The first pack fails before the second is compared.
- `tp1:u18:any:emoji=permit:b60b531a28a1fa76`: `InvalidSyntax` at `[18,24)` `permit`. `permit` belongs only to short forms.
- `tp1:u18:any:zzz=permit:8499d8d383b6f377`: `InvalidSyntax` at `[16,22)` `permit`. The value is checked before the rule ID.
- `tp1:u18:any:emoji@1=reject:7e2fab1582849127`: `Noncanonical` at `[12,19)` `emoji@1`. Version 1 omits `@1`; use bare `emoji`.
- `tp1:u18:any:emoji@2=reject:3ea0ebc36dbfab7b`: `UnknownId` at `[12,19)` `emoji@2`. A well-formed rule ID that the catalogue does not define, in an intact pin: unavailable.
- `tp1:u18:any:emoji@2=reject:d5304f77f9247a54`: `ChecksumMismatch` at `[27,43)` `d5304f77f9247a54`. The same ID typed into a pin of `emoji`: the checksum, checked first, shows the edit, so the pin is invalid.
- `tp1:u18:any:emoji=reject,emoji@2=reject:e31ab225a1eff049`: `Duplicate` at `[25,39)` `emoji@2=reject`. At most one version per rule family in a policy, checked before catalogue lookup.
- `tp1:u18:any:blank=reject,blank-substitutes=reject,blank@2=reject:4b9ebd4530b107a3`: `Duplicate` at `[50,64)` `blank@2=reject`. Non-adjacent versions of the same rule family collide because `-` sorts before `@`.
- `tp1:u18:any:emoji=repair:9b50ce4d9555f947`: `NoRepair` at `[12,24)` `emoji=repair`. A rule without a repair.
- `tp1:u18:any:non-nfc=repair,foo=bar:bb3f4a4d0370e0ba`: `Noncanonical` at `[27,34)` `foo=bar`. Order is checked before the key, so an unknown key out of order is out of order.
- `tp1:u18:any:cr=repair,zoo=bar:1520809a9aba16e4`: `InvalidSyntax` at `[26,29)` `bar`. The value is checked before an unknown key in order.
- `tp1:u18:any:bom=text:1734e0e565f4cce9`: `RedundantSetting` at `[12,20)` `bom=text`. The default, spelled out.
- `tp1:u18:any:bytes=..080:15bd692fa01324c8`: `InvalidSyntax` at `[20,23)` `080`. A leading zero.
- `tp1:u18:any:bytes=..9007199254740992:3ce060bd25e69c39`: `IntegerOutOfRange` at `[20,36)` `9007199254740992`. One above the largest bound.
- `tp1:u18:any:bytes=9007199254740992..1:6794d1605f2a3f34`: `IntegerOutOfRange` at `[18,34)` `9007199254740992`. Each number is read before the bounds are compared.
- `tp1:u18:any:bytes=5..4:e86000c79059717e`: `ConflictingLimits` at `[18,22)` `5..4`. A minimum above its maximum.
- `tp1:u18:any:bytes=..:a437b7effbd3da4c`: `InvalidSyntax` at `[18,20)` `..`. Neither bound.
- `tp1:u18:any:cr=repair,,non-nfc=repair:56a41d586c9bd53b`: `InvalidSyntax` at `[21,22)` `,`. An empty setting gives the separator before it.
- `tp1:u18:latin-text::fec9cb18343ed54a`: `InvalidSyntax` at `[18,19)` `:`. An empty settings section.
- `tp1:u18:any:emoji=repair:0000000000000000`: `ChecksumMismatch` at `[25,41)` `0000000000000000`. With a wrong checksum as well, the checksum fails first.
- `tp1:u18:any:4e5e1ce7bcbba980`: `ChecksumMismatch` at `[12,28)` `4e5e1ce7bcbba980`. Only the checksum is wrong.
- `tp1:u18:u2212+latin-text:25e10a9d974422e6`: `Noncanonical` at `[14,24)` `latin-text`. A pack after a scalar span.
- `tp1:u18:latin-text+U2212:37ed1ed8b9456a27`: `InvalidSyntax` at `[19,20)` `U`. An uppercase hex prefix.
- `tp1:u18:latin-text+u02212:3b6ba82e97c4a67e`: `InvalidSyntax` at `[19,25)` `u02212`. A leading zero on a BMP scalar.
- `tp1:u18:latin-text+ud800:de94bc3df5a4f673`: `InvalidSyntax` at `[19,24)` `ud800`. A surrogate code point.
- `tp1:u18:latin-text+u110000:7a45f2cdf245819f`: `InvalidSyntax` at `[19,26)` `u110000`. A code point above U+10FFFF.
- `tp1:u18:latin-text+u2212..u2212:d054e2d6ea72459c`: `Noncanonical` at `[19,31)` `u2212..u2212`. A singleton range.
- `tp1:u18:latin-text+u2213..u2212:2d0158691746debb`: `InvalidSyntax` at `[19,31)` `u2213..u2212`. A reversed range.
- `tp1:u18:latin-text+u2212+u2212:151589a03d5e5884`: `Duplicate` at `[25,30)` `u2212`. A duplicate scalar span.
- `tp1:u18:latin-text+u2212+u2213:67d4ff78b3542a40`: `Noncanonical` at `[25,30)` `u2213`. Adjacent spans that must coalesce.
- `tp1:u18:latin-text+u0009:099f7a284eb5c9c5`: `InvalidRepertoireScalar` at `[19,24)` `u0009`. A control character fails Gate 4 eligibility.
- `tp1:u18:latin-text+u212b:d63df5794f837ce0`: `InvalidRepertoireScalar` at `[19,24)` `u212b`. An `NFC_QC=No` scalar fails Gate 4 eligibility.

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
  - **Cause.** The build knows the edition, rule or pack but was compiled without its Cargo feature: `edition-u18`; `emoji-data`, which `emoji` and `invisibles`, and so all three presets, need; `ivd-data`, which `invisibles` needs with an unrestricted repertoire or explicit scalar additions; or one of `pack-arabic-script`, `pack-latin-text`, `pack-greek-text`, `pack-cyrillic-text` and `pack-east-asian-text`.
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
- **`NoRepair`**: `repair` for a rule without a repair, such as `emoji`.
- **`ConflictingLimits`**: A minimum greater than its maximum.
- **`IntegerOutOfRange`**: A bound above 9,007,199,254,740,991.
- **`ChecksumMismatch`**: A pinned body whose checksum differs.
- **`UnexpectedChecksum`**: A short form that ends in a checksum.
- **`InvalidRepertoireScalar`**: An explicit scalar span in a repertoire contains a scalar that fails Gate 4 eligibility (unassigned `Cn`, noncharacter, Private Use `Co`, `Cc`, `White_Space`, non-PCM `Cf`, combining mark `Mn`/`Mc`/`Me`, or `NFC_QC != Yes`). Invalid, not unavailable.
- **`FeatureDisabled`**: A known edition or definition that needs a Cargo feature the build leaves out.
- **`AllocationFailed`**: The reader ran out of memory. It is not a verdict on the string.

The C, Python and JavaScript bindings report each kind as a numbered code with the same byte range; an allocation failure comes back as the allocation-failure status instead. [C header](../../text-policy-ffi/include/text_policy.h)

## Presets

A policy holds no preset. `prose`, `label` and `source` are expansions that a builder, a short form or a selector uses to fill the rule map and the BOM handling, which later settings then change directly. `source` checks files, so it also sets `bom=strip`: a file's encoding signature is read as its encoding, not as text, and the other two presets leave a leading U+FEFF as text. A tool labels a policy with a preset's name when its rule map equals that expansion exactly, whatever its repertoire, limits, edition and BOM mode, and describes any other policy by what it checks. The field equivalences in `core` attach to these exact rule maps, however they were built. A preset's expansion never changes; a new recommendation gets a new preset ID. [Declared field equivalences](core-1.md#declared-field-equivalences)

- **`prose`**
  - **`repair`.** `cr`, `line-end-whitespace`, `non-nfc`, `paste-debris`
  - **`reject`.** `bidi-controls`, `controls-except-lf`, `detached-marks`, `excessive-marks`, `invisibles`, `nonstandard-separators`, `object-replacements`, `private-use`, `replacement-characters`, `tag-payloads`, `unassigned`
- **`label`**
  - **`repair`.** `cr`, `hyphen-variants`, `latin-ligatures`, `non-nfc`, `outer-whitespace`, `paste-debris`, `soft-hyphens`, `space-variants`, `word-joiners`
  - **`reject`.** `bidi-controls`, `blank`, `blank-substitutes`, `controls-except-lf`, `detached-marks`, `direction-marks`, `excessive-marks`, `invisibles`, `line-breaks`, `mixed-script-words`, `nonstandard-separators`, `object-replacements`, `private-use`, `repeated-spaces`, `replacement-characters`, `styled-alphanumerics`, `tag-payloads`, `unassigned`
- **`source`**
  - **`repair`.** none
  - **`reject`.** `bidi-controls`, `blank-substitutes`, `direction-marks`, `invisibles`, `nonstandard-separators`, `object-replacements`, `soft-hyphens`, `source-controls`, `tag-payloads`, `unassigned`, `word-joiners`

Spelled out, `prose` with `any` is 354 bytes, `label` with `any` is 616, and `source` with `any` is 283.

## Short forms

A short form leaves out `tp1:`, the edition and the checksum, and can start from a preset. People type it, so it takes packs and settings in any order and a preset without a repertoire; its expansion is the one canonical pinned string.

```abnf
short          = preset [":" short-settings]
               / [preset ":"] repertoire [":" short-settings]
preset         = definition
short-settings = short-setting *("," short-setting)
short-setting  = rule "=" (action / %s"permit") / unit "=" bounds / %s"bom=" (%s"strip" / %s"text")
```

For example, `prose:any:mixed-script-words=reject`, or `prose:mixed-script-words=reject`, is `prose` with an unrestricted repertoire that also refuses words mixing writing systems; `prose` alone is `prose:any`; `label:latin-text+greek-text` is the same policy as `label:greek-text+latin-text`; and `any:invisibles=reject` refuses only invisible formatting characters. The rule map and the BOM handling start from the preset's, or with every rule permitting and a leading U+FEFF as text without one. Each rule setting sets that rule's action, and `permit` removes it; `bom=text` undoes the stripping `source` sets, so `source:any:bom=text` checks a file's bytes literally, a signature included.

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

- `prose:any:cr=repair`: `RedundantSetting` at `[10,19)` `cr=repair`. The preset already repairs `cr`.
- `any:emoji=permit`: `RedundantSetting` at `[4,16)` `emoji=permit`. `permit` for a rule the start does not set.
- `prose:any:invisibles=repair`: `NoRepair` at `[10,27)` `invisibles=repair`. A changed action for a rule without a repair.
- `any:emoji=reject:0123456789abcdef`: `UnexpectedChecksum` at `[17,33)` `0123456789abcdef`. A checksum belongs only to a pinned string.
- `prose:any:cr=reject:bom=strip`: `InvalidSyntax` at `[0,29)`, the whole input. Four sections.
- `prose@1:any`: `Noncanonical` at `[0,7)` `prose@1`. Version 1 omits `@1`; refused with a hint naming `prose`.
- `prose@9:any`: `UnknownId` at `[0,7)` `prose@9`. An unknown preset.
- `any:emoji=reject,bidi-controls=reject,emoji=permit`: `Duplicate` at `[38,50)` `emoji=permit`. Two settings for one rule.
- `any:emoji=reject,emoji@2=reject`: `Duplicate` at `[17,31)` `emoji@2=reject`. Two versions of one rule family.
- `u18:prose:any`: `InvalidSyntax` at `[0,3)` `u18`. A short form names no edition.

### Where each form is accepted

- **`Policy::parse`, `tp_policy_parse`, the Python and JavaScript `Policy.parse`, policy files (`--policy`):** Pinned `tp1:` string: Yes. Short form: No (`InvalidSyntax` over the first section).
- **`Policy::parse_or_expand`, `text-inspect --policy-string`, debugger links:** Pinned `tp1:` string: Yes, read as above. Short form: Yes, expanded under the entry point's edition.

## Permanence

A `tp1` string means the same policy in every build that installs its edition and definitions, or the reader refuses it with one of the errors above. It never resolves to a different policy.

- The marker `tp1` fixes this grammar, `core` and strict decoding. A different representation requires a new marker.
- The edition ID selects one immutable manifest, and a reader never substitutes another edition. The edition digest excludes catalogue entries, so the definitions themselves carry the rest of the promise. [Edition manifest](edition-manifest-1.md)
- Each rule and pack ID stays bound to its contract, including what it matches, its repair and when it runs. A changed contract gets a new ID, such as `invisibles@2`. An ID is never reused, even after the definition is retired, and a build that has dropped a definition refuses strings that use it with `UnknownId`. [Support and retirement](edition-manifest-1.md#support-and-retirement)
- Only `tp1` strings are permanent. Short forms are convenient input that resolves against an edition the entry point chooses.

## Vectors

The `policy_strings` member of [vectors.json](vectors/vectors.json) holds the conformance vectors: four objects, each mapping a vector's name to its entry.

| Member | Each entry |
| --- | --- |
| `valid` | `string`, a pinned string, and its components, below |
| `invalid` | `string`, and `error`, the error kind a reader gives; an invalid body carries the correct checksum, so the body error must win |
| `short` | `short`, a short form, and `pinned`, the pinned string it expands to under `u18` |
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
