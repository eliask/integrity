# From a PDF to the kernel

How copying a mathematical formula led to an investigation across the computing stack.

A printed `]` copied from an arXiv PDF in Firefox arrived on the clipboard as U+0003, the character a terminal reads as Ctrl+C. Pasted into `cat >> file`, it interrupted `cat`, and the shell ran the lines after it as commands. Finding out why took us through PDF text extractors, terminals, terminal multiplexers, shells and their line editors, and the kernel's terminal device. Each layer held part of the answer, and each answer raised the next question. Every finding is listed below with its evidence and where it stands upstream. [The incident](../paste/cases/pdf-to-terminal.md) · [What a paste must guarantee](../paste/docs/model.md)

<!-- BEGIN TABLE: findings-summary -->

This page lists 47 findings in 35 components: PDF extraction 8, Terminal 8, Multiplexer 24, Shell and line editor 7.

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

## Everything found, in order

Each row is one observable discrepancy. **Found** is the date it was first recorded in this repository or reported. The second table gives, for the same rows, the earliest occurrence we established and on what basis, the upstream trackers, whether the behaviour was measured again after an upstream change, and the finding that led to it. A dash means no upstream report is linked from this repository.

- **Class.** A *defect* is behaviour that does not do what its own documentation or evident purpose says. A *limitation* is a boundary of what a layer can do alone. A *trade-off* is a change that fixes one problem and costs another. A *specification gap* is something the specification leaves undefined, so correct implementations disagree.
- **Property.** *Interpretation*: data is acted on as control. *Framing*: the start or end of a paste is lost or forged. *Recipient continuity*: a paste reaches a program other than the intended one. *Fidelity*: the text arrives changed. *Implementation*: the component does not do what it documents. *Delivery*: data is lost while success is reported. *Observability*: the receiver cannot tell. *State lifetime*: a setting or mode outlives the operation it belongs to. *Interoperability*: layers disagree about the same thing.
- **Status.** *Confirmed*: measured here, with no upstream change yet. *Disputed*: a maintainer declined it or does not treat it as a defect. *Accepted*: a maintainer agreed to change it. *Merged*: the change is in upstream's main branch but not in a release we measured. *Released*: the change is in a release. The status links to the component report where one exists.

<!-- BEGIN TABLE: ledger -->

| ID | Found | Layer | Component | Finding | Class | Property | Status | Evidence |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| F-001 | 2026-12-09 | PDF extraction | pdf.js development revision c1e4e22a; Firefox Developer Edition 162.0b5 (pdf.js 7.0.182) | A Type 1 font whose Unicode map has any entries skips the built-in glyph names, so a printed bracket copies as the raw font code, U+0003. | defect | fidelity | [merged](../paste/reports/pdfjs.md) | [Incident, from the bracket to U+0003](../paste/cases/pdf-to-terminal.md#from--on-the-page-to-u0003-on-the-clipboard) · [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text) |
| F-002 | 2026-12-09 | PDF extraction | Poppler 26.01.0 and 26.12.90 (pdftotext) | Sixteen TeX sized-delimiter glyph names are missing from the name table, so pdftotext emits raw font codes as control characters and drops the first parenthesis. | defect | fidelity | [confirmed](../paste/reports/poppler.md) | [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text) |
| F-003 | 2026-12-09 | PDF extraction | Ghostscript 10.08.1 (txtwrite) | Unmapped TeX delimiters are written as raw font codes: control characters, including NUL, in text output and invalid character references in XML output. | defect | fidelity | [confirmed](../paste/reports/ghostscript.md) | [Patch test](../paste/evidence/ghostscript/2026-12-10-patch-test.md#bug-710206--tex-delimiters) |
| F-004 | 2026-12-09 | PDF extraction | Ghostscript 10.08.1 (txtwrite) | Characters above U+FFFF are written as invalid UTF-8 in TextFormat 3 and as invalid XML references in formats 0 and 1. | defect | fidelity | [confirmed](../paste/reports/ghostscript.md) | [Patch test](../paste/evidence/ghostscript/2026-12-10-patch-test.md#bug-710207--supplementary-unicode-characters) |
| F-005 | 2026-12-09 | PDF extraction | PyMuPDF 2.2 (MuPDF 1.28.6) | The default get_text() returns raw font codes, including U+0000, for glyphs without a Unicode mapping. | defect | fidelity | [disputed](../paste/reports/mupdf-pymupdf.md) | [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text) |
| F-006 | 2026-12-09 | PDF extraction | MuPDF 1.27.0 (mutool) | With the raw-code option, mutool writes code 0 as the bytes C0 80, an invalid overlong encoding of U+0000. | defect | fidelity | [confirmed](../paste/reports/mupdf-pymupdf.md) | [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text) |
| F-007 | 2026-12-09 | PDF extraction | PDFium 159.0.8149.0 | Page text includes seven of the ten unresolved delimiter codes as controls and drops the other three, so both brackets in equation (7) vanish. | defect | fidelity | [disputed](../paste/reports/pdfium.md) | [Extraction comparison](../paste/comparisons/text-extraction.md#extracted-text) |
| F-008 | 2026-12-09 | PDF extraction | newtxmath 1.754 (2024-09-22) | NewTX math glyph names, including barex, bardblex, wide hats and tildes, have no Unicode mapping in the PDF, so extractors fall back to raw font codes. | defect | fidelity | [confirmed](../paste/reports/newtxmath-latex.md) | [NewTX and LaTeX report](../paste/reports/newtxmath-latex.md) |
| F-009 | 2026-12-09 | Terminal | WezTerm 20240203-110809-5046fc22 and main b3ad8bfe | An ordinary paste forwards U+0003, U+001C and U+001A unchanged, with bracketed paste on or off. | defect | interpretation | [confirmed](../paste/reports/wezterm.md) | [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) · [Incident](../paste/cases/pdf-to-terminal.md#from-cat-back-to-bash) |
| F-010 | 2026-12-10 | Shell and line editor | Bash 5.3.9 (Readline) | A pasted U+0003, U+001C or U+001A makes the tty discard the unread opening paste marker, so Bash treats the rest of the paste as typing and runs later lines. | defect | framing | [confirmed](../paste/reports/readline-bash.md) | [Which controls run the later line](../paste/evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line) |
| F-011 | 2026-12-10 | Shell and line editor | zsh 5.9 (ZLE) | A pasted U+0003 makes the tty discard the opening paste marker before ZLE reads it, so later lines run; ZLE turns quit and suspend off while editing, so those two do not. | defect | framing | [disputed](../paste/reports/zsh.md) | [Which controls run the later line](../paste/evidence/2026-12-10-guards.md#which-control-characters-run-the-later-line) · [NOFLSH in ZLE](../paste/evidence/2026-12-16-zle-noflsh.md) · [NOFLSH and a typeahead scan on master](../paste/evidence/2026-12-17-zle-master.md#b-typed-ahead-input-after-an-interrupt) · [Terminal paste shortcuts into zsh](../paste/evidence/2026-12-17-real-terminal-zsh.md) |
| F-012 | 2026-12-10 | Multiplexer | Zellij 0.45.1 and upstream main 34193e275, before #6155 | Pasted interrupt, quit, suspend, end-of-input, erase and flow-control characters reach the pane's tty as typed, and a pasted Ctrl+C also closed floating panes, answered prompts and reran held panes. | defect | interpretation | [merged](../paste/reports/zellij.md) | [Which pastes ran a later line](../paste/evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line) · [Before and after #6155](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) |
| F-013 | 2026-12-10 | Multiplexer | tmux 3.6 | A bracketed paste from the outer terminal reaches the pane with U+0003, U+001C and U+001A intact. | defect | interpretation | [merged](../paste/reports/tmux.md) | [tmux by stage](../paste/evidence/2026-12-14-conformance.md#tmux-stage-by-stage) |
| F-014 | 2026-12-10 | Shell and line editor | Bash 5.3.9 and zsh 5.9, with cat and head | When the program reading a paste exits normally, the rest of the paste reaches the shell and runs, in every trial. | limitation | recipient continuity | confirmed | [When the program ends without a signal](../paste/evidence/2026-12-10-guard-configurations.md#when-the-program-ends-without-a-signal) · [Holding a paste for the foreground job](../paste/evidence/2026-12-11-recipient-bound.md#what-reached-the-next-reader) |
| F-015 | 2026-12-10 | Shell and line editor | Bash and zsh paste guards in this repository | A local guard cannot stop a late part of a paste: a delayed write outlasts the drain, the default zsh guard has a gap as a command ends, and a drain discards typed keys. | limitation | state lifetime | confirmed | [Guard results](../paste/evidence/2026-12-10-default-guard.md) · [Timing limits](../paste/evidence/2026-12-10-races.md) |
| F-016 | 2026-12-10 | Terminal | xterm.js 6.0.0 and master 196f7bca | Pasted U+0003, U+001C and U+001A pass through with bracketed paste on or off, and a later line ran in every valid attempt with U+0003 relayed to Bash. | defect | interpretation | [confirmed](../paste/reports/xtermjs.md) | [Browser to Bash](../paste/evidence/xtermjs-e2e/README.md#bash-behind-xtermjs) |
| F-017 | 2026-12-10 | Terminal | ghostty-web 835eb274 | Browser paste and Terminal.paste() emit U+0003, U+001C and U+001A unchanged, with bracketed paste on or off. | defect | interpretation | [confirmed](../paste/reports/ghostty-web.md) | [Terminal comparison](../paste/comparisons/terminals.md#terminals) |
| F-018 | 2026-12-11 | Terminal | Alacritty 0.15.1-3 and master 3eb15387 | Bracketed paste strips ESC and U+0003 but passes U+001C and U+001A, and a paste without bracketed paste passes all three; on master, Bash ran the next line after a pasted quit or suspend character. | defect | interpretation | [disputed](../paste/reports/alacritty.md) | [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) · [Reproduction on master](../paste/evidence/alacritty-9131/README.md) |
| F-019 | 2026-12-11 | Terminal | st 0.9.2-1 (0.9.3 source) | Selection paste forwards ESC, U+0003, U+001C and U+001A unchanged, with bracketed paste on or off. | defect | interpretation | [confirmed](../paste/reports/st.md) | [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) |
| F-020 | 2026-12-11 | Terminal | Xfce Terminal 1.1.4-1 and kitty 0.41.1 | A text drop skips the filter that the same terminal applies to clipboard and middle-click paste. | defect | interpretation | confirmed | [Terminal captures](../paste/evidence/2026-12-11-gui-terminals.md#bytes-delivered-by-action) · [Terminal settings](../paste/mitigations/terminals.md) |
| F-021 | 2026-12-11 | Terminal | xterm 398-1 | The default filter follows the ASCII control characters assigned on the local tty but not a printable reassignment such as a percent sign, and a remote session can have different assignments. | limitation | interpretation | confirmed | [Terminal paste details](../paste/comparisons/terminals.md#terminal-paste-details) |
| F-022 | 2026-12-14 | Multiplexer | Zellij main f5cd002b5, after #6155 | With the interrupt character reassigned or with seven-bit input, a pasted percent sign or UTF-8 byte still raises a signal. | defect | interpretation | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Before and after #6155](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) · [Remapped signal attempts](../paste/evidence/2026-12-10-filtering-sender.md#which-pastes-ran-a-later-line) |
| F-023 | 2026-12-14 | Multiplexer | Zellij 0.45.1 and main f5cd002b5 | A paste that ends in invalid UTF-8 trips an assertion that ends the client, and ends the web server for any logged-in web client, including one with a read-only token. | defect | implementation | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Byte classes by route](../paste/evidence/2026-12-14-conformance.md#what-each-route-does-with-each-byte) |
| F-024 | 2026-12-14 | Multiplexer | Zellij main f5cd002b5 (web client) | The browser client forwards an end marker inside the pasted text, so the paste ends early. | defect | framing | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) |
| F-025 | 2026-12-14 | Multiplexer | Zellij main f5cd002b5 (web client) | When a paste and a key arrive in one WebSocket frame, the unfiltered paste reaches the pane a second time as the key's raw bytes. | defect | interpretation | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) |
| F-026 | 2026-12-14 | Multiplexer | Zellij main f5cd002b5 | The client decodes terminal replies, focus reports and kitty-encoded keys before it recognizes a paste, so a focus report inside a paste disappears and a kitty-encoded Ctrl+C reaches the pane as a real one. | defect | interpretation | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) |
| F-027 | 2026-12-14 | Multiplexer | Zellij main f5cd002b5 (zellij action paste) | An untargeted command-line paste now goes into the tab, pane, search or session name that the attached client is editing; before #6155 it went to the pane. | defect | recipient continuity | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) |
| F-028 | 2026-12-14 | Multiplexer | Zellij main f5cd002b5 (zellij action paste) | The command exits 0 for a missing pane, a partial delivery and synchronized panes that did not all receive the paste, and above 10 MiB of pending input the pty writer discards the queue and still reports success. | defect | delivery | [confirmed](../paste/reports/zellij.md#what-still-fails) | [Zellij rows](../paste/evidence/2026-12-14-conformance.md#zellij-before-and-after-6155) |
| F-029 | 2026-12-14 | Multiplexer | tmux master b0b0698d | A paste still acts as keys: it submits command prompts, answers confirmations, picks menu items, closes dead panes, and terminal replies and focus reports inside it are decoded. | defect | interpretation | [confirmed](../paste/reports/tmux.md) | [tmux stage by stage](../paste/evidence/2026-12-15-tmux-stages.md#pr1-as-revised-after-review) · [Conformance by stage](../paste/evidence/2026-12-14-conformance.md#tmux-stage-by-stage) |
| F-030 | 2026-12-14 | Multiplexer | tmux master b0b0698d | With the interrupt character reassigned or with seven-bit input, a pasted percent sign or UTF-8 byte still raises a signal. | defect | interpretation | [disputed](../paste/reports/tmux.md#later-changes) | [tmux stage by stage](../paste/evidence/2026-12-14-conformance.md#tmux-stage-by-stage) |
| F-031 | 2026-12-14 | Multiplexer | tmux master b0b0698d, Zellij main f5cd002b5 and GNU Screen 5.0.3 | A paste that began in one pane follows focus and reaches another pane, and detaching or suspending mid-paste leaves the pane inside the paste in tmux and GNU Screen. | defect | recipient continuity | [confirmed](../paste/reports/tmux.md#later-changes) | [Routes](../paste/evidence/2026-12-14-conformance.md#routes) · [tmux stage by stage](../paste/evidence/2026-12-15-tmux-stages.md) |
| F-032 | 2026-12-14 | Multiplexer | tmux master b0b0698d | paste-buffer exits 0 when the reader takes part of the paste and exits, and send-keys to a dead pane exits 0. | defect | delivery | [confirmed](../paste/reports/tmux.md#what-remains) | [Routes](../paste/evidence/2026-12-14-conformance.md#routes) |
| F-033 | 2026-12-14 | Multiplexer | tmux master b0b0698d | After five seconds tmux stops treating input as paste for its own key handling, but the pane never receives the missing end marker. | defect | state lifetime | [disputed](../paste/reports/tmux.md#what-remains) | [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass) · [tmux stage by stage](../paste/evidence/2026-12-15-tmux-stages.md#pr1-as-revised-after-review) |
| F-034 | 2026-12-14 | Multiplexer | GNU Screen 5.0.3 | Screen passes pasted erase, stop and signal characters to the pane's tty, reads its command character inside a bracketed paste so the rest becomes a Screen command, and its own paste command sends no markers. | defect | interpretation | confirmed | [GNU Screen 5.0.3](../paste/evidence/2026-12-14-conformance.md#gnu-screen-503) |
| F-035 | 2026-12-14 | Multiplexer | GNU Screen 5.0.3 | A large paste to a slow reader loses 3 to 11 bytes, and a paste command aimed at a missing or dead window exits 0. | defect | delivery | confirmed | [GNU Screen 5.0.3](../paste/evidence/2026-12-14-conformance.md#gnu-screen-503) |
| F-036 | 2026-12-14 | Multiplexer | dvtm 0.15 | dvtm never asks the outer terminal for bracketed paste and never frames a paste, so a pasted Enter or key binding acts as typed. | defect | framing | confirmed | [dvtm 0.15](../paste/evidence/2026-12-14-conformance.md#dvtm-015) |
| F-037 | 2026-12-14 | Multiplexer | herdr 0.9.5 | Invalid UTF-8 in a paste loses the keys typed after it, and a 1 MiB paste never reached the pane within 60 seconds. | defect | delivery | confirmed | [herdr 0.9.5](../paste/evidence/2026-12-14-conformance.md#herdr-095) |
| F-038 | 2026-12-14 | Multiplexer | TUIOS 0.13.3 | A paste split inside its start marker arrives as typed text, a split inside a four-byte character drops the character, terminal reports inside a paste are dropped, and most high bytes are refused. | defect | fidelity | merged | [TUIOS 0.13.3](../paste/evidence/2026-12-14-conformance.md#tuios-0133) |
| F-039 | 2026-12-14 | Multiplexer | tmux, Zellij, herdr and TUIOS | A host paste split inside its start marker, with the rest arriving 50 ms later, is delivered as typed input, and a kitty-encoded Ctrl+C inside it can reach the pane as a real one. | defect | framing | [confirmed](../paste/reports/tmux.md#what-remains) | [Split pastes by route](../paste/evidence/2026-12-14-conformance.md#routes) |
| F-040 | 2026-12-14 | Multiplexer | every route measured | A paste whose text contains the end marker ends early, and no receiver can tell where it really ends. | specification gap | framing | confirmed | [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass) |
| F-041 | 2026-12-14 | Multiplexer | every route measured | A receiver cannot tell a stalled paste from a finished one: ending it after a timeout lets a late tail run as typed input, and holding it open swallows typed input. | specification gap | observability | confirmed | [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass) |
| F-042 | 2026-12-14 | Multiplexer | every route measured | A pane is not a reader: a paste reaches whatever program reads the tty when each byte is written, and an exit status cannot say that the program consumed the paste. | specification gap | recipient continuity | confirmed | [Limits no route can pass](../paste/evidence/2026-12-14-conformance.md#limits-no-route-can-pass) · [What remains exposed](../paste/evidence/2026-12-11-recipient-bound.md#what-remains-exposed) |
| F-043 | 2026-12-15 | Multiplexer | tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS with Bash 5.3.9 and zsh 5.9 | A shell and a multiplexer count the columns of emoji sequences, flags and Devanagari conjuncts differently, so the screen can show a different command from the one the shell runs. | specification gap | interoperability | confirmed | [Edit-line results](../paste/evidence/2026-12-15-edit-line.md) |
| F-044 | 2026-12-15 | Terminal | kitty 0.41.1 | Sanitized paste shows DEL as U+247F, which reads as a number, instead of U+2421. | defect | observability | [confirmed](../paste/reports/kitty.md) | [kitty report](../paste/reports/kitty.md) |
| F-045 | 2026-12-16 | Shell and line editor | zsh 5.9 with NOFLSH set in ZLE's settings | While ZLE runs a widget, completion function or hook, a line typed ahead of Ctrl+C survives and runs, where stock zsh discards it. | trade-off | state lifetime | [disputed](../paste/reports/zsh.md#what-the-change-leaves-open) | [While ZLE runs code](../paste/evidence/2026-12-16-zle-noflsh.md#while-zle-runs-code) · [A typeahead scan on master](../paste/evidence/2026-12-17-zle-master.md#b-typed-ahead-input-after-an-interrupt) |
| F-046 | 2026-12-16 | Shell and line editor | zsh 5.9 | A widget that calls zle -I after zle -M or a warning copies ZLE's terminal settings into the ones zsh restores for commands, so later commands lose Ctrl+Z and Ctrl+backslash. | defect | state lifetime | [confirmed](../paste/reports/zsh.md#what-the-change-leaves-open) | [During a command](../paste/evidence/2026-12-16-zle-noflsh.md#during-a-command) · [Leak and fix on master](../paste/evidence/2026-12-17-zle-master.md#a-terminal-settings-leaked-by-a-widget) |
| F-047 | 2026-12-16 | Shell and line editor | zsh 5.9 with NOFLSH set in ZLE's settings | NOFLSH stops the discard but not the signal: the tty still removes Ctrl+C before ZLE reads it, so ESC, a bracket, Ctrl+C and 201~ inside a paste still ends the paste early. | limitation | framing | [confirmed](../paste/reports/zsh.md#what-the-change-leaves-open) | [Bytes the terminal removes](../paste/evidence/2026-12-16-zle-noflsh.md#bytes-the-terminal-removes) |

<!-- END TABLE: ledger -->

<!-- BEGIN TABLE: provenance -->

| ID | Earliest occurrence established | Basis | Upstream | Measured again | Found through |
| --- | --- | --- | --- | --- | --- |
| F-001 | Observed in Firefox Developer Edition 162.0b5 and pdfjs-dist 6.5.438; older versions not run. | Observed on a release | [pdf.js #22718](https://github.com/mozilla/pdf.js/issues/22718) · [PR #22721](https://github.com/mozilla/pdf.js/pull/22721) | No. The merged lookup is read from code; Firefox clipboard output with it is unverified. | the incident |
| F-002 | Observed on Poppler 26.01.0 and 26.12.90; older versions not run. | Observed on a release | [Poppler #1892](https://gitlab.freedesktop.org/poppler/poppler/-/work_items/1892) · [Poppler #191](https://gitlab.freedesktop.org/poppler/poppler/-/work_items/191) | No. | F-001 |
| F-003 | Observed on Ghostscript 10.08.1; older versions not run. | Observed on a release | [Bug 710206](https://bugs.ghostscript.com/show_bug.cgi?id=710206) | Yes, with the attached patch applied. | F-001 |
| F-004 | Observed on Ghostscript 10.08.1; older versions not run. | Observed on a release | [Bug 710207](https://bugs.ghostscript.com/show_bug.cgi?id=710207) | Yes, with the attached patch applied. | F-003 |
| F-005 | Observed on PyMuPDF 2.2; older versions not run. | Observed on a release | [PyMuPDF #5350](https://github.com/pymupdf/PyMuPDF/issues/5350) | Yes, with the flag cleared. | F-001 |
| F-006 | Observed on MuPDF 1.27.0; older versions not run. | Observed on a release | — | No. | F-005 |
| F-007 | Observed on PDFium 159.0.8149.0; older versions not run. | Observed on a release | [Chromium 594838299](https://issues.chromium.org/issues/594838299) · [Chromium 42271103](https://issues.chromium.org/issues/42271103) | No. | F-001 |
| F-008 | Observed on newtxmath 1.754, released 2024-09-22; older versions not run. | Observed on a release | [msharpe #7](https://github.com/LaTeX-Package-Repositories/msharpe/issues/7) · [LaTeX PR #2010](https://github.com/latex3/latex2e/pull/2010) | No. | F-001 |
| F-009 | Observed on WezTerm 20240203-110809-5046fc22, built 2024-02-03; older versions not run. | Observed on a release | [WezTerm #8455](https://github.com/wezterm/wezterm/issues/8455) | Yes, the 2026-12-11 captures read the delivered bytes directly. | the incident |
| F-010 | Observed on Bash 5.3.9; older versions not run. | Observed on a release | private correspondence | Yes, with NOFLSH set the later line ran in none of the trials. | F-009 |
| F-011 | Observed on zsh 5.9; older versions not run. | Observed on a release | private correspondence | Yes, in a patched build. | F-010 |
| F-012 | Observed on Zellij 0.45.1 and main 34193e275; older versions not run. | Observed on a release | [Zellij #6114](https://github.com/zellij-org/zellij/issues/6114) · [PR #6155](https://github.com/zellij-org/zellij/pull/6155) | Yes, on main f5cd002b5 after #6155. | F-009 |
| F-013 | Observed on tmux 3.6; older versions not run. | Observed on a release | [tmux #6003](https://github.com/tmux/tmux/issues/6003) · [PR #6006](https://github.com/tmux/tmux/pull/6006) | Yes, tmux master passes the signal cases. | F-012 |
| F-014 | Observed on Bash 5.3.9 and zsh 5.9; the stream gives the tty no way to tell which program a paste was for. | Not traced | — | Yes. Line-by-line delivery with two Linux /proc checks stopped later commands in the full-line cases, and the remainder of a partly read line still ran. | F-010 |
| F-015 | Measured on the guards written here, Bash 5.3.9 and zsh 5.9. | Not traced | — | Yes, the guards were measured in several configurations. | F-010 |
| F-016 | Observed on xterm.js 6.0.0; master still forwards all three. | Observed on a release | [xterm.js #6402](https://github.com/xtermjs/xterm.js/issues/6402) · [PR #5716](https://github.com/xtermjs/xterm.js/pull/5716) | Yes, master's paste code was read; PR #5716 replaces only ESC. | F-009 |
| F-017 | Read at commit 835eb274; not run. | Not traced | [PR #193](https://github.com/coder/ghostty-web/pull/193) · private correspondence | No. | F-009 |
| F-018 | Observed on Alacritty 0.15.1-3 and master 3eb15387; older versions not run. | Observed on a release | [Alacritty #9131](https://github.com/alacritty/alacritty/issues/9131) · [PR #6729](https://github.com/alacritty/alacritty/pull/6729) | Yes, end to end on master. | F-009 |
| F-019 | Observed on st 0.9.2-1; older versions not run. | Observed on a release | — | No. | F-009 |
| F-020 | Observed on Xfce Terminal 1.1.4-1 and kitty 0.41.1; kitty 0.46.0 applies its paste actions to drops. | Observed on a release | — | No. | F-009 |
| F-021 | Read in the xterm snapshot fe8ad111; not run with a reassigned character. | Not traced | — | No. | F-009 |
| F-022 | Observed on main f5cd002b5; also on 34193e275 before #6155. | Observed on a development revision | [PR #6155](https://github.com/zellij-org/zellij/pull/6155) | Yes, eliask/zellij refuses such pastes. | F-012 |
| F-023 | Observed on Zellij 0.45.1 and main f5cd002b5. | Observed on a release | — | Yes, eliask/zellij replaces invalid bytes with U+FFFD. | F-012 |
| F-024 | Observed on main f5cd002b5. | Observed on a development revision | [Zellij #5997](https://github.com/zellij-org/zellij/issues/5997) | Yes, eliask/zellij drops the markers in the browser. | F-012 |
| F-025 | Observed on main f5cd002b5. | Observed on a development revision | — | Yes, eliask/zellij keeps the paste out of other keys' raw bytes. | F-024 |
| F-026 | Observed on main f5cd002b5. | Observed on a development revision | — | Yes, eliask/zellij recognizes the paste first. | F-012 |
| F-027 | Introduced by #6155; observed on main f5cd002b5. | Observed on a development revision | [PR #6155](https://github.com/zellij-org/zellij/pull/6155) | Yes, eliask/zellij sends it to the pane. | F-012 |
| F-028 | Observed on main f5cd002b5. | Observed on a development revision | — | Yes, eliask/zellij reports these cases. | F-012 |
| F-029 | Observed on master b0b0698d and a2302ae0. | Observed on a development revision | [PR #6029](https://github.com/tmux/tmux/pull/6029) | Yes, the revised patch passes these probes. | F-013 |
| F-030 | Observed on master b0b0698d. | Observed on a development revision | — | Yes, a fourth patch in the series refuses such pastes. | F-013 |
| F-031 | Observed on the builds named. | Not traced | — | Yes, a patch in the tmux series and eliask/zellij keep the paste with its pane. | F-014 |
| F-032 | Observed on master b0b0698d. | Observed on a development revision | — | No. | F-013 |
| F-033 | Observed on master b0b0698d. | Observed on a development revision | [PR #6029](https://github.com/tmux/tmux/pull/6029) | Yes, an earlier version of the patch ended the paste itself and passed. | F-013 |
| F-034 | Observed on Screen 5.0.3; older versions not run. | Observed on a release | — | No. | F-012 |
| F-035 | Observed on Screen 5.0.3; older versions not run. | Observed on a release | — | No. | F-034 |
| F-036 | Observed on dvtm 0.15; older versions not run. | Observed on a release | — | No. | F-012 |
| F-037 | Observed on herdr 0.9.5; older versions not run. | Observed on a release | [herdr discussion #6461](https://github.com/herdrdev/herdr/discussions/6461) | No. | F-012 |
| F-038 | Observed on TUIOS 0.13.3; older versions not run. | Observed on a release | [TUIOS discussion #3145](https://github.com/Gaurav-Gosain/tuios/discussions/3145) | No. The maintainer's fixes on main are not yet re-measured. | F-012 |
| F-039 | Observed on tmux master, Zellij main, herdr 0.9.5 and TUIOS 0.13.3. | Not traced | — | Yes, eliask/zellij 08276e29a recognizes a marker split after ESC and a bracket; a split right after ESC still fails. | F-012 |
| F-040 | Bracketed paste has had no framing that content cannot forge since xterm introduced it on 2002-08-24; this is a reading of the protocol, not a test of that release. | Read from the protocol | [WezTerm #7784](https://github.com/wezterm/wezterm/issues/7784) | Yes, every route fails in the suite. | F-024 |
| F-041 | A consequence of bracketed paste as specified; not traced to a release. | Read from the protocol | — | Yes, in the timing cases. | F-033 |
| F-042 | A consequence of writing pastes to a tty as bytes; not traced to a release. | Read from the protocol | — | Yes. | F-014 |
| F-043 | Observed on the builds named; Zellij 0.45.1 and main differ. | Not traced | — | Yes, the results cover Zellij 0.45.1 and main. | F-012 |
| F-044 | Observed on kitty 0.41.1; older versions not run. | Observed on a release | [kitty #11116](https://github.com/kovidgoyal/kitty/issues/11116) | No. | F-020 |
| F-045 | Observed in a patched build of zsh 5.9. | Not traced | — | Yes. | F-011 |
| F-046 | Observed on stock zsh 5.9 and on master of 2026-12-16; older versions not run. | Observed on a release | — | No. The fix works on zsh master but is not an upstream change. | F-045 |
| F-047 | Observed in a patched build of zsh 5.9. | Not traced | — | Yes. | F-045 |

<!-- END TABLE: provenance -->

### Counts

Every finding has one class, so the class rows below add up to the number of findings.

<!-- BEGIN TABLE: aggregates -->

| Measure | Count | Findings |
| --- | --- | --- |
| Components investigated | 35 |  |
| Independent findings | 47 |  |
| Confirmed implementation defects (measured) | 37 |  |
| Defects read from source only | 1 | F-017 |
| Architectural limitations | 4 | F-014, F-015, F-021, F-047 |
| Specification gaps | 4 | F-040, F-041, F-042, F-043 |
| Trade-offs | 1 | F-045 |
| Public upstream reports we filed | 16 |  |
| Private threads with maintainers | 3 |  |
| Accepted corrections | 0 |  |
| Merged corrections, not yet released | 4 | F-001, F-012, F-013, F-038 |
| Released corrections | 0 |  |
| Findings a maintainer disputes or declined | 7 | F-005, F-007, F-011, F-018, F-030, F-033, F-045 |
| Oldest defect measured on a release | 2024-02-03 | F-009 |
| Systemic problems still open | 8 | F-014, F-015, F-021, F-040, F-041, F-042, F-043, F-047 |

<!-- END TABLE: aggregates -->

<!-- BEGIN TABLE: layer-counts -->

| Layer | Components investigated | Findings | Defects | Limitations | Trade-offs | Specification gaps |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| PDF extraction | 10 | 8 | 8 | 0 | 0 | 0 |
| Terminal | 17 | 8 | 7 | 1 | 0 | 0 |
| Multiplexer | 6 | 24 | 20 | 0 | 0 | 4 |
| Shell and line editor | 2 | 7 | 3 | 3 | 1 | 0 |

<!-- END TABLE: layer-counts -->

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

### Limits of the interface

Filtering, restoring settings and draining queues each prevent some failures and none makes a paste reach only the program it was meant for. A terminal that removes every control character still sends the UTF-8 bytes for a letter that the tty, under `stty istrip`, turns into Ctrl+C. A shell and a multiplexer also count the width of an emoji sequence differently, so the screen can show a different command from the one the shell runs. [Limits of local integrity](limits-of-local-integrity.md) · [Edit-line results](../paste/evidence/2026-12-15-edit-line.md)

## What was adopted, and what is not

The states below come from the status column of the ledger. A reason is shown where the sources give one.

<!-- BEGIN TABLE: adoption -->

| State | Finding | Component | Why, or what is left |
| --- | --- | --- | --- |
| Merged upstream | F-001 | pdf.js development revision c1e4e22a; Firefox Developer Edition 162.0b5 (pdf.js 7.0.182) | Release 6.5.438 predates the merge, and Firefox clipboard output with the merged lookup is unverified. |
| Merged upstream | F-012 | Zellij 0.45.1 and upstream main 34193e275, before #6155 | Main has the change; the current release, Zellij 0.45.1, does not. |
| Merged upstream | F-013 | tmux 3.6 | tmux master has the change; the 3.6 release does not. |
| Merged upstream | F-038 | TUIOS 0.13.3 | The maintainer fixed the input path on main; the fixes are not yet measured here. |
| Declined or disputed | F-005 | PyMuPDF 2.2 (MuPDF 1.28.6) | PyMuPDF kept the raw-code default for compatibility and closed the issue; callers can clear the flag. |
| Declined or disputed | F-007 | PDFium 159.0.8149.0 | The maintainer treats the report as a feature request and raised a possible API change; an earlier issue for printable raw codes closed as working as intended. |
| Declined or disputed | F-011 | zsh 5.9 (ZLE) | The zsh maintainers consider the trade-off of the NOFLSH change already known and are not pursuing it. |
| Declined or disputed | F-018 | Alacritty 0.15.1-3 and master 3eb15387 | The issue was closed on 2026-12-16 without a change; in #7328 a maintainer argued for leaving ordinary pastes unfiltered. |
| Declined or disputed | F-030 | tmux master b0b0698d | The fix needs tmux to read the pane's termios, which the maintainer has argued against. |
| Declined or disputed | F-033 | tmux master b0b0698d | The maintainer's view is that applications must handle a missing or unexpected end marker, which can happen without tmux too. |
| Declined or disputed | F-045 | zsh 5.9 with NOFLSH set in ZLE's settings | The maintainers consider the trade-off known and are not pursuing the change. |
| Reported, pending | F-008 | newtxmath 1.754 (2024-09-22) | The standard math-extension names shipped for pdfLaTeX in LaTeX 2026-06-01; the NewTX-specific names still need package mappings. |
| Reported, pending | F-017 | ghostty-web 835eb274 | PR #193 is open. |
| No upstream report linked | F-014 | Bash 5.3.9 and zsh 5.9, with cat and head | Nothing in the byte stream identifies the intended reader, and no macOS equivalent of the Linux checks was found. |
| No upstream report linked | F-015 | Bash and zsh paste guards in this repository | A shell-side guard sees only the byte stream, so it cannot tell a late tail from new typing. |
| No upstream report linked | F-021 | xterm 398-1 | A terminal that filters before the tty write cannot see the assignments of a remote session or a pane. |
| No upstream report linked | F-031 | tmux master b0b0698d, Zellij main f5cd002b5 and GNU Screen 5.0.3 | The tmux patch for this is being reworked on the revised first patch. |
| No upstream report linked | F-040 | every route measured | Fixing it takes framing the content cannot forge, such as a length prefix or a per-session nonce in the markers. |
| No upstream report linked | F-041 | every route measured | Closing the gap for every tail needs the sender to declare the paste's length up front or send a heartbeat. |
| No upstream report linked | F-042 | every route measured | Binding a paste to a program needs the reader to identify itself, for example by acknowledging the paste start. |
| No upstream report linked | F-043 | tmux, Zellij, GNU Screen, dvtm, herdr and TUIOS with Bash 5.3.9 and zsh 5.9 | Mode 2027 and kitty's OSC 66 let an application agree widths with the terminal, but neither shell asks for either. |
| No upstream report linked | F-047 | zsh 5.9 with NOFLSH set in ZLE's settings | The tty acts on the byte before any user-space program sees it. |
| Reported, pending | F-002, F-003, F-004, F-009, F-010, F-016, F-029, F-037, F-044 |  |  |
| No upstream report linked | F-006, F-019, F-020, F-022, F-023, F-024, F-025, F-026, F-027, F-028, F-032, F-034, F-035, F-036, F-039, F-046 |  |  |

<!-- END TABLE: adoption -->

## Timeline of upstream events

Each row is a report, reply or change on a public tracker or in a release, with a link to it, or a private message with its date and no link. Findings without a row here have no dated upstream event we can link. The longer history of paste safety, from xterm in 2002 onward, is in [A history of terminal paste safety](../paste/docs/prior-art.md).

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

<!-- END TABLE: timeline -->
