// Start the browser extension's inspector on an engine and record what it shows for each text:
// node extension.mjs CATALOGUE_JSON ENGINE_WASM TEXTS_JSON. The engine is the extension's
// WebAssembly module built with the editions of one installation. The reply is one JSON object
// for run.py: the engine's editions, the edition the inspector is configured with, and either
// the error that stopped it from starting or, for each text, its result, its presentation and
// the edition of every inspection it asked for.
import { readFile } from "node:fs/promises";

const [cataloguePath, wasmPath, textsJson] = process.argv.slice(2);
const repo = new URL("../../../", import.meta.url);
const { loadTextPolicy } = await import(new URL("text-policy-ffi/bindings/js/text-policy.mjs", repo));
const { createInspector, EDITION } = await import(new URL("browser-extension/src/inspect.mjs", repo));
const { presentInspection } = await import(new URL("browser-extension/src/present.mjs", repo));

const tp = await loadTextPolicy(await readFile(wasmPath));
const catalogue = JSON.parse(await readFile(cataloguePath, "utf8"));
const calls = [];
const recording = { ...tp, inspect: (edition, ...rest) => (calls.push(edition), tp.inspect(edition, ...rest)) };
const reply = { editions: tp.editions().map((edition) => edition.id), configured: EDITION };
let inspector = null;
try {
  inspector = createInspector(recording, catalogue);
} catch (error) {
  reply.startError = error.message;
}
if (inspector) {
  reply.texts = {};
  for (const [name, text] of Object.entries(JSON.parse(textsJson))) {
    calls.length = 0;
    const result = inspector.inspect(text);
    const view = presentInspection(result, text, catalogue);
    reply.texts[name] = { result: { ...result, names: [...result.names] }, view, calls: [...calls] };
  }
}
process.stdout.write(JSON.stringify(reply));
