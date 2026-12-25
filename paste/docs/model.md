# What terminal paste must guarantee

Pasted text, keystrokes and control actions share a byte stream, so the next program can inherit whatever the first leaves unread. Send paste as a distinct operation bound to the program selected when the user pastes. Keep unread text with that reader or discard it before another program takes over. [PDF-to-terminal case](../cases/pdf-to-terminal.md) · [Limits of local guarantees](../../docs/limits-of-local-integrity.md)

When `head -n1` reads a line and exits, the shell must receive none of the remaining paste. It waits for fresh input.

The sender recognizes the paste action and attaches the intended reader’s identity. Each forwarder preserves that binding. The shell or session broker that controls which program receives input must expire the identity when the reader leaves the foreground or is replaced, and keep queued paste bytes from reaching its successor.

## Repair specification

- **Failure mechanism**: Paste, keystrokes and control actions travel in one byte stream with no origin or recipient. A byte’s meaning depends on settings the receiver can change at any time: after `stty intr p`, a pasted `p` interrupts. Each terminal, multiplexer and shell fixes only its own slice, and no one owns the chain.
- **Missing primitive**: A paste operation bound to a live receiver, and one conformance suite that measures every route against the rules below.
- **Owner**: This repository maintains the rules and the conformance suite, and each project owns its implementation. A cross-terminal group can take the rules over later.
- **Trigger**: The paste action.
- **Limits of local fixes**: Filtering control characters, checking the terminal’s settings and draining queues each prevent some failures. None of them makes a paste reach only the program it was meant for, arrive unchanged, and run only when the user submits it. A confirmation prompt helps only if it shows what is dangerous and defaults to a safe form. [Drain limits](../evidence/2026-12-10-default-guard.md) · [Line-at-a-time delivery](../evidence/2026-12-11-recipient-bound.md)
- **Movement test**: Cells in the [conformance results](../evidence/2026-12-14-conformance.md) turn from fail to pass across routes, and a reader that takes one line and exits leaves nothing for the shell.

## Input and editing

The kernel’s terminal device (tty) processes input before the application reads it. Bracketed paste puts start and end markers around the text so an editor can distinguish it from typing. For a tty that receives only bytes, apply the paste policy before writing, using the destination tty’s settings. [Terminal input processing][tty] · [Bracketed paste][markers]

- **Signals**
  - **Invariant.** Paste cannot trigger interrupt, quit or suspend under the active key assignments.
  - **Layer that can enforce it.** The paste-aware sender before the tty write, or the tty if it receives paste identity.
  - **Results.** A pasted Ctrl+C, Ctrl+backslash or Ctrl+Z raised its signal in the reader on direct input and through GNU Screen, dvtm, herdr and older Zellij builds (before PR #6155). tmux master and Zellij main now remove or escape these characters, and TUIOS 0.13.3 removes them, though in 1 of 80 attempts a host paste at the zsh prompt still ran its second line. With interrupt assigned to `%`, or with input stripped to seven bits, the paste still raised the signal on every route except eliask/zellij and the four-patch tmux series, which refused it. [Signals by route][conformance]
- **End of input (EOF)**
  - **Invariant.** Pasted data cannot make a reader see an end-of-input action.
  - **Layer that can enforce it.** The paste-aware sender or the tty’s line-by-line input processing. The receiving editor owns its own EOF binding.
  - **Results.** Pasted Ctrl+D at the start of a line ended `cat` in 20/20 trials per shell on Zellij upstream main before PR #6155 (`34193e275`) and 0/20 on eliask/zellij. [Bash and zsh trials][zellij-controls]
- **Canonical line editing**
  - **Invariant.** Pasted data cannot erase queued text or change how the tty treats the next key.
  - **Layer that can enforce it.** The tty’s canonical mode, which edits input one line at a time, or the paste-aware sender before that processing.
  - **Results.** A pasted erase character edited text typed before the paste on direct input and through GNU Screen, dvtm, herdr and Zellij before #6155. TUIOS, tmux master and Zellij main kept it intact. [Canonical editing by route][conformance]
- **Flow control**
  - **Invariant.** Pasted data cannot pause or resume terminal output.
  - **Layer that can enforce it.** The tty that acts on the configured software stop and start characters, or the paste-aware sender before that processing.
  - **Results.** A pasted stop character paused the reader’s output on direct input and through GNU Screen, dvtm, herdr and Zellij before #6155. TUIOS, tmux master and Zellij main passed. [Flow control by route][conformance]
- **Input transformations**
  - **Invariant.** Delivered line endings and encoding follow the agreed input rules.
  - **Layer that can enforce it.** The sender and each forwarding layer that transforms text, including the tty.
  - **Results.** Every tested route preserved UTF-8 and followed the configured carriage-return mapping. xterm.js 6.0.0 converted line feeds to carriage returns with bracketed paste off and on. [Input mappings by route][conformance] · [Browser byte check][browser-bytes]
- **Application keybindings**
  - **Invariant.** A paste inserts data without invoking shortcuts or submitting an editor buffer.
  - **Layer that can enforce it.** The receiving application or shell line editor that dispatches keybindings.
  - **Results.** Every tested route passed at the shell prompt except dvtm, which forwards pastes without markers. Unmarked pasted keys moved the `less` pager after Ctrl+C. [Shell editor results][conformance] · [Foreground application trials][readers]

### The reader sets the tty's rules

The tty acts on each byte before the reader sees it, but it follows the settings the reader installed. So which pasted controls raise a signal depends on the program at the prompt. While editing, zsh's line editor sets the quit and suspend characters to undefined, so only Ctrl+C raises a signal there. Bash leaves Ctrl+C, Ctrl+backslash and Ctrl+Z all set. A signal character also makes the tty discard the input queued before it, including the opening paste marker, so the rest of the paste reaches the reader as typed keys and the shell's paste handling never sees the control. A paste filter tested with one shell has been tested against that shell's settings only. [Which controls run the later line][guards-controls]

### Keystrokes are a separate operation

A paste delivers data. Sending control characters as keystrokes, for example a key sequence for a raw-mode program, is a different operation the user must ask for separately, with the characters named before they are sent. kitty asks per paste, with "Sanitize and paste" as the default; xterm's `allowPasteControls` switches it on globally. A control character that should simply be part of the content needs no such path. It needs a delivery that keeps it as data, such as reading the clipboard directly with a Wayland clipboard tool like `wl-paste`.

## Framing, handoff and queues

- **Framing injection**
  - **Invariant.** Text inside a paste cannot open or close its own frame.
  - **Layer that can enforce it.** Each sender or forwarder that encodes a paste and each receiver that parses the frame.
  - **Results.** A host paste containing its own end marker failed on every route: no receiver can tell where such a paste ends. Native paste commands passed in tmux master, Zellij and TUIOS. tmux 3.6 failed, and GNU Screen and dvtm sent native pastes without markers. [Framing by route and paste action][conformance] · [Why no route passes][limits]
- **Stale mode**
  - **Invariant.** A paste uses the mode of its intended recipient at delivery.
  - **Layer that can enforce it.** The terminal or multiplexer choosing the framing, with the recipient that sets the mode.
  - **Results.** In an earlier trial, eliask/zellij used the old mode in 13/210 pastes sent after a pane mode switch. Its opening and closing marker choices agreed in all 300 pastes. [Mode switch trials][mode]
- **Recipient transition**
  - **Invariant.** Unread paste stays with its original recipient or is discarded, including bytes still on the way. Verify by capturing the next reader’s input, including partial text that never executes.
  - **Layer that can enforce it.** The shell or session broker invalidates the paste’s binding before handing input to the next reader. A pane or foreground process group can survive replacement of the reader, so Linux process checks only reduce the risk. [Limits of process checks][read-limits]
  - **Results.** With line-by-line delivery and both Linux `/proc` checks, a later command ran in 0/320 unmarked pastes across Bash and zsh where the reader exited after one full line. The remainder of a partly read line sometimes ran in the shell. [Handoff execution results][recipient-bound]
- **Cancellation**
  - **Invariant.** Canceling a paste invalidates its pending fragments.
  - **Layer that can enforce it.** The component accepting cancellation must propagate it to every queue holding that paste and to the active editor.
  - **Results.** When the tty preserved queued input and the editor had read the opening marker, Bash 5.3 on Linux kept the interrupted paste editable and zsh read through the closing marker and discarded the line. Bash devel and Bash 5.3 on OpenBSD abandon the paste on SIGINT and run the rest as typed commands. Canceling fragments still queued at the sender needs a test. [Split prompt trials][split-prompt] · [Readline NOFLSH results][readline-noflsh]
- **Interleaving**
  - **Invariant.** Fresh keystrokes keep their order and identity while a paste is pending.
  - **Layer that can enforce it.** The terminal and forwarders must keep keys distinct from paste fragments through to the editor.
  - **Results.** The shell guard dropped some keys typed around a discard. Keys typed between paste fragments still need a test. [Typeahead trials][typeahead]
- **Queue exhaustion**
  - **Invariant.** A full queue leads to complete delivery or a reported refusal or partial result with a clean input boundary.
  - **Layer that can enforce it.** Every layer that queues or retries paste writes, including the terminal, multiplexer and tty.
  - **Results.** After a stalled reader’s input queue filled, every route but GNU Screen delivered the paste whole, followed by a separate new key. GNU Screen lost 3–11 bytes of each large paste. No route reported a partial delivery to the sender. [Queue results by route][conformance]

## Paste sources, fidelity and display

- **Alternative paste entry points**
  - **Invariant.** Every ordinary paste entry point applies the same safety and delivery policy.
  - **Layer that can enforce it.** The terminal or multiplexer that accepts clipboard, selection, text drop, API or stored-buffer paste.
  - **Results.** Xfce Terminal’s clipboard paste replaced the three tested signal characters with visible symbols. Its text drop kept them. [Results by action][gui-paste]
- **Silent data change**
  - **Invariant.** Text outside the stated transformation policy stays intact, and the user can inspect which text changed.
  - **Layer that can enforce it.** Each layer that changes text reports its changes to the component that accepts the paste. That component shows what will change, substitutes visible symbols for controls by default and requires explicit consent to send the original bytes.
  - **Results.** eliask/zellij removed the ASCII controls other than tabs and line endings, and kept the printable ASCII and UTF-8 samples. The display of those changes to the user still needs a test. [Pane byte inventory][inventory]
- **Output-side interpretation**
  - **Invariant.** Displaying pasted text as data cannot invoke terminal operations.
  - **Layer that can enforce it.** The application or multiplexer that encodes the text for display, or a terminal interface that accepts text separately from controls.
  - **Results.** A reader that rendered controls as text passed the display check on every tested route. [Display results by route][conformance]

[recipient-bound]: ../evidence/2026-12-11-recipient-bound.md#what-reached-the-next-reader
[read-limits]: ../evidence/2026-12-11-recipient-bound.md#what-remains-exposed
[gui-paste]: ../evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action
[guards-controls]: ../evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line
[tty]: https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html
[markers]: https://github.com/ThomasDickey/xterm-snapshots/blob/fe8ad111b0c8da7193a055341890a4703d49cd2f/ctlseqs.ms#L3753-L3763
[zellij-controls]: ../evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line
[conformance]: ../evidence/2026-12-14-conformance.md#routes
[limits]: ../evidence/2026-12-14-conformance.md#limits-no-route-can-pass
[browser-bytes]: ../evidence/xtermjs-e2e/README.md#run-the-browser-checks
[readers]: ../evidence/2026-12-10-guard-configurations.md#programs-that-catch-c-and-keep-reading
[inventory]: ../evidence/zellij/results/inventory.txt
[mode]: ../evidence/2026-12-10-filtering-sender.md#framing-at-job-handoff
[split-prompt]: ../evidence/2026-12-10-races.md#a-paste-in-two-parts-at-the-prompt
[typeahead]: ../evidence/2026-12-10-default-guard.md#typeahead
[readline-noflsh]: ../evidence/2026-12-22-readline-noflsh.md
