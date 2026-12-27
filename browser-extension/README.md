# Copied text check for Firefox

When you copy text from a web page, this extension shows what is actually in it: hidden characters such as zero-width spaces or direction overrides, letters from another alphabet hiding in a word, and the scripts the text is written in. Build it with `uv run --offline --no-project python -I scripts/build-extension.py`, then load `target/extension/manifest.json` from `about:debugging` in Firefox 128 or newer.

## What it shows

After each copy or cut in a page, the toolbar button shows a grey dot for text with nothing to warn about and a red `!` for a warning. Its tooltip and the popup's first line give the most important place first, for example "Direction override: U+202E RIGHT-TO-LEFT OVERRIDE", "Mixed-script word: p[а]ypal · Cyrillic U+0430" with the odd letter in brackets, "Hidden tag characters: 28 spell hidden text" or "Hidden spacing (4): U+200B ZERO WIDTH SPACE". Characters are named as the debugger and `text-inspect` name them, code point first and then the Unicode name in capitals. Text with no warning reads "No warnings · Latin text", followed by up to two kinds of ordinary typography, such as "U+00A0 NO-BREAK SPACE ×4". The grey dot means only that the review found nothing to warn about; the extension applies no field policy, so it does not say that a field would accept the text: a private-use character leaves the dot grey and `prose@1` and `label@1` refuse it. Check a field with `text-inspect --policy` or the debugger with the field chosen.

Which places warn is decided by text-policy's `review@1` classification, the one `text-inspect` and the debugger use too, so the three agree about a text. Warnings are direction overrides and other direction formatting, escape and other control characters, hidden tag text, unexplained variation selectors, joiners and zero-width spacing where no writing system needs them, mixed-script words, styled look-alike letters, blank substitutes such as U+2800, object placeholders (U+FFFC), a direction mark between two letters or digits, detached or stacked accents, unassigned characters and unusual separators. Described without a warning are direction marks elsewhere, ordinary typography such as the superscript in m², CO₂ or a lone ℝ, emoji, a zero width non-joiner beside a space or punctuation in Arabic-script text such as Persian, text not in NFC, private-use characters, no-break spaces, soft hyphens, tabs, line endings and spacing. The text is checked as a copied string, so a U+FEFF at its start is hidden spacing. [Classes and reasons](../text-policy/docs/design.md#inspect-a-text-experimental)

Below the headline, the popup shows the start of your selection and lists each warning with its exact count, up to three excerpts, a short explanation and next step from the engine's catalogue, followed by the writing systems, ordinary typography and spacing.

- **Character and word details.** Mixed-script words mark their odd letters with Unicode name and script. Right-to-left overrides show how the text after them is stored and how most viewers display it (reversed). Long runs of hidden characters show the first six code points and then `+n more`. Places close together share one excerpt. Excerpts are drawn so direction controls cannot rearrange the popup.
- **Hidden tag text and variation selectors.** Hidden tag text is decoded only in the popup, labelled `"Hidden text (do not follow): ..."`, and omitted from tooltips and notifications. Runs of unexplained variation selectors include a separately labelled possible byte reading.
- **Counts and truncation.** Selection length reads `"You selected 33 characters (grapheme clusters)"`, matching `text-inspect measure` and the debugger; positions and runs count code points, and an unreadable selection counts UTF-16 units. Because the review lists at most 64 places, warnings with more than 64 places state that their character counts cover only the listed subset (for example, `"In the 63 of 150 places listed: U+200B ZERO WIDTH SPACE ×63"`), and described kinds name their character as an example (`"Space variant (100), such as U+00A0 NO-BREAK SPACE"`).
- **Clipboard changes and paste box.** If a page's copy handler supplies different text, the popup says `"Page supplied different text"` and shows what was added or removed. A paste box in the popup checks text copied from PDFs or other apps, reading directly from the clipboard event so carriage returns survive.

The check uses the [text-policy](../text-policy/README.md) engine, compiled to WebAssembly with only the Unicode edition that `EDITION` in the inspector names. The module uses WebAssembly SIMD, which Firefox has had since version 89, so it needs no fallback module on any supported Firefox. One review gives every place with its reason, rank and exact count, the characters' names, the odd letters' scripts and the decoded hidden text; a second call counts the scripts the text uses. Both take every fact from that edition, not from the browser, whose Unicode tables can be of another version; only drawing uses the browser's tables, so a character the browser does not know is shown as its code point. The inspector refuses an engine whose results are in another format than the one it reads (`INSPECTION_FORMAT`).

The scripts come from Unicode's Script_Extensions data. A character that several scripts share, such as the Arabic comma, adds no name when the text uses one of those scripts on its own, and stays ambiguous otherwise ("Arabic/Thaana/Yezidi"). Digits, punctuation and spaces belong to no script and are not named. Script names are not languages: Japanese text reads as Hiragana, Katakana and Han.

Repairs are never applied, so the text is described as it is. Text longer than 524,288 UTF-16 code units (1 MiB), text with an unpaired surrogate, or a check that needs more memory than its caps gives "Could not finish checking this text" with the reason and a red `!`, never an ordinary result. Counts are exact at any length: 40,000 zero-width spaces are 40,000 places. [`createInspector` in inspect.mjs](src/inspect.mjs)

A text at the cap takes at most about 0.71 seconds of CPU time and 34.8 MiB of WebAssembly memory to check in Node.js, measured on eighteen adversarial texts such as a zero-width space at every position or 262,144 different characters. `scripts/gate.sh --full` keeps them under 2.8 seconds and 43 MiB and checks that both grow no faster than n log n as the text doubles. [Worst-case check](tests/worst-case.mjs)

## What it cannot see

- Copies in Firefox's PDF viewer, Firefox's own pages, add-on store pages and sites whose access you have removed. The popup there says "This page cannot be checked"; paste the text into its box instead.
- No-break spaces (U+00A0) in page text. Firefox turns them into ordinary spaces when it copies, so they never reach the clipboard and the extension cannot report them there. Narrow no-break spaces (U+202F) and no-break spaces typed into a text field are copied and reported.
- The clipboard itself. The extension reports the selection it captured when the copy started and, if a page's copy handler replaced the data, what the handler supplied. In Firefox 162, the clipboard matched the reported text on all 20 fixture pages that copy text; the 21st, a password field, copies nothing. [Fixture expectations](harness/fixtures.json)
- Writes a page makes without a copy, such as `navigator.clipboard.writeText` from a button. Version 1 does not watch them.

A page can work against the extension. A copy handler that stops the event before it finishes leaves the popup saying the page supplied a copy it could not read. A script can start a copy itself; the popup then says the copy did not start from a copy shortcut or the right-click menu. The badge and popup belong to the browser, so a page cannot draw over them, but it can change what is copied after the check.

## Permissions

- **Access to all websites.** A content script runs in every page and frame from the start of loading so it sees each copy. It reads the selection only during a copy or cut, never writes into the page, and keeps the latest result for the popup in its own memory until the page is closed. You can withdraw access per site in Firefox's add-on settings.
- **Notifications, optional.** Asked for only when you tick "Also show a notification for warnings" in the popup. A warning then also appears as a desktop notification with the popup's first line.

The extension asks for nothing else: no clipboard reading or writing, no tab URLs and no storage. Its pages may only load files from the package itself (`default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; style-src 'self'; img-src 'self'`), so it cannot reach the network, and the manifest declares that it collects no data. `wasm-unsafe-eval` allows the packaged WebAssembly engine to start. [manifest.json](manifest.json)

## Build, test and load

```sh
uv run --offline --no-project python -I scripts/build-extension.py
node --test browser-extension/tests/*.test.mjs
```

The build writes the unpacked extension to `target/extension/`, the same files to `target/extension.zip`, and their SHA-256 digests to `target/extension.SHA256SUMS`. The tests verify that the extension renders the engine's review faithfully on ordinary and suspicious text and that an input over a cap, or a check needing more memory than its caps, never reads as clear. To try the extension, open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick `target/extension/manifest.json`. Firefox removes an unsigned add-on when it restarts.

`harness/run-in-vm.sh` copies every page in [harness/fixtures](harness/fixtures) in a real Firefox inside a virtual machine. It reads the clipboard with `xclip`, compares it with the selection and with what the badge, tooltip, popup and paste box report, and saves a screenshot with the popup open and a close-up of the badge for each page. It then grants the notifications permission and copies one page with a warning to show the notification. Pass window widths as arguments, for example `1280 640`. The expected result of each page is in [harness/fixtures.json](harness/fixtures.json). The VM needs Firefox and geckodriver unpacked under `~/ffx`, and Xvfb, openbox, xclip, xdotool and ImageMagick installed.

## Compare a package with the source

The build compiles the engine with the Rust toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml), remaps build paths and removes the module's debug sections, so the packaged bytes do not depend on where the repository or toolchain is installed. To compare a published package, unzip it, delete its `META-INF/` folder (the store's signature) and run `sha256sum -c` on the digest list from your own build inside that folder.
