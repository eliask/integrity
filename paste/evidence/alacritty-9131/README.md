# Reproducing alacritty#9131 on master

On master `3eb1538`, a bracketed paste whose text contains `^\` (0x1c) or `^Z` (0x1a) runs the line that follows it at a Bash prompt, with no Enter keystroke; zsh is not affected. `repro-x11.sh` shows this end to end against a build of master, one line per control byte:

```sh
sh repro-x11.sh /path/to/alacritty/target/release/alacritty /bin/bash
sh repro-x11.sh /path/to/alacritty/target/release/alacritty /bin/zsh
```

For each of no control byte, `^C`, `^\` and `^Z`, the script puts `echo one<CTRL>` + newline + `touch /tmp/alacritty-9131-ran` + newline on the clipboard, opens `alacritty -e <shell>` (`--norc --noprofile`, or `zsh -f`), pastes with Ctrl+Shift+V, and reports whether the marker file appeared. `repro-wayland.sh` is the same test using `wl-copy` and `wtype`.

## Runs in which the second line ran, out of 5

| Control byte after `echo one` | Bash, X11 | zsh, X11 | Bash, Wayland | zsh, Wayland |
| --- | --- | --- | --- | --- |
| none | 0/5 | 0/5 | 0/5 | 0/5 |
| `^C` (0x03) | 0/5 | 0/5 | 0/5 | 0/5 |
| `^\` (0x1c) | **5/5** | 0/5 | **5/5** | 0/5 |
| `^Z` (0x1a) | **5/5** | 0/5 | **4/5** | 0/5 |

A second 5-run Bash set repeated X11 at 5/5 for both `^\` and `^Z`. On Wayland that set gave 4/5 for both. The misses land on either control at random and only under this headless sway setup, which points at its synthetic-input path rather than at shell behaviour; zsh stayed at 0 in every Wayland run.

The zeroes are the paste landing and being held, not the paste failing: with `none`, `^C` under Bash and `^\`, `^Z` under zsh, pressing Return after the paste runs the second line and creates the marker. So bracketed paste contained the text in exactly those cases.

Why `^C` differs from the other two: master's `paste()` strips `\x1b` and `\x03` and keeps the rest, so `^\` and `^Z` reach the pty inside the `\e[200~` framing. At a Bash prompt ISIG is on, so the tty raises SIGQUIT or SIGTSTP (which interactive Bash ignores) and flushes the queued input, including the `\e[200~` that had not been read yet. What follows the control byte then arrives as ordinary typed input and its newline runs the line. zsh's ZLE disables the quit and suspend characters while it edits, so nothing happens there. To separate the tty's flush from the shell's paste parsing, run `stty noflsh` in the shell before pasting: the second line then stays put.

## What was measured

| | |
| --- | --- |
| Alacritty | `alacritty 0.18.0-dev (3eb15387)`, commit `3eb15387addf2861e07fbc02c3aa628725199333`, `cargo build --release` |
| Shells | GNU bash 5.2.37(1)-release; zsh 5.9 |
| Display servers | X11 (Xvfb 1024x768 with Openbox) and Wayland (sway, headless) |
| Guest | Debian 13 (trixie), rustc 1.85.1 |

Build dependencies used, per Alacritty's INSTALL.md: `cmake pkg-config libfreetype6-dev libfontconfig1-dev libxcb-xfixes0-dev libxkbcommon-dev python3`.

The scripts need `xclip` and `xdotool` (X11) or `wl-clipboard` and `wtype` (Wayland). Both raise the shell's prompt wait and the post-paste observation window to 2s and 3s; on a slower machine a short observation window reports false negatives.
