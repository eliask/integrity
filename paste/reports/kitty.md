# kitty: show ␡ for DEL in sanitized paste

The default **Sanitize and paste** action in kitty maps DEL (U+007F) to `⑿`, which reads as a number. Map it to the delete symbol `␡` (U+2421) in both `c0_replace_bytes()` and `c0_replace_unicode()`. [#11116][kitty-11116] · [Replacement code][kitty-replace]

With the default `paste_actions` setting, run `printf 'A\177B' | kitten clipboard`, paste into an editor and choose **Sanitize and paste**. The replacement code gives `A⑿B`. After the change, the same paste should show `A␡B`. [Default actions][kitty-default] · [Paste handling][kitty]

Both functions add 0x2400 to each byte or character in the control set. That offset gives the corresponding visible symbol for codes U+0000 through U+001F, but sends DEL to U+247F. Give DEL its own mapping before applying the offset. [Character set][kitty-set] · [Replacement code][kitty-replace]

xterm.js uses the corresponding visible control symbol for ESC when sanitizing bracketed paste. [Paste safety history](../docs/prior-art.md#timeline)

[kitty-11116]: https://github.com/kovidgoyal/kitty/issues/11116
[kitty]: https://github.com/kovidgoyal/kitty/blob/b1e13cb6bb214a3290f31d1aff86bdbea2d2c7e9/kitty/window.py#L2676-L2754
[kitty-default]: https://github.com/kovidgoyal/kitty/blob/b1e13cb6bb214a3290f31d1aff86bdbea2d2c7e9/kitty/options/definition.py#L1116-L1144
[kitty-set]: https://github.com/kovidgoyal/kitty/blob/b1e13cb6bb214a3290f31d1aff86bdbea2d2c7e9/kitty/data-types.h#L60-L63
[kitty-replace]: https://github.com/kovidgoyal/kitty/blob/b1e13cb6bb214a3290f31d1aff86bdbea2d2c7e9/kitty/data-types.c#L605-L647
