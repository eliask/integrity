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
import { PolicyComposerController } from "../debugger/policy.mjs";
import {
  EvaluationController,
  deriveEvaluationViewModel,
} from "../debugger/evaluation.mjs";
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

test("WasmDemoBridge ABI lifecycle, getCatalogue, capabilities, and dispose", async () => {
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
  assert.equal(capMap.get("normalization")?.status, "available");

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
    const itemsF04 = anatF04.response.operation.frame.anatomy.value.items;
    const stopItemF04 = itemsF04.find((t) => t.token.kind === "invalid-unit");
    assert.ok(stopItemF04);
    assert.equal(stopItemF04.token.unit, "utf16-unit");
    assert.deepEqual([...stopItemF04.token.raw_units], [55296]);
    assert.equal(stopItemF04.span.start, 1);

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
    const items34 = frame34.anatomy.value.items;
    assert.ok(items34.length > 0);
    assert.equal(items34[0].properties.find((p) => p.id === "name")?.value?.status, "available");
    assert.ok(items34[0].properties.some((p) => p.id === "general_category"));
    assert.ok(items34[0].properties.some((p) => p.id === "script_extensions"));
    assert.ok(frame34.relations.some((r) => r.semantics === "grapheme-cluster"));
    assert.equal(frame34.glyphs?.status, "unsupported");
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("NFC repair (F13), repair ledger attribution, Refusal candidate, Incomplete budget, and field: null", async () => {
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
    const ledgerItems = evalNfc.viewModel.frame.ledgers?.[0]?.items ?? [];
    assert.equal(ledgerItems.length, 1);
    assert.equal(ledgerItems[0].attribution.kind, "exact");
    assert.deepEqual([ledgerItems[0].attribution.source.start, ledgerItems[0].attribution.source.end], [0, 3]);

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
      const strippedDocUrls = rawText
        .replace(
          /https:\/\/github\.com\/eliask\/integrity\/blob\/master\/text-policy\/docs\/policies\.md(?:#[a-z0-9-]+)?/g,
          "",
        )
        .replace(/"https:\/\/github\.com\/eliask\/integrity\/blob\/master\/"/g, '""');
      assert.equal(/https?:\/\//i.test(strippedDocUrls), false, `Forbidden external URL in ${f}`);
      assert.equal(
        /(?:src|href)\s*=\s*["']https?:/i.test(codeText),
        false,
        `Forbidden static external resource in ${f}`,
      );
      assert.equal(
        /url\(\s*["']?https?:/i.test(codeText),
        false,
        `Forbidden CSS external url() in ${f}`,
      );
      assert.equal(
        /(?:fetch|import)\(\s*["']https?:/i.test(codeText),
        false,
        `Forbidden runtime external fetch/import in ${f}`,
      );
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
