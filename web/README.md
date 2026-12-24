# Text policy debugger

The debugger is a web page that shows what in a text deserves attention, and what a field policy would do to it. It opens on an empty editor with the focus in it, and a paste anywhere on the page goes into the editor. Paste text and it shows the `review@1` inspection at once, the same warnings `text-inspect` and the Firefox extension give, with no field policy selected. Each warning card carries what the finding means and what to do, in the words of the engine's catalogue, and the editor marks every warned place, so the strip above it never says all is clear beside a warning. Every chip and card names a character as the engine and `text-inspect` do, code first, as in "U+001B ESCAPE". A card counts every place of its kind and says where the first one is; a right-to-left override's card says how the text is stored and how most viewers display it, such as `Stored as "gnp.exe", but most viewers display it as "exe.png".` The size of the text names its unit, "33 characters, counted as a reader sees them (grapheme clusters)", as `text-inspect measure` counts; hidden tag text is decoded and labelled "do not follow". Choose a field policy, such as a single-line label, to also see whether the text meets that field's requirements, which characters the policy marks, and the `tp1:` policy string you can pass to `text-inspect --policy-string`. A field that accepts text the review warns about never shows a green verdict: it says "Accepted unchanged; the review still warns: 1", from a review of the text the field would store, after its repairs. A refusal reads "Refused as pasted", since the Clean a copy card below judges a cleaned version; each card names what a refusal found in the library's words, so a mixed-script word gives its odd letter: "contains a word that mixes writing systems (CYRILLIC SMALL LETTER A, U+0430, Cyrillic, in a Latin word) after 'Hi p'". A length limit labels the field "modified", as `text-inspect` does. The value a field would keep after its repairs is labelled "Text after repairs". For keyboard users, a Skip to the text link passes the policy controls; in a narrow window the policy picker comes first, as in the tab order. It runs the engine in your browser as WebAssembly (a compiled module the page loads), so no text leaves the page. To try it locally, build the engine once, then assemble and serve the site:

```sh
cargo build -p text-policy-debugger --target wasm32-unknown-unknown --release --locked
uv run --offline --no-project python -I scripts/build-debugger.py --serve
```

The first command needs the Rust target `wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`). The second assembles the site into `target/debugger-site/` and serves it on `127.0.0.1`. It prints the address, for example `http://127.0.0.1:41873/text-policy/`; open that in a browser. Opening `index.html` as a file does not work, because browsers refuse to load modules and WebAssembly from `file:` addresses.

Pass `--port 8000` for a fixed port, `--out DIR` for another site folder, `--wasm FILE` for an engine built elsewhere, and `--zip FILE` for a deterministic offline archive of the site. Without `--serve` the script only assembles the site, and any static file server on `127.0.0.1` can then serve the folder. After editing a file under `web/`, stop the server and run the script again: the site is a copy, not a view of the sources.

## Clean a copy

For text the field refuses or repairs, such as a message with END OF TEXT (U+0003) or hidden tag text, the Clean a copy card below the verdict gives a cleaned copy and every change it makes. Tick the steps to run, such as removing control characters or unexpected invisible characters; as you type or change the policy or the steps, the card lists each change in text order, such as "Removed U+0003 END OF TEXT", with its line and column and the step or field repair that made it, and says whether the field policy accepts the result. A control removed inside a line, such as END OF TEXT in `[3` END OF TEXT ` on`, which stood for a `]`, or a BELL or tab between cells, gets a note that it may have stood for a character, so you can type what it stood for. It offers Copy accepted text only when the policy accepts the cleaned text. When the policy still refuses it, the card says why, names the checks the refusal did not run, and offers Copy proposed text instead. When the steps change nothing, the card says "Cannot be cleaned automatically" (or "Nothing to clean" when nothing warns, or "Accepted; the review still warns: 1" when the field accepts the text as it is) and offers no copy, since a copy would equal the text; when they change some of what the review found, it lists what remains with the catalogue's next step, above the copy, and its verdict is not green. The card and the Field policy panel each show the equivalent `text-inspect` command: `--policy label@1` for a preset as it is, else `--policy-string` with the pinned string. A copy the browser refuses says so beside the button. A policy choice that is incomplete, such as no pack ticked, shows "No valid policy" with its copy buttons off, never the last policy applied.

The steps run in a fixed order: removals first, then the folds, then collapsing spaces, since a removal or a fold can bring two spaces together. They make one recipe of the library's experimental cleaning layer, which the engine runs and then admits as a whole under the policy. A text over a cap is not checked, so nothing is cleaned or offered. [Clean text before admission](../text-policy/docs/cleaning.md)

## Layout

- `debugger/` is the page. `state.mjs` turns the engine's results into what the page shows, `present.mjs` holds the wording of policy results, `review.mjs` that of the inspection and `cleaning.mjs` that of the cleaning card, and `parts/` draws each region. Only the engine decides what a rule matches and what warns; the page never reimplements a rule or the review classification.
- The page link (`#tp1:…`) names the field policy only, and only once one is chosen, so a first visit has a plain address. Opening a link with a policy selects it. No link carries the text, by decision: pasted text would then land in addresses, the browser history and server logs. To share a text, send it with the policy string.
- `shared/` holds the modules with no page code in them: the request and reply protocol, spans and coordinates, how a text is held, and the client that talks to the engine's worker.
- `index.html` is the landing page.

## Test

The browser tests start headless Chromium (found on the usual paths, or set `CHROMIUM_BIN`) and need the engine built as above. Run them with the font configuration that CI uses, so layout checks give the same answers:

```sh
FONTCONFIG_FILE=$PWD/web/tests/fonts.conf node --test web/tests/*.test.mjs
```

The [Firefox extension](../browser-extension/README.md) is a separate package that checks copied text with the same engine.
