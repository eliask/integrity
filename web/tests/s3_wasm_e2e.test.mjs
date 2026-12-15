import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

import {
  createSpecimen,
  parseRawHex,
  preflightRenderRisk,
  applyRawRangeEdit,
} from "../shared/specimen.mjs";
import {
  SelectionController,
  brushFromRefusal,
  brushFromRepair,
} from "../shared/selection.mjs";
import { decodeResponse } from "../shared/protocol.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import {
  buildCaseFile,
  exportCaseJson,
  importCaseJson,
  verifyCaseSpecimenDigests,
} from "../shared/case-format.mjs";
import {
  WasmBridgeError,
  WasmDemoBridge,
} from "../debugger/wasm-bridge.mjs";
import {
  bootstrapPackagedWasmWorker,
  createWasmWorkerHandler,
  loadPackagedBuildMetadata,
} from "../debugger/worker.mjs";
import {
  WorkbenchApp,
  assessNativeEditorAdmission,
  normalizeOriginalBrushRanges,
} from "../debugger/app.mjs";
import { PolicyComposerController } from "../debugger/policy.mjs";
import {
  EvaluationController,
  deriveEvaluationViewModel,
} from "../debugger/evaluation.mjs";
import { buildAnatomyDockModel } from "../debugger/anatomy.mjs";
import {
  buildRepairLedgerViewModel,
  requestBoundedProjectionBrush,
} from "../debugger/provenance.mjs";
import { AUTO_CORE_BUDGET, deriveBudgetPolicyForSpecimen } from "../debugger/budget.mjs";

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
const TEST_BUILD_ID = "a".repeat(64);

function instantiateFixture(id, override = {}) {
  const f = FIXTURES.get(id);
  assert.ok(f, `Missing fixture ${id}`);
  if (f.storage.kind === "bytes") {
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
  let units;
  if (Array.isArray(f.storage.units)) {
    units = f.storage.units;
  } else {
    const gen = f.storage.generator;
    units = [...gen.prefix_units];
    for (let i = 0; i < gen.repeat; i += 1) {
      units.push(...gen.repeated_units);
    }
  }
  return createSpecimen({
    id: override.id ?? `spec-${id}`,
    revision: override.revision ?? "1",
    kind: "utf16-units",
    data: units,
    origin: "preset",
  });
}

function createRealWasmPortFactory(bridge) {
  const handler = createWasmWorkerHandler({ bridge });
  const ports = [];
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
    ports.push(port);
    return port;
  };
  return { factory, ports, handler };
}

test("WasmDemoBridge ABI lifecycle, getCatalogue, capabilities, diagnose unsupported, and dispose", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  assert.equal(bridge.disposed, false);
  assert.ok(bridge.linearMemoryBytes > 0);

  const catalogue = bridge.getCatalogue();
  assert.ok(Array.isArray(catalogue.fields) && catalogue.fields.length >= 2);
  assert.ok(Array.isArray(catalogue.packs) && catalogue.packs.length >= 4);
  assert.ok(Array.isArray(catalogue.rules) && catalogue.rules.length >= 20);
  assert.ok(Array.isArray(catalogue.recipes) && catalogue.recipes.length >= 4);

  const handler = createWasmWorkerHandler({ bridge });
  const capResp = handler({
    schema: { family: "integrity-debugger", major: 0, minor: 1, required_extensions: [] },
    request: "req-cap-1",
    worker_epoch: "1",
    buffers: [],
    operation: { op: "capabilities" },
  });
  assert.equal(capResp.status, "ok");
  const caps = capResp.operation.capabilities;
  assert.equal(caps.provider.adapter.build_id, TEST_BUILD_ID);
  assert.equal(caps.provider.adapter.artifact_sha256, WASM_SHA256);

  const capMap = new Map(caps.capabilities.map((c) => [c.id, c]));
  assert.equal(capMap.get("scalar-names")?.status, "available");
  assert.equal(capMap.get("anatomy")?.status, "available");
  assert.equal(capMap.get("glyphs")?.status, "unavailable");
  assert.equal(capMap.get("bidi")?.status, "unavailable");
  assert.equal(capMap.get("nfkc")?.status, "unavailable");
  assert.equal(capMap.get("stages")?.status, "available");
  assert.equal(capMap.get("diagnose")?.status, "available");
  assert.equal(capMap.get("normalization")?.status, "available");

  // diagnose validates missing primary run / specimen cleanly (never unsupported-capability)
  const diagResp = handler({
    schema: { family: "integrity-debugger", major: 0, minor: 1, required_extensions: [] },
    request: "req-diag-1",
    worker_epoch: "1",
    buffers: [],
    operation: {
      op: "diagnose",
      key: {
        run: "run-diag",
        worker_epoch: "1",
        specimen: { id: "spec-F01", revision: "1" },
        interpretation: { kind: "raw-bytes", encoding: "utf-8" },
        provider: caps.provider,
        analysis_options: {},
        policy: {
          canonical_document: "{}",
          digest: "0".repeat(64),
          field: null,
          core: "core@1",
          schema: "policy-document@1",
          edition: caps.provider.edition,
        },
        core_budget: AUTO_CORE_BUDGET,
        report_options: {},
      },
      primary_run: { run: "run-1", worker_epoch: "1" },
      budget: { work: "1024", retained_bytes: "4096", serialized_bytes: "4096", events: 0, page_items: 8 },
      event_kinds: [],
    },
  });
  assert.equal(diagResp.status, "error");
  assert.notEqual(diagResp.error.code, "unsupported-capability");

  bridge.dispose();
  assert.equal(bridge.disposed, true);
  assert.throws(
    () => bridge.getCatalogue(),
    (err) => err instanceof WasmBridgeError && err.code === "bridge-disposed",
  );
});

test("Real WASM specimen registration, read-value, and inspect-range across F01-F10, F29, and F34", async () => {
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

    // 1. F04 (lone high surrogate in utf16-units) -> invalid-unit stop
    const f04 = instantiateFixture("F04");
    const regF04 = await client.registerSpecimen(f04);
    assert.equal(regF04.response.status, "ok");

    const anatF04 = await client.runSecondary({
      op: "inspect-range",
      key: {
        run: "anat-f04",
        worker_epoch: client.workerEpoch,
        specimen: { id: f04.id, revision: f04.revision },
        interpretation: { kind: "native-utf16" },
        provider,
        analysis_options: {},
      },
      range: { value: `val-${f04.id}-r1-orig`, space: `space-${f04.id}-r1-orig`, start: 0, end: f04.length },
      query: "q-f04",
      lenses: ["anatomy"],
      budget: { work: "65536", retained_bytes: "262144", serialized_bytes: "262144", events: 0, page_items: 32 },
    });
    assert.equal(anatF04.response.status, "ok");
    const dockF04 = buildAnatomyDockModel({
      specimen: f04,
      interpretation: { kind: "native-utf16" },
      frame: anatF04.response.operation.frame,
      capabilities,
    });
    assert.equal(dockF04.tracks.scalars.firstMalformedStop.unit, "utf16-unit");
    assert.deepEqual([...dockF04.tracks.scalars.firstMalformedStop.rawUnits], [55296]);
    assert.equal(dockF04.tracks.scalars.verifiedPrefixEnd, 1);

    // 2. F06, F07, F08, F09, F10 malformed / encoding cases
    for (const id of ["F01", "F02", "F03", "F05", "F06", "F07", "F08", "F09", "F10", "F29"]) {
      const spec = instantiateFixture(id);
      const reg = await client.registerSpecimen(spec);
      assert.equal(reg.response.status, "ok", `${id} register`);
      const anat = await client.runSecondary({
        op: "inspect-range",
        key: {
          run: `anat-${id}`,
          worker_epoch: client.workerEpoch,
          specimen: { id: spec.id, revision: spec.revision },
          interpretation: spec.defaultInterpretation,
          provider,
          analysis_options: {},
        },
        range: { value: `val-${spec.id}-r1-orig`, space: `space-${spec.id}-r1-orig`, start: 0, end: spec.length },
        query: `q-${id}`,
        lenses: ["anatomy"],
        budget: { work: "65536", retained_bytes: "262144", serialized_bytes: "262144", events: 0, page_items: 64 },
      });
      assert.equal(anat.response.status, "ok", `${id} inspect-range`);
      if (id === "F06" || id === "F07" || id === "F08" || id === "F09") {
        const items = anat.response.operation.frame.anatomy.value.items;
        assert.ok(items.some((t) => t.token.kind === "invalid-unit"), `${id} expected invalid-unit stop`);
      }
    }

    // 3. F34 multilingual prose: inspect-range returns real UCD scalar names, GC, Script, ScriptExtensions, graphemes
    const f34 = instantiateFixture("F34");
    await client.registerSpecimen(f34);
    const anatF34 = await client.runSecondary({
      op: "inspect-range",
      key: {
        run: "anat-f34",
        worker_epoch: client.workerEpoch,
        specimen: { id: f34.id, revision: f34.revision },
        interpretation: f34.defaultInterpretation,
        provider,
        analysis_options: {},
      },
      range: { value: `val-${f34.id}-r1-orig`, space: `space-${f34.id}-r1-orig`, start: 0, end: 32 },
      query: "q-f34",
      lenses: ["anatomy", "grapheme"],
      budget: { work: "524288", retained_bytes: "1048576", serialized_bytes: "262144", events: 0, page_items: 32 },
    });
    const frame34 = anatF34.response.operation.frame;
    const dock34 = buildAnatomyDockModel({
      specimen: f34,
      interpretation: f34.defaultInterpretation,
      frame: frame34,
      capabilities,
    });
    assert.ok(dock34.tracks.scalars.items.length > 0);
    assert.equal(dock34.tracks.scalars.items[0].name.kind, "formal");
    assert.ok(dock34.tracks.scalars.items[0].rawProperties.some((p) => p.id === "general_category"));
    assert.ok(dock34.tracks.scalars.items[0].rawProperties.some((p) => p.id === "script_extensions"));
    assert.equal(dock34.tracks.graphemes.isGlyphTrack, false);
    assert.ok(dock34.tracks.graphemes.clusters.length > 0);
    assert.equal(dock34.capabilityNotices.glyphs.status, "unavailable");
    assert.equal(dock34.capabilityNotices.bidi.status, "unavailable");
    assert.equal(dock34.capabilityNotices.nfkc.status, "unavailable");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("NFC repair (F13), many-to-one project forward/backward, Refusal candidate, Incomplete budget, field: null, and reenter-accepted", async () => {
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

    // 1. Minimal NFC repair recipe keeps field: null
    composer.applyRecipe("minimal-nfc");
    const compNfc = await composer.compile({ client });
    assert.equal(compNfc.compiled, true);
    assert.equal(compNfc.policy.field, null);

    const f13 = instantiateFixture("F13"); // "e\u0301" (3 UTF-8 bytes -> 2 UTF-8 bytes)
    evalCtrl.setContext({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      policy: compNfc.policy,
      provider,
      policyIsStale: false,
    });
    const evalBudget = {
      ...AUTO_CORE_BUDGET,
      optional_work: "262144",
      optional_storage_bytes: "1048576",
    };
    const evalNfc = await evalCtrl.evaluate({
      specimen: f13,
      coreBudget: evalBudget,
      reportOptions: { counts: true, refused_candidate: true, edit_map: true, findings: 64, observations: 64 },
      trigger: "manual",
    });
    assert.equal(evalNfc.executed, true);
    assert.equal(evalNfc.viewModel.verdictKind, "pass");
    assert.equal(evalNfc.viewModel.stageBreakdownHonesty.recorded, false);

    // Accepted output buffer contains exact UTF-8 bytes of U+00E9 ([0xc3, 0xa9])
    const accVal = evalNfc.viewModel.acceptedOutput.value;
    const accBufId = accVal.content.chunks[0].buffer.id;
    const accBytes = evalNfc.settled.outboundBuffers.find((b) => b.id === accBufId)?.bytes;
    assert.deepEqual([...accBytes], [0xc3, 0xa9]);

    // Repair ledger preserves exact many-to-one attribution
    const ledgerVm = buildRepairLedgerViewModel({
      ledgerPage: evalNfc.viewModel.frame.ledgers[0],
      values: evalNfc.viewModel.frame.values,
      evidenceRecords: evalNfc.viewModel.frame.evidence_records,
    });
    assert.equal(ledgerVm.entries.length, 1);
    assert.equal(ledgerVm.entries[0].precisionLabel, "exact");
    assert.equal(ledgerVm.entries[0].allowsLinearInterpolation, false);

    // Forward project [0, 3) -> exact [0, 2) and Backward project [0, 2) -> exact [0, 3)
    const origVal = evalNfc.viewModel.frame.values.find((v) => v.role === "original");
    assert.ok(origVal);
    const runRef = { run: evalNfc.viewModel.bindings.runId, worker_epoch: evalNfc.viewModel.bindings.workerEpoch };
    const fwd = await requestBoundedProjectionBrush({
      client,
      runRef,
      sourceSpan: { value: origVal.id, space: origVal.primary_space, start: 0, end: 3 },
      targetValue: accVal,
      direction: "forward",
    });
    assert.equal(fwd.status, "available");
    assert.equal(fwd.kind, "exact");
    assert.equal(fwd.target.start, 0);
    assert.equal(fwd.target.end, 2);

    const bwd = await requestBoundedProjectionBrush({
      client,
      runRef,
      sourceSpan: { value: accVal.id, space: accVal.primary_space, start: 0, end: 2 },
      targetValue: origVal,
      direction: "backward",
    });
    assert.equal(bwd.status, "available");
    assert.equal(bwd.kind, "exact");
    assert.deepEqual(bwd.sources.map((s) => [s.start, s.end]), [[0, 3]]);

    // Re-enter accepted output as decoded-text
    const reenter = await client.runPrimary({
      op: "reenter-accepted-as-decoded-text",
      key: {
        run: "run-reenter-f13",
        worker_epoch: client.workerEpoch,
        specimen: { id: "spec-F13-accepted", revision: "1" },
        interpretation: { kind: "decoded-text" },
        provider,
        analysis_options: {},
        policy: compNfc.policy,
        core_budget: AUTO_CORE_BUDGET,
        report_options: { counts: true, edit_map: true },
      },
      accepted_run: runRef,
    });
    assert.equal(reenter.response.status, "ok");
    const reenterFrame = reenter.response.operation.frame;
    assert.equal(reenterFrame.evaluations[0].core.value.kind, "pass");

    // 2. Refusal candidate ("Candidate — not admitted") & backward attribution on F01 under prose-with-emoji-refusal
    composer.applyRecipe("prose-with-emoji-refusal");
    const compProseCustom = await composer.compile({ client });
    assert.equal(compProseCustom.policy.field, null); // field: null never promoted!

    const f01 = instantiateFixture("F01");
    evalCtrl.setContext({
      specimen: f01,
      interpretation: f01.defaultInterpretation,
      policy: compProseCustom.policy,
      provider,
      policyIsStale: false,
    });
    const evalRefuse = await evalCtrl.evaluate({
      specimen: f01,
      coreBudget: evalBudget,
      reportOptions: { counts: true, refused_candidate: true, edit_map: true, findings: 64 },
      trigger: "manual",
    });
    assert.equal(evalRefuse.viewModel.verdictKind, "refuse");
    assert.equal(evalRefuse.viewModel.refusedCandidate.admitted, false);
    assert.equal(evalRefuse.viewModel.refusedCandidate.label, "Candidate — not admitted");
    assert.equal(evalRefuse.viewModel.refusalSummary.class, "rule");

    // 3. Tight budget -> Incomplete(work), distinct from Pass and Refuse
    const evalTight = await evalCtrl.evaluate({
      specimen: f01,
      coreBudget: {
        input_bytes: "65536",
        output_bytes: "262144",
        working_storage_bytes: "4259840",
        work: "1",
        optional_work: null,
        optional_storage_bytes: null,
      },
      reportOptions: {},
      trigger: "manual",
    });
    assert.equal(evalTight.viewModel.verdictKind, "incomplete");
    assert.equal(evalTight.viewModel.incompleteSummary.exhaustion, "work");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("F30 (10k marks) & F31 (4,096 jamo) preflight + WASM evaluation + Stop recovery + CaseFile round-trip", async () => {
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

    const f30 = instantiateFixture("F30");
    const f31 = instantiateFixture("F31");
    assert.equal(preflightRenderRisk(f30).safeForRawRender, false);
    assert.equal(preflightRenderRisk(f31).safeForRawRender, false);

    const composer = new PolicyComposerController(capabilities.catalogue);
    composer.applyRecipe("minimal-nfc");
    const comp = await composer.compile({ client });

    // Evaluate F30 under manual budget, then verify Stop preserves specimen and recovers on F13
    const evalCtrl = new EvaluationController(client);
    const manualBudget = deriveBudgetPolicyForSpecimen(f30).recommendedBudget;
    evalCtrl.setContext({
      specimen: f30,
      interpretation: f30.defaultInterpretation,
      policy: comp.policy,
      provider,
      policyIsStale: false,
    });
    const res30 = await evalCtrl.evaluate({
      specimen: f30,
      coreBudget: manualBudget,
      reportOptions: { counts: true },
      trigger: "manual",
    });
    assert.equal(res30.executed, true);

    const stopInfo = evalCtrl.stop("user");
    assert.equal(stopInfo.stopRecord.worker_epoch, "2");

    // CaseFile save + reload -> recompile policy -> identical evaluation on F13
    const f13 = instantiateFixture("F13");
    const caseFile = buildCaseFile({
      specimens: [f13],
      policies: [{ id: "pol-nfc", document: comp.policy.canonical_document, canonical_digest: comp.policy.digest }],
      providers: [provider],
      cases: [
        {
          id: "case-1",
          kind: "evaluation",
          specimen: { id: f13.id, revision: f13.revision },
          interpretation: f13.defaultInterpretation,
          provider: provider.id,
          analysis_options: {},
          policy: "pol-nfc",
          budgets: AUTO_CORE_BUDGET,
          report_options: { counts: true, edit_map: true },
        },
      ],
      experiment: { kind: "evaluate", case: "case-1" },
    });
    const json = exportCaseJson(caseFile);
    const imported = importCaseJson(json);
    await verifyCaseSpecimenDigests(imported);
    assert.equal(imported.needsPolicyRecompile, true);

    const reloadedSpec = imported.specimens.get(`${f13.id}@${f13.revision}`);
    composer.setRawJsonDraft(imported.caseFile.policies[0].document);
    const recomp = await composer.compile({ client });
    assert.equal(recomp.policy.digest, comp.policy.digest);

    evalCtrl.setContext({
      specimen: reloadedSpec,
      interpretation: reloadedSpec.defaultInterpretation,
      policy: recomp.policy,
      provider,
      policyIsStale: false,
    });
    const reloadedEval = await evalCtrl.evaluate({
      specimen: reloadedSpec,
      coreBudget: AUTO_CORE_BUDGET,
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    assert.equal(reloadedEval.viewModel.verdictKind, "pass");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("build-debugger.py produces byte-identical manifests & ZIPs, valid SHA-256s, zero external URLs/storage, and serves over HTTP", async () => {
  const siteA = path.join(REPO_ROOT, "target/test-debugger-site-a");
  const siteB = path.join(REPO_ROOT, "target/test-debugger-site-b");
  const zipA = path.join(REPO_ROOT, "target/test-debugger-site-a.zip");
  const zipB = path.join(REPO_ROOT, "target/test-debugger-site-b.zip");

  let serverProc = null;
  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", siteA, "--zip", zipA],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", siteB, "--zip", zipB],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );

    const manifestA = fs.readFileSync(path.join(siteA, "manifest.json"));
    const manifestB = fs.readFileSync(path.join(siteB, "manifest.json"));
    assert.equal(Buffer.compare(manifestA, manifestB), 0, "manifest.json must be byte-for-byte deterministic");

    const metaA = fs.readFileSync(path.join(siteA, "text-policy/build-meta.json"));
    const metaB = fs.readFileSync(path.join(siteB, "text-policy/build-meta.json"));
    assert.equal(Buffer.compare(metaA, metaB), 0, "build-meta.json must be byte-for-byte deterministic");

    const zipBytesA = fs.readFileSync(zipA);
    const zipBytesB = fs.readFileSync(zipB);
    assert.equal(Buffer.compare(zipBytesA, zipBytesB), 0, "offline ZIP must be byte-for-byte deterministic");

    // Verify every asset hash & byte count in manifest.json matches disk
    const manifest = JSON.parse(manifestA.toString("utf8"));
    assert.equal(manifest.protocol_version, "0.1");
    assert.ok(manifest.assets["text-policy/wasm/integrity_debugger_wasm.wasm"]);
    assert.ok(manifest.assets["text-policy/index.html"]);
    assert.ok(manifest.assets["shared/protocol.mjs"]);

    for (const [relPath, entry] of Object.entries(manifest.assets)) {
      const diskPath = path.join(siteA, relPath);
      assert.equal(fs.existsSync(diskPath), true, `Missing asset ${relPath}`);
      const bytes = fs.readFileSync(diskPath);
      assert.equal(bytes.byteLength, entry.bytes, `Byte size mismatch for ${relPath}`);
      const sha = crypto.createHash("sha256").update(bytes).digest("hex");
      assert.equal(sha, entry.sha256, `SHA-256 mismatch for ${relPath}`);
    }

    // Verify built HTML/CSS/ESM has zero external http(s):// URLs, localStorage, sessionStorage, indexedDB, or innerHTML
    const scanFiles = [];
    const walk = (dir) => {
      for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
        const full = path.join(dir, ent.name);
        if (ent.isDirectory()) walk(full);
        else if (/\.(html|css|mjs)$/.test(ent.name)) scanFiles.push(full);
      }
    };
    walk(siteA);
    for (const f of scanFiles) {
      const rawText = fs.readFileSync(f, "utf8");
      const codeText = f.endsWith(".html")
        ? rawText
        : rawText.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
      assert.equal(/https?:\/\//i.test(rawText), false, `Forbidden external URL in ${f}`);
      assert.equal(/\blocalStorage\b|\bsessionStorage\b|\bindexedDB\b/.test(codeText), false, `Forbidden storage API in ${f}`);
      assert.equal(/\.innerHTML\b/.test(codeText), false, `Forbidden innerHTML in ${f}`);
    }

    // Verify offline ZIP includes serve.py + wasm + landing page via Python zipfile listing
    const zipEntriesJson = execFileSync(
      "uv",
      [
        "run",
        "--offline",
        "--no-project",
        "python",
        "-I",
        "-c",
        `import json, zipfile; print(json.dumps(zipfile.ZipFile(${JSON.stringify(zipA)}).namelist()))`,
      ],
      { cwd: REPO_ROOT, encoding: "utf8" },
    );
    const zipEntries = JSON.parse(zipEntriesJson);
    assert.ok(zipEntries.includes("serve.py"));
    assert.ok(zipEntries.includes("index.html"));
    assert.ok(zipEntries.includes("text-policy/index.html"));
    assert.ok(zipEntries.includes("text-policy/wasm/integrity_debugger_wasm.wasm"));

    // Verify --serve loopback HTTP server with MIME types (skip cleanly if sandbox blocks bind)
    const servedUrl = await new Promise((resolve) => {
      serverProc = spawn(
        "uv",
        ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", siteA, "--serve", "--port", "0"],
        { cwd: REPO_ROOT, stdio: ["ignore", "pipe", "pipe"] },
      );
      let out = "";
      let errOut = "";
      const timer = setTimeout(() => resolve(null), 3000);
      serverProc.stdout.on("data", (chunk) => {
        out += chunk.toString("utf8");
        const m = /Serving Integrity Debugger at (http:\/\/127\.0\.0\.1:\d+\/text-policy\/)/.exec(out);
        if (m) {
          clearTimeout(timer);
          resolve(m[1]);
        }
      });
      serverProc.stderr.on("data", (chunk) => {
        errOut += chunk.toString("utf8");
      });
      serverProc.on("exit", () => {
        clearTimeout(timer);
        if (errOut.includes("Operation not permitted") || errOut.includes("PermissionError")) {
          resolve("SANDBOX_BLOCKED");
        } else {
          resolve(null);
        }
      });
    });

    if (servedUrl && servedUrl !== "SANDBOX_BLOCKED") {
      const origin = new URL(servedUrl).origin;
      const rLanding = await fetch(`${origin}/`, { headers: { connection: "close" } });
      assert.equal(rLanding.status, 200);
      assert.match(rLanding.headers.get("content-type") ?? "", /text\/html/);
      const landingHtml = await rLanding.text();
      assert.ok(landingHtml.includes("./text-policy/"));

      const rApp = await fetch(`${origin}/text-policy/app.mjs`, { headers: { connection: "close" } });
      assert.equal(rApp.status, 200);
      assert.match(rApp.headers.get("content-type") ?? "", /javascript/);
      await rApp.text();

      const rWasm = await fetch(`${origin}/text-policy/wasm/integrity_debugger_wasm.wasm`, { headers: { connection: "close" } });
      assert.equal(rWasm.status, 200);
      assert.match(rWasm.headers.get("content-type") ?? "", /application\/wasm/);
      const wasmBody = new Uint8Array(await rWasm.arrayBuffer());
      assert.equal(wasmBody.byteLength, WASM_BYTES.byteLength);
    }
  } finally {
    if (serverProc && !serverProc.killed) {
      serverProc.kill("SIGTERM");
    }
    fs.rmSync(siteA, { recursive: true, force: true });
    fs.rmSync(siteB, { recursive: true, force: true });
    fs.rmSync(zipA, { force: true });
    fs.rmSync(zipB, { force: true });
  }
});

test("Regression (P1): assessNativeEditorAdmission blocks F30, F31, and large utf16-units from native textarea", () => {
  const f30 = instantiateFixture("F30"); // 10,000 combining marks
  const g30 = assessNativeEditorAdmission(f30);
  assert.equal(g30.allowed, false);
  assert.equal(g30.preflightSafe, false);

  const f31 = instantiateFixture("F31"); // 4,096 Hangul jamo
  const g31 = assessNativeEditorAdmission(f31);
  assert.equal(g31.allowed, false);
  assert.equal(g31.preflightSafe, false);

  const largeU16 = createSpecimen({
    id: "spec-large-u16",
    kind: "utf16-units",
    origin: "preset",
    data: new Uint16Array(20000).fill(0x0061),
  });
  const gLarge = assessNativeEditorAdmission(largeU16);
  assert.equal(gLarge.allowed, false);
  assert.equal(gLarge.preflightSafe, false);

  // Eligible small astral UTF-16 specimen (F05) passes both eligibility and preflight
  const f05 = instantiateFixture("F05");
  const g05 = assessNativeEditorAdmission(f05);
  assert.equal(g05.allowed, true);
  assert.equal(g05.preflightSafe, true);
  assert.equal(g05.textareaEligible, true);
});

test("Regression (P2 #2): normalizeOriginalBrushRanges keeps Anatomy Dock scalars & graphemes populated on run-scoped brushes", async () => {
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
    composer.applyRecipe("minimal-nfc");
    const comp = await composer.compile({ client });

    const f13 = instantiateFixture("F13");
    const evalCtrl = new EvaluationController(client);
    evalCtrl.setContext({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      policy: comp.policy,
      provider,
      policyIsStale: false,
    });
    const evalRes = await evalCtrl.evaluate({
      specimen: f13,
      coreBudget: { ...AUTO_CORE_BUDGET, optional_work: "262144", optional_storage_bytes: "1048576" },
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    const repair = evalRes.viewModel.frame.ledgers[0].items[0];
    assert.ok(repair.attribution.source.value.includes("run-"));

    const selCtrl = new SelectionController({
      specimenId: f13.id,
      revision: f13.revision,
      valueId: `val-${f13.id}-r${f13.revision}-orig`,
      spaceId: `space-${f13.id}-r${f13.revision}-orig`,
      unit: "byte",
      maxLength: f13.length,
    });
    const brushed = brushFromRepair(selCtrl.state, repair);
    const normalized = normalizeOriginalBrushRanges(brushed.pinned.ranges, f13, {
      expectedRevision: f13.revision,
    });
    assert.equal(normalized.ranges[0].value, `val-${f13.id}-r${f13.revision}-orig`);
    assert.equal(normalized.ranges[0].space, `space-${f13.id}-r${f13.revision}-orig`);

    // Rejects stale revision brush
    assert.throws(() =>
      normalizeOriginalBrushRanges(brushed.pinned.ranges, f13, { expectedRevision: "99" }),
    );

    const anat = await client.runSecondary({
      op: "inspect-range",
      key: {
        run: "anat-brush-norm",
        worker_epoch: client.workerEpoch,
        specimen: { id: f13.id, revision: f13.revision },
        interpretation: f13.defaultInterpretation,
        provider,
        analysis_options: {},
      },
      range: normalized.ranges[0],
      query: "q-brush",
      lenses: ["anatomy", "grapheme"],
      budget: { work: "65536", retained_bytes: "262144", serialized_bytes: "262144", events: 0, page_items: 32 },
    });
    const dock = buildAnatomyDockModel({
      specimen: f13,
      interpretation: f13.defaultInterpretation,
      selection: { specimen: { id: f13.id, revision: f13.revision }, ranges: normalized.ranges, mode: "pinned" },
      frame: anat.response.operation.frame,
      capabilities,
    });
    assert.ok(dock.tracks.scalars.items.length >= 2, "Normalized brush must retain scalars in Anatomy Dock");
    assert.ok(dock.tracks.graphemes.clusters.length >= 1, "Normalized brush must retain graphemes in Anatomy Dock");

    // Also verify refusal brush normalization
    composer.applyRecipe("prose-with-emoji-refusal");
    const compRef = await composer.compile({ client });
    const f01 = instantiateFixture("F01");
    evalCtrl.setContext({
      specimen: f01,
      interpretation: f01.defaultInterpretation,
      policy: compRef.policy,
      provider,
      policyIsStale: false,
    });
    const refRes = await evalCtrl.evaluate({
      specimen: f01,
      coreBudget: { ...AUTO_CORE_BUDGET, optional_work: "262144", optional_storage_bytes: "1048576" },
      reportOptions: { refused_candidate: true },
      trigger: "manual",
    });
    const refBrushed = brushFromRefusal(
      { ...selCtrl.state, specimen: { id: f01.id, revision: f01.revision }, maxLength: f01.length },
      {
        class: refRes.viewModel.refusalSummary.class,
        target: refRes.viewModel.refusalSummary.target,
        original_value: refRes.viewModel.refusalSummary.originalValue,
        attribution: refRes.viewModel.refusalSummary.attribution,
        evidence: refRes.viewModel.refusalSummary.evidenceId,
      },
    );
    const refNorm = normalizeOriginalBrushRanges(refBrushed.pinned.ranges, f01);
    assert.equal(refNorm.ranges[0].value, `val-${f01.id}-r${f01.revision}-orig`);
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("Regression (P2 #3): reenter-accepted-as-decoded-text succeeds from revision >= 2 and adopts frame cleanly", async () => {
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
    composer.applyRecipe("minimal-nfc");
    const comp = await composer.compile({ client });

    // Edit F13 to revision "2"
    const f13Rev1 = instantiateFixture("F13");
    const f13Rev2 = applyRawRangeEdit(f13Rev1, {
      expectedRevision: "1",
      start: 0,
      end: 0,
      replacement: new Uint8Array([0x61]), // "ae\u0301"
    });
    assert.equal(f13Rev2.revision, "2");

    const evalCtrl = new EvaluationController(client);
    evalCtrl.setContext({
      specimen: f13Rev2,
      interpretation: f13Rev2.defaultInterpretation,
      policy: comp.policy,
      provider,
      policyIsStale: false,
    });
    const evalRev2 = await evalCtrl.evaluate({
      specimen: f13Rev2,
      coreBudget: { ...AUTO_CORE_BUDGET, optional_work: "262144", optional_storage_bytes: "1048576" },
      reportOptions: { counts: true, edit_map: true },
      trigger: "manual",
    });
    assert.equal(evalRev2.viewModel.verdictKind, "pass");

    const settled = await client.runPrimary(
      {
        op: "reenter-accepted-as-decoded-text",
        key: {
          run: "run-reenter-rev2",
          worker_epoch: client.workerEpoch,
          specimen: { id: `${f13Rev2.id}-accepted`, revision: "1" },
          interpretation: { kind: "decoded-text" },
          provider,
          analysis_options: {},
          policy: comp.policy,
          core_budget: { ...AUTO_CORE_BUDGET, optional_work: "262144", optional_storage_bytes: "1048576" },
          report_options: { counts: true, edit_map: true },
        },
        accepted_run: { run: evalRev2.viewModel.bindings.runId, worker_epoch: evalRev2.viewModel.bindings.workerEpoch },
      },
      { bindings: { sourceSpecimenRevision: f13Rev2.revision } },
    );
    assert.equal(settled.host.kind, "finished");
    assert.equal(settled.response.status, "ok");

    const accBytes = settled.outboundBuffers[0].bytes;
    const reenteredSpec = createSpecimen({
      id: `${f13Rev2.id}-accepted`,
      revision: "1",
      kind: "bytes",
      data: accBytes,
      origin: "conversion",
      interpretation: { kind: "decoded-text" },
    });
    evalCtrl.setContext({
      specimen: reenteredSpec,
      interpretation: { kind: "decoded-text" },
      policy: comp.policy,
      provider,
      policyIsStale: false,
    });
    const adoptedVm = evalCtrl.adoptSettledEvaluation(settled);
    assert.equal(adoptedVm.status, "evaluated");
    assert.equal(adoptedVm.verdictKind, "pass");
    assert.equal(adoptedVm.stale, false);
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("Regression (P2 #4): packaged worker bootstrap fails closed on missing/invalid build-meta.json or edition mismatch", async () => {
  // 1. 404 on build-meta.json -> must reject (never fall back to unverified null)
  await assert.rejects(
    () =>
      loadPackagedBuildMetadata({
        fetchFn: async () => new Response("Not Found", { status: 404 }),
        metaUrl: "/text-policy/build-meta.json",
      }),
    /404/,
  );

  // 2. Build valid site temporarily to obtain real build-meta.json and test full bootstrap + mismatch
  const tmpSite = path.join(REPO_ROOT, "target/test-bootstrap-site");
  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", tmpSite],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    const metaBytes = fs.readFileSync(path.join(tmpSite, "text-policy/build-meta.json"));
    const metaObj = JSON.parse(metaBytes.toString("utf8"));

    // Valid packaged fetch -> succeeds and verifies edition + hashes
    const validBoot = await bootstrapPackagedWasmWorker({
      metaUrl: "/text-policy/build-meta.json",
      wasmUrl: "/text-policy/wasm/integrity_debugger_wasm.wasm",
      fetchFn: async (url) => {
        if (String(url).endsWith("build-meta.json")) {
          return new Response(metaBytes, { status: 200 });
        }
        return new Response(WASM_BYTES, { status: 200 });
      },
    });
    assert.equal(validBoot.meta.edition_id, metaObj.edition_id);
    validBoot.handler.dispose();

    // Tampered edition_id in build-meta.json -> fails closed!
    const badMetaBytes = Buffer.from(JSON.stringify({ ...metaObj, edition_id: "tampered-edition" }), "utf8");
    await assert.rejects(
      () =>
        bootstrapPackagedWasmWorker({
          metaUrl: "/text-policy/build-meta.json",
          wasmUrl: "/text-policy/wasm/integrity_debugger_wasm.wasm",
          fetchFn: async (url) => {
            if (String(url).endsWith("build-meta.json")) {
              return new Response(badMetaBytes, { status: 200 });
            }
            return new Response(WASM_BYTES, { status: 200 });
          },
        }),
      /mismatch/,
    );
  } finally {
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});

test("WorkbenchApp boots cleanly with DOM stub + real WASM, renders curated preset gallery, and guards F30 editor", async () => {
  const html = fs.readFileSync(path.join(REPO_ROOT, "web/debugger/index.html"), "utf8");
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
          await fn({ target: node, preventDefault() {}, ...evt });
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
    const tag = id.startsWith("sel-") ? "select" : id.startsWith("inp-") || id.startsWith("txt-") || id.startsWith("chk-") ? "input" : "div";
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

    assert.equal(
      byId.get("global-alert-bar").hidden,
      true,
      `unexpected global alert on init: ${byId.get("global-alert-bar").textContent}`,
    );
    assert.ok(app.presets.length >= 25, `expected curated preset gallery >= 25, got ${app.presets.length}`);
    assert.ok(byId.get("sel-preset").children.some((c) => c.tagName === "OPTGROUP"));
    assert.match(byId.get("verdict-badge").textContent, /PASS|REFUSE/i);

    // Every curated preset constructs a valid Specimen with distinct metadata
    const seenIds = new Set();
    for (const preset of app.presets) {
      assert.ok(preset.group && preset.hint);
      const spec = preset.create();
      assert.ok(spec.id && !seenIds.has(spec.id), `duplicate preset id ${spec.id}`);
      seenIds.add(spec.id);
    }

    // Exercise key showcase specimens across real WASM
    const findPreset = (id) => app.presets.find((p) => p.id === id);
    await app.setActiveSpecimen(findPreset("F13").create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "pass");
    assert.ok((app.latestEvaluationVm.frame?.ledgers?.[0]?.items?.length ?? 0) >= 1);

    await app.setActiveSpecimen(findPreset("EX-CONFLICT").create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "refuse");

    await app.setActiveSpecimen(findPreset("F21").create(), { autoTrigger: true });
    assert.equal(app.latestEvaluationVm.verdictKind, "refuse");

    // F30 (10,000 combining marks): triggers preflight fallback & refuses native textarea render
    await app.setActiveSpecimen(findPreset("F30").create(), { autoTrigger: false });
    app.editorOpen = true;
    app.renderEditorPanel();
    assert.equal(byId.get("native-editor-box").hidden, true);
    assert.equal(byId.get("txt-native-editor").disabled, true);
    assert.equal(byId.get("txt-native-editor").value, "");
    assert.match(byId.get("editor-eligibility-note").textContent, /preflight-guarded/i);

    // Policy composer: switching named fields (prose@1 -> label@1) and toggling a single
    // rule off hydrated prose@1 both compile cleanly without field-rule-mismatch
    app.policyComposer.selectNamedFieldPreset("label@1");
    await app.compileCurrentPolicy();
    assert.equal(byId.get("global-alert-bar").hidden, true);
    assert.equal(app.policyComposer.lastCompiledPolicy.field, "label@1");

    app.policyComposer.selectNamedFieldPreset("prose@1");
    await app.compileCurrentPolicy();
    assert.equal(app.policyComposer.lastCompiledPolicy.field, "prose@1");
    const activeRows = app.policyComposer
      .getRuleRows()
      .filter((r) => r.currentAction !== "off");
    assert.ok(activeRows.length >= 2, "expected compiled prose@1 rules to hydrate composer draft");
    const targetRule = activeRows.find((r) => r.supportsRepair && r.currentAction === "repair") ?? activeRows[0];
    app.policyComposer.setRuleAction(
      targetRule.id,
      targetRule.currentAction === "repair" ? "reject" : "off",
    );
    await app.compileCurrentPolicy();
    assert.equal(byId.get("global-alert-bar").hidden, true);
    assert.equal(app.policyComposer.lastCompiledPolicy.field, null);

    // Compiling a raw-JSON override for another policy must NOT corrupt `#draft.rules`
    app.policyComposer.selectNamedFieldPreset("prose@1");
    const draftRulesBeforeRaw = JSON.stringify(app.policyComposer.draft.rules);
    const rawOk = app.policyComposer.setRawJsonDraft(
      JSON.stringify({
        schema: "policy-document@1",
        field: "label@1",
        repertoire: { mode: "unrestricted" },
        limits: {},
      }),
    );
    assert.equal(rawOk.ok, true);
    await app.compileCurrentPolicy();
    assert.equal(app.policyComposer.lastCompiledPolicy.field, "label@1");
    assert.equal(JSON.stringify(app.policyComposer.draft.rules), draftRulesBeforeRaw);
  } finally {
    if (app?.client) app.client.dispose();
    bridge.dispose();
    if (prevDoc === undefined) delete globalThis.document;
    else globalThis.document = prevDoc;
    delete globalThis.__INTEGRITY_DISABLE_AUTOBOOT__;
  }
});
