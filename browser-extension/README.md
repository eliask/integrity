# Copied text check for Firefox

When you copy text from a web page, this extension shows what is actually in it: hidden characters such as zero-width spaces or direction overrides, letters from another alphabet hiding in a word, and the scripts the text is written in. Build it with `uv run --offline --no-project python -I scripts/build-extension.py`, then load `target/extension/manifest.json` from `about:debugging` in Firefox 128 or newer (tested in Firefox 162).

## What it shows

After each copy or cut in a page, the toolbar button shows a grey dot for ordinary text and a red `!` for a warning. Its tooltip and the popup's first line describe the text, for example "Latin text · 3 no-break spaces", "Thai text", "Latin and Arabic text", "Direction controls: right-to-left override · U+202E" or "Mixed-script words: p[а]ypal · Cyrillic U+0430", with the odd letter in brackets. Warnings come first; ordinary typography such as no-break spaces, soft hyphens, tabs, emoji, the superscript in m², a lone ℝ in a formula or a zero width non-joiner left beside a space or punctuation in Arabic-script text such as Persian is named without a warning.

Below that line, the popup shows the start of what you selected and lists each finding with its label, the characters it found by code point and Unicode name, and its explanation from [the policy catalogue](../text-policy/catalogue.toml). Every excerpt is drawn so that direction controls in it cannot rearrange the popup. A long run of hidden characters, such as a hidden tag text, shows its first six as code points and then "+n more", and its heading gives the count, for example "Hidden tag characters (28)"; a cut excerpt ends in an ellipsis instead of being clipped. For a right-to-left override the popup also says how the text after it is stored and how most viewers display it, reversed. If a page's copy handler put different text on the clipboard, the popup says "Page supplied different text" and shows what was added or left out. A box in the popup checks any text you paste into it, such as text from a PDF or another app. The box reads a paste from the clipboard event, so carriage returns survive even though a text box shows every line ending as a line feed.

The check uses the [text-policy](../text-policy/README.md) engine, compiled to WebAssembly with only the Unicode edition that `EDITION` in the inspector names. One inspection of the text gives the matches of every rule, the scripts the text uses and, for each different character in it, the edition's General_Category, White_Space and Script_Extensions values. The inspector refuses an engine whose inspection results are in another format than the one it reads (`INSPECTION_FORMAT`).

- Findings at overlapping positions count as one, so a zero-width space is not reported twice, and take the name of the most serious of them, so a stack of eight accents warns as excessive marks rather than passing as a decomposed letter. A wider finding that spans several matches of that most serious rule, such as a blank text, a run of trailing spaces or a word, does not make them count as one: three no-break spaces at the end of a line are three look-alike spaces.
- The scripts come from Unicode's Script_Extensions data. A character that several scripts share, such as the Arabic comma, adds no name when the text uses one of those scripts on its own, and stays ambiguous otherwise ("Arabic/Thaana/Yezidi"). Digits, punctuation and spaces belong to no script and are not named. Script names are not languages: Japanese text reads as Hiragana, Katakana and Han.
- Every decision about a character takes its facts from that edition, not from the browser, whose Unicode tables can be of another version: whether a styled character is a digit or a letter beside other letters, which letters stand beside a non-joiner and what lies between, which script the odd letter of a mixed-script word has, and whether a text is only spaces and line breaks. Unicode 18 added the Latin letter U+A7DD, for example; a browser with Unicode 17 tables calls it unassigned, but a mathematical italic x beside it still warns as a styled letter inside a word. Only drawing uses the browser's tables: a character the browser does not know is shown as its code point.

Repairs are never applied, so the text is described as it is. Text longer than 524,288 UTF-16 code units (1 MiB), more than 65,536 rule matches or a check that needs more memory than its caps gives "Could not finish checking this text", never an ordinary result. So does a text with more than 65,536 different characters when the check needs the facts of one above the lowest 65,536: a styled character or a letter beside it, a letter beside a non-joiner, or a letter of a mixed-script word.

The limit counts rule matches, not places: several rules can match one character, so 32,769 zero-width spaces, each an invisible character and paste debris, stop the check, and so do 32,769 Windows line endings. A check stopped there lists every kind of finding that matched, with characters it found, but no counts: grouping matches into places, naming each place and telling warnings from ordinary typography need every match. The popup's last line gives the number of rule matches. [`createInspector` in inspect.mjs](src/inspect.mjs)

A text at the cap takes at most about 0.65 seconds of CPU time and 28.3 MiB of WebAssembly memory to inspect in Node.js, measured on eighteen adversarial texts such as a zero-width space after every character or 262,144 different characters. Listing the facts of 65,536 different characters adds about 4.4 MiB. `scripts/gate.sh --full` keeps them under 2.8 seconds and 43 MiB and checks that both grow no faster than n log n as the text doubles. [Worst-case check](tests/worst-case.mjs)

## What it cannot see

- Copies in Firefox's PDF viewer, Firefox's own pages, add-on store pages and sites whose access you have removed. The popup there says "This page cannot be checked"; paste the text into its box instead.
- No-break spaces (U+00A0) in page text. Firefox turns them into ordinary spaces when it copies, so they never reach the clipboard and the extension cannot report them there. Narrow no-break spaces (U+202F) and no-break spaces typed into a text field are copied and reported.
- The clipboard itself. The extension reports the selection it captured when the copy started and, if a page's copy handler replaced the data, what the handler supplied. In the test runs described below, in Firefox 162 at two window widths, the clipboard matched the reported text on all 20 fixture pages that copy text; the 21st, a password field, copies nothing.
- Writes a page makes without a copy, such as `navigator.clipboard.writeText` from a button. Version 1 does not watch them.

A page can work against the extension. A copy handler that stops the event before it finishes leaves the popup saying the page supplied a copy it could not read. A script can start a copy itself; the popup then says the copy did not start from a copy shortcut or the right-click menu. The badge and popup belong to the browser, so a page cannot draw over them, but it can change what is copied after the check.

## Permissions

- **Access to all websites.** A content script runs in every page and frame from the start of loading so it sees each copy. It reads the selection only during a copy or cut, never writes into the page, and keeps the latest result for the popup in its own memory until the page is closed. You can withdraw access per site in Firefox's add-on settings.
- **Notifications, optional.** Asked for only when you tick "Also show a notification for warnings" in the popup. A warning then also appears as a desktop notification with the popup's first line.

The extension asks for nothing else: no clipboard reading or writing, no tab URLs and no storage. Its pages may only load files from the package itself (`default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'`), so it cannot reach the network, and the manifest declares that it collects no data. `wasm-unsafe-eval` allows the packaged WebAssembly engine to start. [manifest.json](manifest.json)

## Build, test and load

```sh
uv run --offline --no-project python -I scripts/build-extension.py
node --test browser-extension/tests/*.test.mjs
```

The build writes the unpacked extension to `target/extension/`, the same files to `target/extension.zip`, and their SHA-256 digests to `target/extension.SHA256SUMS`. The tests check the packaged engine on ordinary and suspicious text, the input cap and a check that needs more memory than its caps. To try the extension, open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick `target/extension/manifest.json`. Firefox removes an unsigned add-on when it restarts.

`harness/run-in-vm.sh` copies every page in [harness/fixtures](harness/fixtures) in a real Firefox inside a virtual machine. It reads the clipboard with `xclip`, compares it with the selection and with what the badge, tooltip, popup and paste box report, and saves a screenshot with the popup open and a close-up of the badge for each page. It then grants the notifications permission and copies one page with a warning to show the notification. Pass window widths as arguments, for example `1280 640`. The expected result of each page is in [harness/fixtures.json](harness/fixtures.json). The VM needs Firefox and geckodriver unpacked under `~/ffx`, and Xvfb, openbox, xclip, xdotool and ImageMagick installed.

## Compare a package with the source

The build compiles the engine with the Rust toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml), remaps build paths and removes the module's debug sections, so the packaged bytes do not depend on where the repository or toolchain is installed. To compare a published package, unzip it, delete its `META-INF/` folder (the store's signature) and run `sha256sum -c` on the digest list from your own build inside that folder.
