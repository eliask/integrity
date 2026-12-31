# Policy string 1

A `tp1:` string is the one stored spelling of a text-policy policy: its exact edition, repertoire, exact rule actions, length limits and byte-order-mark handling, sealed with a 16-digit checksum. Store, send and compare only these strings. To read one, run the checks in [Read a pinned string](#read-a-pinned-string) in order and report the first failure's error kind and byte range; to write one, follow [Write the pinned string](#write-the-pinned-string). [Evaluation semantics](core-1.md) · [Edition manifest](edition-manifest-1.md)

```text
tp1:u18.0r1:latin-text@1:graphemes=..80,invisibles@1=reject,non-nfc@1=repair:43ac35d3f76200e4
```

This policy uses the Unicode 18 revision 1 edition (`u18.0r1`), allows Latin letters (`latin-text@1`), refuses invisible formatting characters (`invisibles@1`), repairs text to NFC (`non-nfc@1`) and limits a value to 80 grapheme clusters. Every other rule permits. The last 16 hex digits are the checksum of everything before the final `:`.

**Exact where stored, floating where typed.** Names are exact where they are stored, compared or machine-read (every rule and pack in a pin, JSON, JSONL, SARIF, digest or vector carries `@N`, and every edition is written in full as `u<major>.<minor>r<rev>`). Names float where people type or read them (short forms, CLI flags, presets, debugger inputs, `--edition` and human text output): a bare name always means the latest version this build has, never version 1 forever. Letting a bare name mean the oldest version repeats Finlex's mistake, where `foolaw` returns the original enactment while `foolaw@yyyymmdd` names a version, so readers silently get stale text.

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
definition  = name "@" positive
name        = lower *(lower / DIGIT) *("-" 1*(lower / DIGIT))
              ; never "any", a settings key (bytes, scalars, utf16, graphemes, bom),
              ; a scalar span (u followed by hex digits), or tp followed by digits

edition     = %s"u" positive "." uint %s"r" positive

uint        = "0" / positive
positive    = %x31-39 *DIGIT
lower       = %x61-7A
check       = 16(DIGIT / %x61-66)
```

Because `definition` requires `@positive` and `edition` requires `"u" positive "." uint "r" positive`, a bare rule or pack (`emoji`, `latin-text`) or a short edition (`u18`, `u18.0`, `u18r1`) inside a pinned string is `InvalidSyntax`, not `Noncanonical`: it is a floating selector outside the pin grammar, not a noncanonical spelling of version 1. That keeps the reader's error order clean with no special cases.

The alphabet is lowercase ASCII letters, digits and `-` `.` `@` `+` `,` `=` `:`. Each of these is literal in a POSIX shell word and in a URL fragment without percent-encoding. Read a fragment as the raw bytes after `#`; form decoding turns `+` into a space, which the reader refuses. Sections are separated by `:`, packs by `+` and settings by `,`, and none of these occurs inside an identifier, bound or checksum.

A policy file holds the pinned string, optionally followed by one LF (`0A`), and nothing else; `text-inspect --print-policy-string` writes exactly that. The inspector's policy-file reader also accepts CRLF, blank lines and `#` comment lines around the string, as a convenience outside this format. [Policy strings in the inspector](../docs/inspector.md#policy-strings)

## Meaning

- **`tp1`:** Evaluation under `core@1` with strict decoding.
- **Edition:** The installed edition with exactly this ID (`u<major>.<minor>r<rev>`), which supplies the Unicode data. A reader never substitutes another edition. [Unavailable editions](edition-manifest-1.md#unavailable-editions)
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

1. Write `tp1:` and the exact edition ID (`u<major>.<minor>r<rev>`).
2. Write `:` and `any` for an unrestricted repertoire, or the exact pack IDs (`name@N`) in ascending byte order followed by the canonical sorted and coalesced scalar spans (`uXXXX` or `uXXXX..uYYYY`, at most 64) in ascending code-point order, all joined by `+`.
3. Collect one `RULE=reject` or `RULE=repair` setting (with exact rule ID `name@N`) for each rule that does not permit, one `UNIT=MIN..MAX` setting for each unit with at least one bound, and `bom=strip` when the policy strips the signature. Sort the settings by key, the part before `=`, in ascending byte order, and join them with `,`. When there is at least one setting, write `:` and the list.
4. Write `:` and the checksum: the first 8 bytes of SHA-256 over the ASCII bytes written so far, as 16 lowercase hex digits.

Defaults are left out: a permitting rule, an absent bound and `bom=text` have no spelling, and a policy without settings has no settings section. Bounds are decimal without leading zeros. A bound that can never fail, such as `bytes=0..`, is kept: it is a different policy from one without the bound, though both admit the same texts.

For example, the body `tp1:u18.0r1:any` has a SHA-256 digest beginning `b921ef82f5c873592c0e`, so its pinned string is `tp1:u18.0r1:any:b921ef82f5c87359`.

The checksum catches accidental edits, truncation and copying errors; without it, dropping the last setting of a list can leave another valid policy. It costs 17 bytes. It is not authentication, since anyone can compute it, and equal checksums do not make two policies equal: compare the complete strings.

## Read a pinned string

Run these checks in order and stop at the first failure. Each failure has a kind and a half-open byte range `[start,end)` in the input. The range of a part is its bytes; for an empty part it is the one separator byte before it, and for an empty first section it is the empty range `[0,0)`.

1. **Version.** Take the bytes before the first `:`, if the input has one. If they are `tp` followed by a `positive` other than `1`, report `UnsupportedVersion` over them, whatever follows, since another version can use other bytes.
2. **Alphabet.** At the first byte outside the alphabet, report `InvalidSyntax` over that byte, or over the whole character when the bytes there begin a valid UTF-8 character. A reader names a line feed, carriage return or space that copying added, and a byte-order mark, so that a string read from a file with its line ending says what to remove.
3. **Marker.** Split the input at every `:` into sections. If the first section is not `tp1`, report `InvalidSyntax` over it.
4. **Shape.** With anything other than four or five sections, report `InvalidSyntax` over the whole input. The second section is the edition, the last the checksum, the third the repertoire, and with five sections the fourth holds the settings. If the checksum section is not 16 lowercase hex digits, report `InvalidSyntax` over it.
5. **Checksum.** If the checksum of the body differs from the checksum section, report `ChecksumMismatch` over the checksum section. The checksum covers the body's bytes, so this needs no edition or ID: an edited or mistyped pin is invalid, and only an intact pin can be unavailable.
6. **Edition.** If the second section does not match `u<major>.<minor>r<rev>` (positive major, unsigned minor, positive revision), report `InvalidSyntax` over it. If no installed edition has this exact ID, report `FeatureDisabled` over it when the build knows the edition but leaves out its feature, and `UnsupportedEdition` otherwise.
7. **Repertoire.** If it is `any`, the repertoire is unrestricted. If its family name (before `@`) is a preset that the catalogue defines, such as `prose@1`, report `InvalidSyntax` over it. Otherwise split it at every `+` into packs (optional, first) followed by scalar spans (optional, after packs). Check each pack in turn, finishing one before starting the next:
   1. not a pinned `definition` (`name@positive`): `InvalidSyntax` over the pack;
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
   - A pinned `definition` (`name@positive`): a value other than `reject` or `repair` gives `InvalidSyntax` over the value; a second setting sharing the same rule family (the base name before `@`) as an earlier setting gives `Duplicate` over the setting, before catalogue lookup; a rule not in the catalogue gives `UnknownId` over the key; `repair` for a rule without a repair gives `NoRepair` over the setting; a rule left out of the build gives `FeatureDisabled` over the key.
   - Anything else gives `InvalidSyntax` over the key.
9. **Spelling.** Write the body from what was read, as in [Write the pinned string](#write-the-pinned-string). If it differs from the input before the last `:`, report `Noncanonical` over the section containing the first differing byte. Every string that passes steps 1–8 already spells its parts canonically, so this step catches only reader defects.

A correct checksum cannot make a preset, `permit`, a bare rule/pack, a short edition or a noncanonical spelling valid, because the checksum covers bytes, not meaning. A reader that runs out of memory reports `AllocationFailed`, which says nothing about the string.

### Negative examples

Unless the explanation says otherwise, each string carries the correct checksum of its malformed body, so the body error shows. Each range is given with the bytes it selects.

- `tp2:u18.0r1:any:0c4cc8be6409aa69`: `UnsupportedVersion` at `[0,3)` `tp2`. Another version marker is recognized first.
- `tp1:u18.0r1:any:bom=Strip:b3c8e8c98b6fa58a`: `InvalidSyntax` at `[20,21)` `S`. The first byte outside the alphabet.
- `tp1:u18.0r1:any:0123456789ABCDEF`: `InvalidSyntax` at `[26,27)` `A`. An uppercase checksum: the alphabet check comes before the checksum's shape.
- `tp1:u018.0r1:any:a1ea82476100c311`: `InvalidSyntax` at `[4,12)` `u018.0r1`. An edition ID with a leading zero.
- `tp1:u18:any:4e5e1ce7bcbba987`: `InvalidSyntax` at `[4,7)` `u18`. A floating edition selector where the exact `u<major>.<minor>r<rev>` form belongs.
- `tp1:u18.0:any:26ef70550e7f703a`: `InvalidSyntax` at `[4,9)` `u18.0`. Missing revision in a pinned edition.
- `tp1:u18r1:any:63bec2ffd3def26d`: `InvalidSyntax` at `[4,9)` `u18r1`. Missing minor version in a pinned edition.
- `tp1:u19.0r1:any:82327488fa0410cb`: `UnsupportedEdition` at `[4,11)` `u19.0r1`. A well-formed exact edition that the build does not install.
- `tp1:u18.0r2:any:aef3c356f68fe79b`: `UnsupportedEdition` at `[4,11)` `u18.0r2`. A well-formed exact revision that the build does not install.
- `tp1:u19.0r1`: `InvalidSyntax` at `[0,11)`, the whole input. No checksum: the number of sections is checked before the edition.
- `tp1:u18.0r1:any:cr@1=repair:bom=strip:464e334ffbfda102`: `InvalidSyntax` at `[0,54)`, the whole input. Six sections.
- `tp1:u18.0r1:prose@1:d44ce25be353cb95`: `InvalidSyntax` at `[12,19)` `prose@1`. A preset where the repertoire belongs.
- `tp1:u18.0r1:latin-text@1+greek-text@1:a7010dbc4e751e24`: `Noncanonical` at `[25,37)` `greek-text@1`. Packs out of order.
- `tp1:u18.0r1:latin-text@1+latin-text@1:af15c1989528303e`: `Duplicate` at `[25,37)` `latin-text@1`. A pack repeated next to itself.
- `tp1:u18.0r1:east-asian-text@1+latin-text@1+east-asian-text@1:9e28ab16191b5a12`: `Noncanonical` at `[43,60)` `east-asian-text@1`. A repeat that is not adjacent is out of order first.
- `tp1:u18.0r1:zzz@1+latin-text@1:211c3be48b4ff0f2`: `UnknownId` at `[12,17)` `zzz@1`. The first pack fails before the second is compared.
- `tp1:u18.0r1:any:emoji@1=permit:261c3dcfa231b2e0`: `InvalidSyntax` at `[24,30)` `permit`. `permit` belongs only to short forms.
- `tp1:u18.0r1:any:zzz@1=permit:91ac405ab87659d3`: `InvalidSyntax` at `[22,28)` `permit`. The value is checked before the rule ID.
- `tp1:u18.0r1:latin-text:1cb690a80f7862af`: `InvalidSyntax` at `[12,22)` `latin-text`. A bare pack in a pin; exact version required.
- `tp1:u18.0r1:any:emoji=reject:1d3a92fc277f7c81`: `InvalidSyntax` at `[16,21)` `emoji`. A bare rule in a pin; exact version required.
- `tp1:u18.0r1:any:emoji@0=reject:bf8d1be4d48c97e5`: `InvalidSyntax` at `[16,23)` `emoji@0`. Zero is not a valid version number.
- `tp1:u18.0r1:any:emoji@2=reject:791427b827b55f66`: `UnknownId` at `[16,23)` `emoji@2`. A well-formed rule ID that the catalogue does not define, in an intact pin: unavailable.
- `tp1:u18.0r1:any:emoji@2=reject:75465627b127970f`: `ChecksumMismatch` at `[31,47)` `75465627b127970f`. The same ID typed into a pin of `emoji@1`: the checksum, checked first, shows the edit, so the pin is invalid.
- `tp1:u18.0r1:any:emoji@1=reject,emoji@2=reject:1e79f7430e96abfc`: `Duplicate` at `[31,45)` `emoji@2=reject`. At most one version per rule family in a policy, checked before catalogue lookup.
- `tp1:u18.0r1:any:blank-substitutes@1=reject,blank@1=reject,blank@2=reject:4009ef510dcfefd1`: `Duplicate` at `[58,72)` `blank@2=reject`. Two versions of `blank` collide in the sorted list.
- `tp1:u18.0r1:any:emoji@1=repair:d555690eeb9009ba`: `NoRepair` at `[16,30)` `emoji@1=repair`. A rule without a repair.
- `tp1:u18.0r1:any:non-nfc@1=repair,foo@1=bar:4c4ccebd47cd5ae3`: `Noncanonical` at `[33,42)` `foo@1=bar`. Order is checked before the key, so an unknown key out of order is out of order.
- `tp1:u18.0r1:any:cr@1=repair,zoo@1=bar:79d2921a9cdd127e`: `InvalidSyntax` at `[34,37)` `bar`. The value is checked before an unknown key in order.
- `tp1:u18.0r1:any:bom=text:232e125880a8fcc0`: `RedundantSetting` at `[16,24)` `bom=text`. The default, spelled out.
- `tp1:u18.0r1:any:bytes=..080:e4059cd4794bc504`: `InvalidSyntax` at `[24,27)` `080`. A leading zero.
- `tp1:u18.0r1:any:bytes=..9007199254740992:f9f934f720422fb7`: `IntegerOutOfRange` at `[24,40)` `9007199254740992`. One above the largest bound.
- `tp1:u18.0r1:any:bytes=9007199254740992..1:779c056346223424`: `IntegerOutOfRange` at `[22,38)` `9007199254740992`. Each number is read before the bounds are compared.
- `tp1:u18.0r1:any:bytes=5..4:5038bf2b47716424`: `ConflictingLimits` at `[22,26)` `5..4`. A minimum above its maximum.
- `tp1:u18.0r1:any:bytes=..:6fb0cbb4841935fa`: `InvalidSyntax` at `[22,24)` `..`. Neither bound.
- `tp1:u18.0r1:any:cr@1=repair,,non-nfc@1=repair:95803b9b64b98a06`: `InvalidSyntax` at `[27,28)` `,`. An empty setting gives the separator before it.
- `tp1:u18.0r1:latin-text@1::77b54c8198f609be`: `InvalidSyntax` at `[24,25)` `:`. An empty settings section.
- `tp1:u18.0r1:any:emoji@1=repair:0000000000000000`: `ChecksumMismatch` at `[31,47)` `0000000000000000`. With a wrong checksum as well, the checksum fails first.
- `tp1:u18.0r1:any:b921ef82f5c87350`: `ChecksumMismatch` at `[16,32)` `b921ef82f5c87350`. Only the checksum is wrong.
- `tp1:u18.0r1:u2212+latin-text@1:96eb30056349f51e`: `Noncanonical` at `[18,30)` `latin-text@1`. A pack after a scalar span.
- `tp1:u18.0r1:latin-text@1+U2212:c2451c3f768834d6`: `InvalidSyntax` at `[25,26)` `U`. An uppercase hex prefix.
- `tp1:u18.0r1:latin-text@1+u02212:b460115a761d25e4`: `InvalidSyntax` at `[25,31)` `u02212`. A leading zero on a BMP scalar.
- `tp1:u18.0r1:latin-text@1+ud800:671539ed3ffce25e`: `InvalidSyntax` at `[25,30)` `ud800`. A surrogate code point.
- `tp1:u18.0r1:latin-text@1+u110000:cb2c1dae833a098c`: `InvalidSyntax` at `[25,32)` `u110000`. A code point above U+10FFFF.
- `tp1:u18.0r1:latin-text@1+u2212..u2212:fa99121be21228e0`: `Noncanonical` at `[25,37)` `u2212..u2212`. A singleton range.
- `tp1:u18.0r1:latin-text@1+u2213..u2212:11cb5a03a02005f9`: `InvalidSyntax` at `[25,37)` `u2213..u2212`. A reversed range.
- `tp1:u18.0r1:latin-text@1+u2212+u2212:7d6bf7df143663e7`: `Duplicate` at `[31,36)` `u2212`. A duplicate scalar span.
- `tp1:u18.0r1:latin-text@1+u2212+u2213:596e755a16d306b6`: `Noncanonical` at `[31,36)` `u2213`. Adjacent spans that must coalesce.
- `tp1:u18.0r1:latin-text@1+u0009:acd217e85e1c8ab5`: `InvalidRepertoireScalar` at `[25,30)` `u0009`. A control character fails Gate 4 eligibility.
- `tp1:u18.0r1:latin-text@1+u212b:9a2ac74642a14eb2`: `InvalidRepertoireScalar` at `[25,30)` `u212b`. An `NFC_QC=No` scalar fails Gate 4 eligibility.

## Unavailable or invalid

A refused pinned string is one of two things, and its error kind alone says which. Four kinds mean that the string names something this build cannot evaluate, a later version of the format or an edition or definition the build lacks: the policy is unavailable here, not wrong. Every other kind means that the string is invalid: it is not a policy at all. No reader substitutes anything for either.

- **`UnsupportedVersion`** (Unavailable)
  - **Cause.** The string starts with another version's marker, such as `tp2:`. This build reads only `tp1:`, so it cannot judge the rest.
  - **What to do.** Keep the pin. Use a release that reads that version.
- **`UnsupportedEdition`** (Unavailable)
  - **Cause.** No installed edition has this exact ID, and the build does not know it.
  - **What to do.** Keep the pin. Use a build that installs the edition, or migrate the pin. [Migration](edition-manifest-1.md#migration)
- **`UnknownId`** (Unavailable)
  - **Cause.** The build's catalogue defines no rule, pack or preset with this exact ID, such as one from a later release or one retired.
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

- **`InvalidSyntax`**: The bytes do not match the grammar: a byte outside the alphabet, a wrong number of sections, a section that fails its production (including a bare rule/pack or short edition inside a pinned string), an unknown setting key, an action other than `reject` and `repair` (or `permit` in a short form), a `bom` value other than `strip`, a preset where a repertoire belongs, or a short form where a pinned string belongs.
- **`UnsupportedVersion`**: A version marker other than `tp1`, such as `tp2:`.
- **`UnsupportedEdition`**: A well-formed exact edition ID that the build neither installs nor knows.
- **`UnknownId`**: A well-formed preset, pack or rule ID that the catalogue does not define.
- **`Duplicate`**: A pack or setting key equal to the one just before it, or two settings sharing a rule family (or pack family in a short form).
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

A policy holds no preset. `prose`, `label` and `source` are expansions that a builder, a short form or a selector uses to fill the rule map and the BOM handling, which later settings then change directly. `source` checks files, so it also sets `bom=strip`: a file's encoding signature is read as its encoding, not as text, and the other two presets leave a leading U+FEFF as text. A tool labels a policy with a preset's bare family name when its rule map equals that expansion exactly, whatever its repertoire, limits, edition and BOM mode, and describes any other policy by what it checks. The field equivalences in `core@1` attach to these exact rule maps, however they were built. A preset's expansion never changes; a new recommendation gets a new preset ID. [Declared field equivalences](core-1.md#declared-field-equivalences)

- **`prose`**
  - **`repair`.** `cr`, `line-end-whitespace`, `non-nfc`, `paste-debris`
  - **`reject`.** `controls-except-tab-lf`, `detached-marks`, `direction-embeddings`, `direction-isolates`, `direction-overrides`, `excessive-marks`, `invisibles`, `nonstandard-separators`, `object-replacements`, `private-use`, `replacement-characters`, `tag-payloads`, `unassigned`
- **`label`**
  - **`repair`.** `apostrophe-variants`, `controls-except-lf`, `cr`, `hyphen-variants`, `ideographic-space`, `latin-ligatures`, `non-nfc`, `outer-whitespace`, `paste-debris`, `repeated-spaces`, `soft-hyphens`, `space-variants`, `word-joiners`
  - **`reject`.** `blank`, `blank-substitutes`, `detached-marks`, `direction-embeddings`, `direction-isolates`, `direction-marks`, `direction-overrides`, `excessive-marks`, `invisibles`, `line-breaks`, `mixed-script-words`, `nonstandard-separators`, `object-replacements`, `private-use`, `replacement-characters`, `styled-alphanumerics`, `tag-payloads`, `unassigned`
- **`source`**
  - **`repair`.** none
  - **`reject`.** `blank-substitutes`, `direction-embeddings`, `direction-isolates`, `direction-marks`, `direction-overrides`, `ideographic-space`, `invisibles`, `nonstandard-separators`, `object-replacements`, `soft-hyphens`, `source-controls`, `tag-payloads`, `unassigned`, `word-joiners`

Spelled out, `prose` with `any` is 483 bytes, `label` with `any` is 794, and `source` with `any` is 400.

## Short forms

A short form leaves out `tp1:`, the edition and the checksum, and can start from a preset. People type it, so it takes bare family names (resolving to the latest version this build has) or explicit `@N` selectors, packs and settings in any order, and a preset without a repertoire; its expansion is the one canonical pinned string with exact IDs.

```abnf
short          = preset [":" short-settings]
               / [preset ":"] repertoire [":" short-settings]
preset         = selector
selector       = name ["@" positive]
short-settings = short-setting *("," short-setting)
short-setting  = selector "=" (action / %s"permit") / unit "=" bounds / %s"bom=" (%s"strip" / %s"text")
```

For example, `prose:any:mixed-script-words=reject`, or `prose:mixed-script-words=reject`, is `prose` with an unrestricted repertoire that also refuses words mixing writing systems; `prose` alone is `prose:any`; `label:latin-text+greek-text` is the same policy as `label:greek-text+latin-text`; and `any:invisibles=reject` refuses only invisible formatting characters. Explicit `@1` selectors such as `prose@1`, `label:latin-text@1` and `prose:emoji@1=reject` are also accepted and select version 1 exactly. The rule map and the BOM handling start from the preset's, or with every rule permitting and a leading U+FEFF as text without one. Each rule setting sets that rule's action, and `permit` removes it; `bom=text` undoes the stripping `source` sets, so `source:any:bom=text` checks a file's bytes literally, a signature included.

A short form names no edition. The entry point that accepts it expands it under an edition it chooses and writes the pinned string: `text-inspect --policy-string` and debugger links use the newest edition the build installs (unless `--edition` is given), and the Rust `Policy::parse_or_expand(input, edition)` takes the edition from its caller. Both bare names and the edition can therefore resolve to a newer version after an upgrade; a stored `tp1:` string never does.

Read a short form in this order:

1. If the input starts with a version marker (`tp`, a `positive`, then `:`), read it only as a pinned string.
2. Check the alphabet as for a pinned string.
3. With two or more sections whose last is 16 lowercase hex digits, report `UnexpectedChecksum` over the last section.
4. One section is a preset when its family is a preset the catalogue defines, with the unrestricted repertoire, and a repertoire otherwise. Two sections are settings after a preset whose family the catalogue defines, with the unrestricted repertoire, or after a repertoire, when the second contains `=`, and a preset and a repertoire otherwise. Three sections are a preset, a repertoire and settings. Anything else gives `InvalidSyntax` over the whole input.
5. A preset that is not a `selector` gives `InvalidSyntax` over it, and an unknown one (such as `prose@9`) `UnknownId`. A preset whose rules need a feature the build leaves out gives `FeatureDisabled` over the preset.
6. Read the repertoire as for a pinned string, except that packs and scalar spans can come in any order, and packs are `selector`s (bare resolving to latest, `@N` exact): duplicate pack families give `Duplicate` over the duplicate, and scalar spans are sorted and coalesced (adjacent or overlapping ranges merge; singleton ranges shorten to `uXXXX`) before checking the 64-span cap and Gate 4 eligibility.
7. Read the settings as for a pinned string, with these differences. Settings can come in any order, and rule keys are `selector`s (bare resolving to latest, `@N` exact): a setting whose family equals any earlier setting's family gives `Duplicate` over it, so contradictory settings for one rule family are refused, and none gives `Noncanonical`. The value can also be `permit`, and `bom` can also be `text`. After the rule selector resolves, a setting that gives the rule the action it already has gives `RedundantSetting` over the setting, before the `NoRepair` check; so does a `bom` setting that gives the handling the start already has. A `permit` setting needs no feature, so it never gives `FeatureDisabled`.

There is no checksum and no spelling check: the expansion is written canonically with exact IDs, packs and settings sorted.

- `prose:any:cr=repair`: `RedundantSetting` at `[10,19)` `cr=repair`. The preset already repairs `cr`.
- `any:emoji=permit`: `RedundantSetting` at `[4,16)` `emoji=permit`. `permit` for a rule the start does not set.
- `prose:any:invisibles=repair`: `NoRepair` at `[10,27)` `invisibles=repair`. A changed action for a rule without a repair.
- `any:emoji=reject:0123456789abcdef`: `UnexpectedChecksum` at `[17,33)` `0123456789abcdef`. A checksum belongs only to a pinned string.
- `prose:any:cr=reject:bom=strip`: `InvalidSyntax` at `[0,29)`, the whole input. Four sections.
- `prose@9:any`: `UnknownId` at `[0,7)` `prose@9`. An unknown preset version.
- `any:emoji=reject,direction-overrides=reject,emoji=permit`: `Duplicate` at `[44,56)` `emoji=permit`. Two settings for one rule.
- `any:emoji=reject,emoji@1=reject`: `Duplicate` at `[17,31)` `emoji@1=reject`. Bare and explicit version of one rule family.
- `any:emoji=reject,emoji@2=reject`: `Duplicate` at `[17,31)` `emoji@2=reject`. Two versions of one rule family.
- `latin-text+latin-text@1`: `Duplicate` at `[11,23)` `latin-text@1`. Bare and explicit version of one pack family.
- `u18.0r1:prose:any`: `InvalidSyntax` at `[0,7)` `u18.0r1`. A short form names no edition.

### Where each form is accepted

- **`Policy::parse`, `tp_policy_parse`, the Python and JavaScript `Policy.parse`, policy files (`--policy`):** Pinned `tp1:` string: Yes. Short form: No (`InvalidSyntax` over the first section).
- **`Policy::parse_or_expand`, `text-inspect --policy-string`, debugger links:** Pinned `tp1:` string: Yes, read as above. Short form: Yes, expanded under the entry point's edition.

## Permanence

A `tp1` string means the same policy in every build that installs its edition and definitions, or the reader refuses it with one of the errors above. It never resolves to a different policy.

- The marker `tp1` fixes this grammar, `core@1` and strict decoding. A different representation requires a new marker.
- The exact edition ID selects one immutable manifest, and a reader never substitutes another edition. The edition digest excludes catalogue entries, so the definitions themselves carry the rest of the promise. [Edition manifest](edition-manifest-1.md)
- Each exact rule and pack ID stays bound to its contract, including what it matches, its repair and when it runs. A changed contract gets a new ID, such as `invisibles@2`. An ID is never reused, even after the definition is retired, and a build that has dropped a definition refuses strings that use it with `UnknownId`. [Support and retirement](edition-manifest-1.md#support-and-retirement)
- Only `tp1` strings are permanent. Short forms, bare CLI names and floating `--edition` selectors resolve against the build's latest installed versions.

## Vectors

The `policy_strings` member of [vectors.json](vectors/vectors.json) holds the conformance vectors: four objects, each mapping a vector's name to its entry.

| Member | Each entry |
| --- | --- |
| `valid` | `string`, a pinned string, and its components, below |
| `invalid` | `string`, and `error`, the error kind a reader gives; an invalid body carries the correct checksum, so the body error must win |
| `short` | `short`, a short form, and `pinned`, the pinned string it expands to under `u18.0r1` |
| `short_invalid` | `short`, and `error`, the error kind a short form reader gives |

A valid entry's components are five members:

| Member | Type | Meaning |
| --- | --- | --- |
| `edition` | String | The exact edition ID (`u<major>.<minor>r<rev>`). |
| `repertoire` | `"any"`, or an array of exact pack ID and/or scalar-span strings | An unrestricted repertoire, or the packs in ascending byte order followed by the canonical scalar spans (`uXXXX` or `uXXXX..uYYYY`) in ascending code-point order. |
| `rules` | Object from exact rule ID to `"reject"` or `"repair"` | Each rule that does not permit. A rule left out permits. |
| `limits` | Object from unit (`"bytes"`, `"scalars"`, `"utf16"`, `"graphemes"`) to `{"min": N, "max": N}`, each `N` an integer or `null` | Each unit with a bound; `null` leaves that side unbounded. |
| `bom` | `"text"` or `"strip"` | Whether an initial signature is text or stripped. |

Components can also spell a default out, and each describes the same policy as leaving it out: a rule set to `"permit"`, a unit whose two bounds are both `null`, and `"bom": "text"`. The pinned string spells none of them. The vectors give no byte ranges; the examples above do. [Conformance vectors](README.md#conformance-vectors)
