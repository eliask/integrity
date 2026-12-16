# tmux: finish treating outer-terminal pastes as text

tmux master escapes control characters in a bracketed paste from the outer terminal. That came from nicm's change ([44854257][nicm-change]), imported in place of [PR #6006][tmux-6006], and it fixes the pasted interrupt, quit and suspend characters of [#6003][tmux-6003].

Pasted input still misbehaves in other ways:
- It still acts as keys in prompts, menus and dead panes.
- Terminal reports and focus events inside a paste are still decoded.
- A paste whose end marker is lost never ends in the pane. tmux stops treating input as paste on the next key more than five seconds after the start, but sends the pane no end marker.
- A paste follows focus to another pane.
- A remapped `intr` or `ISTRIP` still turns a paste into a signal.

Four patches fix these in dependency order. The first is open as [PR #6029][tmux-6029], which links the other three. [Stage-by-stage results][stages] · [Conformance by stage][tmux-table] · [Patch series][series]

## The four patches

1. **Treat bracketed paste as text in key handling.**
   - The paste markers are recognized before keys and terminal replies, and the text between them is never decoded as keys.
   - A paste goes into a text prompt up to its first control character. Confirmation, single-key and numeric prompts, menus, dead panes and display-panes ignore it.
   - Pasted keys keep their order with typed keys while `wait-for` blocks the command queue.
   - A paste still open five seconds after it began gets an end marker.
   - An end marker that arrives outside a paste goes to the pane, as on master, but never to a prompt, menu or binding. No key sends one, so it means the start arrived as typed keys.
2. **End a bracketed paste after five seconds without input.** The limit counts from the last byte, so a slow paste stays text.
3. **Keep a bracketed paste with its original recipients.**
   - The panes that received the start keep the paste when the active pane, window or session changes.
   - A popup's paste skips the synchronized panes behind it.
   - A competing paste, from another client or from `paste-buffer`, is refused.
   - Detach, lock and suspend close the paste.
4. **Refuse a paste when the pane's tty could turn it into a signal.** This covers a remapped `intr`, `quit` or `susp`, and `ISTRIP`, which turns a UTF-8 byte into a control. nicm has argued against this one, so it comes last and stands alone.

## What the series trades

- **A late tail.** After five seconds of silence, the paste ends. No key sends an end marker, so a later tail that brings the end marker is still delivered as paste. Any part of the tail read before its end marker arrives runs as typed input. On master, tmux itself stops treating input as paste on the next key after five seconds, but the program in the pane receives no end marker and keeps treating typed keys as paste until its own recovery, if it has one. [Limits no route can pass][limits]
- **The first patch alone.** It ends a paste five seconds after the start, not after the last byte, so a slow paste is cut. The second patch fixes this.

## What remains

- **A paste split inside its start marker becomes typed input.**
  - tmux waits only its 10 ms `escape-time` for the rest of a key sequence.
  - If the outer terminal's paste reaches tmux in two reads, and the first ends inside `ESC[200~`, the paste and its markers arrive as typed keys. That can happen over a slow SSH link.
  - A kitty-encoded Ctrl+C inside such a paste then reaches the pane as a real `^C`.
  - The end marker still reaches the pane, so the pane is not left inside a paste. One case remains: after a paste has timed out, tmux drops the next end marker that arrives on its own as that paste's late end, so a split paste that follows can leave the pane inside it.
  - Waiting longer when the pending bytes are `ESC [` and the start of `200~` would fix every split except the one right after `ESC`, without delaying a typed Escape. [Split pastes by route][split]
- `paste-buffer` exits 0 when the reader takes part of the paste and then exits.
- `send-keys` to a dead pane exits 0.
- An end marker inside the outer terminal's paste ends it early. Only the outer terminal can prevent that.

[tmux-6029]: https://github.com/tmux/tmux/pull/6029
[nicm-change]: https://github.com/tmux/tmux/commit/44854257
[tmux-6003]: https://github.com/tmux/tmux/issues/6003
[tmux-6006]: https://github.com/tmux/tmux/pull/6006
[stages]: ../evidence/2026-12-15-tmux-stages.md
[tmux-table]: ../evidence/2026-12-14-conformance.md#tmux-stage-by-stage
[series]: https://github.com/eliask/tmux/commits/ca0b8c901c7dc7890eabb0bdc7ac088d56ad83dc
[limits]: ../evidence/2026-12-14-conformance.md#limits-no-route-can-pass
[split]: ../evidence/2026-12-14-conformance.md#tmux-stage-by-stage
