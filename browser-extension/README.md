# Copied text check for Firefox

When you copy text from a web page, this extension shows what is actually in it: hidden characters such as zero-width spaces or direction overrides, letters from another alphabet hiding in a word, and the writing systems the text uses. Build it with `uv run --offline --no-project python -I scripts/build-extension.py`, then load `target/extension/manifest.json` from `about:debugging` in Firefox 128 or newer.

## What it shows

After each copy or cut in a page, the toolbar button shows a grey dot for ordinary text and a red `!` for a warning. Its tooltip and popup describe the text, for example "Latin text", "Latin + Cyrillic (limited)", "Direction controls (1) · U+202E" or "Mixed-script words", with the odd letter in brackets and its code point. Warnings come first; ordinary typography such as no-break spaces, tabs or emoji is listed without a warning.

The popup lists each finding with its name and explanation from [the policy catalogue](../text-policy/catalogue.toml). If a page's copy handler put different text on the clipboard, the popup says "Page supplied different text" and shows what was added or left out. A box in the popup checks any text you paste into it, such as text from a PDF or another app.

The check uses the [text-policy](../text-policy/README.md) engine, compiled to WebAssembly, in three steps.

1. Evaluate the text once with every rule refusing and any writing system allowed. Findings at overlapping positions count as one, so a zero-width space is not reported twice.
2. Name the smallest combination of the Latin, Greek, Cyrillic and CJK character sets that admits the rest of the text. When no combination does, count the characters outside all four.
3. Confirm that the policy made of the rules that found nothing accepts the text unchanged.

Repairs are never applied, so the text is described as it is. Text longer than 524,288 UTF-16 code units (1 MiB), more than 65,536 findings or an exhausted work allowance gives "Could not finish checking this text", never an ordinary result. [`createInspector` in inspect.mjs](src/inspect.mjs)

## What it cannot see

- Copies in Firefox's PDF viewer, Firefox's own pages, add-on store pages and sites whose access you have removed. The popup there says "This page cannot be checked"; paste the text into its box instead.
- The clipboard itself. The extension reports the selection it captured when the copy started and, if a page's copy handler replaced the data, what the handler supplied. In the test runs below, the clipboard matched the reported text on every fixture page. Firefox itself turns no-break spaces (U+00A0) in page text into ordinary spaces when it copies, so those never reach the clipboard or the report; narrow no-break spaces (U+202F) do.
- Writes a page makes without a copy, such as `navigator.clipboard.writeText` from a button. Version 1 does not watch them.

A page can work against the extension. A copy handler that stops the event before it finishes leaves the popup saying the page supplied a copy it could not read. A script can start a copy itself; the popup then says the copy did not start from a copy shortcut or the right-click menu. The badge and popup belong to the browser, so a page cannot draw over them, but it can change what is copied after the check.

## Permissions

- **Access to all websites.** A content script runs in every page and frame from the start of loading so it sees each copy. It reads the selection only during a copy or cut, never writes into the page, and keeps the latest result for the popup in its own memory until the page is closed. You can withdraw access per site in Firefox's add-on settings.
- **Notifications, optional.** Asked for only when you tick "Also show a notification for warnings" in the popup.

The extension asks for nothing else: no clipboard reading or writing, no tab URLs and no storage. Its pages may only load files from the package itself (`default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'`), so it cannot reach the network, and the manifest declares that it collects no data. `wasm-unsafe-eval` allows the packaged WebAssembly engine to start. [manifest.json](manifest.json)

## Build, test and load

```sh
uv run --offline --no-project python -I scripts/build-extension.py
node --test browser-extension/tests/*.test.mjs
```

The build writes the unpacked extension to `target/extension/`, the same files to `target/extension.zip`, and their SHA-256 digests to `target/extension.SHA256SUMS`. The tests check the packaged engine on ordinary and suspicious text, the input cap and the work budget. To try the extension, open `about:debugging#/runtime/this-firefox`, choose **Load Temporary Add-on** and pick `target/extension/manifest.json`. Firefox removes an unsigned add-on when it restarts.

`harness/run-in-vm.sh` copies every page in [harness/fixtures](harness/fixtures) in a real Firefox inside a virtual machine. It reads the clipboard with `xclip`, compares it with the selection and with what the badge, tooltip, popup and paste box report, and saves a screenshot with the popup open for each page. The expected result of each page is in [harness/fixtures.json](harness/fixtures.json). The VM needs Firefox and geckodriver unpacked under `~/ffx`, and Xvfb, openbox, xclip, xdotool and ImageMagick installed.

## Compare a package with the source

The build compiles the engine with the Rust toolchain pinned in [rust-toolchain.toml](../rust-toolchain.toml), remaps build paths and removes the module's debug sections, so the packaged bytes do not depend on where the repository or toolchain is installed. To compare a published package, unzip it, delete its `META-INF/` folder (the store's signature) and run `sha256sum -c` on the digest list from your own build inside that folder.
