# Terminal paste settings on Debian 13 · 2026-12-11

Konsole’s saved **Paste without control characters** choice removed all four tested bytes from clipboard paste, middle-click paste and text drops. In Xfce Terminal and kitty 0.41.1, text drops still delivered all four bytes. [Raw-mode captures](#raw-mode-captures)

| Terminal | Filtering setting | Delivered bytes |
| --- | --- | --- |
| xterm | `XTerm*disallowedPasteControls: BS,DEL,ENQ,EOT,ESC,NUL,STTY,ETX,SUB,FS` with `allowPasteControls` false. | All four became spaces on clipboard and middle-click paste. The rig's text drop had no target. |
| GNOME Terminal | No setting available. | The bundled VTE replaced all four with control pictures on all three actions at package defaults. |
| Xfce Terminal | No setting available. | At package defaults, Ctrl+Shift+V on X11, Ctrl+Shift+Insert and Edit → Paste on Wayland, and middle-click paste on both displays delivered control pictures. Text drops delivered all four unframed. |
| Konsole | **Paste without control characters** saved with **Do not ask again**. | The saved choice removed all four on clipboard paste, middle-click and text drop. |
| Alacritty | No setting available. | Clipboard and middle-click retained all four with bracketed paste off. The built-in filter removed Ctrl+C and ESC with it on, retaining Ctrl+backslash and Ctrl+Z. The rig's text drop delivered no fixture. |
| kitty 0.41.1 | `paste_actions replace-dangerous-control-codes` in `kitty.conf`. | Delivered clipboard and middle-click pastes replaced all four with control pictures. Text drops bypassed `paste_actions` and delivered all four. The ordinary clipboard gesture varied in the rig. The clipboard action was also verified with a stable selection owner. |
| foot | No setting available. | The built-in filter removed all four on clipboard paste, middle-click, and text drop. |
| stterm | No setting available. | Clipboard and middle-click retained all four. The rig's text drop had no target. |
| rxvt-unicode | `confirm-paste` in `URxvt.perl-ext-common`. | The extension’s sanitized choice (`y`) replaced all four with spaces on clipboard and middle-click paste. The rig's text drop had no target. |
| Sakura | No setting available. | VTE replaced all four on clipboard and middle-click paste. The rig's text drop delivered no fixture. |
| LXTerminal | No setting available. | VTE replaced all four on clipboard and middle-click paste. The rig's text drop delivered no fixture. |
| WezTerm | No setting available. | Clipboard and middle-click retained all four. Changing newline normalization had the same result for those four bytes. The rig's text drop delivered no fixture. |

Unless a row says otherwise, the byte result was the same with bracketed paste off and on and on each tested display. [Raw-mode captures](#raw-mode-captures) · [Settings in the installed versions](#settings-in-the-installed-versions)

## Raw-mode captures

The guest recorded the PTY byte stream in raw mode. The [fixture](fixture.bin) is byte-for-byte identical to the [original matrix fixture](../matrix-2026-12-11/fixture.bin). The fields contain isolated Ctrl+C (`03`), Ctrl+backslash (`1c`), Ctrl+Z (`1a`), and ESC (`1b`). No pasted data was executed.

Each populated cell contains three captures. **Removed**, **Spaces**, **Pictures**, and **Kept** refer to all four tagged fields. **Pictures** means `␃ ␜ ␚ ␛`. **+ frame** denotes the outer bracketed-paste delimiters. **†** means a dialog choice delivered the indicated payload. **Canceled** means a dialog was seen and dismissed before the recorder received data. **No text** means the drag source started and got no request for its text. **Frame only** has no payload. **Empty** means the recorder received zero bytes with no confirmed cancellation or drag outcome. Counts indicate variation across the three attempts. A dash means the gesture was covered in another row.

| Terminal | Display | Setting or action | Clipboard off | Clipboard on | Middle-click off | Middle-click on | Drop off | Drop on |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| xterm | x11 | Keep paste controls disabled | Spaces | Spaces + frame | Spaces | Spaces + frame | No text | No text |
| xterm | x11 | Explicit disallowed controls | Spaces | Spaces + frame | Spaces | Spaces + frame | No text | No text |
| gnome-terminal | wayland | Package defaults | Pictures | Pictures + frame | Pictures | Pictures + frame | Pictures | Pictures + frame |
| gnome-terminal | x11 | Package defaults | Pictures | Pictures + frame | Pictures | Pictures + frame | Pictures | Pictures + frame |
| xfce4-terminal | wayland | Unsafe paste dialog, choose Cancel | Pictures | Pictures + frame | Canceled | Canceled | Kept | Kept |
| xfce4-terminal | x11 | Unsafe paste dialog, choose Cancel | Canceled | Canceled | Canceled | Canceled | Kept | Kept |
| xfce4-terminal | wayland | Unsafe paste dialog, choose Paste | Pictures | Pictures + frame | Pictures † | Pictures + frame † | Kept | Kept |
| xfce4-terminal | x11 | Unsafe paste dialog, choose Paste | Pictures † | Pictures + frame † | Pictures † | Pictures + frame † | Kept | Kept |
| xfce4-terminal | wayland | Edit → Paste, then Cancel | Empty ×1, Canceled ×2 | Canceled | — | — | — | — |
| xfce4-terminal | wayland | Edit → Paste, then Paste | Pictures † | Pictures + frame † | — | — | — | — |
| konsole | wayland | Remember the filtered choice | Removed | Removed + frame | Removed | Removed + frame | Removed | Removed + frame |
| konsole | x11 | Remember the filtered choice | Removed | Removed + frame | Removed | Removed + frame | Removed | Removed + frame |
| alacritty | wayland | Package defaults | Kept | Ctrl+C and ESC removed + frame | Kept | Ctrl+C and ESC removed + frame | No text | No text |
| alacritty | x11 | Package defaults | Kept | Ctrl+C and ESC removed + frame | Kept | Ctrl+C and ESC removed + frame | No text | No text |
| kitty | wayland | Replace dangerous controls | Empty ×2, Pictures ×1 | Empty | Pictures | Pictures + frame | Kept | Kept + frame |
| kitty | x11 | Replace dangerous controls | Empty ×1, Pictures ×2 | Empty ×1, Pictures + frame ×2 | Pictures | Pictures + frame | Kept | Kept + frame |
| kitty | wayland | Replacement, F9 clipboard action | Empty ×1, Pictures ×2 | Empty ×1, Pictures ×1, Pictures + frame ×1 | — | — | — | — |
| kitty | wayland | Replacement, verified mode and stable clipboard owner | Pictures | Pictures + frame | — | — | — | — |
| kitty | x11 | Replacement, verified mode and stable clipboard owner | Pictures | Pictures + frame | — | — | — | — |
| foot | wayland | Package defaults | Removed | Removed + frame | Removed | Removed + frame | Removed | Removed + frame |
| stterm | x11 | Package defaults | Kept | Kept + frame | Kept | Kept + frame | No text | No text |
| rxvt-unicode | x11 | Confirm paste, choose y | Spaces † | Spaces + frame † | Spaces † | Spaces + frame † | No text | No text |
| sakura | wayland | Package defaults | Pictures | Pictures + frame | Pictures | Pictures + frame | No text | No text |
| sakura | x11 | Package defaults | Pictures | Pictures + frame | Pictures | Pictures + frame | No text | No text |
| lxterminal | wayland | Package defaults | Pictures | Pictures + frame | Pictures | Pictures + frame | No text | No text |
| lxterminal | x11 | Package defaults | Pictures | Pictures + frame | Pictures | Pictures + frame | No text | No text |
| wezterm | wayland | Normalize pasted newlines to LF | Kept | Kept + frame | Kept | Kept + frame | No text | Frame only |
| wezterm | x11 | Normalize pasted newlines to LF | Kept | Kept + frame | Empty ×1, Kept ×2 | Kept + frame | No text | No text |
| wezterm | wayland | Package defaults | Kept | Empty ×1, Kept + frame ×2 | Kept | Kept + frame | No text | Frame only |
| wezterm | x11 | Package defaults | Kept | Kept + frame | Empty ×1, Kept ×2 | Empty ×1, Kept + frame ×2 | No text | No text |

Each terminal/setting/display/mode ran in its own graphical session. X11 used Xvfb with Openbox and native Wayland used headless Sway. The rig used the clipboard shortcut, a middle-click with the fixture in the primary selection, or a GTK text drag. It checked the selection against the fixture before sending a selection paste. The clipboard and drop results refer to text. The recorder read for two seconds after each gesture, with additional time after a dialog choice.

The first kitty clipboard trials had empty and, in one trial, unframed deliveries. The verified clipboard rows kept one selection owner across all three repeats and read back the terminal's bracketed-paste mode before the first gesture. The verified X11 rows used the standard shortcut. The verified Wayland rows bound F9 to kitty's `paste_from_clipboard` action. Xfce's additional Wayland rows used Edit → Paste to exercise the action that opens the warning.

The [480 raw captures](captures.jsonl) cover 160 cells and include the delivered bytes in hex, the recorder timestamps, and the tagged values. The package versions in the capture file were queried in the guest. The versioned Debian source archives were checked against the Debian source index before examining the implementation. WezTerm was examined at the commit in its installed release tag.

## Settings in the installed versions

| Terminal | Documentation and source |
| --- | --- |
| xterm | With `allowPasteControls` false, `disallowedPasteControls` replaces listed bytes with spaces. The shipped list includes `ESC` and `STTY`, which uses the PTY's configured special characters. Adding `ETX,SUB,FS` covers the other three explicitly while keeping the shipped list. [398 manual](https://manpages.debian.org/trixie/xterm/xterm.1.en.html) · [398 filtering code](https://sources.debian.org/src/xterm/398-1/button.c#L2528) |
| GNOME Terminal | The paste shortcut and scroll-on-paste preference control the gesture and viewport. The installed VTE turns the four payload bytes into control pictures. GNOME Terminal's text-drop handler also calls VTE's paste API. [Manual](https://help.gnome.org/gnome-terminal/txt-copy-paste.html) · [3.56.2 schema](https://sources.debian.org/src/gnome-terminal/3.56.2-2/src/org.gnome.Terminal.gschema.xml) · [3.56.2 drop handler](https://sources.debian.org/src/gnome-terminal/3.56.2-2/src/terminal-screen.cc) · [VTE 0.80.1](https://sources.debian.org/src/vte2.91/0.80.1-1/src/pastify.cc#L43) |
| Xfce Terminal | **Show unsafe paste dialog** is on by default and checks for CR or LF. Clipboard and middle-click delivery go through VTE’s paste filter. The plain-text drop handler feeds the receiving program directly. [1.1.4 preference default](https://github.com/xfce-mirror/xfce4-terminal/blob/xfce4-terminal-1.1.4/terminal/terminal-preferences.c#L980-L987) · [1.1.4 warning check](https://sources.debian.org/src/xfce4-terminal/1.1.4-1/terminal/terminal-screen.c#L1822) · [1.1.4 text drop handler](https://github.com/xfce-mirror/xfce4-terminal/blob/xfce4-terminal-1.1.4/terminal/terminal-widget.c#L543-L568) |
| Konsole | **Do not ask again** saves the selected button. All three measured actions go through Konsole's `doPaste`. The captures used the KDE fallback preference `[General]` → `ShowPasteUnprintableWarning=3` in `konsole.kmessagebox`, where `3` selects **Paste without control characters**. [25.04.2 filter](https://sources.debian.org/src/konsole/4%3A25.04.2-1/src/terminalDisplay/TerminalDisplay.cpp#L2238) · [KDE 6.13.0 dialog](https://sources.debian.org/src/kf6-kwidgetsaddons/6.13.0-1/src/kmessagebox.cpp#L723) · [KDE fallback storage](https://sources.debian.org/src/kf6-kwidgetsaddons/6.13.0-1/src/kmessagebox_p.cpp#L19) |
| Alacritty | `Paste` and `PasteSelection` bindings choose the source. `[terminal].osc52` controls application access to the clipboard. The built-in GUI paste implementation removes Ctrl+C and ESC while bracketed paste is on. The installed config has no byte-filter setting for these actions. [0.15.1 manual](https://manpages.debian.org/trixie/alacritty/alacritty.5.en.html) · [0.15.1 paste code](https://sources.debian.org/src/rust-alacritty/0.15.1-3/src/event.rs#L1231) |
| kitty | `paste_actions replace-dangerous-control-codes` in `kitty.conf` replaces the four controls. `confirm` offers a dialog and `filter` calls a user-supplied filter on the same clipboard and primary paths. The installed text-drop handler calls the lower-level paste function directly. [0.41.1 configuration](https://sources.debian.org/src/kitty/0.41.1-2%2Bdeb13u2/kitty/options/definition.py#L627) · [0.41.1 paste code](https://sources.debian.org/src/kitty/0.41.1-2%2Bdeb13u2/kitty/window.py#L1797) · [0.41.1 drop handler](https://sources.debian.org/src/kitty/0.41.1-2%2Bdeb13u2/kitty/boss.py#L1715) |
| foot | `clipboard-paste` and `primary-paste` configure bindings. `osc52` controls application clipboard access. The receive path strips all four bytes in both modes. [1.21.0 manual](https://manpages.debian.org/trixie/foot/foot.ini.5.en.html) · [1.21.0 receive code](https://sources.debian.org/src/foot/1.21.0-2/selection.c#L2175) |
| stterm | The installed binary has no runtime filter setting. Paste bindings are compiled in, and selection handling takes the text to the PTY after newline conversion and optional framing. [0.9.2 manual](https://manpages.debian.org/trixie/stterm/st.1.en.html) · [0.9.2 selection code](https://sources.debian.org/src/stterm/0.9.2-1/x.c#L521) |
| rxvt-unicode | `confirm-paste` ships in the default `URxvt.perl-ext-common` extension set. Its sanitized choice replaces each run of ASCII control characters U+0000 through U+001F with a space. [Manual](https://manpages.debian.org/trixie/rxvt-unicode/urxvt.1.en.html) · [9.31 extension manual](https://manpages.debian.org/trixie/rxvt-unicode/urxvt-confirm-paste.1.en.html) · [9.31 extension source](https://sources.debian.org/src/rxvt-unicode/9.31-3/src/perl/confirm-paste) |
| Sakura | The paste key and button are configurable. Both measured actions call VTE's paste APIs. [3.8.9 manual](https://manpages.debian.org/trixie/sakura/sakura.1.en.html) · [3.8.9 paste code](https://sources.debian.org/src/sakura/3.8.9-1/src/sakura.c#L2753) · [VTE 0.80.1](https://sources.debian.org/src/vte2.91/0.80.1-1/src/pastify.cc#L43) |
| LXTerminal | The paste shortcut is configurable. Clipboard paste and VTE middle-click paste use the VTE filter. [0.4.1 manual](https://manpages.debian.org/trixie/lxterminal/lxterminal.1.en.html) · [0.4.1 paste code](https://sources.debian.org/src/lxterminal/0.4.1-1/src/lxterminal.c#L536) · [VTE 0.80.1](https://sources.debian.org/src/vte2.91/0.80.1-1/src/pastify.cc#L43) |
| WezTerm | `PasteFrom` chooses the source. `canonicalize_pasted_newlines` changes line endings when bracketed paste is off. The installed paste implementation has no setting to filter the four tagged bytes. [Release docs for newlines](https://github.com/wezterm/wezterm/blob/5046fc22/docs/config/lua/config/canonicalize_pasted_newlines.md) · [Release docs for PasteFrom](https://github.com/wezterm/wezterm/blob/5046fc22/docs/config/lua/keyassignment/PasteFrom.md) · [Release paste code](https://github.com/wezterm/wezterm/blob/5046fc22/term/src/terminalstate/mod.rs#L820) |
