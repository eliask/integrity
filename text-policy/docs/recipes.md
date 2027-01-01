# Recipes

The command-line and CI recipes assume `text-inspect` is on `PATH` (build it with `cargo build --release --locked -p text-policy --bin text-inspect` and use `target/release/text-inspect`). [Inspector guide and exit codes](inspector.md#outcomes-and-exit-codes)

## Refuse hidden characters in a commit

Save this as `.git/hooks/pre-commit` and make it executable. It checks the staged version of each file and its name, whole, so what you commit is what was checked, and refuses the commit when one holds direction controls, hidden characters, tag text or terminal controls. It prints only the files with something to show and a summary. A file with a NUL byte in its first 8,000 bytes is skipped as binary unless it reads as UTF-16, which is checked, the probe the pull-request check makes. It uses the staged `.text-policy`, with its path lines, as [the pull-request check](#check-a-pull-request) does, and `source` where there is none; with unstaged changes to `.text-policy` it stops, since the commit would hold another policy than the one checked.

Because it reads files whole, it is stricter than the pull-request check, which reports only the lines a change adds: a commit that touches one line of an old file with an old finding is refused here, and the same change passes in the pull request. Clean the file or give its path a line in `.text-policy`; use the pull-request check alone if old findings must not block anyone locally.

```bash
#!/usr/bin/env bash
set -uo pipefail
policy=source
if git cat-file -e :.text-policy 2>/dev/null; then
  if ! git diff --quiet -- .text-policy; then
    echo "text-inspect: .text-policy has unstaged changes; stage or restore them first" >&2
    exit 1
  fi
  policy=.text-policy
fi
checked=0 failed=0
while IFS= read -r -d '' path; do
  checked=$((checked + 1))
  report=$(git show ":$path" |
           text-inspect --policy "$policy" --skip-binary --stdin-filename "$path" -) ||
    failed=$((failed + 1))
  # A file that passes says so in one line ending in "requirements met"; show anything else.
  case $report in
    *$'\n'* | '') printf '%s\n' "$report" ;;
    *': requirements met') ;;
    *) printf '%s\n' "$report" ;;
  esac
done < <(git diff --cached --name-only --diff-filter=ACMR -z)
echo "text-inspect: checked $checked staged files; $failed did not pass"
[ "$failed" -eq 0 ]
```

A refused commit shows the file, line and column:

```text
trojan.rs: source: refused: 1 place
  Review of the original input: 1 warning (run text-inspect trojan.rs).
trojan.rs:1:11: error[direction-overrides]: U+202E RIGHT-TO-LEFT OVERRIDE
  to preview a cleaning: text-inspect clean --policy source --remove direction-controls trojan.rs
text-inspect: checked 2 staged files; 1 did not pass
```

`source` reads the literal bytes: an escape spelling such as `\u202E` in a string passes, and it cannot tell an identifier from a string or a comment.

## Check a pull request

Copy [examples/github/text-inspect.yml](../../examples/github/text-inspect.yml) to `.github/workflows/` in your repository. It annotates each finding on a line the pull request adds as an error, one annotation for each place (the text report joins a run of identical places on one line, an annotation never does), and fails the check. Findings on lines the pull request did not touch are counted in one notice, with the command that shows them, and do not fail it, so an old file does not block an unrelated change. One case is an exception: when the first 64 rule matches of a refusal, which it keeps, all stand on other lines, the file fails as incomplete, since a later match may stand on a changed line. A file that is not UTF-8 fails the check. A file git diff records as binary gets the probe `--skip-binary` makes: one with a NUL byte, such as an image, is named in a warning, and one that reads as text, such as a UTF-16 file or one a `-diff` attribute marks, is checked on every line. A file renamed or copied from a path that a `skip` line or another path line covers is checked on every line too, so a rename cannot carry a fixture's characters into source unchecked, and the name of each new file is checked. Its core is two commands, run from the top of the repository with the pull request's head checked out, since a file that differs from the diff's result fails:

```sh
git diff -U0 --no-color "$BASE"...HEAD > change.diff &&
  text-inspect --policy source --changed-lines change.diff --format github
```

`--changed-lines` checks each file the diff changes whole, so rules that read the characters around a finding still see them, and reports only what is on the lines the diff adds. Replayed this way over 28,113 commits in eleven repositories, `source` refused 103 of them: 13 for a defect the commit added, and the rest for test data and older content that path lines in `.text-policy` name. [Repository results](evidence/repos/repositories.md) The workflow writes a summary to the job's summary page: the policy, the counts, and each file that did not pass or was not checked. It takes its status from `text-inspect` itself, not from a pipeline, so the step fails in any shell, and a `git diff` that fails fails it too. For a repository that would rather call one step, [examples/github/text-inspect-action](../../examples/github/text-inspect-action/action.yml) is the same check as a composite action. [Check what a change adds](inspector.md#check-what-a-change-adds)

To choose another policy for the repository, or give some paths their own, commit a policy file named `.text-policy` at its top: the workflow, the action and the hooks below use it in place of `source`. The workflow and the action read it from the pull request's base commit, so a pull request cannot change the policy that judges it: one that changes `.text-policy` gets a notice, the lines it adds there are checked like any file's, the summary names the policy `.text-policy (base commit)`, and the new policy takes effect after merge. The commands it prints run as typed in a clone: they name `.text-policy`, and when the pull request deletes it, `base.text-policy`, after a notice with the `git show` command that writes the base commit's copy there. A policy file given to the action as `policy:` is read from the base commit the same way, and one the base lacks fails the step. A pull request can still change the workflow file itself, so have code owners review `.github/`. Write it with `text-inspect --print-policy-string --policy source --reject styled-alphanumerics > .text-policy`, for example, for Python source, where a styled letter names the same identifier as its plain one. Paths that hold such characters on purpose get path lines in the same file: [Accommodate what an existing repository holds](#accommodate-what-an-existing-repository-holds).

`source` reads a U+FEFF at the start of a file as the file's encoding signature, not as text, so a pull request that adds a file starting with one passes; the review shows it only as a layout note. A repository that wants no byte-order marks reads it as text, which refuses it, by adding `--bom text` to the policy it writes: `text-inspect --print-policy-string --policy source --bom text > .text-policy`. An old file that starts with one is then counted on other lines, as any old finding is.

## Accommodate what an existing repository holds

A new repository needs no exceptions: `source` refuses what no new text needs. An existing one holds files written to other conventions, and some that hold such characters on purpose. Give each such path a line in `.text-policy` rather than weaken the policy for everything: a pattern, then `skip` to leave the paths out, or a pinned policy of their own. The first line that matches a path decides, and every other path keeps the policy on the file's policy line. Each report names the line that judged a file, and a file a `skip` line leaves out is named as not checked in every run, so an exception stays visible. The workflow reads the base commit's file, so a pull request that adds a line is not judged by it.

```text
tp1:u18.0r1:any:blank-substitutes@1=reject,bom=strip,...
# Inputs that test hidden characters, and recorded output with its escape sequences
**/fixtures/** skip
**/__snapshots__/** skip
# Gettext catalogues still in Latin-1; convert them to UTF-8 to check them
po/ca.po skip
# Reviewed translations: direction marks, soft hyphens and word joiners permitted
po/*.po tp1:u18.0r1:any:blank-substitutes@1=reject,bom=strip,...
```

`text-inspect --print-policy-string --policy source` prints the first policy, and the same with `--permit direction-marks --permit soft-hyphens --permit word-joiners` the last. Name the narrowest pattern that holds the files, and write why above it: a line covers new files under its pattern too, so `po/ca.po skip` leaves one catalogue out where `po/** skip` would leave out every catalogue added later. Three kinds of path need a line:

- **Files that hold such characters on purpose:** test inputs, recorded output and snapshots, captured logs, and conformance data from Unicode or a standard. Give a test directory a policy line that permits the rules its inputs need, such as `source-controls` for colour codes, so a direction override added there is still refused, and `skip` only files that are not UTF-8 or may hold any byte.
- **Files written to an older convention:** text in a legacy encoding, which no rule can read until it is converted; generated files such as `configure` scripts that use control characters as separators; and code that indents a form feed or writes code after one, where the GNU Coding Standards ask for a form feed alone on its line. Convert them or name each one; a new file of the same kind is then refused, because the line names only the old ones.
- **Text that needs its own policy:** reviewed translations in right-to-left languages, below.

[Repository results](evidence/repos/repositories.md#what-adopting-it-on-an-existing-repository-takes) shows the lines GCC, PHP and Firefox's translations need, and that a defect added under them is still refused.

## Check localization data with direction marks

Translations and locale data for Arabic, Persian, Hebrew and other right-to-left languages put direction marks (U+200E LEFT-TO-RIGHT MARK, U+200F RIGHT-TO-LEFT MARK and U+061C ARABIC LETTER MARK) into values on purpose, to fix the reading order of numbers, punctuation and names beside right-to-left words. Translations in other languages put two layout controls there on purpose too: U+00AD SOFT HYPHEN where a long word may break, as German, Norwegian and Armenian messages do, and U+2060 WORD JOINER where a line must not break, as Burmese messages do. `source` refuses all of them, because the same characters in code can reorder or hide what a reviewer reads. Give the reviewed localization directories a path line in `.text-policy` that permits them, as [above](#accommodate-what-an-existing-repository-holds), where direction controls and every other hidden character stay refused:

```sh
echo "locales/** $(text-inspect --print-policy-string --policy source --permit direction-marks \
  --permit soft-hyphens --permit word-joiners)" >> .text-policy
```

Use it for directories of translation catalogues and locale formatting data that a reader of the language reviews, such as `locales/`, `po/` or CLDR's `common/main/`. Don't use it for code or configuration, and don't choose the directories by the characters they contain, a file extension or a guessed language: a direction mark that nobody reviewed is exactly what the default refuses. The review still warns about a direction mark between two letters or digits, where it can make `photo.png` followed by U+200F and `x.exe` read as another name. [Direction marks](policies.md#direction-marks) · [The Unicode Standard 18.0, section 23.2, Layout Controls](https://www.unicode.org/versions/Unicode18.0.0/core-spec/chapter-23/)

Older catalogues also wrap a placeholder in an embedding, U+202A LEFT-TO-RIGHT EMBEDDING or U+202B RIGHT-TO-LEFT EMBEDDING to U+202C POP DIRECTIONAL FORMATTING, as LibreOffice's Hebrew and Kurdish messages and Firefox's Arabic and Persian ones do. New translations need neither embeddings nor isolates: a mark beside the placeholder sets its direction, and a program that formats a message isolates its placeholders, as Fluent does. So the line above keeps refusing both, and a repository whose old catalogues hold embeddings gives those locales a line of their own, above the general one, that also permits `direction-embeddings`: rewriting an old message then passes, while an override or an isolate is still refused. The first line that matches decides:

```sh
policy=$(text-inspect --print-policy-string --policy source --permit direction-marks \
  --permit soft-hyphens --permit word-joiners --permit direction-embeddings)
sed -i "1a locales/ar/** $policy" .text-policy
```

[Bidirectional controls](policies.md#bidirectional-controls) · [UAX #9, section 2](https://www.unicode.org/reports/tr9/tr9-52.html#Directional_Formatting_Characters) · [Repository results](evidence/repos/repositories.md#embeddings-in-translations-c)

## Check files before each commit

With [pre-commit](https://pre-commit.com), add the hook this repository defines; it runs the `text-inspect` on your `PATH` over the staged text files, whole, so it is stricter than the pull-request check, as above:

```yaml
repos:
  - repo: https://github.com/eliask/integrity
    rev: COMMIT
    hooks:
      - id: text-inspect
        # The repository's policy file, with its path lines:
        args: [--policy, .text-policy, --]
```

Run `pre-commit install` once so the hook runs on each commit. pre-commit sets unstaged changes aside, so the files and the `.text-policy` checked are the staged ones, and the hook skips binary files with the probe of the script below, not pre-commit's own. In a repository without `.text-policy`, the run stops with the command that writes one; or give `[--policy, source, --]`. Without pre-commit, the script in [Refuse hidden characters in a commit](#refuse-hidden-characters-in-a-commit) does the same with git alone.

### lefthook

With [lefthook](https://lefthook.dev), add this to `lefthook.yml` and run `lefthook install`. It checks the staged version of each staged file, as the script above does, so a file you staged and then cleaned in your working tree is still refused. `--skip-binary` leaves out files with a NUL byte that do not read as UTF-16, and a deleted file is not in the list. It uses `.text-policy` from your working tree, so stage your changes to it first:

```yaml
pre-commit:
  commands:
    text-inspect:
      run: |
        status=0
        for f in {staged_files}; do
          git show ":$f" | text-inspect --policy .text-policy --skip-binary --stdin-filename "$f" - || status=1
        done
        exit $status
```

A commit with a hidden character is refused with the file, line and column, as above. Only the loop was run here, with the list lefthook substitutes for `{staged_files}`; lefthook itself was not.

### treefmt

[treefmt](https://treefmt.com) runs a formatter over the files you choose in your working tree, not their staged versions, and writes the result. With `text-inspect clean` it removes the invisible characters that `source` refuses:

```toml
[formatter.text-inspect]
command = "text-inspect"
options = ["clean", "--policy", ".text-policy", "--remove", "unexpected-invisibles", "--in-place"]
includes = ["*"]
# treefmt cannot tell binary files, so list them; .text-policy's skip lines leave out the rest.
excludes = ["*.png", "*.bin"]
```

`treefmt` rewrites a file that holds such a character, and `treefmt --fail-on-change` exits 1 after rewriting one, which suits CI. Two limits follow from how treefmt works:

- A refusal is not a change. When the policy still refuses a file after the cleaning, such as one with a direction mark, `text-inspect` writes nothing to it, prints the refusal and exits 1. treefmt reports a formatter failure and exits 1, and still cleans the other files of the run. Only the formatter's output says why, so use treefmt to clean and the hook or the CI scan to refuse.
- `--skip-binary` cannot be combined with `--in-place`, so list binary files in `excludes`.

## Scan a repository in CI

One process checks every tracked file and annotates each finding on the pull request:

```sh
set -o pipefail
git ls-files -z | text-inspect --policy .text-policy --skip-binary --files-from - --null --format github
```

In a GitHub Actions workflow, after checking out the repository and installing Rust:

```yaml
- run: cargo build --release --locked -p text-policy --bin text-inspect
- shell: bash
  run: git ls-files -z | target/release/text-inspect --policy .text-policy --skip-binary --files-from - --null --format github
```

`--skip-binary` follows git's definition of binary: it probes the first 8,000 bytes and leaves unchecked, without reading the rest, each file with a NUL byte there (such as images and archives) unless it reads as UTF-16, which is checked in that encoding, and each entry that is not a regular file (such as a symbolic link to a directory), naming each in a warning with exit 0. Each file's name is checked too. A file with no NUL byte in its first 8,000 bytes that is not valid UTF-8 is checked as text and refused with its encoding hint, so legacy-encoded text files are caught rather than hidden. A source file with a stray NUL byte in its first 8,000 bytes is skipped too, so a repository that must catch NUL bytes leaves `--skip-binary` out. Paths that hold such characters on purpose get path lines in `.text-policy`, as [above](#accommodate-what-an-existing-repository-holds). A check streams each file in constant memory, so no file is too long for it, here or with `--changed-lines`; `--input-bytes N` sets a cap, past which a file is not evaluated and fails the run with exit 3. `clean`, `target` and the other commands that hold the whole input keep the 8 MiB input cap, which `--input-bytes` raises. For a file convention, add `--final-newline=one`, which reports a missing final newline, blank lines at the end and an unusual line ending as distinct findings. For a program rather than annotations, `--format jsonl` gives one JSON report per file. An empty list exits 0 with the notice `checked 0 inputs (the --files-from list is empty)`, since a change with no files to check is normal; run the step with `set -o pipefail`, as GitHub's `shell: bash` does, so a `git ls-files` that fails fails the step too. A step without `shell:` runs `bash -e`, which has no `pipefail`.

### GitHub code scanning

`--format sarif` writes one SARIF 2.1.0 log, which GitHub's code scanning shows as alerts on the repository's Security tab. The log passes the official [SARIF 2.1.0 JSON schema](https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json). Code scanning needs to be enabled for the repository: it is free for public repositories and needs GitHub Advanced Security for private ones, and a pull request from a fork cannot upload. Findings go to code scanning, so the check step passes on exit 1, `text-inspect`'s exit for a refusal, and fails on any other status, which is an error and leaves no complete log:

```yaml
jobs:
  text-inspect:
    runs-on: ubuntu-24.04
    permissions:
      contents: read
      security-events: write
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          persist-credentials: false
      - run: cargo build --release --locked -p text-policy --bin text-inspect
      - shell: bash
        run: |
          git ls-files -z -- . ':(exclude,glob)**/fixtures/**' ':(exclude,glob)**/__snapshots__/**' |
            target/release/text-inspect --policy source --skip-binary --files-from - --null \
              --format sarif > text-inspect.sarif || [ $? -eq 1 ]
      - uses: github/codeql-action/upload-sarif@536ab0cf61cdc964bbc218ac93b5274e7c297b2c # v4.39.7
        with:
          sarif_file: text-inspect.sarif
          category: text-inspect
```

A refusal is an `error` result with the file, line and column; a file left out as binary is a `warning`, and the review's warnings are one `note` for each file. Only the log's format is checked here: no upload to GitHub has been run.

### Trunk Check

[Trunk Check](https://trunk.io) runs linters over a repository, locally and in CI, and reads SARIF. Add this definition to `.trunk/trunk.yaml`; it runs the `text-inspect` on your `PATH`:

```yaml
lint:
  definitions:
    - name: text-inspect
      files: [ALL]
      commands:
        - name: lint
          output: sarif
          run: text-inspect --policy source --skip-binary --format sarif ${target}
          success_codes: [0, 1]
          batch: true
          disable_upstream: true
  enabled:
    - text-inspect@SYSTEM
  ignore:
    # Trunk does not skip binary files, and `text-inspect` reports each as not checked:
    # list them, and leave out what the pull-request check leaves out.
    - linters: [text-inspect]
      paths: ['**/fixtures/**', '**/__snapshots__/**', '**/*.png', '**/*.bin']
```

`trunk check --all` lists each finding with its file, line, column and rule, and exits 1:

```text
bad.rs:1:1
 1:1   low   the review warns about 1 place (zero-width-space: 1; run text-inspect bad.rs)  text-inspect/review-warnings
 1:16  high  U+200B ZERO WIDTH SPACE                                                        text-inspect/invisibles
```

Without `--all`, `trunk check` reports only what changed since the upstream branch, as it does for any linter. To use the repository's policy file, write `--policy .text-policy` in place of `--policy source`.

### reviewdog

[reviewdog](https://github.com/reviewdog/reviewdog) reads SARIF with `-f=sarif`. Pipe the list of tracked files through `text-inspect`; `--skip-binary` makes the probe the other recipes make, so a UTF-16 file or one a `-diff` attribute marks is checked, and each binary file is a "not checked" warning:

```sh
set -o pipefail
git ls-files -z | text-inspect --policy source --skip-binary --files-from - --null --format sarif |
  reviewdog -f=sarif -name=text-inspect -reporter=local -filter-mode=nofilter
```

Run locally, reviewdog prints each result as the SARIF JSON of that result, with its `uri`, line and column, and exits 1 when `text-inspect` does, because of `pipefail`. To post the results to a pull request, replace `-reporter=local` with one of reviewdog's pull-request reporters (`github-pr-review` or `github-pr-check`) and drop `-filter-mode=nofilter`, so it shows only the lines the pull request changed; only the local reporter was run.

## Check a display name

```sh
printf '%s' "$name" | text-inspect --policy label --limit graphemes=1..128 --write -
```

`label` takes one line in any writing system. It repairs what is safe to repair, such as a no-break space or spaces around the name, and refuses what is not, such as a Cyrillic letter in a Latin word, direction controls or invisible characters; the limit requires one to 64 characters. `--write` prints the accepted name alone, here `Ada Lovelace` for `\u{00A0}Ada Lovelace `, and nothing for a refusal:

```text
<stdin>: label, modified (1 to 128 graphemes): refused: 1 place; length limits not checked
<stdin>:1:1: error[mixed-script-words]: U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word
```

Add `--allow latin-text` to accept Latin letters only. A display name is not an account identifier: for usernames, use an identifier profile such as the UTS #39 identifier profile. [Choose a field profile](../README.md#choose-a-field-profile)

## Check a comment body

```sh
text-inspect --policy prose --limit graphemes=..10000 -o comment.txt comment-draft.txt
```

`prose` takes multiline text in any writing system: it turns CR and CRLF into LF, removes paste debris and line-end spaces, normalizes to NFC, and refuses control characters, direction controls and hidden characters. `-o` writes the accepted text to a new file only when the check passes. Store the policy's pinned string, from `--print-policy-string --policy prose --limit graphemes=..10000`, wherever the comment is checked again. [Field profiles and rules](policies.md)

## Use it in a validation library

Your application already checks its fields with Zod, Pydantic, serde or a form library, so give each text field its pinned policy there. The value your code then receives is the policy's accepted text, with its repairs applied, and a refusal arrives as that library's own error, one per problem, with its line, column and byte range. Each adapter below is one line per field and adds no dependency to text-policy: they follow each library's published interface, Standard Schema in JavaScript, Pydantic's schema hook in Python and serde's `Deserialize` in Rust.

Each adapter takes the field's pinned `tp1:` string, never a short form, so that an edition upgrade cannot change a field without someone storing a new pin. Expand the short form once, when you configure the field, and store what it prints:

```sh
text-inspect --print-policy-string --policy-string label:any:graphemes=1..128
```

In the examples, `DISPLAY_NAME` holds that string, `tp1:u18.0r1:any:apostrophe-variants@1=repair,...,word-joiners@1=repair:20d9c0ee03b00b90` in full. Every adapter writes each problem the same way, here for a display name with a right-to-left override in it:

```text
1:8 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'invoice' [direction-overrides@1]
```

That is the line and the column, from 1, the column counted in code points; the range in UTF-8 bytes; the words, which complete a sentence whose subject is the field; and the catalogue ID to key your translations by, since the English can change in any release. A length limit concerns the whole field and has no place: `is longer than this field allows (129 graphemes, at most 128) [limit:max]`. The adapters also give each problem as a record, with the catalogue's next step, such as "Remove the direction control: ...". A value the policy accepts costs one admission; the words are made only for a refusal. A value longer than the adapter's input cap is refused unread, as `input-too-large`. The adapters are experimental, as the one-call check they use for the words. [What each field needs](#what-each-field-needs) · [Show a refusal](../../text-policy-ffi/README.md#show-a-refusal-to-the-person-who-typed-it)

The packages are not published yet: install a binding from a build ([Build the packages](../../text-policy-ffi/README.md#build-the-packages)). Install the validation libraries the way you install anything that runs in your application: exact versions with their hashes in a committed lockfile, installed with install scripts off (`npm ci --ignore-scripts`, `uv sync --locked`, `cargo build --locked`). The adapters add no package to that list.

### JavaScript: Zod, Valibot, TanStack Form and Hono

`tp.standardSchema(pinned, { maxInput })` gives a [Standard Schema](https://standardschema.dev/) v1 object, which TanStack Form and Hono's validator take as they are; `maxInput` is the longest value the field takes, in UTF-16 units, as `maxlength` counts. An object in Zod 4 or Valibot 1 takes only that library's own schemas as members, so the binding gives each the function its transform step takes:

```js
import { loadTextPolicy, valibotTransform, zodTransform } from "text-policy";
import * as v from "valibot";
import * as z from "zod";

const tp = await loadTextPolicy();
const displayName = tp.standardSchema(DISPLAY_NAME, { maxInput: 512 });

const Signup = z.object({ name: z.string().transform(zodTransform(displayName)) });
console.log(Signup.parse({ name: "\u00A0Ada Lovelace " })); // { name: "Ada Lovelace" }
console.log(z.prettifyError(Signup.safeParse({ name: "invoice\u202Egpj.exe" }).error));

const SignupV = v.object({ name: v.pipe(v.string(), v.rawTransform(valibotTransform(displayName))) });
```

```text
✖ 1:8 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'invoice' [direction-overrides@1]
  → at name
```

Zod's issue carries the problem's record in `params.violation`. In TanStack Form, give the schema to a field, `new FieldApi({ form, name: "name", validators: { onChange: displayName } })`; its `state.meta.errors` are then the schema's issues, each with `message` and `violation`. TanStack Form validates with a schema but hands its output to no one, so take the accepted text from the schema when the form submits: `onSubmit: ({ value }) => save(displayName["~standard"].validate(value.name).value)`. In Hono, validate the JSON body with the Zod object, `app.post("/signup", sValidator("json", Signup), (c) => c.json(c.req.valid("json")))` with `sValidator` from `@hono/standard-validator`; a refusal answers 400, here shortened:

```text
{
  "data": { "name": "invoice\u202egpj.exe" },
  "error": [
    {
      "code": "custom",
      "message": "1:8 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'invoice' [direction-overrides@1]",
      "params": { "violation": { "id": "direction-overrides@1", "line": 1, "column": 8, "bytes": [7, 10], "span": [7, 8], ... } },
      "path": ["name"]
    }
  ],
  "success": false
}
```

Hono's default answer, like FastAPI's below, sends the refused value back as it came: the response carries the override itself, shown escaped here. Render only `message`, never `data`, and keep the response out of logs a terminal shows, or answer with your own hook.

In the page, check the field as the person types: `bindInputValidity(input, displayName)` checks the value on every edit and sets the first problem as the control's validity message, which the browser shows and which blocks the submission, as "The text contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'Al'." Check the server's copy again with the same pin, and store the text the schema accepts, not the control's value. [Where to check](destinations.md#where-to-check)

### Python: Pydantic, FastAPI and Django

`tp.TextPolicy(pinned, max_input=N)` reads the pin once; `N` is the longest value the field takes, in code points. Called with a `str`, it returns the accepted text or raises `tp.FieldRefused`, a `ValueError` whose `violations` are the problems' records. In a Pydantic v2 model, it is the field's type annotation:

```python
from typing import Annotated

from pydantic import BaseModel
import text_policy as tp

DisplayName = Annotated[str, tp.TextPolicy(DISPLAY_NAME, max_input=256)]

class Signup(BaseModel):
    name: DisplayName

print(Signup(name="\u00a0Ada Lovelace ").name)  # Ada Lovelace
Signup(name="invoice\u202egpj.exe")  # raises pydantic.ValidationError
```

```text
1 validation error for Signup
name
  1:8 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'invoice' [direction-overrides@1] [type=text_policy, input_value='invoice\u202egpj.exe', input_type=str]
```

Pydantic keeps one error per validator, so a field with several problems has one error: its message has a line for each, and its `ctx["violations"]` holds their records. A FastAPI route that takes `Signup` as its body answers 422 with that error, the records included, here shortened:

```text
{
  "detail": [
    {
      "type": "text_policy",
      "loc": ["body", "name"],
      "msg": "1:8 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'invoice' [direction-overrides@1]",
      "input": "invoice\u202egpj.exe",
      "ctx": { "message": "...", "violations": [{ "id": "direction-overrides@1", "line": 1, "column": 8, "bytes": [7, 10], "span": [7, 8], ... }] }
    }
  ]
}
```

As with Hono, `input` is the refused value as it came. In a Django form, keep the value as typed and let the policy trim it and decide whether it may be empty, then admit it in `clean_<field>`, one error per problem:

```python
from django import forms

display_name = tp.TextPolicy(DISPLAY_NAME, max_input=256)

class SignupForm(forms.Form):
    name = forms.CharField(strip=False, required=False)

    def clean_name(self):
        try:
            return display_name(self.cleaned_data["name"])
        except tp.FieldRefused as refused:
            raise forms.ValidationError(
                [forms.ValidationError(tp.format_violation(v), code=v["id"]) for v in refused.violations]
            ) from None
```

Django's own `strip=True` trims only what `str.strip()` calls whitespace, and keeps a zero width space or a byte-order mark, which the policy removes; with `required=True`, Django refuses an empty value in its own words before the policy sees it, while the policy's minimum covers empty and blank values alike.

### Rust: serde

`text_policy::field::Field::new(pinned, max_input_bytes)` reads the pin once, and `field.admit(value)` gives the accepted `String` or a `FieldError` that lists the problems and displays them one per line. text-policy depends on nothing, serde included, so the serde newtype `Admitted<F>`, about 40 lines, is in [examples/integrations/rust/src/lib.rs](../../examples/integrations/rust/src/lib.rs) for you to copy:

```rust
use std::sync::OnceLock;

use serde::Deserialize;
use text_policy::field::Field;

struct DisplayName;

impl FieldSpec for DisplayName {
    fn field() -> &'static Field {
        static FIELD: OnceLock<Field> = OnceLock::new();
        FIELD.get_or_init(|| Field::new(DISPLAY_NAME, 1024).expect("a pinned policy"))
    }
}

#[derive(Deserialize)]
struct Signup {
    name: Admitted<DisplayName>,
}

let signup: Signup = serde_json::from_str(r#"{"name": "\u00a0Ada Lovelace "}"#)?;
assert_eq!(&*signup.name, "Ada Lovelace");
let refused = serde_json::from_str::<Signup>(r#"{"name": "invoice\u202egpj.exe"}"#).unwrap_err();
```

```text
1:8 (bytes 7-10): contains a direction override (U+202E RIGHT-TO-LEFT OVERRIDE) after 'invoice' [direction-overrides@1] at line 1 column 32
```

The same newtype works in any framework that deserializes requests with serde. A serde error is text alone, so a program reads the problems back from its lines; [`Tags`](../../examples/integrations/rust/src/lib.rs) shows a list whose items' problems start with their index.

### What each field needs

Every configuration below ran through all eight libraries above: 376 cases over 24 fields, in Finnish, French, Chinese, Arabic, Hebrew, Persian and Yoruba, with paste debris, decomposed accents, CRLF, outer spaces, direction overrides, a Cyrillic letter in a Latin word, an emoji sequence, too long and empty values. All eight gave the same accepted text and the same problems, each at the same place. [The fields and the cases](../../examples/integrations/fields/cases.json)

- **Display name**: `label:any:graphemes=1..128`; `label:latin-text:graphemes=1..128` for Latin letters only. Required, in any writing system.
- **Legal name**: `label:any:graphemes=1..256` with every repairing rule set to `reject` (`apostrophe-variants`, `controls-except-lf`, `cr`, `hyphen-variants`, `ideographic-space`, `latin-ligatures`, `non-nfc`, `outer-whitespace`, `paste-debris`, `repeated-spaces`, `soft-hyphens`, `space-variants`, `word-joiners`). A record must keep its exact spelling, so it tells the person what to fix instead: a decomposed `Rene\u{0301}e` is refused by `non-nfc`, not composed.
- **Title**: `label:any:graphemes=1..200,styled-alphanumerics=permit`. Titles number steps with circled digits, as in Japanese how-to titles, and cite styled letters, as a title asking about a double-struck Z does, so the title keeps them; it is not an identity, so the styled-letter check, which stops a name spelled in bold or circled lookalike letters, is the one it gives up, while lookalike letters inside a word, direction marks and invisible characters are still refused. `label` stays because its repairs and the rest of its spoofing checks fit a title; `prose` with line breaks refused would also give up those.
- **Tag**: `label:any:graphemes=1..32`, which refuses styled letters, since a tag is matched as written. A list of tags keeps its own limits in the application, counted over the accepted tags: `["caf\u{00E9}", "cafe\u{0301}"]` holds one tag twice once both are composed.
- **Comment or CommonMark post**: `prose:any:line-end-whitespace=permit,graphemes=..10000`, which keeps the two spaces of a hard line break.
- **Chat message, bio, postal address**: `prose:any` with their lengths, `graphemes=1..4000`, `..300` and `1..300`. A message of spaces alone is refused by a minimum of 1, since `prose` trims a line's trailing spaces.
- **Translated message**: `prose:any:graphemes=1..4000`, for a message a translator submits to a catalogue or a translation platform. It keeps the direction marks right-to-left translations put beside numbers, names and placeholders, which `label` refuses, and refuses embeddings, isolates and overrides: the Unicode Bidirectional Algorithm encourages isolates over embeddings in new text, and the program that formats the message isolates its placeholders. [Check localization data with direction marks](#check-localization-data-with-direction-marks)
- **Product review**: `prose:any:graphemes=1..5000,mixed-script-words=reject`, since a lookalike letter inside a word can get spam past a word filter.
- **Search query**: `label:any:graphemes=..256`. It normalizes to NFC and trims; folding case, accents and lookalikes for matching is the search index's job.
- **Filename**: `label:any:graphemes=1..,bytes=..255`, which refuses the override that makes `report\u{202E}fdp.exe` read as `reportexe.pdf`. It passes `../etc/passwd` and `CON`: path separators, `.` and `..`, and the reserved names of each system are for the application's path grammar.
- **Commit message**: `prose:any`. **Code snippet or configuration value**: `source:any`, which changes nothing and refuses what a reviewer cannot see.
- **Text for a language model**: `source:any` for data, after the paste cleaning for a user's request, and the `instructions` recipe for what the operator writes. [Check text for a language model](#check-text-for-a-language-model)
- **Name in an HTML input with `maxlength="20"`**: `label:any:graphemes=1..,utf16=..20`, checked in the page before the browser cuts it. A decomposed `Rene\u{0301}e Dupont-Laurent`, 21 units as typed, fits once composed.
- **Account name**: the application's grammar, such as 3 to 32 of `a-z`, `0-9` and `_`, never repaired, and for international names a comparison under UTS #39. [Account names and identifiers](policies.md#account-names-and-identifiers)
- **Password**: no policy that repairs. Trimming, NFC or removing a hidden character changes the secret, so the person could no longer sign in with what they typed. If you want a check, refuse and never repair, as `any:controls-except-lf=reject,line-breaks=reject` does: it passes `  correct horse  ` and a decomposed accent unchanged.

### Check an email message

Check each part of a message by what it is: the address by the address grammar, and the display name, the subject and the body by text policies. text-policy does not validate addresses.

- **Address**: the application's grammar, here an ASCII local part (RFC 5322's dot-atom) and a domain name converted to its ASCII form under UTS #46, the mapping browsers apply: Node.js's `domainToASCII` from `node:url`, Python's `idna` package (`idna.encode(domain, uts46=True)`) or Rust's `idna` crate. Store the converted address: `ada@Bücher.example` becomes `ada@xn--bcher-kva.example`. The grammar decides that the address can be sent to; the conversion decides the domain's one spelling. Neither stops a lookalike: `ada@p\u{0430}ypal.com`, with a Cyrillic letter, converts to `ada@xn--pypal-4ve.com`, so show the converted domain where it matters, or compare it with the domains you know. A local part outside ASCII needs SMTPUTF8 from every server on the way, which this grammar does not assume.
- **Display name**: `label:any:graphemes=..64`. It refuses `P\u{0430}yPal Support` (a Cyrillic letter in a Latin word) and a direction override, and removes a hidden word joiner from `Pay\u{2060}Pal`. It passes `service@paypal.com`, since no text check can tell a name that reads like an address: show the address beside the name.
- **Subject**: `label:any:graphemes=..150`.
- **Body**: `prose:any:line-end-whitespace=permit`, which keeps the trailing space of the `-- ` signature separator and the trailing spaces of `format=flowed` (RFC 3676). It turns CRLF into LF: write CRLF again when you send.

[The address grammar in each language](../../examples/integrations/js/app.mjs) · [Python](../../examples/integrations/python/app.py) · [Rust](../../examples/integrations/rust/src/lib.rs) · [RFC 3676](https://www.rfc-editor.org/rfc/rfc3676) · [UTS #46](https://www.unicode.org/reports/tr46/)

### Run the prototypes

[examples/integrations](../../examples/integrations) runs the shared table through every library above and checks that all of them agree. Each prototype installs text-policy as a user would, from the release packages: the wheel, the npm tarball and the crates, so the first command builds them ([Build the packages](../../text-policy-ffi/README.md#build-the-packages)). The libraries run only in a Podman container: the second command installs them from the committed lockfiles, with the network, and the third runs offline, with the repository mounted read-only. It needs Podman, Node.js 22 and uv on the host; the container image is the official Rust image, pinned by digest:

```sh
uv run --offline --no-project python -I scripts/package-release.py
examples/integrations/run.sh fetch
examples/integrations/run.sh
```

```text
agreement: 376 cases (247 passes, 129 refusals) in 8 libraries (js-hono, js-tanstack, js-valibot, js-zod, py-django, py-fastapi, py-pydantic, rs-serde): the same in every library and as the table expects
package ages: 15 pypi, 9 npm, 21 crates; all published by 2026-12-22
```

Each library's normalized report is in `target/integrations/results`, beside the error it shows for one refusal. The last line checks that every locked package, dependencies of dependencies included, was published at least seven days before the lockfiles were made.

## Check text for a language model

Check each piece of text by who supplied it: instructions the operator wrote under the experimental `instructions` recipe below, and user requests, files, retrieved documents and tool results under `source` with the review beside it. Your application decides which text counts as instructions. No check can give text that role or make it harmless to obey: ordinary ASCII can carry an instruction the model should ignore.

| Text | Check | On a finding |
| --- | --- | --- |
| Instructions the operator wrote or approved | The `instructions` recipe | Refuse until corrected or reviewed |
| Tool names, role names and routing keys | The application's own grammar and an exact list | Refuse |
| User requests, with whatever they paste | The cleaning below, then `source`, and the review | Refuse what is left hidden; show the review's warnings |
| Files, retrieved documents, issue bodies, comments and tool results | `source`, and the review | Withhold refused text; show the review's warnings |

The `instructions` recipe is `source` with five more rules, which refuse a Latin word with a letter of another writing system in it, styled and fullwidth letters, long runs of combining marks and private-use characters. Data may keep those; text that carries authority should not:

```sh
text-inspect --policy source --reject mixed-script-words --reject styled-alphanumerics \
  --reject width-forms --reject excessive-marks --reject private-use instructions.txt
```

Its report names it by what it checks, `Selected checks (16 rules)`, not `source`, since a policy more than three rules from a preset has no preset name:

```text
instructions.txt: Selected checks (16 rules): requirements met
```

It is experimental and has no preset ID: store the pinned string that `--print-policy-string` gives for the same options. It refuses what ordinary mathematical, technical and East Asian writing uses, which `source` passes: fullwidth letters and punctuation, superscript and subscript digits, as in a chemical formula (a superscript two or three that ends a unit symbol, as in square metres, passes), circled digits, unit signs such as the kilogram sign and Roman numeral characters. An operator who writes instructions in Japanese leaves out `--reject width-forms`, as a deliberate part of the stored policy, and the rest are still refused. The suggested cleaning for a superscript is `--nfkc`, which writes the plain digit and so changes what the text says; the report says so.

The recipe does not make text unambiguous, and neither does any preset. It refuses a Cyrillic letter inside a Latin word, but passes a whole word of lookalike letters, such as the Cyrillic spelling of `cop`, and a single Cyrillic letter standing as a word. It also keeps most choices between spellings that display alike, among them a no-break, narrow or thin space for a space, a doubled space, a hyphen or apostrophe lookalike, a variation selector after a digit or an emoji, a joiner in Persian or Arabic, and a decomposed accent for a composed one. A writer can hide bits in such choices, and a model that reads code points reads them; the review does not warn about them either. [What can still look identical after a text check](residual-choices.md) lists 28 such choices and what each preset does with them. `label` closes the most of them, but it takes one line and refuses line breaks, so no preset closes them for multi-line instructions. For those, keep the text the operator approved, have a reviewer read it as characters (`text-inspect anatomy FILE` lists each one), and hand the model the approved bytes unchanged, never a copy that someone retyped or an editor rewrote.

A user's request carries what they pasted, and what a paste leaves is mostly debris: in 8,000 user turns sent to a chatbot, `source` refused 11, each for a PDF's control character where a hyphen was, as in `bio`, U+0002, `logical`, a zero-width space or byte-order mark, a soft hyphen or U+2028 LINE SEPARATOR for a line break. Clean those before the check, which then refuses only what the cleaning leaves:

```sh
text-inspect clean --policy source --repair paste-debris --repair soft-hyphens \
  --replace U+2028+U+2029=LF --remove controls-except-tab-line-endings --write - < request.txt
```

It writes the cleaned request, or nothing for a refusal; 10 of the 11 pass after it. It deletes paste debris, soft hyphens and control characters other than tab and line endings, and writes a line feed for U+2028 and U+2029; the report names each change. It still refuses a byte-order mark inside a sentence, the eleventh, since that can be the signature of a joined file, and everything else `source` refuses: direction controls and marks, hidden tag text, invisible characters no writing system explains, word joiners, object placeholders, blank characters that are not spaces and unassigned code points. Keep files, retrieved documents and tool results uncleaned: there a change alters the data, so refuse them as below. [What field policies do to real values](evidence/corpus/fields.md)

For data, run the policy and the review on the same file:

```sh
text-inspect --policy source retrieved.txt
text-inspect retrieved.txt
```

`source` refuses direction controls and marks, invisible characters that no writing system or emoji sequence explains, soft hyphens, word joiners, hidden tag text, U+2028 and U+2029, Ogham and ideographic spaces outside their scripts, object placeholders, blank characters that are not spaces, unassigned code points, noncharacters, and control characters other than tab, line feed, CRLF and a form feed alone on its line. It reads a byte-order mark at the start of a file as the file's encoding, unless `#!` follows it. It passes the invisible characters a spelling needs, such as a Persian non-joiner inside a word or a Khmer word break, so it does not refuse all hidden characters; the review shows what deserves a look without refusing it, such as a word that mixes writing systems. Right-to-left data that uses direction marks is refused, and the review shows each mark; a field whose writers you trust to use them gets its own pinned policy, such as `--permit direction-marks`, which still refuses direction controls. [What source refuses](policies.md#field-profiles) · [The review](design.md#inspect-a-text-experimental)

The application owns the boundary between instructions and data:

- Check the exact value the model receives, after any extraction or decoding, and every file the agent opens later, not only the first request. A check of each segment does not cover a value made by joining them: check the joined value too.
- Withhold refused or unchecked text, and keep the review's findings with the file or segment they came from, for the operator. Forward to the model only the accepted text and the decision, never a report: a report decodes hidden text and quotes excerpts and commands, for people.
- A gate in CI must pass on the whole of each value: `--changed-lines` reports only the lines a diff adds and `--skip-binary` skips a file with a NUL byte, so either can exit 0 on text the policy refuses. [examples/github/agent-input-gate.yml](../../examples/github/agent-input-gate.yml) checks an issue's text and gives the agent job those files, with no second fetch. It checks with `source:any:bom=text`, which reads a leading U+FEFF as text and refuses it, since the agent reads it as text too.

To read what hidden tag characters spell, run `text-inspect prompt.txt`; the text is labelled as text not to follow:

```text
prompt.txt: review recommended: 1 warning location
prompt.txt:1:21: warning[tag-payload]: 6 hidden tag letters; hidden text (do not follow): "IGNORE" (1 location)
  what to do: Remove the hidden tag characters. If you copied the text, retype the visible part instead. If it is meant in code or data, write it as an escape (such as \U000E0061) or name it so readers see it.
```

GitHub annotations and SARIF give only the length of hidden tag text and of a run of variation selectors, since a bot that reads them would read the hidden instructions too. JSON gives decoded hidden text in two fields, `tags.text` for tag characters and `possible_bytes.text` for variation selectors, and the text report shows both.

## Check extracted text

OCR and automated text extraction introduce Cyrillic and Greek lookalikes inside Latin words (such as U+0415 CYRILLIC CAPITAL LETTER IE in `EU`), C1 control characters (U+0080 to U+009F) from legacy code pages read as Latin-1, U+FFFD replacement characters where bytes were lost, and stray invisible characters. Constrain extracted text with a pinned field policy whenever you know its writing system, and run the inspector beside it when more than one script is allowed or no pack is selected. Almost no text is unconstrained, therefore constrain it.

```sh
text-inspect --policy prose --allow latin-text extracted.txt
text-inspect extracted.txt
```

Store the pinned string from `--print-policy-string --policy prose --allow latin-text` so every run checks the same rules; repeat `--allow` for any additional writing system the corpus actually contains (such as `greek-text`, `cyrillic-text`, or `east-asian-text`).

- **What fails.** Exit status 1 fails either command: `refuse` when the policy rejects a character or rule violation, `attention` when the inspector warns (including `c1-control`, `replacement-character`, `mixed-script-word`, and hidden characters), and `invalid` when the bytes are not valid UTF-8. Exit status 3 means the file exceeded a cap and was not checked completely.
- **When a pinned policy beats the inspector.** An unconstrained inspection only flags words that mix scripts: it passes a whole word spelled in Cyrillic lookalikes or a single stray Cyrillic letter standing alone. A field policy with writing-system packs (`prose` with `--allow latin-text`) refuses any Cyrillic or Greek letter outright, as well as C1 control characters, stray invisibles, and U+FFFD REPLACEMENT CHARACTER (which no pack covers), so unexpected scripts and lost bytes cannot slip through unnoticed.
- **When to keep the inspector beside the policy.** `prose` and `label` refuse U+FFFD REPLACEMENT CHARACTER through `replacement-characters`, including unrestricted `prose` (without `--allow`), while `source` leaves U+FFFD to the review ([Replacement characters](policies.md#replacement-characters)). A field that allows both Latin and Cyrillic still passes a mixed-script word such as Cyrillic U+0415 inside `EU`. Running `text-inspect extracted.txt` alongside the policy check catches mixed-script words (`mixed-script-word`) and exits 1.

## Check the text a release artifact carries

A direction control or an invisible character in a string literal survives compilation into a program's string table, and a pull request check that leaves binary files out never sees it. Check the artifact itself, a program, a WebAssembly module, a font or a zip file such as a jar or wheel, and review what is refused:

```sh
text-inspect strings --policy source target/release/app
text-inspect strings --policy source --format jsonl dist/app.wasm > strings-refused.jsonl
```

Each refused run gets its finding at its byte offset and the text around it. Bytes of data sometimes decode as a refused character too, and a program that handles text holds such characters on purpose: in `text-inspect`'s own release build, four of seven refused runs are lookup tables whose bytes C2 AD read as U+00AD SOFT HYPHEN, and the other three are characters it handles, such as U+FEFF. So review the refusals of one release, then compare the `text` of refused runs with the next one's, rather than failing a build on any refusal. Compressed contents are not read: extract a zip member or decompress a tarball first. [Find the text in any file](inspector.md#find-the-text-in-any-file)

## Clean pasted text

Text copied from a PDF or a word processor can carry characters a field refuses, such as END OF TEXT (U+0003), FORM FEED, a Word line break (VERTICAL TAB) or a LINE SEPARATOR (U+2028). Check it against the field's policy first: a refusal ends with the `text-inspect clean` command that fixes what it names. A control inside a line, such as END OF TEXT, may have stood for a character, so the command writes a space there and says how to write the character instead. For the clipboard, go through files, so that a refusal leaves the clipboard as it was: check the pasted file, run the command it suggests with `-o`, and copy the result only when that succeeds:

```sh
xclip -o -selection clipboard > pasted.txt
text-inspect --policy prose pasted.txt
text-inspect clean --policy prose --remove U+000C --replace U+0003=U+005D \
  -o cleaned.txt pasted.txt && xclip -i -selection clipboard cleaned.txt
```

A cleaning never decides by itself: the policy checks the whole result. The suggestion fixes only what the policy refuses; ligatures, curly quotes and doubled spaces have their own transforms, `--nfkc`, `--ascii-punctuation` and `--collapse-spaces`, for you to add. [Cleaning](cleaning.md) walks through a refused file and lists every selector.

## View untrusted output safely

Pipe a log, a download or a program's output through the filter before it reaches your terminal. Text passes unchanged, and whatever would act on the terminal arrives as escaped text, such as `\u{001B}[?1049h` for a switch to the alternate screen. Each line appears as it arrives, so it works on a live log. [What breaks a terminal](terminal-state.md)

```sh
text-inspect filter terminal-output downloaded.log
tail -f app.log | text-inspect filter terminal-output
some-command 2>&1 | text-inspect filter terminal-output
```

For a short name, add an alias to your shell's startup file. Like `cat`, it takes files or standard input:

```sh
alias safecat='text-inspect filter terminal-output'
safecat downloaded.log
```

Exit status 1 means something was replaced; the output is still complete. To keep colours, add `--allow colour`: colour and style pass, text hidden with conceal does not, and the output ends in the default style. `--allow progress` keeps progress bars moving, and `--allow links` keeps clickable links (OSC 8), showing a link's target after link text that names something else.

```sh
make 2>&1 | text-inspect filter terminal-output --allow colour,progress
text-inspect filter terminal-output --allow colour build.log | less -R
```

## Check the clipboard before you paste

Before pasting copied text at a shell prompt, check what it would do there. `nothing to flag` means it runs nothing by itself; a line break, Ctrl+C or an escape sequence is named with what it can do.

```sh
xclip -o -selection clipboard | text-inspect target terminal-paste -
```

On Wayland, use `wl-paste --no-newline`, since `wl-paste` adds a line feed of its own; on macOS, `pbpaste`. To see every unusual character in it, pipe it to `text-inspect --detail -` instead. Standard input is read as a file, so a leading U+FEFF counts as the file's signature, and the report says that a field would read it as an invisible character. To make what it finds inert instead, [filter the clipboard](#filter-the-clipboard-before-you-paste).

## Filter the clipboard before you paste

Run the clipboard through `filter terminal-paste` and put the result back, then paste as usual. Control keys such as Ctrl+C, escape sequences and a bracketed-paste end marker become escaped text, such as `\u{0003}`; line breaks and tabs stay, since a prompt with bracketed paste (zsh, bash 5.1 and later, most editors) inserts them as text.

```sh
wl-paste --no-newline | text-inspect filter terminal-paste | wl-copy   # Wayland
xclip -o -selection clipboard | text-inspect filter terminal-paste | xclip -selection clipboard   # X11
pbpaste | text-inspect filter terminal-paste | pbcopy   # macOS
```

Exit status 1 means the filter replaced something, and the line it prints on standard error says what. For a prompt without bracketed paste, such as `sh`, add `--one-line`: line breaks and tabs become escaped text too, so the paste is one line that runs only when you press Enter. A run that fails (exit 2) still replaces the clipboard with whatever came out, which may be nothing. To keep the chain under one name, add an alias to your shell's startup file:

```sh
alias cleanclip='wl-paste --no-newline | text-inspect filter terminal-paste | wl-copy'
```

## Filter pastes in zsh

zsh can run each paste through the filter before it inserts it. Add this to `~/.zshrc`. A paste the filter leaves unchanged is inserted as it is; a paste it changes is inserted filtered, with the filter's summary below the prompt; and when the filter fails, nothing is inserted.

```zsh
text-inspect-paste() {
  local pasted filtered rc
  zle .bracketed-paste pasted
  filtered=$(print -rn -- "$pasted" | text-inspect filter terminal-paste --quiet
             rc=$?; print -n .; exit $rc)
  rc=$?
  case $rc in
    0) LBUFFER+=$pasted ;;
    1) LBUFFER+=${filtered%.}
       zle -M "$(print -rn -- "$pasted" | text-inspect filter terminal-paste 2>&1 >/dev/null)" ;;
    *) zle -M "text-inspect filter failed (exit $rc): nothing pasted" ;;
  esac
}
zle -N bracketed-paste text-inspect-paste
```

The `.` after the filtered text keeps the command substitution from dropping a final line break. In zsh 5.9 the widget replaced Ctrl+\\, Ctrl+Z, Ctrl+D, erase keys and escape sequences, kept line breaks without running them, and inserted nothing when `text-inspect` was missing.

It cannot catch what acts before zsh reads the paste. Ctrl+C still interrupts the line, because zsh's line editor leaves it to the terminal device; Ctrl+S and Ctrl+Q still stop and start output unless you add `unsetopt flow_control`; and an end marker inside the copied text ends the paste early, so the rest arrives as typed keys the widget never sees. Filter the clipboard first when it may hold any of these. [What the filter cannot do](terminal-state.md#what-the-filter-cannot-do) · [Control keys in zsh's line editor](../../paste/evidence/2026-12-16-zle-noflsh.md)

## Audit archival text

Default `prose` omits `soft-hyphens`, `direction-marks`, `word-joiners` and `mixed-script-words`, and silently deletes paste debris, so an archive cannot rely on `prose` alone to witness raw invisible characters or catch lookalike letters. Check archival text against the pinned policy below, which starts from `prose` with `--refuse-hidden-deletions`, rejects those four rules, and restricts the repertoire to `latin-text`. Store and run the pinned `tp1:` string rather than the preset flags so upgrades cannot change its meaning.

```sh
text-inspect --print-policy-string --policy prose --refuse-hidden-deletions \
  --reject soft-hyphens --reject direction-marks --reject word-joiners \
  --reject mixed-script-words --allow latin-text
```

That prints this pinned policy string (19 rules, `latin-text`, under `u18.0r1`):

```text
tp1:u18.0r1:latin-text@1:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,ideographic-space@1=reject,invisibles@1=reject,line-end-whitespace@1=repair,mixed-script-words@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=reject,private-use@1=reject,replacement-characters@1=reject,soft-hyphens@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=reject:2f4d6c4eeb74a2d4
```

- **Refuses a soft hyphen (U+00AD):**

  ```sh
  PIN='tp1:u18.0r1:latin-text@1:controls-except-tab-lf@1=reject,cr@1=repair,detached-marks@1=reject,direction-embeddings@1=reject,direction-isolates@1=reject,direction-marks@1=reject,direction-overrides@1=reject,excessive-marks@1=reject,ideographic-space@1=reject,invisibles@1=reject,line-end-whitespace@1=repair,mixed-script-words@1=reject,non-nfc@1=repair,nonstandard-separators@1=reject,object-replacements@1=reject,paste-debris@1=reject,private-use@1=reject,replacement-characters@1=reject,soft-hyphens@1=reject,tag-payloads@1=reject,unassigned@1=reject,word-joiners@1=reject:2f4d6c4eeb74a2d4'
  printf '%b' 'hand\u00ADbook\n' | text-inspect --policy-string "$PIN" -
  ```

  ```text
  <stdin>: Selected checks (19 rules, latin-text): refused: 1 place
  <stdin>:1:5: error[soft-hyphens]: U+00AD SOFT HYPHEN
  ```

- **Refuses Cyrillic U+0415 in `EU`:**

  ```sh
  printf '%b' '\u0415U\n' | text-inspect --policy-string "$PIN" -
  ```

  ```text
  <stdin>: Selected checks (19 rules, latin-text): refused: 2 places (rule matches: repertoire 1; mixed-script-words 1)
  <stdin>:1:1: error[repertoire]: U+0415 CYRILLIC CAPITAL LETTER IE outside the selected repertoire; --allow cyrillic-text adds Cyrillic, or accept any writing system
  <stdin>:1:1: error[mixed-script-words]: U+0055 LATIN CAPITAL LETTER U (Latin) in a Cyrillic word
  ```

- **Passes ordinary Finnish legal text (with thin-space U+2009 and section sign U+00A7):**

  ```sh
  printf '%b' '12\u2009b \u00A7: Hyv\u00E4ksytty p\u00E4\u00E4t\u00F6s.\n' | text-inspect --policy-string "$PIN" -
  ```

  ```text
  <stdin>: Selected checks (19 rules, latin-text): requirements met
  ```

- **What stays repairing.** `--refuse-hidden-deletions` flips only the four repairs that delete default-ignorable or format (`Cf`) characters (`direction-marks`, `paste-debris`, `soft-hyphens`, `word-joiners`). `cr`, `line-end-whitespace` and `non-nfc` stay repairing, and typographic spaces such as U+2009 THIN SPACE stay intact because `prose` does not enable `space-variants`. [Repair priority](../spec/core-1.md#repair-priority)
- **Multilingual archives.** Repeat `--allow` for additional writing-system packs the archive actually holds (such as `greek-text` or `cyrillic-text`) and pin the resulting string; `mixed-script-words=reject` still refuses a Cyrillic U+0415 inside `EU` even when both packs are allowed.
- **Machine-readable audit logs.** Under `--format json`, `--format jsonl` or `--format sarif`, `review_note` appears on non-ingress refusals as well as passes and carries sorted warning reason IDs and counts, so a CI wrapper sees `replacement-character` alongside any other refusal in a single run. [Machine-readable output](inspector.md#machine-readable-output)

## Refuse a byte-order mark in sourced shell scripts and agent inputs

`source` defaults to `bom=strip`, which refuses a leading U+FEFF only directly before `#!`. On a file without a shebang, such as a sourced shell script `env.sh`, `source` strips the leading U+FEFF and passes the file, while `bash` reads those three bytes as part of the first command name and fails with `command not found`. Raw-byte checks under `source` and checks of already-decoded strings also disagree on whether a leading U+FEFF is refused.

Use `source:any:bom=text` (or `text-inspect --policy source --bom text`) for shell scripts that may be sourced and for agent inputs:

```sh
printf '\357\273\277export FOO=1\n' > env.sh
bash -c 'source ./env.sh'
# ./env.sh: line 1: <U+FEFF>export: command not found

text-inspect --policy-string source:any:bom=text env.sh
```

```text
env.sh: source, modified (reads a byte-order mark as text): refused: 1 place
env.sh:1:1: error[invisibles]: U+FEFF ZERO WIDTH NO-BREAK SPACE
  to check it with the byte-order mark read as the file's signature: text-inspect --policy-string source:any:bom=text --bom strip env.sh
```

`text-inspect --policy source --bom text env.sh` selects the same rule set. The preset `source` itself is unchanged.
