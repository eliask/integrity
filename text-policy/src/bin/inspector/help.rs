//! The help pages: the reference page, and a short page per operation with examples. Rule,
//! preset and pack titles come from the policy catalogue, the source the docs and the debugger
//! show.

use std::io::{self, Write};

use text_policy::{Options, PackId, PresetId, RuleId, WITNESSES};

use super::{
    DEFAULT_FINDINGS, DEFAULT_INPUT_BYTES, DEFAULT_STREAM_REPORT_BYTES,
    DEFAULT_STREAM_STORAGE_BYTES, REPORT_BYTES_PER_INPUT_BYTE, SCHEMA, facts, filter, strings,
};

/// A help page: the reference, or one operation's page.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Topic {
    Reference,
    Inspect,
    Measure,
    Anatomy,
    Policy,
    Clean,
    Explain,
    Compare,
    Target,
    Filter,
    Facts,
    Strings,
}

impl Topic {
    /// The pages `help TOPIC` names, in the order the reference lists them.
    const NAMED: [(&'static str, Self); 11] = [
        ("inspect", Self::Inspect),
        ("measure", Self::Measure),
        ("anatomy", Self::Anatomy),
        ("policy", Self::Policy),
        ("clean", Self::Clean),
        ("explain", Self::Explain),
        ("compare", Self::Compare),
        ("target", Self::Target),
        ("filter", Self::Filter),
        ("facts", Self::Facts),
        ("strings", Self::Strings),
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
    let (page, batch) = match topic {
        Topic::Reference => return reference(out),
        Topic::Inspect => (INSPECT, true),
        Topic::Measure => (MEASURE, true),
        Topic::Anatomy => (ANATOMY, false),
        Topic::Policy => (POLICY, true),
        Topic::Clean => (CLEAN, true),
        Topic::Explain => (EXPLAIN, false),
        Topic::Compare => (COMPARE, false),
        Topic::Target => (TARGET, true),
        Topic::Filter => (filter::HELP, false),
        Topic::Facts => (facts::HELP, false),
        Topic::Strings => (strings::HELP, false),
    };
    out.write_all(page.as_bytes())?;
    if batch {
        out.write_all(BATCH.as_bytes())?;
    }
    Ok(())
}

/// The options of every operation that takes several inputs.
const BATCH: &str = "\
Inputs and caps: --files-from PATH (one path per line, or NUL-ended with --null),
--stdin-filename NAME, --skip-binary, --jobs N, --quiet, --input-bytes N, --findings N and
--report-bytes N. text-inspect --help describes every option.
";

const INSPECT: &str = "\
Usage: text-inspect [inspect] [--detail] [--format FORMAT] [--final-newline[=MODE]] [FILE...]

Say what in each file deserves attention, with no policy: review classifies direction
controls and other control characters, hidden content (tag characters, unexplained variation
selectors, joiners, zero-width spaces), deceptive spelling (mixed-script words, styled
lookalikes, blank substitutes, direction marks between letters) and other unusual text
(including U+FFFD replacement characters) as warnings, and describes typography and layout
without warning. Each kind of warning gets one
line, PATH:LINE:COL: warning[KIND]: what is there (N locations), at its first location, in
the order of the text; then come the described kinds. Counts are exact. --detail lists every
location kept, in position order, up to --findings, with what else was found there, an
excerpt of its line and, for a warning, what to do, and how text after a direction override
displays. A leading U+FEFF is read as the file's signature; NUL bytes between ASCII letters
get a hint to read the file as UTF-16.
Exit 0 means no warning (clear), 1 a warning (attention) or malformed text (invalid), and 3
that the file was not read whole or the review could not finish. To decide whether a field
accepts the text, check it against a policy instead (text-inspect help policy).

Examples:
  text-inspect --detail copied.txt
  xclip -o | text-inspect --detail -
  text-inspect --format json copied.txt
";

const MEASURE: &str = "\
Usage: text-inspect measure [--format FORMAT] [--encoding ENC] [--edition ID] [FILE...]

Check that the input is valid text and count its bytes, scalars, UTF-16 units and grapheme
clusters, the four units a length limit can use.

Examples:
  text-inspect measure name.txt
  printf 'e\\314\\201' | text-inspect measure --format json -
";

const ANATOMY: &str = "\
Usage: text-inspect anatomy [--range START..END] [--encoding utf8|utf16le|utf16be]
                            [--detail] [--format json] [--findings N] [--edition ID] [FILE|-]

List every scalar with its byte range, UTF-16 range, hex and Unicode properties, then each
grapheme cluster of several scalars. Decoding stops at the first malformed byte or unpaired UTF-16 surrogate and
lists the scalars before it. --range lists only what overlaps a half-open byte range of the
file. Each scalar line shows:
  gc=   General_Category, such as Ll (lowercase letter) or Cf (format character)
  ccc=  Canonical_Combining_Class, 0 for a character that is not a combining mark
  sc=   Script, such as Latn, or Zyyy (Common) and Zinh (Inherited)
  scx=  Script_Extensions, the scripts the character is used with
  G3:start  the first scalar of grapheme cluster 3; G3:cont a later scalar of that cluster
--detail adds the category and script names and lists every grapheme cluster.

Examples:
  text-inspect anatomy name.txt
  text-inspect anatomy --range 4..12 name.txt
  text-inspect anatomy --encoding utf16le export.txt
";

const POLICY: &str = "\
Usage: text-inspect POLICY [MODIFIER...] [-o PATH [--overwrite] | --in-place | --write]
                    [--require-unchanged] [--final-newline[=MODE]] [--detail] [FILE...]
POLICY is one base, changed by any MODIFIER:
  --policy PRESET       prose (multiline text), label (names and labels) or source
                        (source code)
  --policy FILE         the pinned tp1: string in FILE (./prose for a file of that name)
  --policy-string STR   a pinned tp1: string, or a short form such as label:latin-text
  (no base)             only what the modifiers select
MODIFIER, applied after the base whatever the order, each subject once:
  --allow ITEM...  a writing-system pack or explicit scalar span uXXXX[..uYYYY] (repeatable)
  --refuse-hidden-deletions
                   turn repairs that delete invisible or format characters into refusals
                   before --reject/--repair/--permit
  --reject RULE, --repair RULE, --permit RULE    set one rule's action; --permit removes it
  --limit UNIT=BOUND    UNIT=MAX, MIN..MAX, MIN.. or ..MAX in bytes, scalars, utf16 or
                        graphemes; limits count the accepted output
  --bom text|strip             what a leading U+FEFF is
  --edition ID          the Unicode edition of a preset, short form or modifiers alone

Check each file as a field with this policy would. source checks the literal bytes and
cannot tell an identifier from a string or a comment. It refuses direction controls and
direction marks (at the edges too), invisible characters no writing system needs, soft
hyphens, tag text, U+2028 and U+2029, object placeholders, Braille blanks, unassigned code
points and control characters other than tab, LF and CRLF; it changes nothing. Each file
gets a headline that names the policy by what it checks (a preset, \"prose, modified
(...)\", \"Selected checks (...)\", \"Writing systems only (...)\", \"Length only (...)\" or
\"No field restrictions\") and says \"requirements met\", \"accepted with N repairs (the
output differs)\" or \"refused\" with the number of places and the matches per rule, and the
check that failed when it came before or after the rules, such as \"refused at ingress\" for
malformed text. A pass gives the output's length in each unit a --limit bounds, such as
\"12 of 64 graphemes\"; --detail gives all four counts and the Unicode edition. A repaired
text gets one line per change, in position order: PATH:LINE:COL: change[RULE]: removed U+200B
ZERO WIDTH SPACE. A refusal gets one line per place, in position order, PATH:LINE:COL:
error[RULE]: U+XXXX NAME, and where a cleaning would remove or replace what it names, a
runnable text-inspect clean line to preview it, tried first: it replaces a control inside a
line, which may have stood for a character, instead of deleting it, reads a leading U+FEFF as
the file's signature, and says what it cannot fix. --require-unchanged refuses a text the
policy would repair (outcome changed), for CI checks that must not rewrite. Writing the
accepted text: -o PATH writes a new file for one input (--overwrite replaces an existing one,
never the input); --in-place replaces each input file atomically and on its own, a read-only
one too, keeping its mode; --write puts the bytes of one input
alone on standard output, and the headline and change lines on standard error. Each writes
the input's encoding and the signature the policy read as encoding. Nothing is written for a
refusal. --line-endings crlf writes each line ending of the accepted text as CR LF;
lf, the default, writes it as accepted. Never redirect onto the input (text-inspect ... f > f): the shell
empties f before text-inspect reads it, and text-inspect refuses the run (exit 2).
--print-policy-string with a POLICY prints its pinned tp1: string instead of checking input.
--changed-lines DIFF takes the inputs from a unified diff (git diff -U0 --no-color
BASE...HEAD, or - for standard input), checks each changed file whole and lists and fails only
the places on lines the diff adds; places on other lines are counted in one line, with the
command that checks those files whole, and a file refused only there passes (outcome
pass-on-changed-lines, exit 0). Input that is not a diff (no diff --git or +++ header, or
colour escapes) is refused (exit 2), and so is a file whose added lines differ from the diff's,
as when another commit is checked out. A file the diff records as binary is probed as
--skip-binary probes and checked on every line when it is text, and so is a rename or copy out
of another path line's reach; a link and a submodule are named as not checked. Run it at the
top of the repository.

Examples:
  text-inspect --policy prose notes.txt
  text-inspect --policy label --allow latin-text --limit graphemes=1..64 name.txt
  text-inspect --policy prose -o clean.txt draft.txt
  git diff -U0 --no-color origin/main...HEAD > change.diff &&
    text-inspect --policy source --changed-lines change.diff
text-inspect --help lists the rule, preset and pack IDs.
";

const CLEAN: &str = "\
Usage: text-inspect clean POLICY [TRANSFORM...] [-o PATH [--overwrite] | --in-place | --write]
                          [--require-unchanged] [--detail] [--format FORMAT] [FILE...]
TRANSFORM, run in the order given, each once over the text the previous one left:
  --remove SELECTOR            delete what SELECTOR matches
  --replace SELECTOR=WITH      write WITH (LF, SPACE or U+XXXX scalars joined by +, as
                               U+005D+U+0020) in place of each match
  --collapse-spaces            turn each run of two or more spaces into one
  --fold-width                 fullwidth, halfwidth, vertical and small forms to their usual
                               forms, then NFC, as U+FF21 to A, U+FF5E FULLWIDTH TILDE to ~
                               and U+FE35 PRESENTATION FORM FOR VERTICAL LEFT PARENTHESIS to (;
                               U+3000 IDEOGRAPHIC SPACE stays
  --nfkc                       every compatibility mapping, then NFC: ligatures to letters,
                               but also superscripts to digits, NO-BREAK SPACE to a space,
                               U+2026 to ..., U+2011 to U+2010 and a Hangul compatibility jamo
                               such as U+314B to its conjoining form, which joins the letters
                               beside it into syllables
  --ascii-punctuation          curly quotes to ' and \", en dashes to -, em dashes to --, the
                               ellipsis to ...
SELECTOR is U+XXXX scalars joined by + (such as U+0003+U+000C), controls,
controls-except-line-endings, controls-except-tab-line-endings, direction-controls,
direction-marks (every one, edges included), invalid-tags (hidden tag text, each run whole) or
unexpected-invisibles (what invisibles refuses; joiners, emoji sequences and registered
variation sequences stay).

Transform each file as you choose, then check the whole result against POLICY (text-inspect
help policy): the policy alone decides whether it is accepted. Without -o, --in-place or
--write nothing is written: the report is a preview, one line per change in position order,
PATH:LINE:COL: change[WHO]: what changed, naming the transform as typed, such as
change[--remove U+0003], or the policy's repair that made it, such as change[cr]. With no TRANSFORM, the preview shows the policy's own repairs. A text the policy still
refuses gets its violations and nothing is written. --require-unchanged makes a preview that
would change the text fail (outcome changed, exit 1), for CI checks. Malformed input is
refused before any transform.

Examples:
  text-inspect clean --policy prose --remove U+0003 draft.txt
  text-inspect clean --policy prose draft.txt
  text-inspect clean --policy prose --replace U+2028=LF -o clean.txt draft.txt
  text-inspect clean --policy label --collapse-spaces --in-place names.txt
  text-inspect clean --policy prose --remove controls-except-tab-line-endings \\
    --remove unexpected-invisibles -o cleaned.txt pasted.txt
";

const EXPLAIN: &str = "\
Usage: text-inspect explain POLICY [--range START..END] [--encoding utf8|utf16le|utf16be]
                            [--detail] [--format json] [--findings N] [FILE|-]

Check the input against POLICY (text-inspect help policy) and show the original bytes in hex
behind each violation and repair, and each repair's range in the original input (orig), in the
text its pass read (pass) and in the accepted output. --range marks and filters them by a
half-open byte range of the file. With --encoding utf16le or utf16be, orig ranges count bytes
of the file, and counts and the other ranges count UTF-8 bytes of the decoded text.

Examples:
  text-inspect explain --policy prose draft.txt
  text-inspect explain --policy name.policy --range 0..16 name.txt
  text-inspect explain --encoding utf16le --policy label export.txt
";

const COMPARE: &str = "\
Usage: text-inspect compare [--detail] [--full-source] [--format json|github] [--input-bytes N]
                            BEFORE AFTER

Compare two inputs byte for byte, malformed UTF-8 included: identical bytes (exit 0), or the
first differing byte (exit 1), saying which input ended there when one is a prefix of the
other. Different inputs also get each place where they differ, as a removal, an addition or a
replacement with its line and column in both, aligned by Unicode scalars (by bytes when an
input is not UTF-8); past 512 edits they get one region from the first difference to the last.
--input-bytes caps each input on its own. At most one of BEFORE and AFTER can be -
(standard input). --detail shows both inputs escaped around the first difference, and
--full-source shows them whole.

Examples:
  text-inspect compare original.txt pasted.txt
  xclip -o | text-inspect compare --detail - saved.txt
";

const TARGET: &str = "\
Usage: text-inspect target terminal-output [--detail] [--format FORMAT] [--edition ID] FILE...
       text-inspect target terminal-paste [--detail] [--format FORMAT] [--edition ID] FILE...

terminal-output: what in the text can act on a terminal when a program prints it, as a log
is: escape sequences, each named by what it does (colour, conceal, csi for cursor moves and
erasing, mode, query, window, charset, title, notification, hyperlink, clipboard, osc,
control-string, escape, escape-unfinished), SO and SI (charset), a CR without LF that
overwrites the line (lone-cr), backspace, bell and other control characters, C1 controls,
direction controls and malformed UTF-8. LF, CRLF and TAB are ordinary.
terminal-paste: what in the text can act as input when pasted at a prompt: every line break,
a final one included, runs a command; Ctrl+C, Ctrl+\\ and Ctrl+Z stop the reader; Ctrl+D ends
its input; erase keys, TAB completion, escape sequences and a bracketed-paste end marker
(a terminal wraps a paste in start and end markers so the program can tell it from typing;
this one ends the paste early) change what runs.
The headline names the most serious finding, and the next line says what it can do in plain
words; --detail lists every finding with the terminal terms. Exit 1 when anything was found.
To make what a target finds inert as the text streams past, filter it (text-inspect help
filter). To refuse literal direction controls in source code, check it against a policy: the
source preset (--policy source), or for direction controls alone --reject direction-overrides
--reject direction-isolates --reject direction-embeddings.

Examples:
  text-inspect target terminal-output app.log
  xclip -o | text-inspect target terminal-paste --detail -
";

const OVERVIEW: &str = "\
text-inspect: inspect text, check it against a text policy, or compare two texts.

Usage:
  text-inspect [inspect] [FILE...]           what in the text deserves attention (review)
  text-inspect measure [FILE...]             check the text and count it
  text-inspect anatomy [FILE|-]              every scalar with its bytes and properties
  text-inspect POLICY [-o PATH | --in-place | --write] [FILE...]
                                             check the text against a policy, and write
                                             the accepted text
  text-inspect clean POLICY [TRANSFORM...] [FILE...]
                                             transform the text, then check it: a preview,
                                             or written with -o, --in-place or --write
  text-inspect explain POLICY [FILE|-]       the check, with the bytes behind each finding
  text-inspect --print-policy-string POLICY  print the policy's pinned tp1: string, as
                                             --print-policy-string --policy prose
  text-inspect compare BEFORE AFTER          byte equality, and each place the texts differ
  text-inspect target terminal-output FILE... what the text can do printed to a terminal
  text-inspect target terminal-paste FILE...  what the text can do pasted at a prompt
  text-inspect filter terminal-output [FILE...]
                                             copy the text, with what can act on a
                                             terminal made inert
  text-inspect filter terminal-paste [FILE...]
                                             the same, for text to paste at a prompt
  text-inspect facts --help                  experimental: count what texts contain, in JSON
  text-inspect strings [FILE...]             the runs of text in any file, shown safely
  text-inspect help [OPERATION]              this page, or one operation's page with examples
POLICY is --policy PRESET|FILE or --policy-string STRING, changed by --allow,
--refuse-hidden-deletions, --reject, --repair, --permit, --limit and --bom, or those modifiers
alone (text-inspect help policy).

Inputs: each FILE in order, then each path --files-from PATH lists, one per line (LF or CRLF;
blank lines are passed over), or ended by NUL with --null; - is standard input, also when
there is no FILE, read as bytes and checked as a file is, so a leading U+FEFF is its signature.
A list entry is a literal path, so an entry - is a file of that name.
--stdin-filename NAME names standard input in reports. --skip-binary leaves unchecked, and
names as not checked, each input with a NUL byte in its first 8,000 bytes (git's definition of
binary), read without reading the rest, unless it reads as UTF-16 (a byte-order mark, or NUL
bytes beside ASCII characters, with no NUL character), which is checked in that encoding, and
each that is not a regular file, such as a directory or a named pipe (outcome skipped, exit 0).
With a policy, each input's name, as given, is checked too, and a name the policy refuses
refuses the input, whose contents are reported as well. A file without a NUL byte there that is
not valid UTF-8 is checked as text and refused with its encoding hint. Put --
before a FILE that starts with -, but a FILE argument - is standard input even after --: name
a file called - as ./-. --changed-lines DIFF checks the files a diff changes and
reports only what is on the lines it adds (text-inspect help policy). --jobs N checks several
files in parallel (one reused read buffer per worker) and emits results strictly in input
order, byte for byte identical to --jobs 1. Each input is checked on its own, with its own caps; one that cannot be read is
reported and the others are still checked.
Options take a value as --option VALUE or --option=VALUE. -h is --help, -V --version, -q
--quiet and -o --output.
Terms: a scalar is one Unicode code point other than a surrogate; a grapheme (cluster) is
what a reader sees as one character, such as a letter with its accent or a flag. Typed names
such as prose and emoji resolve to the latest version in this build; exact references such as
emoji@1 or u18.0r1 select one version and are always written in pinned tp1: strings and JSON. A
warning deserves a look and fails inspect (exit 1); a note, typography or layout, only
describes. NFC is the composed form of a text, as e with its accent written as one character.
Locations are PATH:LINE:COL, a line and a column from 1. LF ends a line, so CRLF is one line
break and a lone CR is not; a column counts Unicode scalars, TAB as one. Malformed input is
located by its byte offset too.
--format text (the default), json (one document; for several inputs an envelope with
\"results\"), jsonl (one document per input, per line), github (workflow annotations: an
error for a refusal, a warning for a review finding or an input not checked, or every one
at --github-level warning or error; then a Markdown summary) or sarif (one SARIF 2.1.0 log,
for code scanning; experimental); JSON reports have schema {SCHEMA}, and every error is a
JSON document, a github ::error command or a SARIF log too, except an unknown --format value,
plain text on standard error since no format is known. Option values are lower case.
--color auto|always|never colours severities and
verdicts in the text format; auto, the default, when standard output is a terminal and
NO_COLOR is unset. In the text format with more than one input, clean inputs are omitted and
only inputs that need attention, were refused, or were not checked are named before the final
summary (a single input still says it is clear; measure prints every input; json, jsonl, github
and sarif are unchanged). --quiet prints nothing but errors:
the exit status is the answer. --detail adds an excerpt of the line around each finding, marked
[[...]], lists more and names the Unicode edition; --full-source adds the whole input. Reports
always escape what acts on a terminal or hides, as \\u{202E}; the text format also escapes
combining marks, emoji and right-to-left letters, whose width a terminal may get wrong, unless
--raw-unicode is given.
--encoding utf8|utf16le|utf16be (also written utf-8, utf-16le, utf-16be) decodes the input of
inspect, measure, a policy check, explain and anatomy. --range START..END limits anatomy, and marks and filters explain, to a half-open
byte range of the file.
--final-newline=one|optional|none checks how each file ends, beside inspect or a policy:
exactly one LF or CRLF, at most one (the default for --final-newline alone), or none. A
missing ending, extra endings (blank lines at the end) and an unusual one (CR, VT, FF, NEL,
U+2028, U+2029) are distinct findings, warning[final-newline], and fail the check (exit 1):
the headline then starts \"final-newline check failed\".
";

const POLICY_REFERENCE: &str = "\
A policy is built in a fixed order: the edition, one base, the modifiers, then validation.
--policy PRESET starts from a preset's rules; --policy FILE reads a pinned tp1: string from
           FILE, on a line that ends in LF, CRLF or nothing; the file may add blank lines,
           lines that start with #, and path lines, PATTERN POLICY: the paths the pattern
           matches (*, ? and ** levels, from the top) get that pinned policy, or with skip are
           left out; the first line that matches decides. A value that names a preset is the
           preset; write ./prose for a file of that name.
--policy-string STRING takes a pinned tp1: string exactly, or a short form such as label:any
           or prose:any:line-end-whitespace=reject, which uses --edition or this build's
           newest edition. A short form is PRESET:REPERTOIRE:SETTINGS in that order, each part
           optional: packs joined by + and settings joined by commas, each in any order.
--edition ID selects the Unicode edition of a preset, a short form or modifiers alone, and of
           inspect, measure, anatomy and target. Short selectors such as u18 or u18.0 resolve to
           the latest matching installed edition; u18.0r1 is exact. It defaults to the newest
           edition this build installs. A pinned policy names its own exact edition.
--allow PACK, repeated, makes the repertoire that union of writing-system packs; --allow uXXXX
or uXXXX..uYYYY adds explicit eligible scalar spans (or forms a bare scalar list with no packs).
Without --allow
           the repertoire is the base's, unrestricted for a preset.
--refuse-hidden-deletions turns repairing rules that delete default-ignorable or format (Cf)
           characters (direction-marks, paste-debris, soft-hyphens, word-joiners) into
           refusals before any explicit --reject, --repair or --permit overrides, leaving
           substituting and whitespace-trimming repairs intact; --print-policy-string spells out
           every action explicitly.
--reject, --repair and --permit set one rule's action; two different actions for one rule
           are an error. --limit sets a unit's bounds once; --bom sets BOM handling, which source
           sets to strip.
A policy changed by modifiers is labelled modified; JSON reports and --print-policy-string give
its pinned string.
Repairs run in fixed core order: cr, controls-except-lf, soft-hyphens, direction-marks,
paste-debris, word-joiners, space-variants, ideographic-space, hyphen-variants,
line-end-whitespace, outer-whitespace, repeated-spaces, latin-ligatures, apostrophe-variants,
non-nfc. Rejected rules guard the candidate before NFC, as does controls-except-lf where it
repairs tabs, and every selected rule must pass on the output.
Outcomes (JSON \"outcome\" and exit status):
  clear          0  inspect found nothing that warns
  pass           0  accepted text, valid input, identical bytes, nothing to flag, or a
                    filter that copied its input unchanged
  pass-on-changed-lines
                 0  --changed-lines: the policy refuses only lines the diff does not add
  skipped        0  not checked: --skip-binary and a NUL byte in the first 8,000 bytes or
                    no regular file, or --changed-lines and a link, a binary file with a NUL
                    byte there, or a submodule
  attention      1  inspect found a warning, or a terminal target found something
  refuse         1  the policy refuses the input or its name, including malformed input at
                    ingress
  changed        1  --require-unchanged and the policy would repair or a cleaning change it
  invalid        1  inspect, measure, anatomy or a terminal target read malformed input
  different      1  compare found a differing byte
  replaced       1  filter replaced something that can act on a terminal or at a prompt;
                    its output is still complete
  not-evaluated  3  an input is longer than --input-bytes
  stopped        3  the check needs more storage, output or report than its cap
  error          2  usage, a malformed policy, an input that cannot be read, or an internal
                    failure; 4 for an edition this build does not install
A file check that finds something in a file that otherwise passed makes its outcome
attention, exit 1. Several inputs exit
with the first status present in the order 2, 4, 3, 1, 0, and each keeps its own outcome.
When the reader of standard output stops early, as head does, a report ends quietly with its
outcome's exit status, and --write and filter exit 2 quietly, since the text was not all
delivered.
";

/// The reference page: every operation and option, the caps this build computes, and the rule,
/// preset and pack IDs with their catalogue titles.
fn reference(out: &mut impl Write) -> io::Result<()> {
    let storage = Options::for_max_input(DEFAULT_INPUT_BYTES).storage_bytes();
    let report = DEFAULT_INPUT_BYTES * REPORT_BYTES_PER_INPUT_BYTE;
    let overview = OVERVIEW.replace("{SCHEMA}", &SCHEMA.to_string());
    write!(out, "{overview}\n{POLICY_REFERENCE}\n")?;
    let catalogue = Catalogue::new();
    writeln!(out, "Rules (* marks a rule that can repair)")?;
    let width = RuleId::ALL
        .iter()
        .map(|rule| rule.family().len())
        .max()
        .unwrap_or(0)
        + 2;
    for rule in RuleId::ALL {
        let mark = if rule.repair_impact().is_some() {
            "*"
        } else {
            " "
        };
        catalogue.entry(out, mark, rule.as_str(), rule.family(), width)?;
    }
    writeln!(out, "Presets, for --policy")?;
    for preset in PresetId::ALL {
        catalogue.entry(out, " ", preset.as_str(), preset.family(), width)?;
    }
    writeln!(out, "Writing-system packs, for --allow")?;
    for pack in PackId::ALL {
        catalogue.entry(out, " ", pack.as_str(), pack.family(), width)?;
    }
    write!(
        out,
        "
Caps, each per input:
  --input-bytes {DEFAULT_INPUT_BYTES}   bytes of the input; a longer one is not evaluated.
                measure and policy checks stream inputs of any size with no input cap unless
                --input-bytes is given; inspect streams up to 4294967295 bytes (review's
                32-bit span ceiling). Whole-input operations (anatomy, explain, compare,
                target, clean and facts) keep the {DEFAULT_INPUT_BYTES}-byte default
  --storage-bytes {storage}   working storage of inspect, a policy check and explain.
                Streaming operations default to {DEFAULT_STREAM_STORAGE_BYTES} bytes
                (4 MiB) regardless of input size; whole-input operations scale with
                --input-bytes. It is charged as it is used, so inspect and a policy check
                need none for a text with nothing to list or repair; measure, anatomy,
                compare and the terminal targets use none and do not take it
  --output-bytes   bytes --write, -o or --in-place writes, and of each text made on the way
                to it, such as a cleaned text; unbounded for streaming policy checks unless
                --input-bytes or --output-bytes is given, and 4 per input byte otherwise
  --report-bytes {report}   bytes of each report, {REPORT_BYTES_PER_INPUT_BYTE} per input byte by default
                ({DEFAULT_STREAM_REPORT_BYTES} bytes for streaming checks without --input-bytes)
  --findings {DEFAULT_FINDINGS}   entries listed per list; a refusal keeps at most its first {WITNESSES}
                violations
Streamed reports for inputs over 64 KiB keep exact verdicts, counts, review locations,
refusal stage/counts/first-64 violations with places, bounded --detail excerpts on regular
files, exact repair_count with bounded per-pass repairs, review_note, --final-newline,
--changed-lines filtering on regular files, and staged -o/--in-place/--write. They omit
--full-source, --detail full output or diagnostic text, refusal trial clean suggestions,
composed net changes and per-repair surviving spans, and excerpts on streamed standard input.
When a cap stops a check, the report names the file, the resource, its amount and the option
that raises it, and exits 3. A report longer than --report-bytes leaves out optional detail
(texts, the decoded policy, edition versions), then list entries beyond a refusal's first
violation, and says it was cut; when even that does not fit, in any format, the report is
the error report_capacity, which always fits a small allowance beyond the cap, so every
format gives the same outcome.
"
    )?;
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

    fn entry(
        &self,
        out: &mut impl Write,
        mark: &str,
        id: &str,
        shown: &str,
        width: usize,
    ) -> io::Result<()> {
        match self.0.iter().find(|&&(found, _)| found == id) {
            Some((_, title)) => writeln!(out, "  {mark} {shown:width$}{title}"),
            None => writeln!(out, "  {mark} {shown}"),
        }
    }
}

/// The value of `key = "value"`, a TOML basic string without escapes.
fn quoted_value<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
    let value = value.trim().strip_prefix('"')?.strip_suffix('"')?;
    (!value.contains(['"', '\\'])).then_some(value)
}
