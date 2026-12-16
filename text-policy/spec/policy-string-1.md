# Policy string 1

Use a `tp1:` string to name one exact schema-1 policy in a single shell word or URL fragment. It spells the canonical expanded policy document, pins its edition and ends in a checksum, so every build either resolves it to the same document and policy digest or refuses it. Short policies leave out `tp1:`, the edition and the checksum for typing convenience; readers accept them, and writers never emit them. [Policy document schema 1](policy-document-1.md)

```text
tp1:u18.0.0-e18.0-cldr49-r1:custom+prose@1:greek-limited@1+latin@1:emoji@1=reject,graphemes=..80,paste-debris@1=off:f6cfec04250d887e
```

This string selects the Unicode 18 edition and the `prose@1` rules with two changes: refuse emoji and leave paste debris unrepaired. Greek and Latin letters are allowed, and a value may have at most 80 grapheme clusters. Because the rules differ from `prose@1`, the document is unnamed (`"field":null`). The final 16 hex digits begin its policy digest.

## Grammar

The productions `edition-id`, `field-id`, `pack-id`, `rule-id`, `uint` and `hex-lower` are those of the [identifier grammars](policy-document-1.md#identifier-grammars). A policy string matches `policy-string` exactly, byte for byte, with case-sensitive literals. Nothing is trimmed, unescaped or percent-decoded before matching. [RFC 5234](https://www.rfc-editor.org/rfc/rfc5234.html) · [Case-sensitive ABNF strings](https://www.rfc-editor.org/rfc/rfc7405.html)

```abnf
policy-string = %s"tp1:" edition-id ":" short-policy ":" check
short-policy  = profile ":" repertoire [":" settings]

profile       = field-id / %s"custom" ["+" base]
base          = %s"prose@1" / %s"label@1"

repertoire    = %s"any" / pack-id *("+" pack-id)

settings      = setting *("," setting)
setting       = rule / limit / bom
rule          = rule-id "=" action
action        = %s"reject" / %s"repair" / %s"off"
limit         = unit "=" bounds
unit          = %s"bytes" / %s"scalars" / %s"utf16" / %s"graphemes"
bounds        = uint ".." [uint] / ".." uint
bom           = %s"bom=strip"

check         = 16hex-lower
```

Every string uses only lowercase ASCII letters, digits and `-` `.` `@` `+` `,` `=` `:`. Each of these is literal in a POSIX shell word and in a URL fragment without percent-encoding. Read a fragment as the raw bytes after `#`. Form decoding turns `+` into a space, which the reader then refuses. Sections are separated by `:`, packs by `+` and settings by `,`; none of these occurs inside an identifier, bound or checksum.

## Meaning

| Part | Policy document members |
| --- | --- |
| `tp1` | `"schema":1`, `"semantics":"core@1"` and `"ingress":{"mode":"strict"}`. |
| Edition | `edition`, and `edition_digest` from the installed edition with that exact ID. |
| Field ID | `field` set to the ID, with the field's rules and actions. Rule settings are not allowed. |
| `custom` | `"field":null`, starting from no rules. |
| `custom+prose@1`, `custom+label@1` | `"field":null`, starting from the base's rules and actions. |
| `any` | `"repertoire":{"mode":"unrestricted"}`. |
| Pack IDs | `"repertoire":{"mode":"packs","packs":[...]}`. |
| `RULE=reject`, `RULE=repair` | Adds the rule with that action, or changes the base's action. |
| `RULE=off` | Removes a base rule. |
| `UNIT=MIN..MAX` | `limits.UNIT.min` and `limits.UNIT.max`, inclusive. Leaving out a bound leaves that side unbounded. |
| `bom=strip` | `"bom":"strip-encoded-signature"`. Without it, `"bom":"text"`. |
| Check | The first 16 hex digits of the policy digest. |

The two compression bases are frozen as part of `tp1`. `custom+prose@1` starts from the 17 rules and actions of the [`prose@1` worked expansion](policy-document-1.md#prose1) and `custom+label@1` from the 20 of the [`label@1` worked expansion](policy-document-1.md#label1). Both decode to an unnamed policy, including when no settings follow. `tp1` never gains a base, because a new candidate could change the canonical string of a policy that already has one.

## Write the canonical string

Every valid schema-1 document has exactly one `tp1` string, whatever builder calls, JSON spelling or front end produced it.

1. Resolve the document and normalize it to its canonical expanded form. A nonempty reserved member (`patterns`, `additions`, `exclusions` or `exceptions`) gives `UnsupportedExtension`, even if a later reader understands it. Its spelling needs a new marker.
2. Write `tp1:` and the edition ID.
3. For a named field, write its ID. For an unnamed policy, consider three encodings: `custom`, `custom+prose@1` and `custom+label@1`. Each lists exactly the rule settings that turn its starting rules into the document's rules, with `off` for each removal and an explicit action for each addition or change. Choose the shortest complete string in bytes, and break ties by ascending ASCII order. Because `+` sorts before `:`, ties go first to `custom+label@1`, then to `custom+prose@1`, then to `custom`.
4. Write `any` for an unrestricted repertoire, or the pack IDs in ascending ASCII order joined by `+`.
5. Collect the rule settings, one limit setting for each unit with a bound, and `bom=strip` when ingress strips the encoded signature. Sort them by key, the part before `=`, in ascending ASCII order, and join them with `,`. Write bounds in decimal without leading zeros, and keep an explicit zero. Leave out the section and its `:` when there are no settings.
6. Write `:` and the first 16 lowercase hex digits of the policy digest of the canonical expanded document. The checksum covers the document, never the string. [Policy digest](policy-document-1.md#policy-digest)

## Read a string

A reader resolves the string, writes its canonical spelling and requires byte equality. Check in this order and report the first failure:

1. If the bytes before the first `:` are `tp` and a positive integer other than `1`, the string uses another version. Report `UnsupportedVersion` whatever follows, since a later grammar can use other bytes.
2. The string matches the grammar for a `tp1` string or a short policy, the edition is installed, and each field, pack and rule ID resolves in the catalogue. Packs and setting keys are strictly ascending, with no repeats. Each setting changes the policy, and the document it builds is valid.
3. Writing the resolved document gives the same bytes as the input, up to the checksum.
4. The checksum matches.

The reader never substitutes another edition and never fills in a missing one. Within one step, a string with several defects can give any applicable error. Each vector has one defect.

## Short policies

A short policy is the `short-policy` production alone, such as `custom+prose@1:latin@1:emoji@1=reject`. It means the same body resolved against the newest edition that the reading build supports, so the same short string can mean a different policy after an upgrade to a later edition. That is why nothing writes one, and why a stored or shared policy uses the full `tp1` string. A short policy cannot be mistaken for a `tp1` string, because a field ID always contains `@` and `custom` is not `tp1`.

The reader requires the canonical body spelling, with the same ordering and no redundant settings, and refuses a short policy that ends in a checksum with `UnexpectedChecksum`. A checksum only belongs to the pinned form. A tool that accepts a short policy reports the resolved `tp1` string, so its output records the exact policy it used.

## Checksum

The checksum catches accidental edits, truncation and a reader whose expansion differs from the writer's. Without it, dropping the last setting of a list can leave another valid policy. It costs 17 bytes. It is not authentication: anyone can compute it. Use the full 64-digit policy digest to identify a policy.

## Errors

| Error | Cause |
| --- | --- |
| `InvalidSyntax` | A byte outside the alphabet, a wrong number of sections, or a section that fails its production, including uppercase letters, leading zeros, empty sections, unknown setting keys, `bom=` values other than `strip` and compression bases other than the two above. |
| `UnsupportedVersion` | A version marker such as `tp2`. |
| `UnsupportedEdition` | A well-formed edition ID that the build does not include. |
| `UnknownId` | A well-formed field, pack or rule ID that the catalogue does not define. |
| `Duplicate` | A pack or setting key that appears twice. |
| `Noncanonical` | Packs or settings out of order, a profile longer than the canonical one, or any other difference from the canonical spelling. |
| `RedundantSetting` | A rule setting equal to the base's action, `off` for a rule that is not in the base, or `bom=text`. |
| `FieldRuleMismatch` | A rule setting after a field ID. Use `custom+` with the field as the base instead. |
| `NoRepair` | `repair` for a rule without a repair, such as `emoji@1`. |
| `ConflictingLimits` | A minimum greater than its maximum. |
| `IntegerOutOfRange` | A bound above 9,007,199,254,740,991. |
| `ChecksumMismatch` | A canonical body whose policy has a different checksum. |
| `UnexpectedChecksum` | A short policy that ends in a checksum. |
| `UnsupportedExtension` | When writing, a document with a nonempty reserved member. |

As with documents, a definition that needs a crate feature left out of the build gives `FeatureDisabled`.

## Permanence

A `tp1` string resolves to the same expanded document and policy digest in every build that supports its edition and definitions, or the reader refuses it with one of the errors above. It never resolves to a different policy.

- The marker `tp1` fixes this grammar, the two compression bases and their rule maps, the schema-1 stage mappings, `core@1` and strict ingress. A different representation, including one for nonempty reserved members, requires a new marker.
- The edition ID selects one immutable manifest, and a reader never substitutes another edition. The edition digest excludes catalogue entries, so the definitions themselves carry the rest of the promise.
- Each rule, pack and field ID stays bound to its contract, including its actions and priorities. A changed contract gets a new ID, such as `prose@2`. An ID is never reused, even after the definition is retired. A build that has dropped a definition refuses strings that use it. [Support policy](policy-document-1.md#resolution-and-errors)
- Only `tp1` strings are permanent. Short policies are convenient input that resolves against the reading build's newest edition.

## Vectors

The `policy_strings` member of the digest vectors holds the conformance vectors. Each `valid` entry gives a `tp1` string, its short policy, the canonical expanded document and its SHA-256 policy digest. Each `invalid` entry gives a string and its error, and each `unformattable` entry gives a document that has no string. They include the three worked expansions, unnamed policies identical to a field, competing and tied compression bases, empty rules, explicit zero, maximum integers, BOM stripping, checksum failures, unsupported editions and versions, noncanonical spellings, duplicates and reserved members. [vectors.json](vectors/vectors.json) · [Run the vector tools](README.md#run-the-vector-tools)
