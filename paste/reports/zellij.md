# Zellij: close the paste gaps left after #6155

Since [#6155][zellij-6155], Zellij main removes control bytes from a paste before writing it to a pane. That fixed the pasted interrupt, quit and suspend characters in [#6114][zellij-6114], along with pasted erase and flow-control characters.

Several gaps remain:
- Remapped tty settings still turn a paste into a signal.
- Invalid UTF-8 at the end of a paste ends the client and the web server.
- The web client still ends a paste at an embedded end marker ([#5997][zellij-5997]).
- Reports and kitty-encoded keys are decoded before the paste is recognized.
- A CLI paste goes into the field the attached client is editing; #6155 introduced this.
- `zellij action paste` exits 0 when the paste was not delivered.

The integrity fork, [eliask/zellij][zellij-fork], closes all of these. [Before and after #6155][zellij-table]

## What #6155 fixed

- The server's single paste path removes C0 controls and DEL before framing ([`adjust_paste`][adjust-paste]).
- Pasted signal, erase and flow-control characters no longer act on the pane's tty.
- A paste into a held pane no longer reruns it.
- A pasted `^C` no longer closes a floating pane.
- A paste no longer answers a confirmation prompt.

## What still fails

Each item names the eliask/zellij change that fixes it. eliask/zellij passes every case below. [Results][zellij-table]

- **Remapped tty settings.** With `stty intr %` or `stty istrip`, a pasted `%` or a UTF-8 byte still raises a signal. eliask/zellij refuses a marked paste that the pane's tty could turn into a signal. [Remapped characters][fork-remap] · [Seven-bit input][fork-istrip]
- **Invalid UTF-8.** termwiz's paste parser advances by the length of the decoded string, not by the bytes it read ([`input.rs`][termwiz-advance]). A paste ending in an invalid byte trips `assertion failed: mid <= self.len()`. That ends the native client, and ends the web server for any logged-in web client, including one with a read-only token. eliask/zellij advances by the byte index. [eliask/zellij change][fork-advance]
- **The web client.**
  - The browser client forwards `ESC[201~` inside pasted text, so the [#5997][zellij-5997] case still ends a paste early.
  - When a paste and a key arrive in one WebSocket frame, every non-character key carries the whole frame as its raw bytes ([`parse_stdin`][parse-stdin]). The unfiltered paste therefore reaches the pane a second time.
  - eliask/zellij drops the markers in the browser and keeps the paste out of other keys' raw bytes. [Browser markers][fork-web-markers] · [Raw bytes][fork-web-raw]
- **Decoding order.** The native client removes host replies and focus reports, and tries the kitty keyboard parser, before termwiz recognizes a paste ([`stdin_handler.rs`][stdin-order]). A focus report inside a paste disappears. A kitty-encoded Ctrl+C read on its own reaches the pane as a real `^C`. [eliask/zellij change][fork-decoding]
- **CLI paste into fields.** An untargeted `zellij action paste` now follows the last client's input mode ([`screen.rs`][cli-route]). It types into a tab, pane, search or session name being edited. Before #6155 it went to the pane.
- **Edit keys.** A pasted lone DEL, BS or NUL still edits those fields.
- **Exit status.**
  - `zellij action paste` exits 0 for a missing pane, a partial delivery and synchronized panes that did not all receive the paste.
  - Above 10 MiB of pending input, the [pty writer][pty-writer] discards the whole queue and still reports success.

## What no build fixes yet

- A paste goes to the pane focused when it ends, not the pane focused when it began.
- A paste whose end marker never arrives holds later input indefinitely.
- A paste whose start marker is split across two reads, after its first one or two bytes, is not recognized as a paste. Its markers and text reach the pane as typed input, so the filter does not apply. A split after `ESC [` also injects a focus-out and a focus-in report. [Split pastes][zellij-table]

[zellij-6155]: https://github.com/zellij-org/zellij/pull/6155
[zellij-6114]: https://github.com/zellij-org/zellij/issues/6114
[zellij-5997]: https://github.com/zellij-org/zellij/issues/5997
[zellij-fork]: https://github.com/eliask/zellij/tree/aa4bda7dd
[zellij-table]: ../evidence/2026-12-14-conformance.md#zellij-before-and-after-6155
[adjust-paste]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/panes/terminal_pane.rs#L372-L391
[termwiz-advance]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-utils/src/vendored/termwiz/input.rs#L1690-L1697
[parse-stdin]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-client/src/web_client/message_handlers.rs#L238-L249
[stdin-order]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-client/src/stdin_handler.rs#L136-L215
[cli-route]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/screen.rs#L15097-L15125
[pty-writer]: https://github.com/zellij-org/zellij/blob/f5cd002b5/zellij-server/src/pty_writer.rs#L85-L97
[fork-remap]: https://github.com/eliask/zellij/commit/0c60b55fb
[fork-istrip]: https://github.com/eliask/zellij/commit/c4b878f1f
[fork-advance]: https://github.com/eliask/zellij/commit/6012581c7
[fork-web-markers]: https://github.com/eliask/zellij/commit/a2cb1dd35
[fork-web-raw]: https://github.com/eliask/zellij/commit/8cd8e2622
[fork-decoding]: https://github.com/eliask/zellij/commit/163007dca
