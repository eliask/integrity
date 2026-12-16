/**
 * Record what readers receive for each corpus sample: the decision of each preset, and what the
 * browser extension shows after a copy.
 *
 * Preset decisions evaluate the original text under `prose@1` and `label@1` with an unrestricted
 * repertoire and, for varieties written in Latin script (`*_Latn`), with `latin@1`. Each gives
 * "unchanged", "repaired" with the repairs it made, "refused" with the deciding rule, or
 * "incomplete" when the text or the evaluation needs more than its caps. A passing decision
 * also records the SHA-256 of the accepted UTF-8 bytes, so two runs can be compared on what
 * each policy wrote, not only on which repairs it made. The notification runs the extension's
 * own inspection and presentation code (src/inspect.mjs and src/present.mjs) with its
 * WebAssembly engine and catalogue, all loaded from the built package, and records whether
 * the headline warns, names ordinary typography, names only the writing system, or says the
 * check could not finish.
 *
 * Offline. Build the package first with scripts/build-extension.py. Each output line holds a
 * sample's ID, its variety and the results, including the extension's headline and the word it
 * quotes, if any, which come from the text; keep the output under target/. report.py renders the
 * tables from it.
 *
 *     node text-policy/tools/corpus/outcomes.mjs --out target/corpus/results/outcomes.jsonl \
 *         target/corpus/flores200/prepared/multilingual-1.jsonl \
 *         text-policy/tools/corpus/fixtures/attention-1.jsonl
 */

import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const ROOT = new URL("../../../", import.meta.url);
const { values: args, positionals: samplePaths } = parseArgs({
  options: {
    out: { type: "string" },
    package: { type: "string", default: new URL("target/extension/", ROOT).pathname },
  },
  allowPositionals: true,
});
if (!args.out || samplePaths.length === 0) {
  throw new Error("usage: outcomes.mjs --out RESULTS.jsonl SAMPLES.jsonl...");
}

const pkg = pathToFileURL(args.package.endsWith("/") ? args.package : `${args.package}/`);
const { loadTextPolicy } = await import(new URL("engine/text-policy.mjs", pkg));
const { createInspector, EDITION, MAX_UNITS } = await import(new URL("src/inspect.mjs", pkg));
const { presentInspection, segmentsText } = await import(new URL("src/present.mjs", pkg));
const tp = await loadTextPolicy(await readFile(new URL("engine/text_policy_ffi.wasm", pkg)));
const catalogue = JSON.parse(await readFile(new URL("engine/catalogue.json", pkg), "utf8"));
const inspector = createInspector(tp, catalogue);

const PRESETS = ["prose@1", "label@1"];
const REPERTOIRES = { any: "any", "latin@1": ["latin@1"] };
const policies = new Map();
for (const preset of PRESETS) {
  for (const [name, repertoire] of Object.entries(REPERTOIRES)) {
    policies.set(`${preset} ${name}`, tp.Policy.build({ edition: EDITION, preset, repertoire }));
  }
}
const NO_FINDINGS = new tp.ReportOptions({ counts: false, findings: 0 });
// Sized for the longest text the extension inspects, as the extension sizes each evaluation.
const CAPS = tp.Options.forMaxInput(MAX_UNITS * 2);
const CAPACITY = new Set([
  tp.STATUS_INPUT_TOO_LARGE,
  tp.STATUS_OUTPUT_CAPACITY,
  tp.STATUS_STORAGE_CAPACITY,
  tp.STATUS_ALLOCATION_FAILED,
]);

function decide(handle, text) {
  let ev;
  try {
    ev = handle.evaluate(text, CAPS, NO_FINDINGS);
  } catch (error) {
    if (error instanceof tp.TextPolicyError && CAPACITY.has(error.status)) {
      return { decision: "incomplete" };
    }
    throw error;
  }
  try {
    if (ev.outcome === tp.OUTCOME_PASS) {
      const repairs = [...new Set(ev.ledger.map((record) => record.rule))].sort();
      const output = createHash("sha256").update(ev.acceptedBytes).digest("hex");
      return repairs.length > 0 ? { decision: "repaired", repairs, output } : { decision: "unchanged", output };
    }
    if (ev.outcome === tp.OUTCOME_REFUSE) {
      const refusal = ev.refusal;
      const by = refusal.class === "rule" ? (refusal.matcher === "repertoire" ? "repertoire@1" : refusal.matcher) : refusal.class;
      return { decision: "refused", by };
    }
    throw new Error(`unknown outcome ${ev.outcome}`);
  } finally {
    ev.dispose();
  }
}

function notify(text) {
  const result = inspector.inspect(text);
  const view = presentInspection(result, text, catalogue);
  let shown;
  if (result.status !== "complete") {
    shown = "incomplete";
  } else if (view.loud) {
    shown = "warning";
  } else if (view.items.some((item) => item.level === "quiet")) {
    shown = "quiet";
  } else {
    shown = "plain";
  }
  const loud = view.items.filter((item) => item.level === "loud");
  const quiet = view.items.filter((item) => item.level === "quiet").map((item) => item.rule);
  // A warning about a mixed-script word quotes the first word, as the headline shows it.
  const words = shown === "warning" ? loud[0].words : undefined;
  const word = words?.length > 0 ? segmentsText(words[0].segments) : null;
  return { shown, headline: view.headline, word, loud: loud.map((item) => item.rule), quiet };
}

const lines = [];
for (const path of samplePaths) {
  const reader = createInterface({ input: createReadStream(path, "utf8"), crlfDelay: Infinity });
  for await (const line of reader) {
    const sample = JSON.parse(line);
    const fields = {};
    for (const [key, handle] of policies) {
      if (key.endsWith(" latin@1") && !sample.variety.endsWith("_Latn")) {
        continue;
      }
      fields[key] = decide(handle, sample.text);
    }
    lines.push(JSON.stringify({ id: sample.id, variety: sample.variety, fields, extension: notify(sample.text) }));
  }
}
await writeFile(args.out, `${lines.join("\n")}\n`, "utf8");
for (const handle of policies.values()) {
  handle.dispose();
}
inspector.dispose();
