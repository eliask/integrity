// The debugger reads and writes tp1: policy strings only through the engine, and its policy
// controls reproduce every conformance vector exactly. Runs the built engine without a browser.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { createDebuggerSession } from "../debugger/parts/engine-session.mjs";
import { PolicyComposerController } from "../debugger/policy.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const WASM = path.join(REPO_ROOT, "target/wasm32-unknown-unknown/release/integrity_debugger_wasm.wasm");
const VECTORS = JSON.parse(
  fs.readFileSync(path.join(REPO_ROOT, "text-policy/spec/vectors/vectors.json"), "utf8"),
).policy_strings;

async function startClient() {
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
  const catalogue = (await client.runPrimary({ op: "capabilities" })).response.operation
    .capabilities.catalogue;
  return { client, catalogue };
}

test("repertoire, limit and BOM edits keep a named field; a rule edit unnames it", async () => {
  const { client, catalogue } = await startClient();
  const composer = new PolicyComposerController(catalogue);
  composer.selectNamedFieldPreset("prose@1", { repertoire: { mode: "unrestricted" }, rules: {}, limits: {} });

  composer.setRepertoire({ mode: "pack-union", packs: ["latin@1"] });
  let compiled = await composer.compile({ client });
  assert.equal(compiled.policy.field, "prose@1");
  assert.equal(compiled.policyString, VECTORS.valid.prose.string);

  composer.setLimit("max_graphemes", 80);
  compiled = await composer.compile({ client });
  assert.equal(compiled.policy.field, "prose@1");
  assert.match(compiled.policyString, /:prose@1:latin@1:graphemes=\.\.80:[0-9a-f]{16}$/);

  const label = new PolicyComposerController(catalogue);
  label.selectNamedFieldPreset("label@1", {
    repertoire: { mode: "unrestricted" },
    rules: {},
    limits: {},
    bom: "strip-encoded-signature",
  });
  compiled = await label.compile({ client });
  assert.equal(compiled.policyString, VECTORS.valid["bom-strip"].string);

  composer.setRuleAction("emoji@1", "reject");
  compiled = await composer.compile({ client });
  assert.equal(compiled.policy.field, null);
  assert.match(compiled.policyString, /:custom\+prose@1:latin@1:emoji@1=reject,graphemes=\.\.80:[0-9a-f]{16}$/);
});

test("every valid vector restores to controls that spell the same pinned string", async () => {
  const { client } = await startClient();
  const session = createDebuggerSession({ client });
  await session.init();
  for (const [name, vector] of Object.entries(VECTORS.valid)) {
    for (const input of [vector.string, vector.short]) {
      const vm = await session.applyLinkPolicy(input);
      assert.equal(vm.policyPanel.linkError, null, `${name}: ${input}`);
      assert.equal(vm.policyPanel.policyString, vector.string, `${name}: ${input}`);
      assert.equal(vm.decision.kind === "error", false, `${name}: text is checked`);
      assert.equal(session.getState().policy.digest, vector.sha256, `${name}: same policy digest`);
    }
  }
});

test("every invalid vector is refused, suspends checking, and Reset resumes it", async () => {
  const { client } = await startClient();
  const session = createDebuggerSession({ client });
  await session.init();
  for (const [name, vector] of Object.entries(VECTORS.invalid)) {
    const vm = await session.applyLinkPolicy(vector.string);
    assert.equal(vm.policyPanel.policyString, null, name);
    assert.equal(vm.policyPanel.linkError?.input, vector.string, name);
    assert.match(vm.policyPanel.linkError.message, /^[A-Z].*[^\s]$/, name);
    assert.equal(vm.decision.heading, "Not checked", name);
    assert.equal(session.getState().evaluationVm, null, name);
  }
  // New text stays unchecked while the link is refused.
  const typed = await session.setTypedText("note\u200Bbook");
  assert.equal(typed.decision.heading, "Not checked");
  assert.equal(typed.markers.length, 0);

  const reset = await session.resetPolicy();
  assert.equal(reset.policyPanel.linkError, null);
  assert.match(reset.policyPanel.policyString, /^tp1:[^:]+:prose@1:any:[0-9a-f]{16}$/);
  assert.equal(reset.decision.heading, "Accepted with 1 repair");
});

test("an empty link selects the default policy", async () => {
  const { client } = await startClient();
  const session = createDebuggerSession({ client, initialPolicyString: VECTORS.valid.label.string });
  await session.init();
  assert.equal(session.getViewModel().policyPanel.policyString, VECTORS.valid.label.string);
  const vm = await session.applyLinkPolicy("");
  assert.match(vm.policyPanel.policyString, /^tp1:[^:]+:prose@1:any:[0-9a-f]{16}$/);
  assert.equal(vm.policyPanel.canReset, false);
});
