# ghostty-web: apply paste sanitization to both web paste paths

Merge PR #193 once both a browser clipboard paste event and `Terminal.paste()` emit spaces for ESC, the usual interrupt, quit and suspend characters (`^C`, `^\`, `^Z`), and the rest of the encoder’s replacement set, with bracketed paste on and off. ghostty-web uses a separate encoder from native Ghostty, which fixed CVE-2026-26982 in 1.3.0. [PR #193][pr] · [Encoder and full replacement set][pr-diff] · [Ghostty advisory][ghostty-advisory]

With bracketed paste on, the emitted text should keep its surrounding paste markers. With it off, it should contain only the substituted text. See the encoder tests in `lib/paste.test.ts` and the bracketed-paste tests in `input-handler.test.ts` and `terminal.test.ts`. [Pinned test changes][pr-diff] · [PR description][pr]

Native Ghostty 1.4.0 applied a shared paste safety check across clipboard paste and macOS text drops. [Paste safety history](../docs/prior-art.md#timeline)

[pr]: https://github.com/coder/ghostty-web/pull/193
[pr-diff]: https://github.com/coder/ghostty-web/pull/193/commits/5e33f48d151735592390dd595e400c82eacf3c37
[ghostty-advisory]: https://github.com/ghostty-org/ghostty/security/advisories/GHSA-4jxv-xgrp-5m3r
