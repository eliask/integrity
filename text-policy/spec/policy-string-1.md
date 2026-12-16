# Policy string 1

A `tp1` string is a policy. Every policy has exactly one, two policies are the same exactly when their strings are equal byte for byte, and every build that installs the edition and definitions it names reads it as that policy or refuses it. It fits in one shell word or URL fragment. Short forms are typed input for the inspector and debugger links: a reader expands one at once to its pinned string, and nothing stores, sends or compares a short form. [Evaluation semantics](core-1.md) · [Edition manifest](edition-manifest-1.md)

```text
tp1:u18.0.0-e18.0-cldr49-r1:latin@1:graphemes=..80,invisibles@1=reject,non-nfc@1=repair:997a7ef2871bd158
```

This policy uses the Unicode 18 edition, allows Latin letters, refuses invisible formatting characters, repairs text to NFC and limits a value to 80 grapheme clusters. Every other rule permits. The last 16 hex digits are the checksum of everything before them.

## Grammar

A policy string matches `policy` exactly, byte for byte, with case-sensitive literals. Nothing is trimmed, unescaped or percent-decoded before matching. [RFC 5234](https://www.rfc-editor.org/rfc/rfc5234.html) · [Case-sensitive ABNF strings](https://www.rfc-editor.org/rfc/rfc7405.html)

```abnf
policy      = body ":" check
body        = %s"tp1:" edition ":" repertoire [":" settings]

repertoire  = %s"any" / pack *("+" pack)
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

Every string uses only lowercase ASCII letters, digits and `-` `.` `@` `+` `,` `=` `:`. Each of these is literal in a POSIX shell word and in a URL fragment without percent-encoding. Read a fragment as the raw bytes after `#`. Form decoding turns `+` into a space, which the reader then refuses. Sections are separated by `:`, packs by `+` and settings by `,`; none of these occurs inside an identifier, bound or checksum.

## Meaning

| Part | Meaning |
| --- | --- |
| `tp1` | `core@1` evaluation with strict decoding. |
| Edition | The installed edition with exactly that ID, which supplies the Unicode data. A reader never substitutes another edition. |
| `any` | An unrestricted repertoire: `repertoire@1` does not apply. |
| Pack IDs | `repertoire@1` refuses text outside the union of the packs. |
| `RULE=reject` | The rule refuses what it matches. |
| `RULE=repair` | The rule repairs what it matches. |
| A rule without a setting | Permits. Adding a rule to the catalogue never changes an existing policy. |
| `UNIT=MIN..MAX` | Inclusive length bounds in that unit. Leaving out a bound leaves that side unbounded. |
| `bom=strip` | Strip an exact initial signature of a declared raw-byte encoding. Without it, a leading U+FEFF is text. |
| Check | The first 16 lowercase hex digits of SHA-256 over the bytes of `body`. |

## Presets

A policy holds no preset. `prose@1` and `label@1` are expansions that a builder, a short form or a selector uses to fill the rule map, which later settings then change directly. A tool labels a policy with a preset's name when its rule map equals that expansion exactly, whatever its repertoire, limits, edition and BOM mode, and `Custom` otherwise. The field equivalences in `core@1` attach to these exact rule maps, however they were built. A preset's expansion never changes; a new recommendation gets a new preset ID. [Declared field equivalences](core-1.md#declared-field-equivalences)

| Preset | `repair` | `reject` |
| --- | --- | --- |
| `prose@1` | `cr@1`, `hyphen-variants@1`, `line-end-whitespace@1`, `non-nfc@1`, `paste-debris@1`, `space-variants@1` | `bidi-controls@1`, `controls-except-lf@1`, `detached-marks@1`, `excessive-marks@1`, `invisibles@1`, `nonstandard-separators@1`, `private-use@1`, `tag-payloads@1`, `unassigned@1` |
| `label@1` | `cr@1`, `hyphen-variants@1`, `non-nfc@1`, `outer-whitespace@1`, `paste-debris@1`, `space-variants@1` | `bidi-controls@1`, `blank@1`, `controls-except-lf@1`, `detached-marks@1`, `excessive-marks@1`, `invisibles@1`, `line-breaks@1`, `mixed-script-words@1`, `nonstandard-separators@1`, `private-use@1`, `repeated-spaces@1`, `styled-alphanumerics@1`, `tag-payloads@1`, `unassigned@1` |

Spelled out, `prose@1` with `any` is 392 bytes and `label@1` with `any` is 508.

## Write the pinned string

1. Write `tp1:` and the edition ID.
2. Write `:` and `any` for an unrestricted repertoire, or the pack IDs in ascending ASCII order joined by `+`.
3. Collect one setting for each rule that rejects or repairs, one limit setting for each unit with a bound, and `bom=strip` when the policy strips the signature. Sort them by key, the part before `=`, in ascending ASCII order, and join them with `,`. Write bounds in decimal without leading zeros, and keep an explicit zero. When there are settings, write `:` and the list.
4. Write `:` and the first 16 lowercase hex digits of SHA-256 over the bytes written so far.

## Read a pinned string

Check in this order and report the first failure:

1. If the bytes before the first `:` are `tp` and a positive integer other than `1`, the string uses another version. Report `UnsupportedVersion` whatever follows, since a later grammar can use other bytes.
2. The string matches the grammar, the edition is installed, and each pack and rule ID resolves in the catalogue. Packs and setting keys are strictly ascending, with no repeats. A rule set to `repair` has a repair, and no minimum exceeds its maximum.
3. Writing the policy read gives the same bytes as the input, up to the checksum.
4. The checksum matches.

The reader never fills in a missing edition and never reads a string it refuses as a short form. A correct checksum cannot make a preset, `permit`, an old profile section or a noncanonical spelling valid, because the checksum covers bytes, not meaning. Within one step, a string with several defects can give any applicable error. Each vector has one defect.

A policy file holds the pinned string, optionally followed by one LF, and nothing else. `text-inspect --print-policy-string` writes exactly that.

## Short forms

A short form leaves out `tp1:`, the edition and the checksum, and can start from a preset.

```abnf
short          = [preset ":"] repertoire [":" short-settings]
preset         = definition
short-settings = short-setting *("," short-setting)
short-setting  = rule "=" (action / %s"permit") / unit "=" bounds / %s"bom=strip"
```

For example, `prose@1:any:mixed-script-words@1=reject` is `prose@1` with an unrestricted repertoire that also refuses words mixing writing systems, and `any:invisibles@1=reject` refuses only invisible formatting characters. A section that contains `=` is settings, never a repertoire. The rule map starts from the preset's expansion, or empty without one. Each rule setting sets that rule's action, and `permit` removes it. The reader expands the result against the newest edition the build installs and writes its pinned string, so the same short form can mean a different policy after an upgrade to a later edition.

The short reader requires the same order and spelling as the pinned string and refuses settings that change nothing: an action the rule already has, including `permit` for a rule the start does not set, and `bom=text`. It also refuses `off`, `custom` and `custom+` bases, and a short form that ends in a checksum, which belongs only to the pinned string. Input whose first section is a version marker such as `tp1` is read only as a pinned string.

The inspector's `--policy-string` and debugger links accept short forms. `Policy::parse`, the C, Python and JavaScript bindings, and policy files accept only pinned strings.

## Checksum

The checksum catches accidental edits, truncation and copying errors. Without it, dropping the last setting of a list can leave another valid policy. It costs 17 bytes. It is not authentication, since anyone can compute it, and equal checksums do not make two policies equal: compare the complete strings.

## Errors

| Error | Cause |
| --- | --- |
| `InvalidSyntax` | A byte outside the alphabet, a wrong number of sections, or a section that fails its production. This includes uppercase letters, leading zeros, empty sections, unknown setting keys, actions other than `reject` and `repair` (or `permit` in a short form), `bom=` values other than `strip`, a preset or `custom` section in a pinned string, and a short form where a pinned string belongs. |
| `UnsupportedVersion` | A version marker such as `tp2`. |
| `UnsupportedEdition` | A well-formed edition ID that the build does not install. |
| `UnknownId` | A well-formed preset, pack or rule ID that the catalogue does not define. |
| `Duplicate` | A pack or setting key that appears twice. |
| `Noncanonical` | Packs or settings out of order, or any other difference from the pinned spelling. |
| `RedundantSetting` | `bom=text`, or in a short form an action the rule already has, including `permit` for a rule the start does not set. |
| `NoRepair` | `repair` for a rule without a repair, such as `emoji@1`. |
| `ConflictingLimits` | A minimum greater than its maximum. |
| `IntegerOutOfRange` | A bound above 9,007,199,254,740,991. |
| `ChecksumMismatch` | A pinned body whose checksum differs. |
| `UnexpectedChecksum` | A short form that ends in a checksum. |
| `FeatureDisabled` | A definition that needs a crate feature left out of the build. |

## Permanence

A `tp1` string means the same policy in every build that installs its edition and definitions, or the reader refuses it with one of the errors above. It never resolves to a different policy.

- The marker `tp1` fixes this grammar, `core@1` and strict decoding. A different representation requires a new marker.
- The edition ID selects one immutable manifest, and a reader never substitutes another edition. The edition digest excludes catalogue entries, so the definitions themselves carry the rest of the promise. [Edition manifest](edition-manifest-1.md)
- Each rule and pack ID stays bound to its contract, including what it matches, its repair and when it runs. A changed contract gets a new ID, such as `invisibles@2`. An ID is never reused, even after the definition is retired. A build that has dropped a definition refuses strings that use it.
- Only `tp1` strings are permanent. Short forms are convenient input that resolves against the reading build's newest edition.

## Vectors

The `policy_strings` member of the vectors holds the conformance vectors. Each `valid` entry gives a pinned string and its components: edition, repertoire, rule actions, limits and BOM mode. Each `invalid` entry gives a string and its error, including invalid bodies sealed with a correct checksum. Each `short` entry gives a short form and the pinned string it expands to under the newest edition, and each `short_invalid` entry gives a short form and its error. The Python generator writes the pinned strings from their components, and the Node checker reads and writes each one independently. [vectors.json](vectors/vectors.json) · [Run the vector tools](README.md#run-the-vector-tools)
