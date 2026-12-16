import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  CoordinateError,
  createAnchor,
  validateBackwardAttribution,
  validateRelation,
} from "../shared/coordinates.mjs";
import {
  MAX_BULK_RAW_TEXT_BYTES,
  MAX_SPECIMEN_BYTES,
  SpecimenError,
  checkFileAdmission,
  createSpecimen,
  encodeUtf16UnitsLE,
  parseRawHex,
  readBoundedFile,
} from "../shared/specimen.mjs";
import {
  PROTOCOL_LIMITS,
  ProtocolError,
  createSchema,
  decodeRequest,
  decodeResponse,
  encodeRequest,
  encodeResponse,
  validateCapabilities,
  validateFrame,
  validatePage,
  validateSchema,
} from "../shared/protocol.mjs";
import { DebuggerWorkerClient } from "../shared/worker-client.mjs";
import { createStubProviderIdentity, createWorkerHandler } from "./stub-worker.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SPECIMENS_PATH = path.join(__dirname, "specimens.json");
const specimensDoc = JSON.parse(fs.readFileSync(SPECIMENS_PATH, "utf8"));
const FIXTURES = new Map(specimensDoc.fixtures.map((f) => [f.id, f]));

function sha256Hex(bytes) {
  return crypto.createHash("sha256").update(bytes).digest("hex");
}

function instantiateFixture(id, override = {}) {
  const f = FIXTURES.get(id);
  assert.ok(f, `Missing fixture ${id}`);
  if (f.storage.kind === "bytes") {
    const parsed = parseRawHex(f.storage.hex);
    assert.equal(parsed.ok, true, `Fixture ${id} hex must parse`);
    return createSpecimen({
      id: `spec-${id}`,
      kind: "bytes",
      data: parsed.bytes,
      origin: "preset",
      declaredEncoding: f.storage.declared_encoding,
      ...override,
    });
  }
  let units;
  if (f.storage.generator) {
    const { prefix_units, repeated_units, repeat } = f.storage.generator;
    const arr = [...prefix_units];
    for (let i = 0; i < repeat; i += 1) {
      for (const u of repeated_units) arr.push(u);
    }
    units = new Uint16Array(arr);
  } else {
    units = new Uint16Array(f.storage.units);
  }
  return createSpecimen({
    id: `spec-${id}`,
    kind: "utf16-units",
    data: units,
    origin: "preset",
    ...override,
  });
}

function makeTestPolicy(digestChar = "a") {
  return {
    canonical_document: "{\"version\":1}",
    digest: digestChar.repeat(64),
    field: "prose@1",
    core: "core@1",
    schema: "policy-document@1",
    edition: { id: "unicode-16.0", digest: "b".repeat(64) },
  };
}

function makeTestRunKey({
  run = "run-1",
  epoch = "1",
  specimenId = "spec-F01",
  specimenRevision = "1",
  interpretation = { kind: "raw-bytes", encoding: "utf-8" },
  policyDigestChar = "a",
  buildIdChar = "c",
} = {}) {
  return {
    run,
    worker_epoch: epoch,
    specimen: { id: specimenId, revision: specimenRevision },
    interpretation,
    provider: createStubProviderIdentity(buildIdChar.repeat(64), "d".repeat(64)),
    analysis_options: {},
    policy: makeTestPolicy(policyDigestChar),
    core_budget: {
      input_bytes: "65536",
      output_bytes: "262144",
      working_storage_bytes: "4259840",
      work: "16842752",
      optional_work: null,
      optional_storage_bytes: null,
    },
    report_options: {},
  };
}

function createMockPortFactory({ delayMs = 0, onPost = null } = {}) {
  const handler = createWorkerHandler();
  const ports = [];
  const factory = () => {
    const port = {
      terminated: false,
      onmessage: null,
      onerror: null,
      postedMessages: [],
      transferredBuffers: [],
      postMessage(msg, transfer = []) {
        if (this.terminated) {
          throw new Error("Worker already terminated");
        }
        // Simulate structured clone + ArrayBuffer detachment on transfer.
        const cloned = structuredClone(msg);
        for (const buf of transfer) {
          if (buf instanceof ArrayBuffer) {
            structuredClone(buf, { transfer: [buf] });
          }
        }
        this.postedMessages.push(cloned);
        this.transferredBuffers.push(transfer);
        if (onPost) {
          onPost(cloned, this, handler);
          return;
        }
        const reply = handler(cloned);
        if (delayMs > 0) {
          setTimeout(() => {
            if (!this.terminated && this.onmessage) {
              this.onmessage({ data: reply });
            }
          }, delayMs);
        } else {
          queueMicrotask(() => {
            if (!this.terminated && this.onmessage) {
              this.onmessage({ data: reply });
            }
          });
        }
      },
      terminate() {
        this.terminated = true;
      },
      emitMessage(data) {
        if (this.onmessage) this.onmessage({ data });
      },
      emitError(message) {
        if (this.onerror) this.onerror({ message });
      },
    };
    ports.push(port);
    return port;
  };
  return { factory, ports, handler };
}

// ============================================================================
// 1. Specimen fixtures, immutability, hashes and endianness (S1)
// ============================================================================

test("All 42 fixtures in specimens.json instantiate with exact lengths and SHA-256 digests", () => {
  assert.equal(FIXTURES.size, 42);
  for (const fixture of specimensDoc.fixtures) {
    const spec = instantiateFixture(fixture.id);
    assert.equal(spec.length, fixture.length_in_native_axis, `${fixture.id} length`);
    assert.equal(spec.storageBytes, fixture.storage_bytes, `${fixture.id} storageBytes`);
    const sha = sha256Hex(spec.serializePayloadBytes());
    assert.equal(sha, fixture.raw_payload_sha256, `${fixture.id} SHA-256 mismatch`);
  }
});

test("T001: Specimens hand out copies of their bytes, never their storage", () => {
  const spec = instantiateFixture("F08"); // fffe610062, utf-16le
  const externalCopy = spec.getBytesCopy();
  externalCopy[0] = 0x00; // Mutating returned copy must not affect specimen.
  assert.equal(spec.getBytesCopy()[0], 0xff);
});

test("T002 & F37: Native lone surrogates and leading FEFF remain exact units in the LE payload", () => {
  for (const id of ["F04", "F36", "F37"]) {
    const spec = instantiateFixture(id);
    const units = spec.getUnitsCopy();
    const leBytes = encodeUtf16UnitsLE(units);
    // Must not contain UTF-8 U+FFFD (EF BF BD) unless originally present.
    assert.equal(leBytes.byteLength, units.length * 2);
    if (id === "F04") {
      assert.deepEqual([...leBytes], [0x41, 0x00, 0x00, 0xd8, 0x42, 0x00]);
    }
    if (id === "F37") {
      assert.deepEqual([...units], [0xfeff, 0x0041]);
    }
  }
});

test("T014 & F42: Empty source is representable and literal markup stays verbatim", () => {
  const empty = instantiateFixture("F35");
  assert.equal(empty.length, 0);
  assert.equal(empty.storageBytes, 0);
  assert.equal(empty.autoEvaluationEligible, true);
  assert.equal(sha256Hex(empty.serializePayloadBytes()), FIXTURES.get("F35").raw_payload_sha256);

  const emptyUnits = createSpecimen({ kind: "utf16-units", data: [], origin: "editor-observation" });
  assert.equal(emptyUnits.length, 0);

  const markup = instantiateFixture("F42");
  const decoded = new TextDecoder().decode(markup.getBytesCopy());
  assert.equal(decoded, '<img src=x onerror=alert(1)> & " </script>');
});

test("T013: File admission check rejects oversize files before reading/copying", async () => {
  const tooBig = checkFileAdmission({ size: MAX_SPECIMEN_BYTES + 1, kind: "bytes" });
  assert.equal(tooBig.admitted, false);
  assert.equal(tooBig.code, "size-limit-exceeded");

  let readCalled = false;
  await assert.rejects(
    () =>
      readBoundedFile({
        size: MAX_SPECIMEN_BYTES + 100,
        name: "huge.bin",
        async arrayBuffer() {
          readCalled = true;
          return new ArrayBuffer(0);
        },
      }),
    (err) => err instanceof SpecimenError && err.code === "size-limit-exceeded",
  );
  assert.equal(readCalled, false, "arrayBuffer() must not be called when outer file size exceeds cap");

  // Even if file.size lies, actual read byteLength > 1 MiB is rejected.
  await assert.rejects(
    () =>
      readBoundedFile({
        size: 10,
        async arrayBuffer() {
          return new Uint8Array(MAX_SPECIMEN_BYTES + 1).buffer;
        },
      }),
    (err) => err instanceof SpecimenError && err.code === "size-limit-exceeded",
  );
});

// ============================================================================
// 2. Small explicit hex grammar
// ============================================================================

test("Raw hex parser enforces a strict small grammar and bounds", () => {
  const hexOk = parseRawHex("e2 80 ae\t74 78\r\n74 2e 65 78 65");
  assert.equal(hexOk.ok, true);
  assert.deepEqual([...hexOk.bytes], [0xe2, 0x80, 0xae, 0x74, 0x78, 0x74, 0x2e, 0x65, 0x78, 0x65]);
  assert.equal(parseRawHex("").bytes.length, 0);

  // Reject odd digits, 0x prefix, address column, Unicode NBSP
  assert.equal(parseRawHex("abc").code, "odd-hex-digits");
  assert.equal(parseRawHex("0x41").code, "invalid-hex-character");
  assert.equal(parseRawHex("0000: 41").code, "invalid-hex-character");
  assert.equal(parseRawHex("41\u00a042").code, "invalid-hex-character");
  assert.equal(parseRawHex("00".repeat(MAX_SPECIMEN_BYTES + 1), { maxTextBytes: MAX_BULK_RAW_TEXT_BYTES * 2 }).code, "size-limit-exceeded");
  assert.equal(parseRawHex("0".repeat(MAX_BULK_RAW_TEXT_BYTES + 2)).code, "bulk-text-limit-exceeded");

});

// ============================================================================
// 3. Attributions and relations
// ============================================================================

test("D17: Backward attributions, anchors and relations validate their kinds fail-closed", () => {
  // Exact, disjoint, covering and inserted attributions
  validateBackwardAttribution({
    kind: "exact",
    source: { value: "orig", space: "sp-orig", start: 0, end: 3 },
    evidence: "ev-1",
  });
  validateBackwardAttribution({
    kind: "disjoint",
    sources: [
      { value: "orig", space: "sp-orig", start: 0, end: 2 },
      { value: "orig", space: "sp-orig", start: 5, end: 7 },
    ],
    evidence: "ev-2",
  });
  validateBackwardAttribution({
    kind: "covering",
    source: { value: "orig", space: "sp-orig", start: 0, end: 10 },
    evidence: "ev-3",
  });
  validateBackwardAttribution({
    kind: "inserted",
    anchor: createAnchor({ value: "orig", space: "sp-orig", offset: 4, affinity: "left" }),
    evidence: "ev-4",
  });
  assert.throws(
    () => createAnchor({ value: "orig", space: "sp-orig", offset: 4, affinity: "center" }),
    (err) => err instanceof CoordinateError && err.code === "invalid-anchor-affinity",
  );

  // Relation precision enum validation
  validateRelation({
    id: "rel-1",
    sources: [{ value: "orig", space: "sp-orig", start: 0, end: 2 }],
    targets: [{ value: "acc", space: "sp-acc", start: 0, end: 1 }],
    precision: "exact-contribution",
    semantics: "crlf-to-lf",
    evidence: "ev-6",
  });
  assert.throws(
    () =>
      validateRelation({
        id: "rel-bad",
        sources: [],
        targets: [],
        precision: "guessed-interpolation",
        semantics: "x",
        evidence: "ev-6",
      }),
    (err) => err instanceof CoordinateError && err.code === "unknown-relation-precision",
  );
});

// ============================================================================
// 4. Protocol validation & fail-closed rejection (S0 / T072 / T011)
// ============================================================================

test("T072: Protocol rejects unknown versions, required extensions, enums, units, and oversized pages fail-closed", () => {
  assert.deepEqual(validateSchema(createSchema()), createSchema());

  for (const badSchema of [
    { family: "other", major: 0, minor: 1, required_extensions: [] },
    { family: "text-policy-debugger", major: 1, minor: 0, required_extensions: [] },
    { family: "text-policy-debugger", major: 0, minor: 2, required_extensions: [] },
    { family: "text-policy-debugger", major: 0, minor: 0, required_extensions: [] },
    { family: "text-policy-debugger", major: 0, minor: 1, required_extensions: ["future-semantic-v2"] },
  ]) {
    assert.throws(() => validateSchema(badSchema), (err) => err instanceof ProtocolError);
  }

  // Reject unknown coordinate unit on wire Request/Frame
  assert.throws(
    () =>
      decodeResponse({
        schema: createSchema(),
        request: "req-1",
        worker_epoch: "1",
        buffers: [],
        evidence_records: [],
        status: "ok",
        operation: {
          op: "register-specimen",
          specimen: {
            id: "s1",
            revision: "1",
            kind: "bytes",
            length: 1,
            origin: "preset",
            payload: {
              buffer: { id: "b1", byte_length: 1, residency: "host-copy" },
              serialization: "bytes",
            },
          },
          original: {
            id: "v1",
            specimen: { id: "s1", revision: "1" },
            role: "original",
            primary_space: "sp1",
            available_ranges: [{ value: "v1", space: "sp1", start: 0, end: 1 }],
            extent: "complete",
            content: { kind: "unavailable", reason: "none" },
          },
          space: {
            id: "sp1",
            value: "v1",
            unit: "utf8-bytes", // Not a valid wire CoordinateSpace.unit! Must be "byte"
            extent: { kind: "complete", length: 1 },
          },
        },
      }),
    (err) => err instanceof ProtocolError && err.code === "unknown-coordinate-unit",
  );

  // Reject oversized Page (> 256 items or > 256 KiB serialized_bytes)
  const basePage = {
    reference: {
      id: "pg-1",
      run: "run-1",
      kind: "stages",
      query: { id: "q1", lens: "stages", ranges: [], parameters: {} },
      snapshot: "snap-1",
      specimen: { id: "s1", revision: "1" },
      provider: "prov-1",
      total: { status: "available", value: "0", evidence: "ev-1" },
      worker_epoch: "1",
    },
    items: [],
    serialized_bytes: String(PROTOCOL_LIMITS.maxResponseBytes + 1),
    coverage: "ev-1",
  };
  assert.throws(
    () => validatePage(basePage, "stages"),
    (err) => err instanceof ProtocolError && err.code === "page-size-limit-exceeded",
  );

  const tooManyItemsPage = {
    ...basePage,
    serialized_bytes: "1024",
    items: new Array(PROTOCOL_LIMITS.maxPageItems + 1).fill({
      id: "st",
      run: "run-1",
      semantic_stage: "ingress",
      disposition: "executed",
      completion: "completed",
      establishment: "scanned",
      result: "satisfied",
      deciding_role: "does-not-decide",
      findings: { status: "available", value: 0, evidence: "ev-1" },
      exclusive_mandatory_work: { status: "available", value: "10", evidence: "ev-1" },
      evidence: "ev-1",
    }),
  };
  assert.throws(
    () => validatePage(tooManyItemsPage, "stages"),
    (err) => err instanceof ProtocolError && err.code === "page-item-limit-exceeded",
  );

  // Optional inert Frame.metadata succeeds while unknown Frame enum rejects
  const validFrame = {
    schema: createSchema(),
    providers: [],
    evidence_records: [],
    buffers: [],
    specimens: [],
    values: [],
    spaces: [],
    relations: [],
    analysis_runs: [],
    evaluations: [],
    diagnostic_bindings: [],
    ledgers: [],
    stages: { status: "unobserved", reason: "S1 stub" },
    anatomy: { status: "unsupported", reason: "S1 stub" },
    normalization: { status: "unsupported", reason: "S1 stub" },
    glyphs: { status: "unsupported", reason: "no shaping provider" },
    comparisons: { status: "not-requested", reason: "primary only" },
    counterfactuals: { status: "not-requested", reason: "primary only" },
    metadata: { experimental_ui_hint: "compact", nested: [1, 2, 3] },
  };
  assert.equal(validateFrame(validFrame).metadata.experimental_ui_hint, "compact");

  assert.throws(
    () =>
      validateFrame({
        ...validFrame,
        stages: { status: "maybe-available", reason: "invented status" },
      }),
    (err) => err instanceof ProtocolError && err.code === "unknown-available-status",
  );

  // Capability inventory check (never infer from version)
  const capInv = {
    schema: createSchema(),
    provider: createStubProviderIdentity(),
    capabilities: [
      {
        id: "nfkc",
        revision: "0.1",
        status: "unavailable",
        reason: "No pinned NFKC provider",
        input_kinds: ["decoded-text"],
        algorithm_ids: [],
        limits: {},
      },
    ],
  };
  validateCapabilities(capInv);
});

test("T011: Request encoding keeps the interpretation in the run key", () => {
  const keyUtf16Le = makeTestRunKey({
    specimenId: "spec-F08",
    interpretation: { kind: "raw-bytes", encoding: "utf-16le" },
  });
  const encoded = encodeRequest({
    schema: createSchema(),
    request: "req-eval-1",
    worker_epoch: "1",
    buffers: [],
    operation: { op: "evaluate", key: keyUtf16Le },
  });
  const decoded = decodeRequest(encoded);
  assert.equal(decoded.operation.key.interpretation.encoding, "utf-16le");
});

// ============================================================================
// 5. Worker client: disposable copies, coalescing, Stop/watchdog, recovery, stale filter
// ============================================================================

test("T009: Worker transfers disposable copy only; Stop increments epoch, invalidates handles, preserves F30, and recovers on small specimen", async () => {
  const f30 = instantiateFixture("F30"); // 10,000 combining marks
  const f30ShaBefore = sha256Hex(f30.serializePayloadBytes());
  const { factory, ports } = createMockPortFactory({
    onPost(msg, port, realHandler) {
      // Hang when processing F30 so user Stop terminates an active Worker.
      if (msg.operation.op === "register-specimen" && msg.operation.specimen.id === "spec-F30") {
        return; // Simulate long synchronous WASM execution
      }
      const reply = realHandler(msg);
      queueMicrotask(() => {
        if (!port.terminated) port.emitMessage(reply);
      });
    },
  });

  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 5000 });
  assert.equal(client.workerEpoch, "1");
  client.trackRetainedHandle("run-old-1", "run");
  assert.equal(client.isHandleActive("run-old-1"), true);

  const pendingF30 = client.registerSpecimen(f30);
  assert.equal(client.isBusy, true);
  // Disposable transferred buffer was detached by structuredClone transfer,
  // but host authoritative F30 specimen MUST remain 100% intact!
  assert.equal(sha256Hex(f30.serializePayloadBytes()), f30ShaBefore);

  const stopRecord = client.stop("user");
  assert.equal(stopRecord.op, "terminate-worker");
  assert.equal(stopRecord.previous_epoch, "1");
  assert.equal(stopRecord.worker_epoch, "2");
  assert.equal(ports[0].terminated, true);

  const f30Outcome = await pendingF30;
  assert.equal(f30Outcome.host.kind, "host-cancelled");
  assert.equal(f30Outcome.core.status, "incomplete"); // Distinct from CoreOutcome
  assert.equal(client.isHandleActive("run-old-1"), false);
  assert.equal(client.isEpochResourceValid({ worker_epoch: "1" }), false);
  assert.equal(client.isEpochResourceValid({ worker_epoch: "2" }), true);

  // Authoritative F30 specimen still exportable intact after Stop
  assert.equal(f30.length, 10001);
  assert.equal(sha256Hex(f30.serializePayloadBytes()), f30ShaBefore);

  // Subsequent small specimen evaluation works cleanly on recreated Worker (epoch "2")
  const f01 = instantiateFixture("F01");
  const smallResult = await client.registerSpecimen(f01);
  assert.equal(smallResult.host.kind, "finished");
  assert.equal(smallResult.workerEpoch, "2");
  assert.equal(smallResult.response.status, "ok");
  assert.equal(smallResult.response.operation.specimen.id, "spec-F01");
  client.dispose();
});

test("Watchdog timeout and worker crash advance epoch, distinguish host status, and recover", async () => {
  let mode = "hang";
  const { factory, ports } = createMockPortFactory({
    onPost(msg, port, realHandler) {
      if (mode === "hang") return;
      if (mode === "crash") {
        queueMicrotask(() => port.emitError("WASM unreachable trap"));
        return;
      }
      const reply = realHandler(msg);
      queueMicrotask(() => {
        if (!port.terminated) port.emitMessage(reply);
      });
    },
  });

  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 25 });
  const timeoutRes = await client.runPrimary({ op: "capabilities" });
  assert.equal(timeoutRes.host.kind, "host-timeout");
  assert.equal(client.workerEpoch, "2");
  assert.equal(ports[0].terminated, true);

  mode = "crash";
  const crashRes = await client.runPrimary({ op: "capabilities" });
  assert.equal(crashRes.host.kind, "worker-failed");
  assert.equal(client.workerEpoch, "3");
  assert.equal(ports[1].terminated, true);

  mode = "ok";
  const recovered = await client.runPrimary({ op: "capabilities" });
  assert.equal(recovered.host.kind, "finished");
  assert.equal(recovered.workerEpoch, "3");
  assert.equal(recovered.response.status, "ok");
  client.dispose();
});

test("Coalescing keeps 1 active + 1 latest pending primary; secondary diagnostics never overwrite primary", async () => {
  const { factory, ports, handler } = createMockPortFactory({
    onPost() {
      // Controlled manual replies below
    },
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 5000 });

  const p1 = client.runPrimary({ op: "capabilities" });
  const p2 = client.runPrimary({ op: "capabilities" });
  const p3 = client.runPrimary({ op: "capabilities" });
  const p4 = client.runPrimary({ op: "capabilities" });

  // p2 and p3 are coalesced immediately; only p1 is active and p4 is pending.
  const [r2, r3] = await Promise.all([p2, p3]);
  assert.equal(r2.host.kind, "superseded");
  assert.equal(r3.host.kind, "superseded");
  assert.equal(client.hasPendingPrimary, true);
  assert.equal(ports[0].postedMessages.length, 1);

  // Finish p1, which should immediately dispatch p4.
  ports[0].emitMessage(handler(ports[0].postedMessages[0]));
  const r1 = await p1;
  assert.equal(r1.host.kind, "finished");
  assert.equal(client.lastPrimaryOutcome.requestId, r1.requestId);

  // Queue a secondary diagnostic operation while p4 is active
  const sec = client.runSecondary({
    op: "release-specimen",
    specimen: { id: "spec-F01", revision: "1" },
  });
  assert.equal(ports[0].postedMessages.length, 2);
  ports[0].emitMessage(handler(ports[0].postedMessages[1]));
  const r4 = await p4;
  assert.equal(r4.host.kind, "finished");
  assert.equal(client.lastPrimaryOutcome.requestId, r4.requestId);

  // Now secondary dispatches and finishes without overwriting lastPrimaryOutcome!
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(ports[0].postedMessages.length, 3);
  ports[0].emitMessage(handler(ports[0].postedMessages[2]));
  const secRes = await sec;
  assert.equal(secRes.host.kind, "finished");
  assert.equal(client.lastPrimaryOutcome.requestId, r4.requestId);
  client.dispose();
});

test("T010: Stale-response filtering drops mismatched epoch, requestId, specimenRevision, policyOrRunId, and providerBuild", async () => {
  const { factory, ports, handler } = createMockPortFactory({
    onPost() {
      // Manual message injection
    },
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 5000 });
  const specF01 = instantiateFixture("F01", { revision: "1" });

  // Case A: Stale epoch, wrong requestId, and wrong op are dropped while waiting for active response
  const p = client.registerSpecimen(specF01);
  const sentReq = ports[0].postedMessages[0];
  const validReply = handler(sentReq);

  // Wrong epoch
  ports[0].emitMessage({ ...validReply, worker_epoch: "999" });
  // Wrong requestId
  ports[0].emitMessage({ ...validReply, request: "req-stale-0" });
  // Wrong op
  ports[0].emitMessage(
    encodeResponse({
      schema: createSchema(),
      request: sentReq.request,
      worker_epoch: sentReq.worker_epoch,
      buffers: [],
      evidence_records: [],
      status: "ok",
      operation: { op: "release-specimen", released: { id: "spec-F01", revision: "1" } },
    }),
  );
  assert.equal(client.staleResponsesDropped, 3);
  assert.equal(client.isBusy, true);

  // Now deliver genuine reply -> succeeds
  ports[0].emitMessage(validReply);
  const resA = await p;
  assert.equal(resA.host.kind, "finished");

  // Case B: Coincidentally identical text at a newer specimen revision (rev "1" response arrives after host moved to rev "2")
  client.setCurrentContext({
    specimenRevision: "1",
    policyOrRunId: "a".repeat(64),
    providerBuild: "c".repeat(64),
  });
  const evalReqOp = { op: "evaluate", key: makeTestRunKey({ specimenRevision: "1" }) };
  const pEval = client.runPrimary(evalReqOp);
  const evalSent = ports[0].postedMessages[1];

  // Host advances specimen revision to "2" (even if text is identical!) while rev "1" is in-flight
  client.setCurrentContext({
    specimenRevision: "2",
    policyOrRunId: "a".repeat(64),
    providerBuild: "c".repeat(64),
  });

  ports[0].emitMessage(
    encodeResponse({
      schema: createSchema(),
      request: evalSent.request,
      worker_epoch: evalSent.worker_epoch,
      buffers: [],
      evidence_records: [],
      status: "ok",
      operation: {
        op: "evaluate",
        frame: {
          schema: createSchema(),
          providers: [createStubProviderIdentity("c".repeat(64), "d".repeat(64))],
          evidence_records: [],
          buffers: [],
          specimens: [],
          values: [],
          spaces: [],
          relations: [],
          analysis_runs: [],
          evaluations: [
            {
              key: makeTestRunKey({ specimenRevision: "1" }),
              host: { kind: "finished" },
              core: { status: "not-requested", reason: "stub" },
              usage: { status: "not-requested", reason: "stub" },
              retained_host_bytes: "0",
              retired_worker_pages: [],
            },
          ],
          diagnostic_bindings: [],
          ledgers: [],
          stages: { status: "unobserved", reason: "stub" },
          anatomy: { status: "unsupported", reason: "stub" },
          normalization: { status: "unsupported", reason: "stub" },
          glyphs: { status: "unsupported", reason: "stub" },
          comparisons: { status: "not-requested", reason: "stub" },
          counterfactuals: { status: "not-requested", reason: "stub" },
        },
      },
    }),
  );

  const staleRes = await pEval;
  assert.equal(staleRes.host.kind, "superseded");
  assert.equal(staleRes.staleFiltered, true);
  assert.equal(client.staleResponsesDropped, 4);

  // Case C: Mismatched providerBuild in response rejected even when request expected build "c..."
  client.setCurrentContext({
    specimenRevision: "2",
    policyOrRunId: "a".repeat(64),
    providerBuild: "c".repeat(64),
  });
  const pEval2 = client.runPrimary({ op: "evaluate", key: makeTestRunKey({ specimenRevision: "2" }) });
  const evalSent2 = ports[0].postedMessages[2];
  ports[0].emitMessage(
    encodeResponse({
      schema: createSchema(),
      request: evalSent2.request,
      worker_epoch: evalSent2.worker_epoch,
      buffers: [],
      evidence_records: [],
      status: "ok",
      operation: {
        op: "evaluate",
        frame: {
          schema: createSchema(),
          providers: [createStubProviderIdentity("f".repeat(64), "d".repeat(64))], // Mismatched build!
          evidence_records: [],
          buffers: [],
          specimens: [],
          values: [],
          spaces: [],
          relations: [],
          analysis_runs: [],
          evaluations: [],
          diagnostic_bindings: [],
          ledgers: [],
          stages: { status: "unobserved", reason: "stub" },
          anatomy: { status: "unsupported", reason: "stub" },
          normalization: { status: "unsupported", reason: "stub" },
          glyphs: { status: "unsupported", reason: "stub" },
          comparisons: { status: "not-requested", reason: "stub" },
          counterfactuals: { status: "not-requested", reason: "stub" },
        },
      },
    }),
  );
  const badBuildRes = await pEval2;
  assert.equal(badBuildRes.host.kind, "superseded");
  assert.equal(badBuildRes.staleFiltered, true);
  assert.equal(client.staleResponsesDropped, 5);
  client.dispose();
});

test("Protocol rejects non-canonical u64, excessive JSON depth (>32), and worker stub surfaces unsupported-capability cleanly", async () => {
  // Non-canonical u64 (leading zero "01") and excessive JSON depth (>32)
  assert.throws(
    () =>
      decodeRequest({
        schema: createSchema(),
        request: "req-1",
        worker_epoch: "01",
        buffers: [],
        operation: { op: "capabilities" },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-u64",
  );

  let deep = {};
  let cursor = deep;
  for (let i = 0; i < 34; i += 1) {
    cursor.next = {};
    cursor = cursor.next;
  }
  assert.throws(
    () =>
      decodeRequest({
        schema: createSchema(),
        request: "req-2",
        worker_epoch: "1",
        buffers: [],
        operation: { op: "compile-policy", document: "{}", parse_limits: deep },
      }),
    (err) => err instanceof ProtocolError && err.code === "json-depth-exceeded",
  );

  // Worker stub surfaces unsupported-capability for S2+ operations cleanly
  const { factory } = createMockPortFactory();
  const client = new DebuggerWorkerClient({ workerFactory: factory });
  const evalRes = await client.runPrimary({ op: "evaluate", key: makeTestRunKey() });
  assert.equal(evalRes.host.kind, "finished");
  assert.equal(evalRes.response.status, "error");
  assert.equal(evalRes.response.error.code, "unsupported-capability");
  assert.equal(client.lastPrimaryOutcome, null);
  client.dispose();
});

test("Regression (P2.1): Worker handler sanitizes malformed request error responses so client settles deterministically", async () => {
  const handler = createWorkerHandler();

  // Completely bogus request -> valid Protocol 0.1 error response with normalized fields
  const bogusReply = handler({
    request: "",
    worker_epoch: "01",
    operation: { op: "nonexistent-op" },
  });
  const validatedBogus = decodeResponse(bogusReply);
  assert.equal(validatedBogus.status, "error");
  assert.equal(validatedBogus.request, "unknown-invalid-request");
  assert.equal(validatedBogus.worker_epoch, "0");
  assert.equal(validatedBogus.op, "capabilities");
  assert.equal(validatedBogus.error.code, "invalid-request");

  // Client receives invalid-request error immediately instead of timing out at watchdog
  const { factory, ports } = createMockPortFactory({
    onPost(msg, port, realHandler) {
      // Corrupt the outgoing request envelope while preserving the requested op
      const corrupted = { ...msg, buffers: "not-an-array" };
      const reply = realHandler(corrupted);
      queueMicrotask(() => {
        if (!port.terminated) port.emitMessage(reply);
      });
    },
  });
  const client = new DebuggerWorkerClient({ workerFactory: factory, watchdogTimeoutMs: 50 });
  const res = await client.runPrimary({ op: "capabilities" });
  assert.equal(res.host.kind, "finished");
  assert.equal(res.response.status, "error");
  assert.equal(res.response.error.code, "invalid-request");
  assert.equal(ports[0].terminated, false);
  client.dispose();
});

test("Regression (P3.2): Protocol rejects non-plain JSON objects, circular/BigInt, inconsistent partial-prefix extent, non-string evidence/binding arrays, and invalid catalogue parameters", () => {
  // Non-plain objects (Date, RegExp) rejected in JSON fields
  for (const nonPlain of [new Date(), /abc/]) {
    assert.throws(
      () =>
        decodeRequest({
          schema: createSchema(),
          request: "req-np",
          worker_epoch: "1",
          buffers: [],
          operation: { op: "compile-policy", document: "{}", parse_limits: nonPlain },
        }),
      (err) => err instanceof ProtocolError && err.code === "invalid-json",
    );
  }

  // Circular / BigInt inputs throw ProtocolError("invalid-json"), not raw TypeError
  const circular = {};
  circular.self = circular;
  assert.throws(
    () => decodeRequest(circular),
    (err) => err instanceof ProtocolError && err.code === "invalid-json",
  );
  assert.throws(
    () =>
      decodeRequest({
        schema: createSchema(),
        request: "req-bi",
        worker_epoch: "1",
        buffers: [],
        operation: { op: "compile-policy", document: "{}", parse_limits: { big: 1n } },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-json",
  );

  // partial-prefix extent with known total_length < known_prefix_length rejected
  assert.throws(
    () =>
      decodeResponse({
        schema: createSchema(),
        request: "req-ext",
        worker_epoch: "1",
        buffers: [],
        evidence_records: [],
        status: "ok",
        operation: {
          op: "register-specimen",
          specimen: {
            id: "s1",
            revision: "1",
            kind: "bytes",
            length: 5,
            origin: "preset",
            payload: { buffer: { id: "b1", byte_length: 5, residency: "host-copy" }, serialization: "bytes" },
          },
          original: {
            id: "v1",
            specimen: { id: "s1", revision: "1" },
            role: "original",
            primary_space: "sp1",
            available_ranges: [],
            extent: "partial",
            content: { kind: "unavailable", reason: "stub" },
          },
          space: {
            id: "sp1",
            value: "v1",
            unit: "byte",
            extent: {
              kind: "partial-prefix",
              known_prefix_length: 10,
              total_length: { status: "known", value: 5 },
              reason: "inconsistent",
            },
          },
        },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-extent",
  );

  // Non-string items in Evidence.references / assumptions rejected
  assert.throws(
    () =>
      decodeResponse({
        schema: createSchema(),
        request: "req-ev",
        worker_epoch: "1",
        buffers: [],
        evidence_records: [
          {
            id: "ev-1",
            provider: "prov-1",
            basis: "engine-result",
            claim_support: "established",
            domain: [],
            domain_scan: "complete",
            references: [123],
            assumptions: [],
          },
        ],
        status: "ok",
        operation: { op: "release-run", released: { run: "r1", worker_epoch: "1" } },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-shape",
  );

  // Non-string items in DiagnosticBinding.compared_fields / missing_fields rejected
  assert.throws(
    () =>
      validateFrame({
        schema: createSchema(),
        providers: [],
        evidence_records: [],
        buffers: [],
        specimens: [],
        values: [],
        spaces: [],
        relations: [],
        analysis_runs: [],
        evaluations: [],
        diagnostic_bindings: [
          {
            primary_run: "r1",
            diagnostic_run: "r2",
            status: "verified-corresponding",
            comparison_method: "exact",
            value_correspondence: [],
            compared_fields: ["verdict", 42],
            missing_fields: [],
            evidence: "ev-1",
          },
        ],
        ledgers: [],
        stages: { status: "unobserved", reason: "none" },
        anatomy: { status: "unsupported", reason: "none" },
        normalization: { status: "unsupported", reason: "none" },
        glyphs: { status: "unsupported", reason: "none" },
        comparisons: { status: "not-requested", reason: "none" },
        counterfactuals: { status: "not-requested", reason: "none" },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-shape",
  );

  // Invalid rule parameter shape in Catalogue rejected
  assert.throws(
    () =>
      validateCapabilities({
        schema: createSchema(),
        provider: createStubProviderIdentity(),
        capabilities: [],
        catalogue: {
          fields: [],
          packs: [],
          rules: [
            {
              id: "r1",
              description: "rule",
              supports_repair: false,
              matcher_priority: 1,
              parameters: [{ name: "", type: "u64", constraints: {} }],
            },
          ],
          recipes: [],
        },
      }),
    (err) => err instanceof ProtocolError && err.code === "invalid-shape",
  );
});
