import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { createSpecimen, parseRawHex } from "../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { WasmDemoBridge } from "../debugger/wasm-bridge.mjs";
import { createWasmWorkerHandler } from "../debugger/worker.mjs";
import { WorkbenchApp } from "../debugger/app.mjs";
import { PolicyComposerController } from "../debugger/policy.mjs";
import { EvaluationController } from "../debugger/evaluation.mjs";
import { AUTO_CORE_BUDGET } from "../debugger/budget.mjs";
import {
  CompareController,
  MAX_DIFF_CHARS,
  MAX_DIFF_LINES,
  MAX_SCRUB_POINTS,
  computeBoundedUtf8Diff,
  extractEvaluationOutputBytes,
} from "../debugger/compare.mjs";
import { probeIdempotence } from "../debugger/equivalence.mjs";
import {
  MAX_COUNTERFACTUAL_EVALUATIONS,
  searchBoundedCounterfactuals,
} from "../debugger/counterfactual.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const WASM_PATH = path.join(
  REPO_ROOT,
  "target/wasm32-unknown-unknown/release/integrity_debugger_wasm.wasm",
);
const SPECIMENS_PATH = path.join(
  REPO_ROOT,
  "notes_internal/Integrity_Debugger_Spec_2026-12-15/specimens.json",
);

const specimensDoc = JSON.parse(fs.readFileSync(SPECIMENS_PATH, "utf8"));
const FIXTURES = new Map(specimensDoc.fixtures.map((f) => [f.id, f]));
const WASM_BYTES = fs.readFileSync(WASM_PATH);
const WASM_SHA256 = crypto.createHash("sha256").update(WASM_BYTES).digest("hex");
const TEST_BUILD_ID = "b".repeat(64);
const utf8Encoder = new TextEncoder();

function instantiateFixture(id, override = {}) {
  const f = FIXTURES.get(id);
  assert.ok(f, `Missing fixture ${id}`);
  const parsed = parseRawHex(f.storage.hex);
  assert.equal(parsed.ok, true);
  return createSpecimen({
    id: override.id ?? `spec-${id}`,
    revision: override.revision ?? "1",
    kind: "bytes",
    data: parsed.bytes,
    origin: "preset",
    declaredEncoding: override.declaredEncoding ?? f.storage.declared_encoding ?? "utf-8",
  });
}

function makeUtf8Specimen(id, text, revision = "1") {
  return createSpecimen({
    id,
    revision,
    kind: "bytes",
    declaredEncoding: "utf-8",
    origin: "preset",
    data: utf8Encoder.encode(text),
  });
}

function createRealWasmPortFactory(bridge) {
  const handler = createWasmWorkerHandler({ bridge });
  const factory = () => {
    const port = {
      terminated: false,
      onmessage: null,
      onerror: null,
      postMessage(msg, transfer = []) {
        if (this.terminated) throw new Error("Worker terminated");
        const cloned = structuredClone(msg);
        for (const buf of transfer) {
          if (buf instanceof ArrayBuffer) {
            structuredClone(buf, { transfer: [buf] });
          }
        }
        const { response, buffers } = handler.handleWithBuffers(cloned);
        const reply =
          buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
        queueMicrotask(() => {
          if (!this.terminated && this.onmessage) {
            this.onmessage({ data: reply });
          }
        });
      },
      terminate() {
        this.terminated = true;
      },
    };
    return port;
  };
  return { factory, handler };
}

function createWorkbenchDomStub(html) {
  const ids = [...new Set([...html.matchAll(/id="([^"]+)"/g)].map((m) => m[1]))];

  function createFakeNode(tagName, id = "") {
    const attrs = new Map();
    const listeners = new Map();
    const classSet = new Set();
    let textVal = "";
    const node = {
      tagName: tagName.toUpperCase(),
      id,
      hidden: false,
      disabled: false,
      checked: false,
      value: "",
      open: false,
      style: {},
      dataset: {},
      children: [],
      files: [],
      classList: {
        add(...names) { for (const n of names) classSet.add(n); },
        remove(...names) { for (const n of names) classSet.delete(n); },
        toggle(name, force) {
          const next = force === undefined ? !classSet.has(name) : Boolean(force);
          if (next) classSet.add(name);
          else classSet.delete(name);
          return next;
        },
        contains(name) { return classSet.has(name); },
      },
      set className(v) {
        classSet.clear();
        for (const n of String(v).split(/\s+/).filter(Boolean)) classSet.add(n);
      },
      get className() { return [...classSet].join(" "); },
      set textContent(v) {
        textVal = String(v ?? "");
        node.children = [];
      },
      get textContent() {
        return node.children.length > 0
          ? node.children.map((c) => c.textContent ?? "").join("")
          : textVal;
      },
      setAttribute(k, v) {
        if (k === "id") node.id = String(v);
        attrs.set(k, String(v));
      },
      getAttribute(k) { return attrs.has(k) ? attrs.get(k) : null; },
      appendChild(child) {
        node.children.push(child);
        if (tagName === "select" && child.tagName === "OPTION" && !node.value) {
          node.value = child.value;
        }
        return child;
      },
      replaceChildren(...items) {
        node.children = [];
        for (const item of items) node.appendChild(item);
      },
      addEventListener(type, fn) {
        if (!listeners.has(type)) listeners.set(type, []);
        listeners.get(type).push(fn);
      },
      async dispatch(type, evt = {}) {
        for (const fn of listeners.get(type) ?? []) {
          await fn({ target: node, preventDefault() {}, stopPropagation() {}, ...evt });
        }
      },
      querySelectorAll() { return []; },
      showModal() { node.open = true; },
      close() { node.open = false; },
    };
    return node;
  }

  const byId = new Map();
  for (const id of ids) {
    const tag = id.startsWith("sel-")
      ? "select"
      : id.startsWith("inp-") || id.startsWith("txt-") || id.startsWith("chk-")
        ? "input"
        : "div";
    const node = createFakeNode(tag, id);
    const openTagMatch = html.match(new RegExp(`<[^>]+id="${id}"[^>]*>`));
    if (openTagMatch && /\bhidden\b/.test(openTagMatch[0])) {
      node.hidden = true;
    }
    byId.set(id, node);
  }
  const fakeDoc = {
    getElementById(id) { return byId.get(id) ?? null; },
    createElement(tag) { return createFakeNode(tag); },
    createTextNode(text) { return { nodeType: 3, textContent: String(text), length: String(text).length }; },
    querySelectorAll() { return []; },
  };
  return { byId, fakeDoc };
}

function findNodes(root, predicate, acc = []) {
  if (!root || typeof root !== "object") return acc;
  if (predicate(root)) acc.push(root);
  for (const c of root.children ?? []) findNodes(c, predicate, acc);
  return acc;
}

test("S5 Bounded UTF-8 diff enforces <= 256 lines and <= 4096 chars with explicit truncation flag", () => {
  const manyLinesA = utf8Encoder.encode(Array.from({ length: 300 }, (_, i) => `a-${i}`).join("\n"));
  const manyLinesB = utf8Encoder.encode(Array.from({ length: 300 }, (_, i) => `b-${i}`).join("\n"));
  const diffLinesCapped = computeBoundedUtf8Diff(manyLinesA, manyLinesB);
  assert.equal(diffLinesCapped.equal, false);
  assert.equal(diffLinesCapped.truncated, true);
  assert.ok(diffLinesCapped.lines.length <= MAX_DIFF_LINES);
  assert.ok(diffLinesCapped.text.length <= MAX_DIFF_CHARS);
  assert.equal(diffLinesCapped.firstDiffByteOffset, 0);

  const bigLineA = utf8Encoder.encode("x".repeat(5000));
  const bigLineB = utf8Encoder.encode("y".repeat(5000));
  const diffCharsCapped = computeBoundedUtf8Diff(bigLineA, bigLineB);
  assert.equal(diffCharsCapped.truncated, true);
  assert.ok(diffCharsCapped.text.length <= MAX_DIFF_CHARS);
});

test("S5 Policy A (prose@1) vs Policy B (label@1) on 'a\\nb' and F13 leaves primary state untouched", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.runPrimary({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;
    const provider = capabilities.provider;
    const composer = new PolicyComposerController(capabilities.catalogue);
    composer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    const compiledProse = await composer.compile({ client });
    assert.equal(compiledProse.compiled, true);

    const evalCtrl = new EvaluationController(client);
    const newlineSpec = makeUtf8Specimen("spec-nl", "a\nb");
    evalCtrl.setContext({
      specimen: newlineSpec,
      interpretation: newlineSpec.defaultInterpretation,
      policy: compiledProse.policy,
      provider,
      policyIsStale: false,
    });
    const primaryEval = await evalCtrl.evaluate({
      specimen: newlineSpec,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    assert.equal(primaryEval.viewModel.verdictKind, "pass");
    const primaryRunId = primaryEval.viewModel.bindings.runId;

    const cmpCtrl = new CompareController(client);
    const cmpNewline = await cmpCtrl.comparePolicies({
      specimen: newlineSpec,
      policyA: compiledProse.policy,
      policyB: { kind: "field", fieldId: "label@1" },
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cmpNewline.executed, true);
    assert.equal(cmpNewline.left.verdictKind, "pass");
    assert.equal(cmpNewline.right.verdictKind, "refuse");
    assert.equal(cmpNewline.right.refusal.target.kind, "rule");
    assert.equal(cmpNewline.right.refusal.target.id, "line-breaks@1");
    assert.equal(cmpNewline.deltas.acceptedOutputsEqual, "not-applicable");
    assert.equal(cmpNewline.deltas.policyFields.left, "prose@1");
    assert.equal(cmpNewline.deltas.policyFields.right, "label@1");
    assert.equal(cmpNewline.deltas.policyDigestsMatch, false);
    assert.match(cmpNewline.left.runId, /^cmp-\d+-\d+$/);
    assert.match(cmpNewline.right.runId, /^cmp-\d+-\d+$/);

    // Compare prose@1 vs label@1 on F13 ("e\u0301"): both pass with identical accepted bytes
    const f13 = instantiateFixture("F13");
    const cmpF13 = await cmpCtrl.comparePolicies({
      specimen: f13,
      policyA: compiledProse.policy,
      policyB: { kind: "field", fieldId: "label@1" },
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cmpF13.executed, true);
    assert.equal(cmpF13.left.verdictKind, "pass");
    assert.equal(cmpF13.right.verdictKind, "pass");
    assert.equal(cmpF13.deltas.acceptedOutputsEqual, "equal");
    assert.equal(cmpF13.diff.equal, true);
    assert.equal(cmpF13.deltas.policyDigestsMatch, false);
    assert.notEqual(cmpF13.deltas.mandatoryWorkDelta, null);

    // Primary EvaluationController snapshot must remain completely untouched
    assert.equal(evalCtrl.getCurrentViewModel().bindings.runId, primaryRunId);
    assert.equal(evalCtrl.getCurrentViewModel().bindings.specimen.id, "spec-nl");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S5 Input A vs Input B covers all 4 honest comparison matrix verdicts", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.runPrimary({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;
    const provider = capabilities.provider;
    const composer = new PolicyComposerController(capabilities.catalogue);
    composer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    const compiledProse = await composer.compile({ client });
    const cmpCtrl = new CompareController(client);

    // 1. accepted-identical: "e\u0301" vs "\u00e9" under prose@1
    const cmpIdentical = await cmpCtrl.compareInputs({
      specimenA: makeUtf8Specimen("spec-decomposed", "e\u{0301}"),
      specimenB: makeUtf8Specimen("spec-precomposed", "\u{00e9}"),
      policy: compiledProse.policy,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cmpIdentical.executed, true);
    assert.equal(cmpIdentical.matrixStatus, "accepted-identical");
    assert.equal(cmpIdentical.relations.same_raw_representation.answer, "different");
    assert.equal(cmpIdentical.relations.same_accepted_policy_output.answer, "equal");
    assert.equal(cmpIdentical.relations.named_field_declared_equivalence.answer, "equal");
    assert.equal(cmpIdentical.relations.nfkc_compatibility_equivalence.status, "unsupported");

    // 2. accepted-different: "alpha" vs "beta"
    const cmpDifferent = await cmpCtrl.compareInputs({
      specimenA: makeUtf8Specimen("spec-alpha", "alpha"),
      specimenB: makeUtf8Specimen("spec-beta", "beta"),
      policy: compiledProse.policy,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cmpDifferent.executed, true);
    assert.equal(cmpDifferent.matrixStatus, "accepted-different");
    assert.equal(cmpDifferent.diff.equal, false);
    assert.match(cmpDifferent.diff.text, /- alpha/);
    assert.match(cmpDifferent.diff.text, /\+ beta/);

    // 3. incomparable-refused: "e\u0301" vs "\u0000", AND two identical refusals F21 vs F21 never equate!
    const cmpRefused = await cmpCtrl.compareInputs({
      specimenA: makeUtf8Specimen("spec-ok-e", "e\u{0301}"),
      specimenB: makeUtf8Specimen("spec-nul", "\u{0000}"),
      policy: compiledProse.policy,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cmpRefused.executed, true);
    assert.equal(cmpRefused.matrixStatus, "incomparable-refused");
    assert.equal(cmpRefused.relations.same_accepted_policy_output.answer, "not-applicable");

    const f21A = instantiateFixture("F21", { id: "spec-F21-a" });
    const f21B = instantiateFixture("F21", { id: "spec-F21-b" });
    const cmpBothRefused = await cmpCtrl.compareInputs({
      specimenA: f21A,
      specimenB: f21B,
      policy: compiledProse.policy,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cmpBothRefused.executed, true);
    assert.equal(cmpBothRefused.matrixStatus, "incomparable-refused");
    assert.equal(cmpBothRefused.relations.same_accepted_policy_output.answer, "not-applicable");

    // 4. indeterminate-incomplete: coreBudget.work = "1"
    const cmpIncomplete = await cmpCtrl.compareInputs({
      specimenA: makeUtf8Specimen("spec-inc-a", "e\u{0301}"),
      specimenB: makeUtf8Specimen("spec-inc-b", "\u{00e9}"),
      policy: compiledProse.policy,
      provider,
      coreBudget: { ...AUTO_CORE_BUDGET, work: "1" },
    });
    assert.equal(cmpIncomplete.executed, true);
    assert.equal(cmpIncomplete.matrixStatus, "indeterminate-incomplete");
    assert.equal(cmpIncomplete.exhaustion.left, "work");
    assert.equal(cmpIncomplete.exhaustion.right, "work");
    assert.equal(cmpIncomplete.relations.same_accepted_policy_output.answer, "undetermined");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S5 Budget Scrubber enforces <= 16 points, verifies monotonicity, finds Incomplete(work) -> Pass, and preserves primary run", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.runPrimary({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;
    const provider = capabilities.provider;
    const composer = new PolicyComposerController(capabilities.catalogue);
    composer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    const compiledProse = await composer.compile({ client });

    const evalCtrl = new EvaluationController(client);
    const f13 = instantiateFixture("F13");
    evalCtrl.setContext({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      policy: compiledProse.policy,
      provider,
      policyIsStale: false,
    });
    const primaryEval = await evalCtrl.evaluate({
      specimen: f13,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true },
      trigger: "manual",
    });
    assert.equal(primaryEval.viewModel.verdictKind, "pass");
    const primaryRunId = primaryEval.viewModel.bindings.runId;

    const cmpCtrl = new CompareController(client);
    const scrub = await cmpCtrl.scrubWorkBudget({
      specimen: f13,
      policy: compiledProse.policy,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(scrub.executed, true);
    assert.ok(scrub.pointCount >= 3 && scrub.pointCount <= MAX_SCRUB_POINTS);
    assert.equal(scrub.monotonic, true);
    assert.equal(scrub.monotonicityViolations.length, 0);
    assert.equal(scrub.points[0].work, "0");
    assert.equal(scrub.points[0].verdictKind, "incomplete");
    assert.equal(scrub.points[0].exhaustion, "work");
    assert.equal(scrub.points[scrub.points.length - 1].verdictKind, "pass");
    assert.ok(scrub.transitions.length >= 1);
    const transition = scrub.transitions.find(
      (t) => t.fromVerdict === "incomplete" && t.toVerdict === "pass",
    );
    assert.ok(transition, "Expected incomplete -> pass transition");
    assert.equal(scrub.smallestTestedSufficientWork, transition.toWork);

    // Points must be strictly ascending deduplicated BigInt work values
    for (let i = 1; i < scrub.points.length; i += 1) {
      assert.ok(BigInt(scrub.points[i].work) > BigInt(scrub.points[i - 1].work));
    }

    // Primary run must still be retained in WASM (released secondary runs didn't evict it)
    const accVal = primaryEval.viewModel.acceptedOutput.value;
    const readPrimary = await client.runSecondary({
      op: "read-value",
      run: { run: primaryRunId, worker_epoch: primaryEval.viewModel.bindings.workerEpoch },
      value: accVal.id,
      range: { value: accVal.id, space: accVal.primary_space, start: 0, end: 2 },
      query: "q-primary-still-alive",
      budget: { work: "1000", retained_bytes: "65536", serialized_bytes: "65536", events: 0, page_items: 16 },
    });
    assert.equal(readPrimary.host.kind, "finished");
    assert.equal(readPrimary.response.status, "ok");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S5 Idempotence Probe covers idempotent-verified, not-applicable, non-idempotent-observed (EX-IDEMPOTENCE), and indeterminate-incomplete", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.runPrimary({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;
    const provider = capabilities.provider;
    const composer = new PolicyComposerController(capabilities.catalogue);
    composer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    const compiledProse = await composer.compile({ client });
    const evalCtrl = new EvaluationController(client);

    // 1. idempotent-verified on F13 under prose@1
    const f13 = instantiateFixture("F13");
    evalCtrl.setContext({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      policy: compiledProse.policy,
      provider,
      policyIsStale: false,
    });
    const evalF13 = await evalCtrl.evaluate({
      specimen: f13,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    const probeF13 = await probeIdempotence({
      client,
      evaluation: evalF13,
      policy: compiledProse.policy,
      provider,
    });
    assert.equal(probeF13.status, "idempotent-verified");
    assert.equal(probeF13.bytesEqual, true);
    assert.equal(probeF13.repairCount, 0);
    assert.equal(probeF13.policyScope, "named-field");
    assert.match(probeF13.scopeNote, /prose@1/);

    // 2. indeterminate-incomplete when second run has work: "1"
    const probeIncomplete = await probeIdempotence({
      client,
      evaluation: evalF13,
      policy: compiledProse.policy,
      provider,
      coreBudget: { ...AUTO_CORE_BUDGET, work: "1" },
    });
    assert.equal(probeIncomplete.status, "indeterminate-incomplete");
    assert.equal(probeIncomplete.exhaustion, "work");

    // 3. not-applicable on F21 (Refuse)
    const f21 = instantiateFixture("F21");
    evalCtrl.setContext({
      specimen: f21,
      interpretation: f21.defaultInterpretation,
      policy: compiledProse.policy,
      provider,
      policyIsStale: false,
    });
    const evalF21 = await evalCtrl.evaluate({
      specimen: f21,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, refused_candidate: true },
      trigger: "manual",
    });
    assert.equal(evalF21.viewModel.verdictKind, "refuse");
    const probeF21 = await probeIdempotence({
      client,
      evaluation: evalF21,
      policy: compiledProse.policy,
      provider,
    });
    assert.equal(probeF21.status, "not-applicable");

    // 4. non-idempotent-observed on EX-IDEMPOTENCE ("a \u0301 \n") under custom field: null policy
    composer.setCustomField();
    composer.setRepertoire({ mode: "unrestricted" });
    for (const row of composer.getRuleRows()) {
      composer.setRuleAction(row.id, row.id === "line-end-whitespace@1" ? "repair" : "off");
    }
    const compiledCustom = await composer.compile({ client });
    assert.equal(compiledCustom.compiled, true);
    assert.equal(compiledCustom.policy.field, null);

    const exIdemp = makeUtf8Specimen("spec-EX-IDEMPOTENCE", "a \u{0301} \n");
    evalCtrl.setContext({
      specimen: exIdemp,
      interpretation: exIdemp.defaultInterpretation,
      policy: compiledCustom.policy,
      provider,
      policyIsStale: false,
    });
    const evalEx = await evalCtrl.evaluate({
      specimen: exIdemp,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    assert.equal(evalEx.viewModel.verdictKind, "pass");
    const probeCustom = await probeIdempotence({
      client,
      evaluation: evalEx,
      policy: compiledCustom.policy,
      provider,
    });
    assert.equal(probeCustom.status, "non-idempotent-observed");
    assert.equal(probeCustom.secondVerdict, "refuse");
    assert.equal(probeCustom.policyScope, "custom-policy");
    assert.match(probeCustom.scopeNote, /core-1\.md/);
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S5 Bounded Counterfactual Search finds non-nfc@1 -> repair/off, caps <= 8 evaluations, preserves field: null, and handles opaque canonical_document", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.runPrimary({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;
    const provider = capabilities.provider;
    const composer = new PolicyComposerController(capabilities.catalogue);
    const evalCtrl = new EvaluationController(client);

    // 1. Custom non-nfc@1: reject on "e\u0301" -> finds repair and off, both with field: null
    composer.setRawJsonDraft(
      JSON.stringify({
        schema: "policy-document@1",
        field: null,
        repertoire: { mode: "unrestricted" },
        rules: { "non-nfc@1": { action: "reject" } },
        limits: {},
      }),
    );
    const compNfcReject = await composer.compile({ client });
    assert.equal(compNfcReject.compiled, true);

    const specE = makeUtf8Specimen("spec-e-comb", "e\u{0301}");
    evalCtrl.setContext({
      specimen: specE,
      interpretation: specE.defaultInterpretation,
      policy: compNfcReject.policy,
      provider,
      policyIsStale: false,
    });
    const evalReject = await evalCtrl.evaluate({
      specimen: specE,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, refused_candidate: true, edit_map: true },
      trigger: "manual",
    });
    assert.equal(evalReject.viewModel.verdictKind, "refuse");
    assert.equal(evalReject.viewModel.refusalSummary.target.id, "non-nfc@1");

    const cfSimple = await searchBoundedCounterfactuals({
      client,
      specimen: specE,
      evaluation: evalReject,
      policy: compNfcReject.policy,
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cfSimple.executed, true);
    assert.equal(cfSimple.status, "completed");
    assert.equal(cfSimple.maxEvaluations, MAX_COUNTERFACTUAL_EVALUATIONS);
    assert.equal(cfSimple.evaluatedCount, 2);
    assert.equal(cfSimple.totalCandidates, 2);
    assert.equal(cfSimple.truncated, false);
    assert.equal(cfSimple.variations[0].label, "non-nfc@1: reject -> repair");
    assert.equal(cfSimple.variations[0].verdictKind, "pass");
    assert.equal(cfSimple.variations[0].policyField, null);
    assert.equal(cfSimple.variations[1].label, "non-nfc@1: reject -> off");
    assert.equal(cfSimple.variations[1].verdictKind, "pass");
    assert.equal(cfSimple.variations[1].policyField, null);

    // 2. Hard <= 8 evaluation cap when >8 candidate rules are active (reject-only-prose on F21)
    composer.applyRecipe("reject-only-prose");
    const compManyReject = await composer.compile({ client });
    assert.equal(compManyReject.compiled, true);

    const f21 = instantiateFixture("F21");
    evalCtrl.setContext({
      specimen: f21,
      interpretation: f21.defaultInterpretation,
      policy: compManyReject.policy,
      provider,
      policyIsStale: false,
    });
    const evalMany = await evalCtrl.evaluate({
      specimen: f21,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, refused_candidate: true, edit_map: true },
      trigger: "manual",
    });
    assert.equal(evalMany.viewModel.verdictKind, "refuse");

    const cfCapped = await searchBoundedCounterfactuals({
      client,
      specimen: f21,
      evaluation: evalMany,
      policy: compManyReject.policy,
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cfCapped.executed, true);
    assert.equal(cfCapped.status, "truncated-by-cap");
    assert.equal(cfCapped.maxEvaluations, 8);
    assert.equal(cfCapped.evaluatedCount, 8);
    assert.ok(cfCapped.totalCandidates > 8, `Expected >8 candidates, got ${cfCapped.totalCandidates}`);
    assert.equal(cfCapped.truncated, true);
    assert.equal(cfCapped.variations.length, 8);
    for (const v of cfCapped.variations) {
      assert.equal(v.policyField, null);
    }

    // 3. Opaque canonical_document returns status: "unavailable"
    const cfOpaque = await searchBoundedCounterfactuals({
      client,
      specimen: f21,
      evaluation: evalMany,
      policy: { ...compManyReject.policy, canonical_document: "<opaque-binary-policy>" },
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cfOpaque.executed, false);
    assert.equal(cfOpaque.status, "unavailable");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S5 WorkbenchApp DOM stub + real WASM drives Compare & Probes tab and clears comparative results on specimen switch", async () => {
  const html = fs.readFileSync(path.join(REPO_ROOT, "web/debugger/index.html"), "utf8");
  const { byId, fakeDoc } = createWorkbenchDomStub(html);

  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory: liveWorkerFactory } = createRealWasmPortFactory(bridge);

  const prevDoc = globalThis.document;
  globalThis.__INTEGRITY_DISABLE_AUTOBOOT__ = true;
  globalThis.document = fakeDoc;
  let app = null;

  try {
    app = new WorkbenchApp({
      workerFactory: liveWorkerFactory,
      buildMeta: { build_id: TEST_BUILD_ID, wasm_sha256: WASM_SHA256 },
    });
    await app.init();

    const f13Preset = app.presets.find((p) => p.id === "F13");
    await app.setActiveSpecimen(f13Preset.create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "pass");

    // Switch to Compare & Probes dock tab
    await byId.get("dock-tab-compare").dispatch("click");
    assert.equal(byId.get("dock-panel-compare").hidden, false);

    // Zero auto-flooding on specimen load
    assert.equal(app.latestPolicyCompare, null);
    assert.equal(app.latestInputCompare, null);
    assert.equal(app.latestBudgetScrub, null);
    assert.equal(app.latestIdempotence, null);
    assert.equal(app.latestCounterfactual, null);

    // Click Policy A vs B
    const btnPol = findNodes(byId.get("dock-panel-compare"), (n) => n.id === "cmp-btn-policy")[0];
    assert.ok(btnPol);
    await btnPol.dispatch("click");
    assert.equal(app.latestPolicyCompare?.executed, true);
    assert.match(byId.get("dock-panel-compare").textContent, /acceptedOutputsEqual=equal/);

    // Click Input A vs B (against F13 preset -> accepted-identical)
    const btnInp = findNodes(byId.get("dock-panel-compare"), (n) => n.id === "cmp-btn-inputs")[0];
    assert.ok(btnInp);
    await btnInp.dispatch("click");
    assert.equal(app.latestInputCompare?.executed, true);
    assert.match(byId.get("dock-panel-compare").textContent, /accepted-identical/);

    // Click Scrub Work Budget
    const btnScrub = findNodes(byId.get("dock-panel-compare"), (n) => n.id === "cmp-btn-scrub")[0];
    assert.ok(btnScrub);
    await btnScrub.dispatch("click");
    assert.equal(app.latestBudgetScrub?.executed, true);
    assert.match(byId.get("dock-panel-compare").textContent, /monotonic=true/);

    // Click Idempotence Probe
    const btnIdemp = findNodes(byId.get("dock-panel-compare"), (n) => n.id === "cmp-btn-idemp")[0];
    assert.ok(btnIdemp);
    await btnIdemp.dispatch("click");
    assert.equal(app.latestIdempotence?.status, "idempotent-verified");
    assert.match(byId.get("dock-panel-compare").textContent, /idempotent-verified/);

    // Switch to F21 (Refuse) -> comparative results MUST clear cleanly
    const f21Preset = app.presets.find((p) => p.id === "F21");
    await app.setActiveSpecimen(f21Preset.create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "refuse");
    assert.equal(app.latestPolicyCompare, null);
    assert.equal(app.latestInputCompare, null);
    assert.equal(app.latestBudgetScrub, null);
    assert.equal(app.latestIdempotence, null);
    assert.equal(app.latestCounterfactual, null);
    assert.doesNotMatch(byId.get("dock-panel-compare").textContent, /idempotent-verified/);

    // Click Bounded Counterfactual Search on F21
    const btnCf = findNodes(byId.get("dock-panel-compare"), (n) => n.id === "cmp-btn-counterfactual")[0];
    assert.ok(btnCf);
    assert.equal(btnCf.disabled, false);
    await btnCf.dispatch("click");
    assert.equal(app.latestCounterfactual?.executed, true);
    assert.ok(app.latestCounterfactual.evaluatedCount <= 8);
    assert.match(byId.get("dock-panel-compare").textContent, /field: null/);
  } finally {
    if (app) app.client.dispose();
    bridge.dispose();
    globalThis.document = prevDoc;
    delete globalThis.__INTEGRITY_DISABLE_AUTOBOOT__;
  }
});

test("S5 Regression: >256 KiB paginated outputs catch late divergence, fail closed on truncated read, verify runId binding, and relax repertoire/limit counterfactuals", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.runPrimary({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;
    const provider = capabilities.provider;
    const composer = new PolicyComposerController(capabilities.catalogue);
    composer.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "unrestricted" },
      rules: {},
      limits: {},
    });
    const compProse = await composer.compile({ client });
    assert.equal(compProse.compiled, true);

    // 1. > MAX_PAGE_BYTES (300 KiB) matching in first 64 KiB, diverging at byte 280_000
    const len300k = 300 * 1024;
    const bytesA = new Uint8Array(len300k).fill(0x61); // 'a'
    const bytesB = new Uint8Array(len300k).fill(0x61);
    bytesB[280_000] = 0x62; // 'b' well past 256 KiB and 64 KiB!

    const spec300A = createSpecimen({
      id: "spec-300k-a",
      revision: "1",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: bytesA,
    });
    const spec300B = createSpecimen({
      id: "spec-300k-b",
      revision: "1",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: bytesB,
    });
    const largeBudget = {
      ...AUTO_CORE_BUDGET,
      input_bytes: "1048576",
      output_bytes: "1048576",
      work: "20000000",
      working_storage_bytes: "4194304",
      findings: "0",
      optional_work: "262144",
      optional_storage_bytes: "1048576",
    };

    const cmp = new CompareController(client, capabilities.catalogue);
    const lateDivRes = await cmp.compareInputs({
      specimenA: spec300A,
      specimenB: spec300B,
      policy: compProse.policy,
      provider,
      coreBudget: largeBudget,
    });
    assert.equal(lateDivRes.executed, true);
    assert.equal(lateDivRes.matrixStatus, "accepted-different");
    assert.equal(lateDivRes.left.outputComplete, true);
    assert.equal(lateDivRes.left.outputByteLength, len300k);

    // Idempotence probe over full 300 KiB output reads all chunks cleanly via extractEvaluationOutputBytes
    const evalCtrl = new EvaluationController(client);
    evalCtrl.setContext({
      specimen: spec300A,
      interpretation: spec300A.defaultInterpretation,
      policy: compProse.policy,
      provider,
      policyIsStale: false,
    });
    const eval300A = await evalCtrl.evaluate({
      specimen: spec300A,
      coreBudget: largeBudget,
      trigger: "manual",
      registerFirst: true,
    });
    const idemp300 = await probeIdempotence({
      client,
      evaluation: eval300A,
      outboundBuffers: eval300A.settled.outboundBuffers,
      policy: compProse.policy,
      provider,
      coreBudget: largeBudget,
    });
    assert.equal(idemp300.status, "idempotent-verified");
    assert.equal(idemp300.firstByteLength, len300k);
    assert.equal(idemp300.secondByteLength, len300k);

    // 2. Simulated truncated read fails closed (never "equal" / "accepted-identical" / "idempotent-verified")
    const fakeEvalVm = {
      ...eval300A.viewModel,
      acceptedOutput: {
        ...eval300A.viewModel.acceptedOutput,
        value: {
          ...eval300A.viewModel.acceptedOutput.value,
          available_ranges: [{ start: 0, end: 2_000_000 }],
        },
      },
    };
    const extractedOverCap = await extractEvaluationOutputBytes(client, { outboundBuffers: [] }, fakeEvalVm);
    assert.equal(extractedOverCap.bytes, null);
    assert.equal(extractedOverCap.truncatedRead, true);
    assert.equal(extractedOverCap.complete, false);

    const idempOverCap = await probeIdempotence({
      client,
      evaluation: { settled: { outboundBuffers: [] }, viewModel: fakeEvalVm },
      outboundBuffers: [],
      policy: compProse.policy,
      provider,
      coreBudget: largeBudget,
    });
    assert.equal(idempOverCap.status, "indeterminate-incomplete");

    // 3. Repertoire refusal counterfactual ("日" under latin@1) -> repertoire -> unrestricted => Pass (field: null)
    const composerRep = new PolicyComposerController(capabilities.catalogue);
    composerRep.selectNamedFieldPreset("prose@1", {
      repertoire: { mode: "pack-union", packs: ["latin@1"] },
      rules: {},
      limits: {},
    });
    const compLatinOnly = await composerRep.compile({ client });
    const specHan = createSpecimen({
      id: "spec-han-refuse",
      revision: "1",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: utf8Encoder.encode("\u{65E5}"),
    });
    evalCtrl.setContext({
      specimen: specHan,
      interpretation: specHan.defaultInterpretation,
      policy: compLatinOnly.policy,
      provider,
      policyIsStale: false,
    });
    const evalRepRef = await evalCtrl.evaluate({
      specimen: specHan,
      coreBudget: AUTO_CORE_BUDGET,
      trigger: "manual",
      registerFirst: true,
    });
    assert.equal(evalRepRef.viewModel.verdictKind, "refuse");
    const cfRep = await searchBoundedCounterfactuals({
      client,
      specimen: specHan,
      evaluation: evalRepRef,
      policy: compLatinOnly.policy,
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cfRep.executed, true);
    const repFlip = cfRep.variations.find((v) => v.kind === "repertoire" && v.verdictKind === "pass");
    assert.ok(repFlip, "Expected repertoire -> unrestricted counterfactual to flip refusal to Pass");
    assert.equal(repFlip.policyField, null);

    // 4. Limit refusal counterfactual (max_bytes: 2 on "hello") -> limits.max_bytes -> unbounded => Pass (field: null)
    const composerLim = new PolicyComposerController(capabilities.catalogue);
    composerLim.setRawJsonDraft(
      JSON.stringify({
        schema: "policy-document@1",
        field: null,
        repertoire: { mode: "unrestricted" },
        rules: {},
        limits: { max_bytes: 2 },
      }),
    );
    const compLim = await composerLim.compile({ client });
    const specFive = createSpecimen({
      id: "spec-limit-refuse",
      revision: "1",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: utf8Encoder.encode("hello"),
    });
    evalCtrl.setContext({
      specimen: specFive,
      interpretation: specFive.defaultInterpretation,
      policy: compLim.policy,
      provider,
      policyIsStale: false,
    });
    const evalLimRef = await evalCtrl.evaluate({
      specimen: specFive,
      coreBudget: AUTO_CORE_BUDGET,
      trigger: "manual",
      registerFirst: true,
    });
    assert.equal(evalLimRef.viewModel.verdictKind, "refuse");
    const cfLim = await searchBoundedCounterfactuals({
      client,
      specimen: specFive,
      evaluation: evalLimRef,
      policy: compLim.policy,
      catalogue: capabilities.catalogue,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(cfLim.executed, true);
    const limFlip = cfLim.variations.find((v) => v.kind === "limit" && v.verdictKind === "pass");
    assert.ok(limFlip, "Expected limits.max_bytes -> unbounded counterfactual to flip refusal to Pass");
    assert.equal(limFlip.policyField, null);

    // 5. Same (id, revision) across bytes vs utf16-units avoids specimen-conflict
    const specCrossBytes = createSpecimen({
      id: "spec-cross-kind",
      revision: "1",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: new Uint8Array([0x41, 0x00]),
    });
    const specCrossU16 = createSpecimen({
      id: "spec-cross-kind",
      revision: "1",
      kind: "utf16-units",
      origin: "preset",
      data: new Uint16Array([0x0041]),
    });
    const crossRes = await cmp.compareInputs({
      specimenA: specCrossBytes,
      specimenB: specCrossU16,
      policy: compProse.policy,
      provider,
      coreBudget: AUTO_CORE_BUDGET,
    });
    assert.equal(crossRes.executed, true);
    assert.equal(crossRes.matrixStatus, "incomparable-refused");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});
