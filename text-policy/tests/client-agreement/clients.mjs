// The JavaScript binding and the debugger's engine, for the client-agreement check (run.py):
//   node clients.mjs BINDING_WASM BINDING_SIMD_WASM DEBUGGER_WASM DEBUGGER_SIMD_WASM < requests
// Each request line is JSON: { "pin": a pinned tp1: string, "text": the input as a string,
// "file": whether to give it as UTF-8 bytes, as a file is read, rather than as a string }. Each
// reply line is JSON: { "js": ..., "js_simd": ..., "debugger": ..., "debugger_simd": ... }, each { outcome, accepted, unit, violations,
// repairs } with every location in the client's own unit: the binding counts UTF-16 units of a
// string (bytes of a file) and the debugger's page text likewise; `repairs` is null where the
// client gives none (the debugger shows the accepted text only). The `_simd` clients run the modules
// built with WebAssembly SIMD; the others run the baseline modules.
import fs from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const load = (rel) => import(pathToFileURL(path.join(ROOT, rel)).href);
const [bindingWasm, bindingSimdWasm, debuggerWasm, debuggerSimdWasm] = process.argv.slice(2);

const { loadTextPolicy } = await load("text-policy-ffi/bindings/js/text-policy.mjs");
const tp = await loadTextPolicy(fs.readFileSync(bindingWasm));
const tpSimd = await loadTextPolicy(fs.readFileSync(bindingSimdWasm));

const { DebuggerWorkerClient } = await load("web/shared/worker-client.mjs");
const { createSpecimen } = await load("web/shared/specimen.mjs");
const { WasmDemoBridge } = await load("web/debugger/wasm-bridge.mjs");
const { createWasmWorkerHandler } = await load("web/debugger/worker.mjs");
const { deriveEvaluationViewModel } = await load("web/debugger/evaluation.mjs");

const utf8 = (text) => new TextEncoder().encode(text);
const hex = (bytes) => Buffer.from(bytes).toString("hex");
const spans = (location) =>
  location.kind === "whole_field" ? "field" : location.kind === "disjoint" ? location.spans : [location.span];
// The rule a violation names, as run.py names it: `conflict:RULE` for a repair conflict.
const subject = (reason) =>
  reason.kind === "rule" ? reason.rule : reason.kind === "repair_conflict" ? `conflict:${reason.rule}` : reason.kind;

function viaBinding(tp, pin, text, file) {
  const policy = tp.Policy.parse(pin);
  const result = policy.admit(file ? utf8(text) : text, tp.Options.forMaxInput(4096));
  policy.dispose();
  if (result.outcome === tp.OUTCOME_PASS) {
    return {
      outcome: "pass",
      accepted: hex(utf8(result.text)),
      signature: result.ingress.consumed_signature !== null,
      unit: result.ingress.offset_unit,
      violations: [],
      repairs: result.repairs.map((repair) => ({
        rule: repair.rule,
        source: spans(repair.source),
        surviving: repair.surviving,
      })),
    };
  }
  return {
    outcome: "refuse",
    accepted: null,
    signature: false,
    unit: result.ingress.offset_unit,
    violations: [...result.violations].map((violation) => ({
      subject: subject(violation.reason),
      spans: spans(violation.location),
    })),
    repairs: [],
  };
}

let next = 0;
async function debuggerClient(wasm) {
  const bridge = await WasmDemoBridge.instantiate(new Uint8Array(fs.readFileSync(wasm)));
  const handler = createWasmWorkerHandler({ bridge });
  const client = new DebuggerWorkerClient({
    workerFactory: () => ({
      onmessage: null,
      onerror: null,
      postMessage(message) {
        const { response, buffers } = handler.handleWithBuffers(message);
        const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
        queueMicrotask(() => this.onmessage?.({ data: reply }));
      },
      terminate() {},
    }),
  });
  const capabilities = (await client.run({ op: "capabilities" })).response.operation.capabilities;
  return (pin, text, file) => viaDebugger(client, capabilities, pin, text, file);
}

async function viaDebugger(client, capabilities, pin, text, file) {
  next += 1;
  const specimen = file
    ? createSpecimen({ id: `case-${next}`, kind: "bytes", data: utf8(text) })
    : createSpecimen({
        id: `case-${next}`,
        kind: "utf16-units",
        data: Array.from({ length: text.length }, (_, at) => text.charCodeAt(at)),
      });
  await client.registerSpecimen(specimen);
  const settled = await client.run({
    op: "evaluate",
    key: {
      run: `run-${next}`,
      specimen: { id: specimen.id, revision: specimen.revision },
      interpretation: specimen.defaultInterpretation,
      policy: pin,
      core_options: capabilities.core_options,
      report_options: { characters: 0, skip_plain_whitespace: true },
    },
  });
  const view = deriveEvaluationViewModel(settled);
  if (view.status !== "evaluated") throw new Error(`the debugger did not evaluate ${JSON.stringify(text)}`);
  const core = view.frame.evaluations[0].core.value;
  if (view.verdictKind === "pass") {
    const value = view.acceptedValue;
    const id = value.content?.chunks?.[0]?.buffer?.id;
    const bytes = settled.outboundBuffers?.find((buffer) => buffer.id === id)?.bytes;
    if (!bytes) throw new Error("the debugger's accepted text is not in its reply");
    return {
      outcome: "pass",
      accepted: hex(bytes),
      signature: core.ingress.consumed_signature !== null,
      unit: core.ingress.offset_unit,
      violations: [],
      repairs: null,
    };
  }
  return {
    outcome: "refuse",
    accepted: null,
    signature: false,
    unit: core.ingress.offset_unit,
    violations: view.refusal.violations.map((violation) => ({
      subject: subject(violation.reason),
      spans: spans(violation.location),
    })),
    repairs: null,
  };
}

const debuggerBaseline = await debuggerClient(debuggerWasm);
const debuggerSimd = await debuggerClient(debuggerSimdWasm);

for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  const { pin, text, file } = JSON.parse(line);
  const reply = {
    js: viaBinding(tp, pin, text, file),
    js_simd: viaBinding(tpSimd, pin, text, file),
    debugger: await debuggerBaseline(pin, text, file),
    debugger_simd: await debuggerSimd(pin, text, file),
  };
  process.stdout.write(`${JSON.stringify(reply)}\n`);
}
