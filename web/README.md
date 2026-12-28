# Text policy debugger

The debugger is a local web page that shows what in a text deserves attention and what a field policy does to it. It runs the engine in your browser as WebAssembly, so no text leaves the page. Build the engine once, then assemble and serve the site:

```sh
cargo build -p text-policy-debugger --target wasm32-unknown-unknown --profile wasm-size --no-default-features --features edition-u18 --locked
CARGO_TARGET_DIR=target/wasm-simd CARGO_ENCODED_RUSTFLAGS=-Ctarget-feature=+simd128 \
  cargo build -p text-policy-debugger --target wasm32-unknown-unknown --profile wasm-size --no-default-features --features edition-u18 --locked
uv run --offline --no-project python -I scripts/build-debugger.py --serve
```

## Run it locally

The first two commands build the engine twice and need the `wasm32-unknown-unknown` Rust target (`rustup target add wasm32-unknown-unknown`): the page loads the build that uses WebAssembly SIMD, which is faster, when the browser supports SIMD, and the baseline build otherwise. They give identical results, and a browser downloads only the one it loads. The third assembles the site into `target/debugger-site/` and serves it on `127.0.0.1`, printing an address such as `http://127.0.0.1:41873/text-policy/`. Open that address in a browser: opening `index.html` directly from disk fails because browsers block module and WebAssembly loads from `file:` URLs.

- **Options:** `--port 8000` sets a fixed port, `--out DIR` chooses another output folder, `--wasm FILE` and `--simd-wasm FILE` use engines built elsewhere, and `--zip FILE` writes a deterministic offline archive. Without `--serve`, the script only assembles the site for any static file server on `127.0.0.1`.
- **After edits:** the site is a copy, not a live view of `web/`. Stop the server and run `build-debugger.py` again after editing files under `web/`.

## What the debugger shows

- **Input and encoding.** The editor opens empty and focused; pasting anywhere on the page goes into it. Opened files are read from their byte-order mark (UTF-8 or UTF-16), and a **File encoding** selector appears beside the file, matching `--encoding` in `text-inspect`. A file that looks like UTF-16 without a signature says so; choose UTF-16LE or UTF-16BE to read it that way. Malformed UTF-16 (odd byte count or unpaired surrogate) is refused, as `text-inspect` refuses it.
- **Review warnings (`review@1`).** With no field policy selected, pasting shows the same `review@1` warnings as `text-inspect` and the Firefox extension. Warning cards use the engine's catalogue wording (meaning and next step), count every place of each kind with the first location, and mark every warned place in the editor.
- **Headline and character naming.** The review opens with one line for its first warning (such as `Mixed-script word: p[U+0430]ypal (Cyrillic)` or `Hidden tag characters: 28 tag characters spell hidden text`) and counts any other kinds. Characters are named code point first (`U+001B ESCAPE`). Right-to-left overrides show stored versus displayed order (for example, `Stored as "gnp.exe", but most viewers display it as "exe.png".`). Hidden tag text is decoded and labelled "do not follow".
- **Counts and line numbers.** Violation counts read "rule matches", because one place can match several rules. The status line names the empty line after a final line break as such, so it never counts past the review's line count. Text size names its unit (`"33 characters, counted as a reader sees them (grapheme clusters)"`), matching `text-inspect measure`.
- **Field policy verdicts.** Choose a field policy (such as a single-line label) to see whether the text meets its requirements, which characters it marks, and the `tp1:` string for `text-inspect --policy-string`.
  - If a field accepts text that the review still warns about, the verdict says `"Accepted unchanged; the review still warns: 1"` (computed after field repairs) rather than showing green.
  - Refusals read `"Refused as pasted"` (or `"Refused as the file is"` for an opened file), with each card using library wording such as `"contains a word that mixes writing systems (U+0430 CYRILLIC SMALL LETTER A (Cyrillic) in a Latin word) after 'Hi p'"`.
  - A length limit marks the field `"modified"`, matching `text-inspect`. The repaired value is labelled `"Text after repairs"`.
- **Keyboard and narrow screens.** A **Skip to the text** link bypasses the policy controls. In a narrow window, the policy picker moves ahead of the editor to match tab order.

## Clean a copy

When a field refuses text (such as `U+0003 END OF TEXT` or hidden tag text), the **Clean a copy** card starts from the engine's suggested cleaning, ticked as its first step (for example, `"Suggested for what the field refuses: replace U+0003 END OF TEXT with a space"`).

- **Controls inside a line.** Controls such as `U+0003` in `[3` END OF TEXT ` on` (standing for `]`), or a BELL or tab between cells, may have stood for a visible character. The suggestion replaces them with a space instead of deleting them, and adds a note with the location so you can type the intended character over it. Notes refer to the page's controls (such as setting a rule to Repair) rather than CLI flags; only the equivalent command shows flags.
- **Additional steps.** Tick extra steps (such as removing unexpected invisible characters) to run after the suggested operations. They run in fixed order: removals, then folds, then collapsing spaces, forming one recipe of the library's experimental cleaning layer that is admitted as a whole under the policy.
- **Change list and notes.** Changes appear in text order with line, column and source (for example, `"Replaced U+0003 END OF TEXT with a space"` and `"By the suggested cleaning"`). Notes also report the suggestion's byte-order-mark reading and items that need manual judgement, such as direction marks or characters accepted elsewhere in the text.
- **Copy states and equivalent command.**
  - **Copy accepted text** appears only when the policy accepts the cleaned text. If it still refuses it, the card explains why, lists checks the refusal did not run, and offers **Copy proposed text**.
  - When no step is chosen or steps change nothing, the card shows `"Cannot be cleaned automatically"`, `"Nothing to clean"`, `"Accepted; the review still warns: 1"`, or `"Accepted with repairs"` (amber), with no copy button. When steps resolve only part of what the review found, remaining items appear with the catalogue's next step above the copy button.
  - Both the card and the Field policy panel show the equivalent `text-inspect` command (`--policy label@1` for an unmodified preset, otherwise `--policy-string` with the pinned string).
  - If the browser refuses a copy, the message appears beside the button.
- **Incomplete policy choices and caps.** An incomplete policy choice (such as no pack ticked) displays `"No valid policy"` with copy buttons disabled, never applying the previous policy while a length limit is typed. Writing-system packs allow every letter of their script and do not stop same-script lookalikes (such as a dotless i in a Latin name). Text over a cap is not checked, so nothing is cleaned or offered. [Clean text before admission](../text-policy/docs/cleaning.md)

## Layout

- `debugger/` holds the page code: `state.mjs` maps engine results to view state, `present.mjs` holds policy wording, `review.mjs` inspection wording, `cleaning.mjs` cleaning-card wording, and `parts/` draws each region. Rule matching, review classification and cleaning suggestions come only from the engine.
- The URL fragment carries either a built-in gallery case (`#case=<id>`, which loads the case text and its suggested policy) or a chosen field policy (`#tp1:...`). Pasted or typed text still never enters addresses, browser history, or server logs. Opening a link with a policy selects it. To share a text, send it with the policy string.
- `shared/` holds page-independent modules: request and reply protocol, spans and coordinates, text storage, and the worker client.
- `index.html` is the landing page.

## Test

The browser tests launch headless Chromium (found on standard paths, or set `CHROMIUM_BIN`) and need the engine built as above. Run them with CI's font configuration so layout checks match:

```sh
FONTCONFIG_FILE=$PWD/web/tests/fonts.conf node --test web/tests/*.test.mjs
```

The [Firefox extension](../browser-extension/README.md) checks copied text with the same engine.
