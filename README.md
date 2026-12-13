# Integrity engineering

*For want of a nail… the kingdom was lost.*

Text passes through many programs between where you copy it and where it lands: a PDF viewer extracts it, a terminal delivers it, a multiplexer forwards it, the kernel's terminal device and a shell read it. Each one can change it or act on it, and each one assumes another handles the rest. Small gaps, none of them anyone's job, add up to a wrong result. This repository takes one such chain end to end: it measures where it breaks, fixes what it can, reports the rest to each project, and provides tools to check text before you trust it.

The chain it started from: text copied from an arXiv PDF in Firefox carried the invisible character U+0003 in place of a `]`. Pasted into `cat >> file`, that character interrupted `cat` just as Ctrl+C would, and the shell then ran the rest of the paste as commands. The defect is old: xterm began filtering pasted control characters in 2013, and GNOME's terminal in 2015 after a report describing the same risk. It still reaches people because each fix stops at one program. [The incident](paste/cases/pdf-to-terminal.md) · [History of reports and fixes](paste/docs/prior-art.md)

## Try it

- **Check your terminal.** Copy the demo file and paste it into `cat`. If today's date appears without you pressing Enter, a pasted line ran as a command. [Paste check](paste/try/README.md)
- **Inspect a file.** Show hidden and control characters without changing the file. From the repository root:

  ```sh
  cargo run --locked -p text-policy --bin text-inspect -- --detail paste/try/demo.txt
  ```

  [Inspector guide](text-policy/docs/inspector.md)
- **Check text in Rust.** Add `text-policy` to inspect original bytes or apply a versioned check. [Inspect text in Rust](text-policy/README.md#use-it-in-rust)

## What the measurements show

- **Where paste goes wrong.** Fifteen fault classes, each with the rule that must hold and the layer that can enforce it. [Paste model](paste/docs/model.md)
- **Terminals.** In real clipboard, selection and drag-and-drop pastes into 12 terminals, xterm, GNOME Terminal, foot, Sakura and LXTerminal made a pasted Ctrl+C harmless by default. WezTerm and st passed it through, and so did Alacritty whenever the receiving program had not turned on bracketed paste, as with `cat`. Drag-and-drop in Xfce Terminal and kitty skipped the filter their clipboard paste applies. [Terminal table](paste/comparisons/terminals.md#terminals)
- **Multiplexers.** On Zellij's main branch, pasted control characters such as Ctrl+C let a later line run in 320 of 360 pastes into a running `cat`. With a filtering change, it ran in none. [Multiplexer table](paste/comparisons/terminals.md#multiplexers)
- **Routes compared.** One suite runs the same pastes directly, through tmux and through Zellij, into Bash and zsh. [Conformance results](paste/evidence/2026-12-11-conformance.md)
- **What a shell can do today.** One file to source for Bash or zsh keeps pasted lines out of the prompt after an interrupt, within measured limits. [Prevent pasted commands](paste/README.md)
- **Upstream.** A report for each component, with its status and next step. [Reports](paste/reports/README.md)

The lasting fix is to keep paste, keystrokes and control actions distinct all the way to the program, and to deliver a paste only to the program it was meant for. [Paste model](paste/docs/model.md) · [Design and verify a text interface](docs/framework.md)

## Check text before you pass it on

The incident began with a character nobody could see: on screen, U+0003 looked like nothing at all. Text carries many such characters, among them control characters, direction overrides that reorder what you read, and invisible tag characters that can hide instructions. Each destination also has its own rules for what it accepts and how it counts length: X counts each link it recognizes as 23 characters, and Bluesky limits both bytes and grapheme clusters. Usually you find out when a site silently changes your text or refuses it.

`text-policy` is a Rust library and command, with no external runtime dependencies ([why](text-policy/docs/design.md#why-the-crate-builds-its-own-unicode-tables)), that makes this checking explicit. It reports what the original bytes contain, including malformed UTF-8, controls, white space and invisible or direction-changing characters, without changing anything. Choose a versioned rule and an action to refuse a match or apply an available repair that records what changed. Set length limits in the units the destination uses, or use a dated preset for fields such as X and Bluesky posts. [text-policy](text-policy/README.md) · [Inspector guide](text-policy/docs/inspector.md) · [Rules and presets](text-policy/docs/policies.md)

Find the settings and reproducers for each text integrity failure class in the [failure-class catalogue](docs/failure-classes.md).

## License

Project code is MIT-licensed. When redistributing `text-policy`, include the notices listed for the components and tests you ship. [License](LICENSE) · [text-policy redistribution notices](bounded-unicode/src/normalization/LICENSES.md)
