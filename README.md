# Integrity engineering

*For want of a nail… the kingdom was lost.*

From a PDF to Ctrl+C to command execution, and on to a NetBSD kernel defect that source history traces to 2011: [everything this investigation found, in order](docs/from-a-pdf-to-the-kernel.md).

**What it found.** 67 findings so far. Some are ordinary defects; others come from interfaces that drop a distinction a later program needs, such as where a paste ends or who it was for. Three of four proposed additions to the Linux terminal layer offered little that existing mechanisms or the receiving program couldn't provide. Of 239 existing workarounds in terminals, multiplexers, shells, line editors and OpenSSH, 149 would be unnecessary if pastes travelled as explicit operations; whether that replacement costs less is still open. The fourth, literal insertion, was built as a test instrument: predictions made before it existed were nearly right about what programs did with the pastes it accepted and wrong about which pastes it would accept, and a variant that holds a paste until there is room beat the best existing sender on a stress grid, so we are reconsidering it. [What the kernel could do](docs/what-the-kernel-could-do.md) · [Predicting an interface before it exists](docs/predicting-an-interface-before-it-exists.md) · [Limits of local integrity](docs/limits-of-local-integrity.md) · [Design and verify a text interface](docs/framework.md)

Text passes through many programs between where you copy it and where it lands: a PDF viewer extracts it, a terminal delivers it, a multiplexer forwards it, the kernel's terminal device and a shell read it. Each one can change it or act on it, and each one assumes another handles the rest. Small gaps, none of them anyone's job, add up to a wrong result. This repository takes one such chain end to end: it measures where it breaks, fixes what it can, reports the rest to each project, and provides tools to check text before you trust it.

Almost no text is unconstrained, so we can constrain it: a display name, a statute, a label and a line of source code each end up somewhere, and that destination decides which characters belong in them. text-policy, this repository's main tool, gives each field a pinned, versioned policy, and every layer (Rust, C, Python, JavaScript, the `text-inspect` command and a web debugger) admits, repairs or refuses its text the same way, while a Firefox extension runs the same engine's review on copied text. For account names, UTS #39 lists look-alike letters, and PRECIS, the IETF framework meant for them, is practically dead; linters catch a few characters in code. text-policy covers the other fields and keeps PRECIS's ideas. [text-policy](text-policy/README.md) · [PRECIS and UTS #39](text-policy/docs/evidence/standards/parity.md)

The chain it started from: text copied from an arXiv PDF in Firefox carried the invisible character U+0003 in place of a `]`. Pasted into `cat >> file`, that character interrupted `cat` just as Ctrl+C would, and the shell then ran the rest of the paste as commands. The defect is old: xterm began filtering pasted control characters in 2013, and GNOME's terminal in 2015 after a report describing the same risk. It still reaches people because each fix stops at one program. [The incident](paste/cases/pdf-to-terminal.md) · [History of reports and fixes](paste/docs/prior-art.md)

## Try it

- **Check your terminal.** Copy the demo file and paste it into `cat`. If today's date appears without you pressing Enter, a pasted line ran as a command. [Paste check](paste/try/README.md)
- **Inspect a file.** Show hidden and control characters without changing the file. Build the inspector once from the repository root, with Rust 1.95 or newer, then run it:

  ```sh
  cargo build --release --locked -p text-policy --bin text-inspect
  target/release/text-inspect paste/try/demo.txt
  ```

  ```text
  paste/try/demo.txt: review recommended: 1 warning location
  paste/try/demo.txt:2:1: warning[control]: U+0003 END OF TEXT (1 location)
    what to do: Inside a line it may have stood for a character, such as ] in text copied from a PDF or a space between table cells: put that character in its place. Otherwise, remove it before pasting or storing the text.
    Layout: Outer whitespace (1, first U+000A LINE FEED (LF) at 3:5)
  ```

  Line 2, column 1 of the demo file is U+0003, the character from the incident, which a terminal reads as Ctrl+C. The `Layout` line describes without warning: here the blank line at the end of the file. Exit status 1 means something deserves attention; a file with nothing unusual says `no inspection warnings` and exits 0. To get a copy without it, preview the change and then write it to a new file:

  ```sh
  target/release/text-inspect clean --policy prose@1 --remove U+0003 paste/try/demo.txt
  target/release/text-inspect clean --policy prose@1 --remove U+0003 -o clean.txt paste/try/demo.txt
  ```

  `clean --policy prose@1 FILE` with no other option previews what the policy alone repairs, such as CRLF line endings and zero-width spaces.

  **Is it safe to paste?** Not at a shell prompt if it has more than one line: at a prompt without bracketed paste (a mode in which the terminal marks where a paste starts and ends, so the program can tell it from typing), each line break runs the line before it, whatever else the text holds. Paste multi-line text into an editor, or into a quoted heredoc (`cat <<'EOF' > file`), instead. For one line, check what the paste would do; `nothing to flag` means it runs nothing by itself:

  ```sh
  xclip -o -selection clipboard | target/release/text-inspect target terminal-paste -
  ```

  [Inspector guide](text-policy/docs/inspector.md) · [Recipes](text-policy/docs/recipes.md) · [Cleaning](text-policy/docs/cleaning.md)
- **Check text in Rust.** Add `text-policy` to inspect original bytes or apply a versioned check. [Inspect text in Rust](text-policy/README.md#use-it-in-rust)

## What the measurements show

- **Where paste goes wrong.** Fifteen fault classes, each with the rule that must hold and the layer that can enforce it. [What terminal paste must guarantee](paste/docs/model.md)
- **Terminals.** In real clipboard, selection and drag-and-drop pastes into 12 terminals, xterm, GNOME Terminal, foot, Sakura and LXTerminal made a pasted Ctrl+C harmless by default. WezTerm and st passed it through, and so did Alacritty whenever the receiving program had not turned on bracketed paste, as with `cat`. Drag-and-drop in Xfce Terminal and kitty skipped the filter their clipboard paste applies. [Terminal table](paste/comparisons/terminals.md#terminals)
- **Multiplexers.** One suite runs the same pastes directly and through tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS, into Bash and zsh. No multiplexer passes every case. Zellij's main branch, since #6155, and tmux's master now keep a pasted Ctrl+C from interrupting the program reading it. Both still let part of a paste reach a pane other than the one it started in; a four-patch tmux series fixes that. [Conformance results](paste/evidence/2026-12-14-conformance.md)
- **What the screen shows.** Edit a command line containing an emoji sequence, a flag or a Devanagari conjunct inside any of those multiplexers, and the screen can show a different command from the one the shell runs. The shell and the multiplexer each count character widths their own way, and neither asks the other. [Edit-line results](paste/evidence/2026-12-15-edit-line.md)
- **What a shell can do today.** One file to source for Bash or zsh keeps pasted lines out of the prompt after an interrupt, within measured limits. [Prevent pasted commands](paste/README.md)
- **Upstream.** A report for each component, with its status and next step. [Reports](paste/reports/README.md)

The lasting fix is to keep paste, keystrokes and control actions distinct all the way to the program, and to deliver a paste only to the program it was meant for. [What terminal paste must guarantee](paste/docs/model.md) · [Design and verify a text interface](docs/framework.md) · [Limits of local guarantees](docs/limits-of-local-integrity.md)

## Check text before you pass it on

The incident began with a character nobody could see: on screen, U+0003 looked like nothing at all. Text carries many such characters, among them control characters, direction overrides that reorder what you read, and invisible tag characters that can hide instructions.

`text-policy` is a Rust library and command with no external runtime dependencies ([why](text-policy/docs/design.md#why-the-crate-builds-its-own-unicode-tables)). It reports what the original bytes contain, including malformed UTF-8, controls, white space and invisible or direction-changing characters, without changing anything. Choose a field profile to refuse matches or apply repairs that record what changed. Set length limits in the units the destination uses. [text-policy](text-policy/README.md) · [Field profiles and rules](text-policy/docs/policies.md) · [Inspector guide](text-policy/docs/inspector.md)

- [Failure-class catalogue](docs/failure-classes.md): settings and reproducers for each text integrity failure class.
- [Destination results](destinations/README.md): what readers receive under each setting in Markdown posts, narrow columns and browser form fields.
- [Field notes](docs/field-notes.md): surprising text behavior, from emoji selectors in READMEs to NFKC rewriting Thai, each with a one-line reproducer.
- [Hidden-text techniques](docs/hidden-text-techniques.md): ways text is hidden from language models and reviewers, and which ones a character check closes.
- [Invisible characters that writing systems need](text-policy/docs/legitimate-invisibles.md): which ones, in which contexts, on what source, and what each preset does with them.
- [What can still look identical after a text check](text-policy/docs/residual-choices.md): the spellings a text that passes a check can still hide.
- [When lookalike detectors get ordinary text wrong](text-policy/docs/lookalike-detectors.md): how whole-word lookalike detectors fail on ordinary text.

## License

Project code is MIT-licensed. When redistributing `text-policy`, include the notices listed for the components and tests you ship. [License](LICENSE) · [text-policy redistribution notices](bounded-unicode/src/normalization/LICENSES.md)
