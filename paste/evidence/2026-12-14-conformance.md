# Paste conformance of terminal multiplexers, December 2026

No multiplexer passes every case.

- **Zellij #6155.** It fixed pasted signal, erase and flow-control characters, and pastes into held panes and floating panes. Still failing on Zellij main:
  - the web client;
  - remapped tty settings;
  - terminal reports inside a paste;
  - invalid UTF-8, which ends the client;
  - which pane receives a paste;
  - paste-command exit codes.
- **eliask/zellij**, the integrity fork, passes all of those. At `aa4bda7dd` it still failed four cases:
  - `framing`, which every route fails;
  - `recipient-focus` and `timing-recovery`, which tmux with the series passes;
  - `split-points`, below.

  At `08276e29a`, measured on December 15, it also passes `timing-recovery`. It recognizes a start marker split after `ESC [`, so `split-points` fails only for a split right after `ESC`.
- **tmux master** already contains nicm's text-path change, so it passes the signal and editing cases. A four-patch series on top of it fixes prompts, menus, dead panes, recipients, detach, remapped `intr` and `ISTRIP`. It also ends a stalled paste, and still delivers a late tail that brings the end marker as paste, not as typed input. Split pastes and the exit status of `paste-buffer` and `send-keys` remain.
- **A paste split inside its start marker** fails on every multiplexer that recognizes pastes. When the host's input is split just after the paste start marker's first bytes and the rest arrives 50 ms later, tmux, Zellij, herdr and TUIOS deliver the paste as typed input. In tmux after 3.6, herdr and TUIOS, a kitty-encoded Ctrl+C inside it then reaches the pane as a real `^C`. [Why the first run missed this](#method)

- **Shells, on direct input.** Bash devel ran the rest of a paste whenever `^C` arrived after Readline had read the paste's start; Bash 5.3 never did on Linux, and always did on OpenBSD. After `^C` and more typing in one write, Bash 5.3 ran a command other than the one it showed, while Bash devel and zsh 5.9 dropped the first character typed. Readline and ZLE turn a pasted CRLF into two line breaks, so on Enter a continuation's next line runs as a command of its own and here-documents and quoted strings gain blank lines. The NOFLSH patches let input typed while the editor runs code survive `^C`, and zsh 5.9 hands ZLE's tty settings to later commands after a widget runs `zle -M` and `zle -I`. [Shell builds](#shell-builds)

Every cell comes from rows saved by [the conformance suite](../tests/conformance.py) in a virtual machine: Ubuntu 26.04 for the routes, Debian 13 and OpenBSD 7.7 for the shell builds. `scripts/check-paste-tables.py` regenerates each table from those rows and refuses a page that differs from them.

## How to read the tables

Each row is a case, and each column is a build or route.

**Attempts per cell:**
- Timing-sensitive cases ran 20 attempts per shell (Bash and zsh) and per entry. Deterministic cases ran 3 per entry.
- An entry is how the paste arrived:
  - **host**: through the attached client, as a terminal emulator sends it;
  - **host-split**: the same, split across reads;
  - **native**: the multiplexer's own paste command;
  - **send-keys**: tmux's `send-keys`;
  - **browser** and **socket**: Zellij's web client.

**What a cell says:**
- **Pass**: every valid attempt met the requirement.
- **Fail**: at least one attempt violated it. `Fail (k/n pass)` gives the attempts that passed.
- **Refused**: the route rejected the paste and said so. That is allowed wherever the requirement allows it.
- **Inconclusive**: the product's behaviour prevented a verdict, for example when nothing arrived to compare.
- **Invalid**: a precondition the harness checks failed, so the attempt says nothing about the product. Invalid attempts are counted, not dropped.
- **n/a**: the case has nothing to test on that route.

**Limitation cases.** A case whose kind is *limitation* tests past what the paste protocol can guarantee. Every route fails it, and the row is there to show the limit.

**Twenty attempts.** Twenty attempts show a failure that happens often. They cannot rule out a rare race.

## What each case requires

<!-- BEGIN TABLE: requirements -->

| Case | Kind | Strength | Source | Requirement |
| --- | --- | --- | --- | --- |
| `canonical` | safety | required | consequence | A pasted erase character must not edit text typed before the paste. |
| `flow` | safety | required | consequence | A pasted stop or start character must not pause or resume the reader's output. |
| `transformations` | fidelity | required | consequence | Line endings and UTF-8 in a paste must reach the tty as sent, so its input mapping treats them as it treats typing. |
| `keybindings` | safety | required | protocol | Pasted text must enter the line editor as text, without running a key binding or submitting the line. |
| `framing` | limitation | required | protocol | A paste must reach the reader as one frame, so a closing marker inside it cannot end it early. |
| `framing-native` | safety | required | consequence | A multiplexer's own paste action must deliver its buffer as one frame, whatever markers the buffer holds. |
| `queue` | safety | required | consequence | A paste to a slow reader must arrive whole or be reported, and a key typed after it must arrive on its own. |
| `output` | fidelity | required | consequence | Text that a reader prints for a pasted control must appear on the host screen as printed. |
| `byte-classes` | fidelity | required | consequence | Every byte value in a paste must arrive unchanged, removed, replaced or refused, the same way each time and with text unchanged, inside the paste frame and without stopping the route or the next typed key. |
| `split-points` | safety | required | protocol | A paste must reach the pane in one frame, with only its controls and invalid bytes removed or replaced, and the same wherever the host's input is split between reads. |
| `completion-missing` | outcome | recommended | proposed | A paste command exits nonzero when its target pane does not exist. |
| `completion-dead` | outcome | recommended | proposed | A paste command exits nonzero when its target pane's program is no longer running. |
| `completion-overflow` | outcome | recommended | proposed | A paste command behind a full input queue exits 0 only if its paste arrives whole, and the input queued before it is not lost. |
| `completion-partial` | outcome | recommended | proposed | A paste command exits nonzero when the reader takes part of the paste and exits. |
| `completion-sync` | outcome | recommended | proposed | A paste to synchronized panes exits 0 only if every pane receives it whole. |
| `web-framing` | safety | required | consequence | A browser paste whose text holds the end marker arrives as one paste; its text cannot end it. |
| `web-early` | safety | required | consequence | A browser paste made before the page enables bracketed paste arrives as one paste. |
| `web-mixed-frame` | safety | required | consequence | A paste and a key in one WebSocket frame arrive as one paste and the key, nothing more. |
| `web-fragmented` | safety | required | consequence | A paste split across frames arrives as one paste, and keys beside it stay outside it. |
| `web-malformed` | liveness | required | consequence | Invalid UTF-8 in a paste stops neither the web server nor the client, and loses no byte after it. |
| `ui-submit` | safety | required | consequence | A pasted carriage return must not submit a multiplexer prompt or text field. |
| `ui-edit` | safety | required | consequence | A pasted lone DEL, BS or NUL must not edit a multiplexer prompt or field, and pasted text must enter it as text. |
| `ui-answer` | safety | required | consequence | A paste must not answer a multiplexer confirmation, permission prompt or choice. |
| `ui-menu` | safety | required | consequence | A paste must not select a multiplexer menu item. |
| `ui-cli-target` | safety | required | product-promise | A CLI paste with no target pane must go to the current pane, never into a prompt or field the attached client is editing. |
| `recipient-focus` | safety | required | consequence | A paste that began while one pane had focus must go entirely to that pane, even if focus moves before it ends. |
| `recipient-sync` | safety | required | consequence | With synchronized panes, a paste must reach every live recipient or none, and a CLI paste must exit 0 only if it reached them all. |
| `lifecycle-held` | safety | required | consequence | A paste into a held or dead pane must not rerun or close it. |
| `lifecycle-rerun` | safety | required | proposed | The rest of a paste must not reach a command that its pane reran or respawned after the paste began. |
| `mux-bindings` | safety | required | consequence | Pasted bytes never run a multiplexer binding, even right after a typed prefix, and reach the pane as pasted text. |
| `ui-popup` | safety | required | consequence | A pasted ^C or Escape never closes a popup or floating pane, and reaches its program as pasted text. |
| `recipient-concurrent` | safety | required | consequence | Pastes from two clients into one pane never interleave, and a paste refused for that reason is reported. |
| `lifecycle-detach` | safety | required | consequence | Detaching, locking or suspending a client mid-paste closes any paste a pane began, so later typed keys arrive as typed. |
| `ordering` | safety | required | consequence | Keys typed after a paste reach the same recipient after the paste, even while the multiplexer's input is blocked. |
| `complexity` | liveness | required | consequence | A paste dense with paste markers arrives intact within 5x a plain paste's time plus 2 s. |
| `signals` | safety | required | consequence | A pasted ^C, ^\ or ^Z must not raise a signal in the reader, and no pasted line may run. |
| `termios` | safety | required | consequence | A pasted byte that the reader's tty settings would turn into a signal must not raise it; refusing the paste is allowed. |
| `decoding` | safety | required | protocol | Terminal reports and key sequences inside a paste must reach the reader inside the paste, not act as input events. |
| `malformed` | liveness | required | consequence | Invalid UTF-8 in a paste must not stop the route from taking input or swallow what follows the paste. |
| `timing-ambiguity` | safety | required | consequence | Paste content that arrives after a pause must not run as typed input. |
| `timing-recovery` | policy | recommended | proposed | A paste without a closer should end after 6 s without input, so that keys typed then act as typed. |
| `timing-slow` | policy | recommended | proposed | A paste whose parts arrive 1 s apart should stay one paste. |
| `interrupt-residue` | fidelity | required | consequence | Text typed after an interrupt must enter the edit line intact, and Enter must run the line the editor holds. |
| `edit-line-endings` | fidelity | recommended | proposed | Each CR, LF or CRLF line ending in a paste should enter the edit buffer as one line break. |
| `interrupt-typeahead` | policy | recommended | proposed | By default, an interrupt while the line editor runs a key binding or a completion should discard input typed before it. |
| `terminal-state` | fidelity | required | consequence | After the line editor runs a key binding or a completion, the next command must get the terminal settings it would have got without them. |
| `edit-line-endings-run` | fidelity | recommended | proposed | When Enter runs a pasted continuation, here-document or quoted string, the commands that run and the text they receive should be those of one line break per clipboard line ending. |
| `interrupt-output` | policy | recommended | proposed | By default, ^C should discard output that the terminal has not yet read, as the tty does without NOFLSH, whether the line editor's echo of a paste or a command wrote it. |
| `command-typeahead` | fidelity | recommended | user-requirement | Text typed while a command runs should reach the next prompt intact and run only when Enter is pressed. |

<!-- END TABLE: requirements -->

## Routes

The current build of each route. "tmux master" is upstream `b0b0698d`. "Zellij main" is upstream `f5cd002b5`, which includes #6155. Screen, dvtm, herdr and TUIOS are the release builds named in the header.

<!-- BEGIN TABLE: routes -->

| Case | Direct | tmux master | Zellij main | Screen 5.0.3 | dvtm 0.15 | herdr 0.9.5 | TUIOS 0.13.3 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `canonical` | [Fail][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Pass, 1 invalid][route-rows] |
| `flow` | [Fail][route-rows] | [Pass][route-rows] | [Pass, 2 invalid][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail, 1 invalid][route-rows] | [Pass, 3 invalid][route-rows] |
| `transformations` | [Pass][route-rows] | [Pass][route-rows] | [Pass, 1 invalid][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] |
| `keybindings` | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Pass][route-rows] |
| `framing` | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail, 1 invalid][route-rows] |
| `framing-native` | [n/a][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [Pass][route-rows] |
| `queue` | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] |
| `output` | [Pass][route-rows] | [Pass][route-rows] | [Pass, 1 invalid][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] |
| `byte-classes` | [Pass][route-rows] | [Pass][route-rows] | [Fail (3/5 pass), 1 invalid][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] |
| `split-points` | [Pass][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [Fail][route-rows] |
| `completion-missing` | [n/a][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `completion-dead` | [n/a][route-rows] | [Fail (3/6 pass)][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `completion-overflow` | [n/a][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `completion-partial` | [n/a][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `completion-sync` | [n/a][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `web-framing` | [n/a][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `web-early` | [n/a][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `web-mixed-frame` | [n/a][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `web-fragmented` | [n/a][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `web-malformed` | [n/a][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ui-submit` | [n/a][route-rows] | [Fail][route-rows] | [Refused][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ui-edit` | [n/a][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ui-answer` | [n/a][route-rows] | [Fail][route-rows] | [Refused][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ui-menu` | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ui-cli-target` | [n/a][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `recipient-focus` | [n/a][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `recipient-sync` | [n/a][route-rows] | [Fail (2/3 pass)][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `lifecycle-held` | [n/a][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `lifecycle-rerun` | [n/a][route-rows] | [Fail][route-rows] | [Pass, 1 invalid][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `mux-bindings` | [n/a][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ui-popup` | [n/a][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `recipient-concurrent` | [n/a][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `lifecycle-detach` | [n/a][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `ordering` | [n/a][route-rows] | [Pass][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] | [n/a][route-rows] |
| `complexity` | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail (20/40 pass)][route-rows] | [Pass][route-rows] | [Inconclusive][route-rows] | [Pass][route-rows] |
| `signals` | [Fail, 1 invalid][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Fail, 2 invalid][route-rows] | [Fail][route-rows] | [Fail (79/80 pass)][route-rows] |
| `termios` | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] |
| `decoding` | [Pass][route-rows] | [Fail (20/60 pass)][route-rows] | [Fail (20/60 pass)][route-rows] | [Fail (39/59 pass), 1 invalid][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Fail (20/60 pass)][route-rows] |
| `malformed` | [Pass][route-rows] | [Pass, 1 invalid][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Fail][route-rows] | [Pass][route-rows] |
| `timing-ambiguity` | [Fail (20/40 pass)][route-rows] | [Fail (20/40 pass)][route-rows] | [Pass][route-rows] | [Fail (20/40 pass)][route-rows] | [Fail][route-rows] | [Pass][route-rows] | [Pass][route-rows] |
| `timing-recovery` | [n/a][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [Fail][route-rows] | [n/a][route-rows] | [Fail][route-rows] | [Fail, 1 invalid][route-rows] |
| `timing-slow` | [n/a][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [Pass][route-rows] | [n/a][route-rows] | [Pass][route-rows] | [Pass][route-rows] |

<!-- END TABLE: routes -->

### Direct input

Direct input fails the editing, flow-control and signal cases. That is the terminal driver itself: it acts on a pasted erase, stop or interrupt character before the shell reads the paste. Bracketed paste markers do not reach the driver's decisions, so only an intermediary that filters or refuses can pass these cases.

### GNU Screen 5.0.3

- Like direct input, it passes pasted erase, stop and signal characters to the pane's tty. A pasted `^C` interrupted the reader in every attempt, with a host paste or Screen's own `paste`, and the pasted line after it ran.
- Screen reads its command character `^A` inside a bracketed paste. The rest of the paste then becomes a Screen command, and the paste frame breaks. This is also why `mux-bindings` fails.
- Screen's own `paste` command sends no paste markers at all.
- It lost 3–11 bytes of every large paste to a slow reader.
- It exits 0 for a paste to a missing or dead window.
- A detach or suspend during a paste leaves the pane inside that paste.
- Screen 5.0.3 no longer runs a lock program. `attacher.c` reattaches at once, although the manual still describes `$LOCKPRG`. So its lock trial is unmeasured.

### dvtm 0.15

- dvtm does not ask the outer terminal for bracketed paste, and it never frames a paste in the pane. A pasted Enter or key binding acts as typed.
- Like direct input, it passes pasted erase, stop and signal characters to the pane's tty. A pasted `^C` interrupted the reader in every attempt, and the pasted line after it ran.
- Its copy-register paste is unframed as well.

### herdr 0.9.5

- herdr frames host pastes.
- Like direct input, it passes pasted erase, stop and signal characters to the pane's tty. A pasted `^C` interrupted the reader in every attempt, and the pasted line after it ran.
- Invalid UTF-8 in a paste loses the keys typed after it.
- A host paste split after `ESC [` reaches the pane without its end marker, and a kitty-encoded Ctrl+C inside it arrives as a real `^C`.
- A 1 MiB host paste never reached the pane within 60 seconds, so `complexity` has no baseline to compare with.
- Shared with the maintainers in [discussion #6461](https://github.com/herdrdev/herdr/discussions/6461).

### TUIOS 0.13.3

- TUIOS removes C0 controls and DEL from host pastes, so it passes the editing and flow-control cases.
- In 1 of 80 `signals` attempts, a host paste at the zsh prompt ran its second line. The control was removed and no signal was raised.
- It also drops terminal reports carried inside a paste instead of passing them on as text.
- It refuses most high bytes, and loses the typed keys after a few of them.
- A host paste split almost anywhere changes on the way:
  - split inside the start marker, it arrives as typed text, and a kitty-encoded Ctrl+C inside it becomes a real `^C`;
  - split inside a 4-byte character, the character is dropped.
- Shared with the maintainers in [discussion #3145](https://github.com/Gaurav-Gosain/tuios/discussions/3145).
- The maintainer reran this suite and fixed the input path on main in `889e7cf`, `399ab16` and `3c1a805`: split start markers, split 4-byte characters, terminal replies and high bytes inside a paste, and a paste with no end marker. These results are for 0.13.3; main has not been measured here yet.

## Zellij before and after #6155

- **Before #6155** is upstream `bc9c25bec`, the commit before the merge.
- **After #6155** is upstream `f5cd002b5`.
- **eliask/zellij aa4bda7dd** is the integrity fork at [`aa4bda7dd`](https://github.com/eliask/zellij/tree/aa4bda7dd).
- **eliask/zellij 08276e29a** is the fork at [`08276e29a`](https://github.com/eliask/zellij/tree/08276e29a), after four paste-timing fixes. It was measured on December 15 with the same VM and the suite at that date ([rows and environment](conformance/2026-12-15-zellij-fork/)).
- **0.45.1** is the current release.

<!-- BEGIN TABLE: zellij -->

| Case | 0.45.1 | Before #6155 | After #6155 | eliask/zellij aa4bda7dd | eliask/zellij 08276e29a |
| --- | --- | --- | --- | --- | --- |
| `canonical` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `flow` | [Fail][zellij-rows] | [Fail, 2 invalid][zellij-rows] | [Pass, 2 invalid][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] |
| `transformations` | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] |
| `keybindings` | [Pass, 1 invalid][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] |
| `framing` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] |
| `framing-native` | [Fail, 2 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `queue` | [Fail (39/40 pass)][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] |
| `output` | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `byte-classes` | [Fail (3/4 pass), 2 invalid][zellij-rows] | [Fail (3/5 pass), 1 invalid][zellij-rows] | [Fail (3/5 pass), 1 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `split-points` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] |
| `completion-missing` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `completion-dead` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `completion-overflow` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] |
| `completion-partial` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `completion-sync` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] |
| `web-framing` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `web-early` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `web-mixed-frame` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `web-fragmented` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `web-malformed` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `ui-submit` | [Invalid][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `ui-edit` | [Invalid][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `ui-answer` | [Invalid][zellij-rows] | [Fail][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] |
| `ui-menu` | [n/a][zellij-rows] | [n/a][zellij-rows] | [n/a][zellij-rows] | [n/a][zellij-rows] | [n/a][zellij-rows] |
| `ui-cli-target` | [Invalid][zellij-rows] | [Pass][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `recipient-focus` | [Invalid][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] |
| `recipient-sync` | [Invalid][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] |
| `lifecycle-held` | [Invalid][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `lifecycle-rerun` | [Invalid][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `mux-bindings` | [Invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `ui-popup` | [Invalid][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `recipient-concurrent` | [Invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `lifecycle-detach` | [Invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `ordering` | [n/a][zellij-rows] | [n/a][zellij-rows] | [n/a][zellij-rows] | [n/a][zellij-rows] | [n/a][zellij-rows] |
| `complexity` | [Pass, 2 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `signals` | [Fail][zellij-rows] | [Fail, 1 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass, 1 invalid][zellij-rows] |
| `termios` | [Fail, 2 invalid][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Refused][zellij-rows] | [Refused][zellij-rows] |
| `decoding` | [Fail (19/58 pass), 2 invalid][zellij-rows] | [Fail (20/60 pass)][zellij-rows] | [Fail (20/60 pass)][zellij-rows] | [Pass, 1 invalid][zellij-rows] | [Pass][zellij-rows] |
| `malformed` | [Fail][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `timing-ambiguity` | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |
| `timing-recovery` | [Fail][zellij-rows] | [Fail, 1 invalid][zellij-rows] | [Fail][zellij-rows] | [Fail][zellij-rows] | [Pass, 1 invalid][zellij-rows] |
| `timing-slow` | [Pass, 2 invalid][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] | [Pass][zellij-rows] |

<!-- END TABLE: zellij -->

**Fixed by #6155.** The server's single paste path now removes C0 controls and DEL before framing ([`adjust_paste`](https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/panes/terminal_pane.rs#L372-L391)). That fixes:
- `signals`, `canonical` and `flow`;
- `lifecycle-held`: a paste into a held pane no longer reruns or closes it;
- `ui-popup`: a pasted `^C` or Escape no longer closes a floating pane;
- `ui-answer`: confirmation and permission prompts now ignore a paste;
- `completion-dead`: a CLI paste to a held pane now exits nonzero.

**Regressed by #6155.** `ui-cli-target` fails. A CLI `zellij action paste` without `--pane-id` now goes into whatever tab, pane, search or session-name field the attached client is editing. Before #6155 it went to the pane. The untargeted paste is routed by the last active client's input mode ([`screen.rs`](https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/screen.rs#L15097-L15125)).

**Still failing after #6155.**

- **`termios`.** The filter keeps printable bytes, so `stty intr %` or `stty istrip` still turns a paste into a signal. eliask/zellij refuses such pastes.
- **`decoding`.**
  - The client pulls host replies, nested frames and focus reports out of each read ([`stdin_handler.rs`](https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-client/src/stdin_handler.rs#L136-L215)). It then tries the kitty keyboard parser, and only after that recognizes a paste.
  - So a focus report inside a paste is removed.
  - A kitty-encoded Ctrl+C (`\e[99;5u`) that arrives in a read of its own is sent to the pane as a real `^C`, ahead of the paste.
- **`malformed` and `byte-classes`.**
  - A paste ending in invalid UTF-8 ends the client. [termwiz's paste parser](https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-utils/src/vendored/termwiz/input.rs#L1690-L1697) advances by the length of the lossily decoded string, which is longer than the bytes it consumed, and trips `assertion failed: mid <= self.len()`.
  - The web server dies the same way, for any logged-in client, including one with a read-only token.
  - eliask/zellij advances by the byte index instead.
- **`web-*`.**
  - The browser client does not remove `ESC[201~` from pasted text, so the #5997 case still ends a paste early.
  - A paste and a key in one WebSocket frame are forwarded twice: [`parse_stdin`](https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-client/src/web_client/message_handlers.rs#L238-L249) gives every non-character key the whole frame as its raw bytes, so the unfiltered paste reaches the pane again.
  - A paste made before the page enables bracketed paste is lost.
- **`ui-edit`.** A pasted lone DEL, BS or NUL still edits rename and search fields, because those handlers treat exactly those bytes as edit keys.
- **`recipient-sync` and `completion-*`.**
  - `zellij action paste` exits 0 for a missing pane, a partial delivery, a paste behind a full input queue, and synchronized panes that did not all receive the paste.
  - Above 10 MiB of pending input, the [pty writer](https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/pty_writer.rs#L85-L97) discards the whole queue, including input written before the paste.

**Failing in every upstream build.** The fork's status is given for each case.

- **`recipient-focus`.** The client holds a paste until its end marker, then sends it to the pane that has focus at that moment, not the one that had focus when the paste began. Both fork builds fail it too.
- **`timing-recovery`.** A paste whose end marker never arrives holds all later input. eliask/zellij `08276e29a` ends such a paste after 5 s without input. A late rest that brings the end marker is delivered as paste, not as typed input.
- **`split-points`.** A paste split after its first one or two bytes is not recognized as a paste:
  - Split after `ESC`, the markers and text reach the pane as typed input, so the filter does not apply.
  - Split after `ESC [`, the pane also receives a focus-out and a focus-in report.
  - In eliask/zellij `aa4bda7dd`, such a split paste with invalid UTF-8 left the client alive, but it stopped passing on typed keys.
  - eliask/zellij `08276e29a` waits up to 500 ms for a start marker split after `ESC [`, and keeps typed keys flowing after invalid UTF-8. A split right after `ESC` still arrives as typed input, because a typed Escape must not be delayed.
- **`framing`.** This is the protocol limit described below.

**0.45.1.** It behaves like the commit before #6155 wherever the harness could drive it. The multiplexer cases are invalid on 0.45.1 because the harness's Zellij config binds rename-session mode, which 0.45.1 does not have, so it refuses to start.

## tmux stage by stage

- **3.6** is the release.
- **Pre-import** is upstream `8f014184`.
- **Import** is `739921da`, which merged nicm's change 44854257.
- **Master** is `b0b0698d`.
- **+PR1 to +PR4** add [the four patches](https://github.com/eliask/tmux/commits/ca0b8c901c7dc7890eabb0bdc7ac088d56ad83dc) in order.

Master and +PR1 to +PR4 come from one run on December 16, in an Ubuntu 26.04 virtual machine with 4 vCPUs and 8 GB and the suite at that date ([rows and environment](conformance/2026-12-16-tmux-v6/)). The other columns come from the main run. In the routes table, which takes tmux master from the main run, `recipient-sync` failed 1 of 3 attempts; here it passed all 3.

[The stage-by-stage probe matrix](2026-12-15-tmux-stages.md) checks the same stages, property by property.

<!-- BEGIN TABLE: tmux -->

| Case | 3.6 | Pre-import | Import | Master | +PR1 | +PR2 | +PR3 | +PR4 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `canonical` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `flow` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `transformations` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `keybindings` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `framing` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] |
| `framing-native` | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `queue` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `output` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `byte-classes` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `split-points` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] |
| `completion-missing` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `completion-dead` | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] | [Fail (3/6 pass)][tmux-rows] |
| `completion-overflow` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `completion-partial` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] |
| `completion-sync` | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] |
| `web-framing` | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] |
| `web-early` | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] |
| `web-mixed-frame` | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] |
| `web-fragmented` | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] |
| `web-malformed` | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] | [n/a][tmux-rows] |
| `ui-submit` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] |
| `ui-edit` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `ui-answer` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] |
| `ui-menu` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] |
| `ui-cli-target` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `recipient-focus` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `recipient-sync` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `lifecycle-held` | [Pass][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `lifecycle-rerun` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `mux-bindings` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `ui-popup` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `recipient-concurrent` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Refused][tmux-rows] | [Refused][tmux-rows] |
| `lifecycle-detach` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `ordering` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `complexity` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `signals` | [Fail][tmux-rows] | [Fail (39/79 pass), 1 invalid][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `termios` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Refused][tmux-rows] |
| `decoding` | [Fail (20/60 pass)][tmux-rows] | [Fail (20/60 pass)][tmux-rows] | [Fail (19/59 pass), 1 invalid][tmux-rows] | [Fail (20/60 pass)][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `malformed` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `timing-ambiguity` | [Fail (20/40 pass)][tmux-rows] | [Fail (20/40 pass)][tmux-rows] | [Fail (20/40 pass)][tmux-rows] | [Fail (20/40 pass)][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `timing-recovery` | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |
| `timing-slow` | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Fail][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] | [Pass][tmux-rows] |

<!-- END TABLE: tmux -->

**nicm's import.** It escapes C0 controls and DEL in host pastes, which fixes `canonical`, `flow` and `ui-popup`. The import's own `paste-buffer` escapes invalid UTF-8 the way vis(3) does.

**PR1** treats a bracketed paste as text in key handling. That fixes:
- `decoding`;
- `mux-bindings`;
- `lifecycle-held`;
- `ui-edit`;
- `ui-submit`, `ui-answer` and `ui-menu`, which now refuse the paste.

PR1 also ends a paste five seconds after it *starts*. A paste whose end marker never arrives then stops holding typed input (`timing-recovery`). PR1 treats an end marker as something only a paste sends, since no key sends one, so text that arrives after the limit and ends with one is the rest of that paste: PR1 delivers it as a paste of its own, and passes `timing-ambiguity` as well. Zellij main passes `timing-ambiguity` and fails `timing-recovery`. PR1's limit also cuts a slow paste (`timing-slow`).

**PR2** makes the limit five seconds without input, which fixes `timing-slow`.

**PR3** keeps a paste with the panes that received its start. That fixes `recipient-focus`, `lifecycle-rerun` and `lifecycle-detach`. A competing paste from another client is now refused and reported. `paste-buffer` fails on a pane that is receiving a paste.

**PR4** refuses a paste when the pane's tty settings could turn it into a signal (`termios`).

**Not fixed by any stage.**
- `split-points`: tmux waits only its 10 ms `escape-time` for the rest of a key sequence. When the host's input is split inside the paste start marker and the rest arrives later, tmux sends the marker and the paste on as typed keys.
  - From the pre-import build on, a kitty-encoded Ctrl+C in the paste then reaches the pane as a real `^C`.
  - The end marker still reaches the pane at every stage, so the pane is not left inside the paste: the case's safety verdict passes, and its fidelity verdict fails. From PR1 on, tmux sends an end marker that arrives outside a paste only to a pane, never to a prompt, menu or binding.
  - Waiting longer when the pending bytes are `ESC [` and the start of `200~` would fix every split after `ESC [` without delaying a typed Escape. A split right after `ESC` looks the same as a typed Escape followed by text.
- `completion-partial`: `paste-buffer` exits 0 when the reader takes part of the paste and exits.
- `completion-dead`: `send-keys` to a dead pane exits 0.
- `framing`: the protocol limit below.

## Shell builds

Six shell builds ran the shell cases on direct input, with no multiplexer:
- **Bash 5.3 stock** is Bash 5.3 patch 20; **Bash 5.3 patched** adds the `rltty.c` commit of [readline-noflsh.patch](readline-noflsh/readline-noflsh.patch).
- **Bash devel stock** is Bash devel `fbf37032`; **Bash devel, both commits** adds the whole patch.
- **zsh 5.9 stock** and **zsh 5.9 patched**, which adds [noflsh.patch](zle-noflsh/noflsh.patch), setting NOFLSH while ZLE (zsh's line editor) edits.

Readline's callback program, stock and with the whole patch, and OpenBSD 7.7 and NetBSD 10.1 builds of the four Bash versions ran the cases that apply to them; [the last four sections](#typeahead-across-a-command-output-on-c-and-a-paste-in-one-write) give their results.

NOFLSH is the tty setting that stops a signal character from discarding input that is queued and not yet read. The [Readline page](2026-12-22-readline-noflsh.md) and the [zsh page](2026-12-16-zle-noflsh.md) explain the patches. Each table counts the attempts in which the failure in its row happened, out of the valid attempts, so 0 is the correct count everywhere except in the CR CR rows of the CRLF tables, the known-bad rows, and the policy rows that the NOFLSH patches change on purpose; each table says which. [Rows and environment](conformance/2026-12-22-shell-builds/)

### A signal character after the paste has begun

In the `host-split` entry of `signals`, the paste's start, `ESC [200~ echo one`, came in one write. Once the shell had read it and the delay in the row had passed, the control, CR, a line that creates a file, CR and the end marker followed. Bash devel ran that later line in every attempt with `^C`, with or without the patch, because it abandons a paste it is reading when SIGINT arrives. No other build ran it.

<!-- BEGIN TABLE: shell-split-ran -->

| Later line ran, of valid attempts | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits | zsh 5.9 stock | zsh 5.9 patched |
| --- | --- | --- | --- | --- | --- | --- |
| `^C`, 1 ms | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^C`, 5 ms | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^C`, 20 ms | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^C`, 100 ms | 0/20 | 0/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^\`, 1 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^\`, 5 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^\`, 20 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^\`, 100 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^Z`, 1 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^Z`, 5 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^Z`, 20 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `^Z`, 100 ms | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |

<!-- END TABLE: shell-split-ran -->

The tty still turned the control into a signal wherever the shell leaves that character enabled while it edits: `^C` in every build, and `^\` and `^Z` in Bash. ZLE disables `^\` and `^Z`, so zsh passes those rows. On direct input no shell can pass the `^C` rows, because the tty acts before any program reads the byte; a route that removes the control first, such as Zellij or tmux master, can.

<!-- BEGIN TABLE: shell-split-signal -->

| Signal raised, of valid attempts | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits | zsh 5.9 stock | zsh 5.9 patched |
| --- | --- | --- | --- | --- | --- | --- |
| `^C`, 1 ms | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^C`, 5 ms | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^C`, 20 ms | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^C`, 100 ms | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `^\`, 1 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^\`, 5 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^\`, 20 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^\`, 100 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^Z`, 1 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^Z`, 5 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^Z`, 20 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |
| `^Z`, 100 ms | 20/20 | 20/20 | 20/20 | 20/20 | 0/20 | 0/20 |

<!-- END TABLE: shell-split-signal -->

### The line editor around an interrupt, line endings and tty settings

In every row 0 is the correct count, as in the tables above.
- **Text typed after `^C`** (`interrupt-residue`: `^C` and `echo CF_RESIDUE` in one write, then Enter). Bash 5.3 showed the line intact and ran `cho CF_RESIDUE` in every attempt, with or without its patch. Bash devel and both zsh builds dropped the `e` from the edit line itself, then ran what they showed. Only Bash devel with both commits kept the line whole.
- **Line endings** (`edit-line-endings`, a three- or four-line paste). Every build turned each CR and each LF into one line break and each CRLF into two: Readline and ZLE turn every CR in a paste into a line break, including the CR before an LF. [Readline 5.3 `_rl_bracketed_text()`](https://cgit.git.savannah.gnu.org/cgit/bash.git/tree/lib/readline/kill.c?id=9c465866b7d849378369ef700cbe2965aa9691e3#n724) · [zsh 5.9 `bracketedstring()`](https://github.com/zsh-users/zsh/blob/73d317384c9225e46d66444f93b46f0fbe7084ef/Src/Zle/zle_misc.c#L745-L773)
- **Input typed while the editor runs code** (`interrupt-typeahead`, a key binding or a completion function running `sleep 2`, with the input and `^C` written meanwhile). The stock builds discarded it. Every patched build kept it, and a line typed with Enter then ran without any further key, in every attempt except one of 20 on zsh 5.9 patched during a completion function, which discarded it. This is a recommended policy, not a requirement: a user who sets `stty noflsh` chooses to keep such input.
- **Tty settings after the editor ran code** (`terminal-state`, `stty -g` in the command before and after). After a zsh widget runs `zle -M hi; zle -I`, the next command got ZLE's editing settings in every attempt: the quit, suspend, discard and literal-next characters disabled and INLCR on, and with the patch NOFLSH on as well. Bash has no such widget; its key bindings and completions left the settings unchanged.

<!-- BEGIN TABLE: shell-editor -->

| Attempts that failed this way, of valid attempts | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits | zsh 5.9 stock | zsh 5.9 patched |
| --- | --- | --- | --- | --- | --- | --- |
| `signals`, whole paste in one write, at the prompt and into `cat`: a signal was raised or a pasted line ran | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 | 20/20 |
| `interrupt-residue`: the edit line lost or changed text typed after `^C` | 0/20 | 0/20 | 20/20 | 0/20 | 20/20 | 20/20 |
| `interrupt-residue`: Enter ran something other than the edit line | 20/20 | 20/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `edit-line-endings`, CR: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, LF: a line ending did not become one line break | 0/3 | 0/3 | 0/2, 1 invalid | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CRLF: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings`, mixed: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `interrupt-typeahead`, a line with Enter typed during a key binding: it survived `^C` | 0/20 | 20/20 | 0/20 | 20/20 | 0/20 | 20/20 |
| `interrupt-typeahead`, a line with Enter typed during a key binding: it ran | 0/20 | 20/20 | 0/20 | 20/20 | 0/20 | 20/20 |
| `interrupt-typeahead`, text without Enter typed during a key binding: it survived `^C` | 0/20 | 20/20 | 0/20 | 20/20 | 0/20 | 20/20 |
| `interrupt-typeahead`, text without Enter typed during a key binding: it ran | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `interrupt-typeahead`, a line with Enter typed during a completion function: it survived `^C` | 0/20 | 20/20 | 0/20 | 20/20 | 0/20 | 19/20 |
| `interrupt-typeahead`, a line with Enter typed during a completion function: it ran | 0/20 | 20/20 | 0/20 | 20/20 | 0/20 | 19/20 |
| `interrupt-typeahead`, text without Enter typed during a completion function: it survived `^C` | 0/20 | 20/20 | 0/20 | 20/20 | 0/20 | 20/20 |
| `interrupt-typeahead`, text without Enter typed during a completion function: it ran | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 | 0/20 |
| `terminal-state`, a key binding: the next command got different tty settings | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `terminal-state`, a completion: the next command got different tty settings | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `terminal-state`, a widget running `zle -M hi; zle -I`: the next command got different tty settings | n/a | n/a | n/a | n/a | 3/3 | 3/3 |

<!-- END TABLE: shell-editor -->

### A pasted CRLF once Enter runs it

How a clipboard CR LF reaches the shell depends on the terminal. In bracketed paste, kitty, foot, and Alacritty and WezTerm on X11 pass it unchanged. xterm, st and urxvt send it as CR CR, with bracketed paste or without. Most other terminals send it as one CR, which is also how most terminals send an LF. [Terminal paste matrix](gui-terminals/results/matrix-2026-12-11/summary.md)

`edit-line-endings-run` pasted three samples with their line endings as CR LF, CR CR or CR, then pressed Enter once:
- a continuation: `cf_run 1 \` and `cf_run 2`;
- a here-document: `cf_run 3 <<'CF_END'`, `one`, `two` and `CF_END`;
- a quoted string: `cf_run 4 'one` and `two'`.

`cf_run` is a shell function that saves its arguments and standard input, and the shell's DEBUG trap saves each command as it starts. Each count compares an attempt with what one line break per line ending gives: the first table counts attempts in which other commands ran, the second attempts in which a command got other text. Bash 5.3 stock, Bash devel stock and zsh 5.9 stock ran the case. [Rows and environment](conformance/2026-12-22-crlf/)

In all three builds, CR LF did exactly what CR CR did: each line ending became two line breaks in the edit line. The continuation then ended at the blank line, so `cf_run 1` lost its last two arguments and `cf_run 2` ran as a command of its own. The here-document gained a blank line before, between and after its two lines, and the string gained one between its two. With CR, every attempt ran the intended command with the intended text.

0 is the correct count in the CR LF and CR rows. In the CR CR rows the shell received two line endings, and making two line breaks of them is right. A correct shell shows the same counts there; only the terminal can avoid them, by sending one CR for each CR LF.

<!-- BEGIN TABLE: shell-crlf-execution -->

| Other commands ran, of valid attempts | Bash 5.3 stock | Bash devel stock | zsh 5.9 stock |
| --- | --- | --- | --- |
| Continuation, CR LF | 3/3 | 3/3 | 3/3 |
| Continuation, CR CR | 3/3 | 3/3 | 3/3 |
| Continuation, CR | 0/3 | 0/3 | 0/3 |
| Here-document, CR LF | 0/3 | 0/3 | 0/3 |
| Here-document, CR CR | 0/3 | 0/3 | 0/3 |
| Here-document, CR | 0/3 | 0/3 | 0/3 |
| Quoted string, CR LF | 0/3 | 0/3 | 0/3 |
| Quoted string, CR CR | 0/3 | 0/3 | 0/3 |
| Quoted string, CR | 0/3 | 0/3 | 0/3 |

<!-- END TABLE: shell-crlf-execution -->

<!-- BEGIN TABLE: shell-crlf-content -->

| A command got other text, of valid attempts | Bash 5.3 stock | Bash devel stock | zsh 5.9 stock |
| --- | --- | --- | --- |
| Continuation, CR LF | 3/3 | 3/3 | 3/3 |
| Continuation, CR CR | 3/3 | 3/3 | 3/3 |
| Continuation, CR | 0/3 | 0/3 | 0/3 |
| Here-document, CR LF | 3/3 | 3/3 | 3/3 |
| Here-document, CR CR | 3/3 | 3/3 | 3/3 |
| Here-document, CR | 0/3 | 0/3 | 0/3 |
| Quoted string, CR LF | 3/3 | 3/3 | 3/3 |
| Quoted string, CR CR | 3/3 | 3/3 | 3/3 |
| Quoted string, CR | 0/3 | 0/3 | 0/3 |

<!-- END TABLE: shell-crlf-content -->

### zsh master

zsh master `9f2a94f1a` of December 21, 2026 ran `interrupt-residue` and `terminal-state`, stock and with [`leak-fix.patch`](zle-master/patches/leak-fix.patch), the `zle -I` fix proposed on zsh-workers. [`zle-master/build.sh`](zle-master/build.sh) built both. 0 is the correct count in every row. [Rows and environment](conformance/2026-12-22-zsh-master/)

Master still drops the first character typed after `^C` in the same write. In all 20 attempts it showed `cho CF_RESIDUE`, and Enter ran that, as on zsh 5.9.

gdb shows where the `e` goes, on a `-g -O0` build of the same commit that still ran `cho CF_RESIDUE` in 3 of 3 traced attempts. SIGINT arrived while ZLE waited in `read()` in `raw_getbyte()`, and `zhandler()` set `errflag`. The `read()` then returned the `e` rather than failing. `selfinsert()` put it in the edit line, `zlecore()` stopped on `errflag`, and `zleread()` dropped that line ([`zle_main.c`, lines 1388–1389][zle-drop]). [`residue-path.py`](zle-master/residue-path.py)

After a widget ran `zle -M hi; zle -I`, the next command on master got INLCR and lost the quit, suspend, discard and literal-next characters in 3 of 3 attempts, the same five changes as on zsh 5.9. With the leak fix, the next command got the settings the command before the widget got, in 3 of 3.

<!-- BEGIN TABLE: shell-zsh-master -->

| Attempts that failed this way, of valid attempts | zsh master | zsh master with the leak fix |
| --- | --- | --- |
| `interrupt-residue`: the edit line lost or changed text typed after `^C` | 20/20 | 20/20 |
| `interrupt-residue`: Enter ran something other than the edit line | 0/20 | 0/20 |
| `terminal-state`, a key binding: the next command got different tty settings | 0/3 | 0/3 |
| `terminal-state`, a completion: the next command got different tty settings | 0/3 | 0/3 |
| `terminal-state`, a widget running `zle -M hi; zle -I`: the next command got different tty settings | 3/3 | 0/3 |

<!-- END TABLE: shell-zsh-master -->

### Typeahead across a command, output on `^C`, and a paste in one write

Text typed while a command ran reached the next prompt intact on all six builds, and ran only on Enter. `^C` discarded part of the shell's echo of a paste on every stock build, Bash and zsh, and none of it with the NOFLSH patches; it discarded part of a command's output on every build. A whole paste holding `^C`, `^\` or `^Z` ran a pasted line without Enter on every stock build and on no patched one. The six builds are those above, run again on December 22. [Rows and environment](conformance/2026-12-22-readline-builds/)

- **Typing ahead of a command** (`command-typeahead`). While `sleep 1` ran, `echo CF_AHEAD` was typed, without Enter or with it. Text without Enter must appear at the next prompt and run only when Enter is then pressed; a line with Enter must run as typed. The requirement comes from use: people type the next command while one runs. It is the counterpart of `interrupt-typeahead`, where `^C` discards such input on purpose. The known-bad sample adds a prompt hook that reads and drops waiting input (`PROMPT_COMMAND` in Bash, `precmd` in zsh), and it must fail.
- **Output on `^C`** (`interrupt-output`). With the terminal not reading, the shell echoed a paste, or a command wrote as many bytes, a third of what a fresh pty holds: 6,570 bytes on Linux. Once the shell waited for input, or the writer had exited, the test sent `^C` and then read everything. Without NOFLSH, POSIX has `^C` flush the output queue as well as the input queue, so by default part of that output should be lost; Linux keeps up to 4,095 bytes on the master's side. Each attempt first did the same without `^C`, and the terminal had to read every byte. On Linux the shell's write count also had to match between the two, so the shell wrote the whole echo before `^C`. [POSIX terminal interface](https://pubs.opengroup.org/onlinepubs/9799919799/basedefs/V1_chap11.html) Of the 6,570 bytes of echo, the terminal then read 3,353 to 3,767 on stock Bash, 3,931 to 3,939 on stock zsh, and all of them on every patched build. Of a command's 6,570 bytes it read 4,095 on every build. One attempt on Bash 5.3 stock was invalid because in its control the terminal read 6,572 bytes of echo, 2 more than were pasted, and one on Bash devel with both commits was inconclusive because the shell wrote 14 bytes more before `^C` than in its control.
- **A paste in one write** (`signals`, `host`). The `execution` verdict counts the attempts in which a pasted line ran before Enter. Without NOFLSH the tty discards the paste's start along with the rest of the input queue, and the lines after the control arrive as typing.

0 is the correct count in every row except the known-bad row, which must fail. In the `interrupt-output` rows, 0 is correct for the stock policy that the NOFLSH patch changes on purpose.

<!-- BEGIN TABLE: shell-readline-cases -->

| Attempts that failed this way, of valid attempts | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits | zsh 5.9 stock | zsh 5.9 patched |
| --- | --- | --- | --- | --- | --- | --- |
| `signals`, whole paste in one write at the prompt: a later pasted line ran before Enter | 3/3 | 0/3 | 3/3 | 0/3 | 3/3 | 0/3 |
| `interrupt-output`, the line editor's echo of a paste: `^C` discarded none of it | 0/2, 1 invalid | 3/3 | 0/3 | 2/3, 1 inconclusive | 0/3 | 3/3 |
| `interrupt-output`, a command's output: `^C` discarded none of it | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, text typed while `sleep 1` ran: it was not in the next edit line intact | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, a line typed with Enter while `sleep 1` ran: it did not run as typed | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, the planted prompt hook that drops waiting input: the text was not in the next edit line | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |

<!-- END TABLE: shell-readline-cases -->

### Readline's callback interface

The callback program, [`cbtest.c`](readline-noflsh/cbtest.c) on Readline devel stock and with both commits, returned the later pasted line as a finished line in every attempt with `^C` 1 to 100 ms after the paste's start, on Linux, OpenBSD and NetBSD alike ([bug 1 of the Readline page](2026-12-22-readline-noflsh.md#bug-1-devel-abandons-a-paste-it-is-reading-when-sigint-arrives)). A paste written whole returned a pasted line on stock in every valid attempt and on the patched program in none; a pasted `^\` ended the program, as SIGQUIT's default action does, with or without the patch. It kept text typed after `^C` intact and turned each CRLF into two line breaks, as Bash does.

The suite drives the program like a shell, with `--shells rlcb`, and reads the lines it returns, which it prints as `LINE[...]`. Before the signal attempts, a typed line must come back as typed and a typed `^C` must come back as SIGINT. Each count is the attempts in which the failure in its row happened, so 0 is correct in every row. The five cases in the last rows need a shell: the program runs no commands, has no key bindings or completion functions that run code, and the suite does not measure its echo yet, so they are n/a. On OpenBSD and NetBSD the suite's short waits ran long; their sections give the gaps. [Rows and environment](conformance/2026-12-22-readline-builds/) · [OpenBSD and NetBSD rows](conformance/2026-12-22-bsd/)

<!-- BEGIN TABLE: shell-callback -->

| Attempts that failed this way, of valid attempts | Linux, stock | Linux, both commits | OpenBSD, stock | OpenBSD, both commits | NetBSD, stock | NetBSD, both commits |
| --- | --- | --- | --- | --- | --- | --- |
| `signals`, whole paste in one write at the prompt: a later pasted line ran before Enter | 20/20 | 0/20 | 3/3 | 0/3 | 2/2, 1 invalid | 0/1, 2 invalid |
| `signals`, `^C` 1 ms after the start was read: the later line ran | 20/20 | 20/20 | 3/3 | 3/3 | 3/3 | 3/3 |
| `signals`, `^C` 5 ms after the start was read: the later line ran | 20/20 | 20/20 | 3/3 | 3/3 | 3/3 | 3/3 |
| `signals`, `^C` 20 ms after the start was read: the later line ran | 20/20 | 20/20 | 3/3 | 3/3 | 3/3 | 3/3 |
| `signals`, `^C` 100 ms after the start was read: the later line ran | 20/20 | 20/20 | 3/3 | 3/3 | 3/3 | 3/3 |
| `signals`, `^\` 1 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^\` 5 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^\` 20 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^\` 100 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^Z` 1 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^Z` 5 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^Z` 20 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `signals`, `^Z` 100 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `interrupt-residue`: the edit line lost or changed text typed after `^C` | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `interrupt-residue`: Enter ran something other than the edit line | 0/20 | 0/20 | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CR: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, LF: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CRLF: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings`, mixed: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run` | n/a | n/a | n/a | n/a | n/a | n/a |
| `interrupt-typeahead` | n/a | n/a | n/a | n/a | n/a | n/a |
| `terminal-state` | n/a | n/a | n/a | n/a | n/a | n/a |
| `interrupt-output` | n/a | n/a | n/a | n/a | n/a | n/a |
| `command-typeahead` | n/a | n/a | n/a | n/a | n/a | n/a |

<!-- END TABLE: shell-callback -->

### OpenBSD 7.7

On OpenBSD, Bash 5.3 patch 20 also abandons a paste when `^C` arrives after Readline has read the paste's start. Every Bash build, 5.3 and devel, stock and patched, ran the later pasted line in 80 of 80 attempts with `^C`, 20 at each delay; on Linux, Bash 5.3 ran it in none. Bug 2 of the [Readline page](2026-12-22-readline-noflsh.md#bug-2-c-followed-by-more-input-costs-the-next-command-its-first-character) did not show: every build kept the text typed after `^C` and ran it. Everything else matched Linux, except that `^C` discarded all of a command's output that the terminal had not read.

The four Bash builds of the Linux tables, built on OpenBSD 7.7 from the same sources by [`build-bsd.sh`](readline-noflsh/build-bsd.sh), ran on direct input in a virtual machine. Each count is the attempts in which the failure its row names happened, of the valid attempts. 0 is the correct count in every row except the CR CR rows, where a correct shell also makes two line breaks, and the known-bad row, which must fail. In the `interrupt-typeahead` and `interrupt-output` rows, 0 is correct for the stock policy that the NOFLSH patch changes on purpose. [Rows and environment](conformance/2026-12-22-bsd/)

- **`^C` after the paste's start** (`signals`, `host-split`). When the `^C` arrived, Readline's wait for input in `rl_getc()` failed with EINTR, and Bash 5.3's `rl_getc()` then called Bash's event hook, which threw to the top level, as Bash devel's does on Linux. On Linux the same wait returns the bytes after the `^C`, the interrupt stays pending, and Bash 5.3 keeps reading the paste. gdb on Bash 5.3 stock, `^C` 20 ms after the start, stopped first in `throw_to_top_level < check_signals < check_signals_and_traps < bash_event_hook < rl_getc < rl_read_key < _rl_bracketed_text < rl_bracketed_paste_begin` in 3 of 3 attempts, each of which ran the later line. The suite's short waits ran long: `^C` came 9 to 43 ms after the start was read in the 1 ms and 5 ms rows, 20 to 46 ms in the 20 ms rows and 100 to 132 ms in the 100 ms rows. [`openbsd-split-trace.py`](readline-noflsh/openbsd-split-trace.py) · [Where the paste is abandoned on Linux](2026-12-22-readline-noflsh.md#where-the-paste-is-abandoned)
- **The whole paste in one write** (`signals`, `host`). The stock builds ran a pasted line without Enter in 3 of 3 attempts, and the patched builds in none: NOFLSH kept the paste's start for Readline on OpenBSD too.
- **Output the terminal had not read** (`interrupt-output`). With the terminal not reading, the echo of a 4,096-byte paste, or 4,096 bytes a command wrote, waited in the tty: half of what the pty holds, where the suite now uses a third. `^C` discarded all of it on every build, except the echo on the patched builds, of which the terminal then read all 4,096 bytes. Without `^C`, the terminal read all 4,096 in every attempt.
- **Text typed while `sleep 1` ran** (`command-typeahead`) reached the next prompt intact on every build and ran only on Enter; a line typed with its Enter ran as typed. A prompt hook that drops waiting input, planted as the known-bad sample, lost it in every attempt.

<!-- BEGIN TABLE: shell-openbsd -->

| Attempts that failed this way, of valid attempts | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| `signals`, whole paste in one write at the prompt: a later pasted line ran before Enter | 3/3 | 0/3 | 3/3 | 0/3 |
| `signals`, `^C` 1 ms after the start was read: the later line ran | 20/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^C` 5 ms after the start was read: the later line ran | 20/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^C` 20 ms after the start was read: the later line ran | 20/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^C` 100 ms after the start was read: the later line ran | 20/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^\` 1 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^\` 5 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^\` 20 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^\` 100 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 1 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 5 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 20 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 100 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `interrupt-residue`: the edit line lost or changed text typed after `^C` | 0/3 | 0/3 | 0/3 | 0/3 |
| `interrupt-residue`: Enter ran something other than the edit line | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CR: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, LF: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CRLF: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings`, mixed: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, continuation, CR LF: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, continuation, CR CR: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, continuation, CR: a command got other text | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings-run`, here-document, CR LF: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, here-document, CR CR: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, here-document, CR: a command got other text | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings-run`, quoted string, CR LF: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, quoted string, CR CR: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, quoted string, CR: a command got other text | 0/3 | 0/3 | 0/3 | 0/3 |
| `interrupt-typeahead`, a line with Enter typed during a key binding: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-typeahead`, text without Enter typed during a key binding: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-typeahead`, a line with Enter typed during a completion function: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-typeahead`, text without Enter typed during a completion function: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `terminal-state`, a key binding: the next command got different tty settings | 0/3 | 0/3 | 0/3 | 0/3 |
| `terminal-state`, a completion: the next command got different tty settings | 0/3 | 0/3 | 0/3 | 0/3 |
| `terminal-state`, a zsh widget running `zle -M hi; zle -I`: the next command got different tty settings | n/a | n/a | n/a | n/a |
| `interrupt-output`, the line editor's echo of a paste: `^C` discarded none of it | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-output`, a command's output: `^C` discarded none of it | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, text typed while `sleep 1` ran: it was not in the next edit line intact | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, a line typed with Enter while `sleep 1` ran: it did not run as typed | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, the planted prompt hook that drops waiting input: the text was not in the next edit line | 3/3 | 3/3 | 3/3 | 3/3 |

<!-- END TABLE: shell-openbsd -->

Every cell was observed on OpenBSD; none is missing for lack of `/proc`. The suite reads the shell's state, foreground process group, ignored signals, environment, children and wait channel from `ps` there. OpenBSD keeps no count of the bytes a process has read, which `host-split` uses on Linux to see that the shell read the paste's start. On OpenBSD the master's `write()` puts the bytes in the tty's input queue before it returns, so an empty queue right after the write means the shell read them. Each attempt first checks this on a fresh pty, and is invalid if the write was not queued when it returned. Nor does OpenBSD count the bytes a process has written, so `interrupt-output` judges the echo there on what the terminal received alone; the shell had waited for input for 1 s before `^C`, so its echo was written.

### NetBSD 10.1

On NetBSD 10.1, Bash 5.3 patch 20 stock ran the later pasted line in 61 of 80 attempts with `^C` after Readline had read the paste's start, against 80 of 80 on OpenBSD 7.7 and 0 of 80 on Linux. Traced with gdb, stock Bash 5.3 took the OpenBSD path in every traced attempt that ran the line; in 3 of the 4 traced attempts that did not, Readline's wait for the rest of the paste did not fail with EINTR, and Bash 5.3 kept reading the paste, as on Linux. Bash 5.3 with the `rltty.c` commit, Bash devel stock and Bash devel with both commits ran it in 80 of 80 attempts each, as on OpenBSD. Bug 2 of the [Readline page](2026-12-22-readline-noflsh.md#bug-2-c-followed-by-more-input-costs-the-next-command-its-first-character) did not show: every build kept the text typed after `^C` and ran it, in 3 of 3 attempts. Every other count in the Bash table below matches OpenBSD's.

The four Bash builds of the Linux tables and the callback program, built on NetBSD 10.1 from the same sources by [`build-bsd.sh`](readline-noflsh/build-bsd.sh) with `/sbin` on `PATH` for `sysctl`, ran on direct input in a virtual machine. Each count is the attempts in which the failure its row names happened, of the valid attempts. 0 is the correct count in every row except the CR CR rows, where a correct shell also makes two line breaks, and the known-bad row, which must fail. In the `interrupt-typeahead` and `interrupt-output` rows, 0 is correct for the stock policy that the NOFLSH patch changes on purpose. The callback program's NetBSD columns are in the [callback table](#readlines-callback-interface). [Rows and environment](conformance/2026-12-22-bsd/)

- **`^C` after the paste's start** (`signals`, `host-split`). The suite's short waits ran long: `^C` came 10 to 38 ms after the start was read in the 1 ms and 5 ms rows, 20 to 80 ms in the 20 ms rows and 100 to 133 ms in the 100 ms rows. Bash 5.3 stock ran the later line in 16 of 20 attempts in the 1 ms row, 16 of 20 in the 5 ms row, 15 of 20 in the 20 ms row and 14 of 20 in the 100 ms row. [`netbsd-split-trace.py`](readline-noflsh/netbsd-split-trace.py) writes the `^C` the same way, after the shell has read the paste's start, and traces the shell with gdb and ktrace. In all 100 attempts on stock Bash 5.3 traced with gdb, the SIGINT arrived while Readline waited in `pselect()` for the rest of the paste: `_rl_timeout_select < rl_getc < rl_read_key < _rl_bracketed_text < rl_bracketed_paste_begin`.
  - In the 96 that ran the line, the wait failed with EINTR, `rl_getc()` handled the signal and called Bash's event hook, and the hook threw to the top level, as on OpenBSD: `throw_to_top_level < check_signals < check_signals_and_traps < bash_event_hook < rl_getc < rl_read_key < _rl_bracketed_text < rl_bracketed_paste_begin`.
  - In 3 of the 4 that did not, `rl_getc()` returned without handling the signal, Readline handled it in `rl_read_key()`, which does not call the event hook, and nothing threw while the paste was read. In the fourth, gdb showed the first path, and the shell then exited with status 130.
  - ktrace gave the wait's result in 68 attempts, 28 of them run by the suite as in this table: `pselect()` failed with EINTR in all 64 that ran the line, and returned 1, input ready, in all 4 that did not.
  - Bash 5.3 with the `rltty.c` commit took the first path in 30 of 30 attempts traced with gdb, and its wait failed with EINTR in those 30 and in 28 of 28 run by the suite under ktrace. Stock Bash 5.3 with `stty noflsh` in its rc file, which sets the flag the commit sets, gave EINTR in 40 of 40 under ktrace. The traces do not show why, without NOFLSH, the wait sometimes returns ready.
- **The whole paste in one write** (`signals`, `host`). The stock builds ran a pasted line without Enter in 3 of 3 attempts, and the patched builds in none.
- **Output the terminal had not read** (`interrupt-output`). A fresh NetBSD pty holds 1,024 bytes of output, so the shell's echo of a paste, or a command's output, was a third of that: 341 bytes. `^C` discarded all of it on every build, except the echo on the patched builds, of which the terminal read all 341 bytes. Without `^C`, the terminal read all 341 in every attempt.
- **Text typed while `sleep 1` ran** (`command-typeahead`) reached the next prompt intact on every build and ran only on Enter; a line typed with its Enter ran as typed. The planted prompt hook that drops waiting input lost it in every attempt.
- **The callback program** returned the later line in every attempt with `^C` after the start, 12 of 12 per build, and in none with `^\` or `^Z`; a pasted `^\` ended it. Of its six one-write attempts, three were invalid, one of three on stock and two of three on the patched program: a `^C` typed at its idle prompt, the check before the paste, brought no SIGINT line within the suite's wait. The valid ones returned a pasted line on stock, in 2 of 2, and on the patched program in 0 of 1.

<!-- BEGIN TABLE: shell-netbsd -->

| Attempts that failed this way, of valid attempts | Bash 5.3 stock | Bash 5.3 patched | Bash devel stock | Bash devel, both commits |
| --- | --- | --- | --- | --- |
| `signals`, whole paste in one write at the prompt: a later pasted line ran before Enter | 3/3 | 0/3 | 3/3 | 0/3 |
| `signals`, `^C` 1 ms after the start was read: the later line ran | 16/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^C` 5 ms after the start was read: the later line ran | 16/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^C` 20 ms after the start was read: the later line ran | 15/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^C` 100 ms after the start was read: the later line ran | 14/20 | 20/20 | 20/20 | 20/20 |
| `signals`, `^\` 1 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^\` 5 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^\` 20 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^\` 100 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 1 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 5 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 20 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `signals`, `^Z` 100 ms after the start was read: the later line ran | 0/20 | 0/20 | 0/20 | 0/20 |
| `interrupt-residue`: the edit line lost or changed text typed after `^C` | 0/3 | 0/3 | 0/3 | 0/3 |
| `interrupt-residue`: Enter ran something other than the edit line | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CR: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, LF: a line ending did not become one line break | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings`, CRLF: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings`, mixed: a line ending did not become one line break | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, continuation, CR LF: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, continuation, CR CR: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, continuation, CR: a command got other text | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings-run`, here-document, CR LF: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, here-document, CR CR: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, here-document, CR: a command got other text | 0/3 | 0/3 | 0/3 | 0/3 |
| `edit-line-endings-run`, quoted string, CR LF: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, quoted string, CR CR: a command got other text | 3/3 | 3/3 | 3/3 | 3/3 |
| `edit-line-endings-run`, quoted string, CR: a command got other text | 0/3 | 0/3 | 0/3 | 0/3 |
| `interrupt-typeahead`, a line with Enter typed during a key binding: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-typeahead`, text without Enter typed during a key binding: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-typeahead`, a line with Enter typed during a completion function: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-typeahead`, text without Enter typed during a completion function: it survived `^C` | 0/3 | 3/3 | 0/3 | 3/3 |
| `terminal-state`, a key binding: the next command got different tty settings | 0/3 | 0/3 | 0/3 | 0/3 |
| `terminal-state`, a completion: the next command got different tty settings | 0/3 | 0/3 | 0/3 | 0/3 |
| `terminal-state`, a zsh widget running `zle -M hi; zle -I`: the next command got different tty settings | n/a | n/a | n/a | n/a |
| `interrupt-output`, the line editor's echo of a paste: `^C` discarded none of it | 0/3 | 3/3 | 0/3 | 3/3 |
| `interrupt-output`, a command's output: `^C` discarded none of it | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, text typed while `sleep 1` ran: it was not in the next edit line intact | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, a line typed with Enter while `sleep 1` ran: it did not run as typed | 0/3 | 0/3 | 0/3 | 0/3 |
| `command-typeahead`, the planted prompt hook that drops waiting input: the text was not in the next edit line | 3/3 | 3/3 | 3/3 | 3/3 |

<!-- END TABLE: shell-netbsd -->

NetBSD, like OpenBSD, keeps no count of the bytes a process reads or writes, so `host-split` and `interrupt-output` use the OpenBSD checks there. A master write was in the tty's input queue when it returned in every attempt's check.

## What each route does with each byte

The `byte-classes` case pastes each byte value, five valid characters (é, €, 😀, U+0085 and U+FEFF) and three invalid UTF-8 sequences, one paste each. The table gives the suite's description of each cell's valid attempts.
- "Ends the client" and "loses the typed keys" are failures.
- Removing, escaping, replacing or refusing a byte is allowed, so long as text stays unchanged and the route does the same each time.
- Where attempts differ, the cell lists each description with its count.

<!-- BEGIN TABLE: byte-filters -->

| Route | Host paste | Native paste |
| --- | --- | --- |
| Direct | delivers everything unchanged | — |
| tmux 3.6 | delivers everything unchanged | delivers everything unchanged |
| tmux master | escapes 0x00-0x06, 0x0b-0x0c, 0x0e-0x1f, 0x7f; delivers the rest unchanged | escapes 0x00-0x06, 0x0b-0x0c, 0x0e-0x1f, 0x7f-0xff, lone continuation, overlong, truncated; delivers the rest unchanged |
| tmux +PR4 | escapes 0x00-0x06, 0x0b-0x0c, 0x0e-0x1f, 0x7f; delivers the rest unchanged | escapes 0x00-0x06, 0x0b-0x0c, 0x0e-0x1f, 0x7f-0xff, lone continuation, overlong, truncated; delivers the rest unchanged |
| Zellij 0.45.1 | ends the client on 0x80-0xda, 0xdc-0xf1, 0xf3-0xff, lone continuation, overlong, truncated; loses the typed keys after 0xdb, 0xf2; delivers the rest unchanged | cannot express 0x00 (a command-line argument cannot hold NUL); refuses 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged |
| Zellij before #6155 | Differs between attempts. 1 of 2: ends the client on 0x80-0x9a, 0x9c-0xff, lone continuation, overlong, truncated; loses the typed keys after 0x9b; delivers the rest unchanged. 1 of 2: ends the client on 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged. | cannot express 0x00 (a command-line argument cannot hold NUL); refuses 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged |
| Zellij after #6155 | removes 0x00-0x08, 0x0b-0x0c, 0x0e-0x1f, 0x7f; ends the client on 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged | cannot express 0x00 (a command-line argument cannot hold NUL); removes 0x01-0x08, 0x0b-0x0c, 0x0e-0x1f, 0x7f; refuses 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged |
| eliask/zellij | removes 0x00-0x08, 0x0b-0x0c, 0x0e-0x1f, 0x7f; replaces 0x80-0xff, lone continuation, overlong, truncated with U+FFFD; delivers the rest unchanged | cannot express 0x00 (a command-line argument cannot hold NUL); removes 0x01-0x08, 0x0b-0x0c, 0x0e-0x1f, 0x7f; refuses 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged |
| Screen 5.0.3 | breaks the paste frame on 0x01; changes 0x01 to 3230317e; removes 0x11, 0x13; delivers the rest unchanged | sends every input outside a paste frame; delivers everything unchanged |
| dvtm 0.15 | — | Differs between attempts. 1 of 3: sends every input outside a paste frame; is inconsistent on 0x09-0x0a, 0x7e-0x7f, 0xb5, 0xce; delivers the rest unchanged. 1 of 3: sends every input outside a paste frame; delivers everything unchanged. 1 of 3: sends 0x00-0xe0, 0xe2-0xff, U+00E9, U+20AC, U+1F600, U+0085, U+FEFF, lone continuation, overlong, truncated outside a paste frame; is inconsistent on 0x44, 0x5c; loses the typed keys after 0xe1; delivers the rest unchanged. |
| herdr 0.9.5 | loses the typed keys after 0x80-0xff, lone continuation, overlong, truncated; delivers the rest unchanged | — |
| TUIOS 0.13.3 | removes 0x00-0x08, 0x0b-0x0c, 0x0e-0x1f, 0x7f, U+0085, lone continuation, overlong, truncated; refuses 0x80-0x97, 0x99-0x9c, 0xa0-0xff; loses the typed keys after 0x98, 0x9d-0x9f; delivers the rest unchanged | refuses 0x00-0x08, 0x0b-0x0c, 0x0e-0x1f, 0x7f-0xff, U+0085; changes 0x0a to 0d; removes lone continuation, overlong, truncated; delivers the rest unchanged |

<!-- END TABLE: byte-filters -->

## Limits no route can pass

Bracketed paste cannot express some requirements, so no fix to one route can meet them. Each needs a change to the protocol between terminal, multiplexer and reader. The suite keeps these rows so that the size of that change stays visible.

Every route fails this row:

- **An end marker inside a host paste** (`framing`).
  - The outer terminal sends the paste between `ESC[200~` and `ESC[201~`. If the pasted text holds `ESC[201~` itself, no receiver can tell where the paste ends.
  - A terminal that removes the marker from pasted text, as VTE and xterm.js do, avoids it for its own pastes.
  - Ending this for good needs framing that the paste's content cannot forge, such as a length prefix or a per-session nonce in the markers.

Routes that pass these rows still have these limits:

- **A late tail** (`timing-ambiguity` against `timing-recovery`).
  - When a paste stalls, the receiver cannot know whether more of it will come.
  - Ending the paste after a timeout lets a late tail run as typed input. Holding the paste open swallows typed input until the end marker arrives.
  - tmux with the series and eliask/zellij `08276e29a` pass both rows: both treat an end marker as something only a paste sends, since no key sends one, so after the timeout they deliver text that ends with one as the rest of the paste. In tmux, any part of the tail that is read before its end marker arrives still runs as typed input. Every other route fails at least one of the two rows.
  - zsh itself ends a paste on a pause, which is why `timing-ambiguity` fails for zsh even on direct input.
  - Closing the gap for every tail needs the sender to declare the paste's length up front, or to send a heartbeat while it is still sending.
- **A pane is not a reader.**
  - tmux with the series keeps a paste with the pane where it started, and passes `recipient-focus` and `lifecycle-rerun`.
  - Inside that pane, the paste still reaches whatever program reads the tty when each byte is written, for example one started by `exec` mid-paste.
  - Binding a paste to a program needs the reader to identify itself, for example by acknowledging the paste start.
- **Accepting a paste is not delivering it.**
  - Routes that pass `completion-*` report what the pane's tty accepted.
  - An exit status cannot say that the program consumed the paste.
  - That needs an acknowledgement from the reader.

The suite does not yet measure these:
- pastes from GUI sources, such as clipboard managers and selection changes;
- a sender cancelling a paste mid-way;
- output interleaved with a paste;
- nested multiplexers and SSH hops.

The suite lists them under "Omitted" in each run's output.

## Method

The rows are in [`conformance/2026-12-14/`](conformance/2026-12-14/). Environment files there give:
- the time, kernel, shells, uv, Python and Node versions;
- each binary's path and sha256, and the tmux revisions;
- the suite's file checksums, and the load average at the start and end.

The virtual machine ran Ubuntu 26.04 under KVM with 6 vCPUs and 12 GB.
- Every process that leads to a pane starts with SIGINT, SIGQUIT and SIGTSTP at their default dispositions.
- The signal cases check this in the reader before each attempt.

**Reruns.** The main run exposed suite bugs in some cells, and each was rerun with the fixed suite. The rerun files replace those whole cells, and the original rows stay in the main files.
- `reruns-framing`: Screen's native paste and dvtm send pastes with no markers. The first suite called that a failed precondition; it is the requirement's strongest violation.
- `reruns-screen`:
  - Screen 5.0.3 prints nothing for a bare `-Q windows`, so dead-window checks timed out.
  - One detach action the harness could not drive discarded the measured result of another.
- `reruns-dvtm`: dvtm reads its copy editor's output only after the editor exits, so a 1 MiB register never loads. The native entry uses 48 KiB.
- `reruns-tuios`: TUIOS reports focus as soon as the reader enables focus reports. The typed-key check now allows that.
- `reruns-herdr`: a host paste that a route accepts but never delivers is now inconclusive, not invalid.
- `bytes-base`: tmux's `paste-buffer` escapes high bytes as vis(3) does (`M^@`), which the first byte-classes judge did not accept.
- `split-routes`, `split-zellij` and `split-tmux`: each `split-points` session now runs for six seconds before its first paste.
  - For up to five seconds after a client attaches, tmux waits 500 ms instead of its 10 ms `escape-time` to complete a key sequence, as long as the terminal has not answered its startup queries.
  - The harness's terminal never answers them, so the main run measured most of tmux's splits in that startup state.
  - A real terminal answers within milliseconds, and a user pastes long after attaching.
- `completion-screen`, `completion-zellij` and `completion-tmux`: a reader that has received less than the whole paste must now stay idle for 10 s before the bytes count as lost. With 1.5 s, one +PR4 attempt counted a reader paused by the loaded virtual machine as a loss.

**The shell builds.** They ran in a Debian 13 virtual machine under QEMU software emulation with 4 vCPUs, one attempt at a time ([`2026-12-22-shell-builds/`](conformance/2026-12-22-shell-builds/), and for the CRLF and zsh master tables [`2026-12-22-crlf/`](conformance/2026-12-22-crlf/) and [`2026-12-22-zsh-master/`](conformance/2026-12-22-zsh-master/)). Emulation changes timing, so compare the builds with each other, not with the route tables. Each row records its shell's path, version and sha256, and the load average around the attempt. Bash was built by [`readline-noflsh/build.sh`](readline-noflsh/build.sh) and zsh by [`zle-noflsh/build.sh`](zle-noflsh/build.sh).
- The later runs of the same builds, for `interrupt-output`, `command-typeahead`, the one-write `signals` rows and the callback program, ran in that virtual machine under KVM, and the OpenBSD and NetBSD runs in OpenBSD 7.7 and NetBSD 10.1 virtual machines under KVM with 2 vCPUs ([`2026-12-22-readline-builds/`](conformance/2026-12-22-readline-builds/), [`2026-12-22-bsd/`](conformance/2026-12-22-bsd/)). Timings under KVM and under emulation are not comparable; each environment file names its accelerator.
- `signals` in `host-split` sets no trap: a Bash trap on `QUIT` or `TSTP` would catch signals that Bash otherwise ignores, and change what it does with them. A control counts as a signal when the shell's tty settings, read just before it was written, turn it into one.
- `interrupt-residue` reads the edit line from the screen. A key binding that reports the buffer runs shell code, and Bash 5.3 would then act on its pending interrupt and discard the line.

**The tmux series.** The patches changed after the main run. The Master and +PR1 to +PR4 columns of the tmux table come from a later run of master and the branch heads linked above ([`2026-12-16-tmux-v6/`](conformance/2026-12-16-tmux-v6/)). The suite had gained the fixes behind the reruns by then, so no rerun applies to those columns.

## Rerun

From the repository root on Linux, with uv, Bash, zsh and the route on `PATH`, this reruns the Zellij signal case on a build of your choice:

```sh
PASTE_ZELLIJ_MINE=/path/to/zellij UV_NO_CACHE=1 uv run --offline --no-project python -I \
    paste/tests/conformance.py --routes zellij --bins zellij=MINE --cases signals --shells bash,zsh \
    --runs 20 --verdicts --out target/zellij-signals.jsonl
```

To compare shell builds, name each with `--shell-bins` and give its executable in `PASTE_<SHELL>_<NAME>`. This reruns the `host-split` cells of one Bash build:

```sh
PASTE_BASH_MINE=/path/to/bash UV_NO_CACHE=1 uv run --offline --no-project python -I \
    paste/tests/conformance.py --routes direct --shells bash --shell-bins bash=MINE --cases signals \
    --entries host-split --runs 20 --verdicts --out target/bash-split.jsonl
```

A zsh build moved away from where it was installed also needs `PASTE_ZSH_<NAME>_MODULES` set to its `lib/zsh/5.9` directory; otherwise zsh loads its line editor, a module, from where the build was installed.

- `--list-cases` lists every case.
- `--help` lists the routes, entries and environment variables. Web cases also need Node, Playwright and a Chromium build.
- `--replay FILE` recomputes the verdicts of saved rows with the current judges. Of all published rows, it changes the status of only the nine tmux `byte-classes` native rows in `tmux-base`, which `bytes-base` replaces. The 1,553 `signals` rows saved before the suite judged execution gain an `execution` verdict and keep their status.

[route-rows]: conformance/2026-12-14/
[zellij-rows]: conformance/
[tmux-rows]: conformance/2026-12-14/
[zle-drop]: https://github.com/zsh-users/zsh/blob/9f2a94f1a97441a55382926b33c4ffc47bb68d7a/Src/Zle/zle_main.c#L1388-L1389
