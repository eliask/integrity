# Text policy debugger

The debugger is a web page that shows what in a text deserves attention, and what a field policy would do to it. It opens on an empty editor: paste text and it shows the `review@1` inspection at once, the same warnings `text-inspect` and the Firefox extension give, with no field policy selected. Choose a field policy, such as a single-line label, to also see whether the text meets that field's requirements, which characters the policy marks, and the `tp1:` policy string you can pass to `text-inspect --policy-string`. It runs the engine in your browser as WebAssembly (a compiled module the page loads), so no text leaves the page. To try it locally, build the engine once, then assemble and serve the site:

```sh
cargo build -p text-policy-debugger --target wasm32-unknown-unknown --release --locked
uv run --offline --no-project python -I scripts/build-debugger.py --serve
```

The first command needs the Rust target `wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown`). The second assembles the site into `target/debugger-site/` and serves it on `127.0.0.1`. It prints the address, for example `http://127.0.0.1:41873/text-policy/`; open that in a browser. Opening `index.html` as a file does not work, because browsers refuse to load modules and WebAssembly from `file:` addresses.

Pass `--port 8000` for a fixed port, `--out DIR` for another site folder, `--wasm FILE` for an engine built elsewhere, and `--zip FILE` for a deterministic offline archive of the site. Without `--serve` the script only assembles the site, and any static file server on `127.0.0.1` can then serve the folder. After editing a file under `web/`, stop the server and run the script again: the site is a copy, not a view of the sources.

## Layout

- `debugger/` is the page. `state.mjs` turns the engine's results into what the page shows, `present.mjs` holds the wording of policy results and `review.mjs` that of the inspection, and `parts/` draws each region. Only the engine decides what a rule matches and what warns; the page never reimplements a rule or the review classification.
- The page link (`#tp1:…`) names the field policy only, and only once one is chosen, so a first visit has a plain address. Opening a link with a policy selects it.
- `shared/` holds the modules with no page code in them: the request and reply protocol, spans and coordinates, how a text is held, and the client that talks to the engine's worker.
- `index.html` is the landing page.

## Test

The browser tests start headless Chromium (found on the usual paths, or set `CHROMIUM_BIN`) and need the engine built as above. Run them with the font configuration that CI uses, so layout checks give the same answers:

```sh
FONTCONFIG_FILE=$PWD/web/tests/fonts.conf node --test web/tests/*.test.mjs
```

The [Firefox extension](../browser-extension/README.md) is a separate package that checks copied text with the same engine.
