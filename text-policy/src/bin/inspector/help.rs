//! The help pages: the reference page, and a short page per operation with examples. Rule,
//! preset and pack titles come from the policy catalogue, the source the docs and the debugger
//! show.

use std::io::{self, Write};

use text_policy::{Options, PackId, PresetId, RuleId, WITNESSES};

use super::{DEFAULT_FINDINGS, DEFAULT_INPUT_BYTES, OUTPUT_BYTES_PER_INPUT_BYTE, facts};

/// A help page: the reference, or one operation's page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Topic {
    Reference,
    Inspect,
    Measure,
    Anatomy,
    Policy,
    Explain,
    Compare,
    Target,
    Facts,
}

impl Topic {
    /// The pages `help TOPIC` names, in the order the reference lists them.
    const NAMED: [(&'static str, Self); 8] = [
        ("inspect", Self::Inspect),
        ("measure", Self::Measure),
        ("anatomy", Self::Anatomy),
        ("policy", Self::Policy),
        ("explain", Self::Explain),
        ("compare", Self::Compare),
        ("target", Self::Target),
        ("facts", Self::Facts),
    ];

    pub(super) fn named(name: &str) -> Option<Self> {
        Self::NAMED
            .iter()
            .find(|&&(id, _)| id == name)
            .map(|&(_, topic)| topic)
    }

    /// `inspect, measure, ...`: every page `help TOPIC` names.
    pub(super) fn names() -> String {
        Self::NAMED.map(|(id, _)| id).join(", ")
    }
}

pub(super) fn write(out: &mut impl Write, topic: Topic) -> io::Result<()> {
    match topic {
        Topic::Reference => reference(out),
        Topic::Inspect => out.write_all(INSPECT.as_bytes()),
        Topic::Measure => out.write_all(MEASURE.as_bytes()),
        Topic::Anatomy => out.write_all(ANATOMY.as_bytes()),
        Topic::Policy => out.write_all(POLICY.as_bytes()),
        Topic::Explain => out.write_all(EXPLAIN.as_bytes()),
        Topic::Compare => out.write_all(COMPARE.as_bytes()),
        Topic::Target => out.write_all(TARGET.as_bytes()),
        Topic::Facts => out.write_all(facts::HELP.as_bytes()),
    }
}

const INSPECT: &str = "\
Usage: text-inspect [inspect] [--detail] [--json] [--findings N] [--edition ID] [FILE|-]

Say what in the file deserves attention, with no policy: review@1 classifies direction
controls and other control characters, hidden content (tag characters, unexplained variation
selectors, joiners, zero-width spaces), deceptive spelling (mixed-script words, styled
lookalikes, blank substitutes, direction marks between letters) and other unusual text as
warnings, and describes typography and layout without warning. It prints one line per kind of
warning with its count and its first location (line:column), then the described kinds, and
\"K of N warning locations shown\" when it showed fewer than it counted. Counts are exact.
--detail lists every location kept, up to --findings, with what else was found there, and the
source in printable ASCII. A leading U+FEFF is read as the file's signature.
Exit 0 means no warning (clear), 1 a warning (attention) or malformed UTF-8 (invalid), and 3
that the file was not read or the review could not finish. To decide whether a field accepts
the text, check it against a policy instead (text-inspect help policy).

Examples:
  text-inspect --detail copied.txt
  xclip -o | text-inspect --detail -
  text-inspect --json copied.txt
";

const MEASURE: &str = "\
Usage: text-inspect measure [--json] [--edition ID] [FILE|-]

Check that the input is UTF-8 and count its bytes, scalars, UTF-16 units and grapheme
clusters, the four units a length limit can use.

Examples:
  text-inspect measure name.txt
  printf 'e\\314\\201' | text-inspect measure --json -
";

const ANATOMY: &str = "\
Usage: text-inspect anatomy [--range START..END] [--encoding utf8|utf16le|utf16be]
                            [--detail] [--json] [--findings N] [--edition ID] [FILE|-]

List every scalar with its byte range, UTF-16 range, hex and Unicode properties, then every
grapheme cluster. Decoding stops at the first malformed byte or unpaired UTF-16 surrogate and
lists the scalars before it. --range lists only what overlaps a half-open byte range of the
file. Each scalar line shows:
  gc=   General_Category, such as Ll (lowercase letter) or Cf (format character)
  ccc=  Canonical_Combining_Class, 0 for a character that is not a combining mark
  sc=   Script, such as Latn, or Zyyy (Common) and Zinh (Inherited)
  scx=  Script_Extensions, the scripts the character is used with
  G3:start  the first scalar of grapheme cluster 3; G3:cont a later scalar of that cluster
--detail adds the category and script names.

Examples:
  text-inspect anatomy name.txt
  text-inspect anatomy --range 4..12 name.txt
  text-inspect anatomy --encoding utf16le export.txt
";

const POLICY: &str = "\
Usage: text-inspect POLICY [--write] [--require-unchanged] [--detail] [--json] [--findings N]
       [FILE|-]
POLICY is one of:
  --policy FILE                 the pinned tp1: string in FILE
  --policy-string STRING        a pinned tp1: string, or a short form such as prose@1:any
  --field ID (--allow PACK... | --unrestricted) [--reject ID]... [--repair ID]...
             [--limit UNIT=BOUND]... [--edition ID]
                                a preset changed rule by rule
  [--reject ID]... [--repair ID]... [--allow PACK]... [--limit UNIT=BOUND]... [--edition ID]
                                the named rules alone

Presets: prose@1 for multiline text, label@1 for single-line names and labels, and source@1
for source code: source@1 checks the literal bytes and cannot tell an identifier from a string
or a comment; it refuses direction controls, hidden characters, tag text and terminal controls
and changes nothing.

Check the input as a field with this policy would. The headline names the policy by what it
checks (a preset, \"prose@1, modified (...)\", \"Selected checks (...)\", \"Writing systems
only (...)\", \"Length only (...)\" or \"No field restrictions\") and says \"requirements met\", \"accepted with N repairs (the
output differs)\" or \"refused\", naming the first violation. --require-unchanged refuses a text
the policy would repair (outcome changed, exit 1), for CI checks that must not rewrite. --write
puts the accepted bytes alone on standard output, and its status on standard error, instead of
a report.
--limit takes UNIT=MAX, UNIT=MIN..MAX, UNIT=MIN.. or UNIT=..MAX, with UNIT one of bytes,
scalars, utf16 or graphemes; limits count the accepted output. --print-policy-string with a
POLICY prints its pinned tp1: string instead of checking input.

Examples:
  text-inspect --field prose@1 --unrestricted notes.txt
  text-inspect --policy-string label@1:latin@1:graphemes=1..64 name.txt
  text-inspect --field prose@1 --unrestricted --write draft.txt > clean.txt
  text-inspect --print-policy-string --field label@1 --allow latin@1 > name.policy
text-inspect --help lists the rule, preset and pack IDs.
";

const EXPLAIN: &str = "\
Usage: text-inspect explain POLICY [--range START..END] [--encoding utf8|utf16le|utf16be]
                            [--detail] [--json] [--findings N] [FILE|-]

Check the input against POLICY (text-inspect help policy) and show the original bytes in hex
behind each violation and repair, and each repair's range in the original input (orig), in the
text its pass read (pass) and in the accepted output. --range marks and filters them by a
half-open byte range of the file. With --encoding utf16le or utf16be, orig ranges count bytes
of the file, and counts and the other ranges count UTF-8 bytes of the decoded text.

Examples:
  text-inspect explain --field prose@1 --unrestricted draft.txt
  text-inspect explain --policy name.policy --range 0..16 name.txt
  text-inspect explain --encoding utf16le --field label@1 --unrestricted export.txt
";

const COMPARE: &str = "\
Usage: text-inspect compare [--detail] [--json] [--input-bytes N] BEFORE AFTER

Compare two inputs byte for byte, malformed UTF-8 included: identical bytes (exit 0), or the
first differing byte (exit 1), saying which input ended there when one is a prefix of the
other. --input-bytes caps each input on its own. At most one of BEFORE and AFTER can be -
(standard input). --detail shows both inputs escaped.

Examples:
  text-inspect compare original.txt pasted.txt
  xclip -o | text-inspect compare - saved.txt
";

const TARGET: &str = "\
Usage: text-inspect target terminal-output [--detail] [--json] [--edition ID] FILE|-
       text-inspect target terminal-paste [--detail] [--json] [--edition ID] FILE|-

terminal-output: what in the text can act on a terminal when a program prints it, as a log
is: escape sequences (colour and cursor control, window titles, OSC 8 links, OSC 52 clipboard
access, unfinished sequences), a CR without LF that overwrites the line, backspace and other
control characters. LF, CRLF and TAB are ordinary.
terminal-paste: what in the text can act as input when pasted at a prompt: every line break,
a final one included, runs a command; Ctrl+C, Ctrl+\\ and Ctrl+Z stop the reader; Ctrl+D ends
its input; erase keys, TAB completion, escape sequences and a bracketed-paste end marker
change what runs.
The headline names the most serious finding. Each finding says what can happen in plain words;
--detail lists them all with the terminal terms. Exit 1 when anything was found.
To refuse literal direction controls in source code, check it against a policy: the source@1
preset (--field source@1), or --reject bidi-controls@1 for direction controls alone.

Examples:
  text-inspect target terminal-output app.log
  xclip -o | text-inspect target terminal-paste --detail -
";

const OVERVIEW: &str = "\
text-inspect: inspect text, check it against a text policy, or compare two texts.

Usage:
  text-inspect [inspect] [FILE|-]            what in the text deserves attention (review@1)
  text-inspect measure [FILE|-]              check UTF-8 and count the text
  text-inspect anatomy [FILE|-]              every scalar with its bytes and properties
  text-inspect POLICY [--write] [FILE|-]     check the text against a policy
  text-inspect explain POLICY [FILE|-]       the check, with the bytes behind each finding
  text-inspect --print-policy-string POLICY  print the policy's pinned tp1: string
  text-inspect compare BEFORE AFTER          byte equality or the first differing byte
  text-inspect target terminal-output FILE|- what the text can do printed to a terminal
  text-inspect target terminal-paste FILE|-  what the text can do pasted at a prompt
  text-inspect facts --help                  experimental: count what texts contain, in JSON
  text-inspect help [OPERATION]              this page, or one operation's page with examples
POLICY is --policy FILE, --policy-string STRING, or rules built from --field, --allow,
--unrestricted, --reject, --repair and --limit (text-inspect help policy).

Input is FILE, or standard input for - or no FILE; put -- before a FILE that starts with -.
Options take a value as --option VALUE or --option=VALUE. -h is --help, -V is --version.
--detail lists more and shows the input escaped; --json writes one JSON report (schema 8).
--range START..END limits anatomy, and marks and filters explain, to a half-open byte range of
the file. --encoding utf8|utf16le|utf16be decodes the input for anatomy or explain.
";

const POLICY_REFERENCE: &str = "\
--policy FILE reads a pinned tp1: string from FILE, on a line that ends in LF, CRLF or nothing;
           the file may add blank lines and lines that start with #.
--policy-string STRING takes a pinned tp1: string exactly, or a short form such as label@1:any
           or prose@1:any:line-end-whitespace@1=reject, which uses this build's newest edition
           and prints the tp1: string it expands to on stderr.
--edition ID selects the Unicode edition for a policy built from --field, --allow, --reject,
           --repair or --limit, and for inspect, measure, anatomy and target. It defaults to the
           newest edition this build installs. A pinned policy names its own edition.
--field ID starts from the rules of a preset and takes --allow PACK or --unrestricted;
           --reject and --repair then change single rules.
--allow PACK, repeated, selects a union of writing-system packs; with no --field, no --allow
           selects an unrestricted repertoire.
--limit UNIT=MAX, UNIT=MIN..MAX, UNIT=MIN.. or UNIT=..MAX bounds the accepted output in bytes,
           scalars, utf16 or graphemes. Repeat --limit for different units.
Repairs run in fixed core@1 order: cr@1, soft-hyphens@1, paste-debris@1, space-variants@1,
hyphen-variants@1, line-end-whitespace@1, outer-whitespace@1, non-nfc@1. Rejected rules guard the
candidate before NFC and every selected rule must pass on the output.
--write writes passing accepted output bytes to stdout and a status headline to stderr.
--require-unchanged refuses a text the policy accepts only with repairs.
A refusal names its first violation, the check that failed and the exact count per rule, limit
or repertoire; --detail lists the violations kept and the refused value at that check.
Outcomes (JSON \"outcome\" and exit status):
  clear          0  inspect found nothing that warns
  pass           0  accepted text, valid input, identical bytes or nothing to flag
  attention      1  inspect found a warning, or a terminal target found something
  refuse         1  the policy refuses the input, including malformed input at ingress
  changed        1  --require-unchanged and the policy would repair the input
  invalid        1  inspect, measure, anatomy or a terminal target read malformed input
  different      1  compare found a differing byte
  not-evaluated  3  an input is longer than --input-bytes
  stopped        3  the operation or its report needs more output or storage than its cap
Usage, I/O and internal errors exit 2. When the reader of standard output stops early, as
head does, a report ends quietly with its outcome's exit status, and --write exits 2 quietly,
since the accepted bytes were not all delivered.
";

/// The reference page: every operation and option, the caps this build computes, and the rule,
/// preset and pack IDs with their catalogue titles.
fn reference(out: &mut impl Write) -> io::Result<()> {
    let storage = Options::for_max_input(DEFAULT_INPUT_BYTES).storage_bytes();
    let output = DEFAULT_INPUT_BYTES * OUTPUT_BYTES_PER_INPUT_BYTE;
    write!(
        out,
        "{OVERVIEW}
Caps: --input-bytes {DEFAULT_INPUT_BYTES} (bytes of each input),
      --output-bytes {output} (text an operation produces, and the whole report; the default
               is {OUTPUT_BYTES_PER_INPUT_BYTE} per input byte, so it scales with --input-bytes),
      --storage-bytes {storage} (the engine's working storage in inspect, measure, a policy
               check and explain; the default scales with --input-bytes; anatomy, compare
               and the terminal targets use none and do not take it),
      --findings {DEFAULT_FINDINGS} (entries listed per report section; a refusal keeps at most its
               first {WITNESSES} violations).
An input longer than the input cap is not evaluated. An operation that needs more output or
storage than its cap stops with no result; JSON reports give the \"error\" and the \"limit\".
A check that copies nothing, such as a pass with no repairs, needs no working storage.
A report longer than the output cap leaves out optional detail (texts, the decoded policy,
edition versions), then list entries beyond a refusal's first violation, and says it was cut.
When what remains does not fit, the report is the error \"output_capacity\" instead; a JSON
report then holds that error alone, even past the cap, and a human headline goes to stderr.

{POLICY_REFERENCE}
"
    )?;
    let catalogue = Catalogue::new();
    writeln!(out, "Rules (* marks a rule that can repair)")?;
    let width = RuleId::ALL
        .iter()
        .map(|rule| rule.as_str().len())
        .max()
        .unwrap_or(0)
        + 2;
    for rule in RuleId::ALL {
        let id = rule.as_str();
        let mark = if rule.repair_impact().is_some() {
            "*"
        } else {
            " "
        };
        catalogue.entry(out, mark, id, width)?;
    }
    writeln!(out, "Presets, for --field")?;
    for preset in PresetId::ALL {
        catalogue.entry(out, " ", preset.as_str(), width)?;
    }
    writeln!(out, "Writing-system packs, for --allow")?;
    for pack in PackId::ALL {
        catalogue.entry(out, " ", pack.as_str(), width)?;
    }
    Ok(())
}

/// The titles of the policy catalogue, by rule, preset or pack ID.
struct Catalogue(Vec<(&'static str, &'static str)>);

impl Catalogue {
    /// Read `id` and `title` pairs from the catalogue's `[[rules]]`, `[[fields]]` and
    /// `[[packs]]` tables. Only those tables pair an ID with a title, one line each.
    fn new() -> Self {
        let mut titles = Vec::new();
        let mut id = None;
        for line in include_str!("../../../catalogue.toml").lines() {
            if line.starts_with('[') {
                id = None;
            } else if let Some(value) = quoted_value(line, "id") {
                id = Some(value);
            } else if let (Some(found), Some(title)) = (id, quoted_value(line, "title")) {
                titles.push((found, title));
            }
        }
        Self(titles)
    }

    fn entry(&self, out: &mut impl Write, mark: &str, id: &str, width: usize) -> io::Result<()> {
        match self.0.iter().find(|&&(found, _)| found == id) {
            Some((_, title)) => writeln!(out, "  {mark} {id:width$}{title}"),
            None => writeln!(out, "  {mark} {id}"),
        }
    }
}

/// The value of `key = "value"`, a TOML basic string without escapes.
fn quoted_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
    let value = value.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!value.contains(['"', '\\'])).then_some(value)
}
