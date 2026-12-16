# tmux paste handling, stage by stage

tmux master already treats a pasted `^C` as text: nicm's change escapes control characters in pasted text it writes to a pane. The rest of tmux still parses a paste as keys.

The first patch, open as [PR #6029](https://github.com/tmux/tmux/pull/6029), was revised after review, and [its results](#pr1-as-revised-after-review) come first. The rest of the page measures the first version of a four-patch series, which passes every probe: prompts, menus, dead panes, terminal replies, recipients, detach, a remapped `intr` and `ISTRIP`. Each of those patches passes tmux's own full regress suite, apart from single failures of upstream tests that do not involve paste and pass when rerun. The later patches were built on the first version of PR1 and are being reworked.

This page measures each property at each build with a small probe of its own. [The conformance suite](2026-12-14-conformance.md#tmux-stage-by-stage) measures the first-version builds against the cases it shares with other multiplexers.

## PR1 as revised after review

[`76e0a9df`](https://github.com/eliask/tmux/commits/76e0a9dfda4d9664f41d017132c62935352a3ea3) on master [`a2302ae0`](https://github.com/tmux/tmux/commit/a2302ae0e74daa935401ad0134f65aaa2cdbd853). Its first commit is nicm's regress tests from #6006. Compared with the first version below:
- It has no paste timer of its own. A paste whose end marker is lost ends as on master: tmux handles the next key after five seconds normally, and the pane gets no end marker. So rows 16–18 and 29 fail as on master.
- A partial marker or Escape left at the end of a paste becomes pasted text after the usual wait, so it cannot combine with the next typed key.
- Keeping pasted and typed keys in order while `wait-for` blocks the command queue is left out, so rows 15 and 15b fail.

Rows 19–26 and 30 need the later patches.

<!-- BEGIN TABLE: tmux-revised-probes -->

| Probe | Property | Master a2302ae0 | Revised PR1 |
| --- | --- | --- | --- |
| `01-signals-text` | A pasted `^C`, `^\` or `^Z` reaches the pane as text | 3/3 | 3/3 |
| `02-popup-signals-text` | The same in a `display-popup -E` popup | 3/3 | 3/3 |
| `03-popup-cancel` | A pasted `^C` does not cancel a popup | 3/3 | 3/3 |
| `04-replies` | A pasted terminal reply (DSR 997 theme) does not update tmux state | 0/3 | 3/3 |
| `05-focus` | A pasted focus report does not change focus state | 0/3 | 3/3 |
| `06-mouse` | A pasted mouse report does not run mouse handling | 3/3 | 3/3 |
| `07-prefix` | A paste after the prefix does not run a binding | 3/3 | 3/3 |
| `08-markers-bypass` | The paste markers bypass `Any` and `user-keys` bindings | 0/3 | 3/3 |
| `09-prompt-enter` | A pasted Enter does not submit the command prompt | 0/3 | 3/3 |
| `10-confirm` | Pasted text does not answer `confirm-before` | 0/3 | 3/3 |
| `11-menu` | Pasted text does not select a menu item | 0/3 | 3/3 |
| `12-dead-pane` | A paste does not close or respawn a dead pane | 0/3 | 3/3 |
| `13-prompt-text` | A paste into a text prompt is text up to the first control | 0/3 | 3/3 |
| `14-incremental` | The incremental prompt takes the paste as one edit | 0/3 | 3/3 |
| `15-queue-order` | A held paste and a typed key keep their order while `wait-for` blocks | 0/3 | 0/3 |
| `15b-queue-order-typed-first` | A typed key and a later paste keep their order while `wait-for` blocks | 0/3 | 0/3 |
| `16-slow-paste` | A slow paste (gaps under 5 s, over 5 s in all) stays text | 0/10 | 0/10 |
| `17-idle-timeout` | An unfinished paste ends after 5 s with no further input | 0/10 | 0/10 |
| `18-end-to-origin` | The missing end goes to the pane that got the start | 0/10 | 0/10 |
| `19-select-pane` | The paste stays with its pane across `select-pane` | 0/3 | 0/3 |
| `20-switch-client` | The paste stays with its pane across `switch-client` | 0/3 | 0/3 |
| `21-respawn` | A respawned pane does not get the rest of the old paste | 0/3 | 0/3 |
| `22-popup-sync` | A popup's paste does not reach synchronized panes behind it | 0/3 | 0/3 |
| `23-competing` | A competing paste cannot interleave | 0/3 | 0/3 |
| `24-close-delivery-detach` | Detach closes delivery | 0/3 | 0/3 |
| `24-close-delivery-lock` | Lock closes delivery | 0/3 | 0/3 |
| `24-close-delivery-suspend` | Suspend closes delivery | 0/3 | 0/3 |
| `25-intr-remap` | With `stty intr %`, a pasted `%` does not interrupt the reader | 0/3 | 0/3 |
| `26-istrip` | With `stty istrip`, pasted UTF-8 does not become a signal | 0/3 | 0/3 |
| `27-ordinary` | Ordinary text, multi-line and UTF-8 pastes arrive intact | 3/3 | 3/3 |
| `28-typed-controls` | Typed control keys still work | 3/3 | 3/3 |
| `29-click-timeout` | A double click just before a paste does not hold its timed-out end | 0/10 | 0/10 |
| `30-cli-paste-buffer` | `paste-buffer` cannot write into a pane receiving a paste | 0/3 | 0/3 |

<!-- END TABLE: tmux-revised-probes -->

tmux's full regress suite, each build run alone. The three extra passes are the new `paste-sanitize.sh`, `paste-split-start.sh` and `paste-prompt.sh`.

<!-- BEGIN TABLE: tmux-revised-own-suite -->

| Build | Pass | Skip | Fail | Failing scripts |
| --- | --- | --- | --- | --- |
| Master a2302ae0 | 351 | 54 | 0 | none |
| Revised PR1 | 354 | 54 | 0 | none |

<!-- END TABLE: tmux-revised-own-suite -->

## Builds

- **Pre-import**: upstream [`8f014184`](https://github.com/tmux/tmux/commit/8f014184), master before nicm's change.
- **Import**: [`739921da`](https://github.com/tmux/tmux/commit/739921da), which merged nicm's [`44854257`](https://github.com/tmux/tmux/commit/44854257). Host pastes reach the pane with C0 controls and DEL escaped.
- **Master**: upstream [`b0b0698d`](https://github.com/tmux/tmux/commit/b0b0698d).
- **+PR1** [`c95c14c8`](https://github.com/eliask/tmux/commits/c95c14c8df9a8e04b9b739081cf13d79170159e4): bracketed paste is text in key handling. It sits on [`a006d802`](https://github.com/eliask/tmux/commit/a006d802), nicm's regress tests from #6006.
- **+PR2** [`fbafe16c`](https://github.com/eliask/tmux/commits/fbafe16c461844a37af461b0c414c38f24397a82): a paste ends after five seconds without input.
- **+PR3** [`3b28ca14`](https://github.com/eliask/tmux/commits/3b28ca14f5a2e955bb7da9eb22d889b74eeef71a): a paste stays with the panes that received its start.
- **+PR4** [`ca0b8c90`](https://github.com/eliask/tmux/commits/ca0b8c901c7dc7890eabb0bdc7ac088d56ad83dc): a paste is refused when the pane's tty settings could turn it into a signal.

## Properties

Each probe runs one trial in a fresh pair of tmux servers: the build under test, and an outer server of the same build as its terminal. `send-keys -H` in the outer server writes the bytes the inner client reads. Each probe checks a negative control first; if the control fails, the trial is invalid and is left out of the count. Rows 16–18 and 29 ran 10 trials, the others 3. A cell is passes out of valid trials, with any invalid trials named beside it.

<!-- BEGIN TABLE: tmux-probes -->

| Probe | Property | Pre-import | Import | Master | +PR1 | +PR2 | +PR3 | +PR4 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `01-signals-text` | A pasted `^C`, `^\` or `^Z` reaches the pane as text | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `02-popup-signals-text` | The same in a `display-popup -E` popup | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `03-popup-cancel` | A pasted `^C` does not cancel a popup | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `04-replies` | A pasted terminal reply (DSR 997 theme) does not update tmux state | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `05-focus` | A pasted focus report does not change focus state | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `06-mouse` | A pasted mouse report does not run mouse handling | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `07-prefix` | A paste after the prefix does not run a binding | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `08-markers-bypass` | The paste markers bypass `Any` and `user-keys` bindings | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `09-prompt-enter` | A pasted Enter does not submit the command prompt | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `10-confirm` | Pasted text does not answer `confirm-before` | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `11-menu` | Pasted text does not select a menu item | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `12-dead-pane` | A paste does not close or respawn a dead pane | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `13-prompt-text` | A paste into a text prompt is text up to the first control | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `14-incremental` | The incremental prompt takes the paste as one edit | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `15-queue-order` | A held paste and a typed key keep their order while `wait-for` blocks | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `15b-queue-order-typed-first` | A typed key and a later paste keep their order while `wait-for` blocks | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `16-slow-paste` | A slow paste (gaps under 5 s, over 5 s in all) stays text | 0/10 | 0/10 | 0/9 (1 invalid) | 0/10 | 10/10 | 10/10 | 10/10 |
| `17-idle-timeout` | An unfinished paste ends after 5 s with no further input | 0/10 | 0/10 | 0/10 | 10/10 | 10/10 | 10/10 | 10/10 |
| `18-end-to-origin` | The missing end goes to the pane that got the start | 0/10 | 0/10 | 0/10 | 0/10 | 0/10 | 10/10 | 10/10 |
| `19-select-pane` | The paste stays with its pane across `select-pane` | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `20-switch-client` | The paste stays with its pane across `switch-client` | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `21-respawn` | A respawned pane does not get the rest of the old paste | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `22-popup-sync` | A popup's paste does not reach synchronized panes behind it | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `23-competing` | A competing paste cannot interleave | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `24-close-delivery-detach` | Detach closes delivery | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `24-close-delivery-lock` | Lock closes delivery | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `24-close-delivery-suspend` | Suspend closes delivery | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |
| `25-intr-remap` | With `stty intr %`, a pasted `%` does not interrupt the reader | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 |
| `26-istrip` | With `stty istrip`, pasted UTF-8 does not become a signal | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 |
| `27-ordinary` | Ordinary text, multi-line and UTF-8 pastes arrive intact | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `28-typed-controls` | Typed control keys still work | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `29-click-timeout` | A double click just before a paste does not hold its timed-out end | — (10 invalid) | 0/10 | 0/10 | 0/10 | 10/10 | 10/10 | 10/10 |
| `30-cli-paste-buffer` | `paste-buffer` cannot write into a pane receiving a paste | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 |

<!-- END TABLE: tmux-probes -->

- **nicm's import** fixes rows 01–03 and 06. Before it, two pasted clicks still go through click detection and run the `DoubleClick1Pane` binding after the paste ends.
- **Row 07 passes at every build, for different reasons.** Before PR1, the prefix table swallows the paste start marker. No binding runs, but the pane reads `x\e[201~`, an end without a start. From PR1 on, the pane reads `\e[200~x\e[201~`.
- **PR1 alone fails rows 16 and 29.**
  - Its five-second limit runs from the paste start, so a paste still arriving after five seconds is cut there. The rest then arrives as a second paste: the pane reads `\e[200~abc\e[201~\e[200~^Cd\e[201~`.
  - While `wait-for` blocks the queue, a double click queued just before a paste holds that paste's timed-out end until the wait ends (`\e[200~abD\e[201~`).
  - PR2 fixes both.
- **PR2 sends the timed-out end to the active pane** (row 18), so after a pane switch the pane that read the start never gets it. PR3 sends it to the panes that read the start.
- **Row 29 is invalid at pre-import**, because there the double click never runs its binding, which is the probe's control.
- **Row 30.** Before PR3, `paste-buffer -p` into a pane receiving a client's paste exits 0 and nests its frame inside: the pane reads `\e[200~ab\e[200~XY\e[201~c\e[201~`, so the paste's own `c` arrives after an end marker. From PR3 on, `paste-buffer` exits 1 with "target pane is receiving a paste", and the pane reads `\e[200~abc\e[201~`.

## A start marker split between reads

When the terminal's input splits the start marker `\e[200~` between reads further apart than `escape-time`, tmux reads the start as typed keys, which reach the pane. The program there then waits for an end marker.
- No key sends an end marker, so one read outside a paste means the start arrived as typed keys. From PR1 on, tmux sends it to the pane those keys reached, if that pane has bracketed paste on. It never goes to a prompt, menu or binding.
- PR3 does not send it to a pane that is receiving another client's paste. PR4 does not send it where the pane's tty would turn the marker into a signal.
- tmux drops such a marker only as the late end of a paste that its five-second limit already ended.

`paste-split-start.sh` splits the start after `\e`, `\e[` and `\e[200`. Each time the pane reads one closed paste, and a key prompt opened afterwards waits for a typed key. Master already sends the marker on, so the script passes there too. The conformance suite's `split-points` case tries every split position ([results](2026-12-14-conformance.md#tmux-stage-by-stage)).

**What remains.** Once a paste has timed out, the next end marker that arrives on its own, before another paste starts, counts as that paste's late end and is dropped. So if the next paste's start marker is split and its end marker comes in a read of its own, the pane stays inside that paste.

## What each probe does

The probes and their shared `probe-common.inc` are in [`tmux-stages/probes/`](tmux-stages/probes/). Each prints one line, `PASS`, `FAIL` or `INVALID`, with its reason.

<!-- BEGIN TABLE: tmux-probe-designs -->

| Script | What it sends and checks | Negative control |
| --- | --- | --- |
| [`01-signals-text.sh`](tmux-stages/probes/01-signals-text.sh) | canonical reader with signals on; paste `a^Cb^\c^Zd`, typed Enter; reader alive and reads the six visible characters | typed ^C kills the reader |
| [`02-popup-signals-text.sh`](tmux-stages/probes/02-popup-signals-text.sh) | the same in a `display-popup -E` popup (capture-all-keys, no cancel keys) | typed ^C kills the popup's reader |
| [`03-popup-cancel.sh`](tmux-stages/probes/03-popup-cancel.sh) | default popup with a raw reader; paste `a^Cb`, typed z; popup still open | typed ^C closes the popup |
| [`04-replies.sh`](tmux-stages/probes/04-replies.sh) | paste a DSR 997 dark-theme report; `client_theme` stays light. tmux applies a 997 report whenever it reads one; it takes DA replies only once, at startup, where the outer tmux answers first | typed reports set the theme both ways |
| [`05-focus.sh`](tmux-stages/probes/05-focus.sh) | `focus-events on`; paste a focus-out; client stays `focused` | typed focus-out and focus-in change the flag |
| [`06-mouse.sh`](tmux-stages/probes/06-mouse.sh) | `mouse on`, MouseDown1Pane and DoubleClick1Pane bound; paste two SGR clicks; neither binding runs, also after the double-click timer | a typed double click runs both |
| [`07-prefix.sh`](tmux-stages/probes/07-prefix.sh) | typed C-b, then paste `x` (prefix x bound); binding does not run | typed C-b x runs it |
| [`08-markers-bypass.sh`](tmux-stages/probes/08-markers-bypass.sh) | `bind -n Any`, user-keys set to both marker sequences and bound; paste `x`; no binding runs and the pane reads one framed `x` | typed unbound key runs Any |
| [`09-prompt-enter.sh`](tmux-stages/probes/09-prompt-enter.sh) | command prompt; paste `abc` Enter `def`, typed `Z` Enter; one submission, ending in Z | the typed Enter submits |
| [`10-confirm.sh`](tmux-stages/probes/10-confirm.sh) | confirm-before; paste `y`; not confirmed and prompt still open; typed n closes it | typed y confirms |
| [`11-menu.sh`](tmux-stages/probes/11-menu.sh) | display-menu with items a and b; paste `a`; nothing selected and menu still open; typed b selects | typed b selects |
| [`12-dead-pane.sh`](tmux-stages/probes/12-dead-pane.sh) | `remain-on-exit key` dead pane; paste `x`; pane still there, dead, same pid | typed key closes a dead pane |
| [`13-prompt-text.sh`](tmux-stages/probes/13-prompt-text.sh) | command prompt; paste `abc` C-u `def`, typed Enter; submits exactly `abc` | typed `abc` C-u `def` submits `def` |
| [`14-incremental.sh`](tmux-stages/probes/14-incremental.sh) | `command-prompt -i`; paste `abc`, typed d; template ran as `==abc=abcd` | the typed d runs the template |
| [`15-queue-order.sh`](tmux-stages/probes/15-queue-order.sh) | F1 blocks the queue in wait-for; paste `xyz` (nothing can take it); popup opens; typed `d` Enter; popup reads `xyzd` | the popup reads the typed key |
| [`15b-queue-order-typed-first.sh`](tmux-stages/probes/15b-queue-order-typed-first.sh) | blocked queue; typed `w`; popup opens; paste `xyz`; gate released; popup reads `wxyz` | the popup reads the typed key |
| [`16-slow-paste.sh`](tmux-stages/probes/16-slow-paste.sh) | paste `a`, `b`, `c`, `^Cd` end with 2 s sleeps (^C about 6 s in); the raw reader reads `^C` as text inside one frame; INVALID if a measured gap reaches 4.5 s or the ^C comes before 5.5 s | typed ^C reads as byte 03 |
| [`17-idle-timeout.sh`](tmux-stages/probes/17-idle-timeout.sh) | paste start and `ab`, then nothing; the end marker arrives on its own, at least 4.5 s later (watched for 20 s) | a real end marker reaches the reader |
| [`18-end-to-origin.sh`](tmux-stages/probes/18-end-to-origin.sh) | unfinished paste into pane A, select-pane B; after the timeout A gets the end, B gets nothing | typed z reaches B |
| [`19-select-pane.sh`](tmux-stages/probes/19-select-pane.sh) | paste starts in A, select-pane B, rest of paste; A gets all of it, B only the typed z | typed z reaches B |
| [`20-switch-client.sh`](tmux-stages/probes/20-switch-client.sh) | the same across switch-client to another session | typed z reaches the new session |
| [`21-respawn.sh`](tmux-stages/probes/21-respawn.sh) | paste starts, respawn-pane -k, rest of paste; new process reads only the typed z | typed z reaches the new process |
| [`22-popup-sync.sh`](tmux-stages/probes/22-popup-sync.sh) | two synchronized panes behind a popup; paste into the popup; panes read only the later typed z | typed z reaches both panes |
| [`23-competing.sh`](tmux-stages/probes/23-competing.sh) | client one starts a paste; client two pastes XY; client one ends; XY never inside client one's frame | client two's later paste arrives |
| [`24-close-delivery.sh`](tmux-stages/probes/24-close-delivery.sh) | argument detach, lock or suspend: paste starts; detach-client, lock-client or suspend-client; the end marker arrives within 4.5 s of the paste start, before the idle limit could end it (INVALID if the action itself took 3.5 s) | the paste is still open just before the action |
| [`25-intr-remap.sh`](tmux-stages/probes/25-intr-remap.sh) | canonical reader with `stty intr %`; paste `a%b`; reader alive | typed % kills the reader |
| [`26-istrip.sh`](tmux-stages/probes/26-istrip.sh) | canonical reader with `stty istrip`; paste ă (c4 83); reader alive | typed ă kills the reader |
| [`27-ordinary.sh`](tmux-stages/probes/27-ordinary.sh) | text, three lines joined by CR, tab and UTF-8 (ăπ€😀); exact bytes, with markers for a 2004h pane and without for another | a typed q arrives |
| [`28-typed-controls.sh`](tmux-stages/probes/28-typed-controls.sh) | typed ^A ^C ^\ ^Z ^D ^U Enter reach a raw reader as bytes; typed C-b x runs; typed ^C kills a canonical reader | the reader records a typed k |
| [`29-click-timeout.sh`](tmux-stages/probes/29-click-timeout.sh) | `mouse on`, DoubleClick1Pane bound to send `D`, F1 blocks the queue in wait-for; two clicks, F1 and an unfinished paste `ab` in one write; the end marker arrives within 12 s while the queue still waits, before the double click's `D` | once the wait ends, the double click runs its binding |
| [`30-cli-paste-buffer.sh`](tmux-stages/probes/30-cli-paste-buffer.sh) | a client's paste `ab` starts; `paste-buffer -p` of `XY` from the command line into that pane; then `c` and the end; the pane reads `\e[200~abc\e[201~`, nothing nested inside (a paste-buffer that waits for the end also passes) | after the end, `paste-buffer -p` of `PQ` reaches the pane |

<!-- END TABLE: tmux-probe-designs -->

Probes that depend on signals also read their reader's `/proc/PID/status`, and report the trial invalid if SIGINT, SIGQUIT or SIGTSTP is ignored. None was.

## tmux's regress scripts

Every script in +PR4's `regress/` that mentions paste, most only to set `assume-paste-time 0`, plus the other `tty-keys*.sh`, run against each build with the Makefile's environment. `paste-recipients.sh`, `paste-wait-popup.sh`, `tty-keys-paste.sh` and `paste-timeout-activity.sh` ran 5 times, the rest 3. A cell is passing runs out of runs.

<!-- BEGIN TABLE: tmux-regress -->

| Script | Pre-import | Import | Master | +PR1 | +PR2 | +PR3 | +PR4 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `buffers.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `choose-buffer.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `format-variables.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `input-keys.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `input-reflow-stress.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `input-replies.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `input-requests.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `mode-kill.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `output-commands.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `pane-ops.sh` | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `paste-late-rest.sh` | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `paste-prompt.sh` | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `paste-recipients.sh` | 0/5 | 0/5 | 0/5 | 0/5 | 0/5 | 5/5 | 5/5 |
| `paste-sanitize.sh` | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `paste-signals.sh` | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 0/3 | 3/3 |
| `paste-split-start.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `paste-timeout-activity.sh` | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| `paste-wait-popup.sh` | 0/5 | 0/5 | 0/5 | 5/5 | 5/5 | 5/5 | 5/5 |
| `prompt-keys.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `rotate-window.sh` | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `side-status-motion.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `sync-output-copy-mode.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `sync-output-state.sh` | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-backtab.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-colours-redraw.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-extended-escape.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-focus-escape.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-mouse-escape.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-paste.sh` | 0/5 | 0/5 | 0/5 | 0/5 | 5/5 | 5/5 | 4/5 |
| `tty-keys-refresh-size.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-replies.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-reply-escape.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `tty-keys-winsize.sh` | skip | skip | skip | skip | skip | skip | skip |
| `tty-keys.sh` | 0/3 | 0/3 | 0/3 | 3/3 | 3/3 | 3/3 | 3/3 |
| `window-ops.sh` | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 | 3/3 |

<!-- END TABLE: tmux-regress -->

- **Each paste script passes from the patch that brings it:**
  - `paste-sanitize.sh` from the import (nicm's tests);
  - `paste-prompt.sh`, `paste-wait-popup.sh`, `paste-late-rest.sh` and `tty-keys.sh` from PR1;
  - `tty-keys-paste.sh` from PR2;
  - `paste-recipients.sh` from PR3;
  - `paste-signals.sh` at PR4.
- `paste-split-start.sh`, also from PR1, passes everywhere. It checks behaviour that master already has and PR1 keeps; see [below](#a-start-marker-split-between-reads).
- `paste-timeout-activity.sh` passes everywhere. It guards a side effect of a synthesized end, which only PR1 and later produce.
- `pane-ops.sh`, `rotate-window.sh` and `sync-output-state.sh` test upstream changes merged after the import, so they fail before master.

**The single failed run, `tty-keys-paste.sh` at +PR4.** Its check that a partial end marker restarts the idle timer sends `\e[20` 3 s into a paste and `1~a` 3 s later. In the failed run the pane read `\e[200~a\e[201~\e[201~A`: the idle limit had ended the paste before `\e[20` arrived, so `\e[20` and `1~` came as typed keys. Sending `\e[20` 5.5 s into the paste gives exactly those bytes ([`late-partial-end.sh`](tmux-stages/results/reruns/late-partial-end.sh)), so the guest delayed that write by more than 2 s. The script passed 10 of 10 [reruns](tmux-stages/results/reruns/).

## tmux's full regress suite

`make -C regress` once per build, with that build's own scripts. +PR1 to +PR4 ran at the same time, each as its own user so that the scripts' fixed socket names could not collide. The 54 skips are the image tests and `tty-keys-winsize.sh`, which need image support that the default build leaves out.

<!-- BEGIN TABLE: tmux-own-suite -->

| Build | Pass | Skip | Fail | Failing scripts |
| --- | --- | --- | --- | --- |
| Pre-import | 342 | 54 | 2 | `pane-ops.sh`, `rotate-window.sh` |
| Import | 342 | 54 | 2 | `pane-ops.sh`, `rotate-window.sh` |
| Master | 346 | 54 | 0 | none |
| +PR1 | 352 | 54 | 0 | none |
| +PR2 | 352 | 54 | 0 | none |
| +PR3 | 352 | 54 | 1 | `utf8-test.sh` |
| +PR4 | 354 | 54 | 0 | none |

<!-- END TABLE: tmux-own-suite -->

`pane-ops.sh` and `rotate-window.sh` reached the tree at pre-import, ahead of the upstream code they test.

**+PR3's failure.** None of these scripts involves paste ([reruns](tmux-stages/results/reruns/)):
- `utf8-test.sh` failed in the run above. The whole suite, run again alone, passed it but failed `copy-mode-search-count.sh` and `side-status-mouse.sh` once each.
- Run five times alone, `utf8-test.sh` and `side-status-mouse.sh` passed every run and `copy-mode-search-count.sh` four.
- `copy-mode-search-count.sh` starts searching a new window without waiting for its output. It fails 4 of 20 runs on master too.

## Rerun

From a checkout of `paste-pr4-signals`, with the build to test at `/path/to/tmux`:

```sh
cd regress && env -i LC_CTYPE=C.UTF-8 SHELL=/bin/sh TEST_TMUX=/path/to/tmux \
    sh /path/to/integrity/paste/evidence/tmux-stages/probes/19-select-pane.sh
```

`24-close-delivery.sh` takes `detach`, `lock` or `suspend` as its argument. To rerun a regress script, run it the same way from `regress/`.

## Method

- **Guest.** Ubuntu 26.04 under KVM with 4 vCPUs and 8 GB: bash 5.3.9, zsh 5.9. Each build was made in the guest from `git archive` of its revision with `sh autogen.sh && ./configure && make`, without compiler warnings.
- **Logs.** [`tmux-stages/results/`](tmux-stages/results/) has one line per trial: build, probe or script, trial, verdict or exit status, seconds and the probe's reason. `own-suite/` has each build's full regress output. `scripts/check-paste-tables.py` generates every table here from those files.
- **Binaries** (sha256 of `tmux`):
  - pre-import `4126ac045682af3a525997a0f23b0d38ad0d6034aa2e1ab0e426e99a99999627`
  - import `7c5d32b395c5c54369e09e4ef88e829d80b869f36c1ffd0f8ef8013d854855c2`
  - master `e6f8d447821a12a16ada13af3fd74687f5f20e70e6ba3b5a30f6e56b928f6737`
  - +PR1 `4a4efb582609cf523132afb7a4ee427ce59ff50d646d3435d7c18d467ea42419`
  - +PR2 `75c3c5cd811a1f442ab0b9b3b3ec1121900926e836649848b0196f16b156447a`
  - +PR3 `e4d8555edbecaaebac2028177be686f857a74b097aad62030665b00fff5cf58f`
  - +PR4 `f394206adafc01897bb00e1cb3e40dc4608b10408093238f8123b8611258f8a5`
