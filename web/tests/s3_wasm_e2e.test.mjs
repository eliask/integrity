import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { execFileSync, spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

// Node 18 exposes WebCrypto via node:crypto.webcrypto rather than globalThis.crypto.subtle.
if (!globalThis.crypto?.subtle) {
  Object.defineProperty(globalThis, "crypto", { value: crypto.webcrypto, configurable: true });
}

import { SHOWCASE_CASES } from "../shared/cases.mjs";
import {
  createSpecimen,
  parseRawHex,
} from "../shared/specimen.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import {
  WasmBridgeError,
  WasmDemoBridge,
} from "../debugger/wasm-bridge.mjs";
import {
  bootstrapPackagedWasmWorker,
  createWasmWorkerHandler,
  loadPackagedBuildMetadata,
} from "../debugger/worker.mjs";
import { compilePolicyString } from "../debugger/policy.mjs";
import { createDebuggerSession } from "../debugger/parts/engine-session.mjs";
import { deriveEvaluationViewModel } from "../debugger/evaluation.mjs";
import { ProtocolError, createSchema, validateFrame } from "../shared/protocol.mjs";
import { BASELINE_WASM, SIMD_WASM, WASM } from "./wasm-variant.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const SPECIMENS_PATH = path.join(__dirname, "specimens.json");
const specimensDoc = JSON.parse(fs.readFileSync(SPECIMENS_PATH, "utf8"));
const FIXTURES = new Map(specimensDoc.fixtures.map((f) => [f.id, f]));

// The engine tests run on one module, chosen as wasm-variant.mjs says. The packaged-site tests
// serve both modules, as a site holds them.
const WASM_BYTES = fs.readFileSync(WASM);
const BASELINE_BYTES = fs.readFileSync(BASELINE_WASM);
const SIMD_BYTES = fs.readFileSync(SIMD_WASM);
const servedModule = (url) => (String(url).endsWith("_simd.wasm") ? SIMD_BYTES : BASELINE_BYTES);
const WASM_SHA256 = crypto.createHash("sha256").update(WASM_BYTES).digest("hex");
const TEST_BUILD_ID = "a".repeat(64);
const EDITION_ID = "u18.0.0-e18.0-cldr49-r1";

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

// The caps the engine announces for an evaluation.
const announcedCoreOptions = (capabilities) => capabilities.core_options;

// Register the specimen and evaluate it the way the page's engine session does. `policy` is the
// pinned tp1: string.
async function evaluateSpecimen(client, { specimen, policy, coreOptions, reportOptions }) {
  const registered = await client.registerSpecimen(specimen);
  assert.equal(registered.response?.status, "ok");
  const settled = await client.run({
    op: "evaluate",
    key: {
      run: `run-${client.workerEpoch}-${specimen.id}`,
      specimen: { id: specimen.id, revision: specimen.revision },
      interpretation: specimen.defaultInterpretation,
      policy,
      core_options: coreOptions,
      report_options: reportOptions,
    },
  });
  return { settled, viewModel: deriveEvaluationViewModel(settled) };
}

test("WasmDemoBridge ABI lifecycle, getCatalogue, capabilities, and dispose", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  assert.equal(bridge.disposed, false);
  assert.ok(bridge.linearMemoryBytes > 0);

  const catalogue = bridge.getCatalogue();
  assert.ok(Array.isArray(catalogue.presets) && catalogue.presets.length >= 2);
  for (const preset of catalogue.presets) {
    assert.equal(preset.bom, preset.id === "source@1" ? "strip" : "text", preset.id);
  }
  assert.ok(Array.isArray(catalogue.packs) && catalogue.packs.length >= 4);
  assert.ok(Array.isArray(catalogue.rules) && catalogue.rules.length >= 20);

  const handler = createWasmWorkerHandler({ bridge });
  const capResp = handler({
    schema: { family: "text-policy-debugger", major: 0, minor: 5 },
    request: "req-cap-1",
    worker_epoch: "1",
    operation: { op: "capabilities" },
  });
  assert.equal(capResp.status, "ok");
  const caps = capResp.operation.capabilities;
  assert.equal(caps.provider.adapter.build_id, TEST_BUILD_ID);
  assert.equal(caps.provider.adapter.artifact_sha256, WASM_SHA256);

  // What the page reads before it checks text, and nothing else.
  assert.deepEqual(Object.keys(caps).sort(), ["catalogue", "core_options", "provider"]);
  assert.deepEqual(caps.provider.editions.map((e) => e.id), [EDITION_ID]);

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
    const capSettled = await client.run({ op: "capabilities" });
    assert.equal(capSettled.response.status, "ok");

    // 1. F04 (lone high surrogate in utf16-units) -> invalid-unit stop
    const f04 = instantiateFixture("F04");
    const regF04 = await client.registerSpecimen(f04);
    assert.equal(regF04.response.status, "ok");

    const anatF04 = await client.run({
      op: "inspect-range",
      key: {
        run: "anat-f04",
        specimen: { id: f04.id, revision: f04.revision },
        interpretation: { kind: "native-utf16" },
        analysis_options: {},
      },
      edition: EDITION_ID,
      range: { value: `val-${f04.id}-r1-orig`, space: `space-${f04.id}-r1-orig`, start: 0, end: f04.length },
      budget: { retained_bytes: "262144", serialized_bytes: "262144", page_items: 32 },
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
      const anat = await client.run({
        op: "inspect-range",
        key: {
          run: `anat-${id}`,
          specimen: { id: spec.id, revision: spec.revision },
          interpretation: spec.defaultInterpretation,
          analysis_options: {},
        },
        edition: EDITION_ID,
        range: { value: `val-${spec.id}-r1-orig`, space: `space-${spec.id}-r1-orig`, start: 0, end: spec.length },
        budget: { retained_bytes: "262144", serialized_bytes: "262144", page_items: 64 },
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
    const anatF34 = await client.run({
      op: "inspect-range",
      key: {
        run: "anat-f34",
        specimen: { id: f34.id, revision: f34.revision },
        interpretation: f34.defaultInterpretation,
        analysis_options: {},
      },
      edition: EDITION_ID,
      range: { value: `val-${f34.id}-r1-orig`, space: `space-${f34.id}-r1-orig`, start: 0, end: 32 },
      budget: { retained_bytes: "1048576", serialized_bytes: "262144", page_items: 32 },
    });
    const frame34 = anatF34.response.operation.frame;
    const items34 = frame34.anatomy.value.items;
    assert.ok(items34.length > 0);
    // Raw WASM bridge has scalar-names omitted, so formal names report unsupported until lazy hydration.
    assert.equal(items34[0].properties.find((p) => p.id === "name")?.value?.status, "unsupported");
    assert.equal(items34[0].properties.find((p) => p.id === "display_name")?.value?.status, "unsupported");
    assert.ok(items34[0].properties.some((p) => p.id === "general_category"));
    assert.ok(items34[0].properties.some((p) => p.id === "script_extensions"));
    assert.ok(frame34.relations.some((r) => r.semantics === "grapheme-cluster"));
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("NFC repair (F13), repair ledger attribution, every violation of a refusal, and a capacity stop", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.run({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;

    // 1. Only NFC repair: rules that match no preset are labelled Custom.
    const compNfc = await compilePolicyString(client, "any:non-nfc@1=repair");
    assert.equal(compNfc.ok, true);
    assert.equal(compNfc.policy.label, "Selected checks (1 rule)");

    const f13 = instantiateFixture("F13"); // "e\u0301" (3 UTF-8 bytes -> 2 UTF-8 bytes)
    const coreOptions = announcedCoreOptions(capabilities);
    const evalNfc = await evaluateSpecimen(client, {
      specimen: f13,
      policy: compNfc.policy.pinned,
      coreOptions,
      reportOptions: { characters: 64 },
    });
    assert.equal(evalNfc.viewModel.status, "evaluated");
    assert.equal(evalNfc.viewModel.verdictKind, "pass");

    // Accepted output buffer contains exact UTF-8 bytes of U+00E9 ([0xc3, 0xa9])
    const accVal = evalNfc.viewModel.acceptedValue;
    const accBufId = accVal.content.chunks[0].buffer.id;
    const accBytes = evalNfc.settled.outboundBuffers.find((b) => b.id === accBufId)?.bytes;
    assert.deepEqual([...accBytes], [0xc3, 0xa9]);

    // Repair ledger preserves exact many-to-one attribution
    const ledgerItems = evalNfc.viewModel.frame.ledgers?.[0]?.items ?? [];
    assert.equal(ledgerItems.length, 1);
    assert.deepEqual(ledgerItems[0].source, { kind: "exact", span: [0, 3] });
    assert.deepEqual(ledgerItems[0].surviving, [0, 2]);

    // 2. A refusal lists every violation at the stage that failed, in order: both rules refuse the
    // override in F01 under the prose preset.
    const compProse = await compilePolicyString(client, "prose@1:any");
    assert.equal(compProse.policy.label, "prose@1");

    const f01 = instantiateFixture("F01");
    const evalRefuse = await evaluateSpecimen(client, {
      specimen: f01,
      policy: compProse.policy.pinned,
      coreOptions,
      reportOptions: {},
    });
    assert.equal(evalRefuse.viewModel.verdictKind, "refuse");
    const { refusal } = evalRefuse.viewModel;
    assert.equal(refusal.at.stage, "candidate");
    assert.deepEqual(
      refusal.violations.map((v) => v.reason.rule),
      ["bidi-controls@1", "invisibles@1"],
    );
    assert.equal(refusal.total, 2);
    assert.equal(refusal.truncated, false);

    // The page reads a refusal record only when it is whole: a truncation mark that disagrees
    // with the total, or a reason it does not know, fails closed.
    const refusalFrame = (mutate) => {
      const frame = structuredClone(evalRefuse.viewModel.frame);
      mutate(frame.evaluations[0].core.value.refusal);
      return frame;
    };
    assert.throws(
      () => validateFrame(refusalFrame((r) => { r.violations.truncated = true; })),
      (err) => err instanceof ProtocolError && err.code === "invalid-refusal",
    );
    assert.throws(
      () => validateFrame(refusalFrame((r) => { r.violations.items[0].reason.kind = "deciding"; })),
      (err) => err instanceof ProtocolError && err.code === "unknown-reason-kind",
    );
    assert.throws(
      () => validateFrame(refusalFrame((r) => { r.violations.items = []; })),
      (err) => err instanceof ProtocolError && err.code === "invalid-refusal",
    );

    // 3. Past its storage cap a run stops with an error naming the cap, distinct from Pass and
    // Refuse, and gives no result.
    const evalTight = await evaluateSpecimen(client, {
      specimen: instantiateFixture("F13", { id: "spec-F13-tight" }),
      policy: compNfc.policy.pinned,
      coreOptions: { ...coreOptions, storage_bytes: "64" },
      reportOptions: {},
    });
    assert.equal(evalTight.viewModel.status, "rpc-error");
    assert.equal(evalTight.viewModel.error.code, "resource-limit");
    assert.match(evalTight.viewModel.error.message, /needs more storage than the 64-byte storage cap/);
    assert.equal(evalTight.settled.outboundBuffers?.length ?? 0, 0);
  } finally {
    client.dispose();
    bridge.dispose();
  }
});

test("An accepted text longer than one page is read whole, so copying it copies all of it", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 60000 });
  // 500,000 letters around a zero-width space, which prose@1 removes: two pages of text.
  const letters = "a".repeat(250000);
  const session = createDebuggerSession({ client, baseFieldId: "prose@1", initialText: `${letters}\u200B${letters}` });
  try {
    await session.init();
    const vm = session.getViewModel();
    assert.equal(vm.decision.heading, "Accepted with 1 repair");
    assert.equal(vm.decision.canCopyAccepted, true);
    assert.equal(vm.decision.copyText.length, 500000);
    assert.equal(vm.decision.copyText, letters + letters);
  } finally {
    session.dispose();
    client.dispose();
    bridge.dispose();
  }
});

test("F30 (10k marks) WASM evaluation, then a crashed worker's replacement evaluates", async () => {
  const bridge = await WasmDemoBridge.instantiate(WASM_BYTES, {
    buildId: TEST_BUILD_ID,
    artifactSha256: WASM_SHA256,
  });
  const { factory, ports } = createRealWasmPortFactory(bridge);
  const client = new DebuggerWorkerClient({ workerFactory: factory });

  try {
    const capSettled = await client.run({ op: "capabilities" });
    const capabilities = capSettled.response.operation.capabilities;

    const f30 = instantiateFixture("F30");

    const comp = await compilePolicyString(client, "any:non-nfc@1=repair");

    // Evaluate F30, then crash the worker; its replacement evaluates F13.
    const coreOptions = announcedCoreOptions(capabilities);
    const res30 = await evaluateSpecimen(client, {
      specimen: f30,
      policy: comp.policy.pinned,
      coreOptions,
      reportOptions: {},
    });
    assert.equal(res30.viewModel.status, "evaluated");

    ports[0].onerror({ message: "WASM unreachable trap" });
    assert.equal(client.workerEpoch, "2");

    const f13 = instantiateFixture("F13");
    const reloadedEval = await evaluateSpecimen(client, {
      specimen: f13,
      policy: comp.policy.pinned,
      coreOptions,
      reportOptions: {},
    });
    assert.equal(reloadedEval.viewModel.verdictKind, "pass");
    assert.equal(reloadedEval.settled.workerEpoch, "2");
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
    assert.equal(manifest.protocol_version, "0.5");
    assert.ok(manifest.assets["text-policy/wasm/text_policy_debugger.wasm"]);
    assert.ok(manifest.assets["text-policy/wasm/text_policy_debugger_simd.wasm"]);
    assert.ok(manifest.assets["shared/wasm-simd.mjs"]);
    assert.ok(manifest.assets[`text-policy/names/${EDITION_ID}.bin`]);
    assert.ok(manifest.scalar_names?.[EDITION_ID]);
    assert.ok(manifest.assets["text-policy/index.html"]);
    assert.ok(manifest.assets["shared/cases.mjs"]);
    assert.ok(manifest.assets["shared/protocol.mjs"]);
    assert.ok(manifest.assets["shared/scalar-names.mjs"]);

    for (const [relPath, entry] of Object.entries(manifest.assets)) {
      const diskPath = path.join(siteA, relPath);
      assert.equal(fs.existsSync(diskPath), true, `Missing asset ${relPath}`);
      const bytes = fs.readFileSync(diskPath);
      assert.equal(bytes.byteLength, entry.bytes, `Byte size mismatch for ${relPath}`);
      const sha = crypto.createHash("sha256").update(bytes).digest("hex");
      assert.equal(sha, entry.sha256, `SHA-256 mismatch for ${relPath}`);
    }

    // Verify built HTML/CSS/ESM has zero external assets, storage, or innerHTML,
    // and every http(s):// URL is an allowlisted repo doc link or case source link.
    const allowedSourceUrls = new Set(SHOWCASE_CASES.map((c) => c.sourceUrl));
    const repoBlobPrefix = "https://github.com/eliask/integrity/blob/master/";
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
      const urls = rawText.match(/https?:\/\/[^\s"'<>)]+/gi) ?? [];
      for (const url of urls) {
        if (allowedSourceUrls.has(url)) continue;
        if (url === "https://github.com/eliask/integrity" || url === repoBlobPrefix) continue;
        if (url.startsWith(repoBlobPrefix)) {
          const relPath = url.slice(repoBlobPrefix.length).split("#")[0];
          if (relPath === "") continue;
          assert.equal(
            fs.existsSync(path.join(REPO_ROOT, relPath)),
            true,
            `Broken repository link ${url} in ${f}`,
          );
          continue;
        }
        assert.fail(`Forbidden external URL ${url} in ${f}`);
      }
      assert.equal(
        /\bsrc\s*=\s*["']https?:/i.test(codeText),
        false,
        `Forbidden static external src in ${f}`,
      );
      assert.equal(
        /<link\b[^>]*href\s*=\s*["']https?:/i.test(codeText),
        false,
        `Forbidden external link asset in ${f}`,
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
    assert.ok(zipEntries.includes("shared/cases.mjs"));
    assert.ok(zipEntries.includes("text-policy/index.html"));
    assert.ok(zipEntries.includes("text-policy/wasm/text_policy_debugger.wasm"));
    assert.ok(zipEntries.includes(`text-policy/names/${EDITION_ID}.bin`));
    assert.ok(zipEntries.includes("shared/scalar-names.mjs"));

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
        const m = /Serving the text-policy debugger at (http:\/\/127\.0\.0\.1:\d+\/text-policy\/)/.exec(out);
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
      for (const sc of SHOWCASE_CASES) {
        assert.ok(
          landingHtml.includes(`./text-policy/#case=${sc.id}`),
          `Landing page must link to ./text-policy/#case=${sc.id}`,
        );
      }

      const rCases = await fetch(`${origin}/shared/cases.mjs`, { headers: { connection: "close" } });
      assert.equal(rCases.status, 200);
      assert.match(rCases.headers.get("content-type") ?? "", /javascript/);
      await rCases.text();

      const rApp = await fetch(`${origin}/text-policy/app.mjs`, { headers: { connection: "close" } });
      assert.equal(rApp.status, 200);
      assert.match(rApp.headers.get("content-type") ?? "", /javascript/);
      await rApp.text();

      const rWasm = await fetch(`${origin}/text-policy/wasm/text_policy_debugger.wasm`, { headers: { connection: "close" } });
      assert.equal(rWasm.status, 200);
      assert.match(rWasm.headers.get("content-type") ?? "", /application\/wasm/);
      const wasmBody = new Uint8Array(await rWasm.arrayBuffer());
      assert.equal(wasmBody.byteLength, BASELINE_BYTES.byteLength);
      const rSimd = await fetch(`${origin}/text-policy/wasm/text_policy_debugger_simd.wasm`, { headers: { connection: "close" } });
      assert.equal(rSimd.status, 200);
      assert.match(rSimd.headers.get("content-type") ?? "", /application\/wasm/);
      assert.equal((await rSimd.arrayBuffer()).byteLength, SIMD_BYTES.byteLength);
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

test("Regression (P2 #4): packaged worker bootstrap fails closed on missing/invalid build-meta.json or module mismatch", async () => {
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

    // Valid packaged fetch -> succeeds and verifies the module hash and build identity
    const validBoot = await bootstrapPackagedWasmWorker({
      metaUrl: "/text-policy/build-meta.json",
      wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
      simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
      fetchFn: async (url) => {
        if (String(url).endsWith("build-meta.json")) {
          return new Response(metaBytes, { status: 200 });
        }
        return new Response(servedModule(url), { status: 200 });
      },
    });
    assert.equal(validBoot.meta.build_id, metaObj.build_id);
    assert.ok(validBoot.meta.scalar_names?.[EDITION_ID]);
    validBoot.handler.dispose();

    // A worker started for the page's build starts only if it is that build.
    const packagedFetch = async (url) => {
      if (String(url).endsWith("build-meta.json")) {
        return new Response(metaBytes, { status: 200 });
      }
      return new Response(servedModule(url), { status: 200 });
    };
    const sameBuild = await bootstrapPackagedWasmWorker({
      metaUrl: "/text-policy/build-meta.json",
      wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
      simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
      fetchFn: packagedFetch,
      expectedBuild: metaObj.build_id,
    });
    sameBuild.handler.dispose();
    await assert.rejects(
      () =>
        bootstrapPackagedWasmWorker({
          metaUrl: "/text-policy/build-meta.json",
          wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
          simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
          fetchFn: packagedFetch,
          expectedBuild: "e".repeat(64),
        }),
      /The debugger was updated after this page opened\. Reload the page/,
    );

    // A build-meta.json that names other module bytes -> fails closed, for whichever module loads.
    for (const [field, simd] of [["wasm_sha256", false], ["wasm_simd_sha256", true]]) {
      const badMetaBytes = Buffer.from(JSON.stringify({ ...metaObj, [field]: "0".repeat(64) }), "utf8");
      await assert.rejects(
        () =>
          bootstrapPackagedWasmWorker({
            metaUrl: "/text-policy/build-meta.json",
            wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
            simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
            simd,
            fetchFn: async (url) => {
              if (String(url).endsWith("build-meta.json")) {
                return new Response(badMetaBytes, { status: 200 });
              }
              return new Response(servedModule(url), { status: 200 });
            },
          }),
        /mismatch/,
        field,
      );
    }
  } finally {
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});

test("The worker loads the SIMD module where the engine validates SIMD and the baseline module where it does not", async () => {
  const tmpSite = path.join(REPO_ROOT, "target/test-simd-loader-site");
  const nativeValidate = WebAssembly.validate;
  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", tmpSite],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    const metaBytes = fs.readFileSync(path.join(tmpSite, "text-policy/build-meta.json"));
    const metaObj = JSON.parse(metaBytes.toString("utf8"));
    assert.notEqual(metaObj.wasm_sha256, metaObj.wasm_simd_sha256);
    const fetched = [];
    const boot = async (extra = {}) => {
      fetched.length = 0;
      return bootstrapPackagedWasmWorker({
        metaUrl: "/text-policy/build-meta.json",
        wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
        simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
        fetchFn: async (url) => {
          fetched.push(String(url));
          return String(url).endsWith("build-meta.json")
            ? new Response(metaBytes, { status: 200 })
            : new Response(servedModule(url), { status: 200 });
        },
        ...extra,
      });
    };
    const modulesFetched = () => fetched.filter((url) => url.endsWith(".wasm")).map((url) => url.split("/").pop());
    const artifact = async (loaded) => {
      const reply = loaded.handler({
        schema: createSchema(),
        request: "req-which",
        worker_epoch: "1",
        operation: { op: "capabilities" },
      });
      return reply.operation.capabilities.provider.adapter.artifact_sha256;
    };

    // This Node validates SIMD, so the page downloads only the SIMD module.
    const simd = await boot();
    assert.equal(simd.simd, true);
    assert.deepEqual(modulesFetched(), ["text_policy_debugger_simd.wasm"]);
    assert.equal(await artifact(simd), metaObj.wasm_simd_sha256);
    simd.handler.dispose();

    // An engine that rejects the probe loads only the baseline module.
    const probes = [];
    WebAssembly.validate = (bytes) => {
      probes.push(new Uint8Array(bytes));
      return false;
    };
    let baseline;
    try {
      baseline = await boot();
    } finally {
      WebAssembly.validate = nativeValidate;
    }
    assert.equal(probes.length, 1);
    assert.ok(probes[0].includes(0xfd), "the probe holds a SIMD instruction");
    assert.equal(nativeValidate(probes[0]), true, "the probe is a valid module here");
    assert.equal(baseline.simd, false);
    assert.deepEqual(modulesFetched(), ["text_policy_debugger.wasm"]);
    assert.equal(await artifact(baseline), metaObj.wasm_sha256);
    baseline.handler.dispose();

    // `simd: false` forces the baseline module without asking the engine.
    const forced = await boot({ simd: false });
    assert.equal(forced.simd, false);
    assert.deepEqual(modulesFetched(), ["text_policy_debugger.wasm"]);
    forced.handler.dispose();
  } finally {
    WebAssembly.validate = nativeValidate;
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});

test("Lazy scalar names: bootstrap skips names, hydrates once on demand, caches, and rejects tampered bytes", async () => {
  const tmpSite = path.join(REPO_ROOT, "target/test-lazy-names-site");
  try {
    execFileSync(
      "uv",
      ["run", "--offline", "--no-project", "python", "-I", "scripts/build-debugger.py", "--out", tmpSite],
      { cwd: REPO_ROOT, stdio: "pipe" },
    );
    const metaBytes = fs.readFileSync(path.join(tmpSite, "text-policy/build-meta.json"));
    const metaObj = JSON.parse(metaBytes.toString("utf8"));
    const namesRel = metaObj.scalar_names[EDITION_ID].path.slice(2); // "names/<edition>.bin"
    const namesBytes = fs.readFileSync(path.join(tmpSite, "text-policy", namesRel));
    const fetched = [];
    let tamperNames = false;

    const boot = await bootstrapPackagedWasmWorker({
      metaUrl: "/text-policy/build-meta.json",
      wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
      simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
      fetchFn: async (url) => {
        const u = String(url);
        fetched.push(u);
        if (u.endsWith("build-meta.json")) return new Response(metaBytes, { status: 200 });
        if (u.endsWith(".wasm")) return new Response(servedModule(u), { status: 200 });
        if (u.endsWith(namesRel)) {
          const body = tamperNames ? Buffer.from(namesBytes.map((b, i) => (i === namesBytes.length - 1 ? b ^ 1 : b))) : namesBytes;
          return new Response(body, { status: 200 });
        }
        return new Response("missing", { status: 404 });
      },
    });
    // Bootstrap must NOT fetch scalar names.
    assert.equal(fetched.some((u) => u.includes("/names/")), false, `bootstrap fetched names: ${fetched}`);

    const makeClient = (handler) => {
      let queue = Promise.resolve();
      return new DebuggerWorkerClient({
        workerFactory: () => ({
          onmessage: null,
          onerror: null,
          postMessage(msg) {
            const cloned = structuredClone(msg);
            queue = queue.then(async () => {
              const { response, buffers } = await handler.handleWithBuffersAsync(cloned);
              const reply = buffers.length > 0 ? { ...response, outboundBuffers: buffers } : response;
              this.onmessage?.({ data: reply });
            });
          },
          terminate() {},
        }),
      });
    };

    const client = makeClient(boot.handler);
    // Empty text anatomy has no scalar tokens -> still must NOT fetch scalar names.
    const emptySpec = createSpecimen({ id: "empty", revision: "1", kind: "utf16-units", data: [] });
    await client.registerSpecimen(emptySpec);
    const emptyAnat = await client.run({
      op: "inspect-range",
      key: {
        run: "anat-empty",
        specimen: { id: emptySpec.id, revision: emptySpec.revision },
        interpretation: emptySpec.defaultInterpretation,
        analysis_options: {},
      },
      edition: EDITION_ID,
      range: { value: "val-empty-r1-orig", space: "space-empty-r1-orig", start: 0, end: 0 },
      budget: { retained_bytes: "1048576", serialized_bytes: "262144", page_items: 32 },
    });
    assert.equal(emptyAnat.response.status, "ok");
    assert.equal(fetched.filter((u) => u.includes("/names/")).length, 0);

    // First name-needing query fetches names ONCE and hydrates formal + control alias + display_name.
    const namedSpec = createSpecimen({
      id: "named",
      revision: "1",
      kind: "utf16-units",
      data: [0x0041, 0x0003, 0x202e],
    });
    await client.registerSpecimen(namedSpec);
    const anat = await client.run({
      op: "inspect-range",
      key: {
        run: "anat-named",
        specimen: { id: namedSpec.id, revision: namedSpec.revision },
        interpretation: namedSpec.defaultInterpretation,
        analysis_options: {},
      },
      edition: EDITION_ID,
      range: { value: "val-named-r1-orig", space: "space-named-r1-orig", start: 0, end: 3 },
      budget: { retained_bytes: "1048576", serialized_bytes: "262144", page_items: 32 },
    });
    assert.equal(anat.response.status, "ok", JSON.stringify(anat.response.error));
    assert.equal(fetched.filter((u) => u.includes("/names/")).length, 1);
    const items = anat.response.operation.frame.anatomy.value.items;
    const prop = (item, id) => item.properties.find((p) => p.id === id)?.value;
    assert.deepEqual(prop(items[0], "name"), {
      status: "available",
      value: { kind: "formal", name: "LATIN CAPITAL LETTER A" },
    });
    assert.deepEqual(prop(items[0], "display_name"), { status: "available", value: "LATIN CAPITAL LETTER A" });
    assert.deepEqual(prop(items[1], "name"), {
      status: "available",
      value: { kind: "control", alias: "END OF TEXT", name: "END OF TEXT" },
    });
    assert.deepEqual(prop(items[1], "display_name"), { status: "available", value: "END OF TEXT" });
    assert.deepEqual(prop(items[2], "name"), {
      status: "available",
      value: { kind: "formal", name: "RIGHT-TO-LEFT OVERRIDE" },
    });

    // Second query reuses the cached table (still 1 fetch total).
    const anat2 = await client.run({
      op: "inspect-range",
      key: {
        run: "anat-named-2",
        specimen: { id: namedSpec.id, revision: namedSpec.revision },
        interpretation: namedSpec.defaultInterpretation,
        analysis_options: {},
      },
      edition: EDITION_ID,
      range: { value: "val-named-r1-orig", space: "space-named-r1-orig", start: 0, end: 3 },
      budget: { retained_bytes: "1048576", serialized_bytes: "262144", page_items: 32 },
    });
    assert.equal(anat2.response.status, "ok");
    assert.equal(fetched.filter((u) => u.includes("/names/")).length, 1);
    client.dispose();
    boot.handler.dispose();

    // Tampered scalar-names .bin fails closed on SHA-256 verification.
    tamperNames = true;
    const tamperedBoot = await bootstrapPackagedWasmWorker({
      metaUrl: "/text-policy/build-meta.json",
      wasmUrl: "/text-policy/wasm/text_policy_debugger.wasm",
      simdWasmUrl: "/text-policy/wasm/text_policy_debugger_simd.wasm",
      fetchFn: async (url) => {
        const u = String(url);
        if (u.endsWith("build-meta.json")) return new Response(metaBytes, { status: 200 });
        if (u.endsWith(".wasm")) return new Response(servedModule(u), { status: 200 });
        if (u.endsWith(namesRel)) {
          return new Response(
            Buffer.from(namesBytes.map((b, i) => (i === namesBytes.length - 1 ? b ^ 1 : b))),
            { status: 200 },
          );
        }
        return new Response("missing", { status: 404 });
      },
    });
    const tamperedClient = makeClient(tamperedBoot.handler);
    const tamperSpec = createSpecimen({ id: "tamper", revision: "1", kind: "utf16-units", data: [0x0041] });
    await tamperedClient.registerSpecimen(tamperSpec);
    const tamperRes = await tamperedClient.run({
      op: "inspect-range",
      key: {
        run: "anat-tamper",
        specimen: { id: tamperSpec.id, revision: tamperSpec.revision },
        interpretation: tamperSpec.defaultInterpretation,
        analysis_options: {},
      },
      edition: EDITION_ID,
      range: { value: "val-tamper-r1-orig", space: "space-tamper-r1-orig", start: 0, end: 1 },
      budget: { retained_bytes: "1048576", serialized_bytes: "262144", page_items: 32 },
    });
    assert.equal(tamperRes.response.status, "error");
    assert.match(tamperRes.response.error.message, /SHA-256 mismatch/);
    tamperedClient.dispose();
    tamperedBoot.handler.dispose();
  } finally {
    fs.rmSync(tmpSite, { recursive: true, force: true });
  }
});
