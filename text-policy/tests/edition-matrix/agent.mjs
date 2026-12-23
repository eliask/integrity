// The JavaScript producer and consumer of the edition matrix (run.py), through the JS binding
// over the standalone WebAssembly module given as the first argument. It answers the requests
// agent.rs describes, one JSON line per request line, with Policy.build, Policy.parse,
// policy.admit and inspect on UTF-8 bytes. Records are the binding's results; their locations
// are the binding's own (`surviving` in UTF-16 units of the accepted text), which run.py converts.
import { readFile } from "node:fs/promises";
import { createInterface } from "node:readline";

const [wasmPath] = process.argv.slice(2);
const { loadTextPolicy } = await import(new URL("../../../text-policy-ffi/bindings/js/text-policy.mjs", import.meta.url));
const tp = await loadTextPolicy(await readFile(wasmPath));
const options = tp.Options.forMaxInput(65536);
const KINDS = Object.fromEntries(
  Object.entries(tp)
    .filter(([name]) => name.startsWith("POLICY_ERROR_"))
    .map(([name, value]) => [value, name.slice("POLICY_ERROR_".length).toLowerCase()]),
);
const bytes = (hex) => Uint8Array.from(hex.match(/../g) ?? [], (pair) => parseInt(pair, 16));
const hex = (text) => Buffer.from(text, "utf8").toString("hex");

function build(edition, preset, repertoire, actions, limits, bom) {
  const bounds = {};
  for (const limit of limits === "-" ? [] : limits.split(",")) {
    const [unit, low, high] = limit.split(":");
    bounds[unit] = { min: low === "-" ? null : Number(low), max: high === "-" ? null : Number(high) };
  }
  try {
    const policy = tp.Policy.build({
      edition,
      ...(preset === "-" ? {} : { preset }),
      repertoire: repertoire === "any" ? "any" : repertoire.split(","),
      actions: actions === "-" ? {} : Object.fromEntries(actions.split(",").map((item) => item.split("="))),
      limits: bounds,
      bom,
    });
    return { pin: policy.policyString() };
  } catch (error) {
    if (!(error instanceof tp.TextPolicyError)) throw error;
    return { error: { status: error.status === tp.STATUS_UNSUPPORTED ? "unsupported" : "policy_error" } };
  }
}

function admit(pin, data) {
  let policy;
  try {
    policy = tp.Policy.parse(pin);
  } catch (error) {
    if (!(error instanceof tp.TextPolicyError)) throw error;
    return { error: { kind: KINDS[error.kind], span: error.span, stage: "parse" } };
  }
  const { outcome, text, ...record } = policy.admit(bytes(data), options, { diagnostic: true });
  const canonical = policy.policyString();
  policy.dispose();
  return { accepted: outcome === tp.OUTCOME_PASS ? hex(text) : null, policy: canonical, record };
}

function inspect(edition, data) {
  try {
    const { outcome, ...record } = tp.inspect(edition, bytes(data), options, {
      occurrences: 32,
      occurrencesPerFeature: 8,
      characters: 32,
      scalars: 32,
    });
    return { record };
  } catch (error) {
    if (!(error instanceof tp.TextPolicyError) || error.status !== tp.STATUS_UNSUPPORTED) throw error;
    return { error: { status: "unsupported" } };
  }
}

function answer(fields) {
  const [request, ...rest] = fields;
  if (request === "editions" && rest.length === 0) return { editions: tp.editions() };
  if (request === "build" && rest.length === 6) return build(...rest);
  if (request === "admit" && rest.length === 2) return admit(...rest);
  if (request === "inspect" && rest.length === 2) return inspect(...rest);
  return { error: { status: "agent" } };
}

for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
  process.stdout.write(`${JSON.stringify(answer(line.split("\t")))}\n`);
}
