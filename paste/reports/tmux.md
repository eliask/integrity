# tmux: finish treating outer-terminal pastes as text

tmux master escapes control characters in a bracketed paste from the outer terminal. That came from nicm's change ([44854257][nicm-change]), imported in place of [PR #6006][tmux-6006], and it fixes the pasted interrupt, quit and suspend characters of [#6003][tmux-6003].

Pasted input still misbehaves in other ways:
- It still acts as keys in prompts, menus and dead panes.
- Terminal reports and focus events inside a paste are still decoded.
- A paste whose end marker is lost never ends in the pane. tmux stops treating input as paste on the next key more than five seconds after the start, but sends the pane no end marker.
- A paste follows focus to another pane.
- A remapped `intr` or `ISTRIP` still turns a paste into a signal.

[PR #6029][tmux-6029] fixes the first two. After nicm's review it leaves a lost end marker as on master: his view is that applications must handle a missing or unexpected end marker, which can happen without tmux too. The others can follow as separate changes. [Stage-by-stage results][stages] · [Conformance by stage][tmux-table]

## PR #6029

- The paste markers are recognized before keys and terminal replies, and the text between them is never decoded as keys.
- A paste goes into a text prompt up to its first control character. Confirmation, single-key and numeric prompts, menus, dead panes and display-panes ignore it.
- An end marker that arrives outside a paste goes to the active pane if that pane has bracketed paste on, as on master, but never to a prompt, menu or binding.
- A partial marker or Escape left at the end of a paste becomes pasted text after the usual wait, so it cannot combine with the next typed key.

## Later changes

The first version of the series had three more patches, built on a first patch that ended stalled pastes itself ([series][series]):
- **Ending a paste after five seconds without input** went with that timer.
- **Keeping a paste with the panes that received its start**, across pane, window and session changes, respawn, synchronized panes, `paste-buffer`, detach, lock and suspend, is to be reworked on the revised first patch.
- **Refusing a paste when the pane's tty could turn it into a signal** (a remapped `intr`, `quit` or `susp`, or `ISTRIP`) needs tmux to read the pane's termios. nicm has argued against that, so it is a question for him first.
- **Keeping pasted and typed keys in order while `wait-for` blocks the command queue** was split out of the first patch and can go separately.

## What remains

- **A lost end marker.** tmux stops treating input as paste on the next key after five seconds, but the program in the pane receives no end marker and keeps treating typed keys as paste until its own recovery, if it has one. [Limits no route can pass][limits]
- **A paste split inside its start marker becomes typed input.**
  - tmux waits only its 10 ms `escape-time` for the rest of a key sequence.
  - If the outer terminal's paste reaches tmux in two reads, and the first ends inside `ESC[200~`, the paste and its markers arrive as typed keys. That can happen over a slow SSH link.
  - A kitty-encoded Ctrl+C inside such a paste then reaches the pane as a real `^C`.
  - The end marker still reaches the pane, so the pane is not left inside a paste.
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
