// A reply that arrives late, for a text or policy the reader has since changed, or from a worker
// the page has since replaced, is never shown as the current decision. Runs the built engine
// behind a worker stand-in that can hold replies back, and drives the page's session.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { createDebuggerSession } from "../debugger/parts/engine-session.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const WASM = path.join(REPO_ROOT, "target/wasm32-unknown-unknown/wasm-size/text_policy_debugger.wasm");

const REPAIRED = "note\u200Bbook"; // prose@1 repairs the zero-width space
const REFUSED = "Report 2026\u0003 final"; // prose@1 refuses the control character

/**
 * Workers over one engine whose replies `hold` can keep back; `held` lists them in order, each
 * delivered when the test calls it, as a late message from its worker would be.
 */
async function holdingWorkers() {
  const bridge = await WasmDemoBridge.instantiate(new Uint8Array(fs.readFileSync(WASM)));
  const handler = createWasmWorkerHandler({ bridge });
  const held = [];
  const workers = { hold: () => false, held, ports: [] };
  workers.factory = () => {
    const port = {
      terminated: false,
      onmessage: null,
      onerror: null,
      postMessage(msg) {
        if (this.terminated) throw new Error("Worker terminated");
        const request = structuredClone(msg);
        const { response, buffers } = handler.handleWithBuffers(request);
        const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
        const deliver = () => this.onmessage?.({ data: reply });
        if (workers.hold(request)) {
          held.push({ op: request.operation.op, key: request.operation.key, deliver });
          return;
        }
        queueMicrotask(() => {
          if (!this.terminated) deliver();
        });
      },
      terminate() {
        this.terminated = true;
      },
    };
    workers.ports.push(port);
    return port;
  };
  workers.dispose = () => bridge.dispose();
  return workers;
}

/** Waits until `condition()` holds, letting queued work run in between. */
async function until(condition, what) {
  for (let i = 0; i < 2000; i += 1) {
    if (condition()) return;
    await new Promise((r) => setTimeout(r, 1));
  }
  assert.fail(`timed out waiting for ${what}`);
}

/**
 * Records what the reader sees after every change, and whether a shown result is of the current
 * text and policy: an evaluated result must name the specimen revision and the pinned policy on
 * screen. (A listener that threw would only make the session report a failure.)
 */
function watch(session) {
  const seen = [];
  seen.mismatches = [];
  session.subscribe((vm, state) => {
    const ev = state.evaluationVm;
    if (ev?.status === "evaluated") {
      const key = ev.frame.evaluations[0].key;
      if (
        key.specimen.id !== state.specimen.id ||
        key.specimen.revision !== state.specimen.revision ||
        key.policy !== state.policy.pinned
      ) {
        seen.mismatches.push({ shown: key, current: state.specimen.revision, heading: vm.decision.heading });
      }
    }
    seen.push({ heading: vm.decision.heading, text: state.sourceMap?.displayText ?? null });
  });
  return seen;
}

test("a late result for the previous text is not shown for the new text", async () => {
  const workers = await holdingWorkers();
  const client = new DebuggerWorkerClient({ workerFactory: workers.factory, watchdogTimeoutMs: 0 });
  const session = createDebuggerSession({ client, baseFieldId: "prose@1", initialText: REPAIRED });
  const seen = watch(session);
  try {
    // The first text's evaluation is held back while the reader types another.
    let holding = true;
    workers.hold = (msg) => holding && msg.operation.op === "evaluate";
    const started = session.init();
    await until(() => workers.held.length === 1, "the first evaluation");
    holding = false;
    const typed = session.setTypedText(REFUSED);
    const from = seen.length;
    workers.held[0].deliver();
    const vm = await typed;
    await started;

    assert.equal(vm.decision.heading, "Refused as pasted");
    assert.deepEqual(seen.mismatches, []);
    const after = seen.slice(from);
    assert.ok(after.length > 0);
    for (const { heading, text } of after) {
      assert.notEqual(heading, "Accepted with 1 repair", `the earlier text's result is not shown for ${text}`);
    }
  } finally {
    session.dispose();
    client.dispose();
    workers.dispose();
  }
});

test("a late result under the previous policy is not shown after a policy edit", async () => {
  const workers = await holdingWorkers();
  const client = new DebuggerWorkerClient({ workerFactory: workers.factory, watchdogTimeoutMs: 0 });
  const session = createDebuggerSession({ client, baseFieldId: "prose@1", initialText: REPAIRED });
  const seen = watch(session);
  try {
    await session.init();
    assert.equal(session.getViewModel().decision.heading, "Accepted with 1 repair");
    const rule = session.getState().evaluationVm.frame.ledgers[0].items[0].rule;

    // Refusing the repaired rule is held back while the reader sets it back to repair.
    let holding = true;
    workers.hold = (msg) => holding && msg.operation.op === "evaluate";
    const refused = session.setRuleAction(rule, "reject");
    await until(() => workers.held.length === 1, "the evaluation under the edited policy");
    const refusePolicy = workers.held[0].key.policy;
    holding = false;
    const repaired = session.setRuleAction(rule, "repair");
    const from = seen.length;
    workers.held[0].deliver();
    const vm = await repaired;
    await refused;

    assert.equal(vm.decision.heading, "Accepted with 1 repair");
    assert.notEqual(session.getState().policy.pinned, refusePolicy);
    assert.deepEqual(seen.mismatches, []);
    for (const { heading } of seen.slice(from)) {
      assert.notEqual(heading, "Refused as pasted", "the refusing policy's result is not shown");
    }
  } finally {
    session.dispose();
    client.dispose();
    workers.dispose();
  }
});

test("a late reply from a replaced worker is not shown", async () => {
  const workers = await holdingWorkers();
  const client = new DebuggerWorkerClient({ workerFactory: workers.factory, watchdogTimeoutMs: 50 });
  const session = createDebuggerSession({ client, baseFieldId: "prose@1", initialText: REPAIRED });
  const seen = watch(session);
  try {
    // The first worker never answers the first evaluation; the watchdog replaces it.
    let holding = true;
    workers.hold = (msg) => holding && msg.operation.op === "evaluate";
    const started = session.init();
    await until(() => workers.held.length === 1, "the first evaluation");
    await started;
    assert.equal(client.workerEpoch, "2");
    assert.equal(session.getViewModel().phase, "error");

    // The reader checks another text on the new worker; its reply is held too.
    const typed = session.setTypedText(REFUSED);
    await until(() => workers.held.length === 2, "the evaluation on the new worker");
    holding = false;
    // The first worker's reply arrives late, then the new worker's.
    const from = seen.length;
    workers.held[0].deliver();
    assert.equal(seen.length, from, "the replaced worker's reply changes nothing on screen");
    workers.held[1].deliver();
    const vm = await typed;

    assert.equal(vm.decision.heading, "Refused as pasted");
    assert.deepEqual(seen.mismatches, []);
    for (const { heading } of seen.slice(from)) {
      assert.notEqual(heading, "Accepted with 1 repair", "the replaced worker's result is not shown");
    }
  } finally {
    session.dispose();
    client.dispose();
    workers.dispose();
  }
});
