/**
 * Record what readers receive for each corpus sample: the decision of each field profile, and
 * what the browser extension shows after a copy.
 *
 * Field decisions evaluate the original text under `prose@1` and `label@1` with an unrestricted
 * repertoire and, for varieties written in Latin script (`*_Latn`), with `latin@1`. Each gives
 * "unchanged", "repaired" with the repairs it made, "refused" with the deciding rule, or
 * "incomplete". A passing decision also records the SHA-256 of the accepted UTF-8 bytes, so two
 * runs can be compared on what each policy wrote, not only on which repairs it made. The
 * notification runs the extension's own inspection and presentation code (src/inspect.mjs and
 * src/present.mjs) with its WebAssembly engine and catalogue, all loaded from the built package,
 * and records whether the headline warns, names ordinary typography, names only the writing
 * system, or says the check could not finish.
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

const FIELDS = ["prose@1", "label@1"];
const REPERTOIRES = {
  any: { mode: "unrestricted" },
  "latin@1": { mode: "packs", packs: ["latin@1"] },
};
const policies = new Map();
for (const field of FIELDS) {
  for (const [name, repertoire] of Object.entries(REPERTOIRES)) {
    policies.set(
      `${field} ${name}`,
      tp.Policy.compile({ schema: 1, edition: EDITION, field, repertoire }),
    );
  }
}
const NO_FINDINGS = new tp.ReportOptions({ counts: false, findings: 0 });
// Sized for the longest text the extension inspects, as the extension sizes each evaluation.
const BUDGET = tp.Budget.forMaxInput(MAX_UNITS * 2);

function decide(handle, text) {
  const ev = handle.evaluate(text, BUDGET, NO_FINDINGS);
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
    return { decision: "incomplete" };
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
