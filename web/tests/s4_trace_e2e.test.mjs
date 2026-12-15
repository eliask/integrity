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
import { TraceController, buildTraceViewModel } from "../debugger/trace.mjs";
import { buildNormalizationLensViewModel } from "../debugger/normalization.mjs";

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
      setAttribute(k, v) { attrs.set(k, String(v)); },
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

test("S4 TraceController & buildTraceViewModel verify parity, BigInt work sum, optional-reports=0, and snapshots across F13, EX-CONFLICT, F21, and latin@1 fast path", async () => {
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
    assert.ok(compiledProse.compiled);

    composer.setRepertoire({ mode: "pack-union", packs: ["latin@1"] });
    composer.setCustomField();
    const compiledLatin = await composer.compile({ client });
    assert.ok(compiledLatin.compiled);

    const evalCtrl = new EvaluationController(client);
    const traceCtrl = new TraceController(client);
    const coreBudget = {
      ...AUTO_CORE_BUDGET,
      optional_work: "262144",
      optional_storage_bytes: "1048576",
    };

    const cases = [
      {
        label: "F13 (NFC repair)",
        specimen: instantiateFixture("F13"),
        policy: compiledProse.policy,
        expectedVerdict: "pass",
        expectedSnapshots: ["decoded", "post-nfc"],
      },
      {
        label: "Prelim CR/CRLF + NFC repair (decoded, post-prelim, post-nfc)",
        specimen: createSpecimen({
          id: "spec-prelim-nfc",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("a\r\ne\u0301"),
        }),
        policy: compiledProse.policy,
        expectedVerdict: "pass",
        expectedSnapshots: ["decoded", "post-prelim", "post-nfc"],
      },
      {
        label: "EX-CONFLICT (RepairConflict refusal)",
        specimen: createSpecimen({
          id: "spec-EX-CONFLICT",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("a\u00a0\u0301b"),
        }),
        policy: compiledProse.policy,
        expectedVerdict: "refuse",
        expectedSnapshots: ["decoded"],
      },
      {
        label: "F21 (mixed-script refusal)",
        specimen: instantiateFixture("F21"),
        policy: compiledProse.policy,
        expectedVerdict: "refuse",
        expectedSnapshots: ["decoded"],
      },
      {
        label: "Clean Finnish (latin@1 fast path)",
        specimen: createSpecimen({
          id: "spec-fi-clean",
          kind: "bytes",
          declaredEncoding: "utf-8",
          origin: "preset",
          data: utf8Encoder.encode("yhteinen"),
        }),
        policy: compiledLatin.policy,
        expectedVerdict: "pass",
        expectedSnapshots: ["decoded"],
      },
    ];

    for (const tc of cases) {
      evalCtrl.setContext({
        specimen: tc.specimen,
        interpretation: tc.specimen.defaultInterpretation,
        policy: tc.policy,
        provider,
        policyIsStale: false,
      });
      const evalRes = await evalCtrl.evaluate({
        specimen: tc.specimen,
        coreBudget,
        reportOptions: {
          counts: true,
          findings: 256,
          observations: 256,
          refused_candidate: true,
          edit_map: true,
        },
        trigger: "manual",
      });
      assert.equal(evalRes.executed, true, tc.label);
      assert.equal(evalRes.viewModel.verdictKind, tc.expectedVerdict, tc.label);

      const diagRes = await traceCtrl.runDiagnose({
        specimen: tc.specimen,
        interpretation: tc.specimen.defaultInterpretation,
        policy: tc.policy,
        provider,
        coreBudget,
        primaryRun: {
          run: evalRes.viewModel.bindings.runId,
          worker_epoch: evalRes.viewModel.bindings.workerEpoch,
        },
        primarySnapshot: evalRes.viewModel,
      });
      assert.equal(diagRes.executed, true, tc.label);
      const tvm = diagRes.viewModel;
      assert.equal(tvm.status, "diagnosed");
      assert.equal(tvm.stale, false);
      assert.equal(tvm.binding.status, "verified-corresponding", tc.label);
      assert.equal(tvm.binding.verifiedCorresponding, true, tc.label);
      assert.equal(tvm.binding.primaryCrossCheck.matched, true, tc.label);

      // Exact mandatory work reconciliation via BigInt
      assert.equal(tvm.stages.status, "available", tc.label);
      assert.equal(tvm.stages.items.length, 9, tc.label);
      let sumStages = 0n;
      for (const st of tvm.stages.items) {
        assert.equal(st.exclusiveMandatoryWork.status, "available");
        sumStages += BigInt(st.exclusiveMandatoryWork.value);
      }
      const unattr = BigInt(tvm.workBreakdown.unattributedMandatoryWork);
      const total = BigInt(tvm.workBreakdown.mandatoryWorkUsed);
      assert.equal(sumStages + unattr, total, tc.label);
      assert.equal(tvm.workBreakdown.reconciled, true, tc.label);

      // optional-reports must explicitly disclose exclusive_mandatory_work === "0"
      assert.equal(tvm.workBreakdown.optionalReportsExclusiveWork, "0", tc.label);
      assert.equal(tvm.workBreakdown.optionalReportsZeroDisclosed, true, tc.label);

      // Intermediate snapshots decoded cleanly
      for (const snapKind of tc.expectedSnapshots) {
        const snap = tvm.snapshots.find((s) => s.kind === snapKind);
        assert.ok(snap, `${tc.label}: missing snapshot ${snapKind}`);
        assert.equal(snap.available, true, `${tc.label}: snapshot ${snapKind} unavailable`);
        assert.equal(typeof snap.previewText, "string");
      }

      // Primary EvaluationController snapshot must remain completely intact
      const currentPrimary = evalCtrl.getCurrentViewModel();
      assert.equal(currentPrimary.bindings.runId, evalRes.viewModel.bindings.runId);
      assert.equal(currentPrimary.verdictKind, tc.expectedVerdict);
    }
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S4 Noninterference on trace exhaustion: tight events=1 truncates trace while primary EvaluationController outcome stays identical", async () => {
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
    const comp = await composer.compile({ client });

    const f13 = instantiateFixture("F13");
    const evalCtrl = new EvaluationController(client);
    const traceCtrl = new TraceController(client);
    const coreBudget = {
      ...AUTO_CORE_BUDGET,
      optional_work: "262144",
      optional_storage_bytes: "1048576",
    };

    evalCtrl.setContext({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      policy: comp.policy,
      provider,
      policyIsStale: false,
    });
    const evalRes = await evalCtrl.evaluate({
      specimen: f13,
      coreBudget,
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    const primaryRunBefore = evalRes.viewModel.bindings.runId;
    const primaryMandatoryBefore = evalRes.viewModel.usage.value.mandatory_work;
    const primaryLedgerBefore = evalRes.viewModel.frame.ledgers[0].items.length;

    const exhaustedDiag = await traceCtrl.runDiagnose({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      policy: comp.policy,
      provider,
      coreBudget,
      primaryRun: {
        run: primaryRunBefore,
        worker_epoch: evalRes.viewModel.bindings.workerEpoch,
      },
      debugBudget: {
        work: "262144",
        retained_bytes: "1048576",
        serialized_bytes: "262144",
        events: 1,
        page_items: 64,
      },
      primarySnapshot: evalRes.viewModel,
    });

    assert.equal(exhaustedDiag.executed, true);
    assert.equal(exhaustedDiag.viewModel.trace.truncated, true);
    assert.equal(exhaustedDiag.viewModel.stages.status, "partial");
    assert.equal(exhaustedDiag.viewModel.stages.items.length, 1);
    assert.equal(exhaustedDiag.viewModel.binding.status, "verified-corresponding");
    assert.equal(exhaustedDiag.viewModel.workBreakdown.reconciled, true);

    // Primary EvaluationController & retained worker run are untouched
    const primaryAfter = evalCtrl.getCurrentViewModel();
    assert.equal(primaryAfter.bindings.runId, primaryRunBefore);
    assert.equal(primaryAfter.verdictKind, "pass");
    assert.equal(primaryAfter.usage.value.mandatory_work, primaryMandatoryBefore);
    assert.equal(primaryAfter.frame.ledgers[0].items.length, primaryLedgerBefore);
    assert.equal(client.lastPrimaryOutcome.response.operation.frame.evaluations[0].key.run, primaryRunBefore);

    // Primary accepted value in worker is still readable after trace exhaustion
    const accVal = primaryAfter.acceptedOutput.value;
    const readBack = await client.runSecondary({
      op: "read-value",
      run: { run: primaryRunBefore, worker_epoch: primaryAfter.bindings.workerEpoch },
      value: accVal.id,
      range: { value: accVal.id, space: accVal.primary_space, start: 0, end: 2 },
      query: "q-primary-intact",
      budget: { work: "1000", retained_bytes: "65536", serialized_bytes: "65536", events: 0, page_items: 16 },
    });
    assert.equal(readBack.host.kind, "finished");
    assert.equal(readBack.response.status, "ok");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S4 buildNormalizationLensViewModel exposes explanatory-canonical-construction, 4 scalar tracks, nfkc=unavailable, and BlockedComposition / Hangul / CCC ordering", async () => {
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
    const comp = await composer.compile({ client });

    const evalCtrl = new EvaluationController(client);
    const traceCtrl = new TraceController(client);
    const coreBudget = {
      ...AUTO_CORE_BUDGET,
      optional_work: "262144",
      optional_storage_bytes: "1048576",
    };

    const normCases = [
      {
        id: "spec-blocked-comp",
        text: "e\u{030A}\u{0301}",
        expectKinds: ["blocked-composition"],
      },
      {
        id: "spec-ccc-reorder",
        text: "a\u{0301}\u{0323}",
        expectKinds: ["canonical-ordering", "composition"],
      },
      {
        id: "spec-hangul-jamo",
        text: "\u{1100}\u{1161}",
        expectKinds: ["composition"],
      },
      {
        id: "spec-precomposed",
        text: "\u{00e9}",
        expectKinds: ["decomposition", "composition"],
      },
    ];

    for (const nc of normCases) {
      const specimen = createSpecimen({
        id: nc.id,
        kind: "bytes",
        declaredEncoding: "utf-8",
        origin: "preset",
        data: utf8Encoder.encode(nc.text),
      });
      evalCtrl.setContext({
        specimen,
        interpretation: specimen.defaultInterpretation,
        policy: comp.policy,
        provider,
        policyIsStale: false,
      });
      const evalRes = await evalCtrl.evaluate({
        specimen,
        coreBudget,
        reportOptions: { counts: true },
        trigger: "manual",
      });
      const diagRes = await traceCtrl.runDiagnose({
        specimen,
        interpretation: specimen.defaultInterpretation,
        policy: comp.policy,
        provider,
        coreBudget,
        primaryRun: {
          run: evalRes.viewModel.bindings.runId,
          worker_epoch: evalRes.viewModel.bindings.workerEpoch,
        },
        primarySnapshot: evalRes.viewModel,
      });

      const normVm = buildNormalizationLensViewModel(diagRes.frame, {
        outboundBuffers: diagRes.settled.outboundBuffers,
        specimen,
        interpretation: specimen.defaultInterpretation,
      });
      assert.equal(normVm.status, "available", nc.id);
      assert.equal(normVm.kind, "explanatory-canonical-construction", nc.id);
      assert.equal(normVm.method, "canonical-construction", nc.id);
      assert.equal(normVm.nfkc.status, "unavailable", nc.id);
      assert.equal(normVm.tracks.length, 4, nc.id);
      assert.deepEqual(
        normVm.tracks.map((t) => t.id),
        ["original", "decomposed", "nfd", "nfc"],
      );
      for (const track of normVm.tracks) {
        assert.ok(track.scalars.length >= 1, `${nc.id} track ${track.id}`);
        for (const sc of track.scalars) {
          assert.match(sc.hex, /^U\+[0-9A-F]{4,}$/);
          assert.equal(typeof sc.ccc, "number");
        }
      }
      for (const expectedKind of nc.expectKinds) {
        const matchedStep = normVm.steps.find((s) => s.kind === expectedKind);
        assert.ok(matchedStep, `${nc.id}: expected step kind ${expectedKind}`);
        assert.equal(matchedStep.method, "canonical-construction");
        assert.ok(matchedStep.sourceSpan, `${nc.id}: missing sourceSpan`);
        assert.ok(matchedStep.sourceSpan.start >= 0 && matchedStep.sourceSpan.end <= specimen.length);
      }
    }
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("S4 WorkbenchApp DOM stub + real WASM populates dock-panel-trace and dock-panel-norm on F13, supports step click selection, and clears stale trace on specimen switch", async () => {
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
    assert.ok(f13Preset);
    await app.setActiveSpecimen(f13Preset.create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "pass");
    assert.equal(byId.get("global-alert-bar").hidden, true);

    // Switch to Trace & Work tab and run authoritative trace
    await byId.get("dock-tab-trace").dispatch("click");
    assert.equal(byId.get("dock-panel-trace").hidden, false);

    const diagRes = await app.runAuthoritativeTrace({ eventsCap: 256 });
    assert.equal(diagRes.executed, true);
    assert.equal(byId.get("global-alert-bar").hidden, true);

    const traceText = byId.get("dock-panel-trace").textContent;
    assert.match(traceText, /verified-corresponding/);
    assert.match(traceText, /Work invariant VERIFIED/);
    assert.match(traceText, /optional-reports exclusive_mandatory_work: 0/);

    // Switch to NFD / NFC Lens tab and inspect populated tracks & clickable steps
    await byId.get("dock-tab-norm").dispatch("click");
    assert.equal(byId.get("dock-panel-norm").hidden, false);

    const normText = byId.get("dock-panel-norm").textContent;
    assert.match(normText, /explanatory-canonical-construction/);
    assert.match(normText, /canonical-construction/);
    assert.match(normText, /nfkc: unavailable/);
    assert.match(normText, /Original/);
    assert.match(normText, /Step 1: Canonical Decomposition/);
    assert.match(normText, /Step 2: Canonical Ordering \(NFD\)/);
    assert.match(normText, /Step 3: Canonical Composition \(NFC\)/);
    assert.match(normText, /Composition/);

    // Trigger click on the step selection button inside dock-panel-norm
    function findButtons(node, acc = []) {
      if (!node || typeof node !== "object") return acc;
      if (node.tagName === "BUTTON") acc.push(node);
      for (const c of node.children ?? []) findButtons(c, acc);
      return acc;
    }
    const normButtons = findButtons(byId.get("dock-panel-norm"));
    const selectStepBtn = normButtons.find((b) => b.textContent.startsWith("Select ["));
    assert.ok(selectStepBtn, "Expected clickable Select [start, end) button in dock-panel-norm");
    await selectStepBtn.dispatch("click");
    const activeSel = app.selectionController.activeSelection;
    assert.ok(activeSel, "Expected clicking norm step to pin source selection");
    assert.deepEqual(
      { start: activeSel.ranges[0].start, end: activeSel.ranges[0].end },
      { start: 0, end: 3 },
    );

    // Switching specimens must clear previous trace honestly (no stale trace masquerading!)
    const f21Preset = app.presets.find((p) => p.id === "F21");
    await app.setActiveSpecimen(f21Preset.create(), { autoTrigger: true });
    assert.equal(app.latestTraceVm, null);
    assert.equal(app.latestNormVm, null);
    assert.doesNotMatch(byId.get("dock-panel-trace").textContent, /verified-corresponding/);
    assert.match(byId.get("dock-panel-norm").textContent, /Run Authoritative Trace/);
  } finally {
    if (app) app.client.dispose();
    bridge.dispose();
    globalThis.document = prevDoc;
    delete globalThis.__INTEGRITY_DISABLE_AUTOBOOT__;
  }
});

test("S4 Regression: post-prelim spans return null, BOM strip offsets align, clear() supersedes in-flight diagnose, and dense marks escape", async () => {
  const { formatLogicalEscapedText } = await import("../debugger/normalization.mjs");
  const escapedZalgo = formatLogicalEscapedText("e" + "\u{0301}".repeat(12));
  assert.match(escapedZalgo.text, /\\u\{0301\}/);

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
    const comp = await composer.compile({ client });
    const coreBudget = {
      ...AUTO_CORE_BUDGET,
      optional_work: "262144",
      optional_storage_bytes: "1048576",
    };

    const evalCtrl = new EvaluationController(client);
    const traceCtrl = new TraceController(client);

    // 1. post-prelim: "a\r\ne\u0301" shifts e\u0301 offsets -> steps MUST have sourceSpan === null
    const postPrelimSpec = createSpecimen({
      id: "spec-postprelim",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: utf8Encoder.encode("a\r\ne\u{0301}"),
    });
    evalCtrl.setContext({
      specimen: postPrelimSpec,
      interpretation: postPrelimSpec.defaultInterpretation,
      policy: comp.policy,
      provider,
      policyIsStale: false,
    });
    const ppEval = await evalCtrl.evaluate({
      specimen: postPrelimSpec,
      interpretation: postPrelimSpec.defaultInterpretation,
      policy: comp.policy,
      provider,
      coreBudget,
      registerFirst: true,
    });
    const ppDiag = await traceCtrl.runDiagnose({
      specimen: postPrelimSpec,
      interpretation: postPrelimSpec.defaultInterpretation,
      policy: comp.policy,
      provider,
      coreBudget,
      primaryRun: {
        run: ppEval.viewModel.bindings.runId,
        worker_epoch: ppEval.viewModel.bindings.workerEpoch,
      },
      primarySnapshot: ppEval.viewModel,
    });
    assert.equal(ppDiag.executed, true);
    assert.equal(ppDiag.normalizationViewModel.sourceStage, "post-prelim");
    assert.ok(ppDiag.normalizationViewModel.steps.length >= 1);
    for (const s of ppDiag.normalizationViewModel.steps) {
      assert.equal(s.sourceSpan, null);
    }

    // 2. UTF-8 stripped BOM policy: EF BB BF + "Cafe\u0301" -> "e\u0301" is [6, 9) in original bytes
    composer.setRawJsonDraft(
      JSON.stringify({
        schema: "policy-document@1",
        field: null,
        derived_from: "prose@1",
        ingress: { mode: "strict", bom: "strip-encoded-signature" },
        repertoire: { mode: "unrestricted" },
        rules: { "cr@1": { action: "repair" }, "non-nfc@1": { action: "repair" } },
        limits: {},
      }),
    );
    const bomComp = await composer.compile({ client });
    assert.equal(bomComp.compiled, true);

    const bomSpec = createSpecimen({
      id: "spec-utf8-bom",
      kind: "bytes",
      declaredEncoding: "utf-8",
      origin: "preset",
      data: new Uint8Array([0xef, 0xbb, 0xbf, ...utf8Encoder.encode("Cafe\u{0301}")]),
    });
    evalCtrl.setContext({
      specimen: bomSpec,
      interpretation: bomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      policyIsStale: false,
    });
    const bomEval = await evalCtrl.evaluate({
      specimen: bomSpec,
      interpretation: bomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      coreBudget,
      registerFirst: true,
    });
    const bomDiag = await traceCtrl.runDiagnose({
      specimen: bomSpec,
      interpretation: bomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      coreBudget,
      primaryRun: {
        run: bomEval.viewModel.bindings.runId,
        worker_epoch: bomEval.viewModel.bindings.workerEpoch,
      },
      primarySnapshot: bomEval.viewModel,
    });
    assert.equal(bomDiag.executed, true);
    const compStep = bomDiag.normalizationViewModel.steps.find((s) => s.kind === "composition");
    assert.ok(compStep?.sourceSpan);
    assert.deepEqual(
      { start: compStep.sourceSpan.start, end: compStep.sourceSpan.end, exact: compStep.sourceSpan.exact },
      { start: 6, end: 9, exact: true },
    );

    // 2b. UTF-16LE stripped BOM: FF FE + 'e\u0301' (4 bytes) -> composition span is [2, 6) bytes
    const u16LeBomSpec = createSpecimen({
      id: "spec-utf16le-bom",
      kind: "bytes",
      declaredEncoding: "utf-16le",
      origin: "preset",
      data: new Uint8Array([0xff, 0xfe, 0x65, 0x00, 0x01, 0x03]),
    });
    evalCtrl.setContext({
      specimen: u16LeBomSpec,
      interpretation: u16LeBomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      policyIsStale: false,
    });
    const u16LeBomEval = await evalCtrl.evaluate({
      specimen: u16LeBomSpec,
      interpretation: u16LeBomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      coreBudget,
      registerFirst: true,
    });
    const u16LeBomDiag = await traceCtrl.runDiagnose({
      specimen: u16LeBomSpec,
      interpretation: u16LeBomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      coreBudget,
      primaryRun: {
        run: u16LeBomEval.viewModel.bindings.runId,
        worker_epoch: u16LeBomEval.viewModel.bindings.workerEpoch,
      },
      primarySnapshot: u16LeBomEval.viewModel,
    });
    assert.equal(u16LeBomDiag.executed, true);
    const u16CompStep = u16LeBomDiag.normalizationViewModel.steps.find((s) => s.kind === "composition");
    assert.ok(u16CompStep?.sourceSpan);
    assert.deepEqual(
      { start: u16CompStep.sourceSpan.start, end: u16CompStep.sourceSpan.end, exact: u16CompStep.sourceSpan.exact },
      { start: 2, end: 6, exact: true },
    );

    // 3. clear() mid-flight supersedes runDiagnose without mutating cleared state
    const inflightPromise = traceCtrl.runDiagnose({
      specimen: bomSpec,
      interpretation: bomSpec.defaultInterpretation,
      policy: bomComp.policy,
      provider,
      coreBudget,
      primaryRun: {
        run: bomEval.viewModel.bindings.runId,
        worker_epoch: bomEval.viewModel.bindings.workerEpoch,
      },
      primarySnapshot: bomEval.viewModel,
    });
    traceCtrl.clear();
    const supersededRes = await inflightPromise;
    assert.equal(supersededRes.executed, false);
    assert.equal(supersededRes.superseded, true);
    assert.equal(traceCtrl.getLatestTraceViewModel().status, "idle");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});
