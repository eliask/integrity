# From a PDF to the kernel

How copying a mathematical formula led to an investigation across the computing stack, including a NetBSD kernel defect that source history traces to 2011.

A printed `]` copied from an arXiv PDF in Firefox arrived on the clipboard as U+0003, the character a terminal reads as Ctrl+C. Pasted into `cat >> file`, it interrupted `cat`, and the shell ran the lines after it as commands. This page records every finding across PDF extractors, terminals, multiplexers, shells, Linux and BSD kernels, with its evidence and upstream status. To protect your terminal today, start with [terminal paste settings](../paste/mitigations/terminals.md). [The incident](../paste/cases/pdf-to-terminal.md) · [What terminal paste must guarantee](../paste/docs/model.md)

<!-- BEGIN TABLE: findings-summary -->

This page lists 67 findings in 40 components: PDF extraction 8, Terminal 9, Multiplexer 24, Shell and line editor 11, Linux tty 6, BSD kernel 9.

<!-- END TABLE: findings-summary -->

Four terms recur. The **tty** is the kernel's terminal device: it turns Ctrl+C into an interrupt and edits typed lines before a program reads them. A **multiplexer**, such as tmux or Zellij, sits between the terminal and the shell and forwards input to panes. **Bracketed paste** wraps pasted text in start and end markers so a line editor can insert it as one block instead of running each line. **ZLE** is zsh's line editor, and **NOFLSH** is the tty setting that keeps queued input when a signal arrives.

## How each question led to the next

1. **Why did copying a formula run commands?** The paper's font draws `]` for font code 3 and has no entry for that code in its Unicode table. Firefox's PDF viewer, pdf.js, then used the raw code as the character: U+0003. [Findings F-001 and F-008](#everything-found-in-order) · [How the bracket became U+0003](../paste/cases/pdf-to-terminal.md#from--on-the-page-to-u0003-on-the-clipboard)
2. **Is it only one extractor?** No. Poppler, Ghostscript, PyMuPDF and PDFium also turn unmapped glyphs into control characters, and Ghostscript and MuPDF write invalid UTF-8 or XML as well. The fix belongs in the PDF producer first and in each extractor second. [Extraction comparison](../paste/comparisons/text-extraction.md) · F-002 to F-008
3. **Which terminals pass the control on?** In measured clipboard, selection and drag-and-drop pastes, five of twelve terminals made a pasted Ctrl+C harmless by default. WezTerm, the terminal in the incident, and st passed it through. Alacritty did so whenever the receiving program had not turned on bracketed paste, as with `cat`. [Terminal comparison](../paste/comparisons/terminals.md) · F-009, F-016 to F-021, F-044
4. **Which multiplexers pass it on?** The incident ran through Zellij, so we built one suite that sends the same pastes directly and through tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS. No multiplexer passed every case. [Conformance results](../paste/evidence/2026-12-14-conformance.md) · F-012, F-013, F-022 to F-043
5. **Why does the shell run the rest?** The tty acts on the control before the shell reads it, and an interrupt also discards the input queued before it, including the opening paste marker. The shell then sees the rest of the paste as typing. [Which controls run the later line](../paste/evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line) · F-010, F-011
6. **Can the shell protect itself?** Partly. Setting NOFLSH keeps the marker, and a drain after an interrupt clears queued input, but a late write outlasts the drain and the rest of a paste still reaches the shell when its reader exits normally. [Guard results](../paste/evidence/2026-12-10-default-guard.md) · [Holding a paste for the foreground job](../paste/evidence/2026-12-11-recipient-bound.md) · F-014, F-015, F-045 to F-047
7. **Is this a flaw of some layer, or of the interface?** Both. Each layer has defects it can fix, but paste, keystrokes and control actions share one byte stream with no origin and no recipient. Three separate properties suffer from that: where a paste starts and ends, which program it reaches, and whether its bytes stay data. No single layer restores all three on its own. Bracketed paste cannot stop a paste from containing its own end marker, and nothing tells a stalled paste from a finished one. [Limits of local guarantees](limits-of-local-integrity.md) · F-040 to F-042
8. **Does another operating system already offer something better?** We read the terminal-device code of Linux 6.18, OpenBSD 7.7, NetBSD 10.1, FreeBSD 14.3 and XNU. Only OpenBSD and NetBSD have a mode, `TIOCREMOTE`, in which each write on the terminal side arrives as one uninterpreted record. Linux has packet mode, which reports some events, and no records. [Kernel tty](#the-kernel-tty) · F-048 to F-052
9. **Do those primitives work as documented?** We ran both on guest machines. NetBSD 10.1's remote mode delivers nothing: the bytes go back to the master and the slave reads zero bytes, from a change made in 2011. OpenBSD 7.7 delivers each write as one byte-exact record, one at a time and never merged, but a faulting source buffer can lose a byte, the end of a record is ambiguous at an exact-size read, several ordinary operations discard a pending record, and the next reader gets the rest of an unread one. Records are a useful primitive for framing and literal delivery, with those qualifications, and they do not solve recipient continuity. [Kernel tty](#the-kernel-tty) · F-053 to F-061

## Everything found, in order

Each entry is one observable discrepancy. **Found** is the date it was first recorded in this repository or reported. The second list gives, for the same entries, the earliest occurrence established and on what basis, the upstream trackers, whether the behaviour was measured again after an upstream change, and the finding that led to it. A dash means no upstream report is linked from this repository.

- **Class.** A *defect* is behaviour that does not do what its own documentation or evident purpose says. A *limitation* is a boundary of what a layer can do alone. A *trade-off* is a change that fixes one problem and costs another. A *specification gap* is something the specification leaves undefined, so correct implementations disagree.
- **Property.** *Interpretation*: data is acted on as control. *Framing*: the start or end of a paste is lost or forged. *Recipient continuity*: a paste reaches a program other than the intended one. *Fidelity*: the text arrives changed. *Implementation*: the component does not do what it documents. *Delivery*: data is lost while success is reported. *Observability*: the receiver cannot tell. *State lifetime*: a setting or mode outlives the operation it belongs to. *Interoperability*: layers disagree about the same thing.
- **Status.** *Confirmed*: measured here, with no upstream change yet. *Disputed*: a maintainer declined it or does not treat it as a defect. *Accepted*: a maintainer agreed to change it. *Merged*: the change is in upstream's main branch but not in a release we measured. *Released*: the change is in a release. The status links to the component report where one exists.

<!-- BEGIN TABLE: ledger -->

- **F-001.** A Type 1 font whose Unicode map has any entries skips the built-in glyph names, so a printed bracket copies as the raw font code, U+0003.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** pdf.js development revision c1e4e22a; Firefox Developer Edition 162.0b5 (pdf.js 7.0.182).
  - **Class.** defect. **Property.** fidelity. **Status.** [merged](../paste/reports/pdfjs.md).
  - **Evidence.** [Incident, from the bracket to U+0003](../paste/cases/pdf-to-terminal.md#from--on-the-page-to-u0003-on-the-clipboard) · [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text)
- **F-002.** Sixteen TeX sized-delimiter glyph names are missing from the name table, so pdftotext emits raw font codes as control characters and drops the first parenthesis.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** Poppler 26.01.0 and 26.12.90 (pdftotext).
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/poppler.md).
  - **Evidence.** [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text)
- **F-003.** Unmapped TeX delimiters are written as raw font codes: control characters, including NUL, in text output and invalid character references in XML output.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** Ghostscript 10.08.1 (txtwrite).
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/ghostscript.md).
  - **Evidence.** [Patch test](../paste/evidence/ghostscript/2026-12-10-patch-test.md#bug-710206--tex-delimiters)
- **F-004.** Characters above U+FFFF are written as invalid UTF-8 in TextFormat 3 and as invalid XML references in formats 0 and 1.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** Ghostscript 10.08.1 (txtwrite).
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/ghostscript.md).
  - **Evidence.** [Patch test](../paste/evidence/ghostscript/2026-12-10-patch-test.md#bug-710207--supplementary-unicode-characters)
- **F-005.** The default get_text() returns raw font codes, including U+0000, for glyphs without a Unicode mapping.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** PyMuPDF 2.2 (MuPDF 1.28.6).
  - **Class.** defect. **Property.** fidelity. **Status.** [disputed](../paste/reports/mupdf-pymupdf.md).
  - **Evidence.** [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text)
- **F-006.** With the raw-code option, mutool writes code 0 as the bytes C0 80, an invalid overlong encoding of U+0000.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** MuPDF 1.27.0 (mutool).
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/mupdf-pymupdf.md).
  - **Evidence.** [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text)
- **F-007.** Page text includes seven of the ten unresolved delimiter codes as controls and drops the other three, so both brackets in equation (7) vanish.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** PDFium 159.0.8149.0.
  - **Class.** defect. **Property.** fidelity. **Status.** [disputed](../paste/reports/pdfium.md).
  - **Evidence.** [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text)
- **F-008.** NewTX math glyph names, including barex, bardblex, wide hats and tildes, have no Unicode mapping in the PDF, so extractors fall back to raw font codes.
  - **Found.** 2026-12-09. **Layer.** PDF extraction. **Component.** newtxmath 1.754 (2024-09-22).
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/newtxmath-latex.md).
  - **Evidence.** [NewTX and LaTeX report](../paste/reports/newtxmath-latex.md)
- **F-009.** An ordinary paste forwards U+0003, U+001C and U+001A unchanged, with bracketed paste on or off.
  - **Found.** 2026-12-09. **Layer.** Terminal. **Component.** WezTerm 20240203-110809-5046fc22 and main b3ad8bfe.
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/wezterm.md).
  - **Evidence.** [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) · [Incident](../paste/cases/pdf-to-terminal.md#from-cat-back-to-bash)
- **F-010.** A pasted U+0003, U+001C or U+001A makes the tty discard the unread opening paste marker, so Bash treats the rest of the paste as typing and runs later lines.
  - **Found.** 2026-12-10. **Layer.** Shell and line editor. **Component.** Bash 5.3.9 (Readline).
  - **Class.** defect. **Property.** framing. **Status.** [confirmed](../paste/reports/readline-bash.md).
  - **Evidence.** [Which controls run the later line](../paste/evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line)
- **F-011.** A pasted U+0003 makes the tty discard the opening paste marker before ZLE reads it, so later lines run; ZLE turns quit and suspend off while editing, so those two do not.
  - **Found.** 2026-12-10. **Layer.** Shell and line editor. **Component.** zsh 5.9 (ZLE).
  - **Class.** defect. **Property.** framing. **Status.** [disputed](../paste/reports/zsh.md).
  - **Evidence.** [Which controls run the later line](../paste/evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line) · [NOFLSH in ZLE](../paste/evidence/2026-12-16-zle-noflsh.md) · [NOFLSH and a typeahead scan on master](../paste/evidence/2026-12-17-zle-master.md#b-typed-ahead-input-after-an-interrupt) · [Terminal paste shortcuts into zsh](../paste/evidence/2026-12-17-real-terminal-zsh.md)
- **F-012.** Pasted interrupt, quit, suspend, end-of-input, erase and flow-control characters reach the pane's tty as typed, and a pasted Ctrl+C also closed floating panes, answered prompts and reran held panes.
  - **Found.** 2026-12-10. **Layer.** Multiplexer. **Component.** Zellij 0.45.1 and upstream main 34193e275, before #6155.
  - **Class.** defect. **Property.** interpretation. **Status.** [merged](../paste/reports/zellij.md).
  - **Evidence.** [Which pastes ran a later line](../paste/evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line) · [Before and after #6155](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155)
- **F-013.** A bracketed paste from the outer terminal reaches the pane with U+0003, U+001C and U+001A intact.
  - **Found.** 2026-12-10. **Layer.** Multiplexer. **Component.** tmux 3.6.
  - **Class.** defect. **Property.** interpretation. **Status.** [merged](../paste/reports/tmux.md).
  - **Evidence.** [tmux by stage](../paste/evidence/2026-12-14-conformance.md#tmux-stage-by-stage)
- **F-014.** When the program reading a paste exits normally, the rest of the paste reaches the shell and runs, in every trial.
  - **Found.** 2026-12-10. **Layer.** Shell and line editor. **Component.** Bash 5.3.9 and zsh 5.9, with cat and head.
  - **Class.** limitation. **Property.** recipient continuity. **Status.** confirmed.
  - **Evidence.** [When the program ends without a signal](../paste/evidence/2026-12-10-guard-configurations.md#when-the-program-ends-without-a-signal) · [Holding a paste for the foreground job](../paste/evidence/2026-12-11-recipient-bound.md#what-reached-the-next-reader)
- **F-015.** A local guard cannot stop a late part of a paste: a delayed write outlasts the drain, the default zsh guard has a gap as a command ends, and a drain discards typed keys.
  - **Found.** 2026-12-10. **Layer.** Shell and line editor. **Component.** Bash and zsh paste guards in this repository.
  - **Class.** limitation. **Property.** state lifetime. **Status.** confirmed.
  - **Evidence.** [Guard results](../paste/evidence/2026-12-10-default-guard.md) · [Timing limits](../paste/evidence/2026-12-10-races.md)
- **F-016.** Pasted U+0003, U+001C and U+001A pass through with bracketed paste on or off, and a later line ran in every valid attempt with U+0003 relayed to Bash.
  - **Found.** 2026-12-10. **Layer.** Terminal. **Component.** xterm.js 6.0.0 and master 196f7bca.
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/xtermjs.md).
  - **Evidence.** [Browser to Bash](../paste/evidence/xtermjs-e2e/README.md#bash-behind-xtermjs)
- **F-017.** Browser paste and Terminal.paste() emit U+0003, U+001C and U+001A unchanged, with bracketed paste on or off.
  - **Found.** 2026-12-10. **Layer.** Terminal. **Component.** ghostty-web 835eb274.
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/ghostty-web.md).
  - **Evidence.** [Terminal comparison](../paste/comparisons/terminals.md#terminals)
- **F-018.** Bracketed paste strips ESC and U+0003 but passes U+001C and U+001A, and a paste without bracketed paste passes all three; on master, Bash ran the next line after a pasted quit or suspend character.
  - **Found.** 2026-12-11. **Layer.** Terminal. **Component.** Alacritty 0.15.1-3 and master 3eb15387.
  - **Class.** defect. **Property.** interpretation. **Status.** [disputed](../paste/reports/alacritty.md).
  - **Evidence.** [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) · [Reproduction on master](../paste/evidence/alacritty-9131/README.md)
- **F-019.** Selection paste forwards ESC, U+0003, U+001C and U+001A unchanged, with bracketed paste on or off.
  - **Found.** 2026-12-11. **Layer.** Terminal. **Component.** st 0.9.2-1 (0.9.3 source).
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/st.md).
  - **Evidence.** [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action)
- **F-020.** A text drop skips the filter that the same terminal applies to clipboard and middle-click paste.
  - **Found.** 2026-12-11. **Layer.** Terminal. **Component.** Xfce Terminal 1.1.4-1 and kitty 0.41.1.
  - **Class.** defect. **Property.** interpretation. **Status.** confirmed.
  - **Evidence.** [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) · [Terminal settings](../paste/mitigations/terminals.md)
- **F-021.** The default filter follows the ASCII control characters assigned on the local tty but not a printable reassignment such as a percent sign, and a remote session can have different assignments.
  - **Found.** 2026-12-11. **Layer.** Terminal. **Component.** xterm 398-1.
  - **Class.** limitation. **Property.** interpretation. **Status.** confirmed.
  - **Evidence.** [Terminal paste details](../paste/comparisons/terminals.md#terminal-paste-details)
- **F-022.** With the interrupt character reassigned or with seven-bit input, a pasted percent sign or UTF-8 byte still raises a signal.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij main f5cd002b5, after #6155.
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Before and after #6155](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) · [Remapped signal attempts](../paste/evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line)
- **F-023.** A paste that ends in invalid UTF-8 trips an assertion that ends the client, and ends the web server for any logged-in web client, including one with a read-only token.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij 0.45.1 and main f5cd002b5.
  - **Class.** defect. **Property.** implementation. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Byte classes by route](../paste/evidence/2026-12-14-conformance.md#what-each-route-does-with-each-byte)
- **F-024.** The browser client forwards an end marker inside the pasted text, so the paste ends early.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij main f5cd002b5 (web client).
  - **Class.** defect. **Property.** framing. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155)
- **F-025.** When a paste and a key arrive in one WebSocket frame, the unfiltered paste reaches the pane a second time as the key's raw bytes.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij main f5cd002b5 (web client).
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155)
- **F-026.** The client decodes terminal replies, focus reports and kitty-encoded keys before it recognizes a paste, so a focus report inside a paste disappears and a kitty-encoded Ctrl+C reaches the pane as a real one.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij main f5cd002b5.
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155)
- **F-027.** An untargeted command-line paste now goes into the tab, pane, search or session name that the attached client is editing; before #6155 it went to the pane.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij main f5cd002b5 (zellij action paste).
  - **Class.** defect. **Property.** recipient continuity. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155)
- **F-028.** The command exits 0 for a missing pane, a partial delivery and synchronized panes that did not all receive the paste, and above 10 MiB of pending input the pty writer discards the queue and still reports success.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** Zellij main f5cd002b5 (zellij action paste).
  - **Class.** defect. **Property.** delivery. **Status.** [confirmed](../paste/reports/zellij.md#what-still-fails).
  - **Evidence.** [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155)
- **F-029.** A paste still acts as keys: it submits command prompts, answers confirmations, picks menu items, closes dead panes, and terminal replies and focus reports inside it are decoded.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** tmux master b0b0698d.
  - **Class.** defect. **Property.** interpretation. **Status.** [confirmed](../paste/reports/tmux.md).
  - **Evidence.** [tmux stage by stage](../paste/evidence/2026-12-15-tmux-stages.md#pr1-as-revised-after-review) · [Conformance by stage](../paste/evidence/2026-12-14-conformance.md#tmux-stage-by-stage)
- **F-030.** With the interrupt character reassigned or with seven-bit input, a pasted percent sign or UTF-8 byte still raises a signal.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** tmux master b0b0698d.
  - **Class.** defect. **Property.** interpretation. **Status.** [disputed](../paste/reports/tmux.md#later-changes).
  - **Evidence.** [tmux stage by stage](../paste/evidence/2026-12-14-conformance.md#tmux-stage-by-stage)
- **F-031.** A paste that began in one pane follows focus and reaches another pane, and detaching or suspending mid-paste leaves the pane inside the paste in tmux and GNU Screen.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** tmux master b0b0698d, Zellij main f5cd002b5 and GNU Screen 5.0.3.
  - **Class.** defect. **Property.** recipient continuity. **Status.** [confirmed](../paste/reports/tmux.md#later-changes).
  - **Evidence.** [Routes](../paste/evidence/2026-12-14-conformance.md#routes) · [tmux stage by stage](../paste/evidence/2026-12-15-tmux-stages.md)
- **F-032.** paste-buffer exits 0 when the reader takes part of the paste and exits, and send-keys to a dead pane exits 0.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** tmux master b0b0698d.
  - **Class.** defect. **Property.** delivery. **Status.** [confirmed](../paste/reports/tmux.md#what-remains).
  - **Evidence.** [Routes](../paste/evidence/2026-12-14-conformance.md#routes)
- **F-033.** After five seconds tmux stops treating input as paste for its own key handling, but the pane never receives the missing end marker.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** tmux master b0b0698d.
  - **Class.** defect. **Property.** state lifetime. **Status.** [disputed](../paste/reports/tmux.md#what-remains).
  - **Evidence.** [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass) · [tmux stage by stage](../paste/evidence/2026-12-15-tmux-stages.md#pr1-as-revised-after-review)
- **F-034.** Screen passes pasted erase, stop and signal characters to the pane's tty, reads its command character inside a bracketed paste so the rest becomes a Screen command, and its own paste command sends no markers.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** GNU Screen 5.0.3.
  - **Class.** defect. **Property.** interpretation. **Status.** confirmed.
  - **Evidence.** [GNU Screen 5.0.3](../paste/evidence/2026-12-14-conformance.md#gnu-screen-503)
- **F-035.** A large paste to a slow reader loses 3 to 11 bytes, and a paste command aimed at a missing or dead window exits 0.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** GNU Screen 5.0.3.
  - **Class.** defect. **Property.** delivery. **Status.** confirmed.
  - **Evidence.** [GNU Screen 5.0.3](../paste/evidence/2026-12-14-conformance.md#gnu-screen-503)
- **F-036.** dvtm never asks the outer terminal for bracketed paste and never frames a paste, so a pasted Enter or key binding acts as typed.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** dvtm 0.15.
  - **Class.** defect. **Property.** framing. **Status.** confirmed.
  - **Evidence.** [dvtm 0.15](../paste/evidence/2026-12-14-conformance.md#dvtm-015)
- **F-037.** Invalid UTF-8 in a paste loses the keys typed after it, and a 1 MiB paste never reached the pane within 60 seconds.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** herdr 0.9.5.
  - **Class.** defect. **Property.** delivery. **Status.** confirmed.
  - **Evidence.** [herdr 0.9.5](../paste/evidence/2026-12-14-conformance.md#herdr-095)
- **F-038.** A paste split inside its start marker arrives as typed text, a split inside a four-byte character drops the character, terminal reports inside a paste are dropped, and most high bytes are refused.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** TUIOS 0.13.3.
  - **Class.** defect. **Property.** fidelity. **Status.** merged.
  - **Evidence.** [TUIOS 0.13.3](../paste/evidence/2026-12-14-conformance.md#tuios-0133)
- **F-039.** A host paste split inside its start marker, with the rest arriving 50 ms later, is delivered as typed input, and a kitty-encoded Ctrl+C inside it can reach the pane as a real one.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** tmux, Zellij, herdr and TUIOS.
  - **Class.** defect. **Property.** framing. **Status.** [confirmed](../paste/reports/tmux.md#what-remains).
  - **Evidence.** [Split pastes by route](../paste/evidence/2026-12-14-conformance.md#routes)
- **F-040.** A paste whose text contains the end marker ends early, and no receiver can tell where it really ends.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** every route measured.
  - **Class.** specification gap. **Property.** framing. **Status.** confirmed.
  - **Evidence.** [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass)
- **F-041.** A receiver cannot tell a stalled paste from a finished one: ending it after a timeout lets a late tail run as typed input, and holding it open swallows typed input.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** every route measured.
  - **Class.** specification gap. **Property.** observability. **Status.** confirmed.
  - **Evidence.** [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass)
- **F-042.** A pane is not a reader: a paste reaches whatever program reads the tty when each byte is written, and an exit status cannot say that the program consumed the paste.
  - **Found.** 2026-12-14. **Layer.** Multiplexer. **Component.** every route measured.
  - **Class.** specification gap. **Property.** recipient continuity. **Status.** confirmed.
  - **Evidence.** [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass) · [What remains exposed](../paste/evidence/2026-12-11-recipient-bound.md#what-remains-exposed)
- **F-043.** A shell and a multiplexer count the columns of emoji sequences, flags and Devanagari conjuncts differently, so the screen can show a different command from the one the shell runs.
  - **Found.** 2026-12-15. **Layer.** Multiplexer. **Component.** tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS with Bash 5.3.9 and zsh 5.9.
  - **Class.** specification gap. **Property.** interoperability. **Status.** confirmed.
  - **Evidence.** [Edit-line results](../paste/evidence/2026-12-15-edit-line.md)
- **F-044.** Sanitized paste shows DEL as U+247F, which reads as a number, instead of U+2421.
  - **Found.** 2026-12-15. **Layer.** Terminal. **Component.** kitty 0.41.1.
  - **Class.** defect. **Property.** observability. **Status.** [confirmed](../paste/reports/kitty.md).
  - **Evidence.** [kitty report](../paste/reports/kitty.md)
- **F-045.** While ZLE runs a widget, completion function or hook, a line typed ahead of Ctrl+C survives and runs, where stock zsh discards it.
  - **Found.** 2026-12-16. **Layer.** Shell and line editor. **Component.** zsh 5.9 with NOFLSH set in ZLE's settings.
  - **Class.** trade-off. **Property.** state lifetime. **Status.** [disputed](../paste/reports/zsh.md#what-the-change-leaves-open).
  - **Evidence.** [While ZLE runs code](../paste/evidence/2026-12-16-zle-noflsh.md#while-zle-runs-code) · [A typeahead scan on master](../paste/evidence/2026-12-17-zle-master.md#b-typed-ahead-input-after-an-interrupt)
- **F-046.** A widget that calls zle -I after zle -M or a warning copies ZLE's terminal settings into the ones zsh restores for commands, so later commands lose Ctrl+Z, Ctrl+backslash and the discard and literal-next characters, and get INLCR.
  - **Found.** 2026-12-16. **Layer.** Shell and line editor. **Component.** zsh 5.9 and master 9f2a94f1a.
  - **Class.** defect. **Property.** state lifetime. **Status.** [confirmed](../paste/reports/zsh.md#what-the-change-leaves-open).
  - **Evidence.** [During a command](../paste/evidence/2026-12-16-zle-noflsh.md#during-a-command) · [Leak and fix on master](../paste/evidence/2026-12-17-zle-master.md#a-terminal-settings-leaked-by-a-widget) · [Settings after the editor ran code](../paste/evidence/2026-12-14-conformance.md#shell-builds) · [zsh master](../paste/evidence/2026-12-14-conformance.md#zsh-master)
- **F-047.** NOFLSH stops the discard but not the signal: the tty still removes Ctrl+C before ZLE reads it, so ESC, a bracket, Ctrl+C and 201~ inside a paste still ends the paste early.
  - **Found.** 2026-12-16. **Layer.** Shell and line editor. **Component.** zsh 5.9 with NOFLSH set in ZLE's settings.
  - **Class.** limitation. **Property.** framing. **Status.** [confirmed](../paste/reports/zsh.md#what-the-change-leaves-open).
  - **Evidence.** [Bytes the terminal removes](../paste/evidence/2026-12-16-zle-noflsh.md#bytes-the-terminal-removes)
- **F-048.** termios(3type) says VLNEXT is recognized when IEXTEN is set, without the ICANON condition its IEXTEN entry states; Linux honours it only in canonical mode, where OpenBSD, FreeBSD and XNU honour it in both.
  - **Found.** 2026-12-17. **Layer.** Linux tty. **Component.** Linux 6.18 (termios(3), VLNEXT).
  - **Class.** defect. **Property.** implementation. **Status.** [confirmed](../paste/reports/linux-man-pages.md).
  - **Evidence.** [Check on the running kernel](../paste/evidence/linux-man-pages/check.py) · [Linux VLNEXT handling, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/tty/n_tty.c#L1817-L1825) · [termios(3type) VLNEXT entry](https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man3type/termios.3type?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387#n637)
- **F-049.** TIOCPKT_IOCTL is a bare change signal that fires only when EXTPROC is set and carries no settings, and TIOCPKT(2const) documents neither it nor EXTPROC.
  - **Found.** 2026-12-17. **Layer.** Linux tty. **Component.** Linux 6.18 (packet mode).
  - **Class.** specification gap. **Property.** observability. **Status.** [confirmed](../paste/reports/linux-man-pages.md).
  - **Evidence.** [Check on the running kernel](../paste/evidence/linux-man-pages/check.py) · [Linux pty_set_termios, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/tty/pty.c#L242-L272) · [TIOCPKT(2const)](https://man7.org/linux/man-pages/man2/TIOCPKT.2const.html)
- **F-050.** termios(3type) says noncanonical mode does no input processing, but Linux still applies ISIG, IXON, carriage-return and newline mapping and ISTRIP.
  - **Found.** 2026-12-17. **Layer.** Linux tty. **Component.** Linux 6.18 (noncanonical mode).
  - **Class.** defect. **Property.** implementation. **Status.** [confirmed](../paste/reports/linux-man-pages.md).
  - **Evidence.** [Check on the running kernel](../paste/evidence/linux-man-pages/check.py) · [Linux receive path, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/tty/n_tty.c#L1806-L1845) · [termios(3type) noncanonical mode](https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git/tree/man/man3type/termios.3type?id=5196d0a232e39b64bb1d1f3a479cafcedef6a387#n804)
- **F-051.** A canonical line longer than 4,095 bytes arrives as its first 4,095 bytes plus the terminator, and the excess is dropped while the master's write succeeds.
  - **Found.** 2026-12-17. **Layer.** Linux tty. **Component.** Linux 6.18 (canonical mode).
  - **Class.** limitation. **Property.** delivery. **Status.** confirmed.
  - **Evidence.** [Linux canonical overflow, v6.18](https://github.com/torvalds/linux/blob/v6.18/drivers/tty/n_tty.c#L1704-L1714) · [termios(3)](https://man7.org/linux/man-pages/man3/termios.3.html)
- **F-052.** With the 6.2 restriction switch off, TIOCSTI returned EIO to every caller, including one with CAP_SYS_ADMIN, until 6.5; the manual's error list names only EPERM.
  - **Found.** 2026-12-17. **Layer.** Linux tty. **Component.** Linux 6.2 to 6.5 (TIOCSTI).
  - **Class.** defect. **Property.** implementation. **Status.** confirmed.
  - **Evidence.** [Linux 6.2 TIOCSTI](https://github.com/torvalds/linux/blob/v6.2/drivers/tty/tty_io.c#L2277-L2278) · [Linux 6.5 TIOCSTI](https://github.com/torvalds/linux/blob/v6.5/drivers/tty/tty_io.c#L2288) · [TIOCSTI(2const)](https://man7.org/linux/man-pages/man2/TIOCSTI.2const.html)
- **F-053.** A master write in remote mode goes back to the master and the slave reads nothing, so the records that pty(4) describes are never delivered.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** NetBSD 10.1 (TIOCREMOTE).
  - **Class.** defect. **Property.** implementation. **Status.** confirmed.
  - **Evidence.** [NetBSD ptcwrite, remote path](https://github.com/NetBSD/src/blob/8e7f3f97494542a36b7d6ab9d920051c591fb56e/sys/kern/tty_pty.c#L748-L781) · [NetBSD tty_pty.c revision 1.130](https://cvsweb.netbsd.org/bsdweb.cgi/src/sys/kern/tty_pty.c.diff?r1=1.129&r2=1.130)
- **F-054.** When the source buffer of a write faults partway, the record loses a byte or splits in two, and the write reports success or only EFAULT.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 (TIOCREMOTE).
  - **Class.** defect. **Property.** delivery. **Status.** confirmed.
  - **Evidence.** [OpenBSD ptcwrite, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L516-L543) · [OpenBSD sentinel test, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L315-L316)
- **F-055.** A read of exactly the record's length cannot be told from a partial read, FIONREAD counts the end marker and showed the next record in 23 of 40 trials, and an empty record reads as end-of-file.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 (TIOCREMOTE).
  - **Class.** specification gap. **Property.** observability. **Status.** confirmed.
  - **Evidence.** [OpenBSD ptsread, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L289-L319) · [pty(4), 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/share/man/man4/pty.4#L220-L238)
- **F-056.** poll and FIONREAD report nothing for a two-byte record when VMIN is 4, although read returns both bytes.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 (TIOCREMOTE).
  - **Class.** defect. **Property.** implementation. **Status.** confirmed.
  - **Evidence.** [OpenBSD ttnread, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty.c#L1208-L1221)
- **F-057.** Toggling remote mode, the reader leaving canonical mode, tcsetattr with TCSAFLUSH or tcflush on the input, a master-side flush, the last close of the slave and closing the master without CLOCAL each discard a pending record after the write reported success.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 (TIOCREMOTE).
  - **Class.** limitation. **Property.** delivery. **Status.** confirmed.
  - **Evidence.** [OpenBSD remote-mode ioctls, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L847-L853)
- **F-058.** A write longer than 8,191 bytes returns 8,191 with no error, so a loop that writes until done produces separate records.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 (TIOCREMOTE).
  - **Class.** specification gap. **Property.** delivery. **Status.** confirmed.
  - **Evidence.** [OpenBSD ptcwrite size limit, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L519-L522)
- **F-059.** A successor reader receives the unread rest of its predecessor's record, in every trial, so records give no recipient isolation.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 (TIOCREMOTE).
  - **Class.** limitation. **Property.** recipient continuity. **Status.** confirmed.
  - **Evidence.** [OpenBSD ptsread, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L289-L319)
- **F-060.** TIOCPKT_IOCTL reports settings only under external processing and only as a snapshot: three changes before one read give one packet, a read buffer under 45 bytes truncates the copy, and stop then start after a change leaves only START.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 and NetBSD 10.1 (packet mode).
  - **Class.** limitation. **Property.** observability. **Status.** confirmed.
  - **Evidence.** [OpenBSD ptcread, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L451-L463) · [NetBSD ptcread, 10.1](https://github.com/NetBSD/src/blob/8e7f3f97494542a36b7d6ab9d920051c591fb56e/sys/kern/tty_pty.c#L665-L683)
- **F-061.** The slave can switch on external processing with TIOCEXT although pty(4) says the master only, and setting EXTPROC through tcsetattr is silently ignored.
  - **Found.** 2026-12-17. **Layer.** BSD kernel. **Component.** OpenBSD 7.7 and NetBSD 10.1 (external processing).
  - **Class.** defect. **Property.** implementation. **Status.** confirmed.
  - **Evidence.** [OpenBSD TIOCEXT, 7.7](https://github.com/openbsd/src/blob/db0194835ccc17f119e47a372658b213d3ad6a97/sys/kern/tty_pty.c#L797-L817) · [NetBSD TIOCEXT, 10.1](https://github.com/NetBSD/src/blob/8e7f3f97494542a36b7d6ab9d920051c591fb56e/sys/kern/tty_pty.c#L1072-L1093)
- **F-062.** With ICANON and EXTPROC set, n_tty keeps only 4,096 bytes of a longer write without a newline and overwrites input it has already handed to the reader; after a full buffer is drained, clearing EXTPROC or toggling ICANON makes later reads return stale buffer contents repeatedly.
  - **Found.** 2026-12-17. **Layer.** Linux tty. **Component.** Linux v6.18 and v7.4-rc7 (n_tty, external processing).
  - **Class.** defect. **Property.** fidelity. **Status.** confirmed.
  - **Evidence.** [Patch and test summary](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/)
- **F-063.** A SIGINT that arrives after Readline has started reading a bracketed paste abandons the paste and leaves its unread rest to be read as typed input, so a later pasted line runs. On Linux, Bash 5.3 keeps reading the paste; on OpenBSD 7.7 it abandons it too, because the wait in rl_getc() fails with EINTR and rl_getc() then calls Bash's event hook. On NetBSD 10.1, Bash 5.3 ran the later line in 61 of 80 attempts stock and 80 of 80 with the rltty.c commit. Of 100 gdb-traced attempts on stock, the 96 that ran the line took the OpenBSD path; in 3 of the 4 that did not, the wait did not fail with EINTR, Readline handled SIGINT in rl_read_key(), which calls no event hook, and Bash 5.3 kept reading the paste. With NOFLSH set, by the rltty.c commit or stty noflsh, the wait failed with EINTR in all 98 traced attempts.
  - **Found.** 2026-12-21. **Layer.** Shell and line editor. **Component.** Bash devel fbf37032 and Readline devel dc3ab2d5; Bash 5.3 patch 20 on OpenBSD 7.7 and NetBSD 10.1.
  - **Class.** defect. **Property.** framing. **Status.** [confirmed](../paste/reports/readline-bash.md).
  - **Evidence.** [Bug 1, devel abandons a paste](../paste/evidence/2026-12-22-readline-noflsh.md#bug-1-devel-abandons-a-paste-it-is-reading-when-sigint-arrives) · [Devel rl_getc() post-processing](https://cgit.git.savannah.gnu.org/cgit/readline.git/tree/input.c?id=dc3ab2d52bdbccedfcbab44f252ab805f1532805#n862) · [OpenBSD 7.7](../paste/evidence/2026-12-14-conformance.md#openbsd-77) · [NetBSD 10.1](../paste/evidence/2026-12-14-conformance.md#netbsd-101)
- **F-064.** A ^C followed by more input in one write costs the next command its first character: Bash 5.3 loses it in the parser after the pending interrupt throws, and devel loses it in rl_getc() when Bash's event hook longjmps. Measured on Linux; on OpenBSD 7.7 and NetBSD 10.1 it did not occur in 3 attempts per build.
  - **Found.** 2026-12-21. **Layer.** Shell and line editor. **Component.** Bash 5.3 patch 20 and Bash devel fbf37032 (Readline).
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/readline-bash.md).
  - **Evidence.** [Bug 2, the lost character](../paste/evidence/2026-12-22-readline-noflsh.md#bug-2-c-followed-by-more-input-costs-the-next-command-its-first-character)
- **F-065.** A ^C followed by more input in one write costs the next command its first character: the read after the interrupt returns it, selfinsert() puts it in the line ZLE is aborting, and zleread() drops that line; Enter then runs the line as shown.
  - **Found.** 2026-12-22. **Layer.** Shell and line editor. **Component.** zsh 5.9 and master 9f2a94f1a.
  - **Class.** defect. **Property.** fidelity. **Status.** [confirmed](../paste/reports/zsh.md).
  - **Evidence.** [Text typed after ^C, across shell builds](../paste/evidence/2026-12-14-conformance.md#shell-builds) · [zsh master and the gdb trace](../paste/evidence/2026-12-14-conformance.md#zsh-master)
- **F-066.** Readline and ZLE turn each CR LF in a bracketed paste into two line breaks, so when Enter runs it, a backslash continuation ends early and its next line runs as a command of its own, and here-documents and quoted strings gain a blank line at each line ending.
  - **Found.** 2026-12-22. **Layer.** Shell and line editor. **Component.** Bash 5.3 patch 20 and Bash devel fbf37032 (Readline), zsh 5.9 (ZLE).
  - **Class.** defect. **Property.** interpretation. **Status.** confirmed.
  - **Evidence.** [A pasted CRLF once Enter runs it](../paste/evidence/2026-12-14-conformance.md#a-pasted-crlf-once-enter-runs-it) · [Line endings in the edit line](../paste/evidence/2026-12-14-conformance.md#the-line-editor-around-an-interrupt-line-endings-and-tty-settings)
- **F-067.** A clipboard CR LF reaches the pty as CR CR, with bracketed paste on or off, so a shell makes two line breaks of each one: a pasted continuation's next line runs as a command of its own, and here-documents and quoted strings gain blank lines.
  - **Found.** 2026-12-22. **Layer.** Terminal. **Component.** xterm 398-1, st 0.9.2-1 and rxvt-unicode 9.31-3+b2.
  - **Class.** defect. **Property.** fidelity. **Status.** confirmed.
  - **Evidence.** [Changes to tagged bytes](../paste/evidence/gui-terminals/results/matrix-2026-12-11/summary.md#changes-to-tagged-bytes) · [A pasted CRLF once Enter runs it](../paste/evidence/2026-12-14-conformance.md#a-pasted-crlf-once-enter-runs-it)

<!-- END TABLE: ledger -->

<!-- BEGIN TABLE: provenance -->

- **F-001**
  - **Earliest occurrence established.** Observed in Firefox Developer Edition 162.0b5 and pdfjs-dist 6.5.438; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [pdf.js #22718](https://github.com/mozilla/pdf.js/issues/22718) · [PR #22721](https://github.com/mozilla/pdf.js/pull/22721)
  - **Measured again.** No. The merged lookup is read from code; Firefox clipboard output with it is unverified.
  - **Found through.** the incident
- **F-002**
  - **Earliest occurrence established.** Observed on Poppler 26.01.0 and 26.12.90; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Poppler #1892](https://gitlab.freedesktop.org/poppler/poppler/-/work_items/1892) · [Poppler #191](https://gitlab.freedesktop.org/poppler/poppler/-/work_items/191)
  - **Measured again.** No.
  - **Found through.** F-001
- **F-003**
  - **Earliest occurrence established.** Observed on Ghostscript 10.08.1; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Bug 710206](https://bugs.ghostscript.com/show_bug.cgi?id=710206)
  - **Measured again.** Yes, with the attached patch applied.
  - **Found through.** F-001
- **F-004**
  - **Earliest occurrence established.** Observed on Ghostscript 10.08.1; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Bug 710207](https://bugs.ghostscript.com/show_bug.cgi?id=710207)
  - **Measured again.** Yes, with the attached patch applied.
  - **Found through.** F-003
- **F-005**
  - **Earliest occurrence established.** Observed on PyMuPDF 2.2; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [PyMuPDF #5350](https://github.com/pymupdf/PyMuPDF/issues/5350)
  - **Measured again.** Yes, with the flag cleared.
  - **Found through.** F-001
- **F-006**
  - **Earliest occurrence established.** Observed on MuPDF 1.27.0; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-005
- **F-007**
  - **Earliest occurrence established.** Observed on PDFium 159.0.8149.0; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Chromium 594838299](https://issues.chromium.org/issues/594838299) · [Chromium 42271103](https://issues.chromium.org/issues/42271103)
  - **Measured again.** No.
  - **Found through.** F-001
- **F-008**
  - **Earliest occurrence established.** Observed on newtxmath 1.754, released 2024-09-22; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [msharpe #7](https://github.com/LaTeX-Package-Repositories/msharpe/issues/7) · [LaTeX PR #2010](https://github.com/latex3/latex2e/pull/2010)
  - **Measured again.** No.
  - **Found through.** F-001
- **F-009**
  - **Earliest occurrence established.** Observed on WezTerm 20240203-110809-5046fc22, built 2024-02-03; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [WezTerm #8455](https://github.com/wezterm/wezterm/issues/8455)
  - **Measured again.** Yes, the 2026-12-11 captures read the delivered bytes directly.
  - **Found through.** the incident
- **F-010**
  - **Earliest occurrence established.** Observed on Bash 5.3.9; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** private correspondence
  - **Measured again.** Yes, with NOFLSH set the later line ran in none of the trials.
  - **Found through.** F-009
- **F-011**
  - **Earliest occurrence established.** Observed on zsh 5.9; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** private correspondence
  - **Measured again.** Yes, in a patched build.
  - **Found through.** F-010
- **F-012**
  - **Earliest occurrence established.** Observed on Zellij 0.45.1 and main 34193e275; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Zellij #6114](https://github.com/zellij-org/zellij/issues/6114) · [PR #6155](https://github.com/zellij-org/zellij/pull/6155)
  - **Measured again.** Yes, on main f5cd002b5 after #6155.
  - **Found through.** F-009
- **F-013**
  - **Earliest occurrence established.** Observed on tmux 3.6; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [tmux #6003](https://github.com/tmux/tmux/issues/6003) · [PR #6006](https://github.com/tmux/tmux/pull/6006)
  - **Measured again.** Yes, tmux master passes the signal cases.
  - **Found through.** F-012
- **F-014**
  - **Earliest occurrence established.** Observed on Bash 5.3.9 and zsh 5.9; the stream gives the tty no way to tell which program a paste was for.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes. Line-by-line delivery with two Linux /proc checks stopped later commands in the full-line cases, and the remainder of a partly read line still ran.
  - **Found through.** F-010
- **F-015**
  - **Earliest occurrence established.** Measured on the guards written here, Bash 5.3.9 and zsh 5.9.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes, the guards were measured in several configurations.
  - **Found through.** F-010
- **F-016**
  - **Earliest occurrence established.** Observed on xterm.js 6.0.0; master still forwards all three.
  - **Basis.** Observed on a release
  - **Upstream.** [xterm.js #6402](https://github.com/xtermjs/xterm.js/issues/6402) · [PR #5716](https://github.com/xtermjs/xterm.js/pull/5716)
  - **Measured again.** Yes, master's paste code was read; PR #5716 replaces only ESC.
  - **Found through.** F-009
- **F-017**
  - **Earliest occurrence established.** Read at commit 835eb274; not run.
  - **Basis.** Not traced
  - **Upstream.** [PR #193](https://github.com/coder/ghostty-web/pull/193) · private correspondence
  - **Measured again.** No.
  - **Found through.** F-009
- **F-018**
  - **Earliest occurrence established.** Observed on Alacritty 0.15.1-3 and master 3eb15387; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Alacritty #9131](https://github.com/alacritty/alacritty/issues/9131) · [PR #6729](https://github.com/alacritty/alacritty/pull/6729)
  - **Measured again.** Yes, end to end on master.
  - **Found through.** F-009
- **F-019**
  - **Earliest occurrence established.** Observed on st 0.9.2-1; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-009
- **F-020**
  - **Earliest occurrence established.** Observed on Xfce Terminal 1.1.4-1 and kitty 0.41.1; kitty 0.46.0 applies its paste actions to drops.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-009
- **F-021**
  - **Earliest occurrence established.** Read in the xterm snapshot fe8ad111; not run with a reassigned character.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-009
- **F-022**
  - **Earliest occurrence established.** Observed on main f5cd002b5; also on 34193e275 before #6155.
  - **Basis.** Observed on a development revision
  - **Upstream.** [PR #6155](https://github.com/zellij-org/zellij/pull/6155)
  - **Measured again.** Yes, eliask/zellij refuses such pastes.
  - **Found through.** F-012
- **F-023**
  - **Earliest occurrence established.** Observed on Zellij 0.45.1 and main f5cd002b5.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** Yes, eliask/zellij replaces invalid bytes with U+FFFD.
  - **Found through.** F-012
- **F-024**
  - **Earliest occurrence established.** Observed on main f5cd002b5.
  - **Basis.** Observed on a development revision
  - **Upstream.** [Zellij #5997](https://github.com/zellij-org/zellij/issues/5997)
  - **Measured again.** Yes, eliask/zellij drops the markers in the browser.
  - **Found through.** F-012
- **F-025**
  - **Earliest occurrence established.** Observed on main f5cd002b5.
  - **Basis.** Observed on a development revision
  - **Upstream.** —
  - **Measured again.** Yes, eliask/zellij keeps the paste out of other keys' raw bytes.
  - **Found through.** F-024
- **F-026**
  - **Earliest occurrence established.** Observed on main f5cd002b5.
  - **Basis.** Observed on a development revision
  - **Upstream.** —
  - **Measured again.** Yes, eliask/zellij recognizes the paste first.
  - **Found through.** F-012
- **F-027**
  - **Earliest occurrence established.** Introduced by #6155; observed on main f5cd002b5.
  - **Basis.** Observed on a development revision
  - **Upstream.** [PR #6155](https://github.com/zellij-org/zellij/pull/6155)
  - **Measured again.** Yes, eliask/zellij sends it to the pane.
  - **Found through.** F-012
- **F-028**
  - **Earliest occurrence established.** Observed on main f5cd002b5.
  - **Basis.** Observed on a development revision
  - **Upstream.** —
  - **Measured again.** Yes, eliask/zellij reports these cases.
  - **Found through.** F-012
- **F-029**
  - **Earliest occurrence established.** Observed on master b0b0698d and a2302ae0.
  - **Basis.** Observed on a development revision
  - **Upstream.** [PR #6029](https://github.com/tmux/tmux/pull/6029)
  - **Measured again.** Yes, the revised patch passes these probes.
  - **Found through.** F-013
- **F-030**
  - **Earliest occurrence established.** Observed on master b0b0698d.
  - **Basis.** Observed on a development revision
  - **Upstream.** —
  - **Measured again.** Yes, a fourth patch in the series refuses such pastes.
  - **Found through.** F-013
- **F-031**
  - **Earliest occurrence established.** Observed on the builds named.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes, a patch in the tmux series and eliask/zellij keep the paste with its pane.
  - **Found through.** F-014
- **F-032**
  - **Earliest occurrence established.** Observed on master b0b0698d.
  - **Basis.** Observed on a development revision
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-013
- **F-033**
  - **Earliest occurrence established.** Observed on master b0b0698d.
  - **Basis.** Observed on a development revision
  - **Upstream.** [PR #6029](https://github.com/tmux/tmux/pull/6029)
  - **Measured again.** Yes, an earlier version of the patch ended the paste itself and passed.
  - **Found through.** F-013
- **F-034**
  - **Earliest occurrence established.** Observed on Screen 5.0.3; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-012
- **F-035**
  - **Earliest occurrence established.** Observed on Screen 5.0.3; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-034
- **F-036**
  - **Earliest occurrence established.** Observed on dvtm 0.15; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-012
- **F-037**
  - **Earliest occurrence established.** Observed on herdr 0.9.5; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [herdr discussion #6461](https://github.com/herdrdev/herdr/discussions/6461)
  - **Measured again.** No.
  - **Found through.** F-012
- **F-038**
  - **Earliest occurrence established.** Observed on TUIOS 0.13.3; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [TUIOS discussion #3145](https://github.com/Gaurav-Gosain/tuios/discussions/3145)
  - **Measured again.** No. The maintainer's fixes on main are not yet re-measured.
  - **Found through.** F-012
- **F-039**
  - **Earliest occurrence established.** Observed on tmux master, Zellij main, herdr 0.9.5 and TUIOS 0.13.3.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes, eliask/zellij 08276e29a recognizes a marker split after ESC and a bracket; a split right after ESC still fails.
  - **Found through.** F-012
- **F-040**
  - **Earliest occurrence established.** Bracketed paste has had no framing that content cannot forge since xterm introduced it on 2002-08-24; this is a reading of the protocol, not a test of that release.
  - **Basis.** Read from the protocol
  - **Upstream.** [WezTerm #7784](https://github.com/wezterm/wezterm/issues/7784)
  - **Measured again.** Yes, every route fails in the suite.
  - **Found through.** F-024
- **F-041**
  - **Earliest occurrence established.** A consequence of bracketed paste as specified; not traced to a release.
  - **Basis.** Read from the protocol
  - **Upstream.** —
  - **Measured again.** Yes, in the timing cases.
  - **Found through.** F-033
- **F-042**
  - **Earliest occurrence established.** A consequence of writing pastes to a tty as bytes; not traced to a release.
  - **Basis.** Read from the protocol
  - **Upstream.** —
  - **Measured again.** Yes.
  - **Found through.** F-014
- **F-043**
  - **Earliest occurrence established.** Observed on the builds named; Zellij 0.45.1 and main differ.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes, the results cover Zellij 0.45.1 and main.
  - **Found through.** F-012
- **F-044**
  - **Earliest occurrence established.** Observed on kitty 0.41.1; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** [kitty #11116](https://github.com/kovidgoyal/kitty/issues/11116)
  - **Measured again.** No.
  - **Found through.** F-020
- **F-045**
  - **Earliest occurrence established.** Observed in a patched build of zsh 5.9.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes.
  - **Found through.** F-011
- **F-046**
  - **Earliest occurrence established.** Observed on stock zsh 5.9 and on master of 2026-12-16 and 2026-12-21; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No. The fix restores all five settings on zsh master 9f2a94f1a, but it is not an upstream change.
  - **Found through.** F-045
- **F-047**
  - **Earliest occurrence established.** Observed in a patched build of zsh 5.9.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Yes.
  - **Found through.** F-045
- **F-048**
  - **Earliest occurrence established.** Read in the v6.18 source; earlier versions not read.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** Partly. A first check on Linux 6.18 agrees, and the full measurement is still running.
  - **Found through.** F-042
- **F-049**
  - **Earliest occurrence established.** Read in the v6.18 source; earlier versions not read.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** No. The measurement on Linux is still running.
  - **Found through.** F-042
- **F-050**
  - **Earliest occurrence established.** Read in the v6.18 source; earlier versions not read.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** No. The measurement on Linux is still running.
  - **Found through.** F-042
- **F-051**
  - **Earliest occurrence established.** Read in the v6.18 source; the manual describes the same limit.
  - **Basis.** Not traced
  - **Upstream.** —
  - **Measured again.** No. The measurement on Linux is still running.
  - **Found through.** F-042
- **F-052**
  - **Earliest occurrence established.** Read in the v6.2, v6.5 and v6.18 sources.
  - **Basis.** Traced in source history
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-053**
  - **Earliest occurrence established.** Revision 1.130 of tty_pty.c, from 2011, put the data on the wrong queue, and it is unchanged in 10.1. The failure itself was run on 10.1 only.
  - **Basis.** Traced in source history
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-054**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-055**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-056**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-055
- **F-057**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-058**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-059**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-042
- **F-060**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7 and NetBSD 10.1; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-049
- **F-061**
  - **Earliest occurrence established.** Observed on OpenBSD 7.7 and NetBSD 10.1; earlier releases not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-060
- **F-062**
  - **Earliest occurrence established.** Observed on v6.18 and v7.4-rc7. The overwrite dates to fb5ef9e7da39 (2015), but older kernels were not run.
  - **Basis.** Observed on a release
  - **Upstream.** [Patch to the TTY maintainers](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/)
  - **Measured again.** Yes, in a patched v7.4-rc7 build.
  - **Found through.** F-051
- **F-063**
  - **Earliest occurrence established.** Observed on Bash devel of December 21, 2026 and Readline devel of December 11, 2026; Bash 5.3 patch 20 does not do it.
  - **Basis.** Observed on a development revision
  - **Upstream.** private correspondence
  - **Measured again.** No.
  - **Found through.** F-010
- **F-064**
  - **Earliest occurrence established.** Observed on Bash 5.3 patch 20 and on Bash devel of December 21, 2026; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** private correspondence
  - **Measured again.** Yes: with the input.c commit of the NOFLSH patch, devel kept the character; patched Bash 5.3 still lost it.
  - **Found through.** F-010
- **F-065**
  - **Earliest occurrence established.** Observed on zsh 5.9, stock and with NOFLSH set in ZLE's settings, and on master 9f2a94f1a; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-064
- **F-066**
  - **Earliest occurrence established.** Observed on Bash 5.3 patch 20, Bash devel of December 21, 2026 and zsh 5.9; older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-043
- **F-067**
  - **Earliest occurrence established.** Observed on xterm 398-1, st 0.9.2-1 and rxvt-unicode 9.31-3+b2 (Debian 13); older versions not run.
  - **Basis.** Observed on a release
  - **Upstream.** —
  - **Measured again.** No.
  - **Found through.** F-066

<!-- END TABLE: provenance -->

### Counts

Every finding has one class, so the class rows below add up to the number of findings.

<!-- BEGIN TABLE: aggregates -->

| Measure | Count | Findings |
| --- | --- | --- |
| Components investigated | 40 |  |
| Independent findings | 67 |  |
| Confirmed implementation defects (measured) | 49 |  |
| Defects read from source only | 2 | F-017, F-052 |
| Architectural limitations | 8 | F-014, F-015, F-021, F-047, F-051, F-057, F-059, F-060 |
| Specification gaps | 7 | F-040, F-041, F-042, F-043, F-049, F-055, F-058 |
| Trade-offs | 1 | F-045 |
| Public upstream reports we filed | 17 |  |
| Private threads with maintainers | 5 |  |
| Accepted corrections | 0 |  |
| Merged corrections, not yet released | 4 | F-001, F-012, F-013, F-038 |
| Released corrections | 0 |  |
| Findings a maintainer disputes or declined | 7 | F-005, F-007, F-011, F-018, F-030, F-033, F-045 |
| Oldest defect measured on a release | 2024-02-03 | F-009 |
| Oldest cause traced in source history | 2011 | F-053 |
| Systemic problems still open | 15 |  |

<!-- END TABLE: aggregates -->

<!-- BEGIN TABLE: layer-counts -->

| Layer | Components investigated | Findings | Defects | Limitations | Trade-offs | Specification gaps |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| PDF extraction | 10 | 8 | 8 | 0 | 0 | 0 |
| Terminal | 17 | 9 | 8 | 1 | 0 | 0 |
| Multiplexer | 6 | 24 | 20 | 0 | 0 | 4 |
| Shell and line editor | 2 | 11 | 7 | 3 | 1 | 0 |
| Linux tty | 1 | 6 | 4 | 1 | 0 | 1 |
| BSD kernel | 4 | 9 | 4 | 3 | 0 | 2 |

<!-- END TABLE: layer-counts -->

## How to reproduce findings

Each finding names a conformance case, a repository script, or the reason no executable check exists. Exact arguments and the build or route where each check shows the finding are in [the findings ledger](../paste/data/findings.toml).

<!-- BEGIN TABLE: repro-coverage -->

47 of the 67 findings have a check that reproduces them; the other 20 say why not yet.

| Check that reproduces it | Findings |
| --- | --- |
| Conformance case `byte-classes` | F-038 |
| Conformance case `canonical` | F-012, F-034 |
| Conformance case `completion-dead` | F-032, F-035 |
| Conformance case `completion-missing` | F-028, F-035 |
| Conformance case `completion-overflow` | F-028 |
| Conformance case `completion-partial` | F-028, F-032 |
| Conformance case `completion-sync` | F-028 |
| Conformance case `complexity` | F-037 |
| Conformance case `decoding` | F-026, F-029, F-038 |
| Conformance case `edit-line` | F-043 |
| Conformance case `edit-line-endings-run` | F-066 |
| Conformance case `flow` | F-012, F-034 |
| Conformance case `framing` | F-040 |
| Conformance case `framing-native` | F-034, F-036 |
| Conformance case `interrupt-residue` | F-064, F-065 |
| Conformance case `interrupt-typeahead` | F-045 |
| Conformance case `keybindings` | F-036 |
| Conformance case `lifecycle-detach` | F-031 |
| Conformance case `lifecycle-held` | F-012, F-029 |
| Conformance case `malformed` | F-023, F-037 |
| Conformance case `mux-bindings` | F-034 |
| Conformance case `om-canonical-overflow` | F-051 |
| Conformance case `om-successor` | F-059 |
| Conformance case `queue` | F-035 |
| Conformance case `recipient-focus` | F-031 |
| Conformance case `signals` | F-010, F-011, F-012, F-013, F-034, F-063 |
| Conformance case `split-points` | F-038, F-039 |
| Conformance case `terminal-state` | F-046 |
| Conformance case `termios` | F-022, F-030 |
| Conformance case `timing-ambiguity` | F-041 |
| Conformance case `timing-recovery` | F-033, F-041 |
| Conformance case `ui-answer` | F-012, F-029 |
| Conformance case `ui-cli-target` | F-027 |
| Conformance case `ui-menu` | F-029 |
| Conformance case `ui-popup` | F-012 |
| Conformance case `ui-submit` | F-029 |
| Conformance case `web-framing` | F-024 |
| Conformance case `web-malformed` | F-023 |
| Conformance case `web-mixed-frame` | F-025 |
| [`paste/evidence/alacritty-9131/repro-x11.sh`](../paste/evidence/alacritty-9131/repro-x11.sh) | F-018 |
| [`paste/evidence/ghostscript/check_txtwrite.py`](../paste/evidence/ghostscript/check_txtwrite.py) | F-003, F-004 |
| [`paste/evidence/gui-terminals/run-case.sh`](../paste/evidence/gui-terminals/run-case.sh) | F-009, F-018, F-019, F-020, F-067 |
| [`paste/evidence/linux-man-pages/check.py`](../paste/evidence/linux-man-pages/check.py) | F-048, F-049, F-050 |
| [`paste/evidence/readline-noflsh/netbsd-split-trace.py`](../paste/evidence/readline-noflsh/netbsd-split-trace.py) | F-063 |
| [`paste/evidence/readline-noflsh/openbsd-split-trace.py`](../paste/evidence/readline-noflsh/openbsd-split-trace.py) | F-063 |
| [`paste/evidence/readline-noflsh/signal-path.py`](../paste/evidence/readline-noflsh/signal-path.py) | F-063 |
| [`paste/evidence/recipient-bound/scripts/run_trials.py`](../paste/evidence/recipient-bound/scripts/run_trials.py) | F-014 |
| [`paste/evidence/xtermjs-e2e/e2e.mjs`](../paste/evidence/xtermjs-e2e/e2e.mjs) | F-016 |
| [`paste/evidence/zellij/zj.py`](../paste/evidence/zellij/zj.py) | F-012 |
| [`paste/evidence/zle-master/residue-path.py`](../paste/evidence/zle-master/residue-path.py) | F-065 |
| [`paste/evidence/zle-master/trials.py`](../paste/evidence/zle-master/trials.py) | F-046 |
| [`paste/evidence/zle-noflsh/trials.py`](../paste/evidence/zle-noflsh/trials.py) | F-045, F-046, F-047 |
| [`paste/tests/race-probes.py`](../paste/tests/race-probes.py) | F-015 |

| Finding with no check yet | Why |
| --- | --- |
| F-001 | Measured in Firefox Developer Edition 162.0b5 with pdfjs-dist 6.5.438; no script for it yet. |
| F-002 | Measured with Poppler 26.01.0 and 26.12.90; no script for it yet. |
| F-005 | Measured with PyMuPDF 2.2; no script for it yet. |
| F-006 | Measured with mutool from MuPDF 1.27.0; no script for it yet. |
| F-007 | Measured with PDFium 159.0.8149.0; no script for it yet. |
| F-008 | Read from the mappings in a PDF built with newtxmath 1.754; no script for it yet. |
| F-017 | Read in the ghostty-web source at 835eb274; not run. |
| F-021 | Read in the xterm 398 source; not run. |
| F-042 | A limit of the delivery model rather than one behaviour: no check can show which program consumed a paste. |
| F-044 | Needs kitty 0.41.1's interactive Sanitize and paste dialog, which no script drives yet. |
| F-052 | Read in the Linux 6.2 to 6.5 source; not run. |
| F-053 | The NetBSD 10.1 trial program is not published yet. |
| F-054 | The OpenBSD 7.7 trial program is not published yet. |
| F-055 | The OpenBSD 7.7 trial program is not published yet. |
| F-056 | The OpenBSD 7.7 trial program is not published yet. |
| F-057 | The OpenBSD 7.7 trial program is not published yet. |
| F-058 | The OpenBSD 7.7 trial program is not published yet. |
| F-060 | The OpenBSD 7.7 and NetBSD 10.1 trial programs are not published yet. |
| F-061 | The OpenBSD 7.7 and NetBSD 10.1 trial programs are not published yet. |
| F-062 | Reproduced by the test posted with the kernel patch, which the finding links. |

<!-- END TABLE: repro-coverage -->

## What each layer showed

### PDF extraction

A font code selects a drawing; it is not a Unicode value. When a PDF's Unicode table has gaps, an extractor can recover the text from the glyph names or show U+FFFD for what it cannot resolve. Several extractors return the raw code instead, and the codes for sized delimiters are control characters.

<details>
<summary>Results across extractors, and what each maintainer did</summary>

On the paper behind the incident, the printed `]` in equation (7) came out as `]`, U+0003, U+FFFD or `(cid:3)` depending on the extractor, and some extractors left it out. Poppler, PDFium, PyMuPDF and pdf.js 6.5.438 produced between 90 and 156 control characters from the whole paper; pypdf, Apache PDFBox and pdfminer.six produced none from glyph codes. With the two Ghostscript patches attached to the bug reports, Ghostscript produced none either. [Full table](../paste/comparisons/text-extraction.md#extracted-text)

- pdf.js merged its fix as PR #22721. The release in the table predates it, and nobody has yet checked that Firefox's clipboard output has changed. [pdf.js report](../paste/reports/pdfjs.md)
- LaTeX 2026-06-01 supplies the standard math-extension mappings for pdfLaTeX. The NewTX-specific names still need mappings in the package. [NewTX and LaTeX report](../paste/reports/newtxmath-latex.md)
- PyMuPDF kept its raw-code default for compatibility and closed the issue; a caller can clear one flag to get U+FFFD. [PyMuPDF report](../paste/reports/mupdf-pymupdf.md)
- PDFium's maintainer treats the report as a feature request and raised a possible API change. [PDFium report](../paste/reports/pdfium.md)
- Poppler has an open report with the missing mappings, and Ghostscript's two tested patches are attached to its bug reports. [Poppler report](../paste/reports/poppler.md) · [Ghostscript report](../paste/reports/ghostscript.md)

</details>

### Terminals

A terminal that filters a paste before writing it to the tty can stop the control from ever acting as a signal. Whether it does varies by terminal, by paste gesture and by whether the receiving program asked for bracketed paste.

<details>
<summary>What the maintainers said, and the earlier fixes</summary>

xterm began filtering pasted controls in 2013 and GNOME's terminal library in 2015, after a report that a pasted control could end a foreground command and leave text for the shell. Ghostty fixed the same problem in 1.3.0 as CVE-2026-26982. [Dated precedents](../paste/docs/prior-art.md#timeline)

Alacritty added Ctrl+C to its bracketed-paste filter in 0.12.0; a maintainer argued in 2023 for leaving ordinary pastes unfiltered. The quit and suspend characters still pass through on master, with a reproduction that makes Bash run the next line, and the issue was closed on 2026-12-16 without a change. [Alacritty report](../paste/reports/alacritty.md) · [Reproduction](../paste/evidence/alacritty-9131/README.md)

xterm.js merged a change that replaces ESC in bracketed paste, which protects the closing marker. It still forwards the three signal characters, and relayed to Bash it made a later line run in every valid attempt with U+0003. [xterm.js report](../paste/reports/xtermjs.md)

</details>

### Multiplexers

A multiplexer decides what a paste becomes in each pane. The suite measures each route against the same cases and keeps three rows that no route can pass without a change to bracketed paste itself.

<details>
<summary>Zellij and tmux: what was merged, what is still open, and the maintainers' positions</summary>

Zellij's #6155 sends every paste through one filter on main, which fixed the signal, erase and flow-control characters and pastes into held and floating panes. It left a remapped interrupt character, invalid UTF-8, the web client, reports decoded before the paste is recognized, command-line pastes and exit statuses. The integrity fork fixes each of those gaps. [Zellij report](../paste/reports/zellij.md)

tmux master escapes controls in pastes from the outer terminal, which came from the maintainer's own change in place of our first pull request. Our revised PR #6029 covers prompts, menus, dead panes and terminal replies. After the maintainer's review we dropped the paste timer and the generated end marker, because his view is that applications must handle a missing end marker. Reading the pane's termios to refuse remapped signal characters is a question for him first. [tmux report](../paste/reports/tmux.md) · [Stage-by-stage results](../paste/evidence/2026-12-15-tmux-stages.md)

GNU Screen, dvtm and herdr pass pasted signal characters to the pane's tty; TUIOS filters them, and its maintainer has since fixed several of the input-path failures we reported. [Conformance results](../paste/evidence/2026-12-14-conformance.md#routes)

</details>

### Shells and line editors

The tty follows the settings the reader installed, so which pasted controls raise a signal depends on the shell. Bash leaves Ctrl+C, Ctrl+backslash and Ctrl+Z set while editing; zsh's line editor turns the last two off.

<details>
<summary>The NOFLSH change in zsh: three results, and why it is not proposed</summary>

Setting NOFLSH in ZLE's editing settings looked like a one-line fix. Under the original test it was: at the prompt, a later line ran in every trial in stock zsh with the interrupt arriving while the opening marker was unread, and in none with the change, including when the paste arrived as two writes. [At the prompt](../paste/evidence/2026-12-16-zle-noflsh.md#at-the-prompt)

The first objection was that a command such as `sleep` must still discard a line typed ahead of Ctrl+C. It does, because zsh restores its own settings before running a command, so the change was compatible with that objection. [During a command](../paste/evidence/2026-12-16-zle-noflsh.md#during-a-command)

Taking the objection further showed a real cost. ZLE's settings stay in force while it runs widgets, completion functions, hooks and scheduled events, and in those a line typed ahead of Ctrl+C now survives and runs. The same testing exposed a leak already present in stock zsh 5.9: a widget that calls `zle -I` after a message or a warning copies ZLE's settings into the ones restored for commands, which is why Ctrl+Z stops working there. The tty also still removes the Ctrl+C byte before ZLE reads it, so a forged end marker built around it still ends a paste early. One zsh maintainer considered the trade-off already known; another then asked to continue on zsh-workers, with the `zle -I` leak as a separate report. The report no longer recommends the change unconditionally. [zsh report](../paste/reports/zsh.md) · [While ZLE runs code](../paste/evidence/2026-12-16-zle-noflsh.md#while-zle-runs-code)

</details>

<details>
<summary>Local guards for Bash and zsh</summary>

A guard that keeps NOFLSH on and drains queued input after an interrupt brought the later-line count to none in the short-paste trials at the prompt and into `cat`. It does not cover a late write that outlasts the drain, a paste that arrives as a command ends, or a reader that exits normally and leaves the rest of the paste for the shell. The zsh default guard leaves a gap as a command ends, and a drain discards keys typed during it. [Bash guard](../paste/mitigations/bash/README.md) · [zsh guard](../paste/mitigations/zsh/README.md) · [Guard results](../paste/evidence/2026-12-10-default-guard.md)

</details>

### The kernel tty

The tty is where a pasted U+0003 turns into an interrupt, so it is also where a better primitive would have to live. We read the code of five systems and ran the two that have records. None of the BSD defects below has been reported to its project yet. The Linux entries come from reading the 6.18 source; [check.py](../paste/evidence/linux-man-pages/check.py) confirms F-048 to F-050 on a 7.4-rc7 kernel, and [What the kernel could do](what-the-kernel-could-do.md) gives the Linux measurements of paste delivery.

<details>
<summary>Linux 6.18: what the source says</summary>

- An interrupt flush discards only what the line discipline already holds, and the rest of the same write keeps arriving afterwards. That is how a later line can run after U+0003.
- termios(3) says `VLNEXT` is recognized when `IEXTEN` is set. Linux also requires canonical mode, while OpenBSD, FreeBSD and XNU need only `IEXTEN`. A check on 7.4-rc7 agrees. F-048
- Packet mode reports flushes, output stop and start, and whether flow control is in effect. With `EXTPROC` set it also reports that the slave's settings were written, without the settings, and TIOCPKT(2const) documents neither. It reports nothing about window size, the foreground group or other settings changes. F-049
- termios(3) says noncanonical mode does no input processing, but the code still applies `ISIG`, `IXON`, carriage-return and newline mapping, and `ISTRIP`. F-050
- A canonical line longer than 4,095 bytes arrives cut, with no error to the writer. F-051
- `TIOCSTI` injects a byte that goes through the same path as typed input with no mark of its origin. Between 6.2 and 6.5 its restriction switch gave `EIO` to every caller. F-052

</details>

<details>
<summary>OpenBSD 7.7 and NetBSD 10.1: what the measurements showed</summary>

**NetBSD 10.1.** Every remote-mode write came back on the master, and the slave read zero bytes, in every trial. A write over 1,024 bytes filled the master's read-back queue and the slave saw nothing at all. The cause is revision 1.130 of `tty_pty.c` from 2011, which puts the data on the slave's output queue, and it is still current. Everything outside remote mode matched OpenBSD. F-053

**OpenBSD 7.7, what held.** One write gave one record, byte-exact, for every content tried, including embedded NULs and every control character. A second write waited or got `EAGAIN` while a record was unread, and no read ever returned parts of two writes. F-054 to F-059 are the ways it still breaks.

**OpenBSD 7.7, what broke.**
- A write whose source buffer faults after one or two 100-byte chunks delivers a record whose last copied byte was eaten. When the page has to be read from disk, the write returns success and the reader gets two records with one byte missing, in 37 of 40 trials. F-054
- Only a short read marks the end of a record, `FIONREAD` counts the end marker and showed the next record in 23 of 40 trials, and an empty record reads as end-of-file. F-055
- Readiness follows the reader's `VMIN`, which `read` ignores. F-056
- Six ordinary operations discard a pending record after the writer was told it succeeded. F-057
- A record holds at most 8,191 bytes. F-058
- A successor reader received the remaining seven bytes of a ten-byte record in every trial. F-059
- After the master closes, a blocking remote-mode read never returned end-of-file in three trials.

**Packet mode, identical on both systems.** Without external processing the master learns about flushes and flow control only. With it, the settings arrive as a snapshot taken at read time, so changes coalesce, a small read buffer truncates them, and stop then start can hide a change. F-060, F-061

</details>

<details>
<summary>How the search for a better primitive went</summary>

Reading the code first corrected three assumptions. Only OpenBSD 7.7 had a working `TIOCREMOTE`, since Linux, FreeBSD and XNU have no remote mode. The NetBSD 10.1 source put remote data on the wrong queue, so the first BSD comparison had to be OpenBSD, with NetBSD run once as a check; that run confirmed the prediction. Linux packet mode proved to be a change signal and not a log of settings.

The run then tested each way records could fail. Accepted records merging into one did not happen in any trial. Records becoming indistinguishable after partial reads did: an exact-length read is ambiguous and a successor continues its predecessor's record. Content lost with no detectable result also did, under a faulting buffer and under six ordinary operations. The finding is a result without a patch: records are worth using for framing and literal delivery, with a cap, a resident source buffer and a separate channel for discards, and they leave recipient continuity where it was.

</details>

### Limits of the interface

Filtering, restoring settings and draining queues each prevent some failures and none makes a paste reach only the program it was meant for. A terminal that removes every control character still sends the UTF-8 bytes for a letter that the tty, under `stty istrip`, turns into Ctrl+C. A shell and a multiplexer also count the width of an emoji sequence differently, so the screen can show a different command from the one the shell runs. [Limits of local integrity](limits-of-local-integrity.md) · [Edit-line results](../paste/evidence/2026-12-15-edit-line.md)

Whether Linux should add a facility to its terminal layer for any of this: [What the kernel could do](what-the-kernel-could-do.md).

## What was adopted, and what is not

The states below come from the status column of the ledger. A reason is shown where the sources give one.

<!-- BEGIN TABLE: adoption -->

- **F-001**
  - **State.** Merged upstream
  - **Component.** pdf.js development revision c1e4e22a; Firefox Developer Edition 162.0b5 (pdf.js 7.0.182)
  - **Why, or what is left.** Release 6.5.438 predates the merge, and Firefox clipboard output with the merged lookup is unverified.
- **F-012**
  - **State.** Merged upstream
  - **Component.** Zellij 0.45.1 and upstream main 34193e275, before #6155
  - **Why, or what is left.** Main has the change; the current release, Zellij 0.45.1, does not.
- **F-013**
  - **State.** Merged upstream
  - **Component.** tmux 3.6
  - **Why, or what is left.** tmux master has the change; the 3.6 release does not.
- **F-038**
  - **State.** Merged upstream
  - **Component.** TUIOS 0.13.3
  - **Why, or what is left.** The maintainer fixed the input path on main; the fixes are not yet measured here.
- **F-005**
  - **State.** Declined or disputed
  - **Component.** PyMuPDF 2.2 (MuPDF 1.28.6)
  - **Why, or what is left.** PyMuPDF kept the raw-code default for compatibility and closed the issue; callers can clear the flag.
- **F-007**
  - **State.** Declined or disputed
  - **Component.** PDFium 159.0.8149.0
  - **Why, or what is left.** The maintainer treats the report as a feature request and raised a possible API change; an earlier issue for printable raw codes closed as working as intended.
- **F-011**
  - **State.** Declined or disputed
  - **Component.** zsh 5.9 (ZLE)
  - **Why, or what is left.** The zsh maintainers consider the trade-off of the NOFLSH change already known and are not pursuing it.
- **F-018**
  - **State.** Declined or disputed
  - **Component.** Alacritty 0.15.1-3 and master 3eb15387
  - **Why, or what is left.** The issue was closed on 2026-12-16 without a change; in #7328 a maintainer argued for leaving ordinary pastes unfiltered.
- **F-030**
  - **State.** Declined or disputed
  - **Component.** tmux master b0b0698d
  - **Why, or what is left.** The fix needs tmux to read the pane's termios, which the maintainer has argued against.
- **F-033**
  - **State.** Declined or disputed
  - **Component.** tmux master b0b0698d
  - **Why, or what is left.** The maintainer's view is that applications must handle a missing or unexpected end marker, which can happen without tmux too.
- **F-045**
  - **State.** Declined or disputed
  - **Component.** zsh 5.9 with NOFLSH set in ZLE's settings
  - **Why, or what is left.** The maintainers consider the trade-off known and are not pursuing the change.
- **F-008**
  - **State.** Reported, pending
  - **Component.** newtxmath 1.754 (2024-09-22)
  - **Why, or what is left.** The standard math-extension names shipped for pdfLaTeX in LaTeX 2026-06-01; the NewTX-specific names still need package mappings.
- **F-017**
  - **State.** Reported, pending
  - **Component.** ghostty-web 835eb274
  - **Why, or what is left.** PR #193 is open.
- **F-053**
  - **State.** Not yet reported
  - **Component.** NetBSD 10.1 (TIOCREMOTE)
  - **Why, or what is left.** A one-word change in the remote path of ptcwrite, from t_outq to t_canq, is the candidate fix.
- **F-057**
  - **State.** Not yet reported
  - **Component.** OpenBSD 7.7 (TIOCREMOTE)
  - **Why, or what is left.** Packet mode reports none of these except a flush of both queues.
- **F-059**
  - **State.** Not yet reported
  - **Component.** OpenBSD 7.7 (TIOCREMOTE)
  - **Why, or what is left.** A record is a unit of framing and literal delivery, not of recipient.
- **F-014**
  - **State.** No upstream report linked
  - **Component.** Bash 5.3.9 and zsh 5.9, with cat and head
  - **Why, or what is left.** Nothing in the byte stream identifies the intended reader, and no macOS equivalent of the Linux checks was found.
- **F-015**
  - **State.** No upstream report linked
  - **Component.** Bash and zsh paste guards in this repository
  - **Why, or what is left.** A shell-side guard sees only the byte stream, so it cannot tell a late tail from new typing.
- **F-021**
  - **State.** No upstream report linked
  - **Component.** xterm 398-1
  - **Why, or what is left.** A terminal that filters before the tty write cannot see the assignments of a remote session or a pane.
- **F-031**
  - **State.** No upstream report linked
  - **Component.** tmux master b0b0698d, Zellij main f5cd002b5 and GNU Screen 5.0.3
  - **Why, or what is left.** The tmux patch for this is being reworked on the revised first patch.
- **F-040**
  - **State.** No upstream report linked
  - **Component.** every route measured
  - **Why, or what is left.** Fixing it takes framing the content cannot forge, such as a length prefix or a per-session nonce in the markers.
- **F-041**
  - **State.** No upstream report linked
  - **Component.** every route measured
  - **Why, or what is left.** Closing the gap for every tail needs the sender to declare the paste's length up front or send a heartbeat.
- **F-042**
  - **State.** No upstream report linked
  - **Component.** every route measured
  - **Why, or what is left.** Binding a paste to a program needs the reader to identify itself, for example by acknowledging the paste start.
- **F-043**
  - **State.** No upstream report linked
  - **Component.** tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS with Bash 5.3.9 and zsh 5.9
  - **Why, or what is left.** Mode 2027 and kitty's OSC 66 let an application agree widths with the terminal, but neither shell asks for either.
- **F-047**
  - **State.** No upstream report linked
  - **Component.** zsh 5.9 with NOFLSH set in ZLE's settings
  - **Why, or what is left.** The tty acts on the byte before any user-space program sees it.
- **F-002, F-003, F-004, F-009, F-010, F-016, F-029, F-037, F-044, F-062, F-063, F-064**
  - **State.** Reported, pending
- **F-054, F-055, F-056, F-058, F-060, F-061, F-065, F-066, F-067**
  - **State.** Not yet reported
- **F-006, F-019, F-020, F-022, F-023, F-024, F-025, F-026, F-027, F-028, F-032, F-034, F-035, F-036, F-039, F-046, F-048, F-049, F-050, F-051, F-052**
  - **State.** No upstream report linked

<!-- END TABLE: adoption -->

## Timeline of upstream events

Each row is a report, reply or change on a public tracker or in a release, with a link to it, a result published in this repository, or a private message with its date and no link. Findings without a row here have no dated upstream event we can link. The longer history of paste safety, from xterm in 2002 onward, is in [A history of terminal paste safety](../paste/docs/prior-art.md).

<!-- BEGIN TABLE: timeline -->

| Date | Event | Finding |
| --- | --- | --- |
| 2026-02-17 | xterm.js merges PR #5716, which replaces ESC with a visible symbol in bracketed paste; it leaves the three signal characters. · [xterm.js commit](https://github.com/xtermjs/xterm.js/commit/0b6220e5ea00f429e5fb991922d4ae2c0a2aea10) | F-016 |
| 2026-06-01 | LaTeX 2026-06-01 ships the standard math-extension Unicode mappings for pdfLaTeX (LaTeX PR #2010). · [LaTeX News 43](https://www.latex-project.org/news/latex2e-news/ltnews43.pdf) | F-008 |
| 2026-12-09 | Reported to pdf.js as #22718, with the trace from font code 3 to U+0003. · [pdf.js #22718](https://github.com/mozilla/pdf.js/issues/22718) | F-001 |
| 2026-12-09 | Reported to Poppler as #1892, with a comment on the broader issue #191. · [Poppler #1892](https://gitlab.freedesktop.org/poppler/poppler/-/work_items/1892) | F-002 |
| 2026-12-09 | Reported to Ghostscript as bug 710206. · [Ghostscript bug 710206](https://bugs.ghostscript.com/show_bug.cgi?id=710206) | F-003 |
| 2026-12-09 | Reported to Ghostscript as bug 710207. · [Ghostscript bug 710207](https://bugs.ghostscript.com/show_bug.cgi?id=710207) | F-004 |
| 2026-12-09 | Reported to PyMuPDF as #5350. · [PyMuPDF #5350](https://github.com/pymupdf/PyMuPDF/issues/5350) | F-005 |
| 2026-12-09 | Reported to the newtxmath maintainer as msharpe #7. · [msharpe #7](https://github.com/LaTeX-Package-Repositories/msharpe/issues/7) | F-008 |
| 2026-12-09 | Reported to WezTerm as #8455. · [wezterm #8455](https://github.com/wezterm/wezterm/issues/8455) | F-009 |
| 2026-12-09 | Reported to Zellij as #6114. · [zellij #6114](https://github.com/zellij-org/zellij/issues/6114) | F-012 |
| 2026-12-10 | pdf.js merges PR #22721, the fix for #22718. · [pdf.js #22721](https://github.com/mozilla/pdf.js/pull/22721) | F-001 |
| 2026-12-11 | Reported to tmux as #6003, with a patch in PR #6006. · [tmux #6003](https://github.com/tmux/tmux/issues/6003) | F-013 |
| 2026-12-11 | Reported to xterm.js as #6402. · [xterm.js #6402](https://github.com/xtermjs/xterm.js/issues/6402) | F-016 |
| 2026-12-14 | Zellij merges PR #6155, closing #6114; a pasted Ctrl+C no longer interrupts the program reading the paste. · [zellij #6155](https://github.com/zellij-org/zellij/pull/6155) | F-012 |
| 2026-12-14 | tmux commits 44854257 for #6006: keys inside a bracketed paste are marked, so control characters are escaped before they are written to a pane. · [tmux commit](https://github.com/tmux/tmux/commit/448542579c30bcb18c1561f3e3afb4374322436e) | F-013 |
| 2026-12-15 | Reported to Alacritty as #9131. · [alacritty #9131](https://github.com/alacritty/alacritty/issues/9131) | F-018 |
| 2026-12-15 | Results shared with herdr as discussion #6461. · [herdr #6461](https://github.com/herdrdev/herdr/discussions/6461) | F-037 |
| 2026-12-15 | Results shared with TUIOS as discussion #3145. · [tuios #3145](https://github.com/Gaurav-Gosain/tuios/discussions/3145) | F-038 |
| 2026-12-15 | Reported to kitty as #11116. · [kitty #11116](https://github.com/kovidgoyal/kitty/issues/11116) | F-044 |
| 2026-12-16 | Private correspondence with the Bash maintainer. · private correspondence, no public record | F-010 |
| 2026-12-16 | Private correspondence with the zsh maintainers begins. · private correspondence, no public record | F-011 |
| 2026-12-16 | Private correspondence with the ghostty-web maintainers. · private correspondence, no public record | F-017 |
| 2026-12-16 | The reproduction on master is posted and Alacritty closes #9131 without a change. · [alacritty #9131](https://github.com/alacritty/alacritty/issues/9131) | F-018 |
| 2026-12-16 | tmux PR #6029 opened; after the maintainer's review the description is revised, the paste timer and generated sequences are removed, and the remaining failures are left for separate PRs. · [tmux #6029](https://github.com/tmux/tmux/pull/6029) | F-029 |
| 2026-12-16 | The TUIOS maintainer fixes the input path on main in 889e7cf, 399ab16 and 3c1a805. · [tuios #3145](https://github.com/Gaurav-Gosain/tuios/discussions/3145) | F-038 |
| 2026-12-17 | Private correspondence with the zsh maintainers continues. · private correspondence, no public record | F-011 |
| 2026-12-18 | The pasted ^C case and a NOFLSH prototype move to zsh-workers, asking how the maintainers would address it. · [zsh-workers 2026/1222](https://www.zsh.org/mla/workers/2026/msg01222.html) | F-011 |
| 2026-12-18 | A fix for the zle -I settings leak is posted to zsh-workers. · [zsh-workers 2026/1221](https://www.zsh.org/mla/workers/2026/msg01221.html) | F-046 |
| 2026-12-18 | A fix is sent to the TTY maintainers, linux-serial and stable: tty: n_tty: Prevent input loss and stale reads with EXTPROC. · [Linux patch](https://lore.kernel.org/all/20261218000214.3642672-1-elias.kunnas@gmail.com/) | F-062 |
| 2026-12-19 | The literal-insertion prototype, built to test the model of it, refused 1,403 of 5,130 held pastes the model said would be delivered, and when it accepted a paste the model named the program's outcome wrongly in 83 of 3,902 cells. · [Prototype results](../paste/evidence/kernel-tty/prototype/README.md) | F-051 |
| 2026-12-22 | The NOFLSH patch, built and measured on Bash 5.3 and devel, goes to the Bash maintainer in private correspondence. · private correspondence, no public record | F-010 |
| 2026-12-22 | Reported to the Bash maintainer in private correspondence, with the gdb paths and the devel changelog entries behind them. · private correspondence, no public record | F-063 |
| 2026-12-22 | Reported to the Bash maintainer in private correspondence, with the parser trace for 5.3. · private correspondence, no public record | F-064 |

<!-- END TABLE: timeline -->
