// Rule cards use one action vocabulary and one set of status lines for every rule.
// Runs the real debugger session against the built engine, without a browser.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { CURATED_EXAMPLES, createDebuggerSession } from "../debugger/parts/engine-session.mjs";
import { presentRule } from "../debugger/present.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const WASM = path.join(
  REPO_ROOT,
  "target/wasm32-unknown-unknown/release/text_policy_debugger.wasm",
);

const STATUS_LINES = [
  /^Refuses this text in (1 place|[2-9]\d* places|1\d+ places)\.$/,
  /^Cannot repair this text in (1 place|[2-9]\d* places|1\d+ places), so it is refused\.$/,
  /^Repairs this text in (1 place|[2-9]\d* places|1\d+ places)\.$/,
  /^Permitted by this rule; refused by .+\.$/,
  /^Repairs are not shown because this text is refused\.$/,
  /^Would refuse matching text\.$/,
  /^Would repair matching text\.$/,
  /^Permits these characters\.$/,
];

async function startSession() {
  const bridge = await WasmDemoBridge.instantiate(new Uint8Array(fs.readFileSync(WASM)));
  const handler = createWasmWorkerHandler({ bridge });
  const client = new DebuggerWorkerClient({
    workerFactory: () => ({
      onmessage: null,
      onerror: null,
      postMessage(msg) {
        const { response, buffers } = handler.handleWithBuffers(msg);
        const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
        queueMicrotask(() => this.onmessage?.({ data: reply }));
      },
      terminate() {},
    }),
  });
  const capabilities = (await client.runPrimary({ op: "capabilities" })).response.operation
    .capabilities;
  const session = createDebuggerSession({ client });
  await session.init();
  return { session, catalogue: capabilities.catalogue };
}

function ruleRows(vm) {
  return [...vm.policyPanel.affectedRules, ...vm.policyPanel.otherRules];
}

// The probes that explain refusals settle after the main check.
function settledProbes(session) {
  return new Promise((resolve) => {
    const check = () => {
      const st = session.getState();
      if (st.phase !== "checking" && st.permitProbe) {
        unsubscribe();
        resolve(session.getViewModel());
      }
    };
    const unsubscribe = session.subscribe(check);
    check();
  });
}

test("rule text comes only from the catalogue", () => {
  assert.throws(() => presentRule("paste-debris@1", {}), /No catalogue entry for rule paste-debris@1/);
});

test("every rule offers Refuse, Repair and Permit in that order, Repair only with a stated effect", async () => {
  const { session, catalogue } = await startSession();
  const repairable = catalogue.rules.filter((r) => r.supports_repair);
  assert.ok(repairable.length > 0);
  for (const rule of catalogue.rules) {
    assert.ok(rule.summary?.trim(), `${rule.id} needs a summary`);
    if (rule.supports_repair) {
      assert.match(rule.repair_effect ?? "", /^[a-z][^.]*[^.\s]$/, `${rule.id} needs a repair_effect`);
    } else {
      assert.equal(rule.repair_effect, undefined, `${rule.id} cannot repair`);
    }
  }

  const rows = ruleRows(session.getViewModel());
  assert.deepEqual(rows.map((r) => r.id).sort(), catalogue.rules.map((r) => r.id).sort());
  for (const row of rows) {
    const canRepair = catalogue.rules.find((r) => r.id === row.id).supports_repair;
    assert.deepEqual(
      row.allowedActions.map((a) => `${a.value}:${a.label}`),
      canRepair
        ? ["reject:Refuse", "repair:Repair", "permit:Permit"]
        : ["reject:Refuse", "permit:Permit"],
      row.id,
    );
  }

  for (const rule of repairable) {
    const vm = await session.setRuleAction(rule.id, "repair");
    const row = ruleRows(vm).find((r) => r.id === rule.id);
    assert.equal(row.repairNote, `Repair ${rule.repair_effect}.`);
  }
  const refused = await session.setRuleAction(repairable[0].id, "reject");
  assert.equal(ruleRows(refused).find((r) => r.id === repairable[0].id).repairNote, null);
});

test("status lines use the same wording for every rule and example", async () => {
  const { session } = await startSession();
  const seen = new Set();
  const check = (vm, label) => {
    for (const row of ruleRows(vm)) {
      assert.ok(
        STATUS_LINES.some((re) => re.test(row.effectLine)),
        `${label}: ${row.id} says ${JSON.stringify(row.effectLine)}`,
      );
      seen.add(row.effectLine);
    }
  };
  for (const example of CURATED_EXAMPLES) {
    await session.selectExample(example.id);
    const vm = session.getViewModel().decision.kind === "refuse"
      ? await settledProbes(session)
      : session.getViewModel();
    check(vm, example.id);
  }

  await session.selectExample("zwsp-inside-word");
  const zwsp = ruleRows(session.getViewModel()).find((r) => r.id === "paste-debris@1");
  assert.equal(zwsp.repairNote, "Repair removes them.");
  assert.equal(zwsp.effectLine, "Repairs this text in 1 place.");

  // Permit does not override the packs: the emoji card says what still refuses them.
  await session.selectExample("emoji-in-text");
  await session.setRepertoireMode("pack-union");
  const latin = await settledProbes(session);
  check(latin, "emoji under Latin");
  const emoji = ruleRows(latin).find((r) => r.id === "emoji@1");
  assert.equal(emoji?.effectLine, "Permitted by this rule; refused by Allowed characters (Latin).");
  assert.ok(seen.has("Refuses this text in 1 place."));
  assert.ok(seen.has("Permits these characters."));
});
