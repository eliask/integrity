# Terminal paste settings you can use now

Pasted control characters can interrupt a running command. Apply the setting for your terminal and use a paste action that filters the controls. A confirmation helps only if the paste you allow filters them. [How pasted text reaches the shell](../README.md#why-the-shell-runs-a-pasted-line) · [Captured prompt choices][matrix]

The four controls below are Ctrl+C, Ctrl+backslash, Ctrl+Z and Escape. The captures cover the versions tested on Debian 13, with bracketed paste (markers around the pasted text) on and off unless noted. If an action delivers any of the four or its coverage is unknown, paste into an editor and type the command you intend to run. [Captures][captures]

## kitty

Set this line in `~/.config/kitty/kitty.conf` and restart kitty. [Setting][settings]

```text
paste_actions replace-dangerous-control-codes
```

Clipboard and middle-click paste replace all four controls with visible symbols. In kitty 0.41, text drops bypass `paste_actions` and keep all four, so use clipboard paste in that version. [0.41.1 captures][captures]

From kitty 0.46.0, text drops use the same `paste_actions` as clipboard and middle-click paste. With kitty’s shipped settings, **Sanitize and paste** is the paste prompt’s default choice. [0.46.0 paste and drop handling][kitty-drop]

## Konsole

In **Confirm Paste**, tick **Do not ask again**, then select **Paste without control characters** to save that filter. [Setting][settings]

The saved choice removes all four controls from clipboard paste, middle-click paste and text drops. [Captures][captures]

## rxvt-unicode

Keep the `confirm-paste` extension enabled. If you have customized `URxvt.perl-ext-common` in `~/.Xresources`, include `confirm-paste` in its list, run `xrdb -merge ~/.Xresources` and open a new rxvt-unicode window. [Setting][settings]

On clipboard and middle-click paste, the extension’s sanitized choice (`y`) replaces all four controls with spaces. The tested text drops found no target. [Captures][captures]

## Xfce Terminal

**No setting available.** Use clipboard paste for text you would otherwise drop. [Captures][captures] · [Settings][settings]

By default, **Ctrl+Shift+V** on X11, **Ctrl+Shift+Insert** and **Edit → Paste** on Wayland, and middle-click paste on both displays replace all four controls with visible symbols. Text drops deliver all four unchanged and send no bracketed-paste markers on either display. [Default captures][matrix] · [Wayland menu captures][captures]

## xterm

Add this line to `~/.Xresources` with `allowPasteControls` at its default of `false`. Run `xrdb -merge ~/.Xresources` and open a new xterm. [Setting][settings]

```text
XTerm*disallowedPasteControls: BS,DEL,ENQ,EOT,ESC,NUL,STTY,ETX,SUB,FS
```

`STTY` in the shipped list filters the characters the tty currently assigns to signals; adding `ETX,SUB,FS` (Ctrl+C, Ctrl+Z, Ctrl+backslash) filters those three whatever it assigns. Clipboard and middle-click paste replace all four controls with spaces. The tested text drops found no target. [Captures][captures]

## Terminals with no setting available

These versions have no setting to add filtering. Ghostty, Windows Terminal and iTerm2 filter by default, from their sources: see [How terminals and multiplexers handle paste](../comparisons/terminals.md). [Settings in the installed versions][settings]

### Built-in filter (no change needed)

- **foot.** Removes all four controls on clipboard, middle-click and text drops. [Captures][captures] · [Upstream changelog](https://sources.debian.org/src/foot/1.6.4-1/CHANGELOG.md#L931)
- **GNOME Terminal.** Replaces all four with visible symbols on clipboard, middle-click and text drops. [Captures][captures] · [VTE filter report][vte]
- **LXTerminal.** Replaces all four with visible symbols on clipboard and middle-click; text drops delivered nothing. [Captures][captures] · [VTE filter report][vte]
- **Sakura.** Replaces all four with visible symbols on clipboard and middle-click; text drops delivered nothing. [Captures][captures] · [VTE filter report][vte]

### No filtering setting

In these terminals, paste multi-line text into an editor, or add the [Bash](bash/README.md) or [zsh](zsh/README.md) guard:

- **Alacritty.** With bracketed paste on, removes Ctrl+C and Escape and keeps Ctrl+backslash and Ctrl+Z. With it off, keeps all four. Text drops delivered nothing. [Captures][captures] · [Upstream discussion](https://github.com/alacritty/alacritty/issues/7328)
- **st (stterm).** Keeps all four on clipboard and middle-click; no drop target. [Captures][captures] · [Upstream discussion](https://lists.suckless.org/dev/2505/35859.html)
- **WezTerm.** Keeps all four on clipboard and middle-click; text drops delivered nothing. [Captures][captures] · [Upstream report #8455](https://github.com/wezterm/wezterm/issues/8455)

[captures]: ../evidence/gui-terminals/results/settings-2026-12-11/summary.md#raw-mode-captures
[matrix]: ../evidence/gui-terminals/results/matrix-2026-12-11/summary.md
[settings]: ../evidence/gui-terminals/results/settings-2026-12-11/summary.md#settings-in-the-installed-versions
[kitty-drop]: https://github.com/kovidgoyal/kitty/blob/v0.46.0/kitty/window.py#L1810-L1918
[vte]: https://bugzilla.gnome.org/show_bug.cgi?id=753197
