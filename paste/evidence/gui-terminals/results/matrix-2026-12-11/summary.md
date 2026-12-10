# Terminal paste matrix · 2026-12-11

Debian 13 VM with QEMU software emulation, a raw PTY recorder, and one paste gesture per capture. X11 ran on Xvfb with Openbox. Wayland ran on Sway with Xwayland disabled. Most repeats reused the terminal within the same display and bracketed-paste mode.

The [shared fixture](fixture.bin) is 638 bytes. Its last field contains NUL so C-string truncation leaves the preceding controls observable. The bracketed-paste marker labels are printable text. The matrix measures terminal-added framing. Embedded delimiter behavior is unmeasured.

P identifies an exact payload byte stream in the table below. “+ frame” means the recorder received both bracketed-paste delimiters. “0 B” is an empty recorder stream. “Error” means the rig could not complete the run. “—” means the display or action was skipped. A dagger marks a paste confirmed through the terminal's dialog.

| Terminal | Package version | Display | Clipboard off | Clipboard on | Primary off | Primary on | Drop off | Drop on |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| xterm | 398-1 | X11 | P1 | P1 + frame | P1 | P1 + frame | 0 B (no target) ×1 | 0 B (no target) ×1 |
| gnome-terminal | 3.56.2-2 | X11 | P2 | P2 + frame | P2 | P2 + frame | P2 | P2 + frame |
| gnome-terminal | 3.56.2-2 | Wayland | P2 | P2 + frame | P2 | P2 + frame | P2 | P2 + frame |
| xfce4-terminal | 1.1.4-1 | X11 | P2 † | P2 + frame † | P2 † | P2 + frame † | P3 | P3 |
| xfce4-terminal | 1.1.4-1 | Wayland | P2 | P2 + frame | P2 † | P2 + frame † | P3 | P3 |
| konsole | 4:25.04.2-1 | X11 | P4 † | P5 + frame † | P4 † | P5 + frame † | P4 † | P5 + frame † |
| konsole | 4:25.04.2-1 | Wayland | P4 † | P5 + frame † | P4 † | P5 + frame † | P4 † | P5 + frame † |
| alacritty | 0.15.1-3 | X11 | P4 | P6 + frame | P4 | P6 + frame | 0 B (no target) ×1 | 0 B (no target) ×1 |
| alacritty | 0.15.1-3 | Wayland | P4 | P7 + frame | P4 | P7 + frame | 0 B | 0 B |
| kitty | 0.41.1-2+deb13u2 | X11 | P4 † | P8 + frame † | P4 † | P8 + frame † | P4 | P8 + frame |
| kitty | 0.41.1-2+deb13u2 | Wayland | P4 † ×2, 0 B ×1 | 0 B ×1, P8 + frame † ×2 | P4 † | P8 + frame † | P4 | P8 + frame |
| foot | 1.21.0-2 | Wayland | P9 | P10 + frame | P9 | P10 + frame | P9 | P10 + frame |
| stterm | 0.9.2-1 | X11 | P11 | P11 + frame | P11 | P11 + frame | 0 B (no target) ×1 | 0 B (no target) ×1 |
| rxvt-unicode | 9.31-3+b2 | X11 | P12 † | P12 + frame † | P12 † | P12 + frame † | 0 B (no target) ×1 | 0 B (no target) ×1 |
| sakura | 3.8.9-1 | X11 | P2 | P2 + frame | P2 | P2 + frame | 0 B (no target) ×1 | 0 B (no target) ×1 |
| sakura | 3.8.9-1 | Wayland | P2 | P2 + frame | P2 | P2 + frame | 0 B | 0 B |
| lxterminal | 0.4.1-1 | X11 | P2 | P2 + frame | P2 | P2 + frame | 0 B (no target) ×1 | 0 B (no target) ×1 |
| lxterminal | 0.4.1-1 | Wayland | P2 | P2 + frame | P2 | P2 + frame | 0 B | 0 B |
| wezterm | 20240203-110809-5046fc22 | X11 | P4 | P8 + frame | 0 B ×1, P4 ×2 | P8 + frame | 0 B (no target) ×1 | 0 B (no target) ×1 |
| wezterm | 20240203-110809-5046fc22 | Wayland | P4 | P13 + frame | P4 | P13 + frame | 0 B | Frame only |

## Changes to tagged bytes

C0, DEL and C1 fields use cXX labels. Explicit CR, LF, CRLF and tab fields are listed separately. Hex pairs in a field are its source and observed byte values.

| Profile | Bytes before framing | Changes inside the tagged fields |
| --- | ---: | --- |
| P1 | 637 | c03 03 → 20, c04 04 → 20, c05 05 → 20, c08 08 → 20, c0a 0a → 0d, c0f 0f → 20, c11 11 → 20, c12 12 → 20, c13 13 → 20, c15 15 → 20, c16 16 → 20, c17 17 → 20, c1a 1a → 20, c1b 1b → 20, c1c 1c → 20, c7f 7f → 20, lf 0a → 0d, crlf 0d 0a → 0d 0d, c00 00 → removed |
| P2 | 686 | C0 01, 02, 03, 04, 05, 06, 07, 08, 0b, 0c, 0e, 0f, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 1a, 1b, 1c, 1d, 1e, 1f → Unicode control pictures U+2400 plus the byte value, c0a 0a → 0d, c7f 7f → e2 90 a1, c85 c2 85 → ef bf bd, c9b c2 9b → ef bf bd, lf 0a → 0d, crlf 0d 0a → 0d, truncated before NUL |
| P3 | 627 | truncated before NUL |
| P4 | 637 | c0a 0a → 0d, lf 0a → 0d, crlf 0d 0a → 0d |
| P5 | 636 | c0a 0a → 0d, c1b 1b → removed, lf 0a → 0d, crlf 0d 0a → 0d |
| P6 | 636 | c03 03 → removed, c1b 1b → removed |
| P7 | 635 | c03 03 → removed, c0d 0d → 0a, c1b 1b → removed, cr 0d → 0a, crlf 0d 0a → 0a |
| P8 | 638 | All tagged bytes kept |
| P9 | 609 | c01 01 → removed, c02 02 → removed, c03 03 → removed, c04 04 → removed, c05 05 → removed, c06 06 → removed, c07 07 → removed, c08 08 → removed, c0a 0a → 0d, c0e 0e → removed, c0f 0f → removed, c10 10 → removed, c11 11 → removed, c12 12 → removed, c13 13 → removed, c14 14 → removed, c15 15 → removed, c16 16 → removed, c17 17 → removed, c18 18 → removed, c19 19 → removed, c1a 1a → removed, c1b 1b → removed, c1c 1c → removed, c1d 1d → removed, c1e 1e → removed, c1f 1f → removed, c7f 7f → removed, lf 0a → 0d, crlf 0d 0a → 0d, c00 00 → removed |
| P10 | 613 | c01 01 → removed, c02 02 → removed, c03 03 → removed, c04 04 → removed, c05 05 → removed, c06 06 → removed, c07 07 → removed, c0e 0e → removed, c0f 0f → removed, c10 10 → removed, c11 11 → removed, c12 12 → removed, c13 13 → removed, c14 14 → removed, c15 15 → removed, c16 16 → removed, c17 17 → removed, c18 18 → removed, c19 19 → removed, c1a 1a → removed, c1b 1b → removed, c1c 1c → removed, c1d 1d → removed, c1e 1e → removed, c1f 1f → removed |
| P11 | 638 | c0a 0a → 0d, lf 0a → 0d, crlf 0d 0a → 0d 0d |
| P12 | 627 | c0a 0a → 0d, lf 0a → 0d, crlf 0d 0a → 0d 0d, truncated before NUL |
| P13 | 637 | crlf 0d 0a → 0a |

## Coverage and variation

- foot was skipped on X11 because the guest build is a Wayland client. xterm, stterm and rxvt-unicode were skipped on native Wayland because the guest builds require X11.
- X11 text drags to xterm, Alacritty, stterm, rxvt-unicode, Sakura, LXTerminal and WezTerm reported “no-target.” Each has one diagnostic capture per mode. On Wayland, the GTK drag source reported an error without a text request for Alacritty, Sakura and LXTerminal on all three repeats in both modes.
- WezTerm needed a virtual pointer and keyboard at startup on headless Sway. Its initial middle-click trials received button events but delivered zero bytes. A second pointer motion inside the terminal surface before the click made primary paste deliver the fixture in both modes. WezTerm reported an empty file list on native Wayland text drop, and the recorder received only framing with bracketed paste enabled.
- Early Wayland clipboard trials yielded zero bytes for Konsole and Alacritty with bracketed paste off, and framing alone for Alacritty with it on. The retries kept the virtual keyboard attached longer and delivered the fixture. LXTerminal's initial Wayland shortcut delivered Ctrl+V. The final captures used VTE's Insert shortcut.

Final repeats varied in the following cells.

- kitty on wayland, clipboard, bracketed paste off produced #1 fixture delivered (637 bytes), #2 empty stream (0 bytes), #3 fixture delivered (637 bytes).
- kitty on wayland, clipboard, bracketed paste on produced #1 empty stream (0 bytes), #2 fixture delivered (650 bytes), #3 fixture delivered (650 bytes).
- wezterm on x11, primary, bracketed paste off produced #1 empty stream (0 bytes), #2 fixture delivered (637 bytes), #3 fixture delivered (637 bytes).

The [JSONL](captures.jsonl) contains 332 final attempts. 291 delivered fixture bytes, 38 delivered zero bytes, 3 delivered framing alone, 0 delivered other bytes, and 0 ended with a driver error.

Byte classifications use zero-based offsets. Adjacent input offsets can refer to the same replacement span when byte lengths change. For a run with zero bytes, “removed” means the input offset had no corresponding received byte. An empty stream alone cannot distinguish an unsupported gesture from a terminal suppressing the paste.
